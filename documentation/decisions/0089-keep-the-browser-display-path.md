# 0089. Keep the browser display path after a measurement

- Status: Proposed
- Date: 2026-12-23
- Source: Recorded in [platforms#13](https://github.com/xila-project/platforms/issues/13)
- Crates: `xila-wasm-example`, `xila-drivers-wasm`
- Review trigger: a scenario of `measure_graphics.mjs` records a long task, or the conversion, `ImageData` and `putImageData` together use more than 10% of the elapsed time.

## Context

LVGL draws each changed area into a buffer of 64 rows. The screen driver swaps
the red and blue channels, makes an `ImageData` and calls `putImageData`. Six
issues proposed another path, without a measurement: an RGBA buffer
(platforms#14), fewer `ImageData` objects (platforms#15), a `desynchronized`
canvas (platforms#16), one upload for each browser frame (platforms#17), WebGL2
(platforms#18) and a worker (platforms#19). platforms#23 asked for the best
buffer size.

`examples/wasm/tests/measure_graphics.mjs` measured the release page on
2026-12-23, in headless Chromium 161 on a desktop computer that also ran other
work. Each value is the median of three runs. The most expensive scenario
scrolls a list in Activity for six seconds.

| Main thread time, in milliseconds | 1280x720 | 1280x720, processor 4 times slower | 390x844 |
|---|---|---|---|
| Channel conversion | 49 | 97 | 7 |
| `ImageData` constructor | 8 | 14 | 4 |
| `putImageData` | 53 | 96 | 9 |
| Other WebAssembly code, LVGL included | 329 | 658 | 172 |
| JavaScript, `putImageData` included | 122 | 191 | 102 |
| Browser | 295 | 567 | 272 |
| Tasks longer than 50 ms | 0 | 0 | 0 |

The idle desk sends nothing to the canvas.

A second series compared buffer sizes in the same scenario at 1280x720.

| Buffer | WebAssembly memory | Uploads for each frame | `putImageData` | Conversion |
|---|---|---|---|---|
| 64 rows | 2.5 MiB | 10.4 | 68 ms | 61 ms |
| 64 rows, two buffers | 2.8 MiB | 10.4 | 68 ms | 64 ms |
| 180 rows | 3.6 MiB | 4.0 | 86 ms | 81 ms |
| 360 rows | 5.4 MiB | 2.2 | 84 ms | 88 ms |
| 720 rows | 8.9 MiB | 1.3 | 75 ms | 81 ms |

## Decision

Keep Canvas 2D, the channel conversion, one `ImageData` for each upload and one
buffer of 64 rows, all on the main thread. The conversion, the constructor and
`putImageData` together use less than 2% of the elapsed time, and less than 4%
on the slower processor. They are about one seventh of the busy time of the main
thread, which is idle for 75% of the scenario or more.

## Impact on the design priorities

RAM: the smallest buffer of the comparison stays. Processor time: the
alternatives can save at most the small part above. Maintainability: one display
path.

## Alternatives that were rejected

- An RGBA buffer. It saves the conversion only, less than 2% of the elapsed
  time on the slower processor.
- Fewer `ImageData` objects. The constructor receives a view of the memory, not
  a copy, and uses less than 0.3% of the elapsed time.
- One upload for each frame. A buffer of 720 rows has almost this effect, and
  `putImageData` does not become faster.
- WebGL2. It needs a second display path for the same small part.
- A worker. No task is long enough to delay an input event.

## Consequences

The `desynchronized` option stays open in platforms#16. In headless Chromium
the median time from a press to the next upload was 100 ms with it and 117 ms
without it. A headless browser cannot show tearing, so a person must look at a
real screen first.

The measurement does not cover Firefox, Safari, a real telephone, a guest
application, a terminal or a disk save during a scenario. It did not compare the
`DIRECT` and `FULL` render modes of LVGL.

## References

- `examples/wasm/tests/measure_graphics.mjs`.
- [Decision 0024](0024-browser-draw-tile.md), the buffer of 64 rows.
