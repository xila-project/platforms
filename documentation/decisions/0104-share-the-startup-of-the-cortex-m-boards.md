# 0104. Share the startup steps of the headless Cortex-M boards

- Status: Accepted (0127 supersedes the rejection of a single entry point for the products that use `xila-system`; the Cortex-M boards do not use it)
- Date: 2026-12-25
- Source: Recorded (https://github.com/xila-project/platforms/issues/467)
- Crates: `xila-firmware-cortex-m`, `xila-nano-33-ble-example`, `xila-board-stm32f746g-discovery`, `xila-board-raspberry-pi-pico-2-w`, `xila-drivers-shared`, `xila-firmware-espressif`, `xila-wasm-example`, `xila-native-example`
- Review trigger: the compiler joins nested futures without more code, a shared step makes one of the three boards larger, or a board needs a different shared step

## Context

The Arduino Nano 33 BLE, the STM32F746G-DISCO and the Raspberry Pi Pico 2 W
start with almost the same steps. Each board had its own copy in
`src/firmware.rs`, so a correction was necessary three times. Flash memory and
RAM come before maintainability: shared code is acceptable only when no board
grows.

## Decision

- The crate `firmware/cortex_m` holds the steps that are the same. It selects
  no chip and has no driver.
- Each step is a macro that expands in the asynchronous `run` function of the
  board, and awaits there. `run` shows the steps in their order, and holds the
  differences between the boards.
- The steps move one part at a time. The size reports of the three boards must
  show no more code, constants or static RAM. If a part makes a
  board larger, the copies of this part stay.
- The first part has the creation of the virtual file system, the permissions of
  the power device, the shell session and the shutdown.
- The second part has the standard devices of `/devices` (29 December 2026).
  `drivers_shared::standard_devices::mount_standard_devices` mounts them. It is
  a function in `drivers_shared`, not a macro in `firmware/cortex_m`:
  - The Espressif firmware and the browser mount the same devices. They do not
    depend on `firmware/cortex_m`.
  - The step needs only the virtual file system and two devices of
    `drivers_core`. The products already have these crates. No product gets a
    new dependency.
  - The function holds one loop. One await in each product replaces thirteen.
    The measured images are not larger, although the function adds a future.
- The third part has the power device (29 December 2026).
  `drivers_shared::standard_devices::mount_power_device` mounts it, for all six
  products. It replaces the macro of the first part and three copies. The node
  has the sudo group and the permissions 660 at the mount. Before, the node had
  the default permissions (766) from the mount to the change. No task of a user
  ran in that time. Now it never has them.

## Impact on the design priorities

- RAM: the static RAM of the three boards does not change.
- Flash memory, first part (platforms#784, 26 December 2026, compared with
  `540776cd`): -120 bytes on the STM32F746G-DISCO and 0 bytes on the Raspberry
  Pi Pico 2 W. The image of the Nano 33 BLE has 8 bytes more, which are filler
  between the functions: the code without the filler has the same 334,874 bytes.
- Flash memory, standard devices (29 December 2026, compared with
  `3226cb81`): -336 bytes on the Arduino Nano 33 BLE and -1,248 bytes on the
  ESP32 generic board. The static RAM of both boards does not change.
  Differences of a few hundred bytes are noise of the link-time optimization.
  These numbers show no growth, not a gain.
- CPU time: no change in the work of the startup.
- Flash memory, power device (29 December 2026): -392 bytes on the Arduino
  Nano 33 BLE and -256 bytes on the ESP32 generic board, which is noise. The
  static RAM of both boards does not change.
- Security and stability: the products give the power device the same group and
  permissions from one place, and it never has more.
- Maintainability: this is the main gain. One place holds each shared step.

## Alternatives that were rejected

- One generic `run` function with a trait for the board, as a single entry
  point. The order of the startup is then not visible in the board, and the
  boards have different steps between the shared ones: pins, header
  peripherals, code store and stack report.
- Asynchronous functions that are not generic. The code is easier to read and
  the compiler checks it one time. Each function adds a future to `run`. The
  image of the STM32F746G-DISCO grew by 584 bytes (400 bytes of code and 180
  bytes of constants), with no change of the static RAM (platforms#784,
  26 December 2026).
- The steps that need the executables or the lifecycle subsystem in
  `drivers_shared`. That crate has drivers and does not depend on them. Each
  target would get these dependencies. For this reason, the caller gives the
  path of the power device to `mount_power_device`.
- The Espressif firmware in the same change. It has other steps between the
  shared ones, for example the restart guard and the task yields.

## Consequences

- The compiler checks a macro step only in the build of a board.
- A panic in a shared step reports the line of the macro call in the board. The
  message names the operation that failed.
- The subsystems, the watchdog, the peripheral devices, the accounts and the
  executables are still copies.
