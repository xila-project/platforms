# 0039. nanoflash owns board layouts and flashing

- Status: Accepted
- Date: 2026-11-30
- Owners: Platforms
- Review trigger: nanoflash stops receiving maintenance, or a supported board needs a protocol that nanoflash does not provide

Platforms uses nanoflash-cli 0.1.1 for board flashing. Each board has one nanoflash layout and a primary board manifest. The layout is the source of truth for flash size, firmware offset and size, storage offset and size, and the generated family partition data. The manifest lists the images written by the task. The Nano default manifest lists firmware only. Its separate erase-storage manifest also lists an all-`0xFF` storage image and is destructive.

The WT32-SC01 and WT32-SC01 Plus use nanoflash's Espressif writer. Nanoflash 0.1.1 does not patch an Espressif bootloader image's flash mode, frequency or size from a manifest or layout. The bootloaders are therefore patched copies of the espflash 4.7.0 resources. The ESP32 header byte is `0x20` for 4 MiB DIO 40 MHz and the ESP32-S3 header byte is `0x5f` for 16 MiB DIO 80 MHz. The image checksum remains `0x66` and `0xe9`, respectively. The file SHA-256 digests recorded in the manifests are `0ba68d8429fd280838a8c79cf67f8341e5d64ba85805a5210263242d8e57c401` and `e87eb693b9434cfe06327d7e6781416335a93ad5dc598654b93df7397aa74eb2`. The appended image validation hashes are `fbbdb8c2fac981226e22408ddce40c5e9c002c8cd109a609e597c7c19436990c` and `7e7cc40e8a6d4878db93b583e120732fa2532ee9fce573434fc7d8e4217ffb4f`. To reproduce them, copy the espflash resources, change byte 3, verify the XOR checksum over all segment data, and replace the final 32 bytes with SHA-256 of all preceding bytes. The images were checked with esptool image-info without a board. Nanoflash writes the ESP32 bootloader at `0x1000` and the ESP32-S3 bootloader at `0x0`, as required by their layouts. The Nano 33 BLE uses its SAM-BA writer. The Cargo runner uses `nanoflash run` where a target has a manifest. The mise `flash:*` tasks require `FLASH_PORT` and call `nanoflash flash`.

The QEMU image build keeps espflash because it merges the firmware with the emulated flash image. nanoflash does not yet merge QEMU images. The QEMU partition tables remain in their existing CSV files until that capability is available.

The generated WT32 partition tables preserve the existing factory and storage offsets and sizes. The generated Nano linker regions preserve the existing 448 KiB firmware region at `0x10000`, the 512 KiB storage region at `0x80000`, and the 256 KiB RAM region. Decision records 0015 and 0020 remain historical records. Their flashing-tool choices are superseded by this record.
