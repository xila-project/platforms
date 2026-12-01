# 0030. Boot directly into one startup application

- Status: Accepted
- Date: 2026-11-24
- Source: Recorded (https://github.com/xila-project/platforms/pull/193)
- Crates: `xila-startup-application, xila-firmware-espressif, xila-native-example, xila-wasm-example`
- Review trigger: the restart backoff or the root-only write rule changes (issue #202 follow-ups)

## Context
Most Xila devices are one application (a clock, a thermostat, a dashboard). Such
a device should boot into that application without the graphical shell and its
login.

## Decision
When the file system holds `/configuration/system/startup.json`, three runtimes
start that application. They are the Espressif firmware, the native runtime and
the browser runtime. They start it instead of the graphical session
(platforms#193). It is a runtime setting, not a separate firmware build: any
installed application can be the startup application. The file names a shortcut
or a command with arguments. It also names the user the application runs as.
Only root may write the file, because it chooses the account without a
password. When the application ends, it starts again. After a run of 10 seconds
or more it starts at once. Otherwise it starts after 1, 2, 4 seconds and so on,
up to a minute. A failing application therefore does not keep the processor
busy. Invalid files, unknown shortcuts or users, and missing programs are
logged. The graphical session then starts instead, so the device stays
usable (platforms#193, platforms#227).

## Impact on the design priorities
RAM, flash memory, CPU time: the backoff keeps a crashing application from
busy-looping. Security: only root may write the file; the user must exist and
may run the program. Stability: the device always falls back to a usable
session. Maintainability: one shared crate (`firmware/startup_application`)
serves all three runtimes. Not measured.

## Alternatives that were rejected
A separate firmware build per appliance. Rejected: it multiplies builds for the
same hardware and cannot follow an installed application.

## Consequences
A window without the desk fills the whole screen; boards without a graphical
session still launch the application on the null terminal.

The Clock profile seeds a dedicated `clock` user and group. Its account has no
usable password and is outside the administrator group. Clock uses the usual
private application directories in that user's home and reads time through the
WebAssembly runtime. Clock cannot write the startup configuration or the power
device.

## References
- https://github.com/xila-project/platforms/pull/193.
- https://github.com/xila-project/platforms/pull/227.
- `firmware/startup_application/README.md`.

## Update for package format 3

A startup configuration identifies a bundle shortcut as `<package-id>/<name>`.
The Clock profile selects `dev.xila.clock/main`. An unqualified name identifies a
native shortcut in shared configuration. This permits a device to select
one of several shortcuts in the same installed bundle.
