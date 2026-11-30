# 0039. nanoflash owns board layouts and flashing

- Status: Accepted
- Date: 2026-11-30
- Owners: Platforms
- Review trigger: nanoflash stops receiving maintenance, or a supported board needs a protocol that nanoflash does not provide

Platforms uses nanoflash-cli 0.1.1 for board flashing. Each board has one nanoflash layout and one board manifest. The layout is the source of truth for flash size, firmware offset and size, storage offset and size, and the generated family partition data. The manifest lists the firmware and storage images.

The WT32-SC01 and WT32-SC01 Plus use nanoflash's Espressif writer. The Nano 33 BLE uses its SAM-BA writer. The Cargo runner uses `nanoflash run` where a target has a manifest. The mise `flash:*` tasks require `FLASH_PORT` and call `nanoflash flash`.

The QEMU image build keeps espflash because it merges the firmware with the emulated flash image. nanoflash does not yet merge QEMU images. The QEMU partition tables remain in their existing CSV files until that capability is available.

The generated WT32 partition tables preserve the existing factory and storage offsets and sizes. The generated Nano linker regions preserve the existing 448 KiB firmware region at `0x10000`, the 512 KiB storage region at `0x80000`, and the 256 KiB RAM region. Decision records 0015 and 0020 remain historical records. Their flashing-tool choices are superseded by this record.
