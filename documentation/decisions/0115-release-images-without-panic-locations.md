# 0115. Release images of the Xtensa boards without panic locations

- Status: Accepted
- Date: 2026-12-27
- Source: Recorded in [core#1353](https://github.com/xila-project/core/issues/1353)
- Crates: `xila-firmware-espressif`, `xila-drivers-espressif`, `xila-board-wt32-sc01`, `xila-board-wt32-sc01-plus`, `xila-board-esp32-generic`, `xila-board-esp32-s3-generic`
- Review trigger: Rust makes `-Zlocation-detail` stable, the Xtensa boards build with a stable compiler, or a panic of a release cannot be located from its addresses.

## Context

Each place that can panic puts its file name, line and column into the image.
The compiler option `-Zlocation-detail=none` leaves them out. It is unstable.
The Xtensa boards already use the unstable compiler of Espressif. The RISC-V,
Cortex-M and desktop builds use the stable compiler.

Without the location, a message such as an index error names no place. The
default images have no crash report (`crash` is off), and their panic handler
wrote only the message.

## Decision

- The `release:*` tasks of the four Xtensa boards set `XILA_RELEASE_IMAGE=1`.
  `tools/dev/build_espressif_image.sh` then adds `-Zlocation-detail=none` for
  every crate of the target, also for `core` and `alloc`. A development or test
  build keeps the locations.
- The other targets do not change. `RUSTC_BOOTSTRAP` stays out of the builds.
- On the Xtensa boards, a line with the addresses of the calls follows the panic
  message, at most 16. All builds write it, so the tests cover the code of the
  releases. The stack walk of the crash report moved to
  `drivers_espressif::backtrace`, and both use it.
- The walk for the message reads only the internal data RAM, which holds the
  stacks of both cores, of the Wi-Fi threads and of the native programs. Each
  step must move toward the end of this RAM. A damaged stack thus stops the walk
  and the walk causes no fault. The register spill before it can still fault
  when a register holds a damaged stack pointer. The crash report keeps the
  bounds of its stack, because it also copies the stack.
- `mise run release:elf BOARD` copies the ELF file of the built image. For an
  Espressif image, it checks that the image holds the SHA-256 digest of the ELF
  file. Each development pre-release publishes `BOARD.elf` for each board. The
  Boards workflow uploads the artifact `elf-BOARD` for the three boards of a Xila
  version release: `nano-33-ble`, `wt32-sc01` and `wt32-sc01-plus`.
- The jobs that report the size of the ESP32 and ESP32-S3 generic boards build as
  the releases do, so the size report describes the published images.

[Find the line of a panic](../../examples/boards/README.md#find-the-line-of-a-panic)
gives the procedure.

## Impact on the design priorities

- Flash memory: application image bytes with `development_transfer` on
  2026-12-27 (Platforms `d382c9e9`), before and after this change:

  | Board | Image before | Image after | Image change | Code and data change |
  | --- | ---: | ---: | ---: | ---: |
  | ESP32 generic | 1,257,744 | 1,193,680 | -64,064 | -42,176 |
  | ESP32-S3 generic | 1,794,912 | 1,728,880 | -66,032 | -66,044 |
  | WT32-SC01 | 2,085,392 | 2,052,144 | -33,248 | -57,932 |
  | WT32-SC01 Plus | 2,813,072 | 2,724,192 | -88,880 | -88,888 |

  The last column is the sum of the sections that the image loads. The two
  changes differ on the ESP32, because the image has padding to the pages of
  64 KiB of the flash cache. The figures include the code that prints the
  addresses.

- RAM: the static data grows by 8 bytes on the two ESP32-S3 boards. The code in
  instruction RAM decreases by 24 to 64 bytes on each board.
- CPU time: none before a panic.
- Security and stability: the released ELF files hold the source paths of the
  build machine in their debug information. A release comes from the continuous
  integration, so these are the paths of its runner. Do not publish an ELF file
  of a local build. The images hold no path, as before (0050).
- Maintainability: one build option, one small script and one more release file
  for each board.

## Alternatives that were rejected

- Keep the locations (option 1 of core#1353). The message is easier to read, at
  the cost in the table.
- `RUSTC_BOOTSTRAP=1` on the stable targets. It enables every unstable feature in
  every crate. A local experiment on 2026-12-27 saved 65,184 bytes of the
  1,656,720 bytes on the ESP32-C6 generic board, and 1,504 bytes of the 369,132
  bytes on the Arduino Nano 33 BLE, whose panic handler drops the message. The
  RISC-V boards have no stack walk, so a panic would name no place.
- `-Zlocation-detail=line` or `file`. The line without the file is ambiguous, and
  the file names are the larger part.
- Enable `crash` in each release. It adds more than 43 KB, which is most of the
  saving.

## Consequences

- A panic of a release is a list of addresses. It needs the ELF file of the same
  build. A rebuild of the commit on another machine can give other addresses.
- 0050 states that the release files hold only binary images. They now also hold
  ELF files.
- The release of a Xila version is assembled in the workspace repository
  (`scripts/release/assemble.py`), which accepts only known files. It must
  download the three `elf-BOARD` artifacts before version 0.1.

## References

- [core#1353](https://github.com/xila-project/core/issues/1353).
- 0050: source paths. 0082: component inventory. 0087: restart after a panic.
