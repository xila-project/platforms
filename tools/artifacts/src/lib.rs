use tar_no_std::TarArchiveRef;
use xila_package_manifest::SuitePublicKey;
use xila_package_manifest::{
    MANIFEST_PATH, ORIGIN_FORMAT_VERSION, ORIGIN_SCHEMA_URL, Origin, PackageKey, SIGNATURE_PATH,
    XilaVersion, encode_origin,
};
use xila_package_verification::ContentVerifier;

/// The Xila version of the Core revision compiled into this tool.
pub const RUNNING_XILA_VERSION: XilaVersion =
    XilaVersion::new(xila_version::RUNNING.major, xila_version::RUNNING.minor);

/// One file of an extracted bundle, at its bundle-relative path.
pub struct BundleFile {
    pub path: String,
    pub bytes: Vec<u8>,
}

/// Verify a released archive against a pinned digest, identity and the running
/// Xila version (and its publisher signature when `publisher` is given), then
/// return every file of the bundle it contains: `.xila/manifest.json`,
/// `.xila/manifest.sig` when signed, and each declared payload. Extracting them
/// yields a ready bundle.
pub fn prepare(
    bytes: &[u8],
    name: &str,
    version: &str,
    digest: [u8; 32],
    publisher: Option<&SuitePublicKey>,
) -> Result<Vec<BundleFile>, &'static str> {
    let mut verifier =
        ContentVerifier::new(bytes.len() as u64, digest).map_err(|_| "invalid size")?;
    verifier.update(bytes).map_err(|_| "invalid archive size")?;
    verifier.verify().map_err(|_| "archive checksum mismatch")?;
    // Both paths check every declared file's size and SHA-256.
    let manifest = match publisher {
        Some(key) => xila_package_reader::verify_signed(bytes, key)
            .map_err(|_| "invalid package or publisher signature")?,
        None => xila_package_reader::inspect_unsigned(bytes).map_err(|_| "invalid package")?,
    };
    if manifest.name != name || manifest.version != version || manifest.target != "wasm32-wasip1" {
        return Err("package is incompatible");
    }
    if !xila_package_manifest::compatible(manifest.xila_version, RUNNING_XILA_VERSION) {
        return Err("package requires a Xila version incompatible with this runtime");
    }
    let archive = TarArchiveRef::new(bytes).map_err(|_| "invalid archive")?;
    let mut files = Vec::new();
    for entry in archive.entries() {
        let path = entry.filename();
        let path = path.as_str().map_err(|_| "invalid archive path")?;
        let declared = path == MANIFEST_PATH
            || path == SIGNATURE_PATH
            || manifest.files.iter().any(|file| file.path == path);
        if !declared {
            return Err("archive contains an undeclared file");
        }
        if files.iter().any(|file: &BundleFile| file.path == path) {
            return Err("archive contains a duplicate file");
        }
        files.push(BundleFile {
            path: path.into(),
            bytes: entry.data().to_vec(),
        });
    }
    let mut executables = files
        .iter()
        .filter(|file| {
            xila_package_manifest::is_bundle_executable(&file.path) && file.path.ends_with(".wasm")
        })
        .peekable();
    if executables.peek().is_none() {
        return Err("package contains no bundled WASI executable");
    }
    // Exactly the proposals the Xila host engine accepts in its default build
    // (executables/wasm/src/host/engine.rs), so a bundle is refused here when
    // the engine would refuse it. Floating-point types are core Wasm, not a
    // proposal. Custom page sizes are needed by guests linked with 1-byte
    // pages; memory64 is only accepted by the engine's memory_64 build.
    let features = wasmparser::WasmFeatures::FLOATS
        | wasmparser::WasmFeatures::MUTABLE_GLOBAL
        | wasmparser::WasmFeatures::SIGN_EXTENSION
        | wasmparser::WasmFeatures::SATURATING_FLOAT_TO_INT
        | wasmparser::WasmFeatures::MULTI_VALUE
        | wasmparser::WasmFeatures::BULK_MEMORY
        | wasmparser::WasmFeatures::REFERENCE_TYPES
        | wasmparser::WasmFeatures::TAIL_CALL
        | wasmparser::WasmFeatures::EXTENDED_CONST
        | wasmparser::WasmFeatures::CUSTOM_PAGE_SIZES;
    for executable in executables {
        wasmparser::Validator::new_with_features(features)
            .validate_all(&executable.bytes)
            .map_err(|_| "invalid or incompatible Wasm module")?;
    }
    Ok(files)
}

