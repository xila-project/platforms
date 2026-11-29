# 0027. The WT32-SC01 Plus mounts the WebAssembly runner

- Status: Accepted
- Date: 2026-11-23
- Source: Recorded (https://github.com/xila-project/platforms/pull/180)
- Crates: `xila-firmware-espressif, xila-board-wt32-sc01-plus`
- Review trigger: the WT32-SC01 enables the `wasm` feature (platforms#197), a board without PSRAM mounts the runner, or the guest memory placement or translation mode changes

## Context
The Espressif firmware can run WebAssembly guests next to native executables.
The runner costs flash and heap. The boards differ in internal SRAM and PSRAM.

## Decision
`firmware/espressif` carries an optional `wasm` Cargo feature. When it is on,
the firmware mounts `/applications/executables/wasm` on the persistent
LittleFS storage partition (platforms#180). The WT32-SC01 Plus enables the
feature (platforms#180). The WT32-SC01 does not enable it. platforms#197 adds
it. Translation is lazy by default; `--translation eager` overrides it at run
time. Allocations of 4096 bytes or more go to the PSRAM region first. Smaller
allocations go to the internal SRAM heap first (platforms#180). The seed image
`image:wt32-sc01-plus` carries the WebAssembly bundles (platforms#180). The
seed image `image:wt32-sc01` carries native shortcuts only (platforms#194).

## Impact on the design priorities
Flash memory: the runner adds about 954 KiB to the WT32-SC01 Plus firmware
(platforms#180). RAM: lazy translation keeps 24 to 39 KiB of internal SRAM
free on that board. Eager translation saturates the 256 KiB heap instead
(platforms#180). CPU time: lazy translation cuts the peak heap by 111 to
213 KiB (platforms#180). Stability: the conflict-safe mount keeps the native
and WebAssembly executables apart. Maintainability: one feature flag and one
mount path.

## Alternatives that were rejected
Eager translation by default. Rejected: it fills the internal SRAM heap on the
WT32-SC01 Plus and spills small allocations into PSRAM (platforms#180). Guest
memory on the internal heap only. Rejected: one guest linear memory needs
about 1 MiB (platforms#180).

## Consequences
A board that mounts the runner needs PSRAM for the large allocations. Only the
WT32-SC01 Plus mounts the runner.

## References
- https://github.com/xila-project/platforms/pull/180.
- https://github.com/xila-project/platforms/pull/194.
- https://github.com/xila-project/platforms/pull/197, planned for the WT32-SC01.
