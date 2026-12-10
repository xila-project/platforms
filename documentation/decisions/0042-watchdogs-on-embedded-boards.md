# 0042. Use a hardware watchdog on each embedded board

- Status: Accepted
- Date: 2026-12-07
- Source: Recorded ([Platforms #360](https://github.com/xila-project/platforms/issues/360))
- Crates: `xila-firmware-espressif`, `xila-drivers-espressif`, `xila-drivers-nordic`, `xila-nano-33-ble-example`
- Review trigger: A normal operation approaches three quarters of its board's watchdog timeout, or two consecutive passes delay a feed.

## Context

Core supervises executor passes. Platforms must choose a timer and a timeout
for each board. A timeout that is too short can reset the board during storage
work. A timeout that is too long delays recovery from a stalled executor.

## Decision

Use the watchdog in timer group 1 on Espressif boards. This leaves timer group
0 to the existing time driver or Wi-Fi driver and leaves the real-time clock
peripheral with its driver. Use the dedicated watchdog on the Nano 33 BLE. It
keeps running while the processor sleeps and pauses during a debug halt.

The firmware waits for the supervisor's first poll before storage and device
setup. The firmware reports status through the read-only `/devices/watchdog`
node.

| Board | Default | Timeout |
|---|---|---:|
| ESP32-C6 QEMU | On | 30 s |
| ESP32-S3 QEMU | On | 30 s |
| ESP32-P4 Function EV Board | Off | 30 s |
| WT32-SC01 | On | 30 s |
| WT32-SC01 Plus | On | 60 s |
| Nano 33 BLE | Off | 30 s |

Leave the Nano 33 BLE watchdog off by default. A 1200-baud touch enters
the Arduino bootloader through a software reset. The nRF52840 watchdog
continues to count across the reset, and the bootloader does not feed it.
It can reset the board about 22.5 to 30 s after the touch if the supervisor
was feeding normally. This can interrupt a firmware write. Platforms #363
tracks bootloader-safe supervision.

Leave the ESP32-P4 watchdog off by default until a hardware test confirms
that it works. The local driver applies the watchdog configuration update
strobe that esp-hal 1.2.2 omits for this chip. Platforms #364 tracks the
hardware tests and removal of the workaround.

The 30 s timeout is an initial recovery target. LittleFS format writes the initial root directory metadata and superblock
entry to blocks 0 and 1. The firmware then mounts the file system and
initializes the system directories. The WT32-SC01 Plus uses 60 s so its separate 30 s
Wi-Fi startup watchdog can fire first. The resulting 45 s executor pass
budget gives Wi-Fi startup 15 s of margin. This margin is calculated from
the configured timeouts and awaits hardware measurements.

A 30 s watchdog requires passes shorter than 22.5 s. A 60 s watchdog
requires passes shorter than 45 s. Also check the interval between feeds
across consecutive blocking passes on the supervisor's executor. Confirm
both bounds on the boards under startup and storage load.

## Impact on the design priorities

With `watchdog` on, the Nano 33 BLE release build uses 60 more bytes of
static RAM and 4,452 more bytes across the text, read-only data, and initial
data sections. This comparison uses Rust 1.97.0 and Core `082b34f`,
measured on 10 December 2026. The supervisor wakes once per quarter of the timeout,
including on an idle board. An executor that does not return to the
scheduler can trigger a hardware reset.

## Alternatives that were rejected

Share timer group 0 with Wi-Fi or use the real-time clock watchdog. Either
choice crosses a peripheral ownership boundary. Use 30 s on every board. This
leaves too little time on the WT32-SC01 Plus for the Wi-Fi startup timeout.

## Consequences

With `watchdog` on, boot diagnostics report the hardware reset reason on
Espressif and the watchdog reset flag on the Nano 33 BLE.

The locked Core revision includes cooperative yields for long file operations
(Core #1134). A copy that stalls past the watchdog timeout can reset the board
and leave a partial destination.

A timer group clock mismatch in the pinned ESP32-C6 QEMU model makes the
30 s timeout about 15 s in CI. The pinned ESP32-S3 QEMU machine connects
the watchdog interrupt but does not route its reset output. Use physical
ESP32-S3 hardware to verify the reset. On Espressif hardware, Espressif
OpenOCD disables the timer group watchdogs at breakpoints and leaves them
disabled when execution resumes. Reset the board to restore supervision.

## References

- [Core decision 0351](https://github.com/xila-project/core/blob/e83adb2c72edabab0fa5f4ab1510001a1f44ba08/documentation/decisions/0351-supervise-executors-with-a-hardware-watchdog.md)
- [Core #1134](https://github.com/xila-project/core/issues/1134)
- [Platforms #363](https://github.com/xila-project/platforms/issues/363)
- [Platforms #364](https://github.com/xila-project/platforms/issues/364)
- [esp-hal watchdog configuration fix](https://github.com/esp-rs/esp-hal/pull/6454)
- [Core #1127](https://github.com/xila-project/core/issues/1127)
- [nRF52840 watchdog timer](https://docs.nordicsemi.com/r/bundle/ps_nrf52840/page/wdt.html?section=topic)
- [ESP32-S3 timer group wiring in the pinned QEMU release](https://github.com/espressif/qemu/blob/esp-develop-9.2.2-20261109/hw/xtensa/esp32s3.c#L765-L793)
