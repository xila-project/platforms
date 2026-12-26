# 0112. Validate pull requests in a merge queue

- Status: Accepted (supersedes 0089)
- Date: 2026-12-26
- Source: Recorded (https://github.com/xila-project/platforms/issues/614)
- Crates: none
- Review trigger: the queue removes more than one pull request in ten, a size regression of a board without a report on the pull request reaches `main`, or the organization gets more than 20 runners

## Context

The organization has 20 concurrent jobs for all repositories. These are the
medians of the last 15 successful runs before 26 December 2026:

| Event | Workflows | Jobs | Runner minutes |
|---|---|---:|---:|
| Pull request that changes a board | CI, Boards, demonstrations, integration, runtime image | 37 | 177 |
| Push to `main` | CI with the boards, demonstrations, runtime image, inventory | 39 | 175 |

57 of the last 60 failed runs of CI and Boards on pull requests had a fault that
was not in a setup step (1 to 25 December 2026). The four required jobs found 43
of them. With the two WT32 release builds, the number is 51. Different variant
builds and the ESP32-S3 emulator found the other 6.

The demonstrations, the integration or the runtime image failed on 77 commits. A
required job also failed on 62 of them.

## Decision

- A pull request runs 7 jobs: the quality checks, the native tests, the browser
  tests, and the Nano 33 BLE (Arm), ESP32-C3 (RISC-V), WT32-SC01 and
  WT32-SC01 Plus (Xtensa) builds. Each of the four boards reports its size.
- The merge queue runs all 26 required jobs on the commit that becomes `main`.
- A job that only the queue runs has the condition
  `if: github.event_name != 'pull_request'`. It has no other condition, no
  `needs:`, no matrix, and its workflow has no path filter. A policy test compares
  each job with this rule.
- The first step of the native job fails on a pull request when the branch rule of
  `main` has no merge queue.
- `main-validation.yml` confirms after each push that the queue tested the commit.
  Its success starts the publication of the demonstrations and of the runtime
  image. If the queue did not test the commit, it starts the checks on `main` and
  fails.
- `nightly.yml` starts CI and Boards on `main`, to save the build caches.

## What starts after a push to `main`

- **Demonstrations and runtime image.** They start after `Main validation`, not
  after `CI`. The queue builds the demonstration in English only. The runtime image
  that the workflow publishes is the image that its tests used.
- **Board release files, inventories and the native executable.** The queue run
  makes them. Its commit is the commit on `main`. The workspace release must search
  for runs with the event `merge_group`.
- **Size reports.** `size_report.py fetch-base` finds the report by the commit and
  not by the branch of the run.
- **Build caches.** Only the nightly run saves them. They can be one day old.

## Alternatives that were rejected

- **Publish from the push itself.** A commit that bypassed the queue would be
  published without a test.
- **Keep the path filter of 0089.** GitHub waits without end for a required check
  that does not start.
- **Require only the jobs of the pull request.** The queue merges when the required
  checks pass, so a failure of another job would not stop the merge.

## Consequences

- A failure of a job that only the queue runs appears late.
  `gh workflow run boards.yml --ref <branch>` runs the jobs before the queue.
- The queue makes one full run for each pull request, also in a group.
- A commit in the middle of a merged group has no publication of its own.
- After a bypass, the runtime image waits for the next merge.
- The Windows, macOS and WT32-SC01 Plus boot checks keep their path filters and are
  not required. They do not run in the queue.
- The branch rule must have the queue before this change is on `main`. To go back,
  revert this change first, then remove the queue.

## References

- [Core decision 0426](https://github.com/xila-project/core/blob/main/documentation/decisions/0426-validate-pull-requests-in-a-merge-queue.md)
- [Policy tests](../../tools/ci/test_workflows.py)
- https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/managing-a-merge-queue
