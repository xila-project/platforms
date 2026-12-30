use super::http_device::{Connector, HttpDevice, TlsClient};

impl<T: TlsClient> HttpDevice<T> {
    pub const fn new_http(
        network_manager: &'static network::Manager,
        task_manager: &'static task::Manager,
    ) -> Self {
        Self {
            connector: Connector::Plain(network_manager),
            task_manager,
        }
    }
}
