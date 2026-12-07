# 0043. Set WebAssembly launch limits per board

- Status: Accepted. Supersedes record 0034.
- Date: 2026-12-07
- Source: Recorded (https://github.com/xila-project/platforms/issues/250)
- Crates: xila-firmware-espressif and Espressif board crates
- Review trigger: measurements of contiguous heap and simultaneous guest launches

## Context

The source buffer, reserved linear memory and interpreter use board heap at
different stages of launch. The boards have different amounts of internal SRAM
and some can add external pseudo-static random-access memory (PSRAM) to the
heap at boot. QEMU is the system emulator used for the ESP32-S3 and ESP32-C6
examples.

## Decision

Use the following limits when the board mounts the WebAssembly runner.
The growth allowance applies to guests that omit a memory maximum.

| Board | Source limit | Linear memory limit | Growth allowance | Elements per table |
| --- | ---: | ---: | ---: | ---: |
| WT32-SC01 with registered PSRAM | 512 KiB | 512 KiB | 16 KiB | 4,096 |
| WT32-SC01 Plus with registered PSRAM | 512 KiB | 1,280 KiB | 128 KiB | 4,096 |
| ESP32-P4 Function EV Board with registered PSRAM | 2 MiB | 4 MiB | 256 KiB | 16,384 |
| ESP32-S3 QEMU | 64 KiB | 128 KiB | 64 KiB | 1,024 |
| ESP32-C6 QEMU and physical boards without registered PSRAM | 64 KiB | 96 KiB | 16 KiB | 1,024 |

The source and linear memory limits for the internal-memory profile each
use at most half of the 192 KiB heap on the WT32-SC01. The ESP32-S3 QEMU
profile allows a one-page guest to grow by one standard page. A Rust guest
built with default linker settings can start with 17 pages (1,114,112 bytes).
The WT32-SC01 Plus has 2 MiB of PSRAM. Its 1,280 KiB cap admits that initial
memory. The cap itself adds no reservation. The guest declaration and its
growth allowance determine the reservation within the cap.

Use a lower table element limit when there is no PSRAM. Each table uses
heap as the guest allocates or grows it. In the 7 December 2026 release
build of the ten guest modules, Weather had the largest table at 223
elements. The ESP32-P4 limits use a small part of its 32 MiB external heap.
These limits are starting values.

## Impact on the design priorities

- RAM: each launch caps the source buffer, linear memory and each table. These caps
  apply independently of the memory in use by other guests.
- Flash memory: the firmware links the configured runner only with the
  `wasm` feature.
- CPU time: firmware selects the runner once at startup.
- Security and stability: launching a guest fails if its source or initial
  linear memory exceeds the limit, if a table starts above its limit, or if a
  reservation fails. Table growth beyond its limit returns `-1`.
- Maintainability: each board sets its policy where it registers its heap.

## Alternatives that were rejected

Using the native and browser defaults on every board would permit a
source buffer or linear memory block larger than the embedded heap.

## Consequences

The WT32-SC01 Plus enables the `wasm` feature by default. The classic
WT32-SC01 limits apply when [#197](https://github.com/xila-project/platforms/pull/197)
enables `wasm` on that board. Other Espressif boards can opt in. Native and
browser examples use the Applications defaults. The Arduino Nano 33 BLE
does not mount a runner.

After [Applications #367](https://github.com/xila-project/applications/pull/367)
merges, run `cargo update -p xila-wasm` in Platforms and rebuild with
`--locked` before merging [#356](https://github.com/xila-project/platforms/pull/356).
Then rebase #197 and configure the classic board's `wasm_runner` field.

Of the ten published packages, only Synth and Pixel Painter fit the 64 KiB
source limit. The local release build measured 55,241 bytes for Synth and
65,179 bytes for Pixel Painter. Digits starts with 149,296 bytes of linear
memory, above the 96 KiB limit. The classic
WT32-SC01 seed in [#197](https://github.com/xila-project/platforms/pull/197)
includes Weather, Digits and Calculator. The runner refuses all three on
boards without registered PSRAM.

The limits have no hardware measurements yet. Issue #250 tracks startup
peaks, allocation placement and simultaneous launches.