/// Encode the record that the package installer keeps for a package that it
/// installed from `repository`: the archive and the pinned package key. The
/// archive must be the one that [`prepare`] accepted with `publisher`.
pub fn origin(
    name: &str,
    version: &str,
    archive_sha256: &str,
    publisher: &SuitePublicKey,
    generation: u32,
    repository: &str,
) -> Result<String, &'static str> {
    let package_key =
        PackageKey::new(generation, publisher).map_err(|_| "invalid package key generation")?;
    encode_origin(&Origin {
        schema: Some(ORIGIN_SCHEMA_URL.into()),
        format_version: ORIGIN_FORMAT_VERSION,
        repository: Some(repository.into()),
        name: name.into(),
        version: version.into(),
        archive_sha256: archive_sha256.into(),
        previous_version: None,
        previous_archive_sha256: None,
        package_key: Some(package_key),
    })
    .map_err(|_| "invalid package origin")
}

#[cfg(test)]
mod tests {
    use super::{RUNNING_XILA_VERSION, origin, prepare};
    use ed25519_dalek::{Signer, SigningKey};
    use xila_package_manifest::{
        FORMAT_VERSION, Manifest, ManifestFile, SCHEMA_URL, SIGNED_DOMAIN, Suite, SuitePublicKey,
        XilaVersion,
    };
    use xila_package_writer::{SourceFile, write_package};

    const PACKAGE: &str = "dev.xila.clock";
    const WASM: &[u8] = b"\0asm\x01\0\0\0";
    const SHORTCUT: &[u8] = br#"{"name":"Clock"}"#;
    const ALTERNATE: &[u8] = br#"{"name":"Alternate clock"}"#;

    fn sha256(bytes: &[u8]) -> [u8; 32] {
        let mut hash = xila_package_verification::Sha256Verifier::new();
        hash.update(bytes).unwrap();
        hash.finalize().unwrap()
    }

    fn hex(bytes: &[u8]) -> String {
        sha256(bytes).iter().map(|b| format!("{b:02x}")).collect()
    }

    fn manifest(target: &str, xila_version: XilaVersion, payload: &[u8]) -> Manifest {
        Manifest {
            schema: Some(SCHEMA_URL.into()),
            format_version: FORMAT_VERSION,
            name: PACKAGE.into(),
            version: "1.0.0".into(),
            target: target.into(),
            xila_version,
            capabilities: vec![],
            files: vec![
                ManifestFile {
                    path: "executables/clock.wasm".into(),
                    size: payload.len() as u64,
                    sha256: hex(payload),
                },
                ManifestFile {
                    path: "shortcuts/alternate.json".into(),
                    size: ALTERNATE.len() as u64,
                    sha256: hex(ALTERNATE),
                },
                ManifestFile {
                    path: "shortcuts/main.json".into(),
                    size: SHORTCUT.len() as u64,
                    sha256: hex(SHORTCUT),
                },
            ],
            metadata: None,
        }
    }

