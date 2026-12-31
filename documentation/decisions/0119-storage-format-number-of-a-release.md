# 0119. Give the storage format number in one file of each release

- Status: Accepted
- Date: 2026-12-28
- Source: Recorded in [platforms#872](https://github.com/xila-project/platforms/issues/872). The field `console-protocol` was added on 2026-12-30 for [board_manager#1](https://github.com/xila-project/board_manager/issues/1)
- Crates: `xila-prepare-applications`
- Review trigger: two boards of one release need different numbers.

## Context

A program that updates the firmware and keeps the storage must know if the new
firmware can read this storage. The partition table does not show it. If the
firmware cannot use the storage, the device needs a new storage image.

Core has one number for the formats of the stored data,
`xila_version::STORAGE_FORMAT`
([Core record 0470](https://github.com/xila-project/core/blob/main/documentation/decisions/0470-give-the-storage-one-format-number.md)).
The files of a release did not give it.

A program that manages a board through its serial console has a similar question.
It must know if it can use the console protocol of the new firmware before it
writes this firmware. Core has this version in `console_protocol::VERSION`. After
the installation, a board gives its own versions when a program connects.

## Decision

Each release has one file `release.json` for all boards:

```json
{
  "storage-format": 2,
  "console-protocol": 5
}
```

- All boards of a release use the Core revision of `Cargo.lock`, so they have the
  same numbers.
- `xila-release-record` writes the file. This host tool depends on the locked
  Core, so no file of this repository repeats the numbers.
- The workflow of a development pre-release publishes the file, and `SHA256SUMS`
  covers it. The publisher refuses a bundle without it.
- The continuous integration of the boards uploads the file as the artifact
  `release-record`, for a tagged release. It is not in the board release files,
  because the workspace release refuses a file that it does not know there.
- A reader ignores a field that it does not know. A missing file or a missing
  field means an unknown number.
- `console-protocol` is the version that Core implements. It does not say that the
  firmware of each board has this protocol.

## Impact on the design priorities

None on a device: the firmware and the storage images do not change. One host
tool of about 50 lines and one task are more to maintain. The tool uses
`xila-version`, which the storage image task of the same job already builds, and
`xila-console-protocol`, which has no dependency.

## Alternatives that were rejected

- A field in `BOARD-update.json`. nanoflash refuses a field that it does not
  know.
- One file for each board. All files would have the same content.
- A Python script that reads the constant from the Core sources. It depends on
  the text of a source file. The compiler reads the constant itself.
- The number in the text of the release. A program cannot read it reliably.

## Consequences

- The workflow of a development pre-release cannot publish a commit from before
  this change, because that commit has no `release:record` task.
- The workspace must download the artifact `release-record` and add the file to
  a tagged release.
- No test finds a format change without a new number. Core record 0470 has the
  rule.

## References

- [platforms#872](https://github.com/xila-project/platforms/issues/872) and
  [platforms#349](https://github.com/xila-project/platforms/issues/349).
- 0082: component inventory, also a separate artifact.
