# 0081. Build verified HTTPS into the WT32-SC01 Plus development releases

- Status: Accepted
- Date: 2026-12-21
- Source: Recorded in [platforms#186](https://github.com/xila-project/platforms/issues/186)
- Crates: `xila-board-wt32-sc01-plus`
- Review trigger: the release workflow gets a publisher key (core#1008, core#1011 and core#1322 are closed), the anchor file format changes (core#1322), or the certificate chain of a host in `trust/README.md` changes.

## Context

Decision 0079 builds the HTTPS client of the WT32-SC01 Plus only when the
build sets the trust store publisher key, `XILA_TLS_ANCHOR_PUBLIC_KEY`.
Continuous integration and the releases set no key, so their images cannot
install packages from the registry. The website therefore shows that board
downloads are not available yet for development builds.

A release with HTTPS still waits for authenticated network time
([core#1008](https://github.com/xila-project/core/issues/1008)), a stable
WebPKI ([core#1011](https://github.com/xila-project/core/issues/1011)) and the
revised anchor file format
([core#1322](https://github.com/xila-project/core/issues/1322)). The
development releases are pre-releases for testing. The maintainer generated
an interim publisher key pair on 2026-12-21 and keeps the private seed
offline. package_manager provides `xila-package anchors build`, `sign` and
`verify` since `23fc2cf3` (package_manager#159, #160 and #162).

## Decision

Build the WT32-SC01 Plus bundle of the development release with verified
HTTPS, and keep every other build without the key:

- `trust/anchor-publisher.public` holds the interim public key.
  `trust/anchors/` holds the signed anchor files. `trust/README.md` lists the
  hosts, the roots and the update procedure.
- `development-release:wt32-sc01-plus` (in `mise.ci.toml`) reads the key
  from that file, sets `XILA_TRUST_ANCHORS_DIRECTORY` to `trust/anchors` and
  runs `release:wt32-sc01-plus`. It depends on `check:trust-anchors`, which
  runs `xila-package anchors verify` with the public key. A missing, unsigned
  or changed anchor file stops the development release before the build.
- The WT32-SC01 Plus row of the development release workflow runs this
  task. `tools/ci/test_workflows.py` requires that only this task and the two
  literal load checks name the key variable, that only the development
  release workflow runs a `development-release:` task, and that no workflow
  file names the variable or the key file. It also requires that the literal
  load check with the key builds the features of the release, so that it
  covers the code that the development release ships.
- Since 2026-12-28, `check:wt32-sc01-plus-published-image` also reads the key.
  It builds the same application image in the WT32-SC01 Plus job of continuous
  integration, after the steps that read the release files. The size, stack
  frame and asynchronous body reports of this job thus measure the published
  image, and not the image without HTTPS. The task stops if the ELF file does
  not contain the key. The image of a tagged release has no HTTPS client and
  is smaller, so the budgets also cover it.
- The anchor set holds only the roots of the hosts that the package
  installer contacts: ISRG Root X1 and Sectigo Public Server Authentication
  Root E46, from the Mozilla root store. `trust/README.md` gives the hosts,
  the fingerprints and the reason for each root.
- `check:trust-anchors` installs `xila-package` from the package_manager
  commit that `Cargo.lock` locks, with the pinned Rust of
  `setup:xila-package`. On the date of this record, the task used a second
  pin, `xila_package_revision`, because the locked package_manager had no
  `anchors` commands. The lockfile has them since 2026-12-22, with root
  format 3, and the second pin is removed
  ([platforms#616](https://github.com/xila-project/platforms/issues/616)).
- The `native` job of continuous integration runs `check:trust-anchors`, so
  a wrong anchor file fails the pull request that changes it. The task is
  offline.

## Impact on the design priorities

Firmware flash and RAM are those of a build with a key (decision 0079).
Measured on 2026-12-21 on platforms#609, based on Platforms `d469cc39`, with
Core `161f9342`, the release features (defaults and `development_transfer`),
`release-embedded` with debug information, WAMR classic and the interim
public key:

| Metric | Bytes |
| --- | ---: |
| Application image | 3,814,336 |
| Free space in each 6 MiB firmware slot | 2,477,120 |
| Static RAM (`.data` and `.bss`) | 243,276 |
| `.rwtext`, `.rwtext.checked` and `.rwtext.wifi` | 53,500 |
| Main stack (`_stack_start` minus `_stack_end`) | 43,944 |

The main stack is 2,984 bytes above the 40 KiB minimum that the board linker
script requires. Decision 0079 gives 45,928 bytes for a build with a key.
That measurement does not contain platforms#571, which moved flash code to
internal RAM and reduced the main stack of this board by 1,160 bytes. The
cause of the other 824 bytes is not measured. When internal RAM use grows by
more than the margin, the link fails.
[platforms#394](https://github.com/xila-project/platforms/issues/394) tracks
the measurement of the real stack use, which must come before a change of the
minimum.

The literal load check of this configuration, with debug information, passed
on the same day: 9,137 functions, no incorrect load, 52 minutes with two
Cargo jobs. The stack frame check of the same ELF passed. Its largest frame
is the known frame of `drivers_espressif::speaker::new_system` (20,624
bytes), and the next is 9,808 bytes for a limit of 10,986 bytes. Continuous
integration runs both checks on the same features without debug information.

The build without a key has 2,914,336 bytes of image and 241,268 bytes of
static RAM (decision 0079). The development release does not run the size
report. Continuous integration measures the same application image (see
"Decision"), and the budgets of decision 0041 are for it.

The anchors use the storage partition, not the firmware slot: two files of
303 and 715 bytes in `/system/trust/anchors`. The device reads one file at
a time, only for the issuer of a certificate in the chain.

The development release has the security limits of decision 0079: the
network time is not authenticated (core#1008) and WebPKI is a prerelease
(core#1011). The interim key protects only the development builds. Whoever
holds its seed can sign anchors that these builds accept. Writing them to a
device still needs root access to `/system/trust/anchors`, or a development
release that contains them. The key is in the firmware: a new key needs a new
firmware.

## Alternatives that were rejected

- Set the key in `release:wt32-sc01-plus`. Continuous integration and every
  release would then contain the client before core#1008, core#1011 and
  core#1322 are solved.
- Set the key in the workflow file. The workflow runs mise tasks only, and
  the key would then have two sources: the file and the workflow.
- Seed the full Mozilla root store. The installer contacts five hosts that
  two roots cover. Each additional root is one more authority that can issue
  a certificate that the device accepts.
- Use USERTrust ECC Certification Authority for `github.com`. It is the top
  of the chain that the server sends, but Root E46 is also in the Mozilla
  store, ends the path one certificate earlier and expires in 2046 instead of
  2038.
- Lock Platforms to package_manager `23fc2cf3` to get the `anchors`
  commands. That lock also brings root format 3 (package_manager#152) and the
  firmware update manifest, which change the trust data of the firmware. It
  is a separate change.
- Check the anchor files with a Python script. The verifier belongs to
  package_manager, which uses the same WebPKI conversion as Core.

## Consequences

The maintainer signed the anchor files and committed them to
`trust/anchors/`. `mise run check:trust-anchors` passes. The `native` job
runs it, so a change to `trust/` that breaks a signature fails the pull
request.

When a host changes its certificate authority, the device refuses the host
until the anchors are signed again. A package archive on a host that the
set does not cover fails to install with
`response from <host> failed: Permission denied`. A board without
synchronized network time prints
`response from <host> failed: Invalid state for operation`. `trust/README.md`
explains both messages.

## References

- [Publisher key and verified HTTPS](https://github.com/xila-project/platforms/issues/186)
- [Decision 0079](0079-wt32-sc01-plus-verified-https.md)
- [Trust anchor file format](https://github.com/xila-project/package_manager/pull/159)
- [Anchor commands](https://github.com/xila-project/package_manager/pull/160)
- [Network time authentication](https://github.com/xila-project/core/issues/1008)
- [WebPKI release requirement](https://github.com/xila-project/core/issues/1011)
- [Anchor format revision](https://github.com/xila-project/core/issues/1322)
