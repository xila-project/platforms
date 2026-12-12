# 0048. Use compact software SHA-2 on Espressif targets

- Status: Accepted
- Date: 2026-12-08
- Source: Recorded (https://github.com/xila-project/platforms/issues/390)
- Crates: `xila-board-wt32-sc01`, `xila-board-wt32-sc01-plus`, `xila-board-esp32-s3-qemu`, `xila-board-esp32-c6-qemu`, `xila-board-esp32-p4-function-ev-board`
- Review trigger: login or application launch is too slow on a board, the WT32-SC01 Plus enables TLS, the ESP32-S3 uses hardware HMAC or digital signatures, or `ed25519-dalek` adds a streaming verifier that can use a different digest implementation

## Context

The default software implementation in `sha2` unrolls the compression rounds.
The compact implementation uses a loop. The Nano 33 BLE already uses the
compact implementation (decision 0015). In the 8 December 2026 audit, the
default SHA-2 implementation used 99,871 bytes of flash on the WT32-SC01.

## Decision

Select compact software SHA-2 for each Espressif target. Apply the same setting
to the WT32-SC01 radio build because its encoded Rust flags replace the target
flags.

## Impact on the design priorities

The 8 December 2026 audit measured flash savings of 62,804 bytes on the
WT32-SC01 and 59,336 bytes on the WT32-SC01 Plus. In a linked probe, both
software implementations used the same static RAM and had the same hash
context sizes. The compact loop can take more CPU time for each block.
The on-board login and launch times are pending measurement.

## Alternatives that were rejected

- Keep the unrolled implementation. It uses more flash on both WT32 boards.
- Use the hardware SHA unit. On the ESP32, the unit cannot restore a hash state.
  A second concurrent hash needs the software fallback. With that fallback,
  the probe used 9,820 more bytes of flash and 208 to 248 more bytes of RAM per
  context. The ESP32-C6 has no hardware SHA-512. On the ESP32-S3, the hardware
  path saved 144 bytes of flash and used 44 more bytes of static RAM and 44 to
  84 more bytes of RAM per context. The Ed25519 streaming verifier uses software
  SHA-512. Using the hardware unit for that check would require a copy of the
  signed manifest or a change to the verifier. The CPU gain was not measured.

## Consequences

The hash algorithms and firmware features stay the same. Time a login and
the launch of the largest seeded application on the classic WT32-SC01 to check
the cost of the compact loop.

## References

- https://github.com/xila-project/platforms/issues/390.
- https://github.com/xila-project/core/issues/1010.
- `.cargo/config.toml`, `tools/dev/build_espressif_image.sh`.
