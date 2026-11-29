# 0002. Native networking: smoltcp over a TUN/TAP interface, opt-in

- Status: Accepted
- Date: 2026-01-25
- Source: Recorded (https://github.com/xila-project/core/pull/154)
- Crates: `xila-drivers-std, xila-native-example`
- Review trigger: issue #34 lands an unprivileged backend or the TAP sudo setup blocks a workflow

## Context
The native runtime needs network access for development and demos. A first
version used embassy-net.

## Decision
The native runtime uses the smoltcp stack over a TUN/TAP interface (core#154,
2026-01-25, replaced embassy-net with smoltcp and added TUN/TAP support).
`drivers/std/src/tuntap/` creates the interface with `ip tuntap add` and sets up
NAT with iptables, so it needs sudo on the host. The native example takes
`--network` or `--no-network`. Issue #34 keeps the TAP mode opt-in and asks for a
separate unprivileged solution instead of weakening its semantics. Issue #52
found that a Docker host with a DROP FORWARD policy drops the forwarded traffic.

## Impact on the design priorities
Security and stability: the runtime asks for privileged host network
reconfiguration, so it stays opt-in and out of the container defaults. RAM,
flash memory, CPU time: not measured.

## Alternatives that were rejected
embassy-net. Rejected in core#154 for smoltcp plus TUN/TAP. Weakening the TAP
semantics to avoid sudo. Rejected in issue #34; an unprivileged backend is a
separate goal.

## Consequences
Native networking needs a prepared host interface; CI and the container smoke
tests run with networking disabled.

## References
- https://github.com/xila-project/core/pull/154.
- https://github.com/xila-project/platforms/issues/34.
- https://github.com/xila-project/platforms/issues/52.
- `drivers/std/src/tuntap/mod.rs`, `examples/native/src/cli.rs`.
