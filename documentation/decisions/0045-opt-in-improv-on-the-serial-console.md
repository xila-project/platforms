# 0045. Require opt-in for Improv on the serial console

- Status: Accepted
- Date: 2026-12-07
- Source: Recorded (https://github.com/xila-project/platforms/issues/342)
- Crates: `xila-drivers-shared`, `xila-drivers-espressif`, `xila-firmware-espressif`, `xila-board-wt32-sc01-plus`
- Review trigger: A second platform needs Improv serial provisioning.

## Context

An Improv client sends Wi-Fi credentials over the serial console.
The Espressif station controller already saves a profile after a successful
connection. One serial reader must handle both console input and Improv.

## Decision

Use an opt-in `improv` Cargo feature. On a firmware built with this feature,
enable the service at startup only if a root-owned regular file with
owner-only permissions exists at `/configuration/system/improv-serial`.

Filter frames before the terminal edits or echoes received bytes. Run
the responder on the existing console task. Use the existing Wi-Fi
controller to scan, connect and save profiles.

## Impact on the design priorities

The parser bounds the credential buffer and clears it after a frame.
The responder uses the console task's stack. Builds without the feature
exclude the protocol code and buffers. When the firmware includes the
feature but the startup switch is off, the console does not parse frames.

## Alternatives that were rejected

A second serial reader would compete with the shell for input and need
a separate task stack. Adding Improv to Core would put a serial protocol
in the network subsystem.

## Consequences

The service accepts credentials without an account login when the switch
is on. Create the switch only for provisioning. Remove it and restart
the board to turn the service off.
