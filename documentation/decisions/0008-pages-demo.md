# 0008. Browser demonstration published from Platforms Pages

- Status: Accepted
- Date: 2026-10-27
- Source: Recorded (https://github.com/xila-project/platforms/pull/3)
- Crates: `xila-wasm-example`
- Review trigger: a new locale is published or the demonstration moves to another repository

## Context
The browser example needs a public home. During the repository split, the
former Core demo paths had to keep working so existing links survive.

## Decision
Platforms builds the localized browser examples and deploys them to its own
GitHub Pages site, https://platforms.xila.dev/. The root serves the English
example; localized builds live under `demonstrations/wasm/<locale>/`. Deployment
runs only after a successful CI run on `main`, or after a main-branch dispatch
of that commit. Pull requests build and upload the site without deployment
permissions. Japanese and Simplified Chinese variants joined the published
locales later (platforms#96).

## Impact on the design priorities
RAM, flash memory, CPU time: none; this is a build and deployment choice.
Security and stability: pull requests cannot deploy, and only main can. The
Pages environment for `platforms.xila.dev` allows `main` only. Maintainability:
one workflow (`demo.yml`) owns every locale. Not measured.

## Alternatives that were rejected
Keeping the demo deployment in Core's combined site. Rejected because the demo
build moved to Platforms with the repository split; the public paths stay
identical, so no link breaks.

## Consequences
A successful main-branch CI run triggers the Pages deployment. The site is the
public "Try Xila" entry point of the project.

## References
- https://github.com/xila-project/platforms/pull/3.
- https://github.com/xila-project/platforms/pull/96.
- `.github/workflows/demo.yml` and `README.md` in this repository.
