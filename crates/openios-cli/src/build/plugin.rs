//! The SwiftData macro plugin: Apple ships `SwiftDataMacros` only for macOS, so
//! `openios` serves it itself. The plugin is this very executable, copied to the
//! name `openios-macros`, under which `main` runs the plugin instead of the CLI.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The file stem under which the executable acts as the plugin.
pub const NAME: &str = "openios-macros";

/// The compiler module the plugin stands in for.
pub const MODULE: &str = "SwiftDataMacros";

/// Overrides the plugin executable, for trying another build of it.
pub const PLUGIN_VAR: &str = "OPENIOS_MACROS";

/// True if this process was started as the plugin.
pub fn invoked_as_plugin(exe: &Path) -> bool {
    exe.file_stem().is_some_and(|stem| stem == NAME)
}

/// Where the plugin lives for this run: the override, else a copy of this
/// executable in the temporary folder.
pub fn locate(var: Option<OsString>) -> Result<PathBuf, String> {
    if let Some(path) = var.filter(|v| !v.is_empty()) {
        let path = PathBuf::from(path);
        return if path.is_file() {
            Ok(path)
        } else {
            Err(format!(
                "{PLUGIN_VAR} names {}, which is not a file",
                path.display()
            ))
        };
    }
    let me = std::env::current_exe().map_err(|e| format!("cannot find this executable: {e}"))?;
    let dir = std::env::temp_dir().join("openios-plugin");
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let copy = dir.join(super::toolchain::executable(NAME));
    super::toolchain::copy_linker(&me, &copy)
        .map_err(|e| format!("cannot copy the plugin to {}: {e}", copy.display()))?;
    Ok(copy)
}

/// The swiftc arguments that load the plugin.
pub fn swiftc_flags(plugin: &Path) -> Vec<OsString> {
    let mut load = OsString::from(plugin);
    load.push("#");
    load.push(MODULE);
    vec!["-load-plugin-executable".into(), load]
}

/// The same for `swift build`, which passes them on with `-Xswiftc`.
pub fn swiftpm_flags(plugin: &Path) -> Vec<OsString> {
    let mut out = Vec::new();
    for flag in swiftc_flags(plugin) {
        out.push("-Xswiftc".into());
        out.push(flag);
    }
    out
}

/// Cross-import overlays (`SwiftData`+`SwiftUI`, `AVKit`+`SwiftUI`) are off
/// by default in the Windows compiler; the SDK relies on them.
pub const CROSS_IMPORT: [&str; 2] = ["-Xfrontend", "-enable-cross-import-overlays"];

pub fn swiftpm_cross_import() -> Vec<OsString> {
    CROSS_IMPORT
        .iter()
        .flat_map(|flag| ["-Xswiftc".into(), OsString::from(flag)])
        .collect()
}

/// The module `#Predicate` expansions name. The Windows `FoundationMacros`
/// plugin writes `FoundationEssentials.Predicate`; the iOS SDK has no such
/// module, its `Foundation` declares them. This empty module re-exports
/// `Foundation`, and `-import-module` makes the name visible everywhere.
pub const SHIM_MODULE: &str = "FoundationEssentials";

/// Builds the shim module into `dir` and returns `dir`, which then goes on the
/// import path (`-I`).
pub fn build_shim(
    swiftc: &Path,
    sdk: &super::toolchain::Sdk,
    min_ios: &str,
    dir: &Path,
) -> Result<PathBuf, String> {
    let fail = |what: &str, e: &dyn std::fmt::Display| format!("{what}: {e}");
    std::fs::create_dir_all(dir).map_err(|e| fail("cannot create the shim folder", &e))?;
    let source = dir.join("shim.swift");
    std::fs::write(
        &source,
        "@_exported import Foundation
",
    )
    .map_err(|e| fail("cannot write the shim", &e))?;
    let module = dir.join(format!("{SHIM_MODULE}.swiftmodule"));
    let args: Vec<OsString> = vec![
        "-target".into(),
        format!("arm64-apple-ios{min_ios}").into(),
        "-sdk".into(),
        sdk.root.clone().into(),
        "-resource-dir".into(),
        sdk.resources.clone().into(),
        "-module-cache-path".into(),
        dir.join("cache").into(),
        "-parse-as-library".into(),
        "-module-name".into(),
        SHIM_MODULE.into(),
        "-emit-module".into(),
        "-emit-module-path".into(),
        module.into(),
        source.into(),
    ];
    let output = std::process::Command::new(swiftc)
        .args(&args)
        .env_remove("SDKROOT")
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| fail("cannot run swiftc for the shim", &e))?;
    if output.status.success() {
        Ok(dir.to_path_buf())
    } else {
        Err(format!(
            "swiftc failed on the shim ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

/// The swiftc arguments that use the shim built in `dir`.
pub fn shim_flags(dir: &Path) -> Vec<OsString> {
    [
        "-I",
        &dir.to_string_lossy(),
        "-Xfrontend",
        "-import-module",
        "-Xfrontend",
        SHIM_MODULE,
    ]
    .iter()
    .map(OsString::from)
    .collect()
}

/// The same for `swift build`.
pub fn swiftpm_shim_flags(dir: &Path) -> Vec<OsString> {
    shim_flags(dir)
        .into_iter()
        .flat_map(|flag| [OsString::from("-Xswiftc"), flag])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_its_own_name() {
        assert!(invoked_as_plugin(Path::new("/x/openios-macros")));
        assert!(invoked_as_plugin(Path::new("/x/openios-macros.exe")));
        // Backslash separates folders only on Windows.
        #[cfg(windows)]
        assert!(invoked_as_plugin(Path::new(r"C:\x\openios-macros.exe")));
        assert!(!invoked_as_plugin(Path::new("/x/openios")));
    }

    #[test]
    fn builds_the_flags() {
        let flags = swiftc_flags(Path::new("/p/openios-macros"));
        assert_eq!(flags[0], "-load-plugin-executable");
        assert_eq!(flags[1], "/p/openios-macros#SwiftDataMacros");
        let wrapped = swiftpm_flags(Path::new("/p/m"));
        assert_eq!(wrapped.len(), 4);
        assert_eq!(wrapped[2], "-Xswiftc");
        assert_eq!(swiftpm_cross_import().len(), 4);
        let shim = shim_flags(Path::new("/s"));
        assert_eq!(shim[..2], ["-I", "/s"]);
        assert_eq!(shim.last().unwrap(), "FoundationEssentials");
        assert_eq!(swiftpm_shim_flags(Path::new("/s")).len(), 12);
    }

    #[test]
    fn the_override_must_exist() {
        let error = locate(Some("/no/such/plugin".into())).unwrap_err();
        assert!(error.contains(PLUGIN_VAR));
        let file = super::super::toolchain::tests::touch(
            super::super::toolchain::tests::scratch("plugin-var").join("p"),
            "",
        );
        assert_eq!(locate(Some(file.clone().into_os_string())).unwrap(), file);
    }
}
