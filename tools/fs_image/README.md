# Reference filesystem images

`fs_image` creates a raw disk with the Xila MBR signature, a Xila partition and
LittleFS. It exclusively creates its output, remounts it, and verifies imported
contents and metadata. Existing output files are never replaced.

The image engine is the `xila-tools-image` library of
[`xila-project/tools`](https://github.com/xila-project/tools), also behind
`xila image build`. Platforms depends on it through Git, so `Cargo.lock` pins
it with this firmware's Core and the images always match the Core revision that
mounts them. This crate keeps Platforms' seed data (`profiles/`, `shortcuts/`,
`repositories/`) and a thin command line that passes it to the library.

```sh
# Empty disk (16 MiB by default).
cargo run -p xila-fs-image -- empty.img
# Import a directory; host ownership and timestamps are deliberately ignored.
cargo run -p xila-fs-image -- populated.img 16777216 --root ./root
# Seed a profile from verified application bundle directories (dev.xila.clock/, ...).
cargo run -p xila-fs-image -- native.img 16777216 --bundle native --bundles-dir bundles
cargo run -p xila-fs-image -- browser.img 16777216 --bundle wasm --bundles-dir bundles
# Seed the Nano 33 BLE storage partition for a release.
mise -E ci run image:nano-33-ble-seed
# Seed the classic WT32-SC01 storage partition with native shortcuts.
mise run image:wt32-sc01
# Seed the WT32-SC01 Plus storage partition with locally built bundles.
XILA_BUNDLES_DIR="$PWD/bundles" mise run image:wt32-sc01-plus
```

A `native` image lists the Debug shortcut only for a native runtime that
provides the Debug control transport (`/devices/graphics/debug/transport`),
which the Unix native example mounts. `--native-runtime unix|windows` names the
runtime that will mount the image; it defaults to the family of the host
building it, so pass it when building an image for another host. The published
reference `native.img` is built with `--native-runtime unix`.

The official package registry is seeded as the `xila` repository
([`repositories/xila.json`](repositories/xila.json), in
`/configuration/system/packages/repositories/`), pinned to its root key
(suite `ed25519+slh-dsa-sha2-128s`, fingerprint
`f43a eae1 24d3 19fd 6a4e 9bfd e519 b518`), so `sudo package install <name>` needs no
trust prompt. The firmware needs the feature `package-slh-dsa-sha2-128s` to
verify this key.

`root_version` in this file is the version of `root.json` that the pinned key
signed. A new device then follows the later versions, also after a change of
the root key. When you change the pinned key, set the version that the new key
signed.

## Add files to a profile

`--root` together with `--bundle` adds the files of a directory to the seeded
image. The directory maps to `/`. Directories merge. A file that the profile
also contains stops the build, and the message gives its path in the image. Thus
`--root` cannot replace a seeded file.

```sh
cargo run -p xila-fs-image -- headless.img --bundle headless --bundles-dir bundles \
  --root ./root
```

The `image:headless-seed`, `image:esp32-2432s028r`, `image:wt32-sc01` and
`image:wt32-sc01-plus` tasks pass `--root` on, as they do with the options of the
next section.

An image from `--root` alone has no account directories and no account
initialization marker. The device can create the first account if the directory
has no trace of an account. A trace is a file in `/system/accounts/users` or
`/system/accounts/groups` other than `sudo`, or a home in `/users` that is not the
home of root or of a service.

## Other registries

A profile (`--bundle`) seeds the `xila` repository. Two options change this:

- `--repository <file>` adds a repository file. Repeat the option for each
  registry. The installer then needs no trust prompt for this registry.
- `--no-xila-repository` leaves out the `xila` repository.

```sh
cargo run -p xila-fs-image -- headless.img --bundle headless --bundles-dir bundles \
  --repository example.json --no-xila-repository
```

