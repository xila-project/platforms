# 0044. Normalize mouse wheel input in the pointer drivers

- Status: Proposed
- Date: 2026-12-07
- Source: Recorded in [platforms#306](https://github.com/xila-project/platforms/issues/306)
- Crates: `xila-drivers-shared`, `xila-drivers-native`, `xila-drivers-wasm`
- Review trigger: Scroll speed differs noticeably between supported input devices.

## Context

The browser and native window can report wheel movement in lines or pixels.
Some browser events encode a single notch as several lines or more pixels than
Core scrolls for one step. Wheel events can arrive faster than Core reads the
pointer queue.

## Decision

Use 42 pixels per step to match Core's default scroll distance. Accumulate
fractional line or page movement in a separate remainder. Discard the remainder
for that unit when the direction reverses.

Limit browser events to one step by clamping each delta to 42 pixels or one
line or page in either direction. Smaller movements accumulate across events.
Leave wheel events with the Control modifier to the browser for zoom.

Queue each step at the current pointer position and button state. Drop excess
steps when the queue is full. A button transition can evict a queued wheel step.

Enable the `pointer_wheel` feature by default in both drivers. It enables Core's
wheel handling and the shared queue's wheel support.

## Impact on the design priorities

The initial isolated WebAssembly measurement used Rust 1.97.0 and optimized for
size. The 32-entry queue occupies 272 bytes with or without wheel support. The
wheel accumulator adds 16 bytes per input source. Wheel support added 453 bytes
to the code section for queue reads, updates and wheel conversion in that
initial build, before the browser limit and direction reset. A separate
measurement with the same target, toolchain and size optimization found that
the direction reset adds 64 bytes of WebAssembly code to the two accumulator
operations. The accumulator still occupies 16 bytes.

## Alternatives that were rejected

Use the full delta from each browser event. One notch can produce several
steps, depending on the browser and its settings.

Emit one step for every browser event with a nonzero delta. A trackpad can send
many small events that together move less than one step.

## Consequences

The browser discards movement above one step per event. Fast scroll gestures
can therefore cover less distance than the original event deltas represent.
The native window can still report several steps from one event.

## References

- [0022. Pointer drivers queue events so short taps are not lost](0022-pointer-event-queue.md)
- [Core pointer wheel support](https://github.com/xila-project/core/pull/1026)
