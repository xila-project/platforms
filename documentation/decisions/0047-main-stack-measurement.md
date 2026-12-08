# 0047. Measure the main stack at run time and report stack frames at build time

- Status: Accepted
- Date: 2026-12-08
- Source: Recorded (https://github.com/xila-project/platforms/issues/394)
- Crates: `xila-nano-33-ble-example, xila-drivers-shared, xila-drivers-espressif, xila-firmware-espressif, xila-board-wt32-sc01, xila-board-wt32-sc01-plus`
- Review trigger: the main stacks have their sizes from a measurement, the pinned Rust version makes `-Z emit-stack-sizes` stable, or a board overflows a stack that the report did not warn about

## Context

Each board reserves a fixed main stack. The executor polls every task on it.
Interrupt handlers use it too. No reservation comes from a measurement. The
Espressif firmware printed a high-water mark once, with the first shell output.
The Nano 33 BLE firmware did not measure its stack. A change could add a large
frame without a sign in continuous integration.

## Decision

**Run time.** The firmware fills the unused main stack with the word
`0xa5c39e71` at start-up. It logs
`Xila: main stack high-water N of M bytes (estimate)` before each console
shell starts. The maintainer ends a console shell with `exit` to read the mark
of the session so far. The Espressif firmware prints the line ahead of the
next shell output, past the log filter of an interactive console.

On the Nano 33 BLE, the stack starts at `_heap_end`. The `_stack_end` symbol of
`cortex-m-rt` is the end of the static data, which is the start of the heap.
The Cargo feature `main-stack-report` of the board crate gates the measurement.
It is a default feature until the stack has its size. The Espressif firmware
keeps its measurement without a Cargo feature.

**Build time.** `mise run stack-report:BOARD` builds the Nano 33 BLE and the two
WT32 firmware images a second time, in `target/stack-build`:

- Rust uses `-Z emit-stack-sizes`. The Nano 33 BLE build uses the pinned stable
  compiler with `RUSTC_BOOTSTRAP=1`. The WT32 builds use the Espressif
  toolchain of the firmware, which accepts the flag.
- C code uses `-fstack-usage`.
- `tools/ci/stack_report.py` follows the direct calls in the disassembly of the
  ELF file.

The report lists the largest frames and the deepest static call chains. A CI job
for each board writes it to the job summary, uploads a JSON and a Markdown file,
and shows the change against the last run on the base branch. The report has no
threshold and the job is not in the `required` gate.

The report is not a safe maximum. A chain does not follow function pointers or
`dyn` traits, so it does not cross the executor poll or a callback from C into
Rust. It counts a recursion once. It does not add interrupt frames. It ignores a
frame that the build gives no size for. On Xtensa, most calls load the target
into a register. The script follows that value until an instruction overwrites
the register. It reads the instructions in address order, not along the control
flow, so it can miss or misattribute a call.

## Impact on the design priorities

RAM: no new static data on any board. Flash memory, measured on 2026-12-08 on
Platforms d96637b with and without this change: the image grows by 352 bytes on
the Nano 33 BLE, 144 bytes on the WT32-SC01 and 48 bytes on the WT32-SC01 Plus.
CPU time: one fill of the stack at start-up, and one scan of the unused part
before each console shell starts. The Espressif firmware masks interrupts during
the scan. The time of the scan is not measured. Security and stability: no
change to a stack reservation or to a guard. Maintainability: the paint and the
scan are one module of `xila-drivers-shared`. The report is one script.

## Alternatives that were rejected

- A value in the task metrics that Activity reads. Rejected: it changes Core and
  Applications, and the Nano 33 BLE has no Activity.
- A device node that returns the mark. Rejected: it adds a node to the in-memory
  file system of every board, for a value that is read in board sessions only.
- A task that logs the mark at intervals. Rejected: it costs RAM and CPU time.
- The pinned nightly compiler for the report. Rejected: another compiler version
  gives other frames than the firmware has.
- `cargo call-stack`. Rejected: its README names 2023-11-13 as the last tested
  nightly, which cannot build a Rust 1.97 workspace.
- A second build inside each board job. Rejected: those jobs have a 25 or 30
  minute limit.

## Consequences

The report build is not byte-identical to the firmware (2026-12-08). On the Nano
33 BLE, its `.text` section was 32 bytes smaller, and 1 of 1942 functions had
another stack prologue. On the WT32-SC01 Plus, `.text` had the same size and
`.rodata` was 16 bytes larger. The cause is not established.

The first report found a 43,456-byte frame in the startup task of the
WT32-SC01 Plus, on a 44,232-byte main stack
(https://github.com/xila-project/platforms/issues/403).

The ESP32-P4 and ESP32-C6 compilers also accept `-Z emit-stack-sizes`, but the
script reads Arm and Xtensa disassembly only. Those boards have no report.

## References

- https://github.com/xila-project/platforms/issues/394.
- `drivers/shared/src/stack.rs`, `tools/ci/stack_report.py`,
  `tools/dev/build_espressif_image.sh`, `mise.toml`.
- [Decision 0041](0041-board-size-budgets.md).
