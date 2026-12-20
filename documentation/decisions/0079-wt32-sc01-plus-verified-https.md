# 0079. Build verified HTTPS on the WT32-SC01 Plus

- Status: Proposed (supersedes the HTTPS default of 0023)
- Date: 2026-12-20
- Source: Recorded in [platforms#186](https://github.com/xila-project/platforms/issues/186)
- Crates: `xila-board-wt32-sc01-plus`
- Review trigger: Espressif Rust fixes the literal loads in platforms#432, or an image exceeds the budget of decision 0041.

## Context

The package installer needs verified HTTPS to download registry entries and
archives. Layout revision 2 provides two 6 MiB slots (0073). The image fits.
Espressif Rust 1.100.0.0 can still generate incorrect loads in the Rustls
handshake parser. The compiler does not report an error.

## Decision

Enable `transport_layer_security` in the board defaults. Keep the Cargo
feature so a build can omit the client. Disable the LLVM directed acyclic
graph combiner during code generation for the final Plus binary with HTTPS.
Link-time optimization generates the parser there. Keep the literal load
check. Run it with a test publisher public key so it includes the mount path.

Use the package verifier of package_manager#148. It reads the signature in
place. Remove the stack exception for the old verifier.

## Impact on the design priorities

On 2026-12-20, Platforms `3e551088`, Core `161f9342`, WAMR classic,
`release-embedded`, test publisher public key, without `development_transfer`:

| Build | Application bytes | Static RAM bytes |
| --- | ---: | ---: |
| Without HTTPS | 2,845,584 | 240,980 |
| With HTTPS and incorrect loads | 3,211,152 | 243,164 |
| With HTTPS and the compiler workaround | 3,741,312 | 243,164 |

The workaround costs 530,160 bytes of flash and no additional static RAM.
With the updated verifier on Platforms `cf9b51b8`, the default image uses
3,732,480 bytes of flash and 243,172 bytes of static RAM with a test key.
The release configuration adds `development_transfer`. It uses 3,800,224
bytes of flash and 243,420 bytes of static RAM. Each slot has 2,491,232
bytes free. Execution time and peak heap use on the board remain unmeasured.

## Alternatives that were rejected

- Change only the Rustls optimization level. Both `"s"` and `2` still
  produce incorrect loads.
- Raise the 20,480-byte stack exception. With HTTPS, the previous verifier
  uses 21,136 bytes. The updated verifier passes the normal check.
- Use the registry root key as the trust store publisher key. The two
  keys have separate roles.

## Consequences

The feature alone cannot establish trust. The board mounts the HTTPS client
only with a valid publisher public key. It requires signed anchors and
network time before it accepts a server certificate. The release needs an
approved publisher key and signed anchors before deployment. The check key
must never enter release images.

Remove the compiler option when the literal load check passes without it
on a fixed toolchain. Measure both budgets again at that time.

## References

- [Compiler fault and removal condition](https://github.com/xila-project/platforms/issues/432)
- [Trust store publication](https://github.com/xila-project/package_manager/issues/130)
- [Verifier stack use](https://github.com/xila-project/package_manager/issues/145)
- [WebPKI release requirement](https://github.com/xila-project/core/issues/1011)
