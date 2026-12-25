# 0036. Board crates declare the exposed and withheld GPIO pins

- Status: Accepted
- Date: 2026-11-24
- Source: Recorded (https://github.com/xila-project/platforms/issues/221, https://github.com/xila-project/platforms/pull/222)
- Crates: `xila-board-wt32-sc01, xila-board-wt32-sc01-plus, xila-board-esp32-s3-generic, xila-firmware-espressif, xila-drivers-espressif`
- Review trigger: a new board joins the portfolio, or a driver reconfigures a pin outside the exposed set

## Context

Boards expose only some of their GPIO pins on their connectors. Other pins serve the display, the touch panel, the console, the download circuit, the flash, the PSRAM, the microSD slot or the RS-485 transceiver. Before this rule, no firmware mounted a GPIO controller, and a hard-coded pin list could hand out a pin that the board uses internally.

## Decision

- Each board crate lists its `EXPOSED` connector pins and the pins `USED_BY_BOARD`.
- A `const` assertion fails the build when a pin appears in both lists.
- The board creates the GPIO controller with the complement of the exposed pins as the withheld mask: `Gpio::new(LINES, !pins_mask(&EXPOSED))`.
- The shared firmware mounts `/devices/gpio/pin<number>` for each exposed line when the board provides a controller (`Board::gpio`).
- The ESP32-S3 generic board exposes GPIO 1, 2, 4 to 18 and 21, the pins of the ESP32-S3-DevKitC-1 headers without a board or chip function.
- The WT32-SC01 Plus exposes GPIO 10, 11, 12, 13, 14, 21. The WT32-SC01 exposes GPIO 2, 4, 5, 12, 25, 26, 27, 32, 33, 34, 35, 36. It withholds GPIO 0 (download circuit), 1 (console), 13 to 15, 21 to 23 (display), 18, 19 (touch I2C) and 39 (touch interrupt).

## Impact on the design priorities

- RAM: no runtime cost; the mask is a compile-time value.
- Flash memory: no cost.
- CPU time: no cost.
- Security and stability: this is the main gain. The compile-time check prevents handing out a pin the board needs, which would break boot or the user interface.
- Maintainability: one list per board in the board crate instead of scattered firmware code.

## Alternatives that were rejected

- Hard-coded pin lists per firmware: rejected because they drift between the classic and Plus boards.
- Runtime pin reservation: rejected because the conflict must fail at build time, not at boot.

## Consequences

- New boards must list both sets; the build fails on a conflict.
- The command-line shell exposes the pins through `/devices/gpio/pin<number>`.

The WT32-SC01 withholds GPIO 33 for PWM. The WT32-SC01 Plus withholds GPIO
11 for PWM. Both boards include the PWM pin in `USED_BY_BOARD` so their GPIO
controllers cannot reconfigure it.

## 1-Wire reservation

The `one_wire` feature reserves GPIO 27 on the WT32-SC01 and GPIO 13 on the
WT32-SC01 Plus, and GPIO 7 on the ESP32-S3 generic board. Each board sets the reservation in the GPIO mask at build
time. These pins are separate from the CAN pins.

The Nano 33 BLE uses UARTE0. The board reserves D2 and D3 because the HAL
takes separate receive and transmit pin tokens. The wiring joins the two
pins at the bus. The transmit pin has an open-drain output.

## References

- https://github.com/xila-project/platforms/issues/221.
- https://github.com/xila-project/platforms/pull/222.
- `examples/boards/wt32-sc01/src/firmware/gpio.rs`.
- `examples/boards/wt32-sc01-plus/src/firmware/gpio.rs`.
- `examples/boards/esp32-s3-generic/src/firmware/gpio.rs`.
- `examples/boards/wt32-sc01/README.md`, `examples/boards/wt32-sc01-plus/README.md`.
