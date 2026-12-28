use super::{
    http_common::{copy_request, send_request, split_host_port},
    http_exchange::{ClientContext, Exchange, IO_TIMEOUT_SECONDS, read_response},
};
use alloc::{boxed::Box, vec::Vec};
use core::{num::NonZeroUsize, time::Duration};
use embassy_futures::select::{Either, select};
use file_system::{BaseOperations, CharacterDevice, Context, MountOperations, Size};
use io_error::{Kind, Result};
use network::tls::{Service, TrustPolicy};
use portable_atomic_util::Arc;
use xila_http::HttpRequestParser;
use zeroize::Zeroizing;

const DEFAULT_HTTPS_PORT: u16 = 443;

async fn run_request(
    service: &'static Service,
    exchange: Arc<Exchange>,
    request: Zeroizing<Vec<u8>>,
    generation: u64,
) {
    let mut buffer = match exchange.take_buffer(generation).await {
        Ok(buffer) => buffer,
        Err(error) => {
            exchange.finish(generation, None, Err(error)).await;
            return;
        }
    };
    // Outside of `operation`, so that each end of the request closes the connection.
    let mut connection = None;
    let operation = async {
        let parser = HttpRequestParser::from_buffer(&request);
        let (method, _) = parser.get_request().ok_or(Kind::InvalidArgument)?;
        let head_request = method == "HEAD";
        let host = parser
            .get_headers()
            .find(|(n, _)| n.eq_ignore_ascii_case("Host"))
            .map(|(_, v)| v)
            .ok_or(Kind::InvalidArgument)?;
        let (host, port) = split_host_port(host, DEFAULT_HTTPS_PORT);
        let tls = connection.insert(
            service
                .connect(host, port, Duration::from_secs(IO_TIMEOUT_SECONDS))
                .await?,
        );
        match select(
            send_request(tls, request),
            task::sleep(Duration::from_secs(IO_TIMEOUT_SECONDS)),
        )
        .await
        {
            Either::First(result) => result?,
            Either::Second(_) => return Err(Kind::TimedOut),
        }
        read_response(tls, &exchange, generation, &mut buffer, head_request).await
    };
    let result = match select(operation, exchange.cancelled.wait()).await {
        Either::First(result) => result,
        Either::Second(_) => Err(Kind::InvalidState),
    };
    // The result does not wait for the closure, which has a time limit of its own.
    exchange.finish(generation, buffer, result).await;
    if let Some(mut connection) = connection {
        connection.close().await;
    }
}

pub struct HttpsClientDevice {
    service: &'static Service,
    task_manager: &'static task::Manager,
}

impl HttpsClientDevice {
    pub const fn new(service: &'static Service, task_manager: &'static task::Manager) -> Self {
        Self {
            service,
            task_manager,
        }
    }

    /// The TLS service of this device. Other devices share its connection slots.
    pub const fn service(&self) -> &'static Service {
        self.service
    }

    /// Configure verified HTTPS using the hexadecimal publisher public key.
    pub fn configure(
        manager: &'static network::Manager,
        task_manager: &'static task::Manager,
        publisher_key: &str,
        minimum_unix_time: Option<u64>,
        slots: NonZeroUsize,
    ) -> Result<Self> {
        let mut key = [0u8; 32];
        if publisher_key.len() != 2 * key.len()
            || !publisher_key.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(Kind::InvalidArgument);
        }
        // The length check above leaves no remainder.
        let (pairs, _) = publisher_key.as_bytes().as_chunks::<2>();
        for (destination, pair) in key.iter_mut().zip(pairs) {
            let pair = core::str::from_utf8(pair).map_err(|_| Kind::InvalidArgument)?;
            *destination = u8::from_str_radix(pair, 16).map_err(|_| Kind::InvalidArgument)?;
        }
        let policy = TrustPolicy::new(key, minimum_unix_time)?;
        Ok(Self::new(
            manager.configure_tls(policy, slots)?,
            task_manager,
        ))
    }
}

impl BaseOperations for HttpsClientDevice {
    fn open(&self, context: &mut Context) -> Result<()> {
        context.set_private_data(Box::new(ClientContext::new()));
        Ok(())
    }
    fn close(&self, context: &mut Context) -> Result<()> {
        if let Some(mut client) = context.take_private_data_of_type::<ClientContext>() {
            client.cancel_read();
            task::block_on(client.exchange.close());
        }
        Ok(())
    }
    fn read(
        &self,
        context: &mut Context,
        cx: &mut core::task::Context<'_>,
        buffer: &mut [u8],
        _: Size,
    ) -> core::task::Poll<Result<usize>> {
        context
            .get_private_data_mutable_of_type::<ClientContext>()
            .ok_or(Kind::InvalidState)?
            .poll_read(cx, buffer)
    }
    fn write(
        &self,
        context: &mut Context,
        _: &mut core::task::Context<'_>,
        buffer: &[u8],
        _: Size,
    ) -> core::task::Poll<Result<usize>> {
        file_system::ready(|| {
            let client = context
                .get_private_data_mutable_of_type::<ClientContext>()
                .ok_or(Kind::InvalidState)?;
            let generation = client.exchange.begin()?;
            let request = copy_request(buffer);
            let exchange = client.exchange.clone();
            let service = self.service;
            if self
                .task_manager
                .spawn_send(
                    task::Manager::ROOT_TASK_IDENTIFIER,
                    "HTTP request worker",
                    None,
                    move |_| async move {
                        run_request(service, exchange, request, generation).await;
                    },
                )
                .is_err()
            {
                task::block_on(
                    client
                        .exchange
                        .finish(generation, None, Err(Kind::ResourceBusy)),
                );
                return Err(Kind::ResourceBusy);
            }
            Ok(buffer.len())
        })
    }
    fn clone_context(&self, context: &Context) -> Result<Context> {
        let client = context
            .get_private_data_of_type::<ClientContext>()
            .ok_or(Kind::InvalidState)?;
        Ok(Context::new(Some(client.clone_context())))
    }
    fn cancel_operation(&self, context: &mut Context, operation: file_system::Operation) {
        if operation == file_system::Operation::Read
            && let Some(client) = context.get_private_data_mutable_of_type::<ClientContext>()
        {
            client.cancel_read();
        }
    }
}
impl MountOperations for HttpsClientDevice {}
impl CharacterDevice for HttpsClientDevice {}
