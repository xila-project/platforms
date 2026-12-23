# 0009. Docker runtime image: separate builder, non-root user

- Status: Accepted
- Date: 2026-10-27
- Source: Recorded (https://github.com/xila-project/platforms/pull/1)
- Crates: `xila-native-example`
- Review trigger: the image user, the entrypoint or the bundle build context changes

## Context
Xila applications must also run in a container, for example on a Linux server.
The image must not carry the build toolchain, and it must not run as root.

## Decision
`Dockerfile.runtime` builds in two stages. The builder stage has Rust, Cargo and
the native build tools. The runtime stage contains only the
`/usr/bin/xila-runtime` executable. The image runs as user `10001:10001` with
entrypoint `["/usr/bin/xila-runtime"]`. Application bundles arrive as a named
BuildKit context (`--build-context applications=/path/to/bundles`), never baked
into the repository or the image build context. The runtime contains three
executables: `command_line_shell`, `wasm` and `package`. The `package` command
installs a local archive from a host mount. It has no network, so it cannot use
a repository. The runtime workflow checks the
user and the entrypoint on every pull request. It also runs a smoke test. The
test covers the read-only root, host mounts, state persistence, exit statuses
and the installation of a package.

## Impact on the design priorities
Security: no compiler, no sources, and no root in the distributed image.
Stability: the smoke test fails the pull request when the image regresses.
RAM, flash memory, CPU time: the two-stage build keeps the image small; not
measured. Maintainability: one Dockerfile, one workflow.

## Alternatives that were rejected
A single stage with the toolchain inside. Rejected because compilers and source
trees must not reach the distributed image.

## Consequences
Callers pass bundle directories explicitly when they build the image, and the
runtime image smoke test (`tests/container/runtime_smoke.rs`) is part of the
runtime workflow.

## References
- https://github.com/xila-project/platforms/pull/1.
- `Dockerfile.runtime` and `.github/workflows/runtime.yml` in this repository.
