# 0001. Native window backend: pixels and winit instead of SDL2

- Status: Accepted
- Date: 2024-11-16
- Source: Recorded (https://github.com/xila-project/core/commit/6133a0f2)
- Crates: `xila-drivers-native`
- Review trigger: a winit or pixels limitation blocks a needed window feature

## Context
The native runtime needs a window on the host. An early driver used SDL2.

## Decision
The native window backend uses `pixels` 0.17.1 for the framebuffer and `winit`
0.30 for the window and its events (commit 6133a0f2, 2024-11-16). The commit
message records the reason: the SDL2 window drivers were replaced because of
multi-threading issues. `drivers/native/src/devices/window_screen/` builds on
both crates.

## Impact on the design priorities
Maintainability: one window stack instead of a C library with bindings. RAM,
flash memory, CPU time: not measured. Security and stability: fewer unsafe C
bindings in the window path.

## Alternatives that were rejected
SDL2 window drivers. Rejected for multi-threading issues (commit message).

## Consequences
The native build needs the X11 or Wayland development libraries that winit
uses, and the headless driver (0011) covers hosts without a display server.

## References
- https://github.com/xila-project/core/commit/6133a0f2.
- `drivers/native/Cargo.toml`, `drivers/native/src/devices/window_screen/`.
