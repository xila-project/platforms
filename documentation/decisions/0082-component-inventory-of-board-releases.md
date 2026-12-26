# 0082. Publish a CycloneDX component inventory of each board image

- Status: Proposed
- Date: 2026-12-22
- Source: Recorded in [platforms#620](https://github.com/xila-project/platforms/issues/620)
- Crates: none (release tooling in `tools/ci`)
- Review trigger: `cargo-cyclonedx` follows the feature resolver of the build ([cargo-cyclonedx#760](https://github.com/CycloneDX/cyclonedx-rust-cargo/issues/760)), Cargo stabilizes its own SBOM output, or a release adds a board or a native library.

## Context

The development pre-releases publish the images of seven boards. An
integrator who puts Xila in a product must know the components and versions
of those images
([workspace#70](https://github.com/xila-project/workspace/issues/70)). A list
of the complete lockfile is wrong: `Cargo.lock` holds 817 packages, and the
`esp32-generic` image uses 153 of them.

A component inventory (software bill of materials, SBOM) must match each
image:

- the Cargo packages for the features and the target of the release build;
- the native libraries that those packages build;
- the application bundles of the storage image.

## Decision

Each development pre-release holds `BOARD.cdx.json`, a CycloneDX 1.6 document,
for each board. `tools/ci/inventory.py` writes it
(`mise run release:inventory BOARD`):

- The firmware build records its toolchain, target, package and Cargo
  arguments in `target/build-record/BOARD`. The inventory reads that record,
  so it cannot use other features than the build.
- `cargo tree --edges normal,no-proc-macro` selects the Cargo packages and
  their dependencies. It uses the feature resolver of the build. Build
  dependencies and procedural macros are not in the image.
- `cargo-cyclonedx` describes the selected packages: licence, package URL and
  checksum. `mise.toml` pins its version, and mise downloads the released
  binary.
- The script adds LittleFS, LVGL and the WebAssembly Micro Runtime, with the
  versions that their sources hold. A third-party package with other native
  code stops the script until a person classifies it.
- The script adds the Rust standard library of the toolchain, the ESP-IDF
  bootloader with the version that its image holds, and the application
  bundles of `bundles.lock.json` for the seed profile of the board.
  The images link only `core`, `alloc` and `compiler_builtins`. On Rust 1.100
  these have no package of another project, so the inventory lists none.
- The script removes the email addresses of the package authors.
- The inventory holds the SHA-256 digest of each released image, so that a
  reader can tie the document to the files.

`tools/ci/inventory.py` also writes `BOARD.licenses.txt` from the same
component list (`tools/ci/license_texts.py`,
[platforms#674](https://github.com/xila-project/platforms/issues/674)):

- The texts are copies of files: license and notice files of the Cargo
  registry and Git checkouts, of the C sources of LittleFS, LVGL and the
  WebAssembly Micro Runtime, of the application bundles, and the notices that
  the Rust toolchain ships for its standard library. The generator does not
  select a text from a license expression.
- Some sources hold no license file. `tools/ci/licenses` holds an unchanged
  copy of the license text of their upstream project: a file, or the lines of
  a file that hold the text. It also holds the notices of the fonts that LVGL
  ships, and the texts of the compiled Espressif libraries of `esp-wifi-sys`. `COPIES` in `tools/ci/license_texts.py` gives the address and
  the commit of each original, and its components. For a component with a
  choice of licenses, the copy is the MIT text. The maintainer checks an entry
  when an update changes the license of its component. For the crates with
  compiled libraries, another version than the checked one stops the release
  ([platforms#675](https://github.com/xila-project/platforms/issues/675)).
- A file in a subdirectory of a source covers a part of it. The file holds
  such a text, but the component still needs a text of its own.
- A component without a text of its own stops the release, unless
  `EXCEPTIONS` names it with the reason. The file lists these components.
- The generator writes equal texts one time, with the components that use
  them. It downloads each application bundle and checks its pinned SHA-256
  digest.

Before these copies, on 2026-12-23, the file of `wt32-sc01-plus` has 612 KB and names 52 of 237
components without a text of their own. The file of `nano-33-ble` has 400 KB
and names 20 of 114. Most of these are published packages without a license
file.

The publisher of the pre-release adds `SHA256SUMS`, the SHA-256 digest of
every other file, including the inventories and the license texts.

Continuous integration writes the inventory of each board whose release files
it builds. It uploads the inventory and the license texts outside the board release files, because
the workspace release refuses a file that it does not know.

## Impact on the design priorities

The firmware and the storage images do not change: the build scripts only
write the record after the compilation. Flash, RAM and CPU time of the
devices do not change. On 2026-12-22 one inventory takes 5.4 seconds on the
development machine with downloaded packages, and the `cargo-cyclonedx`
download is 1.9 MB.

The script is code to maintain. It selects from the output of a maintained
tool and does not write the package descriptions itself.

## Alternatives that were rejected

- `cargo-cyclonedx` alone. It reads `cargo metadata`, which unifies features
  across all workspace members. For `esp32-generic` it lists 351 packages,
  with `rustls`, `wasmi`, `esp-radio` and LVGL, which the image does not
  contain (measured on 2026-12-22 on `55a8ca2`).
- `cargo-sbom` 0.10. It has no option for the target or the features.
- Syft. It reads `Cargo.lock`, so it lists every package of the workspace.
- `cargo auditable`. It changes the firmware build and embeds its own format,
  which a second tool must convert.
- `cargo -Z sbom`. It is unstable, and it writes a Cargo format, not CycloneDX
  or SPDX.
- A converter of the `cargo tree` output without `cargo-cyclonedx`. The
  script would then own the licences, the package URLs and the checksums.

## Consequences

The inventory lists the packages of the build graph. The linker can remove all
the code of a listed package.

The inventory does not list the dependencies of the application bundles
([applications#579](https://github.com/xila-project/applications/issues/579)).
Fonts and other data files are part of their package, not separate
components. The license texts file holds a text for a font only when the
source holds a license file for it. The Xtensa target specification and the build scripts add no
toolchain library to the link; no link map confirms this.

Xila packages have no licence in the inventory until their manifests declare
it ([core#1341](https://github.com/xila-project/core/issues/1341),
[platforms#621](https://github.com/xila-project/platforms/issues/621)).

The versioned Xila releases do not publish the inventories
([workspace#72](https://github.com/xila-project/workspace/issues/72)).

The workflow builds the selected commit with its own tasks, so it cannot
publish a commit that is older than this decision.

## References

- [Inventory issue](https://github.com/xila-project/platforms/issues/620)
- [CycloneDX specification](https://cyclonedx.org/specification/overview/)
- [cargo-cyclonedx](https://github.com/CycloneDX/cyclonedx-rust-cargo)
