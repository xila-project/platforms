# 0089. Build the other boards only when a board can change

- Status: Superseded by [0112](0112-validate-pull-requests-in-a-merge-queue.md)
- Date: 2026-12-23
- Source: Recorded (https://github.com/xila-project/platforms/issues/694)
- Crates: `all`
- Review trigger: the branch rule requires a board job (platforms#614), or a board build starts to read an ignored path

## Context

Each pull request built the firmware of every board, also when no board could
change. The organization has 20 concurrent jobs for all repositories. On
23 December 2026, the 27 board jobs that the branch rule does not require used
a median of 120 runner minutes for one pull request (27 runs, 114 to 138
minutes).

## Decision

The board jobs that the branch rule does not require are in the workflow
`boards.yml`. A pull request does not start this workflow when it changes only
these paths: `drivers/std/`, `drivers/wasm/`, `examples/native/`,
`examples/wasm/`, `tests/container/`, `documentation/`, each `README.md` and
`AGENTS.md`. Each other path starts all jobs. A new path is therefore safe.

`cargo metadata` shows that no board package, and no host tool that a board
build runs, has a normal or a build dependency in these directories. A policy
test checks the path dependencies of the manifests.

`ci.yml` calls `boards.yml` for each event that is not a pull request: a push
to `main`, a merge group, a manual run and a release tag. The Arduino Nano 33
BLE job stays in `ci.yml`, because the branch rule requires it.

Do not add a check of `boards.yml` to the branch rule while the workflow has
`paths-ignore`. GitHub then waits without end for the check on a pull request
that does not start the workflow. A change of platforms#614 must first move
the path condition into the workflow, so that each required check reports a
result.

## Impact on the design priorities

No effect on the firmware. Maintainability: one more workflow file.

## Alternatives that were rejected

- A first job that compares the changed files, and a condition on each board
  job. It works with a required check. It adds one more wait for a runner
  before each board build, about 40 minutes when the runners are busy.
- A path filter for each board. It saves more time. Each new driver then needs
  a change of the filters, and a mistake hides a broken board.

## Consequences

- A pull request does not build the combined board release files. `main` does.
- On `main`, the check names of the board jobs start with `Boards /`.
- GitHub compares at most 3000 changed files for a path filter. A larger pull
  request can skip the boards. The push to `main` builds them.

## References

- https://github.com/xila-project/platforms/issues/614
- https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax#onpushpull_requestpull_request_targetpathspaths-ignore
