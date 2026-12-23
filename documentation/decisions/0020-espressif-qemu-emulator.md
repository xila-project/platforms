# 0020. Espressif QEMU fork as the CI emulator

- Status: Accepted
- Date: 2026-11-19
- Source: Recorded (https://github.com/xila-project/platforms/pull/129)
- Crates: `xila-board-esp32-s3-qemu, xila-board-esp32-c3-qemu, xila-board-esp32-c6-qemu, xila-firmware-espressif`
- Review trigger: Espressif QEMU fixes the C6 DIO flash reads (issue #130) or a new chip needs a machine

## Context
Platforms needed an open-source emulator that boots ESP32 firmware in CI, with a
display for the graphical checks and no proprietary service.

## Decision
Use Espressif's QEMU fork, release tag `esp-develop-9.2.2-20261109`, downloaded with
a SHA-256 check (`esp_qemu_version` and `espflash_version` in `mise.toml`;
platforms#129). It ships Xtensa machines (ESP32, ESP32-S3). It also ships RISC-V
machines (C3, C5, C6, C61, H2, H4, P4). The S3 machine has a virtual RGB panel.
`screendump` through the QEMU Machine Protocol (QMP) captures it. The emulator job runs the
`test:esp32-s3-qemu`, `test:esp32-c3-qemu` and `test:esp32-c6-qemu` board tasks.
The C3 keeps DIO and verifies the LittleFS remount on a second boot. It leaves
entropy disabled because the model uses a host pseudorandom generator
([platforms#455](https://github.com/xila-project/platforms/issues/455)). The job stays
advisory while it settles: the branch rule does not require it. Hardware board
builds have their own advisory matrix (platforms#175). The ESP32-C6 image is packed
with `--flash-mode qio`. This QEMU release misreads DIO flash on the C6. The
reads come back shifted by one byte per 16-byte chunk. LittleFS then fails to
format. The S3 keeps DIO (platforms#140, issue #130). The `wokwi/` board files
stay in the repository but are never run. Wokwi is a closed simulator. It needs
an API token (issue #12).

## Impact on the design priorities
CPU time: each smoke boot takes about 144 s, including the Xtensa build. The job
therefore stays advisory. Stability: pinned, checksum-verified downloads and
explicit boot markers (LittleFS mounted, heap statistics, ready marker,
non-blank frame) make the check deterministic. Security: no proprietary service
or token in CI. RAM, flash memory: not applicable on the host.

## Alternatives that were rejected
Upstream QEMU (no ESP32 machines), Renode (no ESP32 platform description), Wokwi
(closed, token required). The comparison table is in platforms#129.

## Consequences
New Espressif chips get a QEMU board folder only when the pinned release
emulates them. The C6 switches back to DIO when Espressif fixes the read model
(issue #130).

## References
- https://github.com/xila-project/platforms/pull/129.
- https://github.com/xila-project/platforms/pull/140.
- https://github.com/xila-project/platforms/issues/12.
- https://github.com/xila-project/platforms/issues/130.
- `tools/dev/install_espressif_emulator.sh`, `tools/dev/espressif_smoke.py`.


## Physical-board flashing update

Decision 0039 supersedes the espflash physical-board flashing parts of this record. espflash remains for the QEMU image merge because nanoflash does not yet merge emulator images.
