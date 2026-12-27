//! A WebAssembly guest reads executor and task metrics through the
//! `xila_v1.task_metrics` import.
//!
//! The native example enables `xila-wasm/task_metrics`. Without that feature
//! the import answers status 3 (unavailable) and guests get no metrics.
#![cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
#![allow(clippy::disallowed_types, reason = "host-only test")]

testing_support::instantiate_global_allocator!();

// Its C symbols are necessary to link the graphics library.
#[cfg(windows)]
use drivers_std as _;

use std::num::NonZeroU32;

use wasm::{GlobalStore, WasiContext, add_task_metrics_to_linker, execution::run};
use wasmi::{Config, Engine, Linker, Module, Store};
use xila::task;

/// `xila_task_metrics::STATUS_SUCCESS`: the host wrote the records.
const STATUS_SUCCESS: i32 = 0;
/// `xila_task_metrics::STATUS_UNAVAILABLE`: metrics are off in this build.
const STATUS_UNAVAILABLE: i32 = 3;

/// The guest module in text form, compiled to [`GUEST_BINARY`]. It calls the
/// import once with the record version 1 and in-bounds buffers, and stores the
/// returned status at offset 0. The buffers are: status 0, header 16, executor
/// records 64 (capacity 4), task records 256 (capacity 8).
///
/// ```wat
/// (module
///     (import "xila_v1" "task_metrics"
///         (func $metrics (param i32 i32 i32 i32 i32 i32) (result i32)))
///     (memory (export "memory") 1)
///     (func (export "_start")
///         i32.const 0
///         i32.const 1
///         i32.const 16 i32.const 64 i32.const 4
///         i32.const 256 i32.const 8
///         call $metrics
///         i32.store))
/// ```
const GUEST_BINARY: [u8; 107] = [
    0, 97, 115, 109, 1, 0, 0, 0, 1, 14, 2, 96, 6, 127, 127, 127, 127, 127, 127, 1, 127, 96, 0, 0,
    2, 24, 1, 7, 120, 105, 108, 97, 95, 118, 49, 12, 116, 97, 115, 107, 95, 109, 101, 116, 114,
    105, 99, 115, 0, 0, 3, 2, 1, 1, 5, 3, 1, 0, 1, 7, 19, 2, 6, 109, 101, 109, 111, 114, 121, 2, 0,
    6, 95, 115, 116, 97, 114, 116, 0, 1, 10, 25, 1, 23, 0, 65, 0, 65, 1, 65, 16, 65, 192, 0, 65, 4,
    65, 128, 2, 65, 8, 16, 0, 54, 2, 0, 11,
];

#[task::test]
async fn guest_receives_executor_metrics() {
    let standard = testing::initialize(false, false).await;
    let context = standard.context;
    let task = context.task_manager.get_current_task_identifier().await;
    let mut config = Config::default();
    config.consume_fuel(true);
    let engine = Engine::new(&config);
    let mut linker = Linker::new(&engine);
    add_task_metrics_to_linker(&mut linker).unwrap();
    let module = Module::new(&engine, GUEST_BINARY).unwrap();
    let mut store = Store::new(
        &engine,
        GlobalStore {
            resource_limits: Default::default(),
            control: Default::default(),
            context,
            pending: None,
            task_metrics: Default::default(),
            graphics: wasm::graphics::GraphicsState::new(context.graphics_manager),
            wasi: WasiContext {
                files: Default::default(),
                next_fd: 3,
                arguments: vec![],
                environment: vec![],
                task,
                prestats: Default::default(),
                exit_code: None,
            },
        },
    );
    store.set_fuel(10_000).unwrap();
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let start = instance.get_typed_func::<(), ()>(&store, "_start").unwrap();
    run(&mut store, start, NonZeroU32::new(10_000).unwrap())
        .await
        .unwrap();

    let memory = instance.get_memory(&store, "memory").unwrap();
    let bytes = memory.data(&store);
    let word = |offset: usize| u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap());
    let half = |offset: usize| u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
    let status = half(0) as i32;
    assert_ne!(
        status, STATUS_UNAVAILABLE,
        "the import answered unavailable: the task_metrics feature is off"
    );
    assert_eq!(status, STATUS_SUCCESS);
    // Default guests receive executor totals. Per-task records require the
    // launcher grant, so this guest has no task records.
    // The snapshot header at offset 16: timestamp, executor count, task count,
    // record version.
    let (timestamp, executors, tasks) = (word(16), half(24), half(28));
    assert!(timestamp > 0 && executors >= 1 && tasks == 0);
    assert_eq!(word(32), 1);
    // The first executor record at offset 64 is 32 bytes: identifier, busy,
    // idle, sample clock. Its clock value is set and not after the header's.
    assert_eq!(word(64), 0);
    assert!(word(64 + 24) > 0 && word(64 + 24) <= timestamp);
}
