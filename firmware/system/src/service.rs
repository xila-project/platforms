//! The services of a product: tasks that run beside the sessions.

use alloc::string::String;

use xila::{executable::ExecutableContext, task::TaskIdentifier};

use crate::{boxed, entry::Entry, entry::Order};

type Context = &'static ExecutableContext;

/// A service: its name, what it needs, and how it starts.
pub struct Service(Entry);

impl Service {
    /// Runs `run` in a task of root with the name of the service.
    pub fn task<F: Future<Output = ()> + 'static>(
        name: &'static str,
        run: impl FnOnce(Context, TaskIdentifier) -> F + 'static,
    ) -> Self {
        Self(Entry::new(Order::Services, name, move |boot| {
            let (start, context) = (boot.start, boot.context());
            boxed(|| async move {
                let started = start.spawn(name, |task| run(context, task)).await;
                if let Err(error) = started {
                    boot.failed(name, &error);
                }
            })
        }))
    }

    /// A service that starts its own tasks. `start` returns when they run.
    pub fn new<F: Future<Output = Result<(), String>> + 'static>(
        name: &'static str,
        start: impl FnOnce(Context, TaskIdentifier) -> F + 'static,
    ) -> Self {
        Self(Entry::new(Order::Services, name, move |boot| {
            let service = start(boot.context(), boot.start.task);
            boxed(|| async move {
                if let Err(error) = service.await {
                    boot.failed(name, &error);
                }
            })
        }))
    }

    pub(crate) fn into_entry(self) -> Entry {
        self.0
    }

    /// The service starts only if the product has a network interface.
    pub fn needs_network(mut self) -> Self {
        self.0.needs_network = true;
        self
    }

    /// The service holds no file, so a shutdown does not stop it. Without this, a
    /// shutdown stops the service before it commits the storage.
    pub fn during_shutdown(mut self) -> Self {
        self.0.order = Order::SystemServices;
        self
    }

    /// The services of the installed packages.
    #[cfg(feature = "services")]
    pub fn packaged() -> Self {
        Self::new("Services", |context, task| async move {
            xila::services::start(context, task)
                .await
                .map(drop)
                .map_err(|error| alloc::format!("{error}"))
        })
    }

    /// Sets the clock from the network. Refuses a date before `oldest_time`, in
    /// seconds since the Unix epoch.
    #[cfg(feature = "network")]
    pub fn network_time(oldest_time: i64) -> Self {
        Self::new("Network time", move |context, task| async move {
            let network = context.network_manager.ok_or("no network")?;
            xila::network::sntp::Service::new(
                context.task_manager,
                network,
                context.time_manager,
                context.virtual_file_system,
                xila::time::Timestamp::from_seconds(oldest_time),
            )
            .start(task)
            .await
            .map(drop)
            .map_err(|error| alloc::format!("{error}"))
        })
        .needs_network()
        .during_shutdown()
    }

    /// Answers multicast DNS queries for `<host name>.local`.
    #[cfg(feature = "multicast-dns")]
    pub fn multicast_dns() -> Self {
        Self::new("Multicast DNS", |context, task| async move {
            let network = context.network_manager.ok_or("no network")?;
            xila::network::multicast_dns::Service::new(
                context.task_manager,
                network,
                context.time_manager,
                context.virtual_file_system,
            )
            .start(task)
            .await
            .map(drop)
            .map_err(|error| alloc::format!("{error}"))
        })
        .needs_network()
        .during_shutdown()
    }
}
