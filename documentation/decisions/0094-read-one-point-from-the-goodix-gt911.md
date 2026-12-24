# 0094. Read one point from the Goodix GT911

- Status: Proposed
- Date: 2026-12-24
- Source: [Platforms issue 658](https://github.com/xila-project/platforms/issues/658)
- Crates: `xila-drivers-shared`
- Review trigger: A board needs multiple points or a smaller driver crate exposes the point count.

## Context

The graphics loop polls `TouchSensor` for one point. The GT911 reports up
to five points. Between reports the ready bit stays clear, even if a finger
rests on the panel. The firmware treats a read error as a release.

## Decision

Use a single-point driver behind `touch-gt911`. The board selects the
address during reset. Read six bytes from register `0x814E` to get the
status, track identifier and first pair of coordinates in one transaction.
Return the last point when the ready bit is clear. Acknowledge each ready
report, including a malformed one, so the controller can send the next one.
Each ready report replaces the saved point before the acknowledgement. A
report with zero points and a malformed report both clear it. Otherwise,
the next poll would repeat an old press, because the graphics loop already
changed the error into a release.

Reject counts above five and coordinates outside the native panel bounds.
Otherwise, `TouchTransform` could clamp a bad coordinate to the screen edge.

## Impact on the design priorities

On 2026-12-24, we built three programs for `thumbv7em-none-eabihf` with
Rust 1.100.0 and the `release-embedded` optimization settings.
The baseline runs an empty spin loop. Each driver program initializes
one controller and polls it in a loop. Both use the same simulated I2C
bus, an 800 by 480 pixel screen and a cached point. The bus operations,
address, transform and results pass through `core::hint::black_box`.

| Program | Flash memory | Static RAM |
|---|---:|---:|
| Baseline | 24 bytes | 0 bytes |
| Platforms driver | 552 bytes | 16 bytes |
| Adapter for `gt911` 0.3.0 | 1232 bytes | 16 bytes |

Flash memory includes code, read-only data and the Arm exception index.
Static RAM includes the controller with a zero-sized bus. It excludes
the stack. These measurements exclude board firmware.

## Alternatives that were rejected

The blocking driver in [`gt911` 0.3.0](https://docs.rs/gt911/0.3.0/src/gt911/lib.rs.html)
checks the product identifier and decodes the point. An adapter still
has to handle `NotReady`, check the coordinates and apply the transform.
Its `get_touch` method accepts any nonzero count and hides it from the
caller. The measured adapter lacks the count check. The multiple-point
method asserts that the count is at most five. A malformed report can
therefore cause a panic.

Both drivers use `embedded-hal` 1.0.0. Platforms also locks 0.2.7.
The crate uses `embedded-hal-async` 1.0.0, already in the lockfile,
and would add `heapless` 0.8.0 alongside 0.9.3.

## Consequences

Platforms maintains the register access and decoding. The driver saves
680 bytes of flash memory in the test program and adds no dependency.
No board enables it yet. Issue 658 tracks the hardware tests.

## References

- [Goodix GT911 Programming Guide, sections 3.3, 4.2 and 5](https://www.topwaydisplay.com/sites/default/files/2025-05/GT911.pdf)
