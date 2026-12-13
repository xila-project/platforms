# 0058. Raspberry Pi Pico 2 W on embassy-rp, with the Cortex-M runtime shared

- Status: Accepted
- Date: 2026-12-13
- Source: Recorded (https://github.com/xila-project/platforms/issues/456)
- Crates: `xila-drivers-raspberry-pi`, `xila-drivers-shared`, `xila-drivers-nordic`, `xila-board-raspberry-pi-pico-2-w`
- Review trigger: the first start on a Pico 2 W, the cyw43 Wi-Fi driver, or a third Cortex-M driver crate

## Context

Xila had no board with a Raspberry Pi microcontroller. The Raspberry Pi Pico 2
W has an RP2350A (two Cortex-M33 cores, 520 KiB of SRAM), 4 MiB of QSPI flash
and a CYW43439 radio. The maintainer had no board when the port started, so
the port must build in CI and wait for hardware. The executor, the heap
manager and the USB console of `drivers/nordic` had no nRF52840 code except
the USB driver type and its interrupts.

## Decision

- The RP2350 drivers (`drivers/raspberry_pi`) use `embassy-rp` 0.10. It uses
  the same embassy versions as `embassy-nrf` 0.11, so the Nordic and the
  RP2350 drivers share one embassy stack.
- The Cortex-M executor and heap manager move to `drivers/shared` behind the
  `cortex-m` feature. The serial console moves there too, with two
  transports: USB CDC-ACM over any `embassy-usb` driver (`usb-console`) and a
  UART over `embedded-io-async` (`uart-console`). The chip crates keep their
  public modules as re-exports.
- The board crate is `examples/boards/raspberry-pi-pico-2-w`. Its nanoflash
  layout gives 2 MiB to the firmware and 2 MiB to LittleFS. The firmware
  starts a headless shell over the USB console, like the Nano 33 BLE.
- Resets go through the watchdog, because `SCB::sys_reset` resets only core 0
  on the RP2350. After three crashes in a row, the board enters the USB boot
  mode of its ROM. The "1200 bps touch" also enters it.
- `tools/dev/uf2.py` writes the UF2 file. Nanoflash 0.1 has no UF2 and no
  PICOBOOT writer.
- The CI job of the board is advisory until a board starts the firmware.

## Impact on the design priorities

RAM and flash memory: measured on 2026-12-13, the image is 331,464 bytes and
the static RAM is 2,460 bytes, which leaves about 497 KiB of heap. The move to
`drivers/shared` makes the `.text` of the Nano 33 BLE 64 bytes smaller and
changes no other section. CPU time: not measured; a flash erase stops
interrupts for tens of milliseconds. Security and stability: the TRNG keeps
its health checks; the crash limit keeps a failing firmware replaceable
without a debug probe. Maintainability: about 700 lines of Nordic code serve
both chips instead of being copied.

## Alternatives that were rejected

- `rp235x-hal` (rp-hal): blocking drivers and `usb-device` instead of
  `embassy-usb`, so the shared executor and console do not apply.
- A copy of the Nordic executor, heap manager and console in the new crate:
  two copies to maintain.
- `elf2uf2-rs` or `picotool uf2 convert` in CI: a new tool to install for a
  conversion of about 40 lines.
- Wi-Fi in the first pull request: the Espressif Wi-Fi driver is about 1,700
  lines, and the radio firmware takes about 230 KiB of flash. It is a
  follow-up of platforms#456.

## Consequences

The Nordic crate depends on `drivers/shared` with the `cortex-m` and
`usb-console` features. The `embassy-usb` handler and interface counts are set
in `drivers/shared` for bare-metal Arm targets only, because the Espressif
crate sets other counts and the features exclude each other. No emulator
boots the RP2350 (QEMU and Renode have no RP2350 machine on 2026-12-13), so the
first start needs a board.

## References

- https://github.com/xila-project/platforms/issues/456.
- `examples/boards/raspberry-pi-pico-2-w/README.md`, `drivers/raspberry_pi/README.md`.
- Decision records 0005, 0006, 0039, 0041, 0042.
