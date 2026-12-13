//! The Cortex-M executor of `drivers/shared`, on core 0.

pub use drivers_shared::executor::cortex_m::Executor;

/// Share the static storage of the executor with the other drivers.
#[doc(hidden)]
pub use drivers_shared as __shared;

#[macro_export]
macro_rules! instantiate_static_executor {
    () => {
        $crate::executor::__shared::instantiate_static_executor!($crate::executor::Executor)
    };
}

pub use instantiate_static_executor;
