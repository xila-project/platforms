# 0031. microSD card support on the WT32-SC01 Plus

- Status: Accepted
- Date: 2026-11-24
- Source: Recorded (https://github.com/xila-project/platforms/pull/218)
- Crates: `xila-drivers-shared, xila-drivers-espressif, xila-firmware-espressif, xila-board-wt32-sc01-plus`
- Review trigger: a card of 4 GiB or more misreads, or the single-sector transfers become the bottleneck (issue #220)

## Context
The WT32-SC01 Plus has a microSD slot. The board needs removable storage that
does not wear the internal flash.

## Decision
The firmware probes the card once at boot. It exposes `/devices/storage/sd_card`
and mounts LittleFS at `/media/sd_card`. With no card it logs one line and
continues. `drivers/espressif` adds an `SdCard` type behind the `sd-card`
feature. It runs the native SD mode protocol over the SDHOST controller with a
1-bit bus. The bus uses clock GPIO 39, command GPIO 40 and data GPIO 38. GPIO
41 is held high before the first command, so the card selects SD mode and not
SPI mode. The card clock is 20 MHz. `drivers/shared` adds `SectorBlockDevice`:
a byte-addressed block device over 512-byte sectors. It reports 4096-byte
blocks to the file system. It holds one sector buffer and does
read-modify-write for partial sectors. The firmware never formats a card
without confirmation. The optional `storage-format` feature registers the
card with the virtual file system. The `format /devices/storage/sd_card`
command confirms the erase and then formats and mounts the card immediately.
The WT32-SC01 Plus enables this feature by default.

## Impact on the design priorities
Flash memory: the support adds about 60 KiB; measured on the WT32-SC01 Plus
(`release-embedded`): the application grows to 3,498,944 bytes, 83.42% of the
4 MiB factory partition (platforms#218). RAM: one sector buffer; no transfer
allocates memory. Stability: a second caller gets `ResourceBusy`. A card
without LittleFS stays unmounted and unchanged. CPU time: single-sector
transfers with the processor waiting. Measured on a 59.47 GiB SDXC card in
native 1-bit mode at 20 MHz (platforms#218): 250 KiB/s write (256 KiB in 1,022
ms) and 677 KiB/s read (256 KiB in 378 ms) with 4096-byte blocks; 227 KiB/s
write (256 KiB in 1,129 ms) and 176 KiB/s read (256 KiB in 1,458 ms) with
512-byte blocks.

## Alternatives that were rejected
SPI mode. Rejected: native SD mode works with `esp_hal::sdmmc`, so SPI is not
built. 512-byte LittleFS blocks. Rejected: the lookahead bitmap fills after
each 2 MiB of new data, and the measured read rate drops from 677 to 176 KiB/s
and the write rate from 250 to 227 KiB/s (platforms#218). A boot request
file was used until Core provided the format operation (platforms#219).

## Consequences
The root of a new card gets the permissions of a shared directory. GPIO 38 is
shared with the RS-485-B connector. Detection happens at boot only; there is
no card-detect line.

## References
- https://github.com/xila-project/platforms/pull/218.
- https://github.com/xila-project/platforms/issues/219.
- https://github.com/xila-project/platforms/issues/220.
