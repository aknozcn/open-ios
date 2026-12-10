//! Packaging a built executable as an unsigned `.app` folder or `.ipa` archive.

use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use openios_preview::{Diagnostic, PATH_CONFLICT};

use super::stage::{self, cannot_write, SKIPPED_LINK};
use super::zip::{self, crc32};
use super::{internal, BuildArgs, BUNDLE_UNSUPPORTED, NO_FILE};
use crate::output::{rename, write_atomic};

const DEFAULT_VERSION: &str = "1.0";
const DEFAULT_BUILD: &str = "1";

const INFO: &str = "Info.plist";
const PKG_INFO: &str = "PkgInfo";
/// Lists what we wrote into an `.app` folder, so that only an unchanged folder
/// of ours is ever replaced.
const RECORD: &str = ".openios-output";
const RECORD_HEADER: &str = "openios app output 1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    App,
    Ipa,
}

impl Kind {
    /// What the extension of `-o` asks for.
    pub fn of(output: &Path) -> Option<Self> {
        let extension = output.extension()?;
        if extension.eq_ignore_ascii_case("app") {
            Some(Self::App)
        } else if extension.eq_ignore_ascii_case("ipa") {
            Some(Self::Ipa)
        } else {
            None
        }
    }
}

/// How to package the executable.
#[derive(Debug)]
pub struct Options {
    pub kind: Kind,
    id: String,
    version: String,
    build: String,
    /// The token of the mirror agent, for a `--mirror` build.
    pub mirror: Option<String>,
}

/// A bundle identifier: segments of ASCII letters, digits and `-`, joined by `.`.
pub fn bundle_id(text: &str) -> Result<String, String> {
    let segment =
        |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if text.split('.').all(segment) {
        Ok(text.to_string())
    } else {
        Err("expected ASCII letters, digits, '-' and '.', without empty segments".to_string())
    }
}

/// An app version or build number: one to three numbers joined by `.`.
pub fn version(text: &str) -> Result<String, String> {
    let number = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    let parts: Vec<&str> = text.split('.').collect();
    if parts.len() <= 3 && parts.iter().all(|p| number(p)) {
        Ok(text.to_string())
    } else {
        Err("expected one to three numbers separated by '.', such as 1.0".to_string())
    }
}

fn unsupported(file: &str, message: String) -> Diagnostic {
    Diagnostic::file_error(BUNDLE_UNSUPPORTED, file, message)
}

/// Values an Xcode project supplies where the arguments give none.
#[derive(Default)]
pub struct Defaults {
    pub id: Option<String>,
    pub version: Option<String>,
    pub build: Option<String>,
}

/// The packaging the arguments ask for, checked before anything is built.
pub fn options(args: &BuildArgs) -> Result<Option<Options>, Diagnostic> {
    options_for(args, args.output.as_deref(), Defaults::default())
}

/// [`options`] for an output that is not necessarily `-o`, with defaults.
pub fn options_for(
    args: &BuildArgs,
    output: Option<&Path>,
    defaults: Defaults,
) -> Result<Option<Options>, Diagnostic> {
    let Some((output, kind)) = output.and_then(|o| Some((o, Kind::of(o)?))) else {
        let flags = [
            ("--bundle-id", args.bundle_id.is_some()),
            ("--app-version", args.app_version.is_some()),
            ("--build-number", args.build_number.is_some()),
            ("--mirror", args.mirror),
        ];
        return match flags.iter().find(|(_, given)| *given) {
            None => Ok(None),
            Some((flag, _)) => Err(unsupported(
                NO_FILE,
                format!("{flag} applies only when -o names a .app or .ipa"),
            )),
        };
    };
    let Some(id) = args.bundle_id.clone().or(defaults.id) else {
        let message = "a .app or .ipa needs --bundle-id, such as com.example.app".to_string();
        return Err(unsupported(&output.display().to_string(), message));
    };
    if kind == Kind::App {
        replaceable(output)?;
    }
    Ok(Some(Options {
        kind,
        id,
        version: (args.app_version.clone().or(defaults.version)).unwrap_or(DEFAULT_VERSION.into()),
        build: (args.build_number.clone().or(defaults.build)).unwrap_or(DEFAULT_BUILD.into()),
        mirror: args.mirror.then(crate::mirror::agent::new_token),
    }))
}

