# 0049. Take xtensa-lx-rt from the esp-hal 1.2.3 release tag

- Status: Superseded by 0052
- Date: 2026-12-10
- Source: Recorded (https://github.com/xila-project/platforms/pull/414, https://github.com/xila-project/workspace/issues/56)
- Crates: `xila-drivers-espressif`, `xila-firmware-espressif`, `xila-board-wt32-sc01`, `xila-board-wt32-sc01-plus`, `xila-board-esp32-s3-qemu`, `xila-board-esp32-c6-qemu`, `xila-board-esp32-p4-function-ev-board`
- Review trigger: the upgrade to esp-hal 1.3 (platforms#398), or a crates.io release of xtensa-lx-rt 0.23.x that contains the fix

## Context

Decision 0019 builds the Espressif drivers on esp-hal and pins
`esp-hal = "=1.2.2"`. Every Xila repository uses one Rust version (workspace
decision 0007). All Xila repositories now move from Rust 1.97 to Rust 1.100
(xila-project/workspace#56). The Xtensa compiler 1.100.0.0 causes two problems
with the esp-hal 1.2 release line:

- esp-hal 1.2.2 puts the literals of `__pre_init` in the wrong section on the
  ESP32-S3, and the link fails.
- rustc 1.99 and later do not keep the order of `global_asm!` blocks. The
  `Reset` handler of xtensa-lx-rt 0.23.0 then does not reach `main`. Every
  Xtensa firmware links but faults at boot.

The upstream fix for the second problem is esp-rs/esp-hal#6497 on `main` and
its backport esp-rs/esp-hal#6943 on the 1.2 branch. esp-hal 1.2.3 contains the
backport in its source tree, but crates.io has no xtensa-lx-rt 0.23.x release
with it. xtensa-lx-rt 0.24.0 has the fix, but only esp-hal 1.3 accepts it.

## Decision

Pin `esp-hal = "=1.2.3"`. It fixes the ESP32-S3 link.

Take `xtensa-lx` and `xtensa-lx-rt` from the git tag `esp-hal-v1.2.3`
(commit `68fb7f9e`) with `[patch.crates-io]` in the root `Cargo.toml`.
`xtensa-lx-rt-proc-macros` follows through its path dependency. All other
esp-hal crates come from crates.io. Patch both `xtensa-lx` and `xtensa-lx-rt`,
so that the dependency graph keeps one copy of `xtensa-lx`.

Compared with the crates.io releases, the tagged sources of `xtensa-lx-rt`
change the `Reset` handler (the fix). The other differences in the three crates
are comments, documentation attributes and `rust-version` fields.

## Impact on the design priorities

RAM and flash memory: the patch adds no code. With all changes of
xila-project/platforms#414 (Rust 1.100, the Core update and esp-hal 1.2.3), the
WT32-SC01 firmware is 23,616 bytes smaller in flash memory and 6,968 bytes
smaller in static RAM. In a linked build with a linker map, the
`.rodata..Lswitch.table.*` sections, which the linker script places in RAM,
went from 19,755 to 12,734 bytes. Stability: without the patch, no Xtensa
firmware starts. Maintainability: one git source in the lockfile until the
esp-hal 1.3 upgrade.

## Alternatives that were rejected

- Stay on Rust 1.97 until esp-hal 1.3. Rejected because every Xila repository
  uses one Rust version (workspace decision 0007), and the other repositories
  move to Rust 1.100.
- Move to esp-hal 1.3 together with Rust 1.100. Rejected for now because esp-hal
  1.3 needs esp-radio and esp-phy releases that are not on crates.io yet
  (platforms#413).
- Pin the commit of the fix on esp-hal `main` (`8a70d09f`). Rejected because the
  release tag has the same crate sources and ties the patch to the esp-hal
  release that the firmware already uses.

## Consequences

CI and local builds clone the esp-hal repository once. A successful build does
not prove that Xtensa firmware starts: boot it after each toolchain change.
Remove the `[patch.crates-io]` entries for `xtensa-lx` and `xtensa-lx-rt` with
the upgrade to esp-hal 1.3.

## References

- https://github.com/esp-rs/esp-hal/pull/6497.
- https://github.com/esp-rs/esp-hal/pull/6943.
- https://github.com/xila-project/platforms/issues/398.
- https://github.com/xila-project/platforms/pull/413.
- Decision 0019, `drivers/espressif/Cargo.toml`, root `Cargo.toml`.
