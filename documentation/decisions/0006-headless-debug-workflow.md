# 0006. Native UI work goes through the headless Debug transport

- Status: Accepted
- Date: 2026-10-28
- Source: Recorded (AGENTS.md and https://github.com/xila-project/platforms/pull/35)
- Crates: `xila-drivers-native, xila-native-example`
- Review trigger: the Debug transport is needed on a non-Unix host or its request bounds change

## Context
The native graphical runtime must be inspectable on hosts without X11 or Wayland,
including CI machines, and the inspection must exercise the real graphics stack.

## Decision
To inspect or drive the native graphical UI, start `native_example` with
`--display-driver headless`. Then use the `xila-debug` command-line client
against the Debug transport. Headless mode starts that transport in the
background. The client takes the commands `diagnostics`, `resolution`,
`screenshot`, `ui-tree`, `wait-for`, `pointer`, `key` and `text`.
`--display-driver native` selects the windowed driver and remains the default
for interactive use. The control transport exists on Unix hosts only. Requests
are bounded: JSON headers 64 KiB, screenshot payloads 8 MiB, requests 16 KiB,
printable ASCII text 4096 bytes. `wait-for` observes text in a bounded snapshot
and reports timeout or truncation; it does not prove that the UI is idle.

## Impact on the design priorities
Security and stability: bounded requests and payloads limit what a client can
ask for. Maintainability: one documented workflow in AGENTS.md and
`examples/native/README.md` instead of ad-hoc source reading. RAM, flash memory,
CPU time: not measured.

## Alternatives that were rejected
Source inspection alone, or a mandatory X11 session on the development host.
Rejected because the headless path works on any Unix host and in CI, and it
drives the same graphics APIs that the drivers serve.

## Consequences
The workflow policy and the bounded CLI requests are covered by tests
(platforms#41, platforms#63). Do not claim hardware, browser or Docker
validation without running it on that target.

## References
- `AGENTS.md` and `examples/native/README.md` in this repository.
- https://github.com/xila-project/platforms/pull/35.
- https://github.com/xila-project/platforms/pull/41.
- https://github.com/xila-project/platforms/pull/63.
