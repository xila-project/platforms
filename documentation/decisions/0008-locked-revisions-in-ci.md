# 0008. CI and releases run only locked or tagged revisions

- Status: Accepted
- Date: 2026-11-09
- Source: Recorded (https://github.com/xila-project/platforms/pull/64)
- Crates: `all`
- Review trigger: a workflow needs caller-chosen revisions again or the locked-revision policy test fails

## Context
The cross-repository integration workflow used to accept caller-chosen Core and
Applications refs on manual runs. The runtime workflow pinned a Core commit by
hand next to `Cargo.lock`.

## Decision
The integration workflow no longer accepts `core_ref` or `applications_ref`
inputs. Manual runs always use the commits that `Cargo.lock` pins, resolved by
`mise run ci:locked-revisions` and checked out with `persist-credentials:
false`. A policy test in `tools/ci/test_workflows.py` fails when the Core pin in
`runtime.yml` differs from `Cargo.lock` (platforms#64, issue #123). Release
downloads are built from the exact Platforms commit of the workspace release tag.
They cover Linux, browser, native seed and firmware inputs. The release workflow
collects those existing CI builds (platforms#152).

## Impact on the design priorities
Security: a manual run can no longer execute caller-chosen code in the
default-branch context. Stability: the deep validation and the firmware always
use the same Core revision. RAM, flash memory, CPU time: none. Maintainability:
one source of truth (`Cargo.lock`). Not measured.

## Alternatives that were rejected
`workflow_dispatch` inputs for arbitrary refs. Rejected for the security reason
above; the locked commits remain reachable for exact-ref integration checks.

## Consequences
Every Xila git dependency tracks `branch = "main"` in the manifests, and
`Cargo.lock` holds the exact commit; a policy test asserts this for every
repository (platforms#64).

## References
- https://github.com/xila-project/platforms/pull/64.
- https://github.com/xila-project/platforms/issues/123.
- https://github.com/xila-project/platforms/pull/152.
- `tools/ci/locked_revision.py` and `tools/ci/test_workflows.py`.
