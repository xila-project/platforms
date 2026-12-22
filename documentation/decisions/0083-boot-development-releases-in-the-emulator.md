# 0083. Boot a development release commit in the emulator before publication

- Status: Accepted
- Date: 2026-12-22
- Source: Recorded in [platforms#614](https://github.com/xila-project/platforms/issues/614)
- Crates: `xila-board-esp32-s3-qemu`
- Review trigger: the release files get a boot check of their own, the emulator task fails a publication twice for a reason that is not the firmware, or a published development release does not boot on a board.

## Context

The website flasher installs development releases on user boards. The
Development board release workflow built the board bundles of a commit and
published them. No step started any firmware. The emulator jobs of continuous
integration are advisory ([decision 0020](0020-espressif-qemu-emulator.md)), so
a commit on `main` can fail to boot.

## Decision

The publication waits for the `test:esp32-s3-qemu` task on the selected commit.
The task boots the ESP32-S3 emulator board, logs in to the shell and checks the
output of a command. It runs in its own job, beside the board builds.

Each attempt has a limit of 20 minutes. The job makes a second attempt when the
first one fails, so that a download failure or a slow runner does not block a
release. A second failure blocks the publication.

The emulator job of continuous integration stays advisory for pull requests.
Decision 0020 does not change.

## Impact on the design priorities

RAM and flash memory: no firmware change. Stability: a commit that does not
reach the shell in the emulator is not published. Time: in the runs from
2026-12-21 and 2026-12-22 the task takes 3 to 5 minutes, and its job 5 to 7
minutes. The board builds take about 11 minutes and run at the same time.

## Alternatives that were rejected

- Run the boot check after the board builds. It adds its full time to each
  release.
- Require the emulator job of the continuous integration run of the commit.
  The publication then depends on an old run of an advisory job, which can be
  missing or cancelled.
- No retry. A download failure then needs a manual rerun.

## Consequences

The check covers the code that the Espressif boards share. It does not start a
published board image: the emulator board has its own features, and the Nano 33
BLE, ESP32, ESP32-C3 and ESP32-C6 images are not covered. A boot failure that
occurs only sometimes can pass on the second attempt.

## References

- `.github/workflows/development-release.yml`, job `boot`.
- `tools/dev/espressif_smoke.py`.
