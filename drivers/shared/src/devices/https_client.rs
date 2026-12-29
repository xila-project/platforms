use super::{
    http_device::{Connector, HttpDevice},
    http_exchange::IO_TIMEOUT_SECONDS,
};
use core::{num::NonZeroUsize, time::Duration};
use io_error::{Kind, Result};
use network::tls::{Connection, Service, TrustPolicy};

/// The verified HTTPS client device.
pub type HttpsClientDevice = HttpDevice<&'static Service>;

impl Connector for &'static Service {
    type Connection = Connection;
    const DEFAULT_PORT: u16 = 443;
    async fn open_connection(self, host: &str, port: u16) -> Result<Connection> {
        self.connect(host, port, Duration::from_secs(IO_TIMEOUT_SECONDS))
            .await
    }
    async fn end_connection(mut connection: Connection) {
        connection.close().await;
    }
}

impl HttpsClientDevice {
    pub const fn new(service: &'static Service, task_manager: &'static task::Manager) -> Self {
        Self {
            connector: service,
            task_manager,
        }
    }

    /// The TLS service of this device. Other devices share its connection slots.
    pub const fn service(&self) -> &'static Service {
        self.connector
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
