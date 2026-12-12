# Prepare a pinned application artifact

`xila-prepare-applications ARCHIVE SHA256 NAME VERSION OUTPUT_DIR [PUBLIC_KEY]` verifies an archive against the supplied lowercase SHA-256, checks its package identity and version, requires `wasm32-wasip1`, checks that its declared `xila_version` is compatible with the Core version compiled into the tool, and validates every bundled Wasm executable with exactly the WebAssembly proposals the Xila host engine accepts (custom page sizes enabled, memory64 and SIMD disabled). Every archive entry is checked with `xila-package-reader`; with `PUBLIC_KEY` the publisher signature is required too. `PUBLIC_KEY` is the canonical `<suite>:<base64>` text form of the Applications `packaging/public-keys.json`, for example `ed25519:<base64>` or `ed25519+slh-dsa-sha2-128s:<base64>`, decoded and checked by the package_manager reader. Signatures without a suite byte are refused. It then extracts the **complete bundle** (`.xila/manifest.json`, `.xila/manifest.sig` when signed, and every declared file) into `OUTPUT_DIR`, which must not exist. A valid module and compatible Xila version do not prove that every import is supported by a particular runtime.

To prepare an entire seed profile, `tools/prepare_seed.py` reads a JSON lockfile (default [`tools/fs_image/profiles/bundles.lock.json`](../fs_image/profiles/bundles.lock.json)) with an entry per application, for example:

```json
{
  "applications": {
    "clock": {
      "name": "dev.xila.clock",
      "version": "<release version>",
      "url": "https://github.com/xila-project/applications/releases/download/xila.clock-v<release version>/dev.xila.clock-<release version>-wasm32-wasip1.xpk",
      "sha256": "<64 lowercase hex characters>",
      "publisher_key": "<suite>:<base64 public key>"
    }
  }
}
```

Use `"archive": "<path relative to the lockfile>"` instead of `url` for a local archive; Each release URL must use HTTPS and its entry must pin the trusted key for that archive. Local unsigned test archives can omit the publisher key. Build `xila-prepare-applications`, then run `python3 tools/prepare_seed.py --profile native --output bundles --tool target/debug/xila-prepare-applications` and pass the directory to `xila-fs-image --bundle native --bundles-dir bundles`. Use `--profile browser` and `--bundle wasm` for the browser set. The signature proves which key signed a bundle; whether to trust that key is decided by the pinned `publisher_key` (see `xila-project/registry`).

## Design decisions

Design decisions that concern this crate:

- [0005.  Board portfolio: a small, deeply qualified reference set](../../documentation/decisions/0005-board-portfolio.md)
- [0006.  Repository layout: one driver crate per backend family](../../documentation/decisions/0006-repository-layout.md)
- [0010.  CI installs native packages through mise; host tests use nextest](../../documentation/decisions/0010-ci-packages-and-nextest.md)
- [0012.  Official seed images contain released, signed application bundles](../../documentation/decisions/0012-seed-signed-bundles.md)
- [0013.  CI and releases run only locked or tagged revisions](../../documentation/decisions/0013-locked-revisions-in-ci.md)
- [0035.  mold linker for host Linux builds](../../documentation/decisions/0035-mold-linker.md)
