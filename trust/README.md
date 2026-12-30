# Development trust store

This directory holds the trust store of the WT32-SC01 Plus development
releases
([decision 0081](../documentation/decisions/0081-verified-https-in-wt32-sc01-plus-development-releases.md)).
The development release workflow builds the firmware with verified HTTPS and
seeds these anchors, so that the package installer can download from the
official registry. Ordinary continuous integration and the `release:*` tasks
do not use this directory.

- `anchor-publisher.public`: the 64 hexadecimal digits of the Ed25519 public
  key of the interim trust store publisher, generated on 2026-12-21. The
  development release passes it to the firmware build as
  `XILA_TLS_ANCHOR_PUBLIC_KEY`. The maintainer keeps the private seed
  offline. It is not a package, registry, root or firmware key.
- `anchors/`: the signed anchor files in the
  [Core trust store format](https://github.com/xila-project/core/tree/main/subsystems/network#trust-store).
  The image builder copies them to `/system/trust/anchors`. It refuses every
  other file name, so keep this README and all other files outside
  `anchors/`.

## Anchors

The set holds only the roots of the hosts that the package installer
contacts. Each root comes from the Mozilla root store (CCADB report
`IncludedCACertificateReportPEMCSV`, read on 2026-12-21, and Debian
`ca-certificates`), with the TLS trust bit. The chains were read with
`openssl s_client` on 2026-12-30.

| Host | Purpose | Current chain | Root anchor |
| --- | --- | --- | --- |
| `registry.xila.dev` | Registry `root.json`, `index.json` and entries | Let's Encrypt YR1, ISRG Root YR cross-signed by ISRG Root X1 | ISRG Root X1 |
| `xila-project.github.io` | Archives of the official packages | Let's Encrypt YR2, ISRG Root YR cross-signed by ISRG Root X1 | ISRG Root X1 |
| `github.com` | Archives of community packages in GitHub releases (first request, answered with a redirect) | Let's Encrypt YE2, ISRG Root YE cross-signed by ISRG Root X2, ISRG Root X2 cross-signed by ISRG Root X1 | ISRG Root X1 |
| `release-assets.githubusercontent.com` | Target of the GitHub release redirect | Let's Encrypt YR2, ISRG Root YR cross-signed by ISRG Root X1 | ISRG Root X1 |
| `objects.githubusercontent.com` | Earlier target of the GitHub release redirect | Let's Encrypt YR2, ISRG Root YR cross-signed by ISRG Root X1 | ISRG Root X1 |

| Root | SHA-256 fingerprint of the certificate | Key | Expires | Anchor file (SHA-256 of the subject) |
| --- | --- | --- | --- | --- |
| ISRG Root X1 | `96bcec06264976f37460779acf28c5a7cfe8a3c0aae11a8ffcee05c0bddf08c6` | RSA 4096 | 2035-06-04 | `bd4d0c449b6e9aa74dce4b9d68b0cd54c042bc67e6ffedc2ecf2bf8479c951d4` |
| Sectigo Public Server Authentication Root E46 | `c90f26f0fb1b4018b22227519b5ca2b53e2ca5b3be5cf18efe1bef47380c5383` | ECDSA P-384 | 2046-03-21 | `badf674747aa2b6e17eb410710b90d9b6fa7d6faaecfbe6b2cfde322e6ed78d5` |

- ISRG Root YR is not in the Mozilla root store on 2026-12-21. The Let's
  Encrypt servers send its certificate cross-signed by ISRG Root X1, so the
  device builds the path to ISRG Root X1. The cross-signed certificates of
  ISRG Root YR, Root YE and Root X2 expire on 2032-09-02.
- The path to ISRG Root X1 exists only when the server sends the
  cross-signed certificates, as in the default chains of Let's Encrypt. A
  server can select a shorter chain that ends at ISRG Root X2, Root YE or
  Root YR. The device then refuses the host until the set contains that root.
- No host in the table uses Sectigo Root E46 on 2026-12-30. `github.com` had
  a Sectigo certificate on 2026-12-21 and has a Let's Encrypt certificate
  that starts on 2026-12-27. Root E46 stays in the set for a return of
  `github.com` to Sectigo.
- A third-party package whose archive is on another host needs the root of
  that host. Without it, the installation fails. Nothing falls back to an
  unverified connection.

## Error messages

When the installer cannot authenticate a host, it prints one of these
messages. The texts are those of the English locale.

| Message | Cause | Action |
| --- | --- | --- |
| `package: response from <host> failed: Permission denied` | No anchor in `/system/trust/anchors` validates the certificate chain of `<host>`. For example, the set does not contain the root of the host. An anchor file with an invalid signature and an expired certificate give the same message. | Compare `<host>` with the table above. Add its root to the set (see "Update the anchors"). |
| `package: response from <host> failed: Invalid state for operation` | The clock has no valid network time. The log contains `TLS: failed to get current time`. | Connect the board to a network that reaches its time server, wait for the synchronization and try again. |
| `package: response from <host> failed: Invalid state for operation` | The network time is before the lower limit that a verified certificate gave. The log contains `TLS: the network time` and `is before the limit`. | Correct the time server first. If the limit is in the future, remove `/system/trust/minimum_time` as root and restart the board. |

The message starts with `response from`, because the HTTPS device accepts the
request first and reports the TLS error on the next read. A host without an
anchor adds no `TLS:` line to the log.

## Update the anchors

Build the `xila-package` command line of the package_manager commit that
`Cargo.lock` locks with `mise run setup:xila-package`. It writes
`target/tools/xila-package-<revision>/bin/xila-package`.

1. Put the DER certificates of the roots in a new directory, one `.der`
   file for each root.
2. Make the unsigned files:
   `xila-package anchors build <certificate directory> <unsigned directory>`.
3. The maintainer signs them with the offline seed:
   `xila-package anchors sign <unsigned directory> <signed directory> --signing-key <seed file>`.
4. Replace the files of `anchors/` with the files of the signed directory.
5. Run `mise run check:trust-anchors`. It runs
   `xila-package anchors verify trust/anchors --public-key trust/anchor-publisher.public`.
6. Update the tables above.