The file follows
[`repository.schema.json`](https://github.com/xila-project/package_manager/blob/main/schemas/repository.schema.json),
and its name is the field `name` with `.json`. For a registry that
`xila-package registry` made, this command writes the file:

```sh
printf '{"format_version":2,"name":"example","url":"https://packages.example.com","root_key":"%s","root_version":0,"index_version":0}\n' "$(jq -r '.root_keys[0].public_key' registry/root.json)" > example.json
```

`fs_image` checks each file with the decoder of the installer, which accepts an
HTTPS URL only. It refuses a file whose name does not agree with `name`, and two
repositories with the same name. A file named `xila.json` needs
`--no-xila-repository`. Both options need `--bundle`; without `--bundle`, put
the files in the `--root` directory itself.

The `image:headless-seed`, `image:esp32-2432s028r`, `image:wt32-sc01` and
`image:wt32-sc01-plus` tasks pass these options on. Give them after `--`, with a
path that is absolute or relative to the repository root:

```sh
mise run image:wt32-sc01-plus -- --repository example.json
```

Check that the firmware of the board supports the signature suite of the
registry. The hybrid suite needs the Cargo feature `package-slh-dsa-sha2-128s`.

## Space for the first use

An image that fits its partition can still leave too little space for its first
use. Then an application stops with `No space left` at its first start. Thus
each `image:` task of a board runs `first_start` on the new image, and stops if
the check fails:

```sh
cargo run -p xila-fs-image --bin first_start -- target/seed/wt32-sc01/storage.img
```

The program works on a copy of the raw image in memory. It uses the code of
Core for the first start, the first account and the directories that the first
launch of each application makes. An application takes 8 blocks of 4096 bytes
for them, and the first one of an account takes two more. At least 8 blocks must
then stay free, for the first save of two small files, each in a new directory:
two blocks for the directory, one for the file and one for the temporary copy.

Free blocks of the images of 2026-12-27:

| Image | Blocks | After the first account | After the first launch of each application |
| --- | ---: | ---: | ---: |
| `wt32-sc01` (2 applications) | 208 | 52 | 34 |
| `wt32-sc01-plus` (11 applications) | 992 | 458 | 368 |
| `wt32-sc01-plus-clock` (1 application) | 992 | 881 | 871 |
| `nano-33-ble` | 112 | 45 | 45 |
| `headless`, `esp32-s3-generic` | 240 | 173 | 173 |
| `headless`, `esp32-c6-generic` | 368 | 301 | 301 |
| `headless`, `esp32-generic` and `esp32-c3-generic` | 496 | 429 | 429 |
| `headless`, `raspberry-pi-pico-2-w` | 512 | 445 | 445 |

## Profile contents

Each application is seeded as a self-contained bundle at
`/applications/bundles/<package-id>/` (`.xila/manifest.json`, `executables/`,
`shortcuts/`, ...), exactly as an installed package. Bundle directories come
from either source:

- **Released bundles** (official images): `tools/prepare_seed.py` downloads the
  archives pinned in [`profiles/bundles.lock.json`](profiles/bundles.lock.json)
  (URL, version, SHA-256), verifies their identity, Xila version compatibility,
  file hashes and publisher signature against each entry's `publisher_key`,
  and extracts complete bundles. It also writes the origin record of each
  package. The image holds it in `/configuration/system/packages/installed/`, so
  `package upgrade --all` includes the seeded applications and accepts only their
  pinned keys.
- **Locally built guests** (Pages demos, Docker, development): translations are
  compiled into each guest, so locale-specific images bundle their own build with
  `tools/bundle_applications.sh <applications-source> <wasm-dir> <output>`, which
  runs `xila-package bundle build` (unsigned) with each application's
  `packaging/<app>.json` and descriptors under `executables/<app>/shortcuts/`.
  These bundles have no origin record.

Native applications are linked into the runtime; only their shortcuts
([`shortcuts/`](shortcuts)) are seeded, in
`/configuration/shared/applications/shortcuts/`.

Host-side population currently requires Linux or macOS. It opens source entries
relative to directory descriptors, rejecting symlink substitutions and FIFOs
even if the source tree changes during generation. Other native platforms can
consume the images published by CI.

Sizes must be multiples of 512 bytes and accommodate the MBR and LittleFS (at
least 1049600 bytes; populated bundles need more). Import accepts regular files
and directories with UTF-8 names, rejecting symlinks and special files. It uses
sorted traversal, zero timestamps, root ownership, directory/binary mode 0755
and other file mode 0644. Account directories and global application data and
configuration (`/data/applications`, `/configuration/applications`) are 0700;
applications keep their data per user. Repeating a build with identical
inputs and tool versions produces identical bytes; host file permissions and
modification times do not enter the image.

The native and browser profiles both contain Calculator, Clock, Digits, Hardware
Lab, Pixel Painter, Serpent, Story Writer, Synth, Text Editor, Tile Merge and
Weather. The browser profile also contains Dashboard, which shows simulated data there
([decision 0092](../../documentation/decisions/0092-show-dashboard-with-simulated-data-in-the-browser.md)). In the browser, Weather and `web_request` reach the network through the `fetch`-backed
`https_client` device, so they only work against servers that allow cross-origin requests.
Both include native application shortcuts. The `nano-33-ble` and `headless`
profiles seed the file system, the account initialization marker, the official
registry and the UTC time zone. The generic development boards use `headless`.
The `wt32-sc01` and `wt32-sc01-plus`
profiles share the Activity, File Manager, Settings and Terminal shortcuts and
seed the official registry. The Plus profile also includes the same eleven Wasm
applications. The classic `wt32-sc01` profile includes
Calculator and Digits. Each board task writes a raw 4096-byte-block LittleFS image to
`target/seed/<board>/storage.img` (`seed.img` for the Nano 33 BLE), sized to
the `storage` partition in the board's nanoflash layout
([`nano-33-ble`](../../examples/nano_33_ble/layout.toml), [`wt32-sc01`](../../examples/boards/wt32-sc01/layout.toml),
[`wt32-sc01-plus`](../../examples/boards/wt32-sc01-plus/layout.toml)).
Set `EMBEDDED_I18N_LOCALE=en`, `fr`, `es`, `de`, `pt-BR`, `it`, `pl`, `ja` or `zh-CN`
while building both guests and images. No passwords or random salts are included.
An explicit pending marker allows runtime account initialization to finish after
an interruption; existing saved credentials are preserved.

The `wt32-sc01-plus-clock` profile is a single-application WT32-SC01 Plus: only
the Clock bundle, the same native application shortcuts and registry, and
[`profiles/wt32-sc01-plus-clock-startup.json`](profiles/wt32-sc01-plus-clock-startup.json)
as `/configuration/system/startup.json`, so the board boots into the Clock
instead of the graphical shell (see
[the startup application](../../firmware/startup_application/README.md)).
Clock runs as the dedicated `clock` account. This account cannot log in or
use `sudo`. The runtime creates its private application directories on first use.
`fs_image` checks that file with the firmware's own parser. The other profiles
have no startup application.

`mise run image:native`, `mise run image:browser` and `mise run image:wt32-sc01-plus` seed the released bundles
(or `XILA_BUNDLES_DIR`, if set) and write `target/seed/<profile>/seed.img` (or `storage.img` for the
WT32-SC01 Plus). Set `XILA_IMAGE_PROFILE=wt32-sc01-plus-clock` for the Clock-only
WT32-SC01 Plus image, written to `target/seed/wt32-sc01-plus-clock/storage.img`.
These recipes replace only their
generated reference outputs, never a live runtime disk. Generated images are
ignored by Git. CI publishes localized reference images as artifacts, and serves
the matching browser image beside each localized runtime.

An image update does not upgrade existing installations. Application updates
are a separate workflow. The raw image can also be used as the source for a
whole-disk flashing operation on a target with matching geometry and layout;
flashing an existing disk replaces its data. MCU flashing and hardware startup
are not validated by this host/browser workflow.

## Design decisions

Design decisions that concern this crate:

- [0005.  Board portfolio: a small, deeply qualified reference set](../../documentation/decisions/0005-board-portfolio.md)
- [0006.  Repository layout: one driver crate per backend family](../../documentation/decisions/0006-repository-layout.md)
- [0007.  Seed images: raw MBR disk with one LittleFS partition](../../documentation/decisions/0007-seed-image-format.md)
- [0010.  CI installs native packages through mise; host tests use nextest](../../documentation/decisions/0010-ci-packages-and-nextest.md)
- [0012.  Official seed images contain released, signed application bundles](../../documentation/decisions/0012-seed-signed-bundles.md)
- [0085. Seed an origin record for each released application](../../documentation/decisions/0085-seed-package-origins.md)
- [0013.  CI and releases run only locked or tagged revisions](../../documentation/decisions/0013-locked-revisions-in-ci.md)
- [0035.  mold linker for host Linux builds](../../documentation/decisions/0035-mold-linker.md)
- [0063.  Verify hybrid package signatures on the WT32 boards](../../documentation/decisions/0063-verify-hybrid-signatures-on-wt32-boards.md)
