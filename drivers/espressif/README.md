# xila-drivers-espressif

## Console interrupts

Enable `terminal-interrupt` with `console`. The console task delivers
Control+C from the UART, USB Serial/JTAG and USB serial transports.
The UART interrupt handler records the request and wakes the console task.

## Service guard

The optional `service-guard` feature reserves four bytes of retained RAM.
They count the starts of the packaged services. After three starts that no
stable run follows, the firmware skips the services. With crash reports, the
limit is two. The firmware clears the count after 10 minutes of uptime, then
starts skipped services. The power controller clears the count before a
requested restart.

## Parallel RGB panel

The optional `rgb-panel` feature adds `drivers_espressif::rgb_panel::RgbPanel`
over esp-hal's LCD_CAM peripheral on the ESP32-S3, with one 64-byte-aligned
RGB565 frame buffer in PSRAM (80 MHz octal PSRAM for 800x480 panels) and the
`DirectCharacterDevice` screen contract. Boards pass timings in `PanelTiming`.
With the feature off, it adds no code and no static data. Flash writes stall
the shared external memory bus and shift panel phase: call `RgbPanel::restart`
afterwards, or `RgbPanel::pause` before and `RgbPanel::restart` after. No board
uses this driver yet, and nobody has tested it on hardware (platforms#657).

## Design decisions

- [0095. Guard packaged services after a reset](../../documentation/decisions/0095-guard-packaged-services-after-a-reset.md)
