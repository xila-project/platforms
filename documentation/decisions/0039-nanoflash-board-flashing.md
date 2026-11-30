# 0039. nanoflash owns board layouts and flashing

- Status: Accepted
- Date: 2026-11-30
- Owners: Platforms
- Review trigger: nanoflash stops receiving maintenance, or a supported board needs a protocol that nanoflash does not provide

Platforms uses nanoflash-cli 0.1.1 for board flashing. Each physical board has one nanoflash layout and a primary board manifest. The layout is the source of truth for flash size, firmware offset and size, storage offset and size, and the generated family partition data. The manifest lists the images written by the task. The Nano default manifest lists firmware only. Its separate erase-storage manifest also lists an all-`0xFF` storage image and is destructive.

Nanoflash 0.1.1 does not patch Espressif image headers from a manifest or layout. The WT32 manifests therefore use bootloaders extracted from espflash 4.7.0 reference images. The exact source is the espflash crate resource at `espflash-4.7.0/resources/bootloaders/esp32-bootloader.bin` or `esp32s3-bootloader.bin`. Recreate the reference image with the pinned binary and the board build task:

```sh
mise run build:wt32-sc01-plus
# Equivalent command after the ELF and generated partition table exist:
target/espressif-emulator/tools/espflash-4.7.0/espflash save-image \
  --skip-update-check --chip esp32s3 --flash-size 16mb --flash-mode qio \
  --flash-freq 80mhz --partition-table \
  target/espressif-emulator/wt32-sc01-plus-partition-table.bin \
  --partition-table-offset 0x8000 --merge \
  target/espressif-emulator/wt32-sc01-plus.elf reference.bin
```

Extract 20,592 bytes at offset `0x0` for the ESP32-S3 bootloader. Extract 25,856 bytes at offset `0x1000` for the ESP32 bootloader. The committed headers are `e9 03 02 4f` for the Plus bootloader, `e9 03 02 20` for the classic bootloader, `e9 05 00 4f` for the Plus application and `e9 05 02 20` for the classic application. The committed bootloader SHA-256 digests are `48c0f1b802e2b1a6187885471d1d2c27b3c5650e1cc5ced3132b6947f87696ef` and `0ba68d8429fd280838a8c79cf67f8341e5d64ba85805a5210263242d8e57c401`.

The WT32 application images are prebuilt with espflash `save-image` without `--merge`. The classic uses DIO at 40 MHz and 4 MiB. The Plus uses QIO at 80 MHz and 16 MiB. The mise application-image tasks depend on the matching ELF build, and all WT32 flash tasks use those application images. The USB human interface task builds and flashes a separate feature image. The Nano export task depends on the Nano build, so it cannot export an older or missing ELF.

Nanoflash writes the ESP32 bootloader at `0x1000` and the ESP32-S3 bootloader at `0x0`, as required by their layouts. The Nano 33 BLE uses its SAM-BA writer. The Cargo runner uses `nanoflash run` where a target has a manifest. The mise `flash:*` tasks require `FLASH_PORT` and call `nanoflash flash`.

The QEMU image build keeps espflash because it merges the firmware with the emulated flash image. Nanoflash does not yet merge QEMU images. The QEMU partition tables remain in their existing CSV files until that capability is available.

The generated WT32 partition tables preserve the existing factory and storage offsets and sizes. The generated Nano linker regions preserve the existing 448 KiB firmware region at `0x10000`, the 512 KiB storage region at `0x80000`, and the 256 KiB RAM region. Decision records 0015 and 0020 remain historical records. Their flashing-tool choices are superseded by this record.
