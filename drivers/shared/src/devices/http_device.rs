//! The character device of the HTTP and HTTPS clients. The device, the request
//! and the response are common. The type parameter gives the TLS client.

use super::{
    http_common::{
        TcpSocketAdapter, copy_request, create_tcp_connection, send_request, split_host_port,
    },
    http_exchange::{ClientContext, Exchange, IO_TIMEOUT_SECONDS, read_response},
};
use alloc::{boxed::Box, vec::Vec};
use core::{convert::Infallible, time::Duration};
use embassy_futures::select::{Either, select};
use file_system::{BaseOperations, CharacterDevice, Context, MountOperations, Size};
use io_error::{Kind, Result};
use portable_atomic_util::Arc;
use xila_http::HttpRequestParser;
use zeroize::Zeroizing;

/// The TLS client of an HTTP device. A device with `Infallible` has none. Its code
/// names no TLS type, so an image links no TLS code, also with the TLS feature.
#[expect(async_fn_in_trait, reason = "only this crate implements it")]
pub trait TlsClient: Copy + Send + Sync + 'static {
    /// The open connection of the device, with or without TLS.
    type Connection: embedded_io_async::Read<Error = Kind>
        + embedded_io_async::Write<Error = Kind>
        + From<TcpSocketAdapter>;
    async fn connect(self, host: &str, port: u16) -> Result<Self::Connection>;
    async fn close(connection: &mut Self::Connection);
}

impl TlsClient for Infallible {
    type Connection = TcpSocketAdapter;
    async fn connect(self, _: &str, _: u16) -> Result<TcpSocketAdapter> {
        match self {}
    }
    async fn close(_: &mut TcpSocketAdapter) {}
}

#[derive(Clone, Copy)]
pub(super) enum Connector<T> {
    Plain(&'static network::Manager),
    #[cfg_attr(not(feature = "transport_layer_security"), expect(dead_code))]
    Tls(T),
}

async fn run_request<T: TlsClient>(
    connector: Connector<T>,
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
    // Outside of `operation`, so that each end of the request ends the connection.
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
        let opened = match connector {
            Connector::Plain(manager) => {
                let (host, port) = split_host_port(host, 80);
                T::Connection::from(create_tcp_connection(manager, host, port).await?)
            }
            Connector::Tls(client) => {
                let (host, port) = split_host_port(host, 443);
                client.connect(host, port).await?
            }
        };
        let io = connection.insert(opened);
        match select(
            send_request(io, request),
            task::sleep(Duration::from_secs(IO_TIMEOUT_SECONDS)),
        )
        .await
        {
            Either::First(result) => result?,
            Either::Second(_) => return Err(Kind::TimedOut),
        }
        read_response(io, &exchange, generation, &mut buffer, head_request).await
    };
    let result = match select(operation, exchange.cancelled.wait()).await {
        Either::First(result) => result,
        Either::Second(_) => Err(Kind::InvalidState),
    };
    // The result does not wait for the end of the connection, which has a time limit of its own.
    exchange.finish(generation, buffer, result).await;
    // Dropping a plain HTTP socket aborts it and frees its buffers at once.
    if let Some(connection) = connection.as_mut() {
        T::close(connection).await;
    }
}

/// The HTTP client device. The constructor selects plain HTTP or verified HTTPS.
pub struct HttpDevice<T> {
    pub(super) connector: Connector<T>,
    pub(super) task_manager: &'static task::Manager,
}

impl<T: TlsClient> BaseOperations for HttpDevice<T> {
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
            let connector = self.connector;
            if self
                .task_manager
                .spawn_send(
                    task::Manager::ROOT_TASK_IDENTIFIER,
                    "HTTP request worker",
                    None,
                    move |_| async move { run_request(connector, exchange, request, generation).await },
                )
                .is_err()
            {
                task::block_on(client.exchange.finish(generation, None, Err(Kind::ResourceBusy)));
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
impl<T: TlsClient> MountOperations for HttpDevice<T> {}
impl<T: TlsClient> CharacterDevice for HttpDevice<T> {}
