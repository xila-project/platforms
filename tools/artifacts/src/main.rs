use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
};
use xila_package_manifest::SuitePublicKey;

const USAGE: &str = "usage: xila-prepare-applications ARCHIVE SHA256 NAME VERSION OUTPUT_DIR [PUBLIC_KEY [REPOSITORY KEY_GENERATION ORIGIN_FILE]]";

fn digest(hex: &str) -> Result<[u8; 32], &'static str> {
    if hex.len() != 64
        || !hex
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    {
        return Err("checksum must be 64 lowercase hexadecimal characters");
    }
    let mut result = [0; 32];
    for (byte, pair) in result.iter_mut().zip(hex.as_bytes().as_chunks::<2>().0) {
        let nibble = |c: u8| {
            if c.is_ascii_digit() {
                c - b'0'
            } else {
                c - b'a' + 10
            }
        };
        *byte = (nibble(pair[0]) << 4) | nibble(pair[1]);
    }
    Ok(result)
}

/// Decode the canonical `<suite>:<base64>` text form, as in the Applications
/// `packaging/public-keys.json` and the package registry.
fn public_key(text: &str) -> Result<SuitePublicKey, &'static str> {
    let key = xila_package_manifest::decode_public_key(text)
        .ok_or("public key must be <suite>:<base64> with a supported suite and exact length")?;
    key.validate()
        .map_err(|_| "invalid or unsupported public key")?;
    Ok(key)
}

fn write_bundle(
    output: &Path,
    files: &[xila_prepare_applications::BundleFile],
) -> std::io::Result<()> {
    for file in files {
        // Paths were validated by the package reader; join component-wise.
        let path: PathBuf = file
            .path
            .split('/')
            .fold(output.to_path_buf(), |path, part| path.join(part));
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?
            .write_all(&file.bytes)?;
    }
    Ok(())
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    if !matches!(args.len(), 5 | 6 | 9) {
        return Err(USAGE.into());
    }
    let archive = fs::read(&args[0])?;
    let key = args.get(5).map(|text| public_key(text)).transpose()?;
    let files = xila_prepare_applications::prepare(
        &archive,
        &args[2],
        &args[3],
        digest(&args[1])?,
        key.as_ref(),
    )?;
    let origin = match (&key, args.get(6..)) {
        (Some(key), Some([repository, generation, path])) => {
            let generation = generation
                .parse()
                .map_err(|_| "the key generation must be a positive integer")?;
            let record = xila_prepare_applications::origin(
                &args[2], &args[3], &args[1], key, generation, repository,
            )?;
            Some((path, record))
        }
        _ => None,
    };
    // Creating the directory first refuses to replace an existing bundle.
    let output = Path::new(&args[4]);
    fs::create_dir(output)?;
    let written = write_bundle(output, &files).and_then(|()| match &origin {
        Some((path, record)) => fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?
            .write_all(record.as_bytes()),
        None => Ok(()),
    });
    if let Err(error) = written {
        let _ = fs::remove_dir_all(output);
        return Err(error.into());
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::public_key;
    use xila_package_manifest::Suite;

    // The released `dev.xila.tile-merge` 0.1.0 publisher key.
    const HYBRID: &str = "ed25519+slh-dsa-sha2-128s:vBkm7V1r79dJ3v0vviHcevtGsACVtYbuS5bWOLvd/kHUlVRBrET4wZVczHQUMq52dho/TnS5Mw349RWw/rjDPw==";
    const ED25519: &str = "ed25519:tCksw4lfGA6GtjUyeMYcLdj0fM9rDxpnUKXUjQBbGh8=";

    #[test]
    fn decodes_tagged_public_keys() {
        assert_eq!(
            public_key(HYBRID).unwrap().suite(),
            Suite::Ed25519SlhDsaSha2_128s
        );
        assert_eq!(public_key(ED25519).unwrap().suite(), Suite::Ed25519);
    }

    #[test]
    fn rejects_untagged_and_malformed_public_keys() {
        for text in [
            // The untagged Base64 form that the lockfile used before suites.
            "tCksw4lfGA6GtjUyeMYcLdj0fM9rDxpnUKXUjQBbGh8=",
            "ed25519+slh-dsa-sha2-128s:tCksw4lfGA6GtjUyeMYcLdj0fM9rDxpnUKXUjQBbGh8=",
            "ml-dsa-44:tCksw4lfGA6GtjUyeMYcLdj0fM9rDxpnUKXUjQBbGh8=",
            "ed25519:tCksw4lfGA6GtjUyeMYcLdj0fM9rDxpnUKXUjQBbGh8",
            "",
        ] {
            assert!(public_key(text).is_err(), "{text}");
        }
    }
}