    fn package_for_xila(
        target: &str,
        xila_version: XilaVersion,
        payload: &[u8],
        signer: Option<&SigningKey>,
    ) -> Vec<u8> {
        let manifest = manifest(target, xila_version, payload);
        let signature = signer.map(|signer| {
            let raw = xila_package_manifest::encode(&manifest).unwrap();
            let message =
                xila_package_manifest::signed_message(SIGNED_DOMAIN, &key(signer), raw.as_bytes())
                    .unwrap();
            let mut signature = vec![Suite::Ed25519 as u8];
            signature.extend_from_slice(&signer.sign(&message).to_bytes());
            signature
        });
        let mut archive = Vec::new();
        write_package(
            &mut archive,
            &manifest,
            &[
                SourceFile {
                    path: "executables/clock.wasm",
                    bytes: payload,
                },
                SourceFile {
                    path: "shortcuts/alternate.json",
                    bytes: ALTERNATE,
                },
                SourceFile {
                    path: "shortcuts/main.json",
                    bytes: SHORTCUT,
                },
            ],
            signature.as_deref(),
        )
        .unwrap();
        archive
    }

    fn key(signer: &SigningKey) -> SuitePublicKey {
        SuitePublicKey::from_ed25519(&signer.verifying_key().to_bytes())
    }

    fn package(target: &str, payload: &[u8], signer: Option<&SigningKey>) -> Vec<u8> {
        package_for_xila(target, RUNNING_XILA_VERSION, payload, signer)
    }

