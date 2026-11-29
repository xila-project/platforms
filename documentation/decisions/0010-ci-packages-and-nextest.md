# 0010. CI installs native packages through mise; host tests use nextest

- Status: Accepted
- Date: 2026-10-28
- Source: Recorded (https://github.com/xila-project/platforms/pull/38)
- Crates: `all`
- Review trigger: a CI job needs a package that mise bootstrap cannot provide

## Context
The native Linux build needs system packages (clang, mold, libclang, the ALSA
development files and the other libraries). The same package lists were
duplicated across repositories. A dependency cycle between the workspace and
Platforms made a shared list impossible to land first (platforms#38).

## Decision
The native build packages are declared in `mise.ci.toml` under
`[bootstrap.packages]` and installed by the `ci:packages-linker` and
`ci:packages-host` tasks through `mise bootstrap packages apply`. No workflow
calls `apt-get` directly. Platforms is the source of truth for the native package
list (platforms#38). The shared toolchain, cache and quality setup comes from
pinned commits of `xila-project/workspace` (platforms#37). Host tests run with
cargo nextest, pinned at 0.9.148 (platforms#156).

## Impact on the design priorities
RAM, flash memory, CPU time: none. Security and stability: one audited package
list instead of drifting copies. Maintainability: a new native dependency
is declared in one file. Not measured.

## Alternatives that were rejected
Per-workflow `apt-get` lists in each repository. Rejected because they drift and
because of the cross-repository merge cycle.

## Consequences
CI jobs bootstrap their packages through mise tasks, and a package change is
reviewed in this repository even when the workspace reuses the list.

## References
- https://github.com/xila-project/platforms/pull/38.
- https://github.com/xila-project/platforms/pull/37.
- https://github.com/xila-project/platforms/pull/156.
- `mise.ci.toml` in this repository.
