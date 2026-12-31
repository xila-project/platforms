# 0055. Format only blank storage at boot

- Status: Accepted
- Date: 2026-12-13
- Source: Recorded (https://github.com/xila-project/platforms/issues/459)
- Crates: `xila-drivers-shared`, `xila-firmware-espressif`, `xila-nano-33-ble-example`, `xila-board-stm32f746g-discovery`, `xila-board-raspberry-pi-pico-2-w`
- Review trigger: Core gives the firmware a repair or layout check for a volume that does not mount (xila-project/core#1221)

## Context

The firmware formatted the storage partition after any LittleFS mount error.
A mount error does not show that the partition is blank. A read error, a change
of the LittleFS configuration and a smaller volume also fail the mount. Each of
these erased every user file.

## Decision

`drivers_shared::root_file_system::mount` is the root file system mount of each
board. It formats only when both conditions are true:

1. The mount reports corrupt data. A device error reports an input/output
   error instead.
2. Neither block 0 nor block 1, the LittleFS superblock pair, holds the magic
   `littlefs` at byte 8. An erased partition meets this condition, so the
   firmware does not read the whole partition to find that it is erased.

In every other case the firmware does not format the partition. The mount can
still compact a long directory log (Core decision 0477). The firmware stops the
boot and repeats a console message every 10 seconds. The executor continues to
run the console.

Since 2026-12-26, the mount also reads the record of the root directory:
LittleFS mounts a volume with another record format (Core decision 0438), and
the first access then fails. Without this read, the board restarts again and
again. After an error of the stored data, the message first names the firmware
that wrote the data, because it can still read them, and then the erase. After
another error, such as a read error, it says that the data can be intact.

The policy is in `drivers/shared`, not in Core: it is a decision of the
firmware boot. Host runtimes do not format a disk that fails to mount.

## Consequences

- A partition that keeps its start and changes its size is no longer formatted.
  The user must erase it.
- A partition without the magic is formatted, even if it holds other data. A
  damaged volume that lost the magic in both blocks is formatted too.
- A power loss during the first format can leave the magic without valid
  metadata. The user must then erase the partition.
- A board that stops shows the reason on the console only. It shows nothing on
  its screen.
- The STM32F746G-DISCO needs a debug tool to erase its storage. The README of
  the board gives the procedure. No person has run it on a board yet
  (https://github.com/xila-project/platforms/issues/465).

## Cost

Release builds of 2026-12-13, base f0ccfcd0, with the sizes from
`tools/ci/size_report.py`:

| Board | Image change (bytes) | Static RAM change (bytes) |
| --- | ---: | ---: |
| Nano 33 BLE | +480 | 0 |
| STM32F746G-DISCO | +576 | 0 |
| Raspberry Pi Pico 2 W | +800 | 0 |
| WT32-SC01 | +384 | 0 |
| WT32-SC01 Plus | -656 | +32 |

Link-time inlining moves the image size by hundreds of bytes between builds,
so one board can shrink.

The 32 bytes of static RAM are the module path of the shared module. The `log`
macros keep it with each record, also with an explicit target, and the S3 build
keeps it in RAM.

## References

- [0015. Nano 33 BLE memory layout](0015-nano-33-ble-memory-layout.md)
- [0023. Espressif board layout](0023-espressif-board-layout.md)
