# 0005. Board portfolio: a small, deeply qualified reference set

- Status: Accepted
- Date: 2026-10-16
- Source: Recorded (an internal planning document; https://github.com/xila-project/platforms/issues/12)
- Crates: `all`
- Review trigger: a board is added, a support tier changes, or the reference set grows

## Context
Xila supports several boards. A broad board matrix would spread the validation
effort thin.

## Decision
The project keeps a small reference set with deep validation. It does not keep a
broad board matrix. It labels support in tiers rather than a binary badge (an
internal planning document; the per-backend capability matrix is issue #12). The
ESP32-S3 is the Tier-0 reference MCU. The platform code already existed, the
boards are cheap, and the dual-core CPU with Wi-Fi and PSRAM gives a capable demo
at MCU cost. The ESP32-C6 is a constraint target: it finds the minimum RAM and
flash envelope and forces bounded allocations on a headless runtime.
The ESP32-C3 adds a headless target without an atomic compare-and-swap
instruction. QEMU verifies its boot. The DevKitM-1 is build-only pending a
hardware test ([platforms#455](https://github.com/xila-project/platforms/issues/455)).
The Arduino
Nano 33 BLE proves the 256 KiB RAM floor. The ESP32-P4 is build-only for now,
until the S3 vertical slice is reliable. Decision 0080 adds generic images
for plain development boards. They are build-only until a person runs them on
a board of each chip. The native and browser runtimes serve
development and demos; they never count as hardware validation (AGENTS.md).

## Impact on the design priorities
RAM and flash memory: the constraint target and the RAM floor drive the budgets.
Maintainability: few boards, each measured. Stability: tiered labels show the
validation depth. CPU time: not measured here.

## Alternatives that were rejected
Supporting many boards with a binary badge. Rejected: a few continuously tested
reference platforms prove more than a long list.

## Consequences
Board builds stay advisory in CI (0023); new boards join the capability matrix
of issue #12 with their support tier.

## References
- an internal planning document.
- https://github.com/xila-project/platforms/issues/12.
- `AGENTS.md`, `examples/boards/README.md`.
