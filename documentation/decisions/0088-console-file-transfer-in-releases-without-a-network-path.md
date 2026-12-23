# 0088. Enable the console file transfer in the releases that have no other package path

- Status: Accepted (extends 0061)
- Date: 2026-12-23
- Source: Recorded (https://github.com/xila-project/platforms/issues/617, https://github.com/xila-project/platforms/issues/637)
- Crates: `xila-firmware-espressif`, `xila-board-esp32-generic`, `xila-board-esp32-s3-generic`, `xila-board-esp32-c6-generic`, `xila-board-wt32-sc01`
- Review trigger: the first tagged Xila release, a generic image gets verified HTTPS or a microSD card, the ESP32-C3 image gets the package installer, or the flash budget of the ESP32 generic board is exceeded

## Context

The release images of the ESP32, ESP32-S3 and ESP32-C6 generic boards and of the WT32-SC01 contain the package installer. None of them can receive a package file: they build no verified HTTPS, and they mount no microSD card. The generic images install no application. Their users can therefore run no application that is not in the image.

Decision 0061 enables the console file transfer in the WT32-SC01 Plus release files only. It rejected the other boards because the website used the transfer on the Plus only. That reason does not apply to a user who has the `xila` command line.

## Decision

The release tasks `release:esp32-generic`, `release:esp32-s3-generic`, `release:esp32-c6-generic` and `release:wt32-sc01` build with `development_transfer`. Continuous integration builds and measures the same features. Every board crate keeps the feature off by default.

The ESP32-C3 generic release keeps the feature off. Its image has no WebAssembly engine and no package installer, so a transferred package cannot be installed.

A user installs a package without a network in this order:

1. Log in on the console and run `sudo transfer enable` one time.
2. On the computer, close the terminal program. Then copy the package and the public key of its publisher with `xila device push` to `/temporary`.
3. On the console, run `sudo package install /temporary/application.xpk --public-key /temporary/publisher.key`.

The access rule of the responder does not change (Core decisions 0347 and 0370).

## Who can use it

The responder starts only when root has created the marker file, and only from a logged-in console session. A session reads with the file system permissions of the account that logged in. It writes, removes and runs only when that account is root or a member of the `sudo` group. `sudo transfer serve` gives the session the rights of root. `xila device` types `transfer serve` without `sudo`.

A person with the cable and no account password cannot use it. On a new file system, however, the first person at the console creates the first account, which is a member of the `sudo` group. A person with the cable can also write other firmware, because no board verifies its firmware at boot (platforms#350).

A program on the computer that holds the serial port can use a console session that a user left logged in. This includes a web page that the user allowed to open the port.

## Impact on the design priorities

- Flash memory: the images grow by the values in the table below. All stay in their slot and their budget. The ESP32 generic image keeps the smallest margin.
- RAM: see the table. A session also uses heap while it runs. It is not measured on a board.
- CPU time: none while no session runs.
- Security and stability: four more release images can receive files and start programs over the console, behind the login, the `sudo` group and the marker file. The public key of `package install --public-key` comes from the user. It replaces the repository trust chain for that file.
- Maintainability: one argument in each release task.

## Measured

`release-embedded`, 2026-12-23, Platforms 4050d7e8, with the default features of each board.

| Board | Image off (bytes) | Image on (bytes) | Change | Image budget | Static RAM off | Static RAM on | Change | Static RAM budget |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| ESP32 generic | 1,242,704 | 1,302,464 | +59,760 | 1,310,720 | 107,152 | 107,152 | 0 | 114,688 |
| ESP32-S3 generic | 1,828,192 | 1,883,024 | +54,832 | 1,900,544 | 278,188 | 278,428 | +240 | 282,336 |
| ESP32-C6 generic | 1,640,816 | 1,679,264 | +38,448 | 1,703,936 | 288,736 | 288,944 | +208 | 294,912 |
| WT32-SC01 | 2,100,640 | 2,165,664 | +65,024 | 2,949,120 | 108,816 | 108,812 | -4 | 114,688 |

The static RAM of the ESP32-S3 includes 44,768 bytes of code in the internal RAM that instructions and data share (decision 0041).

With the feature, each image uses this part of its firmware slot: ESP32 62.1 % of 2,097,152 bytes, ESP32-S3 59.9 % of 3,145,728 bytes, ESP32-C6 64.1 % of 2,621,440 bytes and WT32-SC01 66.1 % of 3,276,800 bytes. The main stack of the WT32-SC01 is 87,792 bytes.

## Alternatives that were rejected

- Keep the feature off (option 2 of platforms#617 and platforms#637). A user then has to build the firmware to install a package.
- Build verified HTTPS instead. Only the WT32-SC01 Plus builds it, and it needs signed trust anchors. On that board the client costs 895,728 bytes of flash (decision 0079).
- Publish a second release file with the feature: rejected, as in decision 0061.
- Enable the feature by default in the board crates: rejected, as in decision 0061. A local build would get the responder without a request.

## Consequences

- A change of the transfer code counts against the budgets of these boards in every pull request.
- `release:wt32-sc01` is also the task of the workspace release bundle. The WT32-SC01 files of a Xila release therefore contain the feature until the decision changes, as the WT32-SC01 Plus files do.
- Core decision 0347 keeps the responder out of release images, so this record, 0061 and 0347 disagree for release files. Before the first tagged release, decide again: https://github.com/xila-project/core/issues/1248.
- The website pages that say that these images cannot receive a package need an update after the release.

## References

- `mise.ci.toml`, `.github/workflows/ci.yml`, `examples/boards/README.md`.
- [0061. Enable the console file transfer in the WT32-SC01 Plus release files](0061-console-file-transfer-in-plus-images.md)
- [0080. One generic headless image for each Espressif development board family](0080-generic-images-for-development-boards.md)
- https://github.com/xila-project/core/blob/main/documentation/decisions/0347-transfer-files-over-the-console.md
