# 0064. Seed Story Writer in the browser and native images

- Status: Accepted
- Date: 2026-12-15
- Source: Recorded (https://github.com/xila-project/applications/issues/512)
- Crates: `xila-wasm-example`, `xila-native-example`, `xila-fs-image`
- Review trigger: the browser downloads the applications from the registry instead of the seed image, the seed download size matters on slow links, the model moves to a larger one, or a browser device shows that the portable kernels are too slow for Story Writer

## Context

Story Writer (`dev.xila.story-writer`, Applications issue 512) runs the language model stories260K through the loader node `/devices/nn/cpu`. Decision 0062 added the states and the operators that the model needs, and seeded Story Writer on the WT32-SC01 Plus. The website shows Xila with the browser example (`https://platforms.xila.dev/`). The browser seed image did not contain Story Writer.

The browser and native examples already enable the Cargo feature `neural-network`. In `xila-drivers-shared`, this feature enables `neural-network-core`, `neural-network-all-ops` and `neural-network-states`. The feature `nanoglia/all-ops` includes all 20 operators that `neural-network-language-model` lists. The browser loader limit is 2 MiB and the native loader limit is 4 MiB. The model file is 506,768 bytes. So both examples can run the model without a change in Rust code.

The website build compiles the guests from the Applications revision that `Cargo.lock` locks (`ci:locked-revisions`). The revision before this decision did not contain Story Writer.

## Decision

The browser and native profiles seed Story Writer, as the WT32-SC01 Plus profile does. The two examples get no new Cargo feature, because `neural-network` already holds the states and all operators. The board feature `neural-network-language-model` exists because a board selects single operators and a smaller loader limit to save flash memory (decision 0062). A browser has no flash limit.

`Cargo.lock` locks Applications at `5b9b64bd`, the first revision with the Story Writer package, and `package_manager` at `5c3c1916`. The build of the guests (`ci:build-applications`, `ci:integration-build-applications`) and `tools/optimize_wasm.sh` include `xila-story-writer`. `tools/bundle_applications.sh` packages it with the data files of the package, because both profile files list it.

## Impact on the design priorities

Measured on 2026-12-15 with the pinned Rust 1.100.0 toolchain.

- RAM: the model needs about 850 KB of memory while it is open (decision 0062). The browser allocates this memory only while Story Writer runs. A guest that does not open the model does not use it.
- Flash memory: the browser Wasm file (`cargo build --release -p xila-wasm-example --target wasm32-unknown-unknown`) grows from 8,165,055 to 8,165,130 bytes (+75 bytes). The growth comes from the repin of Applications and not from Story Writer: no Story Writer code is linked into the browser runtime. The browser has no size budget in `tools/ci/size_budgets.toml`.
- Image: the browser seed image is a 16 MiB MBR disk with a LittleFS partition of 30,720 blocks of 512 bytes. The used space grows from 1,543 blocks (790,016 bytes) to 2,695 blocks (1,379,840 bytes), +589,824 bytes. The partition keeps 14,348,800 bytes free. The seed image that the browser downloads at each page load grows from 450,061 to 764,994 bytes after `gzip -9` (+314,933 bytes). The Story Writer package holds the model (506,768 bytes), the tokenizer, the licence, the guest (49,940 bytes), the manifest and the signature.
  The website build seeds the image from locally built bundles of the locale, not from the released bundles. For the English locale (`pages:build` steps run by hand), the used space grows from 1,894 blocks (969,728 bytes) to 3,096 blocks (1,585,152 bytes), +615,424 bytes, and the `gzip -9` size grows from 465,897 to 783,614 bytes (+317,717 bytes). Both measurements use the same locally built bundles, with and without Story Writer.
- CPU time: nanoglia runs the model with its portable kernels. On 2026-12-15, the browser build of this change (preview browser, English locale, new in-memory disk) started Story Writer from the desk and wrote a story from the prompt `Once upon a time`. The application reported `Finished: 124 tokens, 1 ms per token`. The machine was a development computer. Slower devices are not measured.
- Security and stability: the guest comes from the signed package with the pinned publisher key. The loader limit still bounds the staged model.
- Maintainability: a few lines in the profiles, the build lists and the tests. The profiles of the browser, the native runtime and the WT32-SC01 Plus hold the same ten applications again, so the test of the Plus profile compares them directly.

## Alternatives that were rejected

- Add the Cargo feature `neural-network-language-model` to the examples: it adds no code, because `all-ops` includes the operators.
- Install Story Writer from the registry after boot: the seeded repository pins the old root key (platforms#504), so a fresh disk could not verify the package. This does not change the seed.
- Seed Story Writer in the browser only: the native image would then differ from the browser image without a reason. The change is the same few lines.

## Consequences

The next successful run of the `CI` workflow on `main` starts the `Browser demonstrations` workflow (`.github/workflows/demo.yml`), which builds the nine locales and deploys them. Existing disks keep their installed applications. A new in-memory disk or a new saved disk gets Story Writer.

## References

- https://github.com/xila-project/applications/issues/512.
- Decision 0062 and decision 0008.
- `tools/fs_image/README.md` and `examples/wasm/README.md`.
