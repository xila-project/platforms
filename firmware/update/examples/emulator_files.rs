//! Writes the files of the firmware update emulator test (`test:esp32-s3-qemu-update`).
//!
//! ```text
//! emulator_files key
//! emulator_files files IMAGE PARTITION_TABLE BOARD OUTPUT_DIRECTORY
//! ```
//!
//! `key` prints the test root key in the text form of `root.pub`, for
//! `XILA_FIRMWARE_ROOT_PUBLIC_KEY`. `files` writes `root.json`,
//! `root.json.sig` and one update file for each case: `valid.xfu`,
//! `bad-signature.xfu`, `other-board.xfu`, `other-layout.xfu` and
//! `changed-image.xfu` (the signed manifest of `valid.xfu` with one other
//! image byte). IMAGE is the application image and PARTITION_TABLE the
//! 3,072-byte partition table of the board. `root.json` has version
//! [`ROOT_VERSION`] and the manifests have the security version
//! [`SECURITY_VERSION`]. The keys come from fixed seeds and protect nothing.

#[path = "../tests/support/mod.rs"]
mod support;

use std::{env, fs, path::Path, process::ExitCode};

use firmware_manifest::BODY_LENGTH;
use package_manifest::encode_public_key;
use support::{key, public, sha256, signed_root, update_file};

const ROOT_SEED: u8 = 1;
const FIRMWARE_SEED: u8 = 3;
/// Version of `root.json`.
const ROOT_VERSION: u64 = 2;
/// Security version of the manifests.
const SECURITY_VERSION: u32 = 3;

fn main() -> ExitCode {
    let arguments: Vec<String> = env::args().skip(1).collect();
    match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["key"] => {
            println!("{}", encode_public_key(&public(&key(ROOT_SEED))));
            ExitCode::SUCCESS
        }
        ["files", image, table, board, output] => {
            write_files(Path::new(image), Path::new(table), board, Path::new(output));
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!(
                "Usage: emulator_files key\n       emulator_files files IMAGE PARTITION_TABLE BOARD OUTPUT_DIRECTORY"
            );
            ExitCode::FAILURE
        }
    }
}

fn write_files(image: &Path, table: &Path, board: &str, output: &Path) {
    let image = fs::read(image).expect("cannot read the application image");
    let table = fs::read(table).expect("cannot read the partition table");
    assert_eq!(
        table.len(),
        3072,
        "the partition table must have 3,072 bytes"
    );
    let layout = sha256(&table);
    let firmware = key(FIRMWARE_SEED);
    let (root, signature) = signed_root(&key(ROOT_SEED), &firmware, ROOT_VERSION);
    let update = |board: &str, layout: [u8; 32]| {
        update_file(&firmware, board, layout, SECURITY_VERSION, &image)
    };

    let valid = update(board, layout);
    let mut bad_signature = valid.clone();
    // The first signature byte follows the manifest body.
    bad_signature[BODY_LENGTH] ^= 1;
    let mut changed_image = valid.clone();
    *changed_image.last_mut().expect("empty image") ^= 1;
    let mut other_layout = layout;
    other_layout[0] ^= 1;

    fs::create_dir_all(output).expect("cannot create the output directory");
    for (name, bytes) in [
        ("root.json", root),
        ("root.json.sig", signature),
        ("valid.xfu", valid),
        ("bad-signature.xfu", bad_signature),
        ("other-board.xfu", update("other-board", layout)),
        ("other-layout.xfu", update(board, other_layout)),
        ("changed-image.xfu", changed_image),
    ] {
        fs::write(output.join(name), bytes).expect("cannot write an update file");
    }
}
