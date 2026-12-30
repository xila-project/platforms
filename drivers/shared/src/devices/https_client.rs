use super::http_device::{Connector, HttpDevice};
use core::num::NonZeroUsize;
use io_error::{Kind, Result};
use network::tls::{Service, TrustPolicy};

impl HttpDevice {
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
