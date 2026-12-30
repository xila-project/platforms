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
With the feature off, it adds no code and no static data.

`RgbPanel::new` takes an asynchronous `Dpi` and returns the screen device and an
`RgbScanout`. An underrun of the DMA engine shifts the picture. A flash read, a
flash write and other PSRAM traffic can cause one, and the driver does not
detect it. So a board must run `RgbScanout::run`, which restarts the scanout at
a fixed interval of vertical synchronizations. Its documentation gives the
necessary priority. A flash operation masks the interrupts, so the restart after
it can be late and cut one frame.

No board uses this driver yet, no firmware code calls `run`, and nobody has
tested the driver on hardware (platforms#657).

## Design decisions

- [0095. Guard packaged services after a reset](../../documentation/decisions/0095-guard-packaged-services-after-a-reset.md)
- [0106. Keep the Wi-Fi profile in a versioned JSON file without an address](../../documentation/decisions/0106-wifi-profile-without-address.md)
- [0121. Read the Espressif generator as ESP-IDF does](../../documentation/decisions/0121-read-the-espressif-generator-as-esp-idf-does.md)
- [0122. Keep the record of the radio start in one file](../../documentation/decisions/0122-keep-the-radio-start-record-in-one-file.md)
