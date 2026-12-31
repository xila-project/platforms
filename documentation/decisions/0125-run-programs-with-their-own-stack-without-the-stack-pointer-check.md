# 0125. Run programs with their own stack without the stack pointer check of the radio scheduler

- Status: Accepted
- Date: 2026-12-30
- Source: Recorded ([platforms#946](https://github.com/xila-project/platforms/issues/946))
- Crates: `xila-firmware-espressif`
- Review trigger: `esp-rtos` accepts a second stack range for a task, or a board stops with a damaged stack.

## Context

A native program and a Python script run in a coroutine: each has its own stack,
but it runs in the main task. In an image with Wi-Fi, `esp-rtos` 0.5.0 changes
between the main task and the tasks of the radio. At each change, it checks that
the stack pointer is in the stack of the task. The stack of a coroutine is not in
this range, so the scheduler stops the board with `Stack overflow detected`. A
native program on the WT32-SC01 Plus showed this on 30 December 2026. With the
option below, all native programs of that test passed. A script uses the same
type of stack.

## Decision

`tools/dev/build_espressif_image.sh` sets
`ESP_RTOS_CONFIG_STACK_POINTER_RANGE_CHECK=false` for a build with the internal
feature `stackful` of the firmware. The features `python`, `python-files`,
`python-full`, `native-linked` and `native-dev` enable it. The tool asks Cargo for
the features, so it also finds a default feature of the board. No other image
changes.

The build script of the firmware refuses `stackful` with `wifi` when this variable is not `false`.
A direct Cargo build thus fails, and does not make an image that stops at the
first program.

These checks stay on in these images:

- the watchpoint of `esp-rtos` at the end of the stack of each task
  (`hw-task-overflow-detection`);
- the stack limit of the interpreter of Python;
- the guard at the end of the stack of the coroutine, at each change to or from
  the coroutine.

## Impact on the design priorities

- RAM and flash memory: an image without these programs does not change.
- CPU time: one comparison less at each task switch, in an image with these
  programs.
- Security and stability: in an image with these programs, a stack pointer that
  jumps over the watchpoint of a task is no longer found. The watchpoint finds an
  overflow that writes to the end of the stack.
- Maintainability: one condition in the build tool and one in the build script.

## Alternatives that were rejected

- The option for all images. The images without these programs would lose the check
  without a reason.
- A second stack range in `esp-rtos`. This keeps the check and is the best
  result, but it needs a change in that project.
- A task of `esp-rtos` for each program. The executor of Xila has one task.

## Consequences

- The ESP32-S3 QEMU board no longer tests the check itself.
- The released image of the WT32-SC01 Plus has Python
  ([decision 0126](0126-put-python-in-the-images-of-the-wt32-sc01-plus.md)), so it
  runs without the check.
- Board test of Python, WT32-SC01 Plus with Wi-Fi, 31 December 2026: no panic and
  no restart. A script with a loop ran for 300 s with a ping (1,056 of 1,056
  answers), 38 SSH copies and 19 HTTP requests, all correct.
- An earlier board test covered the native loader on the same board. No board test
  covered the linked C programs and the other chips.
- platforms#946 stays open for the second stack range in `esp-rtos`, which gives
  the check back, and for a board test of the linked C programs.

## References

- `tools/dev/build_espressif_image.sh`
- `firmware/espressif/build.rs`
- [Applications decision 0112](https://github.com/xila-project/applications/blob/main/documentation/decisions/0112-run-python-scripts-for-administrators.md)
