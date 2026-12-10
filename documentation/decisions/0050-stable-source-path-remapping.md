# 0050. Remap source paths with stable compiler flags

- Status: Accepted
- Date: 2026-12-10
- Source: Recorded (https://github.com/xila-project/platforms/issues/391)
- Crates: `xila-nano-33-ble-example`, `xila-board-wt32-sc01`, `xila-board-wt32-sc01-plus`, `xila-board-esp32-s3-qemu`, `xila-board-esp32-c6-qemu`, `xila-board-esp32-p4-function-ev-board`
- Review trigger: Cargo stabilizes the `trim-paths` profile option with names that are as short

## Context

Panic locations put source paths into the firmware. The Nano 33 BLE build did
not remap them, so its image held the home directory of the person who built it.
The Xtensa builds used the unstable `-Ztrim-paths` option. The RISC-V builds
used `--remap-path-prefix` for every scope. Rust 1.95 made
`--remap-path-scope` stable.

## Decision

`tools/dev/path_remapping.py` is the one list of mappings for the Rust and the C
compiler. The firmware builds pass them with `--remap-path-prefix` and
`--remap-path-scope=macro`. The names come from `cargo metadata`: a registry
package is `<name>-<version>`, a Git dependency is `<repository>/<revision>`.

## Impact on the design priorities

Application image bytes on 2026-12-10 (Rust 1.100.0, Platforms `6c54c6a`):

| Board | Before | After |
|---|---:|---:|
| Arduino Nano 33 BLE | 377,448 | 376,928 |
| WT32-SC01 | 2,839,984 | 2,828,928 |
| WT32-SC01 Plus | 3,497,616 | 3,485,760 |
| ESP32-P4-Function-EV-Board | 636,752 | 629,984 |

- RAM. No change.
- CPU time. No change on the device. A build runs `cargo metadata` once or twice more.
- Security and stability. No image holds a home directory. One unstable option less.
- Maintainability. One list of mappings. The debug information keeps the real
  paths, so `addr2line` and GDB open the sources.

The ELF file now holds the local paths in its debug information. The release
files hold only binary images.

## Alternatives that were rejected

- `-Ztrim-paths`: unstable, and its names are longer.
- Only `--remap-path-prefix=$CARGO_HOME=/cargo`: registry paths keep
  `registry/src/index.crates.io-<hash>`, which is longer than `-Ztrim-paths`.
- The `all` scope: debuggers then do not find the sources.

## Consequences

A caller that sets `RUSTFLAGS` for the Nano 33 BLE build removes the mappings,
as it removes the target flags of `.cargo/config.toml`.

## References

- https://github.com/xila-project/workspace/issues/59.
- https://github.com/xila-project/platforms/issues/391.
