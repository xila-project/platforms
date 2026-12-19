//! The pure decision logic for which executable an uploaded package starts.
//! Kept separate from the Wasm entry point so that host tests can exercise it.

use alloc::{format, string::String, vec, vec::Vec};
use xila_package_manifest::is_bundle_executable;

const RUNNER: &str = "/applications/executables/wasm";

/// Decide which executable to start from an installed package.
/// `file_paths` lists the bundle-relative manifest paths. `shortcut_text` is
/// the content of `shortcuts/main.json` when the manifest lists it within the
/// size limit. `bundle` is the absolute bundle path.
pub fn select_executable(
    file_paths: &[&str],
    shortcut_text: Option<&str>,
    bundle: &str,
) -> Result<Vec<String>, String> {
    if let Some(text) = shortcut_text
        && let Ok(program) = startup_application::parse_shortcut(text, Some(bundle))
        && program.command == RUNNER
        && let Some(path) = program.arguments.first()
        && let Some(relative) = path.strip_prefix(bundle).and_then(|p| p.strip_prefix('/'))
        && is_bundle_executable(relative)
        && file_paths.contains(&relative)
    {
        let mut arguments = program.arguments.into_iter();
        let executable = arguments.next().unwrap();
        return Ok(core::iter::once(executable)
            .chain(core::iter::once("--".into()))
            .chain(arguments)
            .collect());
    }
    let mut executables = file_paths.iter().filter(|path| is_bundle_executable(path));
    if let Some(file) = executables.next()
        && executables.next().is_none()
    {
        return Ok(vec![format!("{bundle}/{file}")]);
    }
    Err("Package installed, but it has no single executable or usable main shortcut. Open it from the Xila desktop.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection() {
        let b = "/applications/bundles/com.example.app";
        let files = ["executables/app.wasm", "data/config.json"];
        let fallback = vec![format!("{b}/executables/app.wasm")];
        assert_eq!(select_executable(&files, None, b).unwrap(), fallback);
        let many = ["executables/a.wasm", "executables/b.wasm"];
        assert!(select_executable(&many, None, b).is_err());
        let sc = ["executables/app.wasm", "shortcuts/main.json"];
        let ok = r#"{"command": "/applications/executables/wasm", "arguments": ["@bundle/executables/app.wasm"]}"#;
        assert_eq!(
            select_executable(&sc, Some(ok), b).unwrap(),
            vec![format!("{b}/executables/app.wasm"), "--".into()]
        );
        for bad in [
            r#"{"command": "/other", "arguments": ["@bundle/executables/app.wasm"]}"#,
            r#"{"command": "/applications/executables/wasm", "arguments": ["/other/app.wasm"]}"#,
            r#"{"command": "/applications/executables/wasm", "arguments": ["@bundle/executables/missing.wasm"]}"#,
            "not json",
        ] {
            assert_eq!(select_executable(&sc, Some(bad), b).unwrap(), fallback);
        }
    }
}