/// The minimum iOS version an arm64 Mach-O declares.
fn minimum_ios(executable: &[u8]) -> Option<String> {
    let word = |at: usize| {
        let bytes = executable.get(at..at.checked_add(4)?)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    };
    if word(0)? != 0xfeed_facf {
        return None;
    }
    let mut at = 32_usize;
    for _ in 0..word(16)? {
        let version = match word(at)? {
            // LC_BUILD_VERSION for iOS, or the older LC_VERSION_MIN_IPHONEOS.
            0x32 if word(at + 8)? == 2 => Some(word(at + 12)?),
            0x25 => Some(word(at + 8)?),
            _ => None,
        };
        if let Some(v) = version {
            let (major, minor, patch) = (v >> 16, (v >> 8) & 0xff, v & 0xff);
            return Some(match patch {
                0 => format!("{major}.{minor}"),
                _ => format!("{major}.{minor}.{patch}"),
            });
        }
        let size = usize::try_from(word(at + 4)?).ok().filter(|s| *s >= 8)?;
        at = at.checked_add(size)?;
    }
    None
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

enum Value<'a> {
    Text(&'a str),
    True,
    Integers(&'a [u32]),
    Texts(&'a [&'a str]),
    EmptyDict,
}

impl Value<'_> {
    fn xml(&self) -> String {
        let array = |items: Vec<String>| format!("<array>{}</array>", items.concat());
        match self {
            Self::Text(text) => format!("<string>{}</string>", escape(text)),
            Self::True => "<true/>".to_string(),
            Self::Integers(all) => array(
                all.iter()
                    .map(|n| format!("<integer>{n}</integer>"))
                    .collect(),
            ),
            Self::Texts(all) => array(all.iter().map(|t| Self::Text(t).xml()).collect()),
            Self::EmptyDict => "<dict/>".to_string(),
        }
    }
}

fn info_plist(options: &Options, name: &str, sdk_version: &str, minimum: &str) -> String {
    use Value::{EmptyDict, Integers, Text, Texts, True};
    let sdk_name = format!("iphoneos{sdk_version}");
    let entries = [
        ("CFBundleDevelopmentRegion", Text("en")),
        ("CFBundleDisplayName", Text(name)),
        ("CFBundleExecutable", Text(name)),
        ("CFBundleIdentifier", Text(&options.id)),
        ("CFBundleInfoDictionaryVersion", Text("6.0")),
        ("CFBundleName", Text(name)),
        ("CFBundlePackageType", Text("APPL")),
        ("CFBundleShortVersionString", Text(&options.version)),
        ("CFBundleSupportedPlatforms", Texts(&["iPhoneOS"])),
        ("CFBundleVersion", Text(&options.build)),
        ("DTPlatformName", Text("iphoneos")),
        ("DTPlatformVersion", Text(sdk_version)),
        ("DTSDKName", Text(&sdk_name)),
        ("LSRequiresIPhoneOS", True),
        ("MinimumOSVersion", Text(minimum)),
        // iPhone only: iPad support has not been verified.
        ("UIDeviceFamily", Integers(&[1])),
        ("UILaunchScreen", EmptyDict),
        ("UIRequiredDeviceCapabilities", Texts(&["arm64"])),
        (
            "UISupportedInterfaceOrientations",
            Texts(&[
                "UIInterfaceOrientationPortrait",
                "UIInterfaceOrientationLandscapeLeft",
                "UIInterfaceOrientationLandscapeRight",
            ]),
        ),
    ];
    let body: String = entries
        .iter()
        .map(|(key, value)| format!("\t<key>{key}</key>\n\t{}\n", value.xml()))
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<dict>\n{body}</dict>\n</plist>\n"
    )
}

/// The files of an app, by their `/`-separated path inside it.
type Files = BTreeMap<String, Vec<u8>>;

/// Whether a name can be one segment of a path in the app.
fn plain_name(name: &str) -> bool {
    !matches!(name, "" | "." | "..")
        && !name
            .chars()
            .any(|c| c.is_control() || c == '/' || c == '\\')
}

