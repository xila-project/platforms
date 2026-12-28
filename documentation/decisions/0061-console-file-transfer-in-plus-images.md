# 0061. Enable the console file transfer in the WT32-SC01 Plus release files

- Status: Accepted
- Date: 2026-12-14
- Source: Recorded (https://github.com/xila-project/tools/issues/30)
- Crates: `xila-firmware-espressif`, `xila-board-wt32-sc01-plus`
- Review trigger: the first tagged Xila release, the classic WT32-SC01 enables Wi-Fi by default, the `xila device` commands ship, or the static RAM budget of the Plus is exceeded

## Context

The website installs a package on a connected board over Web Serial (https://github.com/xila-project/website/issues/218). It needs the `transfer` executable on the board. Core decision 0347, which decision 0370 updates, keeps the responder out of release images with two gates: the Cargo feature `console_management`, which is off by default, and a marker file that only root creates.

The board verifies an archive with the signed registry files, which it fetches over the network.

Measured on 2026-12-14, `release-embedded` profile, Platforms 7c850ba8 with Core 26d145c and Applications 521f634:

| Board | Feature | Image (bytes) | Static RAM (bytes) |
| --- | --- | ---: | ---: |
| WT32-SC01 Plus | off | 2,734,240 | 236,684 |
| WT32-SC01 Plus | on | 2,792,480 (+58,240) | 236,908 (+224) |
| WT32-SC01 | off | 2,032,528 | 106,728 |
| WT32-SC01 | on | 2,090,384 (+57,856) | 106,724 (-4) |
| Nano 33 BLE | off | 355,720 | 2,140 |
| Nano 33 BLE | on | 394,168 (+38,448) | 2,140 |

With the feature off, static RAM, `.data` and `.bss` of the two WT32 boards are identical to the continuous integration build of `main` (run 49339430895), and neither image is larger. The Nano 33 BLE values with the feature off come from the continuous integration build of `main` (run 49348089713).

The budgets of the Plus are 3,604,480 bytes of flash and 241,664 bytes of static RAM.

## Decision

The task `release:wt32-sc01-plus` builds with `console_management`. The website offers these release files as development images. Every board crate keeps the feature off by default.

The release files of the WT32-SC01 and the Nano 33 BLE keep the feature off. Their default images cannot complete an installation from the website: the WT32-SC01 image has no Wi-Fi and the Nano 33 BLE has no package installer.

## Impact on the design priorities

- Flash memory: 58,240 bytes on the Plus, which leaves 812,000 bytes of its budget.
- RAM: 224 bytes of static RAM on the Plus, which leaves 4,756 bytes of its budget. A session also uses heap while it runs. It is not measured on a board.
- CPU time: none while no session runs.
- Security and stability: a released image can now receive files over the console. A session needs the login of the shell, root or a `sudo` group member, and the marker file that root creates. A fresh image has no marker. The serial port needs physical access or a page that the visitor allows to open the port. A session acts as root: it can write and read any file, password hashes included, and run any program with any arguments. This includes `package install --allow-untrusted` and a replacement of the trust files, so a session can skip the package signature chain.
- Maintainability: one task argument.

## Alternatives that were rejected

- Enable the feature by default in the board crate: rejected. Every local build would get the responder.
- Enable it on every published board: rejected. It costs 57,856 bytes of flash on the WT32-SC01 and 38,448 bytes on the Nano 33 BLE without a use in the website.
- A second set of Plus release files with the feature: rejected. It doubles the files that the website offers.

## Consequences

- Applications renamed the Cargo feature on 2026-12-28, with version 5 of the console protocol (Core decision 0469). The name was `development_transfer` before.
- A change of `console_management` code counts against the Plus budgets in every pull request, because continuous integration builds `release:wt32-sc01-plus`.
- The release files of the Plus are development pre-releases today. Core decision 0347 keeps the responder out of release images, so this record and 0347 disagree for release files. Before the first tagged release, decide again if the release files of that version keep the feature: https://github.com/xila-project/core/issues/1248.

## References

- `mise.ci.toml`, `examples/boards/wt32-sc01-plus/Cargo.toml`.
- https://github.com/xila-project/tools/issues/30.
- https://github.com/xila-project/website/issues/218.
- https://github.com/xila-project/core/issues/1248.
