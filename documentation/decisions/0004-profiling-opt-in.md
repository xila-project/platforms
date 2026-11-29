# 0004. Profiling is opt-in tooling; ordinary builds carry no instrumentation

- Status: Accepted
- Date: 2026-10-14
- Source: Recorded (https://github.com/xila-project/core/pull/304)
- Crates: `xila-profiling, xila-drivers-std, xila-native-example`
- Review trigger: a proposed change adds counters, dependencies or hooks to ordinary builds

## Context
Performance work on the native runtime needs measurements. Earlier profiling used
Python scripts.

## Decision
Profiling is opt-in: no profiling work, dependencies, counters or hooks in
ordinary native, Wasm or embedded builds (core#303). core#304 replaced the Python
profiling scripts with the Rust tool in `tools/profiling` (`xila-profiling`) and
added an optimized profiling build profile. The `profiling` and `heaptrack`
features of the drivers are off by default, and the Linux-only instrumentation
compiles out on other targets. AGENTS.md and `tools/profiling/README.md`
document the workflow: recorder scenarios, `build:profiling`, samply or perf for
CPU, heaptrack for the heap.

## Impact on the design priorities
RAM, flash memory, CPU time: zero cost in ordinary builds; that is the point of
the decision. Maintainability: one Rust tool instead of Python scripts.
Security and stability: measurements stay out of shipped binaries.

## Alternatives that were rejected
Always-on lightweight counters. Rejected in core#303: any cost in ordinary
builds is not acceptable. Python profiling scripts. Rejected in core#304 for a
Rust tool on the existing toolchain.

## Consequences
Optimization requests follow the AGENTS.md workflow: baseline first, same
inputs, then the instrumented build.

## References
- https://github.com/xila-project/core/issues/303.
- https://github.com/xila-project/core/pull/304.
- `tools/profiling/README.md`, `AGENTS.md` (Optimization and Profiling).
