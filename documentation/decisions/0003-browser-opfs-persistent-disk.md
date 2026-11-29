# 0003. Browser disk persisted in OPFS across reloads (original default)

- Status: Superseded by 0018
- Date: 2026-10-13
- Source: Recorded (https://github.com/xila-project/core/pull/256)
- Crates: `xila-wasm-example, xila-drivers-wasm`
- Review trigger: revisit only through 0018

## Context
The browser example ran on a 16 MiB MBR/LittleFS disk. Reloading the page used to
lose it.

## Decision
The browser disk was persisted in OPFS across reloads (core#256, 2026-10-13;
issue core#122). A lifetime Web Lock allowed only one tab to open the disk. OPFS
synchronous access handles are worker-only, so reads and writes went through a
bounded main-thread cache with serialized atomic saves
(`drivers/wasm/src/devices/drive.rs`). core#354 added the saved-disk manager.

## Impact on the design priorities
Stability: state survived reloads. RAM: one bounded cache. CPU time: serialized
saves on the main thread. Security: one writer at a time through the Web Lock.

## Alternatives that were rejected
IndexedDB or localStorage for the disk. Rejected for OPFS in issue core#122:
worker-only synchronous handles fit a block device.

## Consequences
Superseded by 0018. Saved disks often break after an update. The browser example
now boots from a memory disk by default and keeps OPFS as an opt-in.

## References
- https://github.com/xila-project/core/issues/122.
- https://github.com/xila-project/core/pull/256.
- https://github.com/xila-project/core/pull/354.
- `drivers/wasm/src/devices/drive.rs`, `examples/wasm/disk_manager.mjs`.
