//! `openios build` for an Xcode project: the main application target of a
//! `.xcodeproj`, compiled like source files, with its Info.plist expanded and
//! its plain resources copied, string catalogs compiled and `.strings` files
//! placed in their `.lproj` folders, and asset catalogs compiled (see
//! `assets`). Interface files, other
//! targets and phases are not built; each one is reported.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};

use openios_preview::{Diagnostic, CANNOT_WRITE, PATH_CONFLICT};

use super::app::{self, ProjectParts};
use super::pbxproj::{self, Dict, Value};
use super::scrub::HostPaths;
use super::stage::{refused, report, warning};
use super::{add_mirror, assets, catalog, infokeys};
use super::{
    foundation_shim, internal, macro_plugin, prepare, run_tool, setup, toolchain, var, BuildArgs,
    Built, TempDir, DEFAULT_MIN_IOS,
};
use crate::output::{same_file, write_atomic};

/// The project cannot be built as asked, or is not readable.
const PROJECT_REFUSED: &str = "OI2101";
/// A resource that is not copied into the app.
const RESOURCE_SKIPPED: &str = "OI2102";
/// A build setting, flag or Info.plist variable that is not understood.
const SETTING_IGNORED: &str = "OI2103";
/// Part of the project that is not built.
const NOT_BUILT: &str = "OI2104";

const APPLICATION: &str = "com.apple.product-type.application";
/// Nested `$(...)` of build settings stop here, which catches cycles.
const MAX_EXPANSION: usize = 16;

fn error(file: &Path, message: impl Into<String>) -> Diagnostic {
    Diagnostic::file_error(PROJECT_REFUSED, &file.display().to_string(), message)
}

fn is_project(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("xcodeproj"))
}

/// The `.xcodeproj` the arguments name, if they name one: the folder itself,
/// or a folder (without Package.swift) that holds exactly one.
pub fn project_dir(files: &[PathBuf]) -> Result<Option<PathBuf>, Diagnostic> {
    let found = if let Some(named) = files.iter().find(|p| is_project(p)) {
        if files.len() > 1 {
            let message = "give either one Xcode project or Swift source files, not both";
            return Err(refused(named, message.to_string()));
        }
        named.clone()
    } else {
        let [folder] = files else { return Ok(None) };
        if !folder.is_dir() || folder.join("Package.swift").is_file() {
            return Ok(None);
        }
        let mut found: Vec<PathBuf> = std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .filter_map(|e| Some(e.ok()?.path()))
            .filter(|p| is_project(p) && p.is_dir())
            .collect();
        found.sort();
        match found.len() {
            0 => return Ok(None),
            1 => found.remove(0),
            _ => {
                let names: Vec<_> = found
                    .iter()
                    .filter_map(|p| p.file_name()?.to_str())
                    .collect();
                let message = format!("several Xcode projects, name one: {}", names.join(", "));
                return Err(refused(folder, message));
            }
        }
    };
    if !found.join("project.pbxproj").is_file() {
        let message = format!("no project.pbxproj in {}", found.display());
        return Err(error(&found, message));
    }
    Ok(Some(found))
}

/// A parsed `project.pbxproj`.
struct Project {
    /// The `project.pbxproj` file, for messages.
    file: PathBuf,
    /// The folder that holds the `.xcodeproj`: `SOURCE_ROOT`.
    dir: PathBuf,
    objects: Dict,
    root: Dict,
}

impl Project {
    fn load(xcodeproj: &Path) -> Result<Self, Diagnostic> {
        let file = xcodeproj.join("project.pbxproj");
        let text = std::fs::read_to_string(&file)
            .map_err(|e| error(&file, format!("cannot read {}: {e}", file.display())))?;
        let dir = std::path::absolute(xcodeproj)
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_default();
        Self::parse(&text, file, dir)
    }

    fn parse(text: &str, file: PathBuf, dir: PathBuf) -> Result<Self, Diagnostic> {
        let mut top = pbxproj::parse(text)
            .map_err(|e| error(&file, format!("cannot read {}: {e}", file.display())))?;
        let broken = |what: &str| error(&file, format!("{} has no {what}", file.display()));
        let objects = match top.remove("objects") {
            Some(Value::Dict(objects)) => objects,
            _ => return Err(broken("objects")),
        };
        let root_id = top.get("rootObject").and_then(Value::as_str);
        let root = root_id
            .and_then(|id| objects.get(id)?.as_dict())
            .ok_or_else(|| broken("root object"))?
            .clone();
        Ok(Self {
            file,
            dir,
            objects,
            root,
        })
    }

    fn object(&self, id: &str) -> Option<&Dict> {
        self.objects.get(id)?.as_dict()
    }

    /// The objects that the array of ids `key` of `owner` names.
    fn children<'a>(&'a self, owner: &'a Dict, key: &str) -> Vec<(&'a str, &'a Dict)> {
        let ids = owner.get(key).and_then(Value::as_array).unwrap_or_default();
        ids.iter()
            .filter_map(Value::as_str)
            .filter_map(|id| Some((id, self.object(id)?)))
            .collect()
    }

    fn targets(&self) -> Vec<&Dict> {
        let found = self.children(&self.root, "targets");
        found.into_iter().map(|(_, target)| target).collect()
    }
}

fn text<'a>(dict: &'a Dict, key: &str) -> Option<&'a str> {
    dict.get(key)?.as_str()
}

/// The application target to build.
fn select_target<'a>(project: &'a Project, wanted: Option<&str>) -> Result<&'a Dict, Diagnostic> {
    let all = project.targets();
    let name = |t: &Dict| text(t, "name").unwrap_or_default().to_string();
    let is_app = |t: &Dict| text(t, "productType") == Some(APPLICATION);
    let apps: Vec<&Dict> = all.iter().copied().filter(|t| is_app(t)).collect();
    let list = apps.iter().map(|t| name(t)).collect::<Vec<_>>().join(", ");
    let message = match (wanted, apps.as_slice()) {
        (Some(wanted), _) => match all.iter().copied().find(|t| name(t) == wanted) {
            Some(t) if is_app(t) => return Ok(t),
            Some(_) => format!("target '{wanted}' is not an application; there is: {list}"),
            None => format!("no target '{wanted}'; application targets: {list}"),
        },
        (None, []) => "the project has no application target".to_string(),
        (None, [only]) => return Ok(only),
        (None, _) => format!("several application targets, pick one with --target: {list}"),
    };
    Err(error(&project.file, message))
}

/// A build setting's value: arrays are joined by spaces.
fn setting_text(value: &Value) -> Option<String> {
    match value {
        Value::Str(text) => Some(text.clone()),
        Value::Array(items) => {
            let parts: Vec<&str> = items.iter().filter_map(Value::as_str).collect();
            Some(parts.join(" "))
        }
        Value::Dict(_) => None,
    }
}

type Settings = BTreeMap<String, String>;

/// The settings of the configuration called `name` of an `XCConfigurationList`,
/// and whether it names an `.xcconfig` file, which is not read.
fn configuration(project: &Project, list: Option<&str>, name: &str) -> Option<(Settings, bool)> {
    let list = project.object(list?)?;
    let (_, found) = project
        .children(list, "buildConfigurations")
        .into_iter()
        .find(|(_, c)| text(c, "name") == Some(name))?;
    let settings = found
        .get("buildSettings")
        .and_then(Value::as_dict)
        .map(|s| {
            s.iter()
                .filter_map(|(k, v)| Some((k.clone(), setting_text(v)?)))
                .collect()
        })
        .unwrap_or_default();
    Some((settings, found.contains_key("baseConfigurationReference")))
}

