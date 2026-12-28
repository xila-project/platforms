# 0041. CI reports and limits the flash and static RAM use of board images

- Status: Accepted
- Date: 2026-12-06
- Source: Recorded (https://github.com/xila-project/platforms/issues/321)
- Crates: `xila-nano-33-ble-example, xila-board-wt32-sc01, xila-board-wt32-sc01-plus, xila-board-esp32-p4-function-ev-board`
- Review trigger: a budget blocks a change that the maintainer accepts, or a board gets a heap or stack measurement

## Context

The Core size probe (core#1061) measures the Core facade. It does not include
board drivers, linker layouts, the application composition or the seeded
image. Platforms had no repeatable measurement of the images that boards run.
Reviewers measured them by hand (platforms#238, platforms#252).

## Decision

The CI job of each board that has a release or flash image runs
`mise run ci:size-report BOARD` after the build. The task runs
`tools/ci/size_report.py`. The job reuses the ELF and the application image of
the build. It does not build the firmware again.

The report has one table for each board. It lists the application image size
against its partition, `.text`, `.rodata`, `.data`, `.bss`, the code in data
RAM, and static RAM against the RAM of the board. It writes the table to the
job summary and a JSON file with the same numbers to `target/size-report/`. The
JSON file has a `version` field, so that profiling tools can read it.

Since 2026-12-25 the JSON file also has a symbol summary, because no job uploads
a firmware ELF (core#1275 needs the number of copies of one function):

- `largest_symbols`: the name, section and size of the 200 largest symbols.
- `repeated_generic_functions`: each generic Rust function with more than one
  copy, with the number of copies and their total bytes, the largest total
  first. The name has no generic arguments. Two names with the same address are
  one copy. The copies of an implementation for each type `T` or `&T` have
  different names, so the summary does not group them.
- `repeated_generic_function_count`: the number of these functions. The list
  is shorter when the file would exceed 100 KB.

The summary needs `c++filt` of GNU Binutils to read the Rust names. Without it,
the file has no summary and the budgets still apply.

Static RAM is `.data` + `.bss` + the code that takes data RAM. On the RISC-V
boards this code is `.trap` and `.rwtext*` (platforms#472). On the ESP32-S3 it
is `.vectors` and `.rwtext*`: the instruction RAM and the data RAM are the same
memory, and the linker script reserves `.rwdata_dummy` in the data RAM for this
code (added on 2026-12-22, core#1353). The ESP32 has a separate instruction
RAM, so its `.rwtext*` stays in the `.text` row.

Each push to `main` uploads the JSON file as the `size-report-BOARD` artifact.
Other runs download the file of the latest run on the base branch with
`mise run ci:size-base` and print the change against it. When no base report
exists, the table has no change column values. A missing base report never
fails a job.

The job fails when the image or the static RAM exceeds its budget. It also
fails when it cannot measure the firmware: since 2026-12-28, an ELF without
static data, or an ESP32-S3 ELF without RAM code, is an error. The budgets are
in `tools/ci/size_budgets.toml`. Each number has a reason in the same file. A
budget must not exceed its partition or its RAM. The tests check that rule
against the committed layouts.

Raise a budget in the pull request that needs the space. Change the number and
its reason, and explain the need in the pull request description.

## Impact on the design priorities

RAM: a static RAM budget for each board stops silent growth of `.data` and
`.bss`, which the heap pays for. Each budget is the measured value rounded up
to 4 KiB, plus 4 KiB of growth (Nano 33 BLE: 4 KiB in total). Flash memory:
the image budget is the partition for the Nano 33 BLE and two thirds of the
partition for the ESP32-P4 board (decision 0023). The first measurement on
2026-12-06 showed that the WT32-SC01 (78.4% of its partition) and the
WT32-SC01 Plus (92.2%) already exceed the 50% headroom of decision 0023. Their
budgets were the measured value rounded up to the next 64 KiB. Since
2026-12-28, the image budget of the WT32-SC01 Plus is the measured value
rounded up to the next 4 KiB, plus 4 KiB of growth, as for the static RAM. CPU
time: none. Security and stability: a build that exceeds a budget fails before
it reaches a board. Maintainability: one script, one budget file, no extra
firmware build.

## Alternatives that were rejected

- Keep the measurements manual. Rejected: regressions reach `main` unseen.
- Store the base numbers in the repository. Rejected: every dependency update
  changes them, so each pull request would need a baseline commit. The report
  reads the base from the latest run on `main` instead.
- Measure board images in Core CI. Rejected: it couples Core to board drivers
  and linker files (core#1061).
- Parse the output of `llvm-size`. Rejected: the Xtensa toolchain does not
  provide it. The script reads the ELF section headers directly.

## Consequences

The Nano 33 BLE job is in the required gate, so a budget failure there blocks
a merge. The Espressif board jobs are advisory. The jobs need the
`actions: read` permission to download the base report. Heap and stack
high-water marks are not measured. The USB human interface and QEMU builds
are not reported. Add a board by adding an entry to the budget file and
`size-report: true` to its CI matrix row.

## References

- https://github.com/xila-project/platforms/issues/321.
- https://github.com/xila-project/core/issues/1061.
- `tools/ci/size_report.py`, `tools/ci/size_budgets.toml`.