    #[test]
    fn extracts_the_complete_bundle() {
        let bytes = package("wasm32-wasip1", WASM, None);
        let files = prepare(&bytes, PACKAGE, "1.0.0", sha256(&bytes), None).unwrap();
        let paths: Vec<_> = files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                ".xila/manifest.json",
                "executables/clock.wasm",
                "shortcuts/alternate.json",
                "shortcuts/main.json"
            ]
        );
        assert_eq!(files[1].bytes, WASM);
        assert_eq!(files[2].bytes, ALTERNATE);
        assert_eq!(files[3].bytes, SHORTCUT);
    }

    #[test]
    fn accepts_byte_and_default_pages_but_not_memory64() {
        // (memory 1 (pagesize 1)), (memory 1) and (memory i64 1).
        let byte_pages: &[u8] = b"\0asm\x01\0\0\0\x05\x04\x01\x08\x01\x00";
        let default_pages: &[u8] = b"\0asm\x01\0\0\0\x05\x03\x01\x00\x01";
        let memory64: &[u8] = b"\0asm\x01\0\0\0\x05\x03\x01\x04\x01";
        // (type (func (result f32))): core floating-point types.
        let float_type: &[u8] = b"\0asm\x01\0\0\0\x01\x05\x01\x60\x00\x01\x7d";
        for (payload, valid) in [
            (byte_pages, true),
            (default_pages, true),
            (float_type, true),
            (memory64, false),
        ] {
            let bytes = package("wasm32-wasip1", payload, None);
            let result = prepare(&bytes, PACKAGE, "1.0.0", sha256(&bytes), None);
            assert_eq!(result.is_ok(), valid, "{payload:?}");
        }
    }

    #[test]
    fn rejects_proposals_the_host_engine_does_not_accept() {
        // (memory 1) (memory 1): multi-memory.
        let two_memories: &[u8] = b"\0asm\x01\0\0\0\x05\x05\x02\x00\x01\x00\x01";
        // (type (func (result v128))): SIMD.
        let simd_type: &[u8] = b"\0asm\x01\0\0\0\x01\x05\x01\x60\x00\x01\x7b";
        for payload in [two_memories, simd_type] {
            let bytes = package("wasm32-wasip1", payload, None);
            let result = prepare(&bytes, PACKAGE, "1.0.0", sha256(&bytes), None);
            assert!(result.is_err(), "{payload:?}");
        }
    }

    #[test]
    fn verifies_the_publisher_signature_when_requested() {
        let signer = SigningKey::from_bytes(&[7; 32]);
        let other = SigningKey::from_bytes(&[8; 32]);
        let signed = package("wasm32-wasip1", WASM, Some(&signer));
        let digest = sha256(&signed);
        let files = prepare(&signed, PACKAGE, "1.0.0", digest, Some(&key(&signer))).unwrap();
        assert!(files.iter().any(|file| file.path == ".xila/manifest.sig"));
        assert!(prepare(&signed, PACKAGE, "1.0.0", digest, Some(&key(&other))).is_err());
        let unsigned = package("wasm32-wasip1", WASM, None);
        assert!(
            prepare(
                &unsigned,
                PACKAGE,
                "1.0.0",
                sha256(&unsigned),
                Some(&key(&signer))
            )
            .is_err()
        );
    }

    #[test]
    fn records_the_origin_that_the_installer_reads() {
        let signer = SigningKey::from_bytes(&[7; 32]);
        let archive = package("wasm32-wasip1", WASM, Some(&signer));
        let record = |generation, repository| {
            origin(
                PACKAGE,
                "1.0.0",
                &hex(&archive),
                &key(&signer),
                generation,
                repository,
            )
        };
        let text = record(2, "xila").unwrap();
        let decoded = xila_package_manifest::decode_origin(text.as_bytes()).unwrap();
        assert_eq!(decoded.name, PACKAGE);
        assert_eq!(decoded.version, "1.0.0");
        assert_eq!(decoded.archive_sha256, hex(&archive));
        assert_eq!(decoded.repository.as_deref(), Some("xila"));
        let pinned = decoded.package_key.unwrap();
        assert_eq!(pinned.generation, 2);
        assert_eq!(pinned.public_key_bytes().unwrap(), key(&signer));
        assert!(record(0, "xila").is_err());
        assert!(record(1, "../xila").is_err());
    }

    #[test]
    fn rejects_a_signature_from_another_suite() {
        // A hybrid key never accepts an Ed25519-only signature, even when the
        // Ed25519 component matches (xila-project/package_manager#123).
        let signer = SigningKey::from_bytes(&[7; 32]);
        let mut payload = [0; 64];
        payload[..32].copy_from_slice(&signer.verifying_key().to_bytes());
        payload[32..].fill(9);
        let hybrid = SuitePublicKey::from_payload(Suite::Ed25519SlhDsaSha2_128s, &payload).unwrap();
        let signed = package("wasm32-wasip1", WASM, Some(&signer));
        assert!(prepare(&signed, PACKAGE, "1.0.0", sha256(&signed), Some(&hybrid)).is_err());
    }

    #[test]
    fn verifies_identity_target_xila_version_and_integrity_before_extracting() {
        let bytes = package("wasm32-wasip1", WASM, None);
        let expected = sha256(&bytes);
        assert!(prepare(&bytes, PACKAGE, "1.0.0", expected, None).is_ok());
        assert!(prepare(&bytes, "dev.xila.other", "1.0.0", expected, None).is_err());
        assert!(prepare(&bytes, PACKAGE, "2.0.0", expected, None).is_err());
        for incompatible in [
            XilaVersion::new(
                RUNNING_XILA_VERSION.major,
                RUNNING_XILA_VERSION.minor.wrapping_add(1),
            ),
            XilaVersion::new(
                RUNNING_XILA_VERSION.major.wrapping_add(1),
                RUNNING_XILA_VERSION.minor,
            ),
        ] {
            let future = package_for_xila("wasm32-wasip1", incompatible, WASM, None);
            assert_eq!(
                prepare(&future, PACKAGE, "1.0.0", sha256(&future), None).err(),
                Some("package requires a Xila version incompatible with this runtime")
            );
        }
        let mut corrupt = bytes.clone();
        let index = corrupt.windows(4).position(|w| w == b"\0asm").unwrap();
        corrupt[index] ^= 1;
        assert!(prepare(&corrupt, PACKAGE, "1.0.0", expected, None).is_err());
        assert!(prepare(&corrupt, PACKAGE, "1.0.0", sha256(&corrupt), None).is_err());
        for package in [
            package("wasm32-wasip1", b"abc", None),
            package("wasm32-unknown-unknown", WASM, None),
        ] {
            assert!(prepare(&package, PACKAGE, "1.0.0", sha256(&package), None).is_err());
        }
    }
}
