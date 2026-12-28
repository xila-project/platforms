# 0079. Build verified HTTPS on the WT32-SC01 Plus when a publisher key is set

- Status: Accepted (supersedes the HTTPS section of 0023)
- Date: 2026-12-20
- Source: Recorded in [platforms#186](https://github.com/xila-project/platforms/issues/186) and [platforms#432](https://github.com/xila-project/platforms/issues/432)
- Crates: `xila-firmware-espressif`, `xila-board-wt32-sc01-plus`
- Review trigger: the release workflow gets the official trust store publisher key, Espressif Rust fixes the literal loads of platforms#432, or an image exceeds the budget of decision 0041.

## Context

The package installer needs verified HTTPS to download registry entries and
archives. Layout revision 2 provides two 6 MiB slots (0073). The image with
the HTTPS client fits.

The firmware mounts `/devices/network/https_client` only with the trust store
publisher key (`XILA_TLS_ANCHOR_PUBLIC_KEY`), which is set at build time. The
release workflow does not have the official key yet (platforms#186). Before
this decision, a build without the key still linked the client, Rustls and
WebPKI, because the mount was in an `async` function: 890,128 bytes of image
and 2,168 bytes of static RAM that the firmware can never use.

Espressif Rust 1.100.0.0 also generates incorrect loads in the Rustls
handshake parser without an error (platforms#432). The workaround,
`-C llvm-args=-combiner-disabled` on the final binary, changes the code of the
whole binary and costs flash.

## Decision

Enable `transport_layer_security` in the board defaults, and build the client
only when the build has a publisher key:

- The build scripts of `xila-firmware-espressif` and of the board emit the
  `xila_https_client` configuration only when the feature is on and
  `XILA_TLS_ANCHOR_PUBLIC_KEY` is not empty. The mount, Rustls and the
  smaller heap of the USB human interface variant depend on it.
- Without the key, the build prints a Cargo warning that verified HTTPS is
  not built. The image has no Rustls, WebPKI or HTTPS device code.
- A key that is not 64 hexadecimal digits stops the build. The firmware
  still checks the Ed25519 point at boot.
- `tools/dev/build_espressif_image.sh` passes the compiler workaround and
  sets `XILA_XTENSA_COMBINER_DISABLED=1` only for a Plus build with the
  feature and the key, and unsets a value from the caller first. On Xtensa,
  the firmware build script, which emits the configuration, refuses a build
  with the client without that variable. A direct Cargo build cannot
  produce the incorrect parser, whichever feature spelling it uses.
- The literal load check builds the client with a check public key. Its
  private key was deleted after generation. The check writes
  `wt32-sc01-plus-literal-loads.elf`, not the firmware of
  `build:wt32-sc01-plus`. Continuous integration also runs the stack frame
  check on it. `check:wt32-sc01-plus-release-literal-loads` checks the
  features and the key that continuous integration and the releases build
  for incorrect loads. It builds without debug information, like the other
  literal load checks, because with debug information the check exceeds the
  time limit of a CI job. Debug information changes the generated code, so
  this check does not cover the exact released machine code.
- On 2026-12-20 (Platforms `9769e388`, Core `161f9342`, the release features,
  no key, `SOURCE_DATE_EPOCH` fixed), the literal load check of the release
  build with debug information passed: 8,023 functions, no incorrect load.
  Its `.text`, `.rodata` and `.rwtext` were identical to those of the release
  build, and `.data` differed only in the embedded commit identifier. It
  took 44 minutes with two Cargo jobs. The same check without debug
  information checked 8,021 functions, and its `.text` was 15,242 bytes
  smaller.

Use the package verifier of package_manager#148. It reads the signature in
place. Remove the stack exception for the old verifier.

## Impact on the design priorities

A build without the key, for example the image of a tagged release, has no
TLS code: its ELF has no `rustls`, `webpki`, `HttpsClientDevice` or
`network::tls` symbol. Its image differs from the image without the feature
by a few KiB in either direction. The sign depends on the inlining of
link-time optimization: with the release profile the build without the key
was 6,864 bytes smaller, and without debug information it was 12,736 bytes
larger. Both measured on 2026-12-20 on Platforms `3bc8f617`, Core
`161f9342`, the release features and the same `SOURCE_DATE_EPOCH`, with
`profile.release-embedded.debug` on and off. It is not a code cost of the
client.

Measured on 2026-12-20, platforms#598, Core `161f9342`, WAMR classic,
`release-embedded` (the profile that CI measures), the release features
(defaults and `development_transfer`), the same `SOURCE_DATE_EPOCH`.
`.rwtext` is the code in internal RAM. The main stack is the internal RAM
that remains after static data, `.rwtext` and the heap:

| Build | Application bytes | Static RAM bytes | `.rwtext` bytes | Main stack bytes |
| --- | ---: | ---: | ---: | ---: |
| `main` at `9fffd2a6` (HTTPS off) | 2,918,320 | 241,268 | | |
| Without the key | 2,914,336 | 241,268 | 47,536 | 51,920 |
| Without `transport_layer_security` | 2,921,200 | 241,300 | | |
| With a key and the compiler workaround | 3,814,288 | 243,444 | 51,360 | 45,928 |

The build with the key needs 899,952 bytes of flash, 2,176 bytes of static
RAM and 3,824 bytes of `.rwtext` more than the build without the key. The
compiler option also makes the code in internal RAM larger. Together they
reduce the main stack of the default variant by 5,992 bytes (11.5 %). It
stays above the 40 KiB minimum of the board linker script, and the stack
frame check passes. The image leaves 2,477,168 bytes free in each 6 MiB
slot. The difference between `main` and the build without the key also
contains the smaller package verifier of package_manager#148.

Core's `network/transport_layer_security` feature also costs heap in a build
without the key. The network manager, which the firmware allocates once,
holds `OnceLock<tls::Service>`: 312 bytes of its 368 bytes. Each TCP socket
context and each retired socket holds an 8-byte TLS slot. Measured from the
DWARF of the build without the key.
[core#1320](https://github.com/xila-project/core/issues/1320) proposes to
store the service behind a pointer.

The earlier measurements of the client, on 2026-12-20, Platforms `3e551088`,
Core `161f9342`, WAMR classic, `release-embedded`, a test publisher key,
without `development_transfer`:

| Build | Application bytes | Static RAM bytes |
| --- | ---: | ---: |
| Without HTTPS | 2,845,584 | 240,980 |
| With HTTPS and incorrect loads | 3,211,152 | 243,164 |
| With HTTPS and the compiler workaround | 3,741,312 | 243,164 |

The workaround costs 530,160 bytes of flash and no static RAM. Its effect on
the speed of the code outside TLS is not measured. With the key, the USB
human interface variant reserves 4 KiB less internal heap to keep 40 KiB for
the main stack. Execution time and peak heap use on the board are not
measured.

## Limitations

A build with the key is not ready for a release:

- No tool signs anchor files yet
  ([package_manager#130](https://github.com/xila-project/package_manager/issues/130)).
- Network time is not authenticated
  ([core#1008](https://github.com/xila-project/core/issues/1008)). An
  attacker on the network path can move the validation time into the
  validity period of a certificate. The client only rejects a time before
  the firmware build date or before the latest time it has seen.
- The build uses WebPKI `0.104.0-alpha.9`. A release needs a stable WebPKI
  with both Key Usage checks
  ([core#1011](https://github.com/xila-project/core/issues/1011)).
- The release workflow has no official publisher key and no signed anchors
  (platforms#186).

## Alternatives that were rejected

- Keep `transport_layer_security` off by default until the release workflow
  has the key. The key condition gives the same image to builds without the
  key and lets a developer build the client with the key alone.
- Change only the Rustls optimization level. Both `"s"` and `2` still
  produce incorrect loads.
- Raise the 20,480-byte stack exception. With HTTPS, the previous verifier
  uses 21,136 bytes. The updated verifier passes the normal check.
- Use the registry root key as the trust store publisher key. The two keys
  have separate roles.

## Consequences

The feature alone cannot establish trust. With the key, the board requires
signed anchors and network time before it accepts a server certificate. The
check key must never enter release images.

Since 2026-12-28, continuous integration measures the image with the client,
and the budgets of decision 0041 are for this image
([decision 0081](0081-verified-https-in-wt32-sc01-plus-development-releases.md)).
The image without the key is smaller, so the budgets also cover it. Remove the
compiler option when the literal load check passes without it on a fixed
toolchain, and measure both budgets again.

## References

- [Publisher key and verified HTTPS](https://github.com/xila-project/platforms/issues/186)
- [Compiler fault and removal condition](https://github.com/xila-project/platforms/issues/432)
- [Trust store publication](https://github.com/xila-project/package_manager/issues/130)
- [Verifier stack use](https://github.com/xila-project/package_manager/issues/145)
- [Network time authentication](https://github.com/xila-project/core/issues/1008)
- [TLS service behind a pointer](https://github.com/xila-project/core/issues/1320)
- [WebPKI release requirement](https://github.com/xila-project/core/issues/1011)
