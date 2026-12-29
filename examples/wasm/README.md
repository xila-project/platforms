# Browser example

The published example is at [platforms.xila.dev](https://platforms.xila.dev/). Localized versions are available under `demonstrations/wasm/<locale>/`.

From the repository root, prepare the separate application disk and build the
browser runtime:

```sh
mise run image:browser
mkdir -p target/seed/wasm
cp target/seed/browser/seed.img target/seed/wasm/seed.img
mise run check:browser
cd examples/wasm
trunk serve
```

Trunk copies `target/seed/wasm/seed.img` beside the runtime. Building the Rust
runtime alone requires no prebuilt guest binaries; serving a fresh installation
requires this image. Build guests and images with the same
`EMBEDDED_I18N_LOCALE` as the runtime (`en`, `fr`, `es`, `de`, `pt-BR`, `it`, `pl`, `ja` or `zh-CN`).

Serve the example over localhost or HTTPS. Saved disks require support for
the origin-private file system, `FileSystemFileHandle.createWritable`, and
Web Locks.

The example enables `xila-drivers-wasm/task_metrics`. It reports task poll time
and the time the browser executor waits between polls.

## Start of the page

The page shows one status text, `#disk-status`. It is in the middle of the page
until Xila creates its canvas, then in the Help panel. When the start fails, the
text gives the error. The error stays in the middle of the page, or in the panel
when a saved disk fails, because the panel has the recovery controls. After the
start, an error of the page does not change the text.

The text gives no size and no progress. The page does not know the size of the
compressed download.

## Keyboard and accessibility

The canvas takes the focus and handles the keys of Xila: Page Down and Page Up
move between fields. Tab leaves the canvas, so the page and a page that embeds it
have no keyboard trap. The closed Help panel takes no focus.

The document has the language of its demonstration. The Help panel is in English
on each page. The canvas has the role `application` and the name "Xila", so a
screen reader passes the keys to it. A screen reader cannot read the content of
the canvas.

## Running guest WebAssembly applications

Calculator, Clock, Dashboard, Digits, Hardware Lab, Pixel Painter, Serpent, Story Writer, Synth, Text Editor,
Tile Merge and Weather are provisioned in
`seed.img` at build time, along with their shortcuts. Memory starts with that
image on every page load. A new saved disk starts with the same image and
commits it after mounting LittleFS and initializing accounts.

Clock's settings directory is provisioned per user at
`<home>/applications/dev.xila.clock/configuration`, in the home recorded in the account
(`/users/alice` for an account named `alice`). Its saved preferences and
alarm follow the persistence limits of the selected disk. Accounts saved
before homes were recorded keep their numeric home: on such a saved disk the
first account's home stays `/users/1000`, so Clock and other application
settings remain there. Loading accounts never rewrites the saved records; use
a new saved disk to get the named home. A saved disk made before Core derived
passwords with PBKDF2 ([core#1166](https://github.com/xila-project/core/pull/1166))
keeps SHA-512 credentials, and its accounts cannot log in. Create a new saved
disk for them. Clock alerts require the application to stay
open; browser background-tab throttling can delay them.

On a fresh disk, choose a user name and enter and confirm a password. On a
disk with an existing account, use your saved credentials. Select an application on the desk, such as
**Calculator**, **Clock**, **Pixel Painter**, **Text Editor**, **Synth**, **Tile Merge** or **Serpent**. Text Editor uses a temporary on-disk working copy and edits UTF-8-safe 4 KiB pages. They can also be launched from Xila's terminal:

```text
/applications/executables/wasm /applications/bundles/dev.xila.calculator/executables/calculator.wasm
/applications/executables/wasm /applications/bundles/dev.xila.clock/executables/clock.wasm
/applications/executables/wasm /applications/bundles/dev.xila.pixel-painter/executables/pixel_painter.wasm
/applications/executables/wasm /applications/bundles/dev.xila.text-editor/executables/text_editor.wasm
/applications/executables/wasm /applications/bundles/dev.xila.synth/executables/synth.wasm
```

The example mounts the Wasmi-backed runtime at `/applications/executables/wasm`, with the same
graphics bindings as the native example. The browser keeps Wasmi because the WAMR C engine cannot
build for the `wasm32` target; the board firmware defaults to the WAMR classic interpreter
([applications#403](https://github.com/xila-project/applications/issues/403)). For other guests that are already
present in Xila's virtual filesystem and are not part of an installed package, pass
`--developer-mode`; without it the runtime refuses executables that are not
verified against an installed package manifest. Never pass it for installed
bundles.

```text
/applications/executables/wasm --developer-mode /path/to/guest.wasm
```

WASI Preview 1 command guests should export `_start: () -> ()`. Graphical guests must use compatible Xila graphics bindings; see the
[runtime documentation](../../executables/wasm/README.md) for supported APIs and
limits.

### Upload an application

Log in to Xila, then open the Help panel. Click **Choose application file**
or drop a single `.wasm` or `.xpk` file in the drop area. The file limit is
4 MiB. Close the Help panel to see the application window.

- For a `.wasm` file, select **Run in developer mode** for this upload. Xila
  cannot verify the file. The application runs with the signed-in user's
  permissions. Other files the application needs must already be on the
  selected disk before launching.
- For a `.xpk` file, sign in with a Xila administrator account. Select
  **Verify and install**. The browser runs the normal package installer,
  which requires the exact archive published by a configured registry and
  checks its signature and file hashes. Xila starts the single bundle
  executable or the bundle executable named by a Wasm `shortcuts/main.json`
  shortcut.

Xila copies the upload to temporary storage on the selected disk. It removes
the copy when the operation ends and clears temporary storage at the next boot.
On the default memory disk, reload discards all changes, including installed
packages and accounts. On a saved disk, installed packages and their data
follow that disk's normal persistence. The browser accepts one upload at a
time. Close a running guest before you upload another file.

When the disk already has the package, the page shows the installed version and
the version of the archive, and asks before the upgrade. The upgrade keeps the
data of the application. The installer refuses a version that is not newer.
Close the application before its upgrade.

The Help panel shows the standard output and the standard error of the
application while it runs. The panel keeps the last 16,384 characters. The
output uses no space on the disk. When the application ends, the status line
shows the exit status. When the application or the installer fails, the status
line also shows the last 256 characters of its standard error. The application
cannot read an input: its standard input is empty.

The `application-upload` feature is on by default for this example. Omit it
from the selected features in a `--no-default-features` build to remove the
upload entry point and hide its controls. An instance that boots directly into
a configured startup application also hides the controls.

## Localized and CJK builds

Build the Applications guests (`XILA_FONT_CATALOG_ROOTS=/path/to/applications`)
and browser runtime with the same `EMBEDDED_I18N_LOCALE`:

- **Simplified Chinese (`zh-CN`):** Core vendors `SourceHanSansSC-Regular.otf`
  and subsets only the characters used in translation catalogs and localized
  date/time formats.
- **Japanese (`ja`):** Core reads `SourceHanSansJP-Regular.otf` from
  `XILA_JAPANESE_FONT_PATH`. From the repository root, run `mise -E ci run ci:font-japanese`
  to check out the locked Core revision into `.ci-core-fonts` and download and
  verify the font, then export:

  ```sh
  export XILA_JAPANESE_FONT_PATH="$PWD/.ci-core-fonts/subsystems/graphics/fonts/SourceHanSansJP-Regular.otf"
  ```

For full multi-locale Pages builds (`mise -E ci run pages:build`), ensure
`.application-src` holds the locked `xila-project/applications` checkout (or
restrict `XILA_DEMO_LOCALES`). When `ja` is included and
`XILA_JAPANESE_FONT_PATH` is not set, `pages:build` runs `ci:font-japanese` and
uses the verified font. When the variable is set, `pages:build` uses that file
without a download and does not verify it.

## Visual identity

The browser help panel uses local Montserrat normal and italic variable web fonts, following the shared 400/600/700 text, heading and emphasis hierarchy. Trunk copies `fonts/` alongside the example; font rendering needs no Google Fonts connection. Keep `fonts/OFL.txt` with those files. The font and logo source revision is recorded in `fonts/README.md`.

Trunk also copies `licenses/THIRD_PARTY_NOTICES.txt` (linked from the browser help panel) alongside each demonstration. That file carries the copyright notices and license texts for Montserrat (`OFL-1.1`), Source Han Sans JP and SC (`OFL-1.1`, embedded in `ja` and `zh-CN` builds), Font Awesome Free (`OFL-1.1` for the embedded icon font; `CC BY 4.0` for the help-panel chevron SVGs), and base Unscii (Public Domain / CC0).

The OS canvas still uses the existing localized LVGL Montserrat Regular subsets at 10/14/18/28px, and Unscii for terminal content. Web font files are not compiled into the OS font tables or loaded into MCU flash. Bold wordmarks are outlined SVG assets.

## Browser limitations

- Choose a saved disk to keep files and settings across reloads.
- Click **Enable audio** in the browser page before launching Synth. The click
  starts one `WebAudioDevice` and mounts it at `/devices/audio/playback`; Synth
  then writes ordinary PCM through its file descriptor. If Synth is already
  open, choose **Retry audio** inside its window. Browsers may require this
  gesture because audio contexts cannot start during page initialization. The
  button is disabled while audio starts. If starting fails, the button offers a
  retry and the sidebar shows the browser's error; the console logs each step
  (`Browser audio: …`). A start that the browser leaves suspended for 10 seconds
  is reported as probably blocked: allow audio for the site in the browser's
  site permissions, then retry.
  The worklet reserves 8 KiB of PCM storage per stream slot (32 KiB across four
  slots). A full stream holds about 21 ms of 48 kHz stereo F32 audio.
- Applications are distributed in a separate seed image. The disk cache still
  occupies 16 MiB; running a guest also needs Wasmi's module and guest memory.
- Guests run cooperatively in Wasmi on the browser's executor, not as separate
  native browser WebAssembly instances. Fuel exhaustion and supported WASI
  suspension calls yield to the executor.
- There is no Xila network manager in this example. `/devices/network/http_client`
  and `/devices/network/https_client` speak the native devices' protocol (one
  raw HTTP/1.1 request written, then the response head and the decoded body
  read) on top of Fetch, so Weather and the shell's `web_request` work against
  servers that allow cross-origin requests (for example Open-Meteo). The
  default `transport_layer_security` feature mounts the HTTPS device. The
  browser verifies HTTPS certificates against its own trust store. It owns
  the connection: `Host`, `Connection`, `User-Agent`,
  `Accept-Encoding` and other headers pages may not set are dropped (the browser
  sets them; `User-Agent` is not CORS-safelisted either). The browser rejects
  HTTPS redirects and follows HTTP redirects. Failures are reported as I/O
  errors. Raw sockets and `dns_resolve` are unavailable. Plain `http` only works
  from an `http` page.
  The body is read from the browser one chunk at a time, so large responses do
  not accumulate in WebAssembly memory.
- The `package` installer is mounted at `/applications/executables/package` and
  runs from Xila's terminal. Installing a package from a local `.xpk` file
  needs no network and works, and so do the registry lookups behind
  `package search` and `package info`: `registry.xila.dev` answers with
  `access-control-allow-origin: *`. Downloading a package archive from a
  GitHub release does not work because the release URL redirects to the
  archive.
- Runtime limitations still apply, including the supported graphics subset,
  clock-only WASI polling, unsupported suspension in WebAssembly start sections,
  and the currently unused stack-size option.

Per-call WASI diagnostics are logged at Trace level, which the browser logger
does not display. Informational messages, warnings, and errors remain visible.

## Browser verification

Verified in headless Chromium 154 with a Trunk development build using Rust
stable. Temporary startup probes loaded guest files into the example's VFS and
launched them through the mounted `/applications/executables/wasm` executable:

- A minimal guest executed a host call, exhausted and replenished its fuel,
  resumed after WASI `sched_yield`, and handled success and nonzero `proc_exit`.
- The real `calculator` guest, built for `wasm32-wasip1`, evaluated `1 + 2 = 3`
  through LVGL button events, used WASI clock polling, and exited successfully
  with its window removed after a close request.

The storage regression suite also exercises OPFS persistence, first-use seed
import through Fetch, zero-byte placeholders, failed imports, corrupt existing
disks, lease handling and reopening an existing disk without downloading a seed.
The image-builder tests remount populated disks and check reproducibility.

The probes are not included in normal example startup. Generated
guest binaries are not committed. This is focused browser validation, not a
claim of full WASI/graphics compatibility or support across all browsers.

## Disk modes

**Memory (default).** Leave **Keep my files between visits** off in the
Help panel. Each tab starts from the current `seed.img` and keeps changes
in its own memory. Reloading or closing the tab discards all changes.
Memory uses no storage file or Web Lock, and the saved-disk controls are hidden.

**Saved disks.** Turn on **Keep my files between visits** to restart with a
saved disk. Xila reopens the last saved disk it used successfully if that
disk still exists, or creates a fresh one from the current seed. The Help
panel then lets you select, create, or remove a saved disk. The example
stores each 16 MiB disk in the origin-private file system. New images are
named `xila_YYYY-MM-DD.img`, with a numeric suffix for repeated creations on
the same date. The panel lists `xila_drive.img` and other disks from earlier
versions. The switch starts off for visitors who previously used the browser
example before it offered this setting. Xila remembers explicit choices when
browser preferences are available.

Changing the switch or choosing another disk restarts Xila. Leaving a
running saved disk saves pending changes first. Xila gives the open
applications 5 seconds to stop. After that time, it saves the disk again and
restarts without them. A Web Lock allows only one
tab to open a given saved disk at a time. Removing an inactive saved disk
requires confirmation and permanently deletes its contents.

Xila remembers the seed fingerprint of each newly saved disk. The panel
marks a disk whose fingerprint differs from the current seed as **older
seed version**. Disks created before fingerprinting show **seed version
unknown**. You can open either if it is still compatible with the runtime.
If a disk fails to mount, the Help panel displays the error and offers
**Rebuild from the current version** when the seed is available. Such a disk is
damaged, or a different version of Xila wrote it. Rebuilding requires
confirmation and replaces the disk's files and settings once the
current seed mounts and saves successfully. You can turn off **Keep my files
between visits** to restart in Memory, or create another saved disk while
retaining the older disk.

Synchronous OPFS handles are available only in workers, while this example's
UI and filesystem run on the browser main thread. The drive therefore keeps a
16 MiB memory cache. It saves the changes at boot, every second when there are
changes, and on normal shutdown. A save copies only the changed blocks of
64 KiB. The browser applies them to a copy of the file, then replaces the file
atomically. Only the first save of a new disk writes the complete 16 MiB. One
save runs at a time.

**Durability:** synchronous filesystem flushes update the cache, not OPFS.
`DriveDevice::sync().await` waits for an OPFS commit and reports storage errors;
autosave errors are logged and retried. Abrupt reloads, tab closure, or crashes
can lose changes since the last successful save. Background-tab timer throttling
can increase that window. OPFS is browser-managed storage: quota limits, private
browsing, clearing site data, or browser eviction can remove it. This is not a
substitute for backups. Changing the disk size does not silently resize an
existing image.

Reload in Memory to reset the demo. Use **Rebuild from the current version**
to reset an older or unmountable saved disk, or remove an inactive disk using
the panel.

## Browser storage tests

Install `wasm-bindgen-cli` matching the resolved `wasm-bindgen` dependency and a
Chrome/Chromium WebDriver matching your browser, then run from the repository root:

```sh
CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner \
CHROMEDRIVER=/path/to/chromedriver \
cargo test -p xila-drivers-wasm --target wasm32-unknown-unknown --test opfs
```

For a non-default browser binary, set `WASM_BINDGEN_TEST_WEBDRIVER_JSON` to a JSON
file containing `{"goog:chromeOptions":{"binary":"/path/to/chromium"}}`.
These tests use real OPFS files, including MBR/LittleFS save/reopen coverage.
The disk-name and collision rules can also be tested with
`node --test examples/wasm/tests/disk_manager.test.mjs`. The simulated server of Dashboard has its own
tests in `examples/wasm/tests/demonstration_server.test.mjs`.

The HTTP client device is tested with a replaced `fetch` and needs no network.
Request translation and response framing also run as library tests in the
browser (`--lib`); the device tests run under Node in CI and locally via
`mise run test:browser-http`:

```sh
mise run test:browser-http
```

To test disk switching, recovery and application uploads in Chromium, serve
the English example as shown above, install Playwright locally, and run the
browser regressions:

```sh
npm install --no-save --package-lock=false playwright
npx playwright install chromium
XILA_BROWSER_EXAMPLE_ADDRESS=http://localhost:8080 \
node --test --test-concurrency=1 \
  examples/wasm/tests/{browser_start_message,browser_keyboard,browser_disk_modes,browser_disk_change,browser_dashboard,browser_application_upload}.test.mjs
```

The demonstration workflow runs the start, keyboard, disk change, Dashboard and upload
tests on the built English page before it publishes the page
([decision 0084](../../documentation/decisions/0084-test-the-demonstration-before-publication.md)).
After `mise -E ci run pages:build`, `mise -E ci run test:browser-smoke` runs the
same tests, with the signed package path.

To include the signed package path, set `XILA_BROWSER_PACKAGE_FILE` to an
uninstalled graphical guest archive listed by the configured registry. This
part of the test needs network access to the registry. It installs and starts
the package, closes its window and uploads the archive again.

See [Synth](../../executables/synth/README.md) for controls, silent mode,
existing-disk behavior and the audio smoke-test procedure.

## Digits NN demo

The default `neural-network` feature mounts a runtime CPU model loader at
`/devices/nn/cpu` using the shared portable CPU backend (no model is embedded in
the firmware; `--no-default-features` omits it); applications write a TFLite
model to that node and send the `LOAD` control command. `mise run image:browser`
includes the pinned, signed Digits release in the reference image. For a local
guest build, follow the commands in `../native/README.md` and create a seed with `--bundle wasm` and
those bundles. Serve it as `seed.img` beside the matching browser runtime. Reload in Memory
or create a saved disk to use the new seed while retaining older saved disks. The guest uses Xila's VFS NN API inside the browser host,
without WebGPU or a separate JavaScript inference engine.

## Dashboard with simulated data

Dashboard shows a simulated packaging line. The page answers the requests of
Dashboard to the address `https://demonstration.invalid`
(`demonstration_server.mjs`) in the same way as Grafana. No request to this
address leaves the browser. To read a real server, change the address and the
token in the settings of Dashboard. The server must accept requests from the
origin of the page.

The first account of a new disk gets this configuration. An account on a saved
disk from an earlier version does not get it, because that disk does not contain
Dashboard.

Open the page with `?start=dashboard` to start Dashboard without a login, as a
device with one application does
([decision 0030](../../documentation/decisions/0030-startup-application.md)). This start uses
the memory disk, and the Help panel has no application upload. The account of
this start is `demonstration`, and its password is also `demonstration`.

The default Cargo feature `demonstration-dashboard` contains the simulated
server, the configuration of Dashboard and its start without a login. A build
without this feature leaves them out. In such a build, the page still opens the
memory disk for `?start=dashboard`, but it shows the usual first screen. The
image still contains Dashboard, and the Help panel still describes the simulated
data.

## Story Writer

Story Writer runs the 260-thousand-parameter language model stories260K through
the same loader node. The default `neural-network` feature already holds what it
needs: all nanoglia operators, the states of the key and value caches
(`neural-network-states`) and a loader limit of 2 MiB, which is more than the
model size. The browser example needs no separate language model feature. The
board feature `neural-network-language-model` exists because boards pick single
operators and a smaller loader limit (decision 0062). The model needs about
850 KB of memory while it is open. `mise run image:browser` includes the pinned,
signed Story Writer release in the reference image.

## Hardware Lab

Hardware Lab inspects, configures and drives the GPIO lines of `/devices/gpio`.
A browser has no pins. The default `virtual-gpio` feature mounts four virtual
lines, `pin0` to `pin3`. The driver connects `pin0` to `pin1` and `pin2` to
`pin3`, and `pin3` is an input only. To see a signal, select `pin0`, set the
mode to output and select **Apply** twice. Then select `pin1`, set the mode to
input and select **Apply**: `pin1` reads the level of `pin0`. No electrical
circuit exists, so the pull resistor and output stage options change only the
levels that the driver calculates.

## Design decisions

Design decisions that concern this crate:

- [0003.  Browser disk persisted in OPFS across reloads (original default)](../../documentation/decisions/0003-browser-opfs-persistent-disk.md)
- [0005.  Board portfolio: a small, deeply qualified reference set](../../documentation/decisions/0005-board-portfolio.md)
- [0006.  Repository layout: one driver crate per backend family](../../documentation/decisions/0006-repository-layout.md)
- [0008.  Browser demonstration published from Platforms Pages](../../documentation/decisions/0008-pages-demo.md)
- [0010.  CI installs native packages through mise; host tests use nextest](../../documentation/decisions/0010-ci-packages-and-nextest.md)
- [0013.  CI and releases run only locked or tagged revisions](../../documentation/decisions/0013-locked-revisions-in-ci.md)
- [0016.  Device nodes and boot executables in memory, not in flash](../../documentation/decisions/0016-devices-in-memory.md)
- [0018.  Browser example boots from memory disks by default](../../documentation/decisions/0018-browser-memory-disks.md)
- [0024.  Browser draw buffer: one bounded row tile](../../documentation/decisions/0024-browser-draw-tile.md)
- [0030.  Boot directly into one startup application](../../documentation/decisions/0030-startup-application.md)
- [0032.  Time sources per platform: build date, time zone, network time, real-time clock](../../documentation/decisions/0032-time-sources.md)
- [0035.  mold linker for host Linux builds](../../documentation/decisions/0035-mold-linker.md)
- [0064.  Seed Story Writer in the browser and native images](../../documentation/decisions/0064-seed-story-writer-in-browser-and-native-images.md)
- [0077. Stage browser application uploads on the selected disk](../../documentation/decisions/0077-stage-browser-application-uploads.md)
- [0084. Test the browser demonstration before publication](../../documentation/decisions/0084-test-the-demonstration-before-publication.md)
- [0092. Show Dashboard with simulated data in the browser demonstration](../../documentation/decisions/0092-show-dashboard-with-simulated-data-in-the-browser.md)
- [0098. Seed Hardware Lab in the browser, native and WT32-SC01 Plus images](../../documentation/decisions/0098-seed-hardware-lab-in-browser-and-native-images.md)
- [0104. Share the startup steps of the headless Cortex-M boards](../../documentation/decisions/0104-share-the-startup-of-the-cortex-m-boards.md)
