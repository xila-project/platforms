#![cfg(all(target_arch = "wasm32", feature = "task_metrics"))]

use core::time::Duration;
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
use task::{Manager, metrics::ExecutorMetricsSlot};
use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};

wasm_bindgen_test_configure!(run_in_browser);
drivers_wasm::memory::instantiate_global_allocator!();

static MANAGER: Manager = Manager::new();
static IDLE_SAMPLES: Signal<CriticalSectionRawMutex, (Option<u64>, Option<u64>)> = Signal::new();

fn idle_nanoseconds() -> Option<u64> {
    let mut executors = [ExecutorMetricsSlot::default()];
    let sample = MANAGER.sample_metrics(&mut executors, &mut []).unwrap();
    assert_eq!(sample.executor_count, 1);
    executors[0].metrics().unwrap().idle_nanoseconds
}

#[embassy_executor::task]
async fn wait_for_timer() {
    let before = idle_nanoseconds();
    task::sleep(Duration::from_millis(25)).await;
    IDLE_SAMPLES.signal((before, idle_nanoseconds()));
}

#[wasm_bindgen_test]
async fn executor_idle_time_grows_during_timer_wait() {
    drivers_wasm::executor::instantiate_static_executor!().start(|spawner| {
        MANAGER.register_spawner(spawner).unwrap();
        spawner.spawn(wait_for_timer().unwrap());
    });

    let (before, after) = IDLE_SAMPLES.wait().await;
    let before = before.expect("executor must report idle time on its first poll");
    let after = after.expect("executor must report idle time after the timer wakes it");
    assert!(
        after > before,
        "idle time did not grow: {before} -> {after}"
    );
}