fn configuration_names(project: &Project, list: Option<&str>) -> Vec<String> {
    let Some(list) = list.and_then(|id| project.object(id)) else {
        return Vec::new();
    };
    let found = project.children(list, "buildConfigurations");
    found
        .iter()
        .filter_map(|(_, c)| Some(text(c, "name")?.to_string()))
        .collect()
}

/// The project's settings with the target's on top; `$(inherited)` takes the
/// project's value.
fn merge(project: &Settings, target: &Settings) -> Settings {
    let mut merged = project.clone();
    for (key, value) in target {
        let below = project.get(key).map_or("", String::as_str);
        let value = value
            .replace("$(inherited)", below)
            .replace("${inherited}", below);
        merged.insert(key.clone(), value.trim().to_string());
    }
    merged
}

/// Build settings and the values Xcode defines itself.
struct Vars {
    settings: Settings,
    builtin: BTreeMap<&'static str, String>,
}

impl Vars {
    fn new(settings: Settings, target: &str, project: &Project) -> Self {
        let dir = project.dir.display().to_string();
        let project_name = project
            .file
            .parent()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let builtin = [
            ("TARGET_NAME", target.to_string()),
            ("PROJECT_NAME", project_name),
            ("SRCROOT", dir.clone()),
            ("SOURCE_ROOT", dir.clone()),
            ("PROJECT_DIR", dir),
            ("PRODUCT_NAME", "$(TARGET_NAME)".to_string()),
            ("EXECUTABLE_NAME", "$(PRODUCT_NAME)".to_string()),
            (
                "PRODUCT_MODULE_NAME",
                "$(PRODUCT_NAME:c99extidentifier)".to_string(),
            ),
            ("PRODUCT_BUNDLE_PACKAGE_TYPE", "APPL".to_string()),
            ("DEVELOPMENT_LANGUAGE", "en".to_string()),
        ];
        Self {
            settings,
            builtin: builtin.into_iter().collect(),
        }
    }

    fn raw(&self, name: &str) -> Option<&str> {
        let own = self.settings.get(name).map(String::as_str);
        own.or_else(|| self.builtin.get(name).map(String::as_str))
    }

    /// The setting with its variables expanded; `None` if it is not set.
    fn get(&self, name: &str, unknown: &mut Vec<String>) -> Option<String> {
        self.raw(name).map(|raw| self.expand(raw, 0, unknown))
    }

    /// Replaces every `$(NAME)` and `${NAME}`, with `:modifier`s. Names that
    /// are not defined become empty and are added to `unknown`.
    fn expand(&self, text: &str, depth: usize, unknown: &mut Vec<String>) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some(at) = rest.find('$') {
            out.push_str(&rest[..at]);
            let after = &rest[at + 1..];
            let (open, close) = match after.as_bytes().first() {
                Some(b'(') => (b'(', b')'),
                Some(b'{') => (b'{', b'}'),
                _ => {
                    out.push('$');
                    rest = after;
                    continue;
                }
            };
            let mut level = 0_usize;
            let mut end = None;
            for (i, byte) in after.bytes().enumerate() {
                if byte == open {
                    level += 1;
                } else if byte == close {
                    level -= 1;
                    if level == 0 {
                        end = Some(i);
                        break;
                    }
                }
            }
            let Some(end) = end else {
                out.push_str(&rest[at..]);
                return out;
            };
            out.push_str(&self.variable(&after[1..end], depth, unknown));
            rest = &after[end + 1..];
        }
        out.push_str(rest);
        out
    }

    fn variable(&self, inner: &str, depth: usize, unknown: &mut Vec<String>) -> String {
        let inner = if inner.contains('$') {
            self.expand(inner, depth + 1, unknown)
        } else {
            inner.to_string()
        };
        let mut parts = inner.split(':');
        let name = parts.next().unwrap_or_default().trim();
        let modifiers: Vec<&str> = parts.collect();
        let default = modifiers.iter().find_map(|m| m.strip_prefix("default="));
        let mut value = match self.raw(name) {
            _ if depth >= MAX_EXPANSION => {
                note_once(unknown, format!("{name} (it refers to itself)"));
                String::new()
            }
            Some(raw) => self.expand(raw, depth + 1, unknown),
            None if name == "inherited" || default.is_some() => String::new(),
            None => {
                note_once(unknown, name.to_string());
                String::new()
            }
        };
        for modifier in modifiers {
            value = match modifier {
                "rfc1034identifier" => rfc1034(&value),
                "c99extidentifier" | "identifier" => c99(&value),
                "lower" => value.to_lowercase(),
                "upper" => value.to_uppercase(),
                m if m.starts_with("default=") => match default {
                    Some(fallback) if value.is_empty() => fallback.to_string(),
                    _ => value,
                },
                m => {
                    note_once(unknown, format!("{name}:{m} (unknown modifier, ignored)"));
                    value
                }
            };
        }
        value
    }

    /// Expands the strings of a property list.
    fn expand_plist(&self, value: &mut plist::Value, unknown: &mut Vec<String>) {
        match value {
            plist::Value::String(s) => *s = self.expand(s, 0, unknown),
            plist::Value::Array(items) => {
                items.iter_mut().for_each(|v| self.expand_plist(v, unknown));
            }
            plist::Value::Dictionary(dict) => {
                dict.iter_mut()
                    .for_each(|(_, v)| self.expand_plist(v, unknown));
            }
            _ => {}
        }
    }
}

/// Letters, digits, `-` and `.` stay; anything else becomes `-`.
fn note_once(unknown: &mut Vec<String>, what: String) {
    if !unknown.contains(&what) {
        unknown.push(what);
    }
}

fn rfc1034(text: &str) -> String {
    let keep = |c: &char| c.is_ascii_alphanumeric() || matches!(c, '-' | '.');
    text.chars()
        .map(|c| if keep(&c) { c } else { '-' })
        .collect()
}

/// A C99 identifier: other characters become `_`, and a digit may not lead.
fn c99(text: &str) -> String {
    let id: String = text
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    if id.is_empty() || id.starts_with(|c: char| c.is_ascii_digit()) {
        format!("_{id}")
    } else {
        id
    }
}

/// Splits at white space, except inside quotes.
fn words(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    let mut started = false;
    for c in text.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => current.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                started = true;
            }
            (None, c) if c.is_whitespace() => {
                if started || !current.is_empty() {
                    found.push(std::mem::take(&mut current));
                }
                started = false;
            }
            (None, c) => current.push(c),
        }
    }
    if started || !current.is_empty() {
        found.push(current);
    }
    found
}

