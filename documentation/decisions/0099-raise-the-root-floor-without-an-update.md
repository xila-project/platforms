# 0099. Raise the root version floor without an update

- Status: Proposed
- Date: 2026-12-24
- Source: Recorded ([Platforms #585](https://github.com/xila-project/platforms/issues/585))
- Crates: `xila-firmware-update-backend`
- Review trigger: The package installer runs on a schedule, or `firmware_update::Update` gets an operation for trust documents.

## Context

To revoke a firmware key, the maintainer publishes a new `root.json` without
it. The root version floor of a device rose only when an update confirmed
itself ([decision 0075](0075-verify-firmware-updates-in-the-kernel.md)). A
device without that update still accepted the revoked key.

## Decision

The firmware update stream has a second form: `root.json` and its signature,
with no manifest and no image. The `BEGIN` size is the sum of both lengths.
The backend verifies `root.json` with the pinned root key and the floors. It
refuses a `root.json` that lists no firmware key, because that floor would
refuse every later update. `FINISH` raises the stored root version floor.
`ACTIVATE` refuses. The stream never writes the slot or the boot state.

The floor write uses the two copies of the floor record. A power loss keeps
the previous floors, and the record of an activated update stays.

## Alternatives that were rejected

- Accept and document the window. A device without the new update then
  accepts a revoked key without a time limit.
- Let the package installer raise the floor. It couples the installer to the
  floor storage. It stays possible later.

## Consequences

A program with access to `/devices/system/firmware` can raise the floor, but
only to the version of a `root.json` that the pinned root key signed. No board
program sends this stream yet.
