// The build script of every Espressif board crate includes this file. The
// layout is the source of truth for boards migrated to nanoflash. Older QEMU
// boards keep their CSV tables because the image builder still uses espflash.

use std::{env, fs, path::Path};

fn build_board() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("none") {
        // The linker gives an input section to the first script that names it.
        let directory = env::var("CARGO_MANIFEST_DIR").expect("missing manifest directory");
        println!("cargo:rerun-if-changed=../wifi_log_strings.x");
        println!("cargo:rustc-link-arg=-T{directory}/../wifi_log_strings.x");
        println!("cargo:rustc-link-arg=-Tlinkall.x");
    }

    if env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("xtensa") {
        println!("cargo:rustc-link-arg=-Wl,--no-warn-rwx-segments");
    }

    let (offset, length) = if Path::new("layout.toml").exists() {
        let generated = nanoflash::build::generate("layout.toml")
            .unwrap_or_else(|error| panic!("cannot generate the board layout: {error}"));
        let constants = fs::read_to_string(generated.constants)
            .expect("nanoflash did not write its layout constants");
        partition_constants(&constants, "storage")
            .expect("layout.toml has no storage partition")
    } else {
        println!("cargo:rerun-if-changed=partitions.csv");
        let table = fs::read_to_string("partitions.csv").expect("cannot read partitions.csv");
        find_partition(&table, "littlefs")
            .expect("partitions.csv has no `littlefs` partition")
    };
    println!("cargo:rustc-env=XILA_STORAGE_OFFSET={offset}");
    println!("cargo:rustc-env=XILA_STORAGE_LENGTH={length}");
}

fn partition_constants(constants: &str, name: &str) -> Option<(u32, u32)> {
    let module = format!("pub mod {name} {{");
    let body = constants.split_once(&module)?.1.split_once('}')?.0;
    let offset = constant(body, "OFFSET")?;
    let size = constant(body, "SIZE")?;
    Some((offset, size))
}

fn constant(body: &str, name: &str) -> Option<u32> {
    let prefix = format!("pub const {name}:");
    let value = body.split_once(&prefix)?.1.split_once(';')?.0;
    let value = value.split('=').nth(1)?.trim();
    let value = value.strip_prefix("0x").unwrap_or(value).replace('_', "");
    u32::from_str_radix(&value, 16).ok()
}

fn find_partition(table: &str, subtype: &str) -> Option<(u32, u32)> {
    table.lines().find_map(|line| {
        let fields: Vec<&str> = line
            .split('#')
            .next()?
            .split(',')
            .map(str::trim)
            .collect();
        if fields.len() < 5 || fields[2] != subtype {
            return None;
        }
        Some((parse_size(fields[3]), parse_size(fields[4])))
    })
}

fn parse_size(text: &str) -> u32 {
    let (number, multiplier) = match text.as_bytes().last() {
        Some(b'K' | b'k') => (&text[..text.len() - 1], 1024),
        Some(b'M' | b'm') => (&text[..text.len() - 1], 1024 * 1024),
        _ => (text, 1),
    };
    let value = match number.strip_prefix("0x").or_else(|| number.strip_prefix("0X")) {
        Some(hexadecimal) => u32::from_str_radix(hexadecimal, 16),
        None => number.parse(),
    }
    .unwrap_or_else(|_| panic!("invalid size in partitions.csv: `{text}`"));
    value
        .checked_mul(multiplier)
        .unwrap_or_else(|| panic!("size out of range in partitions.csv: `{text}`"))
}
