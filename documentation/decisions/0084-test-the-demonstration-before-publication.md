# 0084. Test the browser demonstration before publication

- Status: Accepted
- Date: 2026-12-22
- Source: Recorded in [platforms#550](https://github.com/xila-project/platforms/issues/550)
- Crates: `xila-wasm-example`
- Review trigger: the upload test fails a publication twice for a reason that is not the page, the test package no longer runs on the current host, or a local registry fixture exists.

## Context

The demonstration workflow built the page and published it
([decision 0008](0008-pages-demo.md)). No step opened the
page. A page on which a visitor cannot create an account or start an
application could be published. The upload test existed, but it skipped without
an address and it left out the package path without an archive.

## Decision

The build job runs `test:browser-smoke` on the built English page, before it
uploads the page. The test creates an account, runs uploaded guests, rejects an
altered package, installs a published package and starts it. A missing address
or archive is a failure in this job.

The package is `dev.xila.home-assistant` 0.4.1, checked against its SHA-256. The
browser image does not seed it, and the public registry lists it.

The job makes a second attempt when the first one fails. A second failure
blocks the publication.

## Impact on the design priorities

RAM and flash memory: no firmware change. Stability: a page that fails the test
is not published. Time: each run of the build job downloads Chromium and runs
the test.

## Alternatives that were rejected

- A local registry fixture. It removes the dependency on the public registry,
  but it needs a signed test repository and a second trust root in the test
  image.
- Run only the raw guest path. The package path is the part that a visitor uses
  to install an application.

## Consequences

The publication depends on the public registry and on a release download. An
outage of either one blocks it. The other locales are not tested. The test uses
pixel positions on the screen of Xila, so a change of the login screen or of the
first boot assistant needs a change of the test.

## References

- `.github/workflows/demo.yml`, job `build`.
- `examples/wasm/tests/browser_application_upload.test.mjs`.
