# 0085. Seed an origin record for each released application

- Status: Accepted
- Date: 2026-12-22
- Source: Recorded (https://github.com/xila-project/platforms/issues/625)
- Crates: `xila-prepare-applications`, `xila-fs-image`
- Review trigger: package_manager changes the origin format, or the seed gets applications from more than one repository

## Context

The package installer keeps an origin record for each package that it installs:
the version, the archive digest, the repository and the pinned package key with
its generation. The seeded applications had no record. `package upgrade --all`
and `package list --upgradable` skip a package without a record, so the
applications of a new device got no upgrade. The first upgrade accepted each
repository and each key.

## Decision

- `bundles.lock.json` names the `repository` and the `key_generation` of each
  released archive. The other fields were there already.
- `xila-prepare-applications` writes the record after it verified the archive
  with the same digest and the same key. It uses `encode_origin` of
  package_manager, so the format has one definition.
- `tools/prepare_seed.py` puts the records in `origins/` of the bundles
  directory. `fs_image` copies the record of each application of the profile to
  `/configuration/system/packages/installed/`.
- A locally built bundle has no signature and no record. The installer reads its
  version from its manifest. A plain upgrade must offer a newer version.
  `--allow-downgrade` also accepts an older version of a named package. The
  bundle pins no repository and no key, so each repository and each key can
  replace it
  ([package_manager decision 0032](https://github.com/xila-project/package_manager/blob/main/documentation/decisions/0032-version-rule-without-origin.md)).
  If the manifest is missing or invalid, the user must remove the package.

The code is in Platforms, not in the `tools` repository. Platforms owns the seed
data and already verifies the archives with package_manager. The image engine
does not read package formats, and this change gives it no new dependency.

## Impact on the design priorities

- RAM and CPU time: none. The installer already reads these records.
- Flash: about 450 bytes for each application, 4,456 bytes for the ten applications of
  the full profile. The blocks that LittleFS uses for them are not measured.
- Security: the first upgrade of a seeded application needs the pinned key or a
  signed rotation from it.
- Maintainability: a lockfile update must also copy the key generation from the
  registry entry. All entries have generation 1 on the date of this record.

## Alternatives that were rejected

- Make the record on the device at the first start. This adds device code and
  trusts the bundle that is present.
- Read the registry entry during the image build. The build then needs the
  registry, and a repeated build can give a different image.
- Write the records in the image engine. It then needs the package formats.

## Consequences

A wrong `key_generation` in the lockfile stops the upgrades of that application
until the user removes and installs it.
