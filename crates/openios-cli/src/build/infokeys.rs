//! The Info.plist keys that `INFOPLIST_KEY_*` build settings generate when
//! `GENERATE_INFOPLIST_FILE` is `YES`, following Xcode's public documentation.

use plist::{Dictionary, Value};

/// The generated keys, and the settings that were not applied.
pub struct Generated {
    pub info: Dictionary,
    pub notes: Vec<String>,
}

/// Keys whose value is a boolean.
const BOOLEANS: [&str; 12] = [
    "ITSAppUsesNonExemptEncryption",
    "LSSupportsOpeningDocumentsInPlace",
    "LSUIElement",
    "NSSupportsLiveActivities",
    "NSSupportsLiveActivitiesFrequentUpdates",
    "UIApplicationSupportsIndirectInputEvents",
    "UIFileSharingEnabled",
    "UIRequiresFullScreen",
    "UIRequiresPersistentWiFi",
    "UIStatusBarHidden",
    "UISupportsDocumentBrowser",
    "UIViewControllerBasedStatusBarAppearance",
];

/// Keys whose value is a list, written in the setting separated by spaces.
const LISTS: [&str; 1] = ["UISupportedInterfaceOrientations"];

/// Prefixes of the Info.plist keys that Xcode lets build settings set.
const PREFIXES: [&str; 6] = ["CF", "ITS", "LS", "NS", "UI", "UTI"];

fn yes_no(value: &str) -> Option<bool> {
    match value.trim().to_ascii_uppercase().as_str() {
        "YES" | "TRUE" => Some(true),
        "NO" | "FALSE" => Some(false),
        _ => None,
    }
}

/// The key and device suffix of a setting name: `UISupportedInterfaceOrientations_iPad`
/// is that key for the iPad (`~ipad`); `_iPhone` is the plain key.
fn device(name: &str) -> (&str, &'static str) {
    if let Some(base) = name.strip_suffix("_iPad") {
        (base, "~ipad")
    } else if let Some(base) = name.strip_suffix("_iPhone") {
        (base, "")
    } else {
        (name, "")
    }
}