/// Adds the files of one resource folder. Links are skipped and reported.
fn add_folder(files: &mut Files, dir: &Path, log: &mut dyn Write) -> Result<(), Diagnostic> {
    let mut pending = vec![(dir.to_path_buf(), String::new())];
    while let Some((path, prefix)) = pending.pop() {
        let shown = path.display().to_string();
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| plain_name(n))
            .ok_or_else(|| {
                unsupported(&shown, format!("cannot package the file name of {shown}"))
            })?;
        let inside = format!("{prefix}{name}");
        let read = |e: io::Error| internal(format!("cannot read {shown}: {e}"));
        let kind = std::fs::symlink_metadata(&path).map_err(read)?.file_type();
        if kind.is_symlink() {
            let message = "link or junction not followed; it is missing from the app";
            stage::report(log, &stage::warning(SKIPPED_LINK, &path, message));
        } else if kind.is_dir() {
            for entry in std::fs::read_dir(&path).map_err(read)? {
                pending.push((entry.map_err(read)?.path(), format!("{inside}/")));
            }
        } else if kind.is_file() {
            files.insert(inside, std::fs::read(&path).map_err(read)?);
        } else {
            return Err(unsupported(&shown, format!("{shown} is not a file")));
        }
    }
    Ok(())
}

/// What goes into the app.
pub struct Contents<'a> {
    /// The executable's name, which also names the app.
    pub name: &'a str,
    pub executable: Vec<u8>,
    pub sdk_version: &'a str,
    /// Resource folders, placed at the root of the app.
    pub resources: &'a [PathBuf],
    /// Set for an Xcode project build.
    pub project: Option<ProjectParts>,
}

/// What an Xcode project build adds to the app.
pub struct ProjectParts {
    /// The project's Info.plist with its variables expanded, if it has one.
    pub info: Option<plist::Dictionary>,
    /// `UIDeviceFamily` for the Info.plist if it has none.
    pub device_family: Vec<u32>,
    /// Resource files by their path in the app.
    pub files: Vec<(String, Vec<u8>)>,
}

/// The project's Info.plist plus the keys Xcode always adds; the executable
/// name is always ours.
fn project_info_plist(
    mut info: plist::Dictionary,
    options: &Options,
    name: &str,
    sdk_version: &str,
    minimum: &str,
    family: &[u32],
) -> Result<Vec<u8>, Diagnostic> {
    use plist::Value::{Array, Integer, String as Text};
    let text = |s: &str| Text(s.to_string());
    let mut missing = |key: &str, value: plist::Value| {
        if !info.contains_key(key) {
            info.insert(key.to_string(), value);
        }
    };
    missing("CFBundleDevelopmentRegion", text("en"));
    missing("CFBundleIdentifier", text(&options.id));
    missing("CFBundleInfoDictionaryVersion", text("6.0"));
    missing("CFBundleName", text(name));
    missing("CFBundlePackageType", text("APPL"));
    missing("CFBundleShortVersionString", text(&options.version));
    missing("CFBundleVersion", text(&options.build));
    missing("CFBundleSupportedPlatforms", Array(vec![text("iPhoneOS")]));
    missing("DTPlatformName", text("iphoneos"));
    missing("DTPlatformVersion", text(sdk_version));
    missing("DTSDKName", text(&format!("iphoneos{sdk_version}")));
    missing("MinimumOSVersion", text(minimum));
    let family = family.iter().map(|n| Integer((*n).into())).collect();
    missing("UIDeviceFamily", Array(family));
    info.insert("CFBundleExecutable".to_string(), text(name));
    let mut bytes = Vec::new();
    plist::Value::Dictionary(info)
        .to_writer_xml(&mut bytes)
        .map_err(|e| internal(format!("cannot write Info.plist: {e}")))?;
    Ok(bytes)
}

