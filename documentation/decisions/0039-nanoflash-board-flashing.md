# 0039. nanoflash owns board layouts and flashing

- Status: Accepted (WT32-SC01 Plus bootloader superseded by 0073, generic ESP32-S3, ESP32-C3 and ESP32-C6 bootloaders by 0110, generic ESP32 bootloader by 0116)
- Date: 2026-11-30
- Owners: Platforms
- Review trigger: nanoflash stops receiving maintenance, or a supported board needs a protocol that nanoflash does not provide

Platforms uses nanoflash-cli 0.1.1 for board flashing. Each physical board has one nanoflash layout and a primary board manifest. The layout is the source of truth for flash size, firmware offset and size, storage offset and size, and the generated family partition data. The manifest lists the images written by the task. The Nano default manifest lists firmware only. Its separate erase-storage manifest also lists an all-`0xFF` storage image and is destructive.

Nanoflash 0.1.1 does not patch Espressif image headers. The WT32 manifests use
bootloaders from espflash 4.7.0. The bootloader resources in that release are
`resources/bootloaders/esp32-bootloader.bin` and
`resources/bootloaders/esp32s3-bootloader.bin`. The build patches the headers
and recalculates the appended SHA-256 digest when it merges the images.

On Platforms `main`, the `mise run build:wt32-sc01-plus` task runs this
equivalent command after it builds the ELF file:

```sh
target/espressif-emulator/tools/espflash-4.7.0/espflash save-image \
  --skip-update-check --chip esp32s3 --flash-size 16mb --flash-mode qio \
  --flash-freq 80mhz --partition-table examples/boards/wt32-sc01-plus/partitions.csv \
  --partition-table-offset 0x8000 --merge \
  target/espressif-emulator/wt32-sc01-plus.elf reference.bin
```

With the nanoflash layout, use the generated
`target/espressif-emulator/wt32-sc01-plus-partition-table.bin` in the same command.

The Plus bootloader starts at `0x0`. The classic bootloader starts at `0x1000`.
Read the segment count from byte 1 of the 24-byte image header. For each
segment, read its little-endian length from the last four bytes of the
eight-byte segment header. Advance by the header size and the segment length.
After the last segment, round the image length plus one up to a multiple of
16 bytes. The last byte at that boundary is the segment checksum. The next
32 bytes hold the SHA-256 digest. The image ends after the digest.

The Plus bootloader is 22,032 bytes. Its first eight bytes are
`e9 03 02 4f 1c 89 3c 40`, its segment checksum is `74`, and its appended digest is
`8ca44fa41820fffab7cc83642eaa4a5f87d3eefc8af4e80630e005c7c9676450`.
Its file SHA-256 is `c8f834525d9a70daa37c990c662371cb3457ef1de55037d38d7be7061ba2dfe2`.
The Plus bootloader uses DIO. It switches the flash to quad I/O for the QIO
application. The classic board uses DIO at 40 MHz and 4 MiB.

The WT32 application tasks build the matching ELF and run espflash
`save-image` without `--merge`. These tasks check the header, segment checksum
and appended digest before the flash task starts. The manifests pin the
committed bootloader digests. The generated application image changes with
the build and has its own appended digest. The USB human interface task
builds a separate feature image. The Nano export task builds its ELF before
the export.

The ESP32-C3-DevKitM-1 uses the `esp32c3-bootloader.bin` resource from
espflash 4.7.0. The merged image provides the bootloader with a DIO,
4 MiB header and a new appended digest. Its bootloader starts at `0x0`.
The flash task uses the onboard USB-to-UART bridge and preserves LittleFS.
See [platforms#455](https://github.com/xila-project/platforms/issues/455).

Nanoflash writes the ESP32 bootloader at `0x1000` and the ESP32-S3 bootloader at `0x0`, as required by their layouts. The Nano 33 BLE uses its SAM-BA writer. The Cargo runner uses `nanoflash run` where a target has a manifest. The mise `flash:*` tasks require `FLASH_PORT` and call `nanoflash flash`.

The QEMU image build keeps espflash because it merges the firmware with the emulated flash image. Nanoflash does not yet merge QEMU images. The QEMU partition tables remain in their existing CSV files until that capability is available.

The generated WT32 partition tables preserve the existing factory and storage offsets and sizes. The generated Nano linker regions preserve the existing 448 KiB firmware region at `0x10000`, the 512 KiB storage region at `0x80000`, and the 256 KiB RAM region. Decision records 0015 and 0020 remain historical records. Their flashing-tool choices are superseded by this record.

## Release files

The release build uses the same board layouts and Espressif bootloaders as the
local flash tasks. It builds a seeded storage image for each board, including
the Nano 33 BLE. The installation manifest includes the layout. The Espressif
update manifest gives the firmware offset from the layout directly, so
nanoflash preserves the partition table as well as storage. Use the update
manifest only on a device with the published layout.

Platforms CI publishes the combined board files under the existing
`xila-nano-33-ble` artifact name. The workspace release workflow collects that
artifact from the validated Platforms revision. Until the first Xila release,
the `Development board release` workflow publishes the same bundle as an
immutable pre-release tagged `development-<YYYY-MM-DD>-<short commit>` (see
the README, "Development pre-releases"); the website pins one such tag.
