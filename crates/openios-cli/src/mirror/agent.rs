//! The phone side of `openios mirror`: the Swift agent that `--mirror` adds to
//! an app, the extra compiler flags it needs, and the Info.plist keys.

use std::path::{Path, PathBuf};

use plist::{Dictionary, Value};

/// The agent's source. It uses private UIKit API for touch injection, so it
/// is only ever added by `--mirror` (development builds).
pub const SOURCE: &str = include_str!("agent/MirrorAgent.swift");
const FILE_NAME: &str = "OpenIOSMirrorAgent.swift";

/// The key of the shared secret in the app's Info.plist.
pub const TOKEN_KEY: &str = "OpenIOSMirrorToken";
pub const SERVICE: &str = "_openios-mirror._tcp";
const USAGE: &str = "Lets the OpenIOS mirror on your PC show and drive this development build \
                     over the local network.";

/// The C constructor that starts the agent when the app's image loads.
const CONSTRUCTOR: &str = include_str!("agent/ctor.c");

/// Writes the agent source into `dir`.
pub fn write_source(dir: &Path) -> std::io::Result<PathBuf> {
    let path = dir.join(FILE_NAME);
    std::fs::write(&path, SOURCE)?;
    Ok(path)
}

/// Compiles the constructor (with the `clang` that sits beside `swiftc`) for
/// an iPhone and returns the object file, to be linked with the app.
pub fn compile_constructor(
    clang: &Path,
    sdk: &Path,
    min_ios: &str,
    dir: &Path,
) -> Result<PathBuf, String> {
    let source = dir.join("openios-mirror-ctor.c");
    let object = dir.join("openios-mirror-ctor.o");
    std::fs::write(&source, CONSTRUCTOR)
        .map_err(|e| format!("cannot write {}: {e}", source.display()))?;
    let output = std::process::Command::new(clang)
        .arg("-target")
        .arg(format!("arm64-apple-ios{min_ios}"))
        .arg("-isysroot")
        .arg(sdk)
        .arg("-c")
        .arg(&source)
        .arg("-o")
        .arg(&object)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("cannot run clang ({}): {e}", clang.display()))?;
    if output.status.success() {
        Ok(object)
    } else {
        Err(format!(
            "clang failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

/// A random 128-bit token as 32 hex digits.
pub fn new_token() -> String {
    use std::hash::{BuildHasher, Hasher, RandomState};
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let word = |salt: u64| {
        // Each `RandomState` carries keys the OS chose for this process.
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u128(nanos);
        hasher.write_u64(salt ^ u64::from(std::process::id()));
        hasher.finish()
    };
    format!("{:016x}{:016x}", word(1), word(2))
}

/// Adds what the agent needs to an Info.plist without removing anything.
pub fn patch_info(info: &mut Dictionary, token: &str) {
    merge_strings(info, "UIBackgroundModes", &["audio"]);
    merge_strings(info, "NSBonjourServices", &[SERVICE]);
    if !info.contains_key("NSLocalNetworkUsageDescription") {
        info.insert(
            "NSLocalNetworkUsageDescription".to_string(),
            Value::String(USAGE.to_string()),
        );
    }
    info.insert(TOKEN_KEY.to_string(), Value::String(token.to_string()));
}

fn merge_strings(info: &mut Dictionary, key: &str, wanted: &[&str]) {
    let mut items = match info.remove(key) {
        Some(Value::Array(items)) => items,
        _ => Vec::new(),
    };
    for text in wanted {
        if !items.iter().any(|v| v.as_string() == Some(text)) {
            items.push(Value::String((*text).to_string()));
        }
    }
    info.insert(key.to_string(), Value::Array(items));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_32_hex_digits_and_differ() {
        let (a, b) = (new_token(), new_token());
        assert_eq!(a.len(), 32);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }

    #[test]
    fn info_keys_are_merged_not_replaced() {
        let mut info = Dictionary::new();
        info.insert(
            "UIBackgroundModes".into(),
            Value::Array(vec!["fetch".into(), "audio".into()]),
        );
        info.insert(
            "NSBonjourServices".into(),
            Value::Array(vec!["_http._tcp".into()]),
        );
        info.insert("NSLocalNetworkUsageDescription".into(), "Mine".into());
        patch_info(&mut info, "abc");
        let texts = |key: &str| -> Vec<String> {
            info[key]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|v| v.as_string().map(str::to_string))
                .collect()
        };
        assert_eq!(texts("UIBackgroundModes"), ["fetch", "audio"]);
        assert_eq!(texts("NSBonjourServices"), ["_http._tcp", SERVICE]);
        assert_eq!(
            info["NSLocalNetworkUsageDescription"].as_string(),
            Some("Mine")
        );
        assert_eq!(info[TOKEN_KEY].as_string(), Some("abc"));
    }

    #[test]
    fn missing_keys_are_added() {
        let mut info = Dictionary::new();
        patch_info(&mut info, "t");
        assert_eq!(info["UIBackgroundModes"].as_array().map(Vec::len), Some(1));
        assert!(info.contains_key("NSLocalNetworkUsageDescription"));
    }

    #[test]
    fn the_constructor_calls_what_the_agent_exports() {
        assert!(CONSTRUCTOR.contains("openios_mirror_register"));
        assert!(SOURCE.contains("@_cdecl(\"openios_mirror_register\")"));
    }

    #[test]
    fn the_agent_checks_a_token_and_names_its_selectors() {
        assert!(SOURCE.contains("OpenIOSMirrorToken"));
        assert!(SOURCE.contains("_setLocationInWindow:resetPrevious:"));
    }
}