/// The Info.plist `bytes` with the keys of the mirror agent added.
fn with_mirror(bytes: &[u8], token: &str) -> Result<Vec<u8>, Diagnostic> {
    let value = plist::Value::from_reader(io::Cursor::new(bytes)).map_err(|e| {
        internal(format!(
            "cannot read the Info.plist to add the mirror keys: {e}"
        ))
    })?;
    let Some(mut info) = value.into_dictionary() else {
        return Err(internal("the Info.plist is not a dictionary".to_string()));
    };
    crate::mirror::agent::patch_info(&mut info, token);
    let mut out = Vec::new();
    plist::Value::Dictionary(info)
        .to_writer_xml(&mut out)
        .map_err(|e| internal(format!("cannot write Info.plist: {e}")))?;
    Ok(out)
}

fn collect(
    options: &Options,
    contents: Contents,
    log: &mut dyn Write,
) -> Result<Files, Diagnostic> {
    let name = contents.name;
    let reserved = [INFO, PKG_INFO, RECORD];
    if !plain_name(name) || reserved.iter().any(|r| r.eq_ignore_ascii_case(name)) {
        let message = format!("'{name}' cannot name the executable of an app");
        return Err(unsupported(NO_FILE, message));
    }
    let minimum = minimum_ios(&contents.executable).ok_or_else(|| {
        internal("the built executable declares no minimum iOS version".to_string())
    })?;
    let mut files = Files::new();
    for dir in contents.resources {
        add_folder(&mut files, dir, log)?;
    }
    let mut plist = info_plist(options, name, contents.sdk_version, &minimum).into_bytes();
    if let Some(project) = contents.project {
        for (path, data) in project.files {
            if reserved.iter().any(|r| r.eq_ignore_ascii_case(&path)) {
                let message =
                    format!("resource {path} is skipped: the app's own file has that name");
                stage::report(log, &stage::warning("OI2102", Path::new(&path), &message));
            } else {
                files.insert(path, data);
            }
        }
        if let Some(info) = project.info {
            let (sdk, family) = (contents.sdk_version, &project.device_family);
            plist = project_info_plist(info, options, name, sdk, &minimum, family)?;
        }
    }
    if let Some(token) = &options.mirror {
        plist = with_mirror(&plist, token)?;
    }
    files.insert(INFO.to_string(), plist);
    files.insert(PKG_INFO.to_string(), b"APPL????".to_vec());
    // Compared without case, as the device's file system may.
    let lower = name.to_lowercase();
    let taken = files.keys().any(|path| {
        let first = path.split('/').next().unwrap_or_default();
        first.to_lowercase() == lower
    });
    if taken {
        let message = format!("'{name}' names both the executable and a resource folder");
        return Err(unsupported(NO_FILE, message));
    }
    files.insert(name.to_string(), contents.executable);
    Ok(files)
}

fn ipa(name: &str, files: &Files) -> Result<Vec<u8>, zip::Error> {
    let app = format!("Payload/{name}.app/");
    let mut folders = vec!["Payload/".to_string(), app.clone()];
    for path in files.keys() {
        let mut at = 0;
        while let Some(slash) = path[at..].find('/') {
            at += slash + 1;
            folders.push(format!("{app}{}", &path[..at]));
        }
    }
    folders.sort();
    folders.dedup();
    let folders = folders.into_iter().map(|name| zip::Entry {
        name,
        data: &[],
        mode: 0o755,
    });
    let members = files.iter().map(|(path, data)| zip::Entry {
        name: format!("{app}{path}"),
        data,
        mode: if path == name { 0o755 } else { 0o644 },
    });
    zip::archive(&folders.chain(members).collect::<Vec<_>>())
}

fn record_line(path: &str, data: &[u8]) -> String {
    format!("{:08x} {} {path}", crc32(data), data.len())
}