/// Whether `name` can be a `-D` condition.
fn condition(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The swiftc arguments the project's settings ask for, and what was left out.
struct Flags {
    args: Vec<OsString>,
    notes: Vec<String>,
}

impl Flags {
    fn define(&mut self, name: &str, seen: &mut HashSet<String>) {
        if !condition(name) {
            let note = format!("compilation condition '{name}' is not a valid name; ignored");
            self.notes.push(note);
        } else if seen.insert(name.to_string()) {
            self.args.extend(["-D", name].map(OsString::from));
        }
    }
}

fn swift_flags(version: Option<&str>, conditions: &str, other: &str) -> Flags {
    let mut flags = Flags {
        args: Vec::new(),
        notes: Vec::new(),
    };
    match version.and_then(|v| v.split('.').next()) {
        Some(major @ ("4" | "5" | "6")) => {
            flags
                .args
                .extend(["-swift-version", major].map(OsString::from));
        }
        Some(other) => flags.notes.push(format!(
            "SWIFT_VERSION '{other}' is not a language mode swiftc knows; the default is used"
        )),
        None => {}
    }
    let mut seen = HashSet::new();
    for name in conditions.split_whitespace() {
        flags.define(name, &mut seen);
    }
    let all = words(other);
    let mut at = 0;
    while let Some(word) = all.get(at) {
        at += 1;
        let next = all.get(at).map(String::as_str);
        match (word.as_str(), next) {
            ("-D", Some(name)) => {
                at += 1;
                flags.define(name, &mut seen);
            }
            (w, _) if w.len() > 2 && w.starts_with("-D") => flags.define(&w[2..], &mut seen),
            (
                w @ ("-enable-upcoming-feature"
                | "-disable-upcoming-feature"
                | "-enable-experimental-feature"),
                Some(feature),
            ) => {
                at += 1;
                flags.args.extend([w, feature].map(OsString::from));
            }
            (w, _) if w.starts_with("-strict-concurrency=") || w == "-warn-concurrency" => {
                flags.args.push(w.into());
            }
            (w, _) => flags.notes.push(format!(
                "OTHER_SWIFT_FLAGS: '{w}' is not understood and not passed on"
            )),
        }
    }
    flags
}

type Place = Result<PathBuf, String>;

/// Where each file reference and group of the project is, by object id.
fn locations(project: &Project) -> HashMap<String, Place> {
    let mut found = HashMap::new();
    let base = match text(&project.root, "projectDirPath") {
        Some(p) if !p.is_empty() => project.dir.join(p),
        _ => project.dir.clone(),
    };
    let main = text(&project.root, "mainGroup").map(str::to_string);
    let mut pending: Vec<(String, Place)> =
        main.into_iter().map(|id| (id, Ok(base.clone()))).collect();
    while let Some((id, parent)) = pending.pop() {
        if found.contains_key(&id) {
            continue;
        }
        let Some(node) = project.object(&id) else {
            continue;
        };
        let path = text(node, "path");
        let join = |base: &Path| path.map_or_else(|| base.to_path_buf(), |p| base.join(p));
        let here = match text(node, "sourceTree").unwrap_or("<group>") {
            "<group>" => parent.map(|p| join(&p)),
            "SOURCE_ROOT" => Ok(join(&project.dir)),
            "<absolute>" => Ok(PathBuf::from(path.unwrap_or_default())),
            other => Err(format!("it is relative to {other}, which is not supported")),
        };
        let kids = node
            .get("children")
            .and_then(Value::as_array)
            .unwrap_or_default();
        for kid in kids.iter().filter_map(Value::as_str) {
            pending.push((kid.to_string(), here.clone()));
        }
        found.insert(id, here);
    }
    found
}

/// A file of a build phase.
struct PhaseFile {
    name: String,
    path: Place,
}

/// The files of the build phases of type `isa` of a target, with the files of
/// variant groups and the like expanded.
fn phase_files(
    project: &Project,
    target: &Dict,
    isa: &str,
    places: &HashMap<String, Place>,
) -> Vec<PhaseFile> {
    let mut files = Vec::new();
    for (_, phase) in project.children(target, "buildPhases") {
        if text(phase, "isa") != Some(isa) {
            continue;
        }
        for (_, build) in project.children(phase, "files") {
            let mut pending: Vec<String> = text(build, "fileRef")
                .map(str::to_string)
                .into_iter()
                .collect();
            while let Some(id) = pending.pop() {
                let Some(node) = project.object(&id) else {
                    continue;
                };
                if let Some(kids) = node.get("children").and_then(Value::as_array) {
                    pending.extend(kids.iter().filter_map(Value::as_str).map(str::to_string));
                    continue;
                }
                let name = text(node, "path")
                    .or_else(|| text(node, "name"))
                    .unwrap_or(&id);
                let path = places
                    .get(&id)
                    .cloned()
                    .unwrap_or_else(|| Err("it is in no group".to_string()));
                files.push(PhaseFile {
                    name: name.to_string(),
                    path,
                });
            }
        }
    }
    files
}

/// What a resource needs.
#[derive(Debug, PartialEq, Eq)]
enum Resource {
    Copy,
    /// A string catalog, compiled into `.lproj` files.
    Catalog,
    /// An asset catalog (`.xcassets`), compiled by [`assets`].
    Assets,
    Unsupported(&'static str),
}

fn classify(path: &Path) -> Resource {
    let extension = path.extension().map(|e| e.to_string_lossy().to_lowercase());
    match extension.as_deref() {
        Some("xcassets") => Resource::Assets,
        Some("icon") => Resource::Unsupported("Icon Composer file: not compiled"),
        Some("xcstrings") => Resource::Catalog,
        Some("storyboard" | "xib") => Resource::Unsupported("interface file: not compiled"),
        Some("xcdatamodeld" | "xcdatamodel" | "xcmappingmodel") => {
            Resource::Unsupported("Core Data model: not compiled")
        }
        Some(
            "mlmodel" | "mlpackage" | "metal" | "intentdefinition" | "rcproject" | "xcstickers"
            | "scnassets",
        ) => Resource::Unsupported("it needs Xcode's resource compiler, which is not available"),
        _ => Resource::Copy,
    }
}

/// What the project asks to build, ready for the compiler.
#[derive(Debug)]
struct Plan {
    product: String,
    module: String,
    bundle_id: Option<String>,
    marketing_version: Option<String>,
    build_number: Option<String>,
    min_ios: String,
    swiftc_extra: Vec<OsString>,
    sources: Vec<PathBuf>,
    resources: Vec<PathBuf>,
    /// String catalogs (`.xcstrings`), compiled when the app is packaged.
    catalogs: Vec<PathBuf>,
    /// Asset catalogs (`.xcassets`), compiled when the app is packaged.
    assets: Vec<PathBuf>,
    asset_settings: assets::Settings,
    info: Option<plist::Dictionary>,
    device_family: Vec<u32>,
}

fn plan(
    project: &Project,
    wanted: Option<&str>,
    configuration_name: &str,
    log: &mut dyn Write,
) -> Result<Plan, Diagnostic> {
    let target = select_target(project, wanted)?;
    let target_name = text(target, "name").unwrap_or_default();
    let note = |log: &mut dyn Write, code: &'static str, message: String| {
        report(log, &warning(code, &project.file, &message));
    };

    let target_list = text(target, "buildConfigurationList");
    let project_list = text(&project.root, "buildConfigurationList");
    let Some((own, own_xcconfig)) = configuration(project, target_list, configuration_name) else {
        let names = configuration_names(project, target_list).join(", ");
        let message = format!(
            "target '{target_name}' has no configuration '{configuration_name}'; there is: {names}"
        );
        return Err(error(&project.file, message));
    };
    let (inherited, base_xcconfig) =
        configuration(project, project_list, configuration_name).unwrap_or_default();
    if own_xcconfig || base_xcconfig {
        let message = "a configuration refers to an .xcconfig file, which is not read";
        note(log, SETTING_IGNORED, message.to_string());
    }
    let vars = Vars::new(merge(&inherited, &own), target_name, project);
    let mut unknown = Vec::new();
    let mut get = |name: &str| vars.get(name, &mut unknown).filter(|v| !v.is_empty());

    let product = get("PRODUCT_NAME").unwrap_or_else(|| target_name.to_string());
    let min_ios = get("IPHONEOS_DEPLOYMENT_TARGET");
    let swift_version = get("SWIFT_VERSION");
    let conditions = get("SWIFT_ACTIVE_COMPILATION_CONDITIONS").unwrap_or_default();
    let other_flags = get("OTHER_SWIFT_FLAGS").unwrap_or_default();
    let bundle_id = get("PRODUCT_BUNDLE_IDENTIFIER");
    let marketing_version = get("MARKETING_VERSION");
    let build_number = get("CURRENT_PROJECT_VERSION");
    let family = get("TARGETED_DEVICE_FAMILY").unwrap_or_else(|| "1".to_string());
    let info_file = get("INFOPLIST_FILE");
    let flag = |value: Option<String>, default: bool| {
        value.map_or(default, |v| !v.eq_ignore_ascii_case("NO"))
    };
    let app_icon = get("ASSETCATALOG_COMPILER_APPICON_NAME");
    let accent = get("ASSETCATALOG_COMPILER_GLOBAL_ACCENT_COLOR_NAME");
    let symbols = flag(get("ASSETCATALOG_COMPILER_GENERATE_ASSET_SYMBOLS"), true);
    let extensions = get("ASSETCATALOG_COMPILER_GENERATE_SWIFT_ASSET_SYMBOL_EXTENSIONS")
        .is_some_and(|v| v.eq_ignore_ascii_case("YES"));
    for name in std::mem::take(&mut unknown) {
        let message = format!("build setting {name} is not defined; it is empty");
        note(log, SETTING_IGNORED, message);
    }

    let module = c99(&product);
    let min_ios = match min_ios {
        Some(v) => super::ios_version(&v).map_err(|e| {
            error(
                &project.file,
                format!("IPHONEOS_DEPLOYMENT_TARGET '{v}': {e}"),
            )
        })?,
        None => {
            let message = format!("no IPHONEOS_DEPLOYMENT_TARGET; using {DEFAULT_MIN_IOS}");
            note(log, SETTING_IGNORED, message);
            DEFAULT_MIN_IOS.to_string()
        }
    };
    let flags = swift_flags(swift_version.as_deref(), &conditions, &other_flags);
    for message in flags.notes {
        note(log, SETTING_IGNORED, message);
    }
    let device_family: Vec<u32> = family
        .split(',')
        .filter_map(|n| n.trim().parse().ok())
        .filter(|n| matches!(n, 1 | 2))
        .collect();

    // Targets and phases that are not built.
    if target.contains_key("fileSystemSynchronizedGroups") {
        let message = format!(
            "target '{target_name}' uses synchronized folders (PBXFileSystemSynchronizedRootGroup), \
             which are not supported yet"
        );
        return Err(error(&project.file, message));
    }
    for (_, dependency) in project.children(target, "dependencies") {
        let other = text(dependency, "target")
            .and_then(|id| project.object(id))
            .and_then(|t| text(t, "name"))
            .or_else(|| text(dependency, "name"))
            .unwrap_or("?");
        let message =
            format!("target '{other}', a dependency of '{target_name}', is not built yet");
        note(log, NOT_BUILT, message);
    }
    let packages = target
        .get("packageProductDependencies")
        .and_then(Value::as_array);
    if packages.is_some_and(|a| !a.is_empty()) {
        let message = "Swift package dependencies of the target are not resolved or built";
        note(log, NOT_BUILT, message.to_string());
    }
    for (_, phase) in project.children(target, "buildPhases") {
        let name = text(phase, "name").unwrap_or_default();
        match text(phase, "isa") {
            Some("PBXCopyFilesBuildPhase") => {
                let message = format!("build phase '{name}' (copy files, for example an embedded extension) is not run yet");
                note(log, NOT_BUILT, message);
            }
            Some("PBXShellScriptBuildPhase") => {
                note(
                    log,
                    NOT_BUILT,
                    format!("shell script phase '{name}' is not run"),
                );
            }
            _ => {}
        }
    }

    let places = locations(project);
    let mut sources = Vec::new();
    for file in phase_files(project, target, "PBXSourcesBuildPhase", &places) {
        let shown = &file.name;
        let path = file.path.map_err(|why| {
            error(
                &project.file,
                format!("source {shown} cannot be located: {why}"),
            )
        })?;
        if path
            .extension()
            .is_none_or(|e| !e.eq_ignore_ascii_case("swift"))
        {
            note(
                log,
                NOT_BUILT,
                format!("source {shown} is not Swift and is not compiled"),
            );
        } else if !path.is_file() {
            return Err(error(&path, format!("source {shown} does not exist")));
        } else if !sources.contains(&path) {
            sources.push(path);
        }
    }
    if sources.is_empty() {
        let message = format!("target '{target_name}' compiles no Swift file");
        return Err(error(&project.file, message));
    }

    let mut resources = Vec::new();
    let mut catalogs = Vec::new();
    let mut asset_catalogs = Vec::new();
    for file in phase_files(project, target, "PBXResourcesBuildPhase", &places) {
        let shown = &file.name;
        let skipped = |why: String| format!("resource {shown} is not copied: {why}");
        match file.path {
            Err(why) => note(log, RESOURCE_SKIPPED, skipped(why)),
            Ok(path) => match classify(&path) {
                Resource::Unsupported(what) => {
                    note(log, RESOURCE_SKIPPED, skipped(what.to_string()))
                }
                _ if !path.exists() => {
                    let why = format!("{} does not exist", path.display());
                    note(log, RESOURCE_SKIPPED, skipped(why));
                }
                Resource::Catalog => {
                    if !catalogs.contains(&path) {
                        catalogs.push(path);
                    }
                }
                Resource::Assets => {
                    if !asset_catalogs.contains(&path) {
                        asset_catalogs.push(path);
                    }
                }
                Resource::Copy => resources.push(path),
            },
        }
    }

    let info = build_info(project, &vars, info_file.as_deref(), log)?;
    let asset_settings = assets::Settings {
        app_icon: app_icon.unwrap_or_else(|| "AppIcon".to_string()),
        accent,
        symbols,
        extensions,
        ipad: device_family.contains(&2),
        min_ios: min_ios
            .split('.')
            .next()
            .and_then(|major| major.parse().ok())
            .unwrap_or(0),
        write_car: std::env::var_os("OPENIOS_EXPERIMENTAL_CAR").is_some_and(|v| v == "1"),
    };
    Ok(Plan {
        product,
        module,
        bundle_id,
        marketing_version,
        build_number,
        min_ios,
        swiftc_extra: flags.args,
        sources,
        resources,
        catalogs,
        assets: asset_catalogs,
        asset_settings,
        info,
        device_family,
    })
}

/// The Info.plist: the project's file, with the keys that `INFOPLIST_KEY_*`
/// settings generate when `GENERATE_INFOPLIST_FILE` is `YES`.
fn build_info(
    project: &Project,
    vars: &Vars,
    info_file: Option<&str>,
    log: &mut dyn Write,
) -> Result<Option<plist::Dictionary>, Diagnostic> {
    let note = |log: &mut dyn Write, code: &'static str, message: String| {
        report(log, &warning(code, &project.file, &message));
    };
    let mut key_unknown = Vec::new();
    let generate = vars
        .get("GENERATE_INFOPLIST_FILE", &mut key_unknown)
        .is_some_and(|v| v.eq_ignore_ascii_case("YES"));
    let keys: Vec<(String, String)> = vars
        .settings
        .keys()
        .filter_map(|name| {
            let short = name.strip_prefix("INFOPLIST_KEY_")?;
            let value = vars.get(name, &mut key_unknown).unwrap_or_default();
            Some((short.to_string(), value))
        })
        .collect();
    for name in key_unknown {
        let message = format!("build setting {name} is not defined; it is empty");
        note(log, SETTING_IGNORED, message);
    }
    let generated = if generate {
        let region = text(&project.root, "developmentRegion").unwrap_or("en");
        let generated = infokeys::generate(&keys, region);
        for message in generated.notes {
            note(log, SETTING_IGNORED, message);
        }
        Some(generated.info)
    } else {
        if !keys.is_empty() {
            let message =
                "INFOPLIST_KEY_ settings are not applied: GENERATE_INFOPLIST_FILE is not YES";
            note(log, SETTING_IGNORED, message.to_string());
        }
        None
    };
    let from_file = match info_file {
        Some(file) => Some(read_info(project, vars, file, log)?),
        None => None,
    };
    // A key the Info.plist file has wins over a generated one.
    let info = match (from_file, generated) {
        (Some(mut file), Some(generated)) => {
            for (key, value) in generated {
                if !file.contains_key(&key) {
                    file.insert(key, value);
                }
            }
            Some(file)
        }
        (file, generated) => file.or(generated),
    };
    Ok(info)
}

