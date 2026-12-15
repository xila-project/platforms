# 0067. Repeat a hardware pulse on ESP32-P4

- Status: Proposed
- Date: 2026-12-15
- Source: Recorded (https://github.com/xila-project/platforms/issues/337)
- Crates: `xila-drivers-espressif`, `xila-board-esp32-p4-function-ev-board`
- Review trigger: The vendor enables LEDC or MCPWM on ESP32-P4, or a board measurement shows a glitch on the pin.

## Context

The pinned esp-hal 1.3.0 enables the remote control peripheral (RMT) on
ESP32-P4. It does not expose LEDC or MCPWM for that chip. Without a PWM
peripheral, the board has no hardware pulse output (issue 337). RMT can repeat
one pair of levels without a periodic interrupt. Each duration has 15 bits.
Zero duration is an end marker, so a pair never contains a zero.

## Decision

Use RMT channel 0 to repeat one pulse on GPIO 6 ([J1 pin 15](https://docs.espressif.com/projects/esp-dev-kits/en/latest/esp32p4/esp32-p4x-function-ev-board/user_guide.html#header-block)).
Pin 14 next to it is a ground for a measurement. The J1 table of the user
guide lists the pin as a plain GPIO. The pin choice follows these rules:

- The pin is not a strapping pin (GPIO 34 to 38).
- The board firmware uses no other function of the pin. The other features
  use GPIO 20 (ADC1), GPIO 37 and 38 (UART0) and, in
  [platforms#539](https://github.com/xila-project/platforms/pull/539), GPIO 21
  and 22 (CAN). The user guide gives GPIO 7 and 8 to the codec and camera
  I2C, GPIO 26 and 27 to the display adapter and GPIO 0, 1 and 45 to
  functions that are off in the default hardware.
- GPIO 2 to 5 stay free for JTAG.

The first draft used GPIO 21 and conflicted with the CAN pins. The board
crate lists every pin that it gives to a driver. The build stops with
a constant evaluation error when two entries are equal, so two features
cannot share a pin again. The schematic was not read. The choice rests on
the user guide.

- Tick rate: 2 MHz from 100 Hz to 20 kHz. At 20 kHz a period has 100 ticks,
  so a step of 1 per mille is below one tick and the finest step is one tick.
- Frequencies below 100 Hz use 500 kHz. A period needs at most 32,767 ticks.
  Then both halves fit 15 bits for any duty, because one half can be a
  single tick. At 2 MHz this limit is 61 Hz. At 500 kHz it is 15.26 Hz. The
  minimum is 16 Hz. This range includes the 50 Hz of a servo.
- Duty is 0 to 1000 per mille. The adapter rounds to the nearest tick. A
  nonzero duty below the maximum keeps at least one tick of each level.
- A constant level (zero or full duty, disabled output) splits the period in
  two equal halves of the same level.
- A change stops the pulse and starts another. Between the two, the pin takes
  the idle level. The adapter sets the idle level to the first level of the
  next pulse. A constant output, an inverted disabled output and a full
  duty output stay at their level. A pulse that changes level can be cut short.
- The readback frequency is the nearest hertz of the real period. The period
  is a whole number of ticks, so 3000 Hz is 667 ticks and reads back 2999 Hz.
- The adapter reports no atomic update of frequency and duty.
- The feature is off by default until the board test.

## Impact on the design priorities

- RAM and flash: see the build comparison in the pull request. The feature
  adds the adapter, the RMT driver code that it links and one pinned frame.
- CPU time: no periodic interrupt. An update runs the pinned future once.
- Security and stability: the critical section of an update covers one
  poll. The stop of a loop returns at once because ESP32-P4 stops the
  transmission immediately.
- Maintainability: one adapter file and a pure pulse module with host tests.

## Alternatives that were rejected

- Bit-bang with a timer interrupt: rejected. It costs CPU time and jitters.
- Wait for the vendor LEDC or MCPWM driver: rejected for now. The board has
  no PWM until then. Replace this adapter when the vendor driver exists.
- One tick rate of 2 MHz with a minimum of 100 Hz: rejected. It excludes 50 Hz.
- One tick rate of 500 kHz: rejected. It gives 4 percent steps at 20 kHz.

## Consequences

Measure J1 pin 11 against J1 pin 14 at 16 Hz, 50 Hz, 100 Hz, 1 kHz and 20 kHz.
Check 0, 25, 50 and 100 percent duty, both polarities and a disabled output.
Check the level on the pin during an update with the output enabled and
disabled in both polarities, and the level at boot before the first update.
Record the actual frequency and high time in issue 337.

## References

- [Platforms issue 337](https://github.com/xila-project/platforms/issues/337)
- [Decision 0066](0066-wt32-analog-input.md), the ADC that shares the board
