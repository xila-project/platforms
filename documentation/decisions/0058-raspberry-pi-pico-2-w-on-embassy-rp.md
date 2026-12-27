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
the port must build in CI and wait for hardware. Decision 0054 moved the
Cortex-M executor to `drivers/shared`. The heap manager and the USB console of
`drivers/nordic` had no nRF52840 code except the USB driver type and its
interrupts.

## Decision

- The RP2350 drivers (`drivers/raspberry_pi`) use `embassy-rp` 0.10. It uses
  the same embassy versions as `embassy-nrf` 0.11, so the Nordic and the
  RP2350 drivers share one embassy stack.
- The RP2350 drivers use the Cortex-M executor of `drivers/shared`
  (`cortex-m-executor`, decision 0054). The heap manager moves to
  `drivers/shared` behind its own feature, `cortex-m-heap`, because the STM32
  drivers have their own heap. The serial console moves there too, with two
  transports: USB CDC-ACM over any `embassy-usb` driver (`usb-console`) and a
  UART over `embedded-io-async` (`uart-console`). The chip crates keep their
  public modules as re-exports.
- The board crate is `examples/boards/raspberry-pi-pico-2-w`. Its nanoflash
  layout gives 2 MiB to the firmware and 2 MiB to LittleFS. The firmware
  starts a headless shell over the USB console, like the Nano 33 BLE.
- Resets go through the watchdog, because `SCB::sys_reset` resets only core 0
  on the RP2350. After three crashes in a row, the board enters the USB boot
  mode of its ROM. The "1200 bps touch" also enters it. The boot ROM also
  reboots through the watchdog, so watchdog scratch register 1 marks a running
  watchdog, and only a timeout with the marker counts as a watchdog reset.
- The stack limit register (MSPLIM) is the end of the heap. A stack overflow
  is a hard fault, not a silent write over the heap. Coroutine stacks come
  from the heap, below the limit, so a switch to one faults: platforms#483
  must be fixed before an executable runs on a coroutine stack on this board.
- The TRNG driver reads the registers itself. The blocking driver of
  `embassy-rp` panics on a CRNGT or von Neumann error and waits without a
  limit. The driver of Xila resets the TRNG at most four times in one read,
  then returns an error.
- `nanoflash image build --format uf2` writes the UF2 file, and nanoflash
  writes the flash over PICOBOOT. Until 2026-12-26 a script of this
  repository wrote the file, because nanoflash 0.1 had neither.
- The CI job of the board is advisory until a board starts the firmware.

## Impact on the design priorities

RAM and flash memory: measured on 2026-12-13, the image is 331,224 bytes and
the static RAM is 2,452 bytes, which leaves 485 KiB (497,260 bytes) of heap.
The move of the heap manager and the console to `drivers/shared` makes the
`.text` of the Nano 33 BLE 24 bytes larger (321,140 to 321,164 bytes against
main after decision 0054) and changes no other section.
CPU time: not measured; a flash erase stops interrupts for tens of
milliseconds, and a read of the random device blocks the executor for about
4 ms. Security and stability: the TRNG keeps its health checks and fails
without a panic; the stack limit stops an overflow; the crash limit keeps a
failing firmware replaceable without a debug probe. Maintainability: the
Nordic heap manager and console serve both chips instead of being copied.

## Alternatives that were rejected

- `rp235x-hal` (rp-hal): blocking drivers and `usb-device` instead of
  `embassy-usb`, so the shared executor and console do not apply.
- A copy of the Nordic heap manager and console in the new crate: two copies
  to maintain.
- The executor and the heap behind one feature: the STM32 drivers use the
  executor with a heap of their own.
- `elf2uf2-rs` or `picotool uf2 convert` in CI: a new tool to install for a
  conversion of about 40 lines.
- Wi-Fi in the first pull request: the Espressif Wi-Fi driver is about 1,700
  lines, and the radio firmware takes about 230 KiB of flash. It is
  platforms#460.

## Consequences

The Nordic crate depends on `drivers/shared` with the `cortex-m-executor`,
`cortex-m-heap` and `usb-console` features. The `embassy-usb` handler and
interface counts are set in `drivers/shared` for bare-metal Arm targets only,
because the Espressif crate sets other counts and the features exclude each
other. STM32 and Espressif use the shared output queue and keep their own
transports (platforms#473). The firmware mounts the storage with the shared mount of 0055,
which formats only blank storage. No emulator boots the RP2350 (QEMU and
Renode have no RP2350 machine on 2026-12-13), so the first start needs a
board.

## References

- https://github.com/xila-project/platforms/issues/456.
- `examples/boards/raspberry-pi-pico-2-w/README.md`, `drivers/raspberry_pi/README.md`.
- Decision records 0005, 0006, 0039, 0041, 0042, 0054.
