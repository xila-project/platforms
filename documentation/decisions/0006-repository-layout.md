# 0006. Repository layout: one driver crate per backend family

- Status: Accepted
- Date: 2026-10-27
- Source: Recorded (https://github.com/xila-project/platforms/pull/1)
- Crates: `all`
- Review trigger: a new backend does not fit a single driver crate

## Context
Platforms assembles the Xila runtimes. It needs one place per hardware or host
backend, and one place for the code that several backends share. The repository
was created on 2026-10-27. The move brought the backends and the runtime
compositions out of Core. It also brought the seed-image tooling, the firmware
simulator, the profiling tools, the Wokwi files, the Docker image and the
browser demo (platforms#1).

## Decision
The repository keeps one driver crate per backend family under `drivers/`:
`espressif`, `nordic`, `native`, `wasm`, `std` and `headless`. Code that several
backends share lives in `drivers/shared`. Runtime assemblies live in `examples/`
(`native`, `wasm`, `boards/`, `nano_33_ble`), shared firmware code lives in
`firmware/`, and host-side tools live in `tools/`. A new backend or board gets
its own crate or folder instead of a Cargo feature in an existing crate.

## Impact on the design priorities
RAM, flash memory, CPU time: no runtime cost. Security and stability: one crate
per backend keeps the dependency graphs small and reviewable. Maintainability:
a new board or backend never changes the code of the others. Not measured.

## Alternatives that were rejected
One crate with Cargo features per backend. Features exclude each other and hide
the real dependency graph. The Espressif restructure (0023) confirmed the cost.

## Consequences
Adding a board means adding a folder under `examples/boards/` with a `build:`
task and one CI entry. Driver code that two backends need moves to
`drivers/shared` on purpose.

## References
- https://github.com/xila-project/platforms/pull/1.
- `drivers/`, `examples/`, `firmware/`, `tools/` in this repository.
