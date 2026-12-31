//! The graphics of a product.

use alloc::boxed::Box;

use xila::{graphics, log, task};

use crate::{Managers, Start, entry::Boot};
#[cfg(feature = "boot-splash")]
use crate::{
    boxed,
    entry::{Entry, Order},
};

/// Gives `manager` to the programs and starts the task that draws.
pub async fn run(start: Start, manager: graphics::Manager) -> &'static graphics::Manager {
    let manager: &'static graphics::Manager = Box::leak(Box::new(manager));
    graphics::set_ffi_manager(manager);
    start
        .spawn("Graphics", |_| async {
            if let Err(error) = manager.r#loop(task::Manager::sleep).await {
                log::error!("The graphics stopped: {error}");
            }
        })
        .await
        .expect("Failed to spawn the graphics task");
    manager
}

/// Waits for the manager, then restores the saved appearance.
pub(crate) async fn start(
    boot: &mut Boot,
    manager: impl Future<Output = Option<&'static graphics::Manager>>,
) {
    let Some(manager) = manager.await else {
        return;
    };
    boot.graphics = Some(manager);
    let Managers {
        virtual_file_system,
        task,
        ..
    } = *boot.start;
    graphics::appearance::restore_appearance(manager, virtual_file_system, task).await;
    #[cfg(feature = "boot-splash")]
    match xila::bootsplash::Bootsplash::new(manager).await {
        // The desk replaces the splash screen.
        Ok(splash) => boot
            .system
            .entries
            .push(Entry::new(Order::EndOfSplash, "", move |_| {
                boxed(|| async move {
                    if let Err(error) = splash.stop(manager).await {
                        log::warning!("Cannot stop the splash screen: {error:?}");
                    }
                })
            })),
        Err(error) => log::warning!("Cannot start the splash screen: {error:?}"),
    }
}
