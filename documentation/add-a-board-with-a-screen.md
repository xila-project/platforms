# Add a board with a screen

This guide takes a new Espressif board from a folder to a pull request. It uses
the WT32-SC01 Plus ([`examples/boards/wt32-sc01-plus`](../examples/boards/wt32-sc01-plus))
as the example of a complete board: an ESP32-S3 with a 480 x 320 panel on an
8080 bus, a capacitive touch controller and PSRAM.

The new board in this guide is `my-panel`. Its display name is `My Panel`.
Replace both names with yours.

The guide has three parts. Each part ends with something that you can check:

| Part | Result | Necessary for |
|---|---|---|
| [1. Start the board](#part-1-start-the-board) | A firmware image and a serial console | A pull request |
| [2. Start the screen](#part-2-start-the-screen) | The graphical session with touch | A board with a screen |
| [3. Publish an image](#part-3-publish-an-image) | Release files and the website installer | A published image |

Send part 1 and part 2 as one pull request. Send part 3 later as another pull
request, after a test on the board.

A port must be a folder of this repository. A build from another repository is
not supported ([platforms#659](https://github.com/xila-project/platforms/issues/659)).

## Before you start

Open an issue in this repository first, to agree that the board belongs here.
Decision [0005](decisions/0005-board-portfolio.md) explains why Xila keeps few
boards.

### Check that the drivers exist

Compare the board with this table before you write code. "Supported" means that
a board of this repository uses the code. "Not supported" means that you must
write a driver first.

| Part | Supported | Not supported |
|---|---|---|
| Display bus | 8080 with 8 data lines, ESP32-S3 only ([`lcd.rs`](../drivers/espressif/src/lcd.rs)). 4-wire SPI, ESP32 only ([`spi_display.rs`](../drivers/espressif/src/spi_display.rs)) | Parallel RGB ([platforms#657](https://github.com/xila-project/platforms/issues/657)), 8080 with 16 data lines, SPI on the ESP32-S3, quad SPI, MIPI DSI |
| Panel controller | ST7796 ([`panel.rs`](../firmware/espressif/src/panel.rs)). ILI9341 and ST7789 on 4-wire SPI ([`screen.rs`](../examples/boards/esp32-2432s028r/src/firmware/screen.rs)), without a test on hardware | Each other controller. The [`mipidsi`](https://github.com/almindor/mipidsi) library has a model for many of them: see [Use another panel](#use-another-panel) |
| Resolution | 480 x 320 and 320 x 240, landscape. With DMA flushes, `start_landscape` of [`panel.rs`](../firmware/espressif/src/panel.rs) accepts each size up to 480 columns | More than 480 columns. A bus without DMA flushes needs your own panel module for each other size |
| Pixel format | RGB565, high byte first | RGB666 and RGB888 |
| Touch controller | FT6336U on I2C at address `0x38`, one point, polled ([`ft6336.rs`](../drivers/shared/src/devices/touch/ft6336.rs)). XPT2046 on SPI, one point, polled ([`xpt2046.rs`](../drivers/shared/src/devices/touch/xpt2046.rs)), without a test on hardware | CST816. The touch interrupt line is not used |
| Backlight | One pin with pulse-width modulation, active high ([`backlight.rs`](../firmware/espressif/src/backlight.rs)) | A backlight behind a power management chip or an I2C expander |
| PSRAM of the ESP32-S3 | Quad SPI at 80 MHz ([`hardware.rs`](../examples/boards/wt32-sc01-plus/src/hardware.rs)) | Octal SPI. esp-hal has `PsramMode::OctalSpi`, but no board uses it and no test on hardware exists ([platforms#606](https://github.com/xila-project/platforms/issues/606)) |

The [GT911 driver](../drivers/shared/README.md#capacitive-touch-controllers)
is available with the `touch-gt911` feature. No board uses it yet. It still
needs the [hardware tests in platforms#658](https://github.com/xila-project/platforms/issues/658).

The [XPT2046 driver](../drivers/shared/README.md#resistive-touch-controller) for
resistive panels is available with the `touch-xpt2046` feature. The ESP32-2432S028R
uses it. No test on hardware exists
([platforms#549](https://github.com/xila-project/platforms/issues/549)).

[platforms#549](https://github.com/xila-project/platforms/issues/549) lists popular touch screen boards and the drivers that they need.

### Select the board to copy

| Your board | Copy |
|---|---|
| ESP32-S3 with an 8080 panel | [`wt32-sc01-plus`](../examples/boards/wt32-sc01-plus), the example of this guide |
| ESP32 with an SPI panel | [`wt32-sc01`](../examples/boards/wt32-sc01). It has one firmware slot and other names for its partitions |
| ESP32 without PSRAM, with an SPI panel and an XPT2046 | [`esp32-2432s028r`](../examples/boards/esp32-2432s028r). No board has run it yet |
| No screen | The generic board of the chip: see [Generic development boards](../examples/boards/README.md#generic-development-boards) |

### Collect the data of the board

Get these values from the schematic and the data sheets:

- the module, the flash size, and the PSRAM size and mode (quad or octal);
- the console: USB Serial/JTAG, or a UART with a USB bridge;
- the display bus, each display pin, the reset pin and the backlight pin;
- the panel controller, the resolution, the color order and the inversion;
- the touch controller, its I2C address and its pins;
- each other pin that a component of the board uses.

Record the source of the pins. The pull request needs it.

### Install the tools

Run these commands from the repository root:

```text
mise run setup:espressif-rust
npm ci
```

The first command installs the pinned Espressif Rust, GCC and LLVM tools. The
second installs the font converter that the graphics build needs. On Linux,
`mise -E ci run ci:packages-espressif` installs the system packages.

## Part 1. Start the board

### 1.1 Copy the board folder

```sh
cp -r examples/boards/wt32-sc01-plus examples/boards/my-panel
grep -rlE 'wt32|WT32-SC01 Plus' examples/boards/my-panel | xargs sed -i \
  -e 's/wt32-sc01-plus/my-panel/g' \
  -e 's/wt32_sc01_plus/my_panel/g' \
  -e 's/WT32-SC01 Plus/My Panel/g'
```

The build script imposes two names in `Cargo.toml`. The package is
`xila-board-my-panel`. The `[[bin]]` name is `my_panel`, with underscores.

The command also changes comments that cite the data sheet of the WT32-SC01
Plus. Write these comments and the `README.md` again for your board.

| File | Contents | Change it when |
|---|---|---|
| `Cargo.toml` | Chip, drivers, firmware features | The chip differs, or the board has no speaker, microSD slot or other part |
| `build.rs` | Passes the storage partition to the firmware | The board has no `main_stack.x` |
| `main_stack.x` | Fails the link when the main stack is smaller than 40 KiB | Rarely |
| `layout.toml` | Partitions: see [1.4](#14-check-the-partitions) | The flash size differs |
| `bootloader.bin`, `bootloader/` | Bootloader and its source: see [1.5](#15-check-the-bootloader) | The flash or the layout differs |
| `manifest.toml` | Installation with nanoflash: name, chip, reset method, USB identifiers, images | The console differs |
| `manifest-erase-storage.toml` | The same, with a storage image | The console differs |
| `manifest-usb-serial.toml`, `manifest-usb-human-interface.toml` | Variants of the console | Delete them if you do not add their tasks |
| `src/product.rs` | What the board has and runs | The board has other parts |
| `src/hardware.rs` | Clocks, PSRAM, console, the pins of each part | Always |
| `src/hardware/gpio.rs` | The pins that applications can use | Always |
| `src/hardware/screen.rs` | Display bus, panel, backlight, touch | Always |

### 1.2 Add the crate to the workspace

Add the folder to `members` in the root `Cargo.toml`:

```diff Cargo.toml
   "examples/boards/esp32-s3-qemu",
+  "examples/boards/my-panel",
   "examples/boards/stm32f746g-discovery",
```

Then add the crate to `Cargo.lock`. The build uses `--locked` and stops without
this step:

```sh
cargo update --workspace
```

`git diff Cargo.lock` must show the new crate only.

### 1.3 Add the image settings and the tasks

[`tools/dev/build_espressif_image.sh`](../tools/dev/build_espressif_image.sh)
has the chip, the compilation target, the flash mode, the flash frequency and
the flash size of each board. Without an entry it stops with
`No image settings for the Espressif board my-panel.`

If all these values are the same as the values of the WT32-SC01 Plus (ESP32-S3,
quad I/O flash at 80 MHz, 16 MiB, PSRAM in the heap), share its entry:

```diff tools/dev/build_espressif_image.sh
-    wt32-sc01-plus)
+    wt32-sc01-plus|my-panel)
         chip=esp32s3
         target=xtensa-esp32s3-none-elf
```

If a value differs, give the board its own settings in a file `image.sh` in its
folder, as [`esp32-2432s028r`](../examples/boards/esp32-2432s028r/image.sh) does.
The script then needs no entry. For the settings of an ESP32-S3 with PSRAM, copy
the entry of the script instead and change the value. Keep
`disable_s32c1i_in_profile`, `c_flags` and `check_atomics=1` on each
ESP32-S3 board that adds PSRAM to its heap. The compare-and-set instruction of
the chip does not work on PSRAM (decision
[0029](decisions/0029-xtensa-psram-atomics.md)).

Add these tasks at the end of `mise.toml`:

```toml mise.toml
[tasks."build:my-panel"]
tools.node = "{{ vars.node_version }}"
description = "Build the My Panel firmware and merge it into a 16 MiB flash image"
depends = ["setup:espflash"]
run = "bash tools/dev/build_espressif_image.sh '{{ vars.espflash_version }}' '{{ vars.rust_version }}' '{{ vars.esp_gcc_version }}' my-panel"

[tasks."build:my-panel-application"]
tools.node = "{{ vars.node_version }}"
description = "Build the My Panel application image with its flash settings"
depends = ["setup:espflash"]
run = "bash tools/dev/build_espressif_image.sh '{{ vars.espflash_version }}' '{{ vars.rust_version }}' '{{ vars.esp_gcc_version }}' my-panel application"

[tasks."flash:my-panel"]
description = "Build and flash the My Panel firmware with nanoflash"
depends = ["build:my-panel-application"]
run = 'nanoflash flash --board examples/boards/my-panel/manifest.toml --port "${FLASH_PORT:?Set FLASH_PORT to the My Panel port}"'
```

### 1.4 Check the partitions

[`layout.toml`](../examples/boards/wt32-sc01-plus/layout.toml) of the example is
for 16 MiB of flash. It has two firmware slots of 5.5 MiB, for updates with a
rollback, 1 MiB for native programs that run from the flash (`code-store`, not
used yet), and a storage partition of 3,968 KiB.

For another flash size, change `size` in `[flash]` and the partitions. The
layout has these rules:

- The partition that has the role `storage` must exist and use `littlefs`.
  `build.rs` passes its offset and its size to the firmware.
- Each partition starts at a multiple of 4 KiB. A firmware partition starts at a
  multiple of 64 KiB.
- The partition table must be at the offset that the bootloader reads.
- The manifests refer to the partitions by name.

Check the file:

```sh
nanoflash layout check examples/boards/my-panel/layout.toml
```

### 1.5 Check the bootloader

`bootloader.bin` is the ESP-IDF second-stage bootloader. It starts before Xila,
sets the flash mode and selects the firmware slot. Its settings must agree with
the board. Two sources exist:

| Source | Boards | Properties |
|---|---|---|
| The ESP-IDF build of [`bootloader/sdkconfig.defaults`](../examples/boards/wt32-sc01-plus/bootloader/sdkconfig.defaults), with the release that `mise.toml` pins (`esp_idf_version`) | `wt32-sc01-plus` and the generic boards | Partition table at `0x10000` after a bootloader region of 64 KiB. On the ESP32, the table is at `0xE000` after 52 KiB. The WT32-SC01 Plus also has a trial boot and a rollback for two slots. Decisions [0073](decisions/0073-wt32-sc01-plus-two-firmware-slots.md), [0110](decisions/0110-64-kib-bootloader-region-on-the-generic-boards.md) and [0116](decisions/0116-52-kib-bootloader-region-on-the-esp32-generic-board.md) |
| The bootloader in espflash 4.7.0, with the flash settings in its header | `wt32-sc01` | One slot. Partition table at `0x8000`. Decision [0039](decisions/0039-nanoflash-board-flashing.md) gives the commands that extract it |

You can keep the copied files if the chip, the flash size, the flash mode, the
flash frequency and the offset of the partition table are the same as on the
WT32-SC01 Plus. The manifests then stay correct, because they pin the SHA-256 of
`bootloader.bin`.

If one value differs, change `bootloader/sdkconfig.defaults` of your board. Then
build the file:

```sh
mise run update:espressif-bootloaders my-panel
```

Put the new SHA-256 in each manifest of the folder. The task downloads ESP-IDF
and its compiler into `target/espressif-bootloader`.

### 1.6 Describe the board

`src/product.rs` is the declaration of the product: its devices, its programs, its
services and its sessions. The crate [`xila-system`](../firmware/system/README.md)
starts them in the correct order. `src/hardware.rs` starts the chip and makes the parts
that the declaration names.

Change these items:

1. **Name.** Set the first argument of `System::new` in `src/product.rs`.
2. **PSRAM.** In `src/hardware.rs`, set `PsramConfig` to the mode and the frequency of
   the module. For a module without PSRAM, remove the `Psram` block and set
   `external: None` in `MemoryReport`. Do not use the automatic mode: it can drive pins
   that the module uses for another function.
3. **Console.** The example uses USB Serial/JTAG on GPIO 19 and 20. For a UART
   console, copy the console from
   [`esp32-s3-generic`](../examples/boards/esp32-s3-generic/src/firmware.rs) and
   set `reset` and `application-devices` in the manifests.
4. **Parts that the board does not have.** Remove their line from `src/product.rs`, for
   example `hardware.sd_card` or `hardware.pwm`. Then remove the field and the code that
   the compiler reports as not used in `src/hardware.rs`. Remove `speaker` from the
   default features in `Cargo.toml`.
5. **Parts that the board adds.** The crate `firmware` has a function for each part that
   several boards share, for example `firmware::can` and `firmware::one_wire`
   ([`parts.rs`](../firmware/espressif/src/parts.rs)). For another part, use
   `Device::new` or `Step::new`.

The boards without a screen, the WT32-SC01 and the ESP32-2432S028R do not have these two
files. They fill the `Board` structure of
[`board.rs`](../firmware/espressif/src/board.rs) in `src/firmware.rs`.

In `src/hardware/gpio.rs`, list the pins that applications can use in
`EXPOSED`. List every pin that a component of the board uses in the other
constants. The build fails when a pin is in both lists. Include the pins of the
flash and the PSRAM. The octal PSRAM of an ESP32-S3 also uses GPIO 33 to 37.

**Set the pins of `src/hardware/screen.rs` before you install the firmware.** The
copied pins can drive an output of another component.

### 1.7 Build

```sh
mise run build:my-panel
```

The task writes `target/espressif-emulator/my-panel.elf` and the merged image
`target/espressif-emulator/my-panel-flash.bin`. It also checks the atomic
instructions in the ELF.

### 1.8 Set a size budget

Build the application image, the file that an update installs:

```sh
mise run build:my-panel-application
```

Add the board to [`tools/ci/size_budgets.toml`](../tools/ci/size_budgets.toml):

```toml tools/ci/size_budgets.toml
[board."my-panel"]
name = "My Panel"
elf = "target/espressif-emulator/my-panel.elf"
image = "target/espressif-emulator/my-panel-application.bin"
layout = "examples/boards/my-panel/layout.toml"
partition = "firmware-a"
ram_bytes = 341760
ram_source = "The dram_seg of esp-bootloader-esp-idf 0.7.0 ld/esp32s3/memory.x: 0x3FC88000 to 0x3FCDB700."
code_in_data_ram = true
flash_budget_bytes = 3604480
flash_reason = "The first measurement of the board, with its date, rounded up."
static_ram_budget_bytes = 291552
static_ram_reason = "The first measurement of the board, with its date, rounded up."
```

```sh
mise -E ci run ci:size-report my-panel
```

The command prints the measured sizes and fails when a size is above its budget.
Replace the two budgets and the two reasons with your measurements. Decision
[0041](decisions/0041-board-size-budgets.md) gives the rules.

### 1.9 Add the build to continuous integration

Add a job with the name of the board folder to `.github/workflows/boards.yml`,
after the job `wt32-sc01-plus`:

```diff .github/workflows/boards.yml
+  my-panel:
+    name: "Build / My Panel firmware"
+    if: github.event_name != 'pull_request'
+    runs-on: ubuntu-latest
+    timeout-minutes: 25
+    permissions: *board-permissions
+    env:
+      BOARD: my-panel
+      TASKS: build:my-panel-application
+      XTENSA: "true"
+      GRAPHICS: "true"
+      CACHE: esp32s3
+      SIZE_REPORT: "true"
+    steps: *espressif-steps
+
```

The condition makes the merge queue build the board, and not each pull request.
Add the name of the job to `QUEUE_CHECKS` in `tools/ci/test_workflows.py`. Ask a
maintainer to add it to the branch rule "Protect main" after the merge.
`SIZE_REPORT` also compares the devices and the programs in the image with a list. Add
the board to each group of [`tools/ci/image_files.toml`](../tools/ci/image_files.toml)
that it has. Then check the image that you built:

```sh
mise -E ci run ci:image-files my-panel
```

Remove `XTENSA` for a RISC-V chip. `GRAPHICS` installs the font converter.
`CACHE` shares the compiled files of the boards that have the same chip.

Check the entries. The tests fail when a board has no `build:` task, no job, or a
size budget without `SIZE_REPORT`:

```sh
mise -E ci run ci:quality-extra
```

### 1.10 Install the firmware on the board

This step deletes the files on the board, because the partitions change. Set
`FLASH_PORT` to the port of the board:

```text
export FLASH_PORT=/dev/serial/by-id/BOARD-NAME
mise run flash:my-panel
```

Open the console. The firmware must log the board name, the memory sizes and
`PSRAM self-test passed`, and then ask you to log in.

If the screen or the touch controller does not start, the board starts without
the screen. The log then has a line that starts with `Xila: the screen is off`
and gives the reason. The console session stays available, so you can correct part 2
with a board that runs.

## Part 2. Start the screen

The screen has four layers. A port changes only the layers that differ:

| Layer | WT32-SC01 Plus | Interface |
|---|---|---|
| Bus | `I8080Bus` over the LCD_CAM peripheral with DMA | `ParallelBus` ([`bus.rs`](../drivers/shared/src/devices/display/bus.rs)), or the `Interface` trait of `mipidsi` |
| Panel controller | `mipidsi::models::ST7796` | The `Model` trait of `mipidsi` |
| Screen device | `MipidsiScreenDevice` ([`screen.rs`](../drivers/shared/src/devices/display/screen.rs)) | `DirectCharacterDevice` of Core |
| Touch | `Ft6336` in `TouchInputDevice` | `TouchSensor` ([`mod.rs`](../drivers/shared/src/devices/touch/mod.rs)) |

`screen::start` in the board connects the layers and returns a
`firmware::Display`. The firmware gives this structure to LVGL.

### Use the same panel and touch controller

This case is for an ST7796 panel of 480 x 320 pixels with an FT6336U, mounted as
on the WT32-SC01 Plus. Change these values in `src/hardware/screen.rs`:

- `Pins`, and its values in `src/hardware.rs`: the GPIO of each signal;
- `BUS_FREQUENCY_MEGAHERTZ`: start at 20 MHz or lower;
- `ColorInversion`: `Inverted` or `Normal`. A wrong value shows a negative image;
- `DRAW_BUFFER_ROWS`: each row uses 960 bytes of internal SRAM. One buffer must
  fit the DMA descriptors: 16 descriptors of 4,092 bytes on this board.

### Use another panel

This case is for a panel controller that `mipidsi` supports with RGB565 pixels,
for example the ST7789 or the ILI9341. The controllers are in
[`mipidsi::models`](https://github.com/almindor/mipidsi/tree/3bf5c6bd14e7cdfa3e3fffd94e0fdccbb416acae/src/models),
at the revision that the root `Cargo.toml` pins.

If the bus sends the draw buffers with DMA, `firmware::panel::start_landscape`
starts the panel: see [`screen.rs`](../examples/boards/esp32-2432s028r/src/firmware/screen.rs)
of the ESP32-2432S028R. For another bus, give the board its own panel module. This
example is for an ST7789 panel of 320 x 240 pixels in landscape. Set `DENSITY`
for your panel: the user interface scales its controls with it, and assumes 130
dots per inch without it. The fonts do not scale. If the text is too small, set
`XILA_FONT_SIZES` in `tools/dev/build_espressif_image.sh`, as for the WT32
boards. Create the
file `src/hardware/panel.rs` in the board folder:

```rust examples/boards/my-panel/src/hardware/panel.rs
//! The 320 x 240 ST7789 panel and the touch controller of the board.

use alloc::{boxed::Box, format, string::String};
use core::fmt::Debug;

use device::screen::Point;
use drivers_shared::devices::{display::MipidsiScreenDevice, touch::TouchSensor};
use esp_hal::{delay::Delay, gpio::Output};
use firmware::{Display, graphics::TouchInputDevice};
use mipidsi::{
    Builder,
    interface::Interface,
    models::ST7789,
    options::{ColorInversion, ColorOrder, Orientation, Rotation},
};

/// The size of the screen in landscape, after the rotation.
pub const WIDTH: u16 = 320;
pub const HEIGHT: u16 = 240;
/// Dots per inch of a 2.8 inch panel: the diagonal in pixels, 400, divided by 2.8.
const DENSITY: u16 = 143;

/// Rows of the draw buffer: 25,600 bytes of internal SRAM.
const DRAW_BUFFER_ROWS: usize = 40;

/// Starts the panel, clears it and connects the touch controller.
pub fn start<PanelInterface>(
    interface: PanelInterface,
    reset: Output<'static>,
    touch: impl TouchSensor + Send + 'static,
) -> Result<Display, String>
where
    PanelInterface: Interface<Word = u8> + Send + 'static,
    PanelInterface::Error: Debug,
{
    let mut display = Builder::new(ST7789, interface)
        .reset_pin(reset)
        // The size of the panel before the rotation.
        .display_size(HEIGHT, WIDTH)
        .orientation(Orientation::new().rotate(Rotation::Deg90))
        .color_order(ColorOrder::Rgb)
        .invert_colors(ColorInversion::Inverted)
        .init(&mut Delay::new())
        .map_err(|error| format!("cannot initialise the ST7789 panel: {error:?}"))?;

    // The panel memory holds random pixels after a cold start.
    let black_row = [0; WIDTH as usize * 2];
    for row in 0..HEIGHT {
        display
            .set_pixels_raw(0, row, WIDTH - 1, row, &black_row)
            .map_err(|error| format!("cannot clear the panel: {error:?}"))?;
    }

    Ok(Display {
        screen: Box::leak(Box::new(
            MipidsiScreenDevice::new(display, Point::new(WIDTH as i16, HEIGHT as i16))
                .with_density(DENSITY),
        )),
        pointer: Some(Box::leak(Box::new(TouchInputDevice::new(touch)))),
        draw_buffer_pixels: WIDTH as usize * DRAW_BUFFER_ROWS,
        double_buffered: false,
        byte_swapped_rgb565: true,
        internal_draw_buffers: true,
        asynchronous_flush: None,
        refresh_period_milliseconds: None,
        align_area_width_even: false,
        light_rendering: false,
    })
}
```

The module uses the `device` library of Core. Add it to the board `Cargo.toml`:

```diff examples/boards/my-panel/Cargo.toml
 critical-section = { workspace = true }
+device = { workspace = true }
 drivers_espressif = { package = "xila-drivers-espressif", path = "../../../drivers/espressif", default-features = false, features = [
```

Declare the module in `src/hardware.rs`:

```diff examples/boards/my-panel/src/hardware.rs
 pub mod gpio;
+mod panel;
 pub mod screen;
```

[The next section](#use-another-touch-controller) shows the call from
`screen.rs`.

If the image is wrong, change the orientation (rotated or mirrored image),
`ColorOrder` (red and blue exchanged) or `ColorInversion` (negative image). A
panel that is smaller than the memory of its controller also needs
`display_offset`.

`asynchronous_flush` lets LVGL render during a transfer. The shared code
implements it for the ST7796 only
([`panel.rs`](../firmware/espressif/src/panel.rs)). The WT32-SC01 uses it on its
SPI bus. A board that needs it with another panel must implement
`firmware::AsynchronousFlush` on its own type around `MipidsiScreenDevice`.

If `mipidsi` has no model for the controller, implement its `Model` trait in the
board: the color format, the size of the panel memory and the initialization
sequence. If the panel does not use this command set at all, implement
`DirectCharacterDevice` instead. The device then receives the drawing area with
the `SET_DRAWING_AREA` control command and the pixels of the area with `write`,
and answers `GET_RESOLUTION` and `WAS_RESIZED`.
[`MipidsiScreenDevice`](../drivers/shared/src/devices/display/screen.rs)
is the reference.

### Use another touch controller

A touch driver implements one trait:

```text
pub trait TouchSensor {
    type Error: core::fmt::Debug;

    /// The current touch point, or `None` when nothing touches the panel.
    fn read(&mut self) -> Result<Option<(i16, i16)>, Self::Error>;
}
```

The firmware calls `read` each time LVGL reads the pointer. Obey these rules:

- Return the point in screen coordinates. `TouchTransform` exchanges the axes
  and mirrors them.
- Return `None` only when no finger touches the panel. If the controller has no
  new report, return the last point again.
- The firmware counts an error as a release and continues. Do not wait in
  `read`: a delay stops the graphics.
- Use the `embedded_hal::i2c::I2c` trait, not a type of the chip. Tests can then
  run on the computer.

Put the driver in `drivers/shared`, so that other boards can use it. This example
is a complete driver for a controller that reports one point in five registers.
Replace the address and the registers with the values of the data sheet. First
search crates.io for a maintained `no_std` driver: the file is then only an
adapter. Create `drivers/shared/src/devices/touch/my_touch.rs`:

```rust drivers/shared/src/devices/touch/my_touch.rs
//! My Touch capacitive touch controller on I2C.

use embedded_hal::i2c::I2c;

use super::{TouchSensor, TouchTransform};

/// The 7-bit I2C address.
pub const MY_TOUCH_ADDRESS: u8 = 0x15;

/// The number of points. The X and Y coordinates follow it, 12 bits each.
const REPORT_REGISTER: u8 = 0x02;

/// A controller on an I2C bus.
pub struct MyTouch<I2C> {
    i2c: I2C,
    transform: TouchTransform,
}

impl<I2C: I2c> MyTouch<I2C> {
    pub const fn new(i2c: I2C, transform: TouchTransform) -> Self {
        Self { i2c, transform }
    }
}

impl<I2C: I2c> TouchSensor for MyTouch<I2C> {
    type Error = I2C::Error;

    fn read(&mut self) -> Result<Option<(i16, i16)>, Self::Error> {
        let mut report = [0; 5];
        self.i2c
            .write_read(MY_TOUCH_ADDRESS, &[REPORT_REGISTER], &mut report)?;
        let [points, x_high, x_low, y_high, y_low] = report;
        if points == 0 {
            return Ok(None);
        }
        let x = u16::from_be_bytes([x_high & 0x0F, x_low]);
        let y = u16::from_be_bytes([y_high & 0x0F, y_low]);
        Ok(Some(self.transform.apply(x, y)))
    }
}
```

Give the driver a Cargo feature, so that the other boards do not include it:

```diff drivers/shared/Cargo.toml
 touch-xpt2046 = ["dep:embedded-hal"]
+# My Touch capacitive touch controller on I2C.
+touch-my-touch = ["dep:embedded-hal"]
```

```diff drivers/shared/src/devices/mod.rs
 #[cfg(any(
     feature = "touch-ft6336",
     feature = "touch-gt911",
+    feature = "touch-my-touch",
     feature = "touch-xpt2046"
 ))]
 pub mod touch;
```

```diff drivers/shared/src/devices/touch/mod.rs
 mod gt911;
+#[cfg(feature = "touch-my-touch")]
+mod my_touch;
 mod transform;
```

```diff drivers/shared/src/devices/touch/mod.rs
 pub use gt911::*;
+#[cfg(feature = "touch-my-touch")]
+pub use my_touch::*;
 pub use transform::*;
```

```diff examples/boards/my-panel/Cargo.toml
   "display-mipidsi",
+  "touch-my-touch",
 ] }
```

Add tests with a register map, as in
[`ft6336.rs`](../drivers/shared/src/devices/touch/ft6336.rs). Add the feature to
the two commands with `--features` of the task `test:drivers` and to the task
`clippy:drivers` in `mise.toml`. Then run `mise run test:drivers`.

Now connect the two new parts in `src/hardware/screen.rs`. The shared
`panel::start` gives way to the module of the board:

```diff examples/boards/my-panel/src/hardware/screen.rs
-use drivers_shared::devices::display::ParallelInterface;
+use drivers_shared::devices::{
+    display::ParallelInterface,
+    touch::{MyTouch, TouchTransform},
+};
```

```diff examples/boards/my-panel/src/hardware/screen.rs
-use firmware::{
-    Display, backlight,
-    panel::{self, HEIGHT, WIDTH},
-};
-use mipidsi::options::ColorInversion;
+use firmware::{Display, backlight};
+
+use super::panel::{self, HEIGHT, WIDTH};
```

```diff examples/boards/my-panel/src/hardware/screen.rs
-    let (mut display, (chip, vendor)) = panel::start(
-        ParallelInterface::new(bus),
-        reset,
-        pins.i2c,
-        pins.touch_data,
-        pins.touch_clock,
-        ColorInversion::Inverted,
-        DRAW_BUFFER_ROWS,
-    )?;
-    TOUCH_IDENTIFIERS.store(u16::from(chip) << 8 | u16::from(vendor), Ordering::Relaxed);
+    let i2c = I2c::new(
+        pins.i2c,
+        I2cConfiguration::default()
+            .with_frequency(Rate::from_khz(400))
+            .with_timeout(BusTimeout::Maximum)
+            // A stopped controller must not stop the graphics.
+            .with_software_timeout(SoftwareTimeout::Transaction(Duration::from_millis(5))),
+    )
+    .map_err(|error| format!("cannot configure the touch bus: {error:?}"))?
+    .with_sda(pins.touch_data)
+    .with_scl(pins.touch_clock);
+    let touch = MyTouch::new(
+        i2c,
+        TouchTransform {
+            width: WIDTH,
+            height: HEIGHT,
+            swap_axes: true,
+            mirror_x: false,
+            mirror_y: true,
+        },
+    );
+    let mut display = panel::start(ParallelInterface::new(bus), reset, touch)?;
```

```diff examples/boards/my-panel/src/hardware/screen.rs
-    time::Rate,
+    i2c::master::{BusTimeout, Config as I2cConfiguration, I2c, SoftwareTimeout},
+    time::{Duration, Rate},
 };
```

Remove the parts of `screen.rs` that the new modules replace: `DRAW_BUFFER_ROWS`,
and `TOUCH_IDENTIFIERS` with its log lines and its imports. Change the log line
and the comments that name the ST7796.

The board crate has a new dependency, so update `Cargo.lock` again. Then format
the code and build:

```sh
cargo update --workspace
cargo fmt --all
mise run build:my-panel
```

### Test the screen on the board

Record the result of each test in the pull request:

- the colors, the orientation and the inversion of the image are correct;
- a touch in each corner selects the correct place;
- a finger that does not move stays pressed, and a window follows a drag;
- the login, the desk, Settings and one WebAssembly application start;
- the backlight changes with the brightness setting, turns off after the idle
  time and turns on with a touch;
- the board starts 10 times from power off.

## Send the pull request

Before you send part 1 and part 2:

- [ ] `mise run build:my-panel` and `mise -E ci run ci:quality-extra` pass;
- [ ] `cargo fmt --all --check` passes, and `mise run test:drivers` if you
  changed a driver;
- [ ] the `README.md` of the board gives the module, the pins with their source,
  the console and the installation;
- [ ] the board is in the tables of
  [`examples/boards/README.md`](../examples/boards/README.md);
- [ ] the size budget and the row in `.github/workflows/boards.yml` exist;
- [ ] the description lists the tests that ran on the board, and the parts that
  no person tested.

The board list of the website must follow. A test of the
[website repository](https://github.com/xila-project/website) compares
`scripts/board-targets.mjs` with the folders of `examples/boards`, and fails when
a board is missing. Add the board there with its build instructions, and to
`BOARD_PROFILES` in `src/data/hardware.ts`.

## Part 3. Publish an image

Without this part, users build the firmware themselves. Do these steps only
after the test on the board.

### 3.1 Add the seed profile

The storage image has the WebAssembly applications, the shortcuts, the package
registry and the time setting. A profile selects them. Its names are in the
source of the tools.

Create the list of WebAssembly applications,
`tools/fs_image/profiles/my-panel.txt`:

```sh
cp tools/fs_image/profiles/wt32-sc01-plus.txt tools/fs_image/profiles/my-panel.txt
```

Each name must exist in
[`bundles.lock.json`](../tools/fs_image/profiles/bundles.lock.json). Add the
profile to `profile()` in `tools/fs_image/src/main.rs`:

```diff tools/fs_image/src/main.rs
+        "my-panel" => (include_str!("../profiles/my-panel.txt"), wt32_shortcuts),
         // The native application shortcuts stay, for the graphical shell that
```

`wt32_shortcuts` is the list of native applications of the WT32 boards. Give the
board its own list if its firmware does not include all of them. Also add the
name to the three messages of the file that list the profiles.

Add the profile to `PROFILES` in `tools/prepare_seed.py`:

```diff tools/prepare_seed.py
-PROFILES = ("native", "browser", "wt32-sc01", "wt32-sc01-plus", "wt32-sc01-plus-clock")
+PROFILES = ("native", "browser", "my-panel", "wt32-sc01", "wt32-sc01-plus", "wt32-sc01-plus-clock")
```

Add the image task at the end of `mise.toml`. This command copies the task
`image:wt32-sc01`, which takes the size of the image from the `storage`
partition of the layout:

```sh
task=$(sed -n "/^\[tasks.\"image:wt32-sc01\"\]/,/^'''\$/p" mise.toml)
printf '\n%s\n' "$task" | sed -e 's/wt32-sc01/my-panel/g' -e 's/WT32-SC01/My Panel/g' >> mise.toml
```

```sh
mise run image:my-panel
```

`manifest-erase-storage.toml` installs this image with the firmware. To use it,
add a task `flash:my-panel-erase-storage` like the task of the WT32-SC01 Plus.

### 3.2 Add the release files

Add the release task at the end of `mise.ci.toml`:

```toml mise.ci.toml
[tasks."release:my-panel"]
description = "Build and validate the My Panel release files"
depends = ["build:my-panel-application", "image:my-panel"]
run = "python3 tools/ci/package_board.py my-panel"
```

Add the folder and the expected image headers to `tools/ci/package_board.py`. The
two bytes are the flash mode, then the flash size and frequency. The values here
are for 16 MiB at 80 MHz. The bootloader has the mode DIO in its header, because
the chip starts in this mode:

```diff tools/ci/package_board.py
     "wt32-sc01-plus": Path("examples/boards/wt32-sc01-plus"),
+    "my-panel": Path("examples/boards/my-panel"),
```

```diff tools/ci/package_board.py
     "wt32-sc01-plus": {"bootloader": (0x02, 0x4F), "firmware": (0x00, 0x4F)},
+    "my-panel": {"bootloader": (0x02, 0x4F), "firmware": (0x00, 0x4F)},
```

Add the board to the list of published boards and to the component inventory:

```diff tools/ci/publish_development.py
 ESPRESSIF_BOARDS = (
+    "my-panel",
     "esp32-c3-generic",
```

```diff tools/ci/inventory.py
-APPLICATION_PROFILES = {"wt32-sc01": "wt32-sc01", "wt32-sc01-plus": "wt32-sc01-plus"}
+APPLICATION_PROFILES = {
+    "my-panel": "my-panel",
+    "wt32-sc01": "wt32-sc01",
+    "wt32-sc01-plus": "wt32-sc01-plus",
+}
```

Build the release files:

```sh
mise -E ci run release:my-panel
mise run release:inventory my-panel
```

The files are in `target/board-release/my-panel`: the firmware, the bootloader,
the storage image, the layout, the installation manifest, the update manifest
and the component inventory.

### 3.3 Publish the files

The files have two publications and the website installer. Start with the
development releases.

**Development releases.** Add a row to the matrix of
`.github/workflows/development-release.yml`:

```diff .github/workflows/development-release.yml
+          - board: my-panel
+            name: My Panel
+            task: release:my-panel
+            packages: ci:packages-espressif
+            rust-action: false
+            xtensa: true
+            graphics: true
           - board: wt32-sc01
             name: WT32-SC01
             task: release:wt32-sc01
```

Each Espressif board adds seven files to the list of `board_file_names`. Change
the number of files in the comment and in the test:

```sh
sed -i 's/48/55/g' tools/ci/publish_development.py tools/ci/test_publish_development.py
```

Add the board to "Board release files" in the root
[`README.md`](../README.md#board-release-files).

**Versioned releases.** First add the board to `BOARDS` and `ESPRESSIF_BOARDS` in
`scripts/release/assemble.py` of the
[workspace repository](https://github.com/xila-project/workspace). The release
stops on a file that this list does not have. Then let continuous integration
build the release files:

```diff .github/workflows/boards.yml
-      TASKS: build:my-panel-application
+      TASKS: release:my-panel
       XTENSA: "true"
       GRAPHICS: "true"
       CACHE: esp32s3
+      RELEASE: "true"
       SIZE_REPORT: "true"
+      STACK_FRAMES: target/espressif-emulator/my-panel.elf
```

```diff tools/ci/test_workflows.py
         self.assertEqual(released, {'wt32-sc01': ['release:wt32-sc01'],
+                                    'my-panel': ['release:my-panel'],
                                     'wt32-sc01-plus': ['release:wt32-sc01-plus']})
```

`STACK_FRAMES` finds functions that use too much of the main stack. It needs the
name and the chip of the board:

```diff tools/ci/stack_frames.py
     "wt32-sc01-plus": ("WT32-SC01 Plus", "esp32s3"),
+    "my-panel": ("My Panel", "esp32s3"),
```

The start of the speaker has a known large frame. A board with the speaker shares
its exception:

```diff tools/ci/stack_frames.toml
-boards = ["wt32-sc01-plus"]
+boards = ["wt32-sc01-plus", "my-panel"]
```

```sh
mise -E ci run ci:stack-frames my-panel
```

**The website installer.** In the website repository, give the board a `release` in
`scripts/board-targets.mjs`, its features in `BOARD_FEATURES` of
`src/data/hardware.ts`, an entry in `src/data/network-exposure.ts` and a drawing in
`src/components/BoardIllustration.astro`. The package catalog of the website
needs the console file transfer: pass `--features console_management` to the
build in `release:my-panel`, as the WT32-SC01 Plus does (decision
[0061](decisions/0061-console-file-transfer-in-plus-images.md)).

**Verified HTTPS** is a separate step. The firmware includes the client only when
the build has a publisher key, and the ESP32-S3 build then needs a workaround for
the compiler ([platforms#432](https://github.com/xila-project/platforms/issues/432)). The condition in
`tools/dev/build_espressif_image.sh` names the WT32-SC01 Plus, so add the board to
it. Decision
[0081](decisions/0081-verified-https-in-wt32-sc01-plus-development-releases.md)
gives the tasks and the checks.

Run the tests of the release scripts at the end:

```sh
mise -E ci run ci:quality-extra
```

## Files that a port changes

| File | Start | Screen | Publish |
|---|---|---|---|
| `examples/boards/BOARD/` | Yes | Yes | |
| `Cargo.toml`, `Cargo.lock` | Yes | | |
| `tools/dev/build_espressif_image.sh`, or `image.sh` of the board | Yes | | For verified HTTPS |
| `mise.toml` | `build:`, `flash:` | Test features of a new driver | `image:` |
| `.github/workflows/boards.yml`, `tools/ci/size_budgets.toml`, `tools/ci/image_files.toml` | Yes | | For versioned releases |
| `examples/boards/README.md` | Yes | | |
| `drivers/shared/`, `drivers/espressif/` | | For a new driver | |
| `tools/ci/stack_frames.py`, `stack_frames.toml`, `test_workflows.py` | | | For versioned releases |
| `tools/fs_image/src/main.rs`, `tools/fs_image/profiles/`, `tools/prepare_seed.py` | | | Yes |
| `mise.ci.toml` | | | `release:` |
| `tools/ci/package_board.py`, `publish_development.py`, `inventory.py`, `test_publish_development.py` | | | Yes |
| `.github/workflows/development-release.yml` | | | Yes |
| `README.md` | | | Yes |
| Website: `scripts/board-targets.mjs`, `src/data/hardware.ts` | Yes | | More files: see [3.3](#33-publish-the-files) |
| Workspace: `scripts/release/assemble.py` | | | For versioned releases |
