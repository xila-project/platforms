use super::{
    http_common::{TcpSocketAdapter, create_tcp_connection},
    http_device::{Connector, HttpDevice},
};
use io_error::Result;

/// The plain HTTP client device.
pub type HttpClientDevice = HttpDevice<&'static network::Manager>;

impl Connector for &'static network::Manager {
    type Connection = TcpSocketAdapter;
    const DEFAULT_PORT: u16 = 80;
    async fn open_connection(self, host: &str, port: u16) -> Result<TcpSocketAdapter> {
        create_tcp_connection(self, host, port).await
    }
    // The drop aborts the connection. HTTP does not reuse a connection, and an
    // abort frees the buffers at once.
    async fn end_connection(_: TcpSocketAdapter) {}
}

impl HttpClientDevice {
    pub const fn new(
        network_manager: &'static network::Manager,
        task_manager: &'static task::Manager,
    ) -> Self {
        Self {
            connector: network_manager,
            task_manager,
        }
    }
}
