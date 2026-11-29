# 0014. Nanoglia backend with a runtime model loader

- Status: Accepted
- Date: 2026-11-09
- Source: Recorded (https://github.com/xila-project/platforms/pull/58)
- Crates: `xila-drivers-shared`
- Review trigger: a hardware accelerator backend lands (issues #26 to #31) or Core changes the model loader contract

## Context
The neural-network device needs a software backend that runs on the supported
chips, and the model must not be part of the firmware image.

## Decision
Platforms provides the Nanoglia backend. It owns the model at runtime. A loader
node at `/devices/nn/cpu` accepts chunked model writes and a `LOAD` command. The
available backends are reported through a read-only node (platforms#58,
platforms#62, platforms#75, platforms#163). No model is compiled into the
firmware or mounted at boot. The boot-time Digits model was dropped
(platforms#76). The seeded Digits application ships its model as a file. The
loader reads that file.

## Impact on the design priorities
Flash memory: no model bytes in the firmware; the Nano 33 BLE class devices keep
their small program region. RAM: the model is loaded only when an application
asks for it. CPU time: inference runs on demand. Maintainability: one loader
contract in Core, one backend here. Measurements: allocation tests exist in
`drivers/shared/tests/neural_network_allocations.rs`.

## Alternatives that were rejected
A TensorFlow Lite Micro or ESP-DL backend compiled into the firmware, or a
boot-time model mounted by the firmware. Rejected because they cost flash and
RAM on every boot and tie the firmware to one model. Issue #26 stays open for
the ESP-DL backend. Issue #25 is closed as not planned; vendor accelerators
are tracked in issue #27.

## Consequences
Adding a backend means implementing the contract and registering it; the seeded
images do not change.

## References
- https://github.com/xila-project/platforms/issues/26.
- https://github.com/xila-project/platforms/issues/27.
- https://github.com/xila-project/platforms/pull/58.
- https://github.com/xila-project/platforms/pull/62.
- https://github.com/xila-project/platforms/pull/75.
- https://github.com/xila-project/platforms/pull/76.
- https://github.com/xila-project/platforms/pull/163.
- `drivers/shared/NEURAL_NETWORK.md`.
