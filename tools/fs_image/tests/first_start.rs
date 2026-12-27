#![cfg(any(target_os = "linux", target_os = "macos"))]
//! The space that a storage image leaves for its first use.
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// The storage partition of the WT32-SC01.
const STORAGE: &str = "851968";
/// The released applications: the package, the module, and the sizes of the
/// module, the manifest and the shortcut in bytes.
const CALCULATOR: Application = ("calculator", "calculator", [86_514, 741, 323]);
const DIGITS: Application = ("digits", "digits", [148_024, 725, 315]);
const HARDWARE_LAB: Application = ("hardware-lab", "hardware_lab", [55_445, 742, 326]);
/// The hybrid signature of each package.
const SIGNATURE_SIZE: usize = 7_921;

type Application = (&'static str, &'static str, [usize; 3]);

/// Files of one test, in the target directory: `/tmp` can be a small RAM disk.
struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str) -> Self {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("first-start-{name}-{}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    /// Build the WT32-SC01 image, with more applications than its profile and
    /// one more file.
    fn build(&self, more: &[Application], file_size: usize) -> PathBuf {
        let bundles = self.0.join("bundles");
        write_applications(&bundles, &[CALCULATOR, DIGITS]);
        let root = self.0.join("root");
        fs::create_dir_all(root.join("applications")).unwrap();
        write_applications(&root.join("applications/bundles"), more);
        fs::write(root.join("applications/file"), vec![b' '; file_size]).unwrap();
        let image = self.0.join("storage.img");
        let output = Command::new(env!("CARGO_BIN_EXE_fs_image"))
            .arg(&image)
            .args([STORAGE, "--layout", "raw", "--block-size", "4096"])
            .args(["--bundle", "wt32-sc01", "--bundles-dir"])
            .arg(&bundles)
            .arg("--root")
            .arg(&root)
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", text(&output));
        image
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_applications(bundles: &Path, applications: &[Application]) {
    for (package, module, [module_size, manifest_size, shortcut_size]) in applications {
        let bundle = bundles.join(format!("dev.xila.{package}"));
        for (path, size) in [
            (format!("executables/{module}.wasm"), *module_size),
            (".xila/manifest.json".into(), *manifest_size),
            (".xila/manifest.sig".into(), SIGNATURE_SIZE),
            ("shortcuts/main.json".into(), *shortcut_size),
        ] {
            let path = bundle.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, vec![b' '; size]).unwrap();
        }
    }
}

fn first_start(image: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_first_start"))
        .arg(image)
        .output()
        .unwrap()
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[test]
fn the_wt32_sc01_image_leaves_space_for_the_first_launches() {
    let fixture = Fixture::new("enough");
    let image = fixture.build(&[], 0);
    let before = fs::read(&image).unwrap();
    let output = first_start(&image);
    assert!(output.status.success(), "{}", text(&output));
    assert!(
        text(&output).contains("after the first launch of 2 applications"),
        "{}",
        text(&output)
    );
    // The check does not change the image that the board gets.
    assert_eq!(fs::read(&image).unwrap(), before);
}

/// The image of platforms#853: it fits, but its first use does not.
#[test]
fn hardware_lab_leaves_too_little_space_on_the_wt32_sc01() {
    let fixture = Fixture::new("full");
    let output = first_start(&fixture.build(&[HARDWARE_LAB], 0));
    assert_eq!(output.status.code(), Some(1), "{}", text(&output));
    assert!(text(&output).contains("first launch"), "{}", text(&output));
}

/// The applications start, but the first saves have no space.
#[test]
fn an_image_below_the_margin_is_refused() {
    let output = first_start(&Fixture::new("base").build(&[], 0));
    let report = text(&output);
    let free: usize = report
        .lines()
        .find_map(|line| line.strip_suffix(" necessary)")?.split(' ').nth(2))
        .and_then(|count| count.parse().ok())
        .unwrap();
    // This file leaves about four blocks.
    let fixture = Fixture::new("margin");
    let output = first_start(&fixture.build(&[], (free - 4) * 4096));
    assert_eq!(output.status.code(), Some(1), "{}", text(&output));
    assert!(
        text(&output).contains("at least 8 are necessary. Remove"),
        "{}",
        text(&output)
    );
}
