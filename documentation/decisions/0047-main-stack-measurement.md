# 0047. Measure the main stack high-water mark at run time

- Status: Accepted
- Date: 2026-12-08
- Source: Recorded (https://github.com/xila-project/platforms/issues/394)
- Crates: `xila-nano-33-ble-example`, `xila-drivers-shared`, `xila-drivers-espressif`, `xila-firmware-espressif`
- Review trigger: the main stacks have their sizes from a measurement

## Context

Each board reserves a fixed main stack. The executor polls every task on it.
Interrupt handlers use it too. No reservation comes from a measurement. The
Espressif firmware printed a high-water mark once, with the first shell output,
before any application ran. The Nano 33 BLE firmware did not measure its stack.

## Decision

The firmware fills the unused main stack with the word `0xa5c39e71` at
start-up. It logs `Xila: main stack high-water N of M bytes (estimate)` before
each console shell starts. To read the mark of the session so far, end the
console shell with `exit`. The Espressif firmware prints the line ahead of the
next shell output, past the log filter of an interactive console.

On the Nano 33 BLE, the stack starts at `_heap_end`. The `_stack_end` symbol of
`cortex-m-rt` is the end of the static data, which is the start of the heap.
The Cargo feature `main-stack-report` of the board crate gates the measurement.
It is a default feature until the stack has its size. The Espressif firmware
keeps its measurement without a Cargo feature.

## Impact on the design priorities

RAM: no new static data. Flash memory: a small increase on each board, see the
size report of the pull request. CPU time: one fill of the stack at start-up,
and one scan of the unused part before each console shell starts. The Espressif
firmware masks interrupts during the scan. The time of the scan is not
measured. Security and stability: no change to a stack reservation or to a
guard. Maintainability: the fill and the scan are one module of
`xila-drivers-shared`.

## Alternatives that were rejected

- A value in the task metrics that Activity reads. Rejected: it changes Core and
  Applications, and the Nano 33 BLE has no Activity.
- A device node that returns the mark. Rejected: it adds a node to the in-memory
  file system of every board, for a value that is read in board sessions only.
- A task that logs the mark at intervals. Rejected: it costs RAM and CPU time.
- A report of stack frames and static call chains at build time, from a second
  build with `-Z emit-stack-sizes`. Not added: it is a second build and a script
  to maintain, and its result is only a lower bound. Continuous integration
  already fails on a large frame of a WT32 firmware image
  ([decision 0056](0056-boot-stack-frame-limit.md)).

## References

- https://github.com/xila-project/platforms/issues/394.
- `drivers/shared/src/stack.rs`.
