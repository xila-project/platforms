# 0012. Official seed images contain released, signed application bundles

- Status: Accepted
- Date: 2026-11-02
- Source: Recorded (https://github.com/xila-project/platforms/pull/43)
- Crates: `xila-fs-image, xila-prepare-applications`
- Review trigger: the publisher key rotates or a seed fails the byte-identical check

## Context
Seed images must contain applications exactly as the package installer stores
them, and the publisher must be authenticated. A checksum alone does not
authenticate a publisher.

## Decision
Official images (`mise run image:native`, `image:browser`) seed each application
as a self-contained bundle at `/applications/bundles/<package-id>/`, exactly as
an installed package. `tools/prepare_seed.py` downloads the released archives
pinned in `tools/fs_image/profiles/bundles.lock.json`. Each entry holds a URL, a
version and a SHA-256. The tool verifies the identity, the Xila version
compatibility against the running Core, the file hashes and the publisher
signature. The signature check uses the lockfile's `publisher_key`
(platforms#43, platforms#154). Locale-specific images (Pages demos, Docker,
development) instead bundle locally built guests with
`tools/bundle_applications.sh` and pass them through `XILA_BUNDLES_DIR`, because
translations are compiled into each guest. `tools/ci/package_seed_check.py`
checks that images built from released bundles and from local bundles are
byte-identical, and rejects a wrong checksum. The images also seed the official
package repository (`tools/fs_image/repositories/xila.json`) pinned to its root
key, so `package install <name>` needs no trust prompt (platforms#50).

## Impact on the design priorities
Security: the publisher signature is verified before an image is written; a
checksum alone is not accepted as authentication. Stability: byte-identical
images and the Xila version compatibility check keep the seed aligned with the
Core revision that mounts it. RAM, flash memory, CPU time: none at build time;
on the device the bundles are exactly what the installer would store.
Measurements: byte-identical repeats are asserted by the seed tests.

## Alternatives that were rejected
Seeding from an Applications source checkout at a pinned commit. Rejected: it
does not match what the installer installs, and a source build cannot prove the
publisher.

## Consequences
Applications are never assumed to be workspace members; the seed consumes
released artifacts or an explicit `XILA_BUNDLES_DIR`.

## References
- https://github.com/xila-project/platforms/pull/43.
- https://github.com/xila-project/platforms/pull/50.
- https://github.com/xila-project/platforms/pull/154.
- `tools/fs_image/README.md` and `tools/fs_image/profiles/bundles.lock.json`.


## Update for package format 3

The signed bundle includes all shortcut descriptors under `shortcuts/`.
The image builder preserves these files and their names when it copies the
verified bundle. Official images require republished format 3 archives
pinned in the seed lockfile. See
[package_manager#33](https://github.com/xila-project/package_manager/issues/33).

Each archive entry pins its own `publisher_key`. Seed preparation requires this
key for released archives. The key uses the suite-tagged `<suite>:<base64>` text
form of the package registry, so an entry can pin an Ed25519 key or an Ed25519
plus SLH-DSA-SHA2-128s hybrid key
([package_manager#123](https://github.com/xila-project/package_manager/issues/123),
[platforms#411](https://github.com/xila-project/platforms/issues/411)). Local unsigned integration fixtures can omit it.