/// Reads the Info.plist and expands its variables.
fn read_info(
    project: &Project,
    vars: &Vars,
    file: &str,
    log: &mut dyn Write,
) -> Result<plist::Dictionary, Diagnostic> {
    let path = project.dir.join(file);
    let shown = path.display().to_string();
    let value = plist::Value::from_file(&path)
        .map_err(|e| error(&path, format!("cannot read the Info.plist {shown}: {e}")))?;
    let plist::Value::Dictionary(mut info) = value else {
        return Err(error(&path, format!("{shown} is not a dictionary")));
    };
    let mut unknown = Vec::new();
    for (_, value) in info.iter_mut() {
        vars.expand_plist(value, &mut unknown);
    }
    for name in unknown {
        let message = format!("Info.plist: build setting {name} is not defined; it is empty");
        report(log, &warning(SETTING_IGNORED, &path, &message));
    }
    Ok(info)
}

/// Adds the file, or the files of the folder, with their path in the app.
fn read_resource(path: &Path, files: &mut Vec<(String, Vec<u8>)>, log: &mut dyn Write) {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return;
    };
    // A file of a variant group lives in its language's folder.
    let region = path
        .parent()
        .and_then(Path::file_name)
        .and_then(|n| n.to_str())
        .filter(|n| n.to_ascii_lowercase().ends_with(".lproj"));
    let first = match region {
        Some(region) if path.is_file() => format!("{region}/{name}"),
        _ => name.to_string(),
    };
    let mut pending = vec![(path.to_path_buf(), first)];
    while let Some((path, inside)) = pending.pop() {
        let Ok(kind) = std::fs::symlink_metadata(&path).map(|m| m.file_type()) else {
            continue;
        };
        let failure = if kind.is_symlink() {
            Some("a link is not followed".to_string())
        } else if kind.is_dir() {
            match std::fs::read_dir(&path) {
                Ok(entries) => {
                    for entry in entries.flatten() {
                        let child = entry.file_name().to_string_lossy().into_owned();
                        pending.push((entry.path(), format!("{inside}/{child}")));
                    }
                    None
                }
                Err(e) => Some(format!("cannot read it: {e}")),
            }
        } else {
            match std::fs::read(&path) {
                Ok(bytes) => {
                    files.push((inside.clone(), bytes));
                    None
                }
                Err(e) => Some(format!("cannot read it: {e}")),
            }
        };
        if let Some(why) = failure {
            let message = format!("resource {inside} is not copied: {why}");
            report(log, &warning(RESOURCE_SKIPPED, &path, &message));
        }
    }
}