/// Whether `dir` holds nothing but files that [`RECORD`] lists, unchanged, and
/// their folders. Links are not followed and disqualify it.
fn unchanged_output(dir: &Path) -> io::Result<bool> {
    let record = dir.join(RECORD);
    if !std::fs::symlink_metadata(&record)?.is_file() {
        return Ok(false);
    }
    let record = std::fs::read_to_string(record)?;
    let mut lines = record.lines();
    if lines.next() != Some(RECORD_HEADER) {
        return Ok(false);
    }
    let listed: Vec<&str> = lines.collect();
    let paths: Vec<&str> = listed
        .iter()
        .filter_map(|line| line.splitn(3, ' ').nth(2))
        .collect();
    let mut pending = vec![(dir.to_path_buf(), String::new())];
    while let Some((folder, prefix)) = pending.pop() {
        for entry in std::fs::read_dir(folder)? {
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else {
                return Ok(false);
            };
            let path = format!("{prefix}{name}");
            let kind = entry.file_type()?;
            if kind.is_dir() {
                let inside = format!("{path}/");
                if !paths.iter().any(|p| p.starts_with(&inside)) {
                    return Ok(false);
                }
                pending.push((entry.path(), inside));
            } else if !kind.is_file() {
                return Ok(false);
            } else if path != RECORD {
                let line = record_line(&path, &std::fs::read(entry.path())?);
                if !listed.contains(&line.as_str()) {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}

/// Whether there is an earlier `.app` to replace at `output`; anything else
/// there is refused.
fn replaceable(output: &Path) -> Result<bool, Diagnostic> {
    // Without a trailing separator, which would follow a link.
    let output: PathBuf = output.components().collect();
    match std::fs::symlink_metadata(&output) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(cannot_write(&output, &e)),
        Ok(found) if found.is_dir() && unchanged_output(&output).unwrap_or(false) => {
            return Ok(true)
        }
        Ok(_) => {}
    }
    let shown = output.display().to_string();
    let message = format!(
        "-o {shown} exists and is not an unchanged .app written by openios build; \
         refusing to replace it"
    );
    Err(Diagnostic::file_error(PATH_CONFLICT, &shown, message))
}

fn fill(dir: &Path, name: &str, files: &Files) -> io::Result<()> {
    let mut record = format!("{RECORD_HEADER}\n");
    for (path, data) in files {
        let target = dir.join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&target, data)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = if path == name { 0o755 } else { 0o644 };
            std::fs::set_permissions(&target, std::fs::Permissions::from_mode(mode))?;
        }
        // Elsewhere the file system keeps no executable bit.
        #[cfg(not(unix))]
        let _ = name;
        record.push_str(&record_line(path, data));
        record.push('\n');
    }
    std::fs::write(dir.join(RECORD), record)
}

/// Writes the `.app` folder next to its place and renames it there.
fn write_folder(output: &Path, name: &str, files: &Files) -> Result<(), Diagnostic> {
    let output: PathBuf = output.components().collect();
    let sibling = |suffix: &str| {
        let file = output.file_name().unwrap_or_default().to_string_lossy();
        output.with_file_name(format!(".{file}.{}.{suffix}", std::process::id()))
    };
    let (new, old) = (sibling("tmp"), sibling("old"));
    // Fails if it exists, so nothing foreign is ever written into or removed.
    std::fs::create_dir(&new).map_err(|e| cannot_write(&new, &e))?;
    let place = || -> Result<(), Diagnostic> {
        fill(&new, name, files).map_err(|e| cannot_write(&new, &e))?;
        let failed = |e: io::Error| cannot_write(&output, &e);
        if !replaceable(&output)? {
            return rename(&new, &output).map_err(failed);
        }
        if std::fs::symlink_metadata(&old).is_ok() {
            return Err(failed(io::Error::other(
                "a leftover .old folder is in the way",
            )));
        }
        rename(&output, &old).map_err(failed)?;
        if let Err(error) = rename(&new, &output) {
            // The rename error is the one worth reporting.
            let _ = rename(&old, &output);
            return Err(failed(error));
        }
        std::fs::remove_dir_all(&old).map_err(|e| cannot_write(&old, &e))
    };
    let result = place();
    if result.is_err() {
        // The first error is the one worth reporting.
        let _ = std::fs::remove_dir_all(&new);
    }
    result
}

/// Packages `contents` as `output`.
pub fn write(
    options: &Options,
    contents: Contents,
    output: &Path,
    log: &mut dyn Write,
) -> Result<(), Diagnostic> {
    let name = contents.name;
    let files = collect(options, contents, log)?;
    match options.kind {
        Kind::App => write_folder(output, name, &files)?,
        Kind::Ipa => {
            let shown = output.display().to_string();
            let bytes = ipa(name, &files).map_err(|e| unsupported(&shown, e.to_string()))?;
            write_atomic(output, &bytes).map_err(|e| cannot_write(output, &e))?;
        }
    }
    if let Some(token) = &options.mirror {
        crate::mirror::remember_build(&options.id, token, output, log);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::stage::tests::link_dir;
    use crate::build::toolchain::tests::{scratch, touch};

    /// A Mach-O with one load command declaring `platform` and iOS 17.4.
    fn macho(platform: u32) -> Vec<u8> {
        let mut words = vec![0xfeed_facf, 0x0100_000c, 0, 2, 2, 32, 0, 0];
        words.extend([0x19, 8]);
        words.extend([0x32, 24, platform, (17 << 16) | (4 << 8), 0, 0]);
        words.iter().flat_map(|w: &u32| w.to_le_bytes()).collect()
    }

    fn options(kind: Kind) -> Options {
        Options {
            kind,
            id: "com.example.app".into(),
            version: "2.1".into(),
            build: "7".into(),
            mirror: None,
        }
    }

    fn contents<'a>(name: &'a str, resources: &'a [PathBuf]) -> Contents<'a> {
        Contents {
            name,
            executable: macho(2),
            sdk_version: "27.1",
            resources,
            project: None,
        }
    }

    fn args(line: &[&str]) -> BuildArgs {
        #[derive(clap::Parser)]
        struct Line {
            #[command(flatten)]
            build: BuildArgs,
        }
        let line = ["build", "a.swift"].iter().chain(line);
        <Line as clap::Parser>::try_parse_from(line).unwrap().build
    }

    #[test]
    fn a_mirror_build_adds_the_agent_keys_to_the_info_plist() {
        let mut with = options(Kind::App);
        with.mirror = Some("0123456789abcdef0123456789abcdef".into());
        let files = collect(&with, contents("Demo", &[]), &mut Vec::new()).unwrap();
        let info = plist::Value::from_reader(io::Cursor::new(&files["Info.plist"])).unwrap();
        let info = info.into_dictionary().unwrap();
        assert_eq!(
            info["OpenIOSMirrorToken"].as_string(),
            Some("0123456789abcdef0123456789abcdef")
        );
        assert!(info["UIBackgroundModes"].as_array().is_some());
        // Without --mirror nothing of it is there.
        let plain = collect(&options(Kind::App), contents("Demo", &[]), &mut Vec::new()).unwrap();
        let text = String::from_utf8(plain["Info.plist"].clone()).unwrap();
        assert!(!text.contains("OpenIOSMirrorToken") && !text.contains("UIBackgroundModes"));
    }

    #[test]
    fn mirror_needs_an_app_or_ipa_output() {
        let wrong = options_for(&args(&["--mirror"]), None, Defaults::default());
        assert!(wrong.is_err());
        let ok = options_for(
            &args(&["--mirror", "--bundle-id", "com.a.b"]),
            Some(Path::new("x.ipa")),
            Defaults::default(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(ok.mirror.as_deref().map(str::len), Some(32));
    }

    #[test]
    fn project_info_keeps_its_keys_and_gains_the_missing_ones() {
        let mut info = plist::Dictionary::new();
        info.insert("CFBundleExecutable".into(), "wrong".into());
        info.insert("CFBundleIdentifier".into(), "com.theirs".into());
        info.insert("MinimumOSVersion".into(), "15.0".into());
        let parts = ProjectParts {
            info: Some(info),
            device_family: vec![1, 2],
            files: vec![
                ("data.json".into(), b"{}".to_vec()),
                ("Info.plist".into(), vec![]),
            ],
        };
        let mut c = contents("Demo", &[]);
        c.project = Some(parts);
        let mut log = Vec::new();
        let files = collect(&options(Kind::App), c, &mut log).unwrap();
        assert!(String::from_utf8(log).unwrap().contains("warning[OI2102]"));
        assert_eq!(files["data.json"], b"{}");
        let info = plist::Value::from_reader(io::Cursor::new(&files["Info.plist"])).unwrap();
        let info = info.into_dictionary().unwrap();
        let get = |key: &str| {
            info.get(key)
                .and_then(|v| v.as_string())
                .unwrap()
                .to_string()
        };
        assert_eq!(get("CFBundleExecutable"), "Demo");
        assert_eq!(get("CFBundleIdentifier"), "com.theirs");
        assert_eq!(get("MinimumOSVersion"), "15.0");
        assert_eq!(get("DTPlatformName"), "iphoneos");
        assert_eq!(get("CFBundleShortVersionString"), "2.1");
        let family = info
            .get("UIDeviceFamily")
            .and_then(|v| v.as_array())
            .unwrap();
        assert_eq!(family.len(), 2);
        assert!(info.get("CFBundleSupportedPlatforms").is_some());
    }

    #[test]
    fn validates_identifiers_and_versions() {
        for good in ["a", "com.example.My-App2"] {
            assert!(bundle_id(good).is_ok(), "{good}");
        }
        for bad in ["", ".a", "a.", "a..b", "a b", "a_b", "ä", "a/b"] {
            assert!(bundle_id(bad).is_err(), "{bad}");
        }
        for good in ["1", "1.0", "10.2.33"] {
            assert!(version(good).is_ok(), "{good}");
        }
        for bad in ["", "1.", "1.0.0.0", "v1", "1 "] {
            assert!(version(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_extension_decides_and_flags_must_fit() {
        for plain in [&[][..], &["-o", "x"], &["-o", "x.bin"]] {
            assert!(super::options(&args(plain)).unwrap().is_none());
        }
        for flag in ["--bundle-id", "--app-version", "--build-number"] {
            let error = super::options(&args(&["-o", "x", flag, "1"])).unwrap_err();
            assert_eq!(error.code, "OI9009");
            assert!(error.message.starts_with(flag), "{}", error.message);
        }
        let error = super::options(&args(&["-o", "x.ipa"])).unwrap_err();
        assert!(error.message.contains("needs --bundle-id"));
        let found = super::options(&args(&["-o", "x.IPA", "--bundle-id", "a.b"]));
        let found = found.unwrap().unwrap();
        assert_eq!(found.kind, Kind::Ipa);
        assert_eq!((found.version.as_str(), found.build.as_str()), ("1.0", "1"));
    }

    #[test]
    fn reads_the_minimum_version_from_the_executable() {
        assert_eq!(minimum_ios(&macho(2)).as_deref(), Some("17.4"));
        assert_eq!(minimum_ios(&macho(1)), None);
        let whole = macho(2);
        for length in 0..whole.len() - 12 {
            assert_eq!(minimum_ios(&whole[..length]), None, "{length}");
        }
    }

    #[test]
    fn writes_an_escaped_property_list() {
        let plist = info_plist(&options(Kind::App), "A<&>B", "27.1", "17.0");
        for expected in [
            "<key>CFBundleExecutable</key>\n\t<string>A&lt;&amp;&gt;B</string>",
            "<key>CFBundleIdentifier</key>\n\t<string>com.example.app</string>",
            "<key>CFBundleShortVersionString</key>\n\t<string>2.1</string>",
            "<key>CFBundleVersion</key>\n\t<string>7</string>",
            "<key>DTSDKName</key>\n\t<string>iphoneos27.1</string>",
            "<key>MinimumOSVersion</key>\n\t<string>17.0</string>",
            "<key>UIDeviceFamily</key>\n\t<array><integer>1</integer></array>",
            "<key>UILaunchScreen</key>\n\t<dict/>",
            "<key>LSRequiresIPhoneOS</key>\n\t<true/>",
        ] {
            assert!(plist.contains(expected), "{expected}\n{plist}");
        }
        assert!(!plist.contains("A<"));
    }

    #[test]
    fn packages_an_ipa_with_resources_but_no_links() {
        let dir = scratch("ipa");
        let bundle = dir.join("P_A.bundle");
        touch(bundle.join("sub").join("seed.json"), "[]");
        touch(dir.join("outside").join("secret"), "x");
        assert!(link_dir(&dir.join("outside"), &bundle.join("linked")));
        let output = dir.join("App.ipa");
        let mut log = Vec::new();
        let resources = [bundle.clone()];
        write(
            &options(Kind::Ipa),
            contents("App", &resources),
            &output,
            &mut log,
        )
        .unwrap();
        assert!(String::from_utf8(log).unwrap().contains("warning[OI2009]"));
        assert!(zip::is_ours(&output));
        let members = zip::tests::read(&std::fs::read(&output).unwrap());
        let found: Vec<_> = members
            .iter()
            .map(|m| (m.name.as_str(), m.mode & 0o777))
            .collect();
        assert_eq!(
            found,
            [
                ("Payload/", 0o755),
                ("Payload/App.app/", 0o755),
                ("Payload/App.app/P_A.bundle/", 0o755),
                ("Payload/App.app/P_A.bundle/sub/", 0o755),
                ("Payload/App.app/App", 0o755),
                ("Payload/App.app/Info.plist", 0o644),
                ("Payload/App.app/P_A.bundle/sub/seed.json", 0o644),
                ("Payload/App.app/PkgInfo", 0o644),
            ]
        );
        assert_eq!(members[4].data, macho(2));
        stage::remove(&bundle.join("linked")).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn refuses_names_that_clash() {
        for name in ["Info.plist", "pkginfo", "a/b", ".."] {
            let error = collect(&options(Kind::App), contents(name, &[]), &mut Vec::new());
            assert_eq!(error.unwrap_err().code, "OI9009", "{name}");
        }
        let dir = scratch("clash");
        touch(dir.join("X.bundle").join("f"), "");
        let resources = [dir.join("X.bundle")];
        let clash = contents("x.bundle", &resources);
        assert!(collect(&options(Kind::App), clash, &mut Vec::new()).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn replaces_only_an_unchanged_app_of_ours() {
        let dir = scratch("app");
        touch(dir.join("P_A.bundle").join("seed.json"), "[]");
        let resources = [dir.join("P_A.bundle")];
        let out = dir.join("out");
        std::fs::create_dir(&out).unwrap();
        let app = out.join("My.app");
        let build = |resources| {
            let contents = contents("My", resources);
            write(&options(Kind::App), contents, &app, &mut Vec::new())
        };
        let refused = |why: &str| {
            let error = build(&resources[..]).unwrap_err();
            assert_eq!(error.code, "OI9004", "{why}");
            assert_eq!(replaceable(&app).unwrap_err().code, "OI9004", "{why}");
        };
        build(&resources[..]).unwrap();
        assert_eq!(std::fs::read(app.join("My")).unwrap(), macho(2));
        assert!(app.join("P_A.bundle/seed.json").is_file());
        // Replacing drops what the new build lacks, and leaves nothing behind.
        build(&[]).unwrap();
        assert!(!app.join("P_A.bundle").exists());
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 1);

        let added = touch(app.join("embedded.mobileprovision"), "theirs");
        refused("a file was added");
        std::fs::remove_file(added).unwrap();
        std::fs::create_dir(app.join("_CodeSignature")).unwrap();
        refused("a folder was added");
        std::fs::remove_dir(app.join("_CodeSignature")).unwrap();
        let outside = dir.join("outside");
        touch(outside.join("keep"), "keep");
        assert!(link_dir(&outside, &app.join("linked")));
        refused("a link was added");
        stage::remove(&app.join("linked")).unwrap();
        std::fs::write(app.join("My"), "signed").unwrap();
        refused("the executable was changed");
        assert_eq!(std::fs::read(app.join("My")).unwrap(), b"signed");

        std::fs::remove_dir_all(&app).unwrap();
        std::fs::create_dir(&app).unwrap();
        refused("a folder not of ours");
        std::fs::remove_dir(&app).unwrap();
        std::fs::write(&app, "file").unwrap();
        refused("a file");
        std::fs::remove_file(&app).unwrap();
        // A link to a genuine output of ours is still not followed.
        build(&[]).unwrap();
        let real = out.join("Real.app");
        std::fs::rename(&app, &real).unwrap();
        assert!(link_dir(&real, &app));
        refused("a link");
        assert!(real.join("My").is_file());
        stage::remove(&app).unwrap();
        assert!(outside.join("keep").is_file());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
