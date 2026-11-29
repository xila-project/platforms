# 0007. Seed images: raw MBR disk with one LittleFS partition

- Status: Accepted
- Date: 2026-10-27
- Source: Recorded (https://github.com/xila-project/platforms/pull/1)
- Crates: `xila-fs-image`
- Review trigger: Core changes the disk signature or the LittleFS image format

## Context
The native and browser runtimes need a disk image at first boot. The image must
hold the default Xila hierarchy, the seeded applications and the system
configuration, and it must match the Core revision that mounts it.

## Decision
`tools/fs_image` writes a raw disk. The disk holds a master boot record (MBR)
with the Xila signature and one Xila partition. LittleFS (the flash file system)
lives inside that partition. The tool creates its output exclusively, remounts
the image, and verifies the imported contents and metadata. It never replaces an
existing output file. Sizes are multiples of 512 bytes with a minimum of
1049600 bytes. Host-side population runs on Linux or macOS and opens source
entries relative to directory descriptors; it rejects symbolic links and FIFOs.
Zero timestamps and root ownership keep repeated builds byte-identical.

## Impact on the design priorities
RAM, flash memory, CPU time: none on the device; the image is a build artifact.
Security and stability: the remount and verify step catches a broken image at
build time, before it reaches a device. Maintainability: one tool and one
format, checked by `mise run test:seed`. Measurements: byte-identical repeats
are asserted by the seed tests.

## Alternatives that were rejected
Shipping a directory tree and letting the runtime create the file system at
first boot. That moves the cost to the device, makes the first boot slower and
less reproducible, and skips the build-time verification of the seeded bundles.

## Consequences
`mise run image:native`, `image:browser`, `image:wt32-sc01` and
`image:wt32-sc01-plus` build the seeded disks (platforms#180, platforms#194).
The QEMU examples and the ESP32-P4 board have no seed image. The firmware
formats their storage partition at first boot.

## References
- https://github.com/xila-project/platforms/pull/1.
- https://github.com/xila-project/platforms/pull/180.
- https://github.com/xila-project/platforms/pull/194.
- `tools/fs_image/README.md` in this repository.
