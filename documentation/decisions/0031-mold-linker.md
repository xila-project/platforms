# 0031. mold linker for host Linux builds

- Status: Accepted
- Date: 2026-11-28
- Source: Recorded (https://github.com/xila-project/platforms/pull/261)
- Crates: `all`
- Review trigger: host link time regresses with mold or another host needs a linker pin

## Context
Host x86_64 Linux builds link large binaries. An example is the native runtime
with the linked applications. The default GNU linker is the slow step of an
incremental build.

## Decision
`[target.x86_64-unknown-linux-gnu]` in `.cargo/config.toml` sets
`linker = "clang"` and `-C link-arg=-fuse-ld=mold`. mold is in the CI and
development package sets (`apt:mold` in `mise.ci.toml`, installed through
`mise bootstrap packages apply`). No mise task or workflow sets `RUSTFLAGS` or
`CARGO_ENCODED_RUSTFLAGS`, so the configuration always applies; the profiling
tool only reads those variables (platforms#261).

## Impact on the design priorities
CPU time: faster links on the host; not measured in this repository. RAM, flash
memory, security and stability: none; the produced binaries are unchanged.
Maintainability: one place in `.cargo/config.toml`.

## Alternatives that were rejected
The default GNU `ld`. Rejected for link time only; no functional gain.

## Consequences
Local builds and CI both link with mold on x86_64 Linux; other hosts keep their
default linker.

## References
- https://github.com/xila-project/platforms/pull/261.
- `.cargo/config.toml`.
