# Cortex-M firmware

The startup steps that the headless Cortex-M boards share:

- Arduino Nano 33 BLE (`examples/nano_33_ble`);
- STM32F746G-DISCO (`examples/boards/stm32f746g-discovery`);
- Raspberry Pi Pico 2 W (`examples/boards/raspberry-pi-pico-2-w`).

Each board keeps its own `run` function in `src/firmware.rs`. That function
shows the order of the startup and holds the steps that are different on the
board. It uses the macros of this crate for the steps that are the same:

| Step | Macro or function |
|---|---|
| Create the virtual file system, mount the memory file systems and create the directories | `mount_virtual_file_system!` |
| Give the power device to root and the sudo group | `delegate_power_device!` |
| Start the shell and get its `JoinHandle` | `start_shell!` |
| Run the shell for one session | `run_shell_session!` |
| Run one step in its own heap block and stack frame | `boxed` |
| Stop the system after a lifecycle request | `shut_down!` |

A step comes here only when the flash memory and the static RAM of the three
boards do not grow
([decision 0104](../../documentation/decisions/0104-share-the-startup-of-the-cortex-m-boards.md)).
The size reports of continuous integration show the values.
