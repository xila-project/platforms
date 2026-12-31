//! The network of a product and its clients.

use alloc::boxed::Box;

use drivers_shared::devices::{HttpDevice, TlsClient};
use xila::{io_error::Result, network};

use crate::{
    Device, Start, boxed, device,
    entry::{Entry, Order},
};

/// The network after its start.
#[derive(Clone, Copy)]
pub struct Network {
    pub manager: &'static network::Manager,
    /// Whether an interface exists. Without one, the clients are there, but the
    /// programs and the services get no network.
    pub has_interface: bool,
}

/// The network clients that programs open in `/devices/network`: HTTP, and TCP and
/// MQTT with their features.
pub struct Clients {
    #[cfg(not(target_os = "none"))]
    verified: bool,
    pub(crate) entry: Entry,
}

impl Clients {
    /// Clients without encryption.
    pub fn plain() -> Self {
        Self {
            #[cfg(not(target_os = "none"))]
            verified: false,
            entry: entry(async |start, manager| {
                mount_http::<core::convert::Infallible>(start, manager).await?;
                #[cfg(feature = "mqtt")]
                mount_mqtt(start, mqtt(start, manager)).await?;
                Ok(())
            }),
        }
    }

    /// Clients that also have TLS: `/devices/network/https_client`, and MQTT.
    ///
    /// `publisher_key` verifies the list of trusted authorities. `oldest_time` is
    /// the earliest date to accept, in seconds since the Unix epoch. At most
    /// `connections` are open at the same time.
    #[cfg(feature = "transport_layer_security")]
    pub fn verified(
        publisher_key: impl AsRef<str> + 'static,
        oldest_time: u64,
        connections: core::num::NonZeroUsize,
    ) -> Self {
        Self {
            #[cfg(not(target_os = "none"))]
            verified: true,
            // One type for both HTTP devices, thus one copy of the request worker.
            entry: entry(async move |start, manager| {
                mount_http::<&'static network::tls::Service>(start, manager).await?;
                #[cfg(feature = "mqtt")]
                let mut mqtt = mqtt(start, manager);
                match HttpDevice::configure_https(
                    manager,
                    start.task_manager,
                    publisher_key.as_ref(),
                    Some(oldest_time),
                    connections,
                ) {
                    Ok(client) => {
                        #[cfg(feature = "mqtt")]
                        if let Some(service) = client.service() {
                            mqtt = mqtt.with_tls(service);
                        }
                        let client = Box::leak(Box::new(client));
                        device::mount(start, Device::new("/devices/network/https_client", client))
                            .await?;
                    }
                    Err(error) => {
                        xila::log::warning!("HTTPS: cannot configure the trust store ({error})");
                    }
                }
                #[cfg(feature = "mqtt")]
                mount_mqtt(start, mqtt).await?;
                Ok(())
            }),
        }
    }

    /// The paths of the clients, for the plan.
    #[cfg(not(target_os = "none"))]
    pub(crate) fn paths(&self) -> impl Iterator<Item = &'static str> {
        [
            Some("/devices/network/http_client"),
            cfg!(feature = "tcp_client_device").then_some("/devices/network/tcp_client"),
            cfg!(feature = "mqtt").then_some("/devices/network/mqtt_client"),
            self.verified.then_some("/devices/network/https_client"),
        ]
        .into_iter()
        .flatten()
    }
}

fn entry(
    mount: impl AsyncFnOnce(Start, &'static network::Manager) -> Result<()> + 'static,
) -> Entry {
    Entry::new(Order::NetworkClients, "the network clients", |boot| {
        boxed(|| async {
            let Some(network) = boot.network else {
                return;
            };
            if let Err(error) = mount(boot.start, network.manager).await {
                boot.failed("the network clients", &error);
            }
        })
    })
}

async fn mount_http<Tls: TlsClient + 'static>(
    start: Start,
    manager: &'static network::Manager,
) -> Result<()> {
    let client = Box::leak(Box::new(HttpDevice::<Tls>::new_http(
        manager,
        start.task_manager,
    )));
    device::mount(start, Device::new("/devices/network/http_client", client)).await?;
    // Core mounts the raw TCP client with mode 0660 (Core decision 0399).
    #[cfg(feature = "tcp_client_device")]
    network::tcp_client::TcpClientDevice::new(manager, start.task_manager)
        .mount(start.virtual_file_system, start.task)
        .await?;
    Ok(())
}

#[cfg(feature = "mqtt")]
fn mqtt(start: Start, manager: &'static network::Manager) -> network::mqtt::MqttClientDevice {
    network::mqtt::MqttClientDevice::new(
        manager,
        start.task_manager,
        network::mqtt::Configuration::DEFAULT,
    )
}

#[cfg(feature = "mqtt")]
async fn mount_mqtt(start: Start, client: network::mqtt::MqttClientDevice) -> Result<()> {
    let client = Box::leak(Box::new(client));
    device::mount(start, Device::new("/devices/network/mqtt_client", client)).await
}
