# Design decisions

This folder holds one decision record per design decision of
this repository, as `NNNN-short-title.md`, numbered in date order. Each record
has a status, a date, a source (Recorded with a link, or Inferred from the code
and the history), the crates the decision concerns (`Crates:`), the event or
measurement that should make someone revisit it (`Review trigger:`), and the
sections Context, Decision, Impact on the design
priorities, Alternatives that were rejected, Consequences, References. The
README of every listed crate that has one links back to its records in a
Design decisions section. Write
records in ASD-STE100 Simplified Technical English: one idea per sentence, short
active sentences, present tense for facts, the same term for the same concept,
no em or en dashes, no unexplained abbreviations. Never rewrite an accepted
record: a change of decision is a new record that supersedes the old one, and
the old one gets "Superseded by NNNN". Record only decisions with a reason, not
descriptions of how code works; link to READMEs instead of copying them. Read
this folder before you change a design that a record covers, and add or
supersede a record when you make a design choice. Number 0033 is not used. Its
draft waits for platforms#246.

| Number | Title | Status | Date |
|---|---|---|---|
| 0001 |  Native window backend: pixels and winit instead of SDL2 | Accepted | 2024-11-16 |
| 0002 |  Native networking: smoltcp over a TUN/TAP interface, opt-in | Accepted | 2026-01-25 |
| 0003 |  Browser disk persisted in OPFS across reloads (original default) | Superseded by 0018 | 2026-10-12 |
| 0004 |  Profiling is opt-in tooling; ordinary builds carry no instrumentation | Accepted | 2026-10-14 |
| 0005 |  Board portfolio: a small, deeply qualified reference set | Accepted | 2026-10-16 |
| 0006 |  Repository layout: one driver crate per backend family | Accepted | 2026-10-27 |
| 0007 |  Seed images: raw MBR disk with one LittleFS partition | Accepted | 2026-10-27 |
| 0008 |  Browser demonstration published from Platforms Pages | Accepted | 2026-10-27 |
| 0009 |  Docker runtime image: separate builder, non-root user | Accepted | 2026-10-27 |
| 0010 |  CI installs native packages through mise; host tests use nextest | Accepted | 2026-10-28 |
| 0011 |  Native UI work goes through the headless Debug transport | Accepted | 2026-10-28 |
| 0012 |  Official seed images contain released, signed application bundles | Accepted | 2026-11-02 |
| 0013 |  CI and releases run only locked or tagged revisions | Accepted | 2026-11-09 |
| 0014 |  Nanoglia backend with a runtime model loader | Accepted | 2026-11-09 |
| 0015 |  Nano 33 BLE flash and RAM layout behind the Arduino bootloader | Accepted (flash layout superseded by 0105) | 2026-11-11 |
| 0016 |  Device nodes and boot executables in memory, not in flash | Accepted | 2026-11-17 |
| 0017 |  PSRAM joins the global heap on Espressif boards | Accepted | 2026-11-18 |
| 0018 |  Browser example boots from memory disks by default | Accepted (supersedes 0003) | 2026-11-18 |
| 0019 |  Espressif drivers build on esp-hal, not ESP-IDF | Accepted | 2026-11-18 |
| 0020 |  Espressif QEMU fork as the CI emulator | Accepted | 2026-11-19 |
| 0021 |  portable-atomic on chips without compare-and-swap | Accepted | 2026-11-19 |
| 0022 |  Pointer drivers queue events so short taps are not lost | Accepted | 2026-11-20 |
| 0023 |  One shared Espressif firmware crate and one crate per board | Accepted (WT32-SC01 Plus layout superseded by 0073, HTTPS section superseded by 0079, parts superseded by 0127) | 2026-11-22 |
| 0024 |  Browser draw buffer: one bounded row tile | Accepted | 2026-11-22 |
| 0025 |  Executable memory for native executables per target | Accepted | 2026-11-22 |
| 0026 |  Host file system entry operations act on pinned directory handles | Accepted | 2026-11-22 |
| 0027 |  The WT32-SC01 Plus mounts the WebAssembly runner | Accepted | 2026-11-23 |
| 0028 |  WT32-SC01 Plus clocks: 240 MHz CPU and 80 MHz memories | Accepted | 2026-11-23 |
| 0029 |  No compare-and-set on PSRAM on Xtensa; cache erratum flags on ESP32 | Accepted | 2026-11-24 |
| 0030 |  Boot directly into one startup application | Accepted | 2026-11-24 |
| 0031 |  microSD card support on the WT32-SC01 Plus | Accepted | 2026-11-24 |
| 0032 |  Time sources per platform: build date, time zone, network time, real-time clock | Accepted | 2026-11-26 |
| 0034 |  Wasm memory growth allowance is set per board | Superseded by 0043 | 2026-11-27 |
| 0035 |  mold linker for host Linux builds | Accepted | 2026-11-28 |
| 0036 |  Board crates declare the exposed and withheld GPIO pins                         | Accepted | 2026-11-24 |
| 0037 |  Share the startup steps of the two native binaries                              | Superseded by 0127 | 2026-11-29 |
| 0038 | Make the Nano 33 BLE crash report optional | Accepted | 2026-11-29 |
| 0039 | nanoflash owns board layouts and flashing | Accepted (WT32-SC01 Plus bootloader superseded by 0073, generic ESP32-S3, ESP32-C3 and ESP32-C6 bootloaders by 0110, generic ESP32 bootloader by 0116) | 2026-11-30 |
| 0040 | Task and executor activity metrics in platform examples | Accepted | 2026-12-02 |
| 0041 | CI reports and limits the flash and static RAM use of board images | Accepted | 2026-12-06 |
| [0042](0042-watchdogs-on-embedded-boards.md) | Use a hardware watchdog on each embedded board | Accepted | 2026-12-07 |
| 0043 | Set WebAssembly launch limits per board | Accepted (supersedes 0034) | 2026-12-07 |
| 0044 | Normalize mouse wheel input in the pointer drivers | Accepted | 2026-12-07 |
| [0045](0045-opt-in-improv-on-the-serial-console.md) | Require opt-in for Improv on the serial console | Accepted | 2026-12-07 |
| [0046](0046-board-font-glyph-sets.md) | Each board chooses its font glyph sets | Accepted | 2026-12-08 |
| [0047](0047-main-stack-measurement.md) | Measure the main stack high-water mark at run time | Accepted | 2026-12-08 |
| [0048](0048-compact-sha2-on-espressif.md) | Use compact software SHA-2 on Espressif targets | Accepted | 2026-12-08 |
| 0049 | Take xtensa-lx-rt from the esp-hal 1.2.3 release tag | Superseded by 0052 | 2026-12-10 |
| [0050](0050-stable-source-path-remapping.md) | Remap source paths with stable compiler flags | Accepted | 2026-12-10 |
| 0051 | Allocate speaker DMA on demand | Superseded by 0060 | 2026-12-08 |
| [0052](0052-esp-hal-1-3-with-optimized-hal-code.md) | Move the Espressif boards to esp-hal 1.3 and build esp-hal at opt-level 2 where it needs it | Accepted (the `esp-storage` pin is superseded by 0074, the placement of the Wi-Fi code by 0123) | 2026-12-12 |
| [0053](0053-reclaim-bootloader-ram.md) | Use reclaimed bootloader SRAM for the Espressif heap | Accepted | 2026-12-08 |
| [0054](0054-stm32f746g-discovery.md) | STM32F746G-DISCO: storage, memory and emulator | Accepted | 2026-12-13 |
| [0055](0055-format-only-blank-storage.md) | Format only blank storage at boot | Accepted | 2026-12-13 |
| [0056](0056-boot-stack-frame-limit.md) | Limit the stack frame of each WT32 firmware function | Accepted | 2026-12-13 |
| 0057 | Use host terminal settings for the native console | Superseded by 0059 | 2026-12-13 |
| [0058](0058-raspberry-pi-pico-2-w-on-embassy-rp.md) | Raspberry Pi Pico 2 W on embassy-rp, with the Cortex-M runtime shared | Accepted | 2026-12-13 |
| [0059](0059-cancel-hidden-native-input-as-end-of-input.md) | Cancel hidden native input as end of input | Accepted (supersedes 0057) | 2026-12-13 |
| [0060](0060-speaker-dma-while-audio-is-queued.md) | Run the speaker DMA only while a stream has queued audio | Accepted (supersedes 0051) | 2026-12-14 |
| [0061](0061-console-file-transfer-in-plus-images.md) | Enable the console file transfer in the WT32-SC01 Plus release files | Accepted | 2026-12-14 |
| [0062](0062-run-language-models-with-states.md) | Run language models with states | Accepted | 2026-12-14 |
| [0063](0063-verify-hybrid-signatures-on-wt32-boards.md) | Verify hybrid package signatures on the WT32 boards | Accepted | 2026-12-14 |
| [0064](0064-seed-story-writer-in-browser-and-native-images.md) | Seed Story Writer in the browser and native images | Accepted | 2026-12-15 |
| [0065](0065-fuse-language-model-attention.md) | Fuse language model attention | Accepted | 2026-12-15 |
| [0067](0067-esp32-p4-entropy.md) | Reserve ADC1 for ESP32-P4 entropy by default | Accepted (read interval superseded by 0121) | 2026-12-18 |
| [0068](0068-nordic-i2c-dma-storage.md) | Keep Nordic I2C DMA buffers owned by the controller | Accepted | 2026-12-15 |
| [0069](0069-probe-filtered-twai-frames.md) | Keep one accepted CAN frame across readiness probes | Accepted | 2026-12-15 |
| [0070](0070-transmit-classic-remote-frames.md) | Keep the requested length of a classic CAN remote frame | Accepted | 2026-12-15 |
| [0071](0071-answer-multicast-dns-on-network-boards.md) | Answer multicast DNS queries on the WT32-SC01 Plus, the classic WT32-SC01 Wi-Fi build and the native host | Accepted | 2026-12-18 |
| [0072](0072-build-esp-radio-without-wifi-softap.md) | Build esp-radio without Wi-Fi access point support | Accepted | 2026-12-18 |
| [0073](0073-wt32-sc01-plus-two-firmware-slots.md) | Two 6 MiB firmware slots and an ESP-IDF rollback bootloader on the WT32-SC01 Plus | Accepted (supersedes parts of 0023 and 0039; partition table superseded by 0117) | 2026-12-19 |
| [0074](0074-espressif-flash-access-through-esp-hal.md) | Access the Espressif flash through `esp_hal::flash` | Accepted (supersedes the `esp-storage` pin of 0052) | 2026-12-19 |
| [0075](0075-verify-firmware-updates-in-the-kernel.md) | Verify firmware updates in the kernel against a pinned root key | Accepted | 2026-12-19 |
| [0076](0076-use-one-transmit-buffer-for-nordic-uart.md) | Use one transmit buffer for Nordic UART | Accepted | 2026-12-15 |
| [0077](0077-stage-browser-application-uploads.md) | Stage browser application uploads on the selected disk | Accepted | 2026-12-19 |
| [0078](0078-receive-espressif-uart-console-input-in-the-interrupt.md) | Receive Espressif UART console input in the interrupt handler | Accepted | 2026-12-20 |
| [0079](0079-wt32-sc01-plus-verified-https.md) | Build verified HTTPS on the WT32-SC01 Plus when a publisher key is set | Accepted (supersedes the HTTPS section of 0023) | 2026-12-20 |
| [0080](0080-generic-images-for-development-boards.md) | One generic headless image for each Espressif development board family | Accepted | 2026-12-20 |
| [0081](0081-verified-https-in-wt32-sc01-plus-development-releases.md) | Build verified HTTPS into the WT32-SC01 Plus development releases | Accepted | 2026-12-21 |
| [0082](0082-component-inventory-of-board-releases.md) | Publish a CycloneDX component inventory of each board image | Accepted | 2026-12-22 |
| [0083](0083-boot-development-releases-in-the-emulator.md) | Boot a development release commit in the emulator before publication | Accepted | 2026-12-22 |
| [0084](0084-test-the-demonstration-before-publication.md) | Test the browser demonstration before publication | Accepted | 2026-12-22 |
| [0085](0085-seed-package-origins.md) | Seed an origin record for each released application | Accepted | 2026-12-22 |
| [0086](0086-keep-constants-of-espressif-boards-in-flash.md) | Keep the switch tables and merged constants of Espressif boards in flash | Accepted | 2026-12-22 |
| [0087](0087-restart-espressif-boards-after-a-panic.md) | Restart the Espressif boards by software after a panic | Accepted | 2026-12-22 |
| [0088](0088-console-file-transfer-in-releases-without-a-network-path.md) | Enable the console file transfer in the releases that have no other package path | Accepted (extends 0061) | 2026-12-23 |
| 0089 | Build the other boards only when a board can change | Superseded by 0112 | 2026-12-23 |
| [0090](0090-read-native-input-only-when-it-is-ready.md) | Read native input only when it is ready | Accepted (extends 0059) | 2026-12-23 |
| [0091](0091-keep-free-memory-in-the-browser-heap.md) | Keep 16 KiB free in the browser heap | Accepted | 2026-12-23 |
| [0092](0092-show-dashboard-with-simulated-data-in-the-browser.md) | Show Dashboard with simulated data in the browser demonstration | Accepted | 2026-12-24 |
| [0093](0093-interrupt-a-command-at-console-input.md) | Interrupt a command at console input | Accepted | 2026-12-23 |
| [0094](0094-read-one-point-from-the-goodix-gt911.md) | Read one point from the Goodix GT911 | Accepted | 2026-12-24 |
| [0095](0095-guard-packaged-services-after-a-reset.md) | Guard packaged services after a reset | Accepted | 2026-12-24 |
| [0096](0096-run-programs-from-the-qspi-flash.md) | Run programs from the QSPI flash of the STM32F746G-DISCO | Accepted | 2026-12-24 |
| [0097](0097-offer-keyboard-layouts-on-the-wt32-boards.md) | Offer keyboard layouts on the WT32 boards | Accepted | 2026-12-24 |
| [0098](0098-seed-hardware-lab-in-browser-and-native-images.md) | Seed Hardware Lab in the browser, native and WT32-SC01 Plus images | Accepted | 2026-12-24 |
| [0099](0099-raise-the-root-floor-without-an-update.md) | Raise the root version floor without an update | Accepted | 2026-12-24 |
| [0101](0101-retry-an-interrupted-wifi-startup-one-time.md) | Retry an interrupted Wi-Fi startup one time | Accepted (markers superseded by 0122) | 2026-12-25 |
| [0102](0102-demonstrate-the-services-on-a-computer-without-root.md) | Demonstrate the services on a computer without root | Accepted | 2026-12-25 |
| [0103](0103-run-the-desktop-program-on-windows-and-macos.md) | Run the desktop program on Windows and macOS | Accepted | 2026-12-25 |
| [0104](0104-share-the-startup-of-the-cortex-m-boards.md) | Share the startup steps of the headless Cortex-M boards | Accepted (parts superseded by 0127) | 2026-12-25 |
| [0105](0105-one-nano-33-ble-flash-layout.md) | One Nano 33 BLE flash layout with 512 KiB of firmware | Accepted (supersedes part of 0015) | 2026-12-26 |
| [0106](0106-wifi-profile-without-address.md) | Keep the Wi-Fi profile in a versioned JSON file without an address | Accepted | 2026-12-26 |
| [0110](0110-64-kib-bootloader-region-on-the-generic-boards.md) | Give the generic ESP32-S3, ESP32-C6 and ESP32-C3 boards a 64 KiB bootloader region | Accepted | 2026-12-26 |
| [0111](0111-name-each-board-job.md) | Name each board job and build related variants in one job | Accepted | 2026-12-26 |
| [0112](0112-validate-pull-requests-in-a-merge-queue.md) | Validate pull requests in a merge queue | Accepted (supersedes 0089) | 2026-12-26 |
| [0113](0113-read-a-resistive-panel-with-an-own-xpt2046-driver.md) | Read a resistive panel with an own XPT2046 driver | Accepted | 2026-12-26 |
| [0114](0114-run-the-graphical-shell-on-a-board-without-psram.md) | Run the graphical shell on a board without PSRAM | Accepted | 2026-12-26 |
| [0115](0115-release-images-without-panic-locations.md) | Release images of the Xtensa boards without panic locations | Accepted | 2026-12-27 |
| [0116](0116-52-kib-bootloader-region-on-the-esp32-generic-board.md) | Give the ESP32 generic board a 52 KiB bootloader region | Accepted | 2026-12-27 |
| [0117](0117-code-store-partition-on-the-wt32-sc01-plus.md) | A code store partition on the WT32-SC01 Plus | Accepted (supersedes the partition table of 0073) | 2026-12-28 |
| [0118](0118-identify-the-board-and-its-flash-layout.md) | Identify the board and its flash layout | Accepted | 2026-12-28 |
| [0119](0119-storage-format-number-of-a-release.md) | Give the storage format number in one file of each release | Accepted | 2026-12-28 |
| [0120](0120-ssh-server-in-the-images-of-the-wt32-sc01-plus.md) | Put the SSH server in the images of the WT32-SC01 Plus | Accepted | 2026-12-29 |
| [0121](0121-read-the-espressif-generator-as-esp-idf-does.md) | Read the Espressif generator as ESP-IDF does | Accepted (supersedes the read interval of 0067) | 2026-12-29 |
| [0122](0122-keep-the-radio-start-record-in-one-file.md) | Keep the record of the radio start in one file | Accepted (supersedes the markers of 0101) | 2026-12-30 |
| [0123](0123-run-the-wifi-performance-code-from-the-flash.md) | Run the performance code of Wi-Fi from the flash | Accepted (supersedes the placement of the Wi-Fi code in 0052) | 2026-12-30 |
| [0124](0124-keep-the-wifi-log-strings-out-of-the-image.md) | Keep the strings of the Wi-Fi driver log out of the image | Accepted | 2026-12-30 |
| [0125](0125-run-programs-with-their-own-stack-without-the-stack-pointer-check.md) | Run programs with their own stack without the stack pointer check of the radio scheduler | Accepted | 2026-12-30 |
| [0126](0126-put-python-in-the-images-of-the-wt32-sc01-plus.md) | Put Python in the images of the WT32-SC01 Plus | Accepted | 2026-12-31 |
| [0127](0127-start-a-product-from-its-declaration.md) | Start a product from its declaration | Accepted (supersedes 0037 and parts of 0023 and 0104) | 2026-12-31 |