/// Turns `(name without INFOPLIST_KEY_, expanded value)` pairs into Info.plist
/// keys. Empty values are skipped, as Xcode does.
pub fn generate(settings: &[(String, String)], region: &str) -> Generated {
    let mut info = Dictionary::new();
    let mut notes = Vec::new();
    info.insert(
        "CFBundleDevelopmentRegion".into(),
        Value::String(region.into()),
    );
    info.insert("LSRequiresIPhoneOS".into(), Value::Boolean(true));
    let mut manifest = false;
    let mut multiple_scenes = None;
    for (name, value) in settings {
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        let flag = |notes: &mut Vec<String>| {
            let parsed = yes_no(value);
            if parsed.is_none() {
                notes.push(format!(
                    "INFOPLIST_KEY_{name} = '{value}' is not YES or NO; ignored"
                ));
            }
            parsed
        };
        match name.as_str() {
            "UILaunchScreen_Generation" => {
                if flag(&mut notes) == Some(true) {
                    info.insert(
                        "UILaunchScreen".into(),
                        Value::Dictionary(Dictionary::new()),
                    );
                }
            }
            "UIApplicationSceneManifest_Generation" => {
                manifest |= flag(&mut notes) == Some(true);
            }
            "UIApplicationSupportsMultipleScenes" => multiple_scenes = flag(&mut notes),
            generation if generation.ends_with("_Generation") => {
                notes.push(format!(
                    "INFOPLIST_KEY_{name} is not supported; not applied"
                ));
            }
            _ => {
                let (base, suffix) = device(name);
                if !PREFIXES.iter().any(|p| base.starts_with(p)) {
                    notes.push(format!(
                        "INFOPLIST_KEY_{name} is not a known Info.plist key; not applied"
                    ));
                    continue;
                }
                let converted = if LISTS.contains(&base) {
                    let words = value.split_whitespace();
                    Some(Value::Array(
                        words.map(|w| Value::String(w.into())).collect(),
                    ))
                } else if BOOLEANS.contains(&base) {
                    flag(&mut notes).map(Value::Boolean)
                } else {
                    Some(Value::String(value.to_string()))
                };
                if let Some(converted) = converted {
                    info.insert(format!("{base}{suffix}"), converted);
                }
            }
        }
    }
    if manifest || multiple_scenes.is_some() {
        let mut scenes = Dictionary::new();
        let multiple = multiple_scenes.unwrap_or(false);
        scenes.insert(
            "UIApplicationSupportsMultipleScenes".into(),
            Value::Boolean(multiple),
        );
        info.insert(
            "UIApplicationSceneManifest".into(),
            Value::Dictionary(scenes),
        );
    }
    Generated { info, notes }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(pairs: &[(&str, &str)]) -> Generated {
        let pairs: Vec<_> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        generate(&pairs, "tr")
    }

    #[test]
    fn maps_plain_boolean_and_list_keys() {
        let out = run(&[
            ("NSCameraUsageDescription", "Camera for scanning"),
            ("CFBundleDisplayName", "Sample"),
            ("ITSAppUsesNonExemptEncryption", "NO"),
            ("UIApplicationSupportsIndirectInputEvents", "YES"),
            (
                "UISupportedInterfaceOrientations_iPhone",
                "UIInterfaceOrientationPortrait UIInterfaceOrientationLandscapeLeft",
            ),
            (
                "UISupportedInterfaceOrientations_iPad",
                "UIInterfaceOrientationPortrait",
            ),
            ("UIStatusBarStyle", "UIStatusBarStyleLightContent"),
            ("NSMicrophoneUsageDescription", ""),
        ]);
        assert!(out.notes.is_empty(), "{:?}", out.notes);
        let info = &out.info;
        let text = |k: &str| info.get(k).and_then(Value::as_string).map(str::to_string);
        assert_eq!(
            text("NSCameraUsageDescription").as_deref(),
            Some("Camera for scanning")
        );
        assert_eq!(text("CFBundleDisplayName").as_deref(), Some("Sample"));
        assert_eq!(
            text("UIStatusBarStyle").as_deref(),
            Some("UIStatusBarStyleLightContent")
        );
        assert_eq!(text("CFBundleDevelopmentRegion").as_deref(), Some("tr"));
        assert_eq!(
            info.get("ITSAppUsesNonExemptEncryption")
                .and_then(Value::as_boolean),
            Some(false)
        );
        assert_eq!(
            info.get("LSRequiresIPhoneOS").and_then(Value::as_boolean),
            Some(true)
        );
        let list = |k: &str| info.get(k).and_then(Value::as_array).map(Vec::len);
        assert_eq!(list("UISupportedInterfaceOrientations"), Some(2));
        assert_eq!(list("UISupportedInterfaceOrientations~ipad"), Some(1));
        assert!(!info.contains_key("NSMicrophoneUsageDescription"));
    }

    #[test]
    fn generates_launch_screen_and_scene_manifest() {
        let out = run(&[
            ("UILaunchScreen_Generation", "YES"),
            ("UIApplicationSceneManifest_Generation", "YES"),
            ("UIApplicationSupportsMultipleScenes", "YES"),
        ]);
        assert!(out.notes.is_empty(), "{:?}", out.notes);
        let launch = out
            .info
            .get("UILaunchScreen")
            .and_then(Value::as_dictionary);
        assert!(launch.is_some_and(|d| d.is_empty()));
        let manifest = out.info.get("UIApplicationSceneManifest").unwrap();
        let multiple = manifest
            .as_dictionary()
            .and_then(|d| d.get("UIApplicationSupportsMultipleScenes"))
            .and_then(Value::as_boolean);
        assert_eq!(multiple, Some(true));
        let off = run(&[("UIApplicationSceneManifest_Generation", "YES")]);
        let manifest = off.info.get("UIApplicationSceneManifest").unwrap();
        let multiple = manifest
            .as_dictionary()
            .and_then(|d| d.get("UIApplicationSupportsMultipleScenes"))
            .and_then(Value::as_boolean);
        assert_eq!(multiple, Some(false));
        assert!(!run(&[("UILaunchScreen_Generation", "NO")])
            .info
            .contains_key("UILaunchScreen"));
    }

    #[test]
    fn reports_what_it_cannot_apply() {
        let out = run(&[
            ("SomethingElse", "x"),
            ("UIMysteryKey_Generation", "YES"),
            ("UIRequiresFullScreen", "maybe"),
        ]);
        assert_eq!(out.notes.len(), 3, "{:?}", out.notes);
        assert!(!out.info.contains_key("SomethingElse"));
        assert!(!out.info.contains_key("UIRequiresFullScreen"));
    }
}
