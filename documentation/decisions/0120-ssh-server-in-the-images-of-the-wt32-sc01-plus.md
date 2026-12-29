# 0120. Put the SSH server in the images of the WT32-SC01 Plus

- Status: Accepted
- Date: 2026-12-29
- Source: Recorded (https://github.com/xila-project/applications/issues/535)
- Crates: `xila-board-wt32-sc01-plus`, `xila-firmware-espressif`
- Review trigger: a fault of the SSH library, the first tagged Xila release, or an image of the Plus that does not fit its firmware slot

## Context

The Plus has Wi-Fi, but it had no shell without a cable. Applications has an SSH
server ([Applications decision 0103](https://github.com/xila-project/applications/blob/main/documentation/decisions/0103-offer-remote-access-with-an-ssh-server.md)).
The server is off until an administrator enables it, and passwords are off
separately.

Measured on 2026-12-29, image of the development release, Core e2d8f8e6,
Applications 8a0b77f7, both images with 32 network neighbors:

| Server | Image (bytes) | Static RAM (bytes) |
|---|---:|---:|
| off | 3,635,616 | 283,584 |
| on | 3,803,024 (+167,408) | 283,720 (+136) |

The firmware slot has 5,767,168 bytes.

## Decision

The board crate of the WT32-SC01 Plus enables `secure-shell-server` by default.
The hybrid key exchange stays off, because one sign-in then needs about 32 KB of
the main stack of 58,024 bytes.

The other boards keep the feature off.

## Impact on the design priorities

- Flash memory: 167,408 bytes. 1,964,144 bytes of the slot stay free. The budget
  rises from 3,645,440 to 3,809,280 bytes.
- RAM: 136 bytes of static RAM, and 0.8 KB of heap while the server is off. When
  it is on, it uses 5.2 KB more, and a session at most 16 KB more until its shell
  is open. The heap values are from a 32-bit build of the native example.
- CPU time: none while the server is off.
- Security and stability: the image has the code of the server, but it opens no
  port before an administrator enables it. After that, a fault of the SSH library
  can stop the device from the network.
- Maintainability: one line in the board crate.

## Alternatives that were rejected

- Enable the feature only in the release task, as decision 0061 does for
  `console_management`. The checks of the machine code and of the stack frames
  use the default features, so they would need the name of the feature too.
- Keep the feature off. A person then must build the firmware to use SSH.

## Consequences

- A change of the server code counts against the flash budget of the Plus.
- A board that receives an update of the firmware keeps the server off, because
  the setting is a file in the storage.
