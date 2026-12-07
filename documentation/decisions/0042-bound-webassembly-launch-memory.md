# 0042. Set WebAssembly launch limits per board

- Status: Accepted
- Date: 2026-12-07
- Source: Recorded (https://github.com/xila-project/platforms/issues/250)
- Crates: xila-firmware-espressif and Espressif board crates
- Review trigger: measurements of contiguous heap and simultaneous guest launches

## Context

The source buffer, reserved linear memory and interpreter use board heap at
different stages of launch. The boards have different amounts of internal SRAM
and some can add external PSRAM to the heap at boot.

## Decision

Use the following limits when the board mounts the WebAssembly runner.
The growth allowance applies to guests that omit a memory maximum.

| Board | Source limit | Linear memory limit | Growth allowance |
| --- | ---: | ---: | ---: |
| WT32-SC01 with registered PSRAM | 512 KiB | 512 KiB | 16 KiB |
| WT32-SC01 Plus with registered PSRAM | 512 KiB | 512 KiB | 128 KiB |
| ESP32-P4 Function EV Board with registered PSRAM | 2 MiB | 4 MiB | 256 KiB |
| ESP32-S3 QEMU | 64 KiB | 128 KiB | 64 KiB |
| ESP32-C6 QEMU and physical boards without registered PSRAM | 64 KiB | 96 KiB | 16 KiB |

Each internal-memory limit uses at most half of the 192 KiB heap on the
WT32-SC01. The ESP32-S3 QEMU profile allows a
one-page guest to grow by one standard page. The WT32-SC01 Plus limit
allows the largest 256 KiB linear memory declaration of the bundled guests
recorded in Applications decision 0015. The ESP32-P4 limits use a small
part of its 32 MiB external heap. These limits are starting values.

## Impact on the design priorities

- RAM: each launch caps the source buffer and linear memory. These caps
  apply independently of the memory in use by other guests.
- Flash memory: the firmware links the configured runner only with the
  `wasm` feature.
- CPU time: firmware selects the runner once at startup.
- Security and stability: launching a guest fails if its source or initial
  linear memory exceeds the limit, or if the reservation fails.
- Maintainability: each board sets its policy where it registers its heap.

## Alternatives that were rejected

Using the native and browser defaults on every board would permit a
source buffer or linear memory block larger than the embedded heap.

## Consequences

The WT32-SC01 Plus enables the `wasm` feature by default. The other
Espressif boards can opt in. Native and browser examples use the Applications
defaults. The Arduino Nano 33 BLE does not mount a runner. Measurements of
startup peaks, allocation placement and simultaneous launches remain in issue
#250.
