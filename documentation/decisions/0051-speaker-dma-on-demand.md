# 0051. Allocate speaker DMA on demand

- Status: Superseded by 0060
- Date: 2026-12-08
- Source: Recorded (https://github.com/xila-project/platforms/issues/395)
- Crates: `xila-drivers-espressif`, `xila-firmware-espressif`
- Review trigger: hardware measurements show unacceptable first-sound latency, or Core supports an owned mixer that can be initialized in place

## Context

The WT32-SC01 Plus speaker driver reserved 8,288 bytes of internal SRAM
and refilled the transmit buffer with silence from boot.

## Decision

Reserve internal heap memory for the DMA buffer and descriptors on the
first playback open. Return an out-of-memory error if the reservation
fails. Free the reservation after the last open stream closes and playback
drains. Keep the output task asleep between playback sessions.

Keep the mixer at mount. Core's playback device borrows a pinned mixer
for the lifetime of the firmware. Allocating a mixer per session with the
current interface would require a new ownership scheme for the open
file contexts and output task.

## Impact on the design priorities

RAM: 8,288 bytes move from the speaker's static storage to the internal
heap. The firmware already reserves the heap in static RAM. A playback
session uses the same buffer capacity plus allocator overhead. The mixer
continues to use the ordinary heap.

CPU time: the output task waits for an open while idle. First-sound latency and idle CPU time
need board measurements.

Security and stability: DMA storage has the alignment and internal SRAM
placement required by the ESP32-S3. The driver stops DMA before returning
its storage to the heap.

## Alternatives that were rejected

- Stop DMA between sessions and keep the static buffer. This avoids idle
  refills and keeps the 8,288-byte reservation.
- Leave DMA running. This keeps both the reservation and idle refills.

## Consequences

The first open of each playback session can return an out-of-memory error.
An application can retry after other allocations are freed.

## References

- https://github.com/xila-project/platforms/issues/395
- [0017. PSRAM joins the global heap on Espressif boards](0017-psram-global-heap.md)
- [ESP32-S3 Technical Reference Manual, I2S controller](https://documentation.espressif.com/esp32-s3_technical_reference_manual_en.pdf#page=1040)
