# 0119. Give the storage format number in one file of each release

- Status: Accepted
- Date: 2026-12-28
- Source: Recorded in [platforms#872](https://github.com/xila-project/platforms/issues/872)
- Crates: `xila-prepare-applications`
- Review trigger: two boards of one release need different numbers, or a release needs a second value for all boards.

## Context

A program that updates the firmware and keeps the storage must know if the new
firmware can read this storage. The partition table does not show it. If the
firmware cannot read the storage, Xila does not start.

Core has one number for the formats of the stored data,
`xila_version::STORAGE_FORMAT`
([Core record 0470](https://github.com/xila-project/core/blob/main/documentation/decisions/0470-give-the-storage-one-format-number.md)).
The files of a release did not give it.

## Decision

Each release has one file `release.json` for all boards:

```json
{
  "storage-format": 1
}
```

- All boards of a release use the Core revision of `Cargo.lock`, so they have the
  same number.
- `xila-release-record` writes the file. This host tool depends on the locked
  Core, so no file of this repository repeats the number.
- The workflow of a development pre-release publishes the file, and `SHA256SUMS`
  covers it. The publisher refuses a bundle without it.
- The continuous integration of the boards uploads the file as the artifact
  `release-record`, for a tagged release. It is not in the board release files,
  because the workspace release refuses a file that it does not know there.
- A reader ignores a field that it does not know. A missing file means an
  unknown number.

## Impact on the design priorities

None on a device: the firmware and the storage images do not change. One host
tool of about 50 lines and one task are more to maintain. The tool uses a crate
that the storage image task of the same job already builds.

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
