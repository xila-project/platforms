# 0037. Share the startup steps of the two native binaries

- Status: Superseded by [0127](0127-start-a-product-from-its-declaration.md)
- Date: 2026-11-29
- Source: Recorded (https://github.com/xila-project/platforms/pull/270)
- Crates: `xila-native-example`
- Review trigger: the browser or Espressif entry points adopt the shared steps, or a startup step changes

## Context

The two native entry points, `examples/native/src/main.rs` and `examples/native/src/bin/xila-runtime.rs`, repeated the same system assembly. The assembly creates the user and time managers, the disk, the virtual file system, the device mounts, the default environment and the standard streams. The two copies could drift.

## Decision

- The common startup steps move into `examples/native/src/startup.rs`.
- Each binary calls them and supplies the remaining devices in its original mount order.
- Each binary handles its startup errors at the call sites.
- The browser and Espressif entry points keep their own assembly for now.

## Impact on the design priorities

- RAM: no new state; the shared code replaces the copies. Not measured.
- Flash memory: 175 lines removed and 167 lines added in the native example (platforms#270); image sizes not measured.
- CPU time: no change in boot work.
- Security and stability: one boot order reduces the risk of a missing mount or permission step in one entry point. The startup output of both binaries was compared after the change.
- Maintainability: this is the main gain; one place fixes a startup bug.

## Alternatives that were rejected

- Sharing across all entry points at once (native, browser, Espressif firmware): rejected because the risk is high between targets.
- The first batch covers the two native paths only.
- A macro describing the board pins: rejected because it would move the UART, display, entropy and self-test differences out of sight.

## Consequences

- After the first batch, extend the sharing to the browser and Espressif entry points with separate validation.

## References

- https://github.com/xila-project/platforms/pull/270.
- `examples/native/src/startup.rs`.
- `examples/native/src/main.rs`, `examples/native/src/bin/xila-runtime.rs`.
