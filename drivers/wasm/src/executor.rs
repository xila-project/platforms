use core::cell::OnceCell;
use embassy_executor::{Spawner, raw};
use js_sys::Promise;
#[cfg(feature = "task_metrics")]
use task::metrics::{ExecutorActivity, IdleGuard};
use wasm_bindgen::{JsValue, closure::Closure};

struct WakeContext {
    promise: Promise,
    callback: OnceCell<Closure<dyn FnMut(JsValue)>>,
}

#[unsafe(export_name = "__pender")]
fn pend(context: *mut ()) {
    // SAFETY: start supplies a pointer to a static WakeContext and installs
    // its callback before it lets the spawner queue work.
    let context = unsafe { &*context.cast::<WakeContext>() };
    // Only `start` gives out a spawner, after it installs the callback.
    if let Some(callback) = context.callback.get() {
        let _ = context.promise.then(callback);
    }
}

/// Schedule executor polls as JavaScript promise microtasks.
///
/// Without cross-origin isolation, the browser reduces the precision of
/// `performance.now()` to about 100 microseconds. Short polls can measure zero.
pub struct Executor {
    wake: WakeContext,
    inner: Option<raw::Executor>,
    #[cfg(feature = "task_metrics")]
    activity: Option<ExecutorActivity>,
    #[cfg(feature = "task_metrics")]
    idle: Option<IdleGuard>,
}

impl Default for Executor {
    fn default() -> Self {
        Self::new()
    }
}

impl Executor {
    pub fn new() -> Self {
        Self {
            wake: WakeContext {
                promise: Promise::resolve(&JsValue::UNDEFINED),
                callback: OnceCell::new(),
            },
            inner: None,
            #[cfg(feature = "task_metrics")]
            activity: None,
            #[cfg(feature = "task_metrics")]
            idle: None,
        }
    }

    /// Run `initialize` with the spawner, then poll queued tasks from the
    /// JavaScript event loop.
    pub fn start(&'static mut self, initialize: impl FnOnce(Spawner)) {
        // Create the raw executor once the wake context has a stable address.
        let wake = &self.wake;
        let executor = &*self.inner.insert(raw::Executor::new(
            core::ptr::from_ref(wake).cast_mut().cast(),
        ));
        let spawner = executor.spawner();
        #[cfg(feature = "task_metrics")]
        let (activity, idle) = (
            &*self.activity.insert(ExecutorActivity::new(spawner)),
            &mut self.idle,
        );

        wake.callback.get_or_init(|| {
            Closure::new(move |_| {
                #[cfg(feature = "task_metrics")]
                drop(idle.take());

                // SAFETY: the promise schedules the poll after the current
                // JavaScript callback returns, even if a task wakes here.
                unsafe { executor.poll() };

                #[cfg(feature = "task_metrics")]
                {
                    *idle = Some(activity.begin_idle());
                }
            })
        });
        initialize(spawner);
    }
}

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
