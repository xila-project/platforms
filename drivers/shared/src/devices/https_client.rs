use super::{
    http_common::TcpSocketAdapter,
    http_device::{Connector, HttpDevice, TlsClient},
    http_exchange::IO_TIMEOUT_SECONDS,
};
use alloc::boxed::Box;
use core::{num::NonZeroUsize, time::Duration};
use io_error::{Kind, Result};
use network::tls::{Connection, Service, TrustPolicy};

/// The open connection of a device with the HTTPS client.
pub enum SecureConnection {
    Plain(TcpSocketAdapter),
    Tls(Box<Connection>),
}

impl From<TcpSocketAdapter> for SecureConnection {
    fn from(socket: TcpSocketAdapter) -> Self {
        Self::Plain(socket)
    }
}

impl embedded_io::ErrorType for SecureConnection {
    type Error = Kind;
}
impl embedded_io_async::Read for SecureConnection {
    async fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        match self {
            Self::Plain(socket) => socket.read(buffer).await,
            Self::Tls(connection) => connection.read(buffer).await,
        }
    }
}
impl embedded_io_async::Write for SecureConnection {
    async fn write(&mut self, buffer: &[u8]) -> Result<usize> {
        match self {
            Self::Plain(socket) => socket.write(buffer).await,
            Self::Tls(connection) => connection.write(buffer).await,
        }
    }
    async fn flush(&mut self) -> Result<()> {
        match self {
            Self::Plain(socket) => socket.flush().await,
            Self::Tls(connection) => connection.flush().await,
        }
    }
}

impl TlsClient for &'static Service {
    type Connection = SecureConnection;
    async fn connect(self, host: &str, port: u16) -> Result<SecureConnection> {
        let connection = box_tls_connect(self, host, port)?.await?;
        Ok(SecureConnection::Tls(connection))
    }
    async fn close(connection: &mut SecureConnection) {
        // Dropping a plain HTTP socket aborts it, which needs no more work.
        if let SecureConnection::Tls(connection) = connection {
            connection.close().await;
        }
    }
}

/// Allocate the TLS handshake future outside the worker frame and free it once connected.
/// The future gives the connection in a box.
#[inline(never)]
fn box_tls_connect(
    service: &'static Service,
    host: &str,
    port: u16,
) -> Result<core::pin::Pin<Box<impl Future<Output = Result<Box<Connection>>>>>> {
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

impl HttpDevice<&'static Service> {
    pub const fn new_https(
        service: &'static Service,
        task_manager: &'static task::Manager,
    ) -> Self {
        Self {
            connector: Connector::Tls(service),
            task_manager,
        }
    }

    /// The TLS service of this device, when it uses HTTPS. Other devices share its connection slots.
    pub const fn service(&self) -> Option<&'static Service> {
        match self.connector {
            Connector::Tls(service) => Some(service),
            Connector::Plain(_) => None,
        }
    }

    /// Configure verified HTTPS using the hexadecimal publisher public key.
    pub fn configure_https(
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
        Ok(Self::new_https(
            manager.configure_tls(policy, slots)?,
            task_manager,
        ))
    }
}
