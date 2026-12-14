# 0063. Verify hybrid package signatures on the WT32 boards

- Status: Accepted
- Date: 2026-12-14
- Source: Recorded (https://github.com/xila-project/package_manager/issues/123, https://github.com/xila-project/registry/issues/48)
- Crates: `xila-firmware-espressif`, `xila-fs-image`
- Review trigger: a board has less than 8 KiB of free main stack during an installation, or production keys replace the interim root key

## Context

The official registry moves to a root key and a repository key of the suite
`ed25519+slh-dsa-sha2-128s`. The official packages use the same suite. A
hybrid signature is valid only when both of its parts are correct. The
installer verifies it only with the feature `package-slh-dsa-sha2-128s`. The
feature was off on every board until the maintainer approved the stack margin.
The maintainer approved the registry cutover on 14 December 2026.

## Decision

- The WT32-SC01 and WT32-SC01 Plus enable `package-slh-dsa-sha2-128s` by
  default.
- The seeded `xila` repository pins the hybrid root key. These are interim keys
  until Xila 1.0.
- The stack frame check allows the frame of the SLH-DSA verification on the
  WT32-SC01 Plus
  (https://github.com/xila-project/package_manager/issues/145).
- The Nano 33 BLE keeps the verification off
  (https://github.com/xila-project/package_manager/issues/126).

## Impact on the design priorities

Measured on 14 December 2026 on Platforms 7c850ba8, default builds, with and
without the feature.

| Board | Application image (bytes) | Change (bytes) | Static RAM (bytes) | Change (bytes) | Main stack (bytes) |
|---|---:|---:|---:|---:|---:|
| WT32-SC01 | 2,041,168 | +8,640 | 106,728 | 0 | 89,880 |
| WT32-SC01 Plus | 2,747,168 | +12,912 | 236,684 | -8 | 57,928 |

- RAM: no static data. The verification needs stack. The frame of the SLH-DSA
  check is 19,904 bytes. On 9 December 2026, the peak of the main stack during a
  hybrid installation was 45,212 bytes on a WT32-SC01 and 43,772 bytes on the
  WT32-SC01 Plus layout in Espressif QEMU. Nobody measured the peak again on the
  current firmware.
- Flash memory: both images stay inside their budgets.
- CPU time: a hybrid check takes about 119 ms longer for each signature on the
  WT32-SC01.
- Security and stability: a board accepts a registry only when both signatures
  are correct. The smaller margin of the WT32-SC01 Plus is a risk until a board
  confirms it.
- Maintainability: one Cargo feature in each board manifest.

## Alternatives that were rejected

- Keep the feature off: rejected. The boards could not read the official
  registry.
- Enable it only on the WT32-SC01: rejected. The WT32-SC01 Plus could not
  install packages from the registry.
- Keep an Ed25519 registry beside the hybrid registry: rejected. Before Xila
  1.0, Xila replaces old formats.

## Consequences

Firmware and seed images from before this record pin the Ed25519 root key. They
cannot read the hybrid registry. Flash new firmware and seed a new image.

## References

- https://github.com/xila-project/package_manager/issues/123
- https://github.com/xila-project/registry/pull/50
