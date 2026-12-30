<h1>
<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/brand/header-dark.svg">
  <img src=".github/brand/header-light.svg" alt="Xila Platforms — Platform drivers and runtime assembly." width="1280">
</picture>
</h1>

[Documentation](https://www.xila.dev/docs/) ·
[Try Xila](https://platforms.xila.dev/) ·
[Community](https://matrix.to/#/#xila:anneraud.fr)

[![vulnerabilities](https://vulnerabilities.xila.dev/badges/2f847275d320cb402f5783a00e432736.svg)](https://vulnerabilities.xila.dev/public/03a8e31dccc60986544bf477121fea40)

This workspace assembles Xila runtimes, drivers, the integration harness and seed images. Core and Applications are Git dependencies on their `main` branches in `Cargo.toml`, and `Cargo.lock` holds the commits.

For local development install [mise](https://mise.jdx.dev/), run `mise bootstrap packages apply --manager apt`, and run `npm ci` for the graphics font converter. Development and CI use Rust 1.100.0. The minimum supported Rust version is 1.100. `mise run build:native` builds the native runtime and `mise run check:browser` checks the browser assembly. `mise run test:seed` runs filesystem-image and package-preparation tests.

`mise run image:native` and `mise run image:browser` seed the released, signed application bundles pinned in `tools/fs_image/profiles/bundles.lock.json`. To seed locally built guests instead (for example another locale, since translations are compiled into each guest), bundle them with `tools/bundle_applications.sh <applications-source> <wasm-dir> <output>` and set `XILA_BUNDLES_DIR` to that output. The output paths must not already exist. The image generator validates its output. See [`tools/fs_image`](tools/fs_image/README.md).

For the Docker runtime image, supply bundle directories as a BuildKit named context, for example `docker buildx build --build-context applications=/absolute/path/to/bundles -f Dockerfile.runtime .`. The browser entry point and OPFS code live in `examples/wasm`; native runtime and headless options are documented in `examples/native`.

The browser example is published by this repository at [platforms.xila.dev](https://platforms.xila.dev/). The root opens the English example; localized builds are under `demonstrations/wasm/<locale>/`. A successful main-branch CI run triggers the Pages deployment. Core documentation remains at [documentation.xila.dev](https://documentation.xila.dev/).

For local integration against adjacent working copies, generate a Cargo patch file and use it explicitly:

```sh
tools/dev/uv_run.sh python tools/dev/local_overrides.py --core ../core --applications ../applications --platforms . --output /tmp/xila-platform-patches.toml
cargo metadata --config /tmp/xila-platform-patches.toml --format-version 1
cargo check --config /tmp/xila-platform-patches.toml -p xila-native-example
```

Regenerate `Cargo.lock` without that local configuration before committing. All Core packages must resolve to the same checkout; do not mix local paths and unpatched Git copies.

The **Cross-repository integration** Actions workflow accepts explicit Core and Applications commits and runs the platform assembly plus the application integration-test compile against those checkouts. Select the Platforms branch when dispatching it.

Core builds the fonts for the glyph set of the build: printable ASCII and common punctuation, the alphabet of the locale (`EMBEDDED_I18N_LOCALE`) and of its fallbacks, and the alphabet of each enabled `graphics_glyphs_*` Cargo feature of `xila`. It also adds every character of the translation catalogs of the locale. Set `XILA_FONT_CATALOG_ROOTS` to the Applications checkout (or a path list of catalog roots) to include the characters of the application catalogs. Chinese and Japanese builds need this, because they have no alphabet: their glyphs come only from the catalogs and date names. Each root must contain the application `executables/` and `libraries/` directories. A character outside the glyph set draws a placeholder rectangle.

The board crates in [`examples/boards`](examples/boards/README.md) build the Espressif drivers. The files in `wokwi/` are not used: no task or workflow runs them, and they point to an ESP-IDF build that this repository does not make (decision records [0019](documentation/decisions/0019-espressif-esp-hal.md) and [0020](documentation/decisions/0020-espressif-qemu-emulator.md)).

## Board release files

The [Platforms releases](https://github.com/xila-project/platforms/releases)
publish these files for the Arduino Nano 33 BLE (`nano-33-ble`), WT32-SC01
(`wt32-sc01`), WT32-SC01 Plus (`wt32-sc01-plus`) and the generic development
boards: ESP32 (`esp32-generic`), ESP32-S3 (`esp32-s3-generic`), ESP32-C3
(`esp32-c3-generic`) and ESP32-C6 (`esp32-c6-generic`). Replace `BOARD` with the
name in parentheses.

| File | Contents |
|---|---|
| `BOARD.bin` | Firmware image |
| `BOARD-storage.img` | Seeded LittleFS image sized to the storage partition |
| `BOARD-layout.toml` | nanoflash board layout |
| `BOARD-bootloader.bin` | Complete Espressif bootloader for the WT32 boards and the generic development boards |
| `BOARD-install.json` | nanoflash manifest for a full installation |
| `BOARD-update.json` | nanoflash manifest for a firmware update |

Download the manifest and the files it references from the same release. Each
manifest includes the SHA-256 digest of every image it references. The full
installation replaces all board files and accounts. On the Espressif boards
(the WT32 boards and the generic development boards), it also writes the
bootloader and generates the partition table from the layout. The Arduino
installation uses the board's existing bootloader.

Write the files with [nanoflash](https://github.com/AlixANNERAUD/nanoflash/releases)
0.4.1, the version that `mise.toml` pins. Use the manifest of the operation and
the serial port of the board:

```sh
nanoflash flash --board BOARD-update.json --port PORT
```

A firmware update preserves the storage partition. The WT32 update assumes
that the device already uses the published layout: nanoflash writes the
firmware at the offset of that layout, and compares the partition table on the
board only with the option `--expect-partition-table`. On the WT32-SC01 Plus,
this option also needs `--partition-table-offset 0x10000`. A release that changes
the layout of a board can need a full installation. In that case, its update file
makes a board with the old layout unable to start. Layout revision 2 of the WT32-SC01 Plus
is such a change (decision 0073). The partition table at `0x10000` of the
generic ESP32-S3, ESP32-C3 and ESP32-C6 boards is another one (decision 0110).
The partition table at `0xE000` of the ESP32 generic board is different: the
update file also starts on a board with the old table, and `mise run
flash:esp32-generic` replaces the table and keeps the files (decision 0116).
Layout revision 3 of the WT32-SC01 Plus is also different. Its update file starts
on a board with revision 2 only if the board has the release of 28 December 2026
or a later build. The board then keeps its files and its old table.
`mise run flash:wt32-sc01-plus` replaces the table and keeps these files (decision
0117). The release of 22 December 2026 also has revision 2, but another storage
format: after an update in one of these two ways, Xila does not start.
The release uses the
default configuration of each board. The WT32-SC01 Plus builds the verified
HTTPS client only with a trust store publisher key. The workflow of a tagged
release has no such key until #186 chooses it, so its images have no HTTPS
client. The WT32-SC01 Plus image of a development pre-release has one, because
it uses the development publisher key
([decision 0081](documentation/decisions/0081-verified-https-in-wt32-sc01-plus-development-releases.md)).
See
[Verified HTTPS](examples/boards/wt32-sc01-plus/README.md#verified-https).

### Development pre-releases

Before the first Xila release, the website flasher uses development builds.
Run the **Development board release** workflow from the Actions tab with a
Platforms commit on `main`. The workflow builds the board bundles of that
commit with the same `release:*` tasks as CI, combines them, and publishes
them as a GitHub pre-release. The publication also waits for the
`test:esp32-s3-qemu` task on that commit, which must log in to the shell in the
emulator within two attempts
([decision 0083](documentation/decisions/0083-boot-development-releases-in-the-emulator.md)).
The pre-release is tagged `development-<YYYY-MM-DD>-<short commit>`
(date in UTC). The pre-release is immutable: the workflow refuses to run when
the tag already exists, and no tag or release is ever edited, moved or deleted.
The website pins one such tag in its configuration and copies the files at
build time; at the 0.1 release it pins the `v0.1.0` release files instead.

A development pre-release also holds these files:

| File | Contents |
|---|---|
| `BOARD.elf` | Firmware with its debug information. It gives the [line of a panic](examples/boards/README.md#find-the-line-of-a-panic). Do not install it |
| `BOARD.cdx.json` | CycloneDX 1.6 component inventory of the images of the board |
| `BOARD.licenses.txt` | License and notice texts of the components of the inventory |
| `release.json` | Number of the storage formats, `storage-format`, and version of the console protocol, `console-protocol`, for all boards of the pre-release |
| `SHA256SUMS` | SHA-256 digest of every other file of the pre-release |

A firmware can read the storage of another release if both releases have the same
`storage-format`. An equal number is not sufficient for a firmware update: the
partition layout must fit too. If the numbers are different, the firmware of one
release cannot read the storage of the other one. Xila can then fail to start
after a firmware update, so do a full installation. A release without
`release.json` has an unknown number. Do not assume that its storage is compatible
([decision 0119](documentation/decisions/0119-storage-format-number-of-a-release.md)).

A program on a computer uses `console-protocol` to know, before an installation,
if it can manage a board that has this release. If the field is missing, the
version is unknown.

The inventory lists the Cargo packages of the firmware build, the native
libraries, the Rust standard library, the bootloader and the application
bundles of the storage image. To write it after a `release:BOARD` task, run
`mise run release:inventory BOARD`. It does not list the dependencies of the
application bundles.

The same task writes `BOARD.licenses.txt`. The texts come from the sources of
the components. The file names each component whose source holds no license
text of its own. The task fails for such a component until a reviewer adds it,
with the reason, to `EXCEPTIONS` in `tools/ci/license_texts.py`. See
[decision 0082](documentation/decisions/0082-component-inventory-of-board-releases.md).

The ESP32-P4X-Function-EV-Board is a build-only target. See the
[board portfolio decision](documentation/decisions/0005-board-portfolio.md).

## ESP32 boards in Espressif's QEMU

The Espressif boards in [`examples/boards`](examples/boards) share the firmware in `firmware/espressif`, which boots Xila's task manager, virtual file system, serial console and command-line shell on the `drivers/espressif` runtime drivers (executor, time, serial console, memory, random and power), backed by LittleFS on a flash partition. The `esp32-s3-qemu`, `esp32-c3-qemu` and `esp32-c6-qemu` boards use Espressif's emulated machines. The ESP32-S3 emulator board also verifies `/devices/random/source` and renders one LVGL frame. It runs headless in [Espressif's QEMU fork](https://github.com/espressif/qemu), so no board is needed. On Linux (x86_64 or aarch64), after `MISE_ENV=ci mise run ci:packages-espressif` (apt-based systems; it installs the native packages) and `npm ci`:

```sh
mise run setup:espressif-rust     # once: the rustup `esp` toolchain (Rust 1.100, Xtensa GCC, libclang)
mise run test:esp32-s3-qemu       # QEMU + espflash, build, merge a 4 MiB image, boot, check
```

The S3 task requires the startup line, LittleFS mount, RNG check, LVGL text formatting, LVGL flush, heap statistics and the `User name:` shell login prompt in order, plus a 160x120 frame with the line of the label on QEMU's virtual RGB panel. Each run keeps `uart.log`, `qemu.log` and `screen.png` in `target/espressif-emulator/runs/esp32s3.*`. A successful check removes its flash image copies. `mise run build:esp32-s3-qemu` stops after the flash image. To watch the panel in a window, run `target/espressif-emulator/tools/qemu-*/qemu/bin/qemu-system-xtensa -M esp32s3 -display sdl -nic none -drive file=target/espressif-emulator/esp32-s3-qemu-flash.bin,if=mtd,format=raw -serial stdio`. The panel is an emulator-only device, drawn by the `esp32-s3-qemu` board only.

After installing the native packages, run `mise run test:esp32-c6-qemu` to check startup, the LittleFS mount, heap statistics and the `User name:` shell login prompt. The task provisions stable Rust 1.100 and its `riscv32imac-unknown-none-elf` target, and keeps `uart.log` and `qemu.log` in `target/espressif-emulator/runs/esp32c6.*`. The C6 machine lacks a virtual display panel and a random source. The emulator image returns `DeviceUnavailable` from `/devices/random/source`, so the firmware does not permit the creation of the first account. Because the firmware therefore cannot create an account at the login prompt, the test seeds one into the first run's file system together with two native SDK images built by `mise run build:esp32-c6-qemu-sdk-images`: a second run logs in, runs the `riscv32imac` `hello` example from the shell and checks that the loader refuses the image built for an absent extension with its architecture error.

`mise run build:esp32-c6-qemu` builds the C6 emulator image in QIO mode to work around the DIO flash-read bug. A C6 hardware board would be its own board crate, with its own random source. On a fresh file system, the first login could then create an account. [Platforms #130](https://github.com/xila-project/platforms/issues/130)

Run `mise run test:esp32-c3-qemu` to boot the ESP32-C3 firmware on UART0.
The test checks startup, heap and stack statistics, and the `User name:`
prompt. It reboots the flash image to check that LittleFS mounts again
without formatting. The emulator's random register supplies pseudorandom
data. The board still declares no secure entropy source, so the first login
cannot create an account. Logs are in
`target/espressif-emulator/runs/esp32c3.*`. On the physical `esp32-c3-generic` board, the
console runs on UART0 through the USB-to-UART bridge of the development kit.
See the
[generic board instructions](examples/boards/README.md#generic-development-boards).

Run `mise run test:esp32-c3-qemu-panic` to check the restart after a panic. The
firmware of this test panics once after power on. The test checks that the
panic message is complete and that the firmware then starts again.

The `esp32-*-generic` boards build one headless image for each chip, for plain development boards that have only a serial console. See [generic development boards](examples/boards/README.md#generic-development-boards).

Versions and SHA-256 digests of QEMU and espflash are pinned in `mise.toml` and `tools/dev/install_espressif_emulator.sh`.

## Package installation (native runtime)

The native runtime mounts the CLI-only `package` command at
`/applications/executables/package`. It installs `.xpk` bundles from paths
in Xila's VFS or by name from the configured repositories, using 512-byte
TAR streaming and a full signature and SHA-256 inventory check **only at
installation time**. Normal execution of the installed Wasm never repeats
the package signature check. The installed package is stored at
`/applications/bundles/<package-id>/`; application-owned shortcuts in the bundle are discovered automatically by
the graphical shell when it opens the desk. The commands `install`, `upgrade`, `remove`, `recover`, `list`,
`info` and `search` manage packages, and the `repository` commands add, list and remove configured repositories.

```text
sudo package install dev.xila.clock
sudo package install /temporary/example.xpk
sudo package install /temporary/example.xpk --public-key /temporary/developer.pub
sudo package install /temporary/example.xpk --allow-untrusted
package list
```

The trust anchor is the root key pinned in each repository configuration at
`/configuration/system/packages/repositories/<name>.json`. The seed image
pins the official registry's root key, which the registry publishes as
`root.pub`. Installation verifies, in order, the root key, the repository
key, the registry entry, the package key, the package signature and then
every file hash. A local archive goes through the registry entry that pins
it: the installer looks up the archive's name and version in the configured
repositories, and that entry must match the archive's SHA-256 and size.
Passing `--public-key`
explicitly trusts another signer **for this installation only**, for offline
sideloading. Passing
`--allow-untrusted` explicitly skips *publisher authentication*, but never
SHA-256, TAR layout or compatibility validation. System-wide installation
currently requires a root (UID 0) Xila task; the first account is UID 1000,
belongs to the `sudo` group and has no implicit privilege escalation. A privileged package
service is future work. See [the CLI README](https://github.com/xila-project/applications/tree/main/executables/package)
for limitations and security assumptions.

<!-- xila:footer:start -->

---

Part of **[Xila](https://www.xila.dev/)** ·
[Repositories](https://github.com/xila-project) ·
[Community](https://matrix.to/#/#xila:anneraud.fr)

Special thanks to [Martin Legand](https://www.behance.net/martinlegand) for generously designing the Xila logo.

<!-- xila:footer:end -->
