# xila-drivers-stmicroelectronics

Xila drivers for the STM32 microcontrollers, on `embassy-stm32`: executor,
serial console, heap, memory protection and caches, random number generator,
serial NOR flash (N25Q128A), power and watchdog. The board crate owns the pins
and the clock tree. The only board is
[STM32F746G-DISCO](../../examples/boards/stm32f746g-discovery).

| Feature | Default | Effect |
|---|---|---|
| `stm32f746ng` | On | Selects the STM32F746NG |
| `sdram` | Off | Adds a second heap region for external SDRAM |
| `watchdog` | Off | Adds the independent watchdog (IWDG) |

## Design decisions

- [0054. STM32F746G-DISCO: storage, memory and emulator](../../documentation/decisions/0054-stm32f746g-discovery.md)

Enable `terminal-interrupt` to let the serial receive task send Control+C
to the foreground command in canonical mode.
