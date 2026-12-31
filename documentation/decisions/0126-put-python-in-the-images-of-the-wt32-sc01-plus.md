# 0126. Put Python in the images of the WT32-SC01 Plus

- Status: Accepted
- Date: 2026-12-31
- Source: Recorded ([applications#534](https://github.com/xila-project/applications/issues/534))
- Crates: `xila-board-wt32-sc01-plus`
- Review trigger: an image of the Plus that does not fit its flash budget, or a fault of MicroPython that a script can use to get more rights than its account

## Context

The features `python` and `python-full` were off by default, so a person had to build
the firmware to run a script or to install a Python package. The board test of
[decision 0125](0125-run-programs-with-their-own-stack-without-the-stack-pointer-check.md)
passed with `python-full`.

Measured on 2026-12-31, image of the development release, Core 32e1ecdc,
Applications e15474df:

| Python | Image (bytes) | Static RAM (bytes) |
|---|---:|---:|
| off | 3,570,784 | 283,600 |
| `python` | 3,706,672 (+135,888) | 284,128 (+528) |
| `python-full` | 3,740,560 (+169,776) | 284,128 (+528) |

## Decision

The board crate of the WT32-SC01 Plus enables `python-full` by default. The other
boards do not change. A build with `--no-default-features` has no Python, unless it
names the feature.

## Impact on the design priorities

- Flash memory: 169,776 bytes. The budget stays at 3,809,280 bytes, and 68,720 bytes
  of it are free.
- RAM: 528 bytes of static RAM. A script uses 12 KiB of internal SRAM and 128 KiB of
  external RAM while it runs, and one script runs at a time.
- CPU time: none while no script runs.
- Security and stability: only root and the group `sudo` can run their own scripts.
  Each account can start the program of an installed Python package. The image runs
  without the stack pointer check of the radio scheduler (decision 0125).
- Maintainability: one line in the board crate.

## Alternatives that were rejected

- `python` without `float`, large integers and the modules such as `json` and `math`.
  It saves 33,888 bytes, but a script that needs one of them then stops with an error.
- Enable the feature only in the release task. The checks of the machine code and of
  the stack frames use the default features, so they would need the name of the
  feature too.

## Consequences

- A larger MicroPython counts against the flash budget of the Plus.
- An update of the firmware gives Python to a board that did not have it.
