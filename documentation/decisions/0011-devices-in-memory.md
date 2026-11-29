# 0011. Device nodes and boot executables in memory, not in flash

- Status: Accepted
- Date: 2026-11-17
- Source: Recorded (https://github.com/xila-project/platforms/pull/88)
- Crates: `xila-native-example, xila-wasm-example, xila-firmware-espressif, xila-nano-33-ble-example`
- Review trigger: a boot writes device nodes to flash again (measure writes and erases on the Nano 33 BLE)

## Context
Measured on the Arduino Nano 33 BLE, a normal boot wrote its internal flash 184
times (about 15 KB) and erased 5 pages, mostly because device nodes were stored
on the root file system and recreated at every boot.

## Decision
Every runtime (native, the native runtime binary, browser, Nano 33 BLE) mounts
a memory file system on `/devices` before the default hierarchy is created, so
device nodes never reach the root file system; the boot-time cleanup of stale
device nodes is gone (platforms#88). The Nano additionally registers its
built-in boot executables in a memory file system at `/system/executables`
(platforms#90). On the Nano, LittleFS runs with `block_cycles` 500 so it
wear-levels its metadata blocks, and access times are never written on the
flash root.

## Impact on the design priorities
Flash memory: a normal boot dropped from 184 writes and 5 erases to 18 writes
and 4 erases (measured on the board). RAM: the nodes live in the heap instead.
Stability: fewer erase cycles on the internal flash. CPU time: not measured.

## Alternatives that were rejected
Keeping device nodes on the flash root file system. Rejected by the measurement
above.

## Consequences
Drivers mount their nodes at startup and never rewrite flash for them; the
remaining boot writes are the ones Core controls.

## References
- https://github.com/xila-project/platforms/pull/88
- https://github.com/xila-project/platforms/pull/90
