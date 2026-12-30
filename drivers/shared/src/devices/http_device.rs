//! The character device of the HTTP and HTTPS clients. The device, the request
//! and the response are common; the connection is selected by an enum.

use super::{
    http_common::{
        TcpSocketAdapter, copy_request, create_tcp_connection, send_request, split_host_port,
    },
    http_exchange::{ClientContext, Exchange, IO_TIMEOUT_SECONDS, read_response},
};
use alloc::{boxed::Box, vec::Vec};
use core::time::Duration;
use embassy_futures::select::{Either, select};
use file_system::{BaseOperations, CharacterDevice, Context, MountOperations, Size};
use io_error::{Kind, Result};
use portable_atomic_util::Arc;
use xila_http::HttpRequestParser;
use zeroize::Zeroizing;

#[derive(Clone, Copy)]
pub(super) enum Connector {
    Plain(&'static network::Manager),
    #[cfg(feature = "transport_layer_security")]
    Tls(&'static network::tls::Service),
}

enum Connection {
    Plain(TcpSocketAdapter),
    #[cfg(feature = "transport_layer_security")]
    Tls(Box<network::tls::Connection>),
}

impl embedded_io::ErrorType for Connection {
    type Error = Kind;
}
impl embedded_io_async::Read for Connection {
    async fn read(&mut self, buffer: &mut [u8]) -> core::result::Result<usize, Kind> {
        match self {
            Self::Plain(socket) => socket.read(buffer).await,
            #[cfg(feature = "transport_layer_security")]
            Self::Tls(connection) => connection.read(buffer).await,
        }
    }
}
impl embedded_io_async::Write for Connection {
    async fn write(&mut self, buffer: &[u8]) -> core::result::Result<usize, Kind> {
        match self {
            Self::Plain(socket) => socket.write(buffer).await,
            #[cfg(feature = "transport_layer_security")]
            Self::Tls(connection) => connection.write(buffer).await,
        }
    }
    async fn flush(&mut self) -> core::result::Result<(), Kind> {
        match self {
            Self::Plain(socket) => socket.flush().await,
            #[cfg(feature = "transport_layer_security")]
            Self::Tls(connection) => connection.flush().await,
        }
    }
}

/// Allocate the TLS handshake future outside the worker frame and free it once connected.
/// The future gives the connection in a box.
#[cfg(feature = "transport_layer_security")]
#[inline(never)]
fn box_tls_connect(
    service: &'static network::tls::Service,
    host: &str,
    port: u16,
) -> Result<core::pin::Pin<Box<impl Future<Output = Result<Box<network::tls::Connection>>>>>> {
    // Reserve both boxes before the handshake. If an allocation failed after it, the
    // open connection would drop without `close`.
    let connection = crate::try_box_uninit()?;
    let place = crate::try_box_uninit()?;
    let timeout = Duration::from_secs(IO_TIMEOUT_SECONDS);
    Ok(Box::into_pin(Box::write(place, async move {
        let connected = service.connect(host, port, timeout).await?;
        Ok(Box::write(connection, connected))
    })))
}

async fn run_request(
    connector: Connector,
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
                Connection::Plain(create_tcp_connection(manager, host, port).await?)
            }
            #[cfg(feature = "transport_layer_security")]
            Connector::Tls(service) => {
                let (host, port) = split_host_port(host, 443);
                Connection::Tls(box_tls_connect(service, host, port)?.await?)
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
    #[cfg(feature = "transport_layer_security")]
    if let Some(Connection::Tls(connection)) = connection.as_mut() {
        connection.close().await;
    }
}

/// The HTTP client device. The constructor selects plain HTTP or verified HTTPS.
pub struct HttpDevice {
    pub(super) connector: Connector,
    pub(super) task_manager: &'static task::Manager,
}

impl BaseOperations for HttpDevice {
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
impl MountOperations for HttpDevice {}
impl CharacterDevice for HttpDevice {}
