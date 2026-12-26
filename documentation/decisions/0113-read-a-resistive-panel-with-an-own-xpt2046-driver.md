# 0113. Read a resistive panel with an own XPT2046 driver

- Status: Proposed
- Date: 2026-12-26
- Source: [Platforms issue 549](https://github.com/xila-project/platforms/issues/549)
- Crates: `xila-drivers-shared`
- Review trigger: a test on a board shows wrong touches, a panel needs a correction of its angle, or a maintained blocking driver appears

## Context

Many low-cost touch boards have a resistive panel with an XPT2046. The controller
is an analog converter. It gives no touch report and no pixels: it converts the
voltages of the panel, which are noisy when the pressure changes. The graphics
loop polls `TouchSensor` for one point and must not wait.

## Decision

- Use a driver behind `touch-xpt2046`, on a blocking `embedded_hal::spi::SpiDevice`.
- One transaction of 21 bytes gives the pressure and four conversions of each axis.
  At 2 MHz it takes 84 microseconds. The driver ignores the first conversion of
  each axis, because the voltage of the panel did not settle.
- The pressure tells if something touches the panel. The interrupt line is not
  necessary, so a board needs one pin less. A touch starts at 300 and ends below
  200. The first value comes from the Arduino library `XPT2046_Touchscreen`. The
  second is an estimate: no panel was measured.
- The noise filter is the median of three conversions. If they differ by more than
  80 of 4,096 steps, the driver keeps the last point.
- The results 0 and 4,095 are not a touch. A bus without a controller gives them.
- The calibration is a constant of the board: two results for each axis and an
  integer scale. `TouchTransform` then rotates the point, as for the other
  controllers.

## Impact on the design priorities

RAM: the driver holds 22 bytes and the bus of the board, and one read uses a frame of
21 bytes on the stack (calculated from the types). Flash memory: not measured. The size
report of the first board that uses the driver includes it. A board without the
feature gets no code and no static data. CPU time: one transaction for each poll. Security and stability: a
bus error ends the touch, and no result can cause a panic. Maintainability: one
file of the driver crate, without a new dependency.

## Alternatives that were rejected

- [`xpt2046` 0.3.0](https://crates.io/crates/xpt2046), from April 2022. It needs
  `embedded-hal` 1.0.0-alpha.7, so it does not accept the bus types of this
  repository.
- [`xpt2046-async` 0.3.3](https://crates.io/crates/xpt2046-async), a fork of a fork
  from July 2026. It waits for the interrupt line in an asynchronous function, but
  the graphics loop polls. It calibrates with floating-point numbers, needs
  `embedded-graphics-core`, does not measure the pressure, and its documentation
  says that the points move around the real position.
- A calibration screen in Settings. It needs a stored format, texts in each
  language and a panel that already works. Look at it again after a test on a board.

## Consequences

Platforms maintains the conversion sequence and the filter. The pressure limits and
the largest difference need a test on a board. A panel with another calibration
needs another build.

## References

- [XPT2046 data sheet](https://www.waveshare.com/w/upload/9/98/XPT2046-EN.pdf):
  tables 5 and 8, and figure 14 (16 clocks for each conversion)
- [`XPT2046_Touchscreen`](https://github.com/PaulStoffregen/XPT2046_Touchscreen)
