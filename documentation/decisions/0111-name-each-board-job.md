# 0111. Name each board job and build related variants in one job

- Status: Accepted
- Date: 2026-12-26
- Source: Recorded (https://github.com/xila-project/platforms/issues/614)
- Crates: none
- Review trigger: GitHub reports each value of a skipped matrix job, or one job becomes longer than `Build / WT32-SC01 Plus literal loads`

## Context

`boards.yml` had three matrix jobs with 29 rows. GitHub reports a skipped matrix
job as one check, without the values of the matrix. The branch rule can then not
name the rows of a job that a pull request skips.

One row uses about one minute to install its tools. The median time of most rows
is 3 to 5 minutes. The organization has 20 concurrent jobs for all repositories.

## Decision

- Each check is a job with its own fixed name. A job has no matrix.
- The Espressif jobs share one list of steps through a YAML anchor. The variables
  of a job select its steps and its mise tasks.
- One job builds the related variants of a board, one after the other in the same
  target directory. `tools/ci/run_tasks.sh` runs all tasks also after a failure,
  and the job fails when one task fails. 30 jobs become 19.
- The files of a release come from a job that builds nothing else before them.
- The slow literal load checks keep their own jobs.

## Alternatives that were rejected

- A called workflow for each board. GitHub reports the skipped call only, without
  the names of the jobs in the workflow.
- One job that collects the results. GitHub skips it when a job before it fails,
  and it counts a skipped job as passed.
- One job for each variant. It uses 11 more runners for the same checks.

## Consequences

- The log of a job with variants has one group for each task.
- A variant can use the compiled files of the variant before it. Cargo rebuilds a
  crate when its features, flags or variables change.

## References

- [Board workflow](../../.github/workflows/boards.yml)
- https://docs.github.com/en/actions/reference/workflows-and-actions/reusing-workflow-configurations#yaml-anchors-and-aliases
