# 0056. Limit the stack frame of each WT32 firmware function

- Status: Accepted
- Date: 2026-12-13
- Source: Recorded (https://github.com/xila-project/platforms/issues/428)
- Crates: `xila-firmware-espressif`
- Review trigger: an overflow of the main stack that this check does not report, or a board needs a different limit

## Context

The executor polls every task on the main stack. On 10 December 2026,
link-time optimization inlined the construction of the audio mixer into the
start future of the firmware. The frame of this future took 41,280 of the
51,168 bytes of the WT32-SC01 Plus main stack
(https://github.com/xila-project/platforms/issues/422). The build gave no
warning. The board did not boot.

A stack frame is the part of the stack that one function call allocates.

## Decision

The CI job of the default WT32-SC01 and WT32-SC01 Plus builds runs
`mise run ci:stack-frames BOARD`. The task runs `tools/ci/stack_frames.py` on
the linked ELF file of the build.

- The limit is a quarter of the main stack of the board. The script reads the
  stack size from the linker symbols `_stack_start` and `_stack_end`.
- The script covers every function, not only the functions of the boot path.
- The script reads the frame from the prologue in the disassembly. `entry`
  gives a frame of 32,760 bytes at most. For a larger frame, the compiler
  allocates a small one and then moves the stack pointer with `movsp`. The
  script follows this computation.
- A variable length array also uses `movsp`, sometimes before the first branch
  or call. Its size is known only at run time. When the script cannot follow a
  `movsp`, it checks the frame of `entry`, lists the function as
  `Dynamic frame, not checked` and does not fail.
- The script prints the number of symbols that do not start with `entry`, such
  as interrupt vectors and other assembly code. It does not check them.
- `tools/ci/stack_frames.toml` lists the known frames above the limit. Each
  entry names the boards, a part of the function name, the largest size, an
  issue and a reason.

On 13 December 2026 (Platforms 5aca6433), the results are:

| Board | Main stack (bytes) | Limit (bytes) | Frames above the limit |
|---|---:|---:|---|
| WT32-SC01 | 89,920 | 22,480 | none, the largest frame is 6,800 bytes |
| WT32-SC01 Plus | 58,032 | 14,508 | `speaker::new_system`, 20,624 bytes (core#1198) |

## Impact on the design priorities

The check adds no code and no static data to the firmware. It does not build
the firmware again. It takes a few seconds in the CI job. It protects the
stability of the boot.

## Alternatives that were rejected

- **Read only the immediate of `entry`.** It reports 32 bytes for a frame
  above 32,760 bytes, which is the size of the failure that the check must
  find.
- **Build again with `-Z emit-stack-sizes`.** It takes a second build in each
  job. It does not measure the ELF file that the board runs. The C code needs
  a separate option. The report of
  https://github.com/xila-project/platforms/issues/394 uses this method to
  follow call chains.
- **Follow the calls from the start function.** The executor polls tasks
  through function pointers, and many calls go through `dyn` traits. A
  disassembly does not resolve them, so large frames can escape the check.
- **A fixed limit for each board.** The main stack shrinks when static data
  grows. A fixed limit does not follow it.
- **The stack high-water log at boot.** It needs a board that boots.

## Consequences

- A change that adds static data lowers the limit.
- The check reads single frames. A chain of smaller frames can overflow the
  stack and pass the check.
- The check does not count an allocation whose size is known only at run time.
- A compiler could compute a large static frame in a way that the script does
  not follow. The function would then appear in the dynamic list and would not
  fail the check. Read this list after a toolchain update.
- The check covers the default build of each board, not the other features.
- The `Build / BOARD firmware` jobs are not part of the `required` job. A
  failure is visible on the pull request but does not block the merge.
- A function that runs on another stack can fail the check. Add an entry with
  this reason.

## References

- `tools/ci/stack_frames.py`, `tools/ci/stack_frames.toml`
- https://github.com/xila-project/platforms/issues/403
- https://github.com/xila-project/core/issues/1198
