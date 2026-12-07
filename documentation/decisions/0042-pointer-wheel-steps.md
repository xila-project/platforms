# 0042. Normalize mouse wheel input in the pointer drivers

- Status: Proposed
- Date: 2026-12-07
- Source: [platforms#306](https://github.com/xila-project/platforms/issues/306)
- Review trigger: Scroll speed differs noticeably between supported input devices.

## Context

The browser and native window can report wheel movement in lines or pixels.
Pixel events can arrive faster than Core reads the pointer queue.

## Decision

Accumulate vertical pixel movement. Queue one step per 42 pixels and retain
the remainder. This matches the distance Core scrolls for one step. Accumulate
fractional line movement separately. Treat each browser page unit as one step.

Queue each step at the current pointer position and button state. Drop excess
steps when the queue is full. A button transition can evict a queued wheel step.

Enable the `pointer_wheel` feature by default in both drivers. It enables Core's
wheel handling and the shared queue's wheel support.

## Impact

In an isolated WebAssembly build with Rust 1.97.0 and size optimization,
the 32-entry queue occupies 272 bytes with or without wheel support. The
wheel accumulator adds 16 bytes per input source. The WebAssembly code
section for queue reads, updates and wheel conversion grew by 453 bytes.

## References

- [0022. Pointer drivers queue events so short taps are not lost](0022-pointer-event-queue.md)
- [Core pointer wheel support](https://github.com/xila-project/core/pull/1026)
