//! Write `release.json`, the record that is valid for all boards of a release.

use std::{env, fs, path::Path};

const USAGE: &str = "usage: xila-release-record OUTPUT_FILE";

/// The numbers come from the Core revision compiled into this tool. `Cargo.lock`
/// gives the same revision to the firmware of the release.
fn record() -> String {
    format!(
        "{{\n  \"storage-format\": {},\n  \"console-protocol\": {}\n}}\n",
        xila_version::STORAGE_FORMAT,
        console_protocol::VERSION
    )
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = env::args_os().skip(1);
    let (Some(output), None) = (arguments.next(), arguments.next()) else {
        return Err(USAGE.into());
    };
    let output = Path::new(&output);
    if let Some(directory) = output.parent() {
        fs::create_dir_all(directory)?;
    }
    fs::write(output, record())?;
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
    #[test]
    fn gives_the_numbers_of_the_locked_core() {
        let record: String = super::record().split_whitespace().collect();
        assert_eq!(
            record,
            format!(
                "{{\"storage-format\":{},\"console-protocol\":{}}}",
                xila_version::STORAGE_FORMAT,
                console_protocol::VERSION
            )
        );
    }
}
