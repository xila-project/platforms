# 0098. Seed Hardware Lab in the browser, native and WT32-SC01 Plus images

- Status: Accepted
- Date: 2026-12-24
- Source: Recorded in [platforms#516](https://github.com/xila-project/platforms/issues/516)
- Crates: `xila-wasm-example`, `xila-native-example`, `xila-fs-image`
- Review trigger: a board image gets Hardware Lab, or the virtual lines change

## Context

Hardware Lab (`dev.xila.hardware-lab`) inspects, configures and drives the GPIO
lines of `/devices/gpio`. It shows the hardware access of Xila without a
terminal. A buyer who has no board sees Xila only in the browser demonstration.
The browser and native examples already mount four virtual lines with the default
Cargo feature `virtual-gpio`. No image contained the application.

## Decision

The browser and native profiles seed the released Hardware Lab 0.1.1. The guest
build of Platforms CI includes `xila-hardware-lab`. No board profile changes. A
board image gets the application in a later decision, after a check of its flash
memory and of the lines that the board mounts.

The application gets no special mode for the demonstration. The Help panel of the
browser page says that the lines are virtual and connected in pairs.

## Impact on the design priorities

RAM and flash memory: no board image changes, and no runtime code changes. The
seed images keep their size of 16 MiB. The application uses a part of the free
space (release archive: 69,120 bytes). RAM is in use only while the application runs. CPU time: none while
the application is closed. Security: the application has no extra capability. The
GPIO nodes keep their permissions. Maintainability: one more entry in the bundle
lock file, which changes with each release of the application.

## Alternatives that were rejected

- Seed only the browser image. The native example mounts the same lines, and the
  two profiles hold the same applications except Dashboard.
- Seed the WT32 images in the same change. Their flash memory budget needs a
  separate measurement.

## Consequences

The registry holds an entry for 0.1.1 with the same digest and package key, so
the seeded package and the package of the official repository are the same.

## References

- `tools/fs_image/profiles/browser.txt`, `native.txt`, `wt32-sc01-plus.txt` and `bundles.lock.json`.
- `drivers/shared/src/devices/virtual_gpio.rs`.
- `examples/wasm/README.md`, section "Hardware Lab".

## Update (2026-12-26)

The update of 2026-12-27 replaces this one for the WT32-SC01.

Both WT32 profiles (`wt32-sc01.txt` and `wt32-sc01-plus.txt`) now seed the
released `dev.xila.hardware-lab` 0.1.1 bundle. Both boards enable the `gpio`
feature by default and mount connector pins under `/devices/gpio` (11 pins on
WT32-SC01 and 5 pins on WT32-SC01 Plus).

Measured from the released `.xpk` archives in `bundles.lock.json` (LittleFS
block size 4,096 bytes):

- `dev.xila.hardware-lab-0.1.1-wasm32-wasip1.xpk`: 69,120 bytes archive,
  64,963 bytes unpacked, 18 file blocks (73,728 bytes) worst case.
- WT32-SC01 (`0xD0000`, 851,968 bytes, 208 blocks): 321,024 bytes of `.xpk`
  archives (3 applications), 309,085 bytes unpacked, 82 file blocks (335,872
  bytes) worst case, 126 blocks (516,096 bytes) free before LittleFS metadata.
- WT32-SC01 Plus (`0x3E0000`, 4,063,232 bytes, 992 blocks): 1,369,600 bytes of
  `.xpk` archives (11 applications), 1,322,384 bytes unpacked, 350 file blocks
  (1,433,600 bytes) worst case, 642 blocks (2,629,632 bytes) free before
  LittleFS metadata.

## Update (2026-12-27)

The profile `wt32-sc01.txt` does not seed Hardware Lab any more. The profile
`wt32-sc01-plus.txt` keeps it. The count of 2026-12-26 did not include the
metadata of LittleFS, where each directory takes two blocks. On a WT32-SC01, the
image with the three applications had about 8 free blocks after the first
account. The first launch of an application needs 8 to 10 blocks for its
directories, so the applications stopped with `No space left`
([platforms#853](https://github.com/xila-project/platforms/issues/853)).

With the application releases of 2026-12-27, Hardware Lab takes 27 blocks of
4,096 bytes. The image with it leaves 7 free blocks after the first account, and
the image without it leaves 34. Each `image:` task of a board now runs
`first_start`, which measures this space. The numbers of all images are in
[Space for the first use](../../tools/fs_image/README.md#space-for-the-first-use).
A larger storage partition would take flash memory from the firmware.

To use Hardware Lab on a WT32-SC01, first remove another application. The default
firmware of this board has no network. Use a firmware with the Cargo feature
`development_transfer`, copy the `.xpk` archive and the public key of its
publisher to the board, then run
`sudo package install ARCHIVE --public-key PUBLISHER_KEY`
([procedure](../../examples/boards/README.md#install-a-package-without-a-network)).
An installation needs more space than the installed files: 52 free blocks were not
sufficient for Calculator (95,744 bytes).
