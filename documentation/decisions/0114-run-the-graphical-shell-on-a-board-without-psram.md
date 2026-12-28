# 0114. Run the graphical shell on a board without PSRAM

- Status: Accepted
- Date: 2026-12-26
- Source: [Platforms issue 549](https://github.com/xila-project/platforms/issues/549)
- Crates: `xila-board-esp32-2432s028r`, `xila-firmware-espressif`
- Review trigger: the first start on a board, a main stack mark above 40 KiB, or a free heap below 64 KiB with the desk open

## Context

The ESP32-2432S028R is a popular ESP32 board with a screen, 4 MB of flash and no
PSRAM. The other boards with a screen have external RAM. The ESP32 has
two regions of internal RAM for data: 192 KiB for the static data, the main stack
and a heap reservation, and 98,768 bytes that the boot loader frees.

## Decision

- Run the full graphical session, with the features of the WT32-SC01 but without
  neural networks and the account commands. Only the WT32 boards enable these
  commands ([platforms#871](https://github.com/xila-project/platforms/pull/871)):
  boards with less flash stay without them.
- Reserve 128 KiB of the first region for the heap, not 96 KiB. The heap has 229,840
  bytes and the main stack 55,072 bytes. The WT32-SC01 Plus runs all its
  features with a smaller stack.
- Use two draw buffers of 20 rows, 25,600 bytes together, and light rendering, which
  does not need the buffers of blended backdrops.
- Keep WAMR and the package installer, with the limits of the boards without PSRAM.
- Give 2,560 KiB of flash to the firmware and 1,472 KiB to the storage. The boot
  loader region stays at 28 KiB.
  [Issue 806](https://github.com/xila-project/platforms/issues/806) decides its size
  for the ESP32 boards.
- Keep the board out of the release files and out of the flasher of the website
  until a person has tested it.
- Put the settings of the image in `image.sh` in the folder of the board. The other
  boards keep their entries in `build_espressif_image.sh`:
  [issue 659](https://github.com/xila-project/platforms/issues/659) tracks them.

## Impact on the design priorities

The first build has an image of 1,946,144 bytes and 141,532 bytes of static data. The
heap values are calculated from the WT32-SC01, not measured on this board.
About 53,216 bytes of heap are in use after the start and 176,624 bytes are free. On
a 64-bit computer, the desk, Settings and Terminal use between 68 KB and 95 KB of
heap. The pointers of the ESP32 have half that size, so this is an upper limit.

## Alternatives that were rejected

- A headless image: `esp32-generic` already runs on this module.
- A heap reservation of 96 KiB: 32 KiB less free heap, for a main stack that the
  measured mark of 24,464 bytes does not need.
- One draw buffer: it saves 12,800 bytes, but rendering then waits for the bus.
- A board with PSRAM, such as the LilyGO T-Display-S3: it stays possible, but it
  does not replace this board.

## Consequences

Large packages and graphical WebAssembly applications can fail for lack of memory.
A board test must check the free heap and the main stack mark with the desk, Settings
and Terminal open, the colours, the orientation and the touch calibration.
