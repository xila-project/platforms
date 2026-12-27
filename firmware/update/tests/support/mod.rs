//! Keys, `root.json` and update files for the tests.
//!
//! The keys come from fixed seeds. They are test keys only.

#![allow(dead_code)]

use ed25519_dalek::{Signer, SigningKey};
use firmware_manifest::{Manifest, Version};
use package_manifest::{
    NamedKey, ROOT_DOMAIN, ROOT_SCHEMA_URL, Root, SuitePolicy, TRUST_FORMAT_VERSION,
    encode_public_key, encode_root,
};
use verification::{Sha256Verifier, SuitePublicKey};

pub fn key(seed: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed; 32])
}

pub fn public(key: &SigningKey) -> SuitePublicKey {
    SuitePublicKey::from_ed25519(&key.verifying_key().to_bytes())
}

pub fn named(id: &str, key: &SigningKey) -> NamedKey {
    NamedKey {
        id: id.into(),
        public_key: encode_public_key(&public(key)),
    }
}

pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    let mut digest = Sha256Verifier::new();
    digest.update(bytes).unwrap();
    digest.finalize().unwrap()
}

/// `root.json` and its signature.
pub type SignedRoot = (Vec<u8>, Vec<u8>);

/// `root.json` of `version` with one firmware key, and its signature by
/// `root`.
pub fn signed_root(root: &SigningKey, firmware: &SigningKey, version: u64) -> SignedRoot {
    signed_root_with(root, vec![named("firmware", firmware)], version)
}

/// `signed_root` with the firmware keys that the caller gives.
pub fn signed_root_with(
    root: &SigningKey,
    firmware_keys: Vec<NamedKey>,
    version: u64,
) -> SignedRoot {
    let document = encode_root(&Root {
        schema: Some(ROOT_SCHEMA_URL.into()),
        format_version: TRUST_FORMAT_VERSION,
        version,
        root_keys: vec![named("root", root)],
        root_policy: SuitePolicy::Ed25519,
        repository_keys: vec![named("repository", &key(2))],
        repository_policy: SuitePolicy::Ed25519,
        package_policy: SuitePolicy::Ed25519,
        firmware_keys,
    })
    .unwrap()
    .into_bytes();
    let message = package_manifest::signed_message(ROOT_DOMAIN, &public(root), &document).unwrap();
    let signature = [&[1][..], &root.sign(&message).to_bytes()].concat();
    (document, signature)
}

/// The signed manifest followed by the image.
pub fn update_file(
    firmware: &SigningKey,
    board: &str,
    layout: [u8; 32],
    security_version: u32,
    image: &[u8],
) -> Vec<u8> {
    let body = Manifest::new(
        board,
        layout,
        security_version,
        Version {
            major: 0,
            minor: 1,
            patch: 0,
        },
        image.len() as u64,
        sha256(image),
    )
    .unwrap()
    .encode();
    let signature = firmware
        .sign(&firmware_manifest::signed_message(
            &firmware.verifying_key().to_bytes(),
            &body,
        ))
        .to_bytes();
    [&body[..], &signature, image].concat()
}