/// Compiles a string catalog into the `.lproj` files of the app.
fn read_catalog(path: &Path, files: &mut Vec<(String, Vec<u8>)>, log: &mut dyn Write) {
    let Some(table) = path.file_stem().and_then(|s| s.to_str()) else {
        return;
    };
    let shown = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let compiled = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read it: {e}"))
        .and_then(|text| catalog::compile(table, &text));
    match compiled {
        Ok(compiled) => {
            files.extend(compiled.files);
            for why in compiled.notes {
                let message = format!("string catalog {shown}: {why}");
                report(log, &warning(RESOURCE_SKIPPED, path, &message));
            }
        }
        Err(why) => {
            let message = format!("resource {shown} is not compiled: {why}");
            report(log, &warning(RESOURCE_SKIPPED, path, &message));
        }
    }
}

/// Builds the application target of the project at `xcodeproj`.
pub fn build(args: &BuildArgs, xcodeproj: &Path) -> Result<Built, Diagnostic> {
    let refused_flags = [
        ("--product", args.product.is_some(), "a package"),
        ("--release", args.release, "--configuration Release"),
        ("--module-name", args.module_name.is_some(), "PRODUCT_NAME"),
        (
            "--min-ios",
            args.min_ios.is_some(),
            "IPHONEOS_DEPLOYMENT_TARGET",
        ),
    ];
    if let Some((flag, _, instead)) = refused_flags.iter().find(|(_, given, _)| *given) {
        let message = format!("{flag} does not apply to an Xcode project build; see {instead}");
        return Err(refused(xcodeproj, message));
    }
    let mut log = std::io::stderr();
    let project = Project::load(xcodeproj)?;
    let configuration = args.configuration.as_deref().unwrap_or("Debug");
    let plan = plan(&project, args.target.as_deref(), configuration, &mut log)?;

    let output = args
        .output
        .clone()
        .unwrap_or_else(|| PathBuf::from(format!("{}.app", plan.product)));
    let file = output.display().to_string();
    if plan.sources.iter().any(|input| same_file(&output, input)) {
        let message = format!("-o {file} is an input file; refusing to overwrite it");
        return Err(Diagnostic::file_error(PATH_CONFLICT, &file, message));
    }
    let valid = |v: &Option<String>| v.clone().filter(|v| app::version(v).is_ok());
    let defaults = app::Defaults {
        id: plan
            .bundle_id
            .clone()
            .filter(|id| app::bundle_id(id).is_ok()),
        version: valid(&plan.marketing_version),
        build: valid(&plan.build_number),
    };
    let app = app::options_for(args, Some(&output), defaults)?;

    let sdk = toolchain::developer_dir(args.sdk.as_deref(), var(toolchain::SDK_VAR))
        .and_then(|dir| toolchain::find_sdk(&dir))
        .map_err(setup)?;
    let path = var("PATH");
    let swiftc =
        toolchain::find_swiftc(var(toolchain::SWIFTC_VAR), path.as_deref()).map_err(setup)?;
    let linker = toolchain::find_linker(var(toolchain::LLD_VAR), path.as_deref()).map_err(setup)?;

    let temp =
        TempDir::new().map_err(|e| internal(format!("cannot create a temporary folder: {e}")))?;
    let plugin = macro_plugin(&mut log);
    let mut sources = prepare(&plan.sources, temp.path(), &mut log)?;
    let compiled_assets = assets::compile(&plan.assets, &plan.asset_settings);
    let assets_at = plan.assets.first().map_or(project.file.as_path(), |p| p);
    for why in &compiled_assets.notes {
        let message = format!("asset catalog: {why}");
        report(&mut log, &warning(RESOURCE_SKIPPED, assets_at, &message));
    }
    if let Some(symbols) = &compiled_assets.symbols {
        let path = temp.path().join("GeneratedAssetSymbols.swift");
        std::fs::write(&path, symbols)
            .map_err(|e| internal(format!("cannot write a temporary file: {e}")))?;
        sources.push(path);
    }
    let shim = foundation_shim(&swiftc, &sdk, &plan.min_ios, temp.path(), &mut log);
    let mut objects = Vec::new();
    if app.as_ref().is_some_and(|options| options.mirror.is_some()) {
        objects.push(add_mirror(
            &swiftc,
            &sdk,
            &plan.min_ios,
            temp.path(),
            &mut sources,
        )?);
    }
    let job = toolchain::Job {
        sdk: &sdk,
        min_ios: &plan.min_ios,
        module: &plan.module,
        swiftc_extra: &plan.swiftc_extra,
        plugin: plugin.as_deref(),
        shim: shim.as_deref(),
        module_cache: &temp.path().join("cache"),
        sources: &sources,
        object: &temp.path().join("main.o"),
        objects: &objects,
        executable: &temp.path().join("executable"),
    };
    let commands = [
        ("swiftc", &swiftc, toolchain::swiftc_args(&job)),
        ("linker", &linker, toolchain::linker_args(&job)),
    ];
    for (what, program, tool_args) in commands {
        if args.show_commands {
            let shown: Vec<_> = tool_args.iter().map(|a| a.to_string_lossy()).collect();
            let _ = writeln!(log, "{what}: {} {}", program.display(), shown.join(" "));
        }
        run_tool(what, program, &tool_args, temp.path())?;
    }

    let mut bytes = std::fs::read(job.executable)
        .map_err(|e| internal(format!("cannot read the linked executable: {e}")))?;
    let dirs = [
        temp.path(),
        sdk.root.as_path(),
        sdk.resources.as_path(),
        project.dir.as_path(),
    ];
    HostPaths::new(&dirs, var).scrub(&mut bytes, &mut log);
    match &app {
        Some(options) => {
            let mut files = Vec::new();
            for resource in &plan.resources {
                read_resource(resource, &mut files, &mut log);
            }
            for catalog in &plan.catalogs {
                read_catalog(catalog, &mut files, &mut log);
            }
            for (path, bytes) in compiled_assets.files {
                if files.iter().any(|(taken, _)| *taken == path) {
                    let message =
                        format!("asset {path} is not copied: the app has a file of that name");
                    report(&mut log, &warning(RESOURCE_SKIPPED, assets_at, &message));
                } else {
                    files.push((path, bytes));
                }
            }
            let mut info = plan.info;
            match info.as_mut() {
                Some(info) => {
                    for (key, value) in compiled_assets.info {
                        if !info.contains_key(&key) {
                            info.insert(key, value);
                        }
                    }
                }
                None if !compiled_assets.info.is_empty() => {
                    let message = "the app has no Info.plist, so the icon and accent color keys of the asset catalog are not set";
                    report(&mut log, &warning(RESOURCE_SKIPPED, assets_at, message));
                }
                None => {}
            }
            let overrides = [
                ("CFBundleIdentifier", &args.bundle_id),
                ("CFBundleShortVersionString", &args.app_version),
                ("CFBundleVersion", &args.build_number),
            ];
            for (key, value) in overrides {
                if let (Some(info), Some(value)) = (info.as_mut(), value) {
                    info.insert(key.to_string(), plist::Value::String(value.clone()));
                }
            }
            let contents = app::Contents {
                name: &plan.product,
                executable: bytes,
                sdk_version: &sdk.version,
                resources: &[],
                project: Some(ProjectParts {
                    info,
                    device_family: plan.device_family,
                    files,
                }),
            };
            app::write(options, contents, &output, &mut log)?;
        }
        None => write_atomic(&output, &bytes).map_err(|e| {
            let message = format!("cannot write {file}: {e}");
            Diagnostic::file_error(CANNOT_WRITE, &file, message)
        })?,
    }
    Ok(Built {
        output,
        bundles: Vec::new(),
        app: app.map(|options| options.kind),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/xcodeproj/Demo.xcodeproj"
    );

    fn demo() -> Project {
        Project::load(Path::new(FIXTURE)).unwrap()
    }

    fn planned(target: Option<&str>, configuration: &str) -> (Result<Plan, Diagnostic>, String) {
        let mut log = Vec::new();
        let plan = plan(&demo(), target, configuration, &mut log);
        (plan, String::from_utf8(log).unwrap())
    }

    #[test]
    fn finds_the_project_by_file_or_folder() {
        let fixtures = Path::new(FIXTURE).parent().unwrap().to_path_buf();
        for given in [fixtures.clone(), PathBuf::from(FIXTURE)] {
            let found = project_dir(&[given]).unwrap().unwrap();
            assert!(found.ends_with("Demo.xcodeproj"));
        }
        assert!(project_dir(&[PathBuf::from("a.swift")]).unwrap().is_none());
        assert!(project_dir(&[fixtures.join("Demo")]).unwrap().is_none());
        let both = [PathBuf::from(FIXTURE), PathBuf::from("a.swift")];
        assert!(project_dir(&both).is_err());
        let missing = project_dir(&[fixtures.join("None.xcodeproj")]).unwrap_err();
        assert_eq!(missing.code, PROJECT_REFUSED);
    }

    /// The oracle harness (`openios debug oracle-gen`) is read by this
    /// reader: target, bundle id, sources, Inter files and Info.plist keys.
    /// This needs no Apple SDK; compiling it does.
    #[test]
    fn plans_the_oracle_harness_project() {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
        let dir = std::env::temp_dir().join(format!("openios-oracle-plan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        crate::oracle::generate_into(&fixtures, &dir).unwrap();
        let project = Project::load(&dir.join("OracleHarness.xcodeproj")).unwrap();
        let mut log = Vec::new();
        let plan = plan(&project, None, "Debug", &mut log);
        let log = String::from_utf8(log).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let plan = plan.unwrap();
        assert_eq!(plan.product, "OracleHarness");
        assert_eq!(plan.bundle_id.as_deref(), Some("dev.openios.oracleharness"));
        assert_eq!(plan.min_ios, "17.0");
        assert_eq!(plan.device_family, [1]);
        let names = |paths: &[PathBuf]| -> Vec<String> {
            paths
                .iter()
                .filter_map(|p| Some(p.file_name()?.to_str()?.to_string()))
                .collect()
        };
        let sources = names(&plan.sources);
        assert!(
            sources.contains(&"OracleApp.swift".to_string()),
            "{sources:?}"
        );
        assert!(sources.contains(&"08-background-overlay.swift".to_string()));
        let resources = names(&plan.resources);
        for font in [
            "Inter-Regular.ttf",
            "Inter-Medium.ttf",
            "Inter-SemiBold.ttf",
            "Inter-Bold.ttf",
        ] {
            assert!(resources.contains(&font.to_string()), "{resources:?}");
        }
        let info = plan.info.unwrap();
        for key in ["UIFileSharingEnabled", "LSSupportsOpeningDocumentsInPlace"] {
            assert_eq!(
                info.get(key).and_then(plist::Value::as_boolean),
                Some(true),
                "{key}"
            );
        }
        assert!(info.contains_key("UILaunchScreen"));
        assert!(!log.contains("error"), "{log}");
    }

    #[test]
    fn selects_the_application_target() {
        let project = demo();
        let target = select_target(&project, None).unwrap();
        assert_eq!(text(target, "name"), Some("Demo"));
        assert!(select_target(&project, Some("Demo")).is_ok());
        for wanted in ["DemoShare", "Nope"] {
            let message = select_target(&project, Some(wanted)).unwrap_err().message;
            assert!(message.contains("Demo"), "{message}");
        }
    }

    #[test]
    fn merges_settings_with_inherited_values() {
        let (plan, log) = planned(None, "Debug");
        let plan = plan.unwrap();
        assert_eq!(plan.product, "Demo App");
        assert_eq!(plan.module, "Demo_App");
        assert_eq!(plan.bundle_id.as_deref(), Some("com.example.Demo-App"));
        assert_eq!(plan.min_ios, "17.0", "the target wins over the project");
        assert_eq!(plan.marketing_version.as_deref(), Some("2.1"));
        assert_eq!(plan.build_number.as_deref(), Some("7"));
        assert_eq!(plan.device_family, [1, 2]);
        let args: Vec<_> = plan
            .swiftc_extra
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args.join(" "),
            "-swift-version 5 -D DEBUG -D PROJECT_FLAG -D EXTRA \
             -enable-upcoming-feature ExistentialAny"
        );
        assert!(
            log.contains("warning[OI2103]") && log.contains("'-Xfrontend'"),
            "{log}"
        );
        let (release, _) = planned(None, "Release");
        let release = release.unwrap();
        assert_eq!(release.product, "Demo");
        assert_eq!(release.min_ios, "16.4");
        assert!(release.marketing_version.is_none());
        let missing = planned(None, "Staging").0.unwrap_err();
        assert!(
            missing.message.contains("Debug, Release"),
            "{}",
            missing.message
        );
    }

    #[test]
    fn resolves_sources_through_groups() {
        let plan = planned(None, "Debug").0.unwrap();
        let root = Path::new(FIXTURE).parent().unwrap();
        let expected = [
            root.join("Demo/DemoApp.swift"),
            root.join("Demo/Views/ContentView.swift"),
        ];
        assert_eq!(plan.sources, expected);
    }

    #[test]
    fn resolves_each_source_tree() {
        let text = |tree: &str, path: &str| {
            format!(
                "{{ rootObject = P; objects = {{ P = {{ isa = PBXProject; mainGroup = G; }};\n\
                 G = {{ isa = PBXGroup; path = Top; sourceTree = SOURCE_ROOT; children = (F); }};\n\
                 F = {{ isa = PBXFileReference; path = \"{path}\"; sourceTree = \"{tree}\"; }}; }}; }}"
            )
        };
        let place = |tree: &str, path: &str| {
            let project = Project::parse(&text(tree, path), "p".into(), "/root".into()).unwrap();
            locations(&project).remove("F").unwrap()
        };
        let normal = |p: PathBuf| p.to_string_lossy().replace('\\', "/");
        assert_eq!(
            normal(place("<group>", "a.swift").unwrap()),
            "/root/Top/a.swift"
        );
        assert_eq!(
            normal(place("SOURCE_ROOT", "x/a.swift").unwrap()),
            "/root/x/a.swift"
        );
        assert_eq!(
            normal(place("<absolute>", "/abs/a.swift").unwrap()),
            "/abs/a.swift"
        );
        let built = place("BUILT_PRODUCTS_DIR", "a.swift").unwrap_err();
        assert!(built.contains("BUILT_PRODUCTS_DIR"), "{built}");
    }

    #[test]
    fn classifies_resources_and_reports_the_unsupported_ones() {
        for (name, copied) in [
            ("PrivacyInfo.xcprivacy", true),
            ("data.json", true),
            ("logo.PNG", true),
            ("Assets.xcassets", false),
            ("Icon.icon", false),
            ("Localizable.stringsdict", true),
            ("de.lproj/Localizable.strings", true),
            ("Main.storyboard", false),
            ("View.xib", false),
            ("Model.xcdatamodeld", false),
        ] {
            assert_eq!(
                classify(Path::new(name)) == Resource::Copy,
                copied,
                "{name}"
            );
        }
        let (plan, log) = planned(None, "Debug");
        let names: Vec<_> = plan
            .unwrap()
            .resources
            .iter()
            .filter_map(|r| Some(r.file_name()?.to_str()?.to_string()))
            .collect();
        assert_eq!(names, ["PrivacyInfo.xcprivacy", "data.json"]);
        // Asset catalogs are compiled, not reported as skipped.
        assert_eq!(classify(Path::new("A.xcassets")), Resource::Assets);
        let catalogs = planned(None, "Debug").0.unwrap().assets;
        assert!(catalogs.iter().any(|p| p.ends_with("Assets.xcassets")));
        assert!(!log.contains("Assets.xcassets"), "{log}");
        assert!(!log.contains("Localizable.xcstrings"), "{log}");
        assert_eq!(classify(Path::new("L.xcstrings")), Resource::Catalog);
    }

    /// A project with a variant group, a catalog, and the given settings.
    fn localized(settings: &str) -> Project {
        let text = format!(
            "{{ rootObject = P; objects = {{
              P = {{ isa = PBXProject; mainGroup = G; developmentRegion = tr; targets = (T); }};
              G = {{ isa = PBXGroup; path = App; sourceTree = SOURCE_ROOT; children = (V, C); }};
              V = {{ isa = PBXVariantGroup; name = Localizable.strings; sourceTree = \"<group>\";
                     children = (VE, VT); }};
              VE = {{ isa = PBXFileReference; name = en; path = en.lproj/Localizable.strings;
                      sourceTree = \"<group>\"; }};
              VT = {{ isa = PBXFileReference; name = tr; path = tr.lproj/Localizable.strings;
                      sourceTree = \"<group>\"; }};
              C = {{ isa = PBXFileReference; path = InfoPlist.xcstrings; sourceTree = \"<group>\"; }};
              BV = {{ isa = PBXBuildFile; fileRef = V; }};
              BC = {{ isa = PBXBuildFile; fileRef = C; }};
              RP = {{ isa = PBXResourcesBuildPhase; files = (BV, BC); }};
              T = {{ isa = PBXNativeTarget; name = L; productType = \"{APPLICATION}\";
                     buildPhases = (RP); buildConfigurationList = CL; }};
              CL = {{ isa = XCConfigurationList; buildConfigurations = (CF); }};
              CF = {{ isa = XCBuildConfiguration; name = Debug; buildSettings = {{ {settings} }}; }};
            }}; }}"
        );
        Project::parse(&text, "p".into(), "/root".into()).unwrap()
    }

    #[test]
    fn resolves_variant_group_files_into_lproj_folders() {
        let project = localized("");
        let target = project.targets()[0];
        let places = locations(&project);
        let found = phase_files(&project, target, "PBXResourcesBuildPhase", &places);
        let mut paths: Vec<String> = found
            .into_iter()
            .map(|f| f.path.unwrap().to_string_lossy().replace('\\', "/"))
            .collect();
        paths.sort();
        assert_eq!(
            paths,
            [
                "/root/App/InfoPlist.xcstrings",
                "/root/App/en.lproj/Localizable.strings",
                "/root/App/tr.lproj/Localizable.strings",
            ]
        );
    }

    #[test]
    fn places_copied_strings_in_their_lproj_folder() {
        let dir = std::env::temp_dir().join(format!("openios-lproj-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("tr.lproj")).unwrap();
        std::fs::write(dir.join("tr.lproj/Localizable.strings"), "\"a\" = \"b\";").unwrap();
        std::fs::write(dir.join("plain.json"), "{}").unwrap();
        let mut files = Vec::new();
        let mut log = Vec::new();
        read_resource(
            &dir.join("tr.lproj/Localizable.strings"),
            &mut files,
            &mut log,
        );
        read_resource(&dir.join("plain.json"), &mut files, &mut log);
        let _ = std::fs::remove_dir_all(&dir);
        let names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["tr.lproj/Localizable.strings", "plain.json"]);
    }

    #[test]
    fn compiles_a_catalog_file_into_lproj_files() {
        let dir = std::env::temp_dir().join(format!("openios-catalog-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("InfoPlist.xcstrings");
        std::fs::write(
            &path,
            r#"{"sourceLanguage": "en", "strings": {"K": {"localizations": {
            "tr": {"stringUnit": {"state": "translated", "value": "Anahtar"}}}}}}"#,
        )
        .unwrap();
        let (mut files, mut log) = (Vec::new(), Vec::new());
        read_catalog(&path, &mut files, &mut log);
        std::fs::write(&path, "{").unwrap();
        read_catalog(&path, &mut files, &mut log);
        let _ = std::fs::remove_dir_all(&dir);
        let names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names,
            ["en.lproj/InfoPlist.strings", "tr.lproj/InfoPlist.strings"]
        );
        let log = String::from_utf8(log).unwrap();
        assert!(
            log.contains("warning[OI2102]") && log.contains("not compiled"),
            "{log}"
        );
    }

    fn info_of(settings: &str, file: Option<&str>) -> (Option<plist::Dictionary>, String) {
        let project = localized(settings);
        let vars = Vars::new(
            merge(&Settings::new(), &settings_of(&project)),
            "L",
            &project,
        );
        let mut log = Vec::new();
        let info = build_info(&project, &vars, file, &mut log).unwrap();
        (info, String::from_utf8(log).unwrap())
    }

    fn settings_of(project: &Project) -> Settings {
        let target = project.targets()[0];
        let list = text(target, "buildConfigurationList");
        configuration(project, list, "Debug").unwrap().0
    }

    #[test]
    fn generates_info_from_settings_without_an_info_plist_file() {
        let (info, log) = info_of(
            "GENERATE_INFOPLIST_FILE = YES; PRODUCT_NAME = L;              INFOPLIST_KEY_NSCameraUsageDescription = \"Scan $(PRODUCT_NAME)\";              INFOPLIST_KEY_UILaunchScreen_Generation = YES; INFOPLIST_KEY_Bogus = x;",
            None,
        );
        let info = info.unwrap();
        let get = |k: &str| info.get(k).and_then(|v| v.as_string());
        assert_eq!(get("NSCameraUsageDescription"), Some("Scan L"));
        assert_eq!(get("CFBundleDevelopmentRegion"), Some("tr"));
        assert!(info.contains_key("UILaunchScreen"));
        assert!(
            log.contains("INFOPLIST_KEY_Bogus") && log.contains("OI2103"),
            "{log}"
        );
    }

    #[test]
    fn ignores_info_keys_unless_the_info_plist_is_generated() {
        let (info, log) = info_of("INFOPLIST_KEY_NSCameraUsageDescription = Hi;", None);
        assert!(info.is_none());
        assert!(log.contains("GENERATE_INFOPLIST_FILE is not YES"), "{log}");
        let (info, log) = info_of("PRODUCT_NAME = L;", None);
        assert!(info.is_none() && log.is_empty());
    }

    #[test]
    fn keys_of_the_info_plist_file_win_over_generated_ones() {
        let plist = Path::new(FIXTURE)
            .parent()
            .unwrap()
            .join("Demo/Resources/Info.plist");
        let project = localized(
            "GENERATE_INFOPLIST_FILE = YES; INFOPLIST_KEY_NSCameraUsageDescription = Generated;              INFOPLIST_KEY_CFBundleDisplayName = Shown;",
        );
        let vars = Vars::new(settings_of(&project), "L", &project);
        let mut log = Vec::new();
        let file = plist.to_string_lossy().into_owned();
        let info = build_info(&project, &vars, Some(&file), &mut log)
            .unwrap()
            .unwrap();
        let get = |k: &str| info.get(k).and_then(|v| v.as_string());
        assert_eq!(get("NSCameraUsageDescription"), Some("Used for L"));
        assert_eq!(get("CFBundleDisplayName"), Some("Shown"));
    }

    #[test]
    fn reports_what_is_not_built() {
        let log = planned(None, "Debug").1;
        assert!(
            log.contains("target 'DemoShare'") && log.contains("OI2104"),
            "{log}"
        );
        assert!(log.contains("Embed Foundation Extensions"), "{log}");
        assert!(log.contains("Legacy.m is not Swift"), "{log}");
    }

    #[test]
    fn expands_the_info_plist() {
        let plan = planned(None, "Debug").0.unwrap();
        let info = plan.info.unwrap();
        let get = |key: &str| {
            info.get(key)
                .and_then(|v| v.as_string())
                .unwrap()
                .to_string()
        };
        assert_eq!(get("CFBundleExecutable"), "Demo App");
        assert_eq!(get("CFBundleIdentifier"), "com.example.Demo-App");
        assert_eq!(get("CFBundleName"), "Demo-App");
        assert_eq!(get("CFBundlePackageType"), "APPL");
        assert_eq!(get("CFBundleShortVersionString"), "2.1");
        assert_eq!(get("CFBundleVersion"), "7");
        assert_eq!(get("DemoModule"), "Demo_App-");
        assert_eq!(get("NSCameraUsageDescription"), "Used for Demo");
        assert!(info.get("LSRequiresIPhoneOS").is_some());
        let log = planned(None, "Debug").1;
        assert!(log.contains("NOT_DEFINED_ANYWHERE"), "{log}");
    }

    fn vars(pairs: &[(&str, &str)]) -> Vars {
        let settings = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Vars::new(settings, "T", &demo())
    }

    #[test]
    fn expands_variables_and_modifiers() {
        let vars = vars(&[
            ("A", "my app 2"),
            ("B", "$(A)!"),
            ("LOOP", "$(LOOP)"),
            ("NAME", "A"),
        ]);
        let mut unknown = Vec::new();
        let mut run = |text: &str| vars.expand(text, 0, &mut unknown);
        assert_eq!(run("$(A:rfc1034identifier)"), "my-app-2");
        assert_eq!(run("${A:c99extidentifier}"), "my_app_2");
        assert_eq!(run("$(B)"), "my app 2!");
        assert_eq!(run("$(A:upper):$(A:lower)"), "MY APP 2:my app 2");
        assert_eq!(run("$(MISSING:default=x)"), "x");
        assert_eq!(run("$($(NAME))"), "my app 2");
        assert_eq!(run("cost $5 and $"), "cost $5 and $");
        assert_eq!(run("$(unterminated"), "$(unterminated");
        assert_eq!(run("$(PRODUCT_BUNDLE_PACKAGE_TYPE)"), "APPL");
        assert_eq!(run("$(EXECUTABLE_NAME)"), "T");
        assert_eq!(run("[$(NOPE)] [$(A:bogus)] [$(LOOP)]"), "[] [my app 2] []");
        assert_eq!(c99("9 lives"), "_9_lives");
        assert!(unknown.iter().any(|u| u == "NOPE"));
        assert!(unknown.iter().any(|u| u.starts_with("A:bogus")));
        assert!(unknown.iter().any(|u| u.starts_with("LOOP")));
    }

    #[test]
    fn passes_on_only_flags_it_understands() {
        let flags = swift_flags(
            Some("6.0"),
            "DEBUG BAD-NAME DEBUG",
            "-DX -D Y \"-Dz\" -warn-concurrency -strict-concurrency=complete -Ounchecked \
             -enable-upcoming-feature InferSendableFromCaptures",
        );
        let args: Vec<_> = flags.args.iter().map(|a| a.to_string_lossy()).collect();
        assert_eq!(
            args.join(" "),
            "-swift-version 6 -D DEBUG -D X -D Y -D z -warn-concurrency \
             -strict-concurrency=complete -enable-upcoming-feature InferSendableFromCaptures"
        );
        assert_eq!(flags.notes.len(), 2, "{:?}", flags.notes);
        assert!(flags.notes[0].contains("BAD-NAME"));
        assert!(flags.notes[1].contains("-Ounchecked"));
        assert!(swift_flags(Some("3"), "", "").notes[0].contains("SWIFT_VERSION"));
        assert!(swift_flags(None, "", "").args.is_empty());
    }

    #[test]
    fn splits_words_with_quotes() {
        assert_eq!(words("a  'b c' \"d\"e '' f"), ["a", "b c", "de", "", "f"]);
    }
}
