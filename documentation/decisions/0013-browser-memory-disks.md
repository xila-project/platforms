# 0013. Browser example boots from memory disks by default

- Status: Accepted
- Date: 2026-11-18
- Source: Recorded (https://github.com/xila-project/platforms/pull/95)
- Crates: `xila-wasm-example`
- Review trigger: saved disks survive updates without a rebuild (measure the OPFS failure rate after updates)

## Context
Saved browser disks often break after an update, and a fresh visitor gets no
value from persistence.

## Decision
Each visit boots a fresh disk from the current seed image. Changes are
discarded on reload; memory mode opens no storage file and takes no Web Lock.
A switch in the Help panel, off by default, enables saved files on OPFS (the
browser's origin-private file system) with its memory cache and one-second
autosave. Each saved disk records the seed fingerprint it was created from; a
disk from an older or unknown seed is marked, and a disk that fails to mount can
be rebuilt from the current version after a confirmation (platforms#95).

## Impact on the design priorities
Stability: a broken saved disk no longer blocks the demonstration; the recovery
path rebuilds it. RAM, flash memory, CPU time: memory mode allocates one disk
in RAM; not measured. Security: no data leaves the browser. Maintainability: the
disk manager is covered by Node and headless-Chromium tests.

## Alternatives that were rejected
Always using an OPFS saved disk. Rejected because saved disks often break after
an update.

## Consequences
The browser demo is stateless for new visitors; users who opt in keep their
files between visits.

## References
- https://github.com/xila-project/platforms/pull/95
- `examples/wasm/disk_manager.mjs`, `examples/wasm/disk_preferences.mjs`
