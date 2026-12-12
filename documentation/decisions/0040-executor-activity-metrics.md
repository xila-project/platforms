# 0040. Task and executor activity metrics in platform examples

- Status: Accepted
- Date: 2026-12-02
- Source: Recorded (https://github.com/xila-project/platforms/pull/312)
- Crates: `xila-native-example`, `xila-firmware-espressif`, `xila-nano-33-ble-example`, `xila-wasm-example`
- Review trigger: a firmware image approaches its partition limit

## Context

Load displays need comparable measurements across platforms. Core measures
task polls. Each platform executor controls its own wait for work.

## Decision

Enable Core task metrics in the native examples, the shared Espressif
firmware and the Nano 33 BLE example. Create the idle measurement hook on
the executor thread before spawner registration. Measure the wait for work
between polls. Start the Nano 33 BLE clock before the executor so the first
measurement uses the initialized clock.

The browser also measures the wait between polls. Schedule polls as promise
microtasks, as the previous executor did. Keep the idle guard between
callbacks. Enable the hook with the browser driver's `task_metrics` feature.

## Impact on the design priorities

Core allocates the executor counters once at startup. The wait and poll
paths allocate no memory for these counters. The counters read the monotonic
clock on each measured interval. The pull request records the firmware image
sizes for the WT32-SC01 Plus and the Nano 33 BLE. The browser pull request
records the size of the WebAssembly binary.

## Alternatives that were rejected

The host profiling counters use Linux thread CPU time. They serve
development measurements and cannot provide a portable load display.

## Consequences

The example systems can report cumulative task busy time and executor idle
time. Core removes the idle hook when task metrics are disabled. The Linux
`profiling` feature remains opt-in as specified in decision 0004.

## References

- [Browser executor idle time](https://github.com/xila-project/platforms/issues/317)

- [Decision 0004](0004-profiling-opt-in.md)
- [Core task metrics](https://github.com/xila-project/core/blob/e1611c3e6d3c3b6fb7c4dbf450bbad6635b8c684/subsystems/task/src/metrics.rs)
