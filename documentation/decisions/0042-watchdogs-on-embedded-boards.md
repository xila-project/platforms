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
keeps running while the processor sleeps and cannot stop once started.

The `watchdog` Cargo feature is on by default in each board crate. The firmware
reports status through the read-only `/devices/watchdog` node.

| Board | Timeout | Reason |
|---|---:|---|
| ESP32-C6 QEMU | 30 s | Allow for the initial LittleFS format on emulated 4 MiB flash. |
| ESP32-S3 QEMU | 30 s | Allow for the initial LittleFS format and graphical startup on emulated flash. |
| ESP32-P4 Function EV Board | 30 s | Allow for synchronous flash work on the 16 MiB board. |
| WT32-SC01 | 30 s | Allow for synchronous flash work on the ESP32. |
| WT32-SC01 Plus | 60 s | Leave 15 s of pass margin beyond the 30 s Wi-Fi startup watchdog. |
| Nano 33 BLE | 30 s | Allow for consecutive internal flash page erases. |

These are initial settings. A 30 s timeout requires passes shorter than
22.5 s, and a 60 s timeout requires passes shorter than 45 s. Also check the
interval between feeds across consecutive blocking passes on the supervisor's
executor. Confirm both bounds on the boards under storage and startup load.

## Impact on the design priorities

RAM and flash memory: the Nano 33 BLE release build uses 48 more bytes of
static RAM and 4,120 more bytes across the text, read-only data, and initial
data sections with `watchdog` on. The comparison uses Rust 1.97.0 and the
Core revision from its watchdog pull request. CPU time: the supervisor wakes once per quarter of the timeout, including on
an idle board. Stability: an executor that does not return to the scheduler
can trigger a hardware reset.

## Alternatives that were rejected

Share timer group 0 with Wi-Fi or use the real-time clock watchdog. Either
choice crosses a peripheral ownership boundary. Use 30 s on every board. This
leaves too little time on the WT32-SC01 Plus for the Wi-Fi startup timeout.

## Consequences

Boot diagnostics report the hardware reset reason on Espressif or when the
Nano 33 BLE reset reason includes the watchdog flag. The Nano 33 BLE cannot
stop its watchdog during shutdown. Verify both a normal restart and a
watchdog reset through its Arduino bootloader. The pinned ESP32-S3 QEMU
machine connects the watchdog interrupt but does not route its reset output.
Use physical ESP32-S3 hardware to verify the reset.

## References

- [Core decision 0351](https://github.com/xila-project/core/blob/e83adb2c72edabab0fa5f4ab1510001a1f44ba08/documentation/decisions/0351-supervise-executors-with-a-hardware-watchdog.md)
- [Core #1127](https://github.com/xila-project/core/issues/1127)
- [nRF52840 watchdog timer](https://docs.nordicsemi.com/r/bundle/ps_nrf52840/page/wdt.html?section=topic)
- [ESP32-S3 timer group wiring in the pinned QEMU release](https://github.com/espressif/qemu/blob/esp-develop-9.2.2-20261109/hw/xtensa/esp32s3.c#L765-L793)
