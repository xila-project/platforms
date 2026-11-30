# 0039. nanoflash owns board layouts and flashing

- Status: Accepted
- Date: 2026-11-30
- Owners: Platforms
- Review trigger: nanoflash stops receiving maintenance, or a supported board needs a protocol that nanoflash does not provide

Platforms uses nanoflash-cli 0.1.1 for board flashing. Each board has one nanoflash layout and a primary board manifest. The layout is the source of truth for flash size, firmware offset and size, storage offset and size, and the generated family partition data. The manifest lists the images written by the task. The Nano default manifest lists firmware only. Its separate erase-storage manifest also lists an all-`0xFF` storage image and is destructive.

The WT32-SC01 and WT32-SC01 Plus use nanoflash's Espressif writer. Their manifests include the second-stage bootloaders bundled by espflash 4.7.0. The ESP32 bootloader is `espflash` resource `esp32-bootloader.bin`, SHA-256 `d669e75ef0a904d1d286198275183e1e75a9b7d529492eb4936754001c46cd2a`. The ESP32-S3 bootloader is `esp32s3-bootloader.bin`, SHA-256 `4f155bdc907bf7e8d3d5b2847806c7be2142e6deb7991a81e332ceb548f08840`. Both files come from the espflash 4.7.0 crate resources, generated from ESP-IDF `release/v6.1` commit `9a97f6c54ec638111ce55cd36581b3c192f15207`. Nanoflash writes the ESP32 bootloader at `0x1000` and the ESP32-S3 bootloader at `0x0`, as required by their layouts. The Nano 33 BLE uses its SAM-BA writer. The Cargo runner uses `nanoflash run` where a target has a manifest. The mise `flash:*` tasks require `FLASH_PORT` and call `nanoflash flash`.

The QEMU image build keeps espflash because it merges the firmware with the emulated flash image. nanoflash does not yet merge QEMU images. The QEMU partition tables remain in their existing CSV files until that capability is available.

The generated WT32 partition tables preserve the existing factory and storage offsets and sizes. The generated Nano linker regions preserve the existing 448 KiB firmware region at `0x10000`, the 512 KiB storage region at `0x80000`, and the 256 KiB RAM region. Decision records 0015 and 0020 remain historical records. Their flashing-tool choices are superseded by this record.
