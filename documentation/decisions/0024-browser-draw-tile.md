# 0024. Browser draw buffer: one bounded row tile

- Status: Accepted
- Date: 2026-11-22
- Source: Recorded (https://github.com/xila-project/platforms/pull/153)
- Crates: `xila-drivers-wasm, xila-wasm-example`
- Review trigger: a browser benchmark (issue #23) shows the tile is too small or too large

## Context
The browser startup requested two full-resolution `XRGB8888` draw buffers. The
first full-screen paint grew a third full-frame conversion buffer. That buffer
stayed allocated for the session. LVGL renders in partial mode and the canvas
flush is synchronous, so the buffers were not needed.

## Decision
The browser example requests a single draw buffer. The buffer is one horizontal
band of 64 rows (`double_buffered = false`, partial render mode). The size is
clamped to 32,767..131,072 pixels, at most 512 KiB in `XRGB8888`.
`CanvasScreenDevice` grows its conversion buffer with `reserve_exact`, reuses
its storage across flushes, and passes only the active tile to `putImageData`
(platforms#153).

## Impact on the design priorities
RAM, measured in headless Chromium: at 1920x1080 the linear memory drops from
25.31 MiB to 2.50 MiB (-90.1%). The draw buffers drop from 2 x 7.91 MiB to
480 KiB. The conversion peak drops from 7.91 MiB to 480 KiB. At 2560x1440 the
total drops from 43.69 MiB to 3.50 MiB (-92.0%). CPU time: first paint at
1920x1080 goes from 139.8 ms to 318.5 ms. The cause is the many smaller flushes.
Steady-state redraws stay in the same range (3.4 ms to 4.1 ms). Flash memory:
none.

## Alternatives that were rejected
Two full-frame draw buffers. Rejected by the memory measurements above; the
full-frame buffers dominated the browser runtime's linear memory.

## Consequences
The canvas integration tests cover the tile bounds, the final partial tile and
viewport changes; other Wasm runtimes can copy the sizing helper.

## References
- https://github.com/xila-project/platforms/pull/153.
- `drivers/wasm/src/devices/graphics/canvas_screen.rs`.
