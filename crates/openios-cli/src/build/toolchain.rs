//! The user-supplied Apple SDK, the compiler and linker, and their arguments.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::json;

pub const SDK_VAR: &str = "OPENIOS_SDK";
pub const SWIFTC_VAR: &str = "OPENIOS_SWIFTC";
pub const LLD_VAR: &str = "OPENIOS_LLD";

/// The name of the Swift SDK in the generated bundle, and its target triple.
pub const SDK_ID: &str = "arm64-apple-ios";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(
        "no Apple SDK given: pass --sdk <Developer dir> or set OPENIOS_SDK to the \
         Xcode.app/Contents/Developer folder of your own copy (OpenIOS ships no Apple files)"
    )]
    NoSdk,
    #[error("not a usable Developer folder: missing {what} under {dir}")]
    BadSdk { what: &'static str, dir: String },
    #[error("{var} names {path}, which is not a file")]
    BadOverride { var: &'static str, path: String },
    #[error(
        "swiftc not found: install a Swift toolchain and add it to PATH, or set OPENIOS_SWIFTC"
    )]
    NoSwiftc,
    #[error("linker not found: set OPENIOS_LLD to rust-lld, or put rustc on PATH ({0})")]
    NoLinker(String),
    #[error("{name} not found in {dir}, the folder of swiftc; a package build needs it")]
    NoTool { name: &'static str, dir: String },
    #[error(
        "SDKROOT is not set: SwiftPM needs the Windows SDK of the Swift toolchain to compile \
         Package.swift. The Swift installer sets it for new terminals \
         (...\\Platforms\\<version>\\Windows.platform\\Developer\\SDKs\\Windows.sdk)"
    )]
    NoHostSdk,
    #[error("cannot learn the host triple from 'swiftc -print-target-info': {0}")]
    NoHostTriple(String),
    #[error("a Swift SDK bundle cannot name a path that is not UTF-8: {0}")]
    NotUtf8(String),
}

/// The files of the SDK that compiling and linking need.
#[derive(Debug)]
pub struct Sdk {
    /// `iPhoneOS<version>.sdk`
    pub root: PathBuf,
    pub version: String,
    /// The Swift resource directory of the default Xcode toolchain.
    pub resources: PathBuf,
    /// `libclang_rt.ios.a`
    pub builtins: PathBuf,
}

/// The `--sdk` folder, else `OPENIOS_SDK`.
pub fn developer_dir(flag: Option<&Path>, var: Option<OsString>) -> Result<PathBuf, Error> {
    flag.map(Path::to_path_buf)
        .or_else(|| var.filter(|v| !v.is_empty()).map(PathBuf::from))
        .ok_or(Error::NoSdk)
}

pub fn find_sdk(developer: &Path) -> Result<Sdk, Error> {
    let developer = absolute(developer);
    let missing = |what| Error::BadSdk {
        what,
        dir: developer.display().to_string(),
    };
    let (_, root, version) = entries(&developer.join("Platforms/iPhoneOS.platform/Developer/SDKs"))
        .filter_map(|path| {
            let name = path.file_name()?.to_str()?;
            if !(name.starts_with("iPhoneOS") && name.ends_with(".sdk")) {
                return None;
            }
            let version = sdk_version(&path)?;
            Some((numbers(&version), path, version))
        })
        .max()
        .ok_or_else(|| missing("an iPhoneOS*.sdk with SDKSettings.json"))?;
    let usr = developer.join("Toolchains/XcodeDefault.xctoolchain/usr/lib");
    let resources = usr.join("swift");
    if !resources.join("iphoneos").is_dir() {
        return Err(missing(
            "Toolchains/XcodeDefault.xctoolchain/usr/lib/swift/iphoneos",
        ));
    }
    let (_, builtins) = entries(&usr.join("clang"))
        .filter_map(|path| {
            let version = numbers(path.file_name()?.to_str()?);
            let library = path.join("lib/darwin/libclang_rt.ios.a");
            library.is_file().then_some((version, library))
        })
        .max()
        .ok_or_else(|| missing("lib/clang/<version>/lib/darwin/libclang_rt.ios.a"))?;
    Ok(Sdk {
        root,
        version,
        resources,
        builtins,
    })
}

/// The paths in a directory; none if it cannot be listed.
fn entries(dir: &Path) -> impl Iterator<Item = PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
}

fn sdk_version(sdk: &Path) -> Option<String> {
    let text = std::fs::read_to_string(sdk.join("SDKSettings.json")).ok()?;
    let settings: serde_json::Value = serde_json::from_str(&text).ok()?;
    Some(settings.get("Version")?.as_str()?.to_string())
}

/// `"21.0.0"` as numbers, for comparing versions.
fn numbers(version: &str) -> Vec<u32> {
    version.split('.').map_while(|n| n.parse().ok()).collect()
}

fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

pub fn executable(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

/// Searches the directories of a `PATH` value; relative ones are skipped, so
/// that nothing is picked up from the current directory.
fn on_path(name: &str, path: Option<&OsStr>) -> Option<PathBuf> {
    std::env::split_paths(path?)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(executable(name)))
        .find(|file| file.is_file())
}

fn overridden(var: &'static str, value: Option<OsString>) -> Result<Option<PathBuf>, Error> {
    let Some(path) = value.filter(|v| !v.is_empty()).map(PathBuf::from) else {
        return Ok(None);
    };
    if !path.is_file() {
        return Err(Error::BadOverride {
            var,
            path: path.display().to_string(),
        });
    }
    Ok(Some(absolute(&path)))
}

pub fn find_swiftc(var: Option<OsString>, path: Option<&OsStr>) -> Result<PathBuf, Error> {
    match overridden(SWIFTC_VAR, var)? {
        Some(file) => Ok(file),
        None => on_path("swiftc", path).ok_or(Error::NoSwiftc),
    }
}

/// `OPENIOS_LLD`, else the `rust-lld` of the Rust toolchain on `PATH`.
pub fn find_linker(var: Option<OsString>, path: Option<&OsStr>) -> Result<PathBuf, Error> {
    if let Some(file) = overridden(LLD_VAR, var)? {
        return Ok(file);
    }
    let rustc = on_path("rustc", path).ok_or_else(|| no_linker("rustc is not on PATH"))?;
    let output = Command::new(rustc)
        .args(["--print", "sysroot"])
        .output()
        .map_err(|e| no_linker(&format!("cannot run rustc: {e}")))?;
    if !output.status.success() {
        return Err(no_linker("'rustc --print sysroot' failed"));
    }
    let sysroot = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
    rust_lld(&sysroot).ok_or_else(|| no_linker("this Rust toolchain has no rust-lld"))
}

fn no_linker(why: &str) -> Error {
    Error::NoLinker(why.to_string())
}

/// `<sysroot>/lib/rustlib/<host>/bin/rust-lld`
fn rust_lld(sysroot: &Path) -> Option<PathBuf> {
    entries(&sysroot.join("lib/rustlib"))
        .map(|host| host.join("bin").join(executable("rust-lld")))
        .find(|file| file.is_file())
}

/// A tool from the folder of `swiftc`.
pub fn beside(swiftc: &Path, name: &'static str) -> Result<PathBuf, Error> {
    let dir = swiftc.parent().unwrap_or(Path::new("."));
    let tool = dir.join(executable(name));
    if tool.is_file() {
        return Ok(tool);
    }
    Err(Error::NoTool {
        name,
        dir: dir.display().to_string(),
    })
}

/// On Windows the manifest cannot be compiled without `SDKROOT`.
pub fn check_host_sdk(windows: bool, sdkroot: Option<OsString>) -> Result<(), Error> {
    if windows && sdkroot.is_none_or(|v| v.is_empty()) {
        return Err(Error::NoHostSdk);
    }
    Ok(())
}

/// The triple this host's `swiftc` builds for by default.
pub fn host_triple(swiftc: &Path) -> Result<String, Error> {
    let output = Command::new(swiftc)
        .arg("-print-target-info")
        .output()
        .map_err(|e| Error::NoHostTriple(e.to_string()))?;
    if !output.status.success() {
        return Err(Error::NoHostTriple(format!(
            "it failed ({})",
            output.status
        )));
    }
    parse_triple(&output.stdout)
}

fn parse_triple(json: &[u8]) -> Result<String, Error> {
    let info: serde_json::Value =
        serde_json::from_slice(json).map_err(|e| Error::NoHostTriple(e.to_string()))?;
    info["target"]["triple"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| Error::NoHostTriple("no target.triple in its output".to_string()))
}

/// A path as the bundle's JSON spells it, with `/` on Windows.
fn json_path(path: &Path) -> Result<String, Error> {
    let text = path
        .to_str()
        .ok_or_else(|| Error::NotUtf8(path.display().to_string()))?;
    Ok(if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text.to_string()
    })
}

/// The files of a Swift SDK artifact bundle that makes SwiftPM on `host` build
/// for iOS with the user's Apple SDK. `linker` must be named `ld64.lld`.
pub fn bundle_files(
    sdk: &Sdk,
    host: &str,
    librarian: &Path,
    linker: &Path,
) -> Result<[(&'static str, String); 3], Error> {
    let info = json!({
        "schemaVersion": "1.0",
        "artifacts": { "openios": {
            "type": "swiftSDK",
            "version": "0.0.1",
            "variants": [{ "path": ".", "supportedTriples": [host] }],
        }},
    });
    let root = json_path(&sdk.root)?;
    let static_resources = sdk.resources.with_file_name("swift_static");
    let swift_sdk = json!({
        "schemaVersion": "4.0",
        "targetTriples": { SDK_ID: {
            "sdkRootPath": root,
            "swiftResourcesPath": json_path(&sdk.resources)?,
            "swiftStaticResourcesPath": json_path(&static_resources)?,
            "toolsetPaths": ["toolset.json"],
        }},
    });
    let options = [
        format!("-use-ld={}", json_path(linker)?),
        // Without it clang takes a linker given by path for an old ld64.
        "-Xclang-linker".into(),
        "-mlinker-version=1000".into(),
        // clang reads the SDK version stamped into the binary from here.
        "-Xclang-linker".into(),
        "-isysroot".into(),
        "-Xclang-linker".into(),
        root,
        "-F".into(),
        json_path(&sdk.root.join("System/Library/SubFrameworks"))?,
    ];
    let toolset = json!({
        "schemaVersion": "1.0",
        "librarian": { "path": json_path(librarian)? },
        "swiftCompiler": { "extraCLIOptions": options },
        // `-S` leaves out the debug map, which names object files on this host.
        "linker": { "extraCLIOptions": ["-rpath", "/usr/lib/swift", "-S"] },
    });
    let text = |value: serde_json::Value| format!("{value:#}\n");
    Ok([
        ("info.json", text(info)),
        ("swift-sdk.json", text(swift_sdk)),
        ("toolset.json", text(toolset)),
    ])
}

/// Copies the linker to the name by which it acts as `ld64.lld`, unless an
/// up-to-date copy is there.
pub fn copy_linker(from: &Path, to: &Path) -> std::io::Result<()> {
    let source = std::fs::metadata(from)?;
    let current = std::fs::symlink_metadata(to).is_ok_and(|copy| {
        copy.is_file()
            && copy.len() == source.len()
            && matches!((copy.modified(), source.modified()), (Ok(a), Ok(b)) if a >= b)
    });
    if !current {
        super::stage::remove(to)?;
        std::fs::copy(from, to)?;
    }
    Ok(())
}

/// What one build compiles and links.
pub struct Job<'a> {
    pub sdk: &'a Sdk,
    pub min_ios: &'a str,
    pub module: &'a str,
    /// More arguments for swiftc, after the module name.
    pub swiftc_extra: &'a [OsString],
    /// The SwiftData macro plugin, if it could be provided.
    pub plugin: Option<&'a Path>,
    /// The folder of the `FoundationEssentials` shim module, if it was built.
    pub shim: Option<&'a Path>,
    pub module_cache: &'a Path,
    pub sources: &'a [PathBuf],
    pub object: &'a Path,
    /// More objects to link, after `object`.
    pub objects: &'a [PathBuf],
    pub executable: &'a Path,
}

fn push(args: &mut Vec<OsString>, more: &[&dyn AsRef<OsStr>]) {
    args.extend(more.iter().map(|a| (*a).as_ref().to_os_string()));
}

pub fn swiftc_args(job: &Job) -> Vec<OsString> {
    let target = format!("arm64-apple-ios{}", job.min_ios);
    let mut args = Vec::new();
    push(
        &mut args,
        &[
            &"-target",
            &target,
            &"-sdk",
            &job.sdk.root,
            &"-resource-dir",
            &job.sdk.resources,
            &"-module-cache-path",
            &job.module_cache,
            // Its source excerpts agree with `#sourceLocation`; the default
            // style numbers them by the lines of the temporary copy.
            &"-diagnostic-style",
            &"llvm",
            &"-parse-as-library",
            &"-module-name",
            &job.module,
        ],
    );
    args.extend(job.swiftc_extra.iter().cloned());
    args.extend(super::plugin::CROSS_IMPORT.iter().map(OsString::from));
    if let Some(plugin) = job.plugin {
        args.extend(super::plugin::swiftc_flags(plugin));
    }
    if let Some(shim) = job.shim {
        args.extend(super::plugin::shim_flags(shim));
    }
    push(&mut args, &[&"-wmo", &"-c"]);
    args.extend(job.sources.iter().map(|s| s.as_os_str().to_os_string()));
    push(&mut args, &[&"-o", &job.object]);
    args
}

pub fn linker_args(job: &Job) -> Vec<OsString> {
    let sdk = &job.sdk.root;
    let mut args = Vec::new();
    push(
        &mut args,
        &[
            &"-flavor",
            &"darwin",
            &"-arch",
            &"arm64",
            &"-platform_version",
            &"ios",
            &job.min_ios,
            &job.sdk.version,
            &"-syslibroot",
            sdk,
            &"-L",
            &sdk.join("usr/lib/swift"),
            &"-L",
            &job.sdk.resources.join("iphoneos"),
            &"-F",
            &sdk.join("System/Library/Frameworks"),
            &"-F",
            &sdk.join("System/Library/SubFrameworks"),
            &"-lSystem",
            &"-lobjc",
            &"-lswiftCore",
            &"-framework",
            &"SwiftUI",
            &"-framework",
            &"Foundation",
            &job.sdk.builtins,
            &"-rpath",
            &"/usr/lib/swift",
            &"-ObjC",
            // No debug map: it would name files on this host.
            &"-S",
            &job.object,
        ],
    );
    args.extend(job.objects.iter().map(|o| o.as_os_str().to_os_string()));
    push(&mut args, &[&"-o", &job.executable]);
    args
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A fresh, empty directory for one test.
    pub fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("openios-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    pub fn touch(path: PathBuf, contents: &str) -> PathBuf {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, contents).unwrap();
        path
    }

    #[test]
    fn the_flag_wins_over_the_variable() {
        let var = || Some(OsString::from("from-var"));
        let flag = Path::new("from-flag");
        assert_eq!(developer_dir(Some(flag), var()).unwrap(), flag);
        assert_eq!(developer_dir(None, var()).unwrap(), Path::new("from-var"));
        for var in [None, Some(OsString::new())] {
            let message = developer_dir(None, var).unwrap_err().to_string();
            assert!(message.contains("--sdk") && message.contains("OPENIOS_SDK"));
        }
    }

    #[test]
    fn finds_the_newest_sdk_and_builtins() {
        let dir = scratch("sdk");
        let error = find_sdk(&dir).unwrap_err().to_string();
        assert!(error.contains("iPhoneOS*.sdk"), "{error}");
        let sdks = dir.join("Platforms/iPhoneOS.platform/Developer/SDKs");
        for (name, version) in [("iPhoneOS9.3.sdk", "9.3"), ("iPhoneOS27.1.sdk", "27.1")] {
            let json = format!("{{\"Version\":\"{version}\"}}");
            touch(sdks.join(name).join("SDKSettings.json"), &json);
        }
        let usr = dir.join("Toolchains/XcodeDefault.xctoolchain/usr/lib");
        assert!(find_sdk(&dir).is_err());
        std::fs::create_dir_all(usr.join("swift/iphoneos")).unwrap();
        assert!(find_sdk(&dir).is_err());
        for version in ["9", "30"] {
            let library = format!("clang/{version}/lib/darwin/libclang_rt.ios.a");
            touch(usr.join(library), "");
        }
        let sdk = find_sdk(&dir).unwrap();
        assert_eq!(sdk.version, "27.1");
        assert!(sdk.root.ends_with("iPhoneOS27.1.sdk"));
        let builtins = "clang/30/lib/darwin/libclang_rt.ios.a";
        assert!(sdk.builtins.ends_with(builtins));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_tools_are_explained() {
        let dir = scratch("tools");
        let path = Some(dir.as_os_str());
        assert!(matches!(find_swiftc(None, path), Err(Error::NoSwiftc)));
        assert!(matches!(find_swiftc(None, None), Err(Error::NoSwiftc)));
        assert!(matches!(find_linker(None, path), Err(Error::NoLinker(_))));
        let gone = Some(dir.join("gone").into_os_string());
        let error = find_swiftc(gone.clone(), path).unwrap_err().to_string();
        assert!(error.starts_with("OPENIOS_SWIFTC names"), "{error}");
        let error = find_linker(gone, path).unwrap_err().to_string();
        assert!(error.starts_with("OPENIOS_LLD names"), "{error}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn tools_come_from_the_variable_or_the_path() {
        let dir = scratch("found");
        let swiftc = touch(dir.join(executable("swiftc")), "");
        let found = find_swiftc(None, Some(dir.as_os_str())).unwrap();
        assert_eq!(found, swiftc);
        let var = Some(swiftc.clone().into_os_string());
        assert_eq!(find_linker(var, None).unwrap(), swiftc);
        let bin = dir.join("lib/rustlib/some-host/bin");
        let lld = touch(bin.join(executable("rust-lld")), "");
        assert_eq!(rust_lld(&dir), Some(lld));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn generates_the_swift_sdk_bundle() {
        let sdk = Sdk {
            root: "/dev/iPhoneOS27.1.sdk".into(),
            version: "27.1".into(),
            resources: "/tc/usr/lib/swift".into(),
            builtins: "/rt.a".into(),
        };
        let librarian = Path::new("/bin/llvm-ar");
        let linker = Path::new("/w d/ld64.lld");
        let files = bundle_files(&sdk, "some-host-triple", librarian, linker).unwrap();
        let [info, swift_sdk, toolset] =
            files.map(|(_, text)| serde_json::from_str::<serde_json::Value>(&text).unwrap());
        let variant = &info["artifacts"]["openios"]["variants"][0];
        assert_eq!(variant["supportedTriples"], json!(["some-host-triple"]));
        let slashes = |v: &serde_json::Value| v.as_str().unwrap().replace('\\', "/");
        let target = &swift_sdk["targetTriples"]["arm64-apple-ios"];
        assert_eq!(slashes(&target["sdkRootPath"]), "/dev/iPhoneOS27.1.sdk");
        let static_resources = slashes(&target["swiftStaticResourcesPath"]);
        assert_eq!(static_resources, "/tc/usr/lib/swift_static");
        assert_eq!(target["toolsetPaths"], json!(["toolset.json"]));
        assert_eq!(slashes(&toolset["librarian"]["path"]), "/bin/llvm-ar");
        let options = toolset["swiftCompiler"]["extraCLIOptions"]
            .as_array()
            .unwrap();
        let line = options.iter().map(slashes).collect::<Vec<_>>().join("|");
        assert!(line.starts_with("-use-ld=/w d/ld64.lld|"), "{line}");
        assert!(line.contains("-Xclang-linker|-mlinker-version=1000"));
        assert!(line.contains("-Xclang-linker|-isysroot|-Xclang-linker|/dev/iPhoneOS27.1.sdk"));
        assert!(line.contains("-F|/dev/iPhoneOS27.1.sdk/System/Library/SubFrameworks"));
        let rpath = &toolset["linker"]["extraCLIOptions"];
        assert_eq!(*rpath, json!(["-rpath", "/usr/lib/swift", "-S"]));
    }

    #[test]
    fn explains_what_a_package_build_lacks() {
        let dir = scratch("beside");
        let swiftc = touch(dir.join(executable("swiftc")), "");
        let error = beside(&swiftc, "llvm-ar").unwrap_err().to_string();
        assert!(error.starts_with("llvm-ar not found"), "{error}");
        let tool = touch(dir.join(executable("llvm-ar")), "");
        assert_eq!(beside(&swiftc, "llvm-ar").unwrap(), tool);
        let error = check_host_sdk(true, None).unwrap_err().to_string();
        assert!(error.contains("SDKROOT"), "{error}");
        assert!(check_host_sdk(true, Some(OsString::new())).is_err());
        assert!(check_host_sdk(true, Some("x".into())).is_ok());
        assert!(check_host_sdk(false, None).is_ok());
        let json = br#"{"target":{"triple":"x86_64-unknown-linux-gnu"}}"#;
        assert_eq!(parse_triple(json).unwrap(), "x86_64-unknown-linux-gnu");
        assert!(parse_triple(b"{}").is_err());
        let copy = dir.join("copy");
        for contents in ["one", "three"] {
            std::fs::write(&swiftc, contents).unwrap();
            copy_linker(&swiftc, &copy).unwrap();
            assert_eq!(std::fs::read_to_string(&copy).unwrap(), contents);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn builds_the_argument_lists() {
        let sdk = Sdk {
            root: "/s d k".into(),
            version: "27.1".into(),
            resources: "/res".into(),
            builtins: "/rt.a".into(),
        };
        let sources = [PathBuf::from("a b.swift"), PathBuf::from("c.swift")];
        let job = Job {
            sdk: &sdk,
            min_ios: "17.0",
            module: "App1",
            swiftc_extra: &[],
            plugin: None,
            shim: None,
            module_cache: Path::new("/cache"),
            sources: &sources,
            object: Path::new("/main.o"),
            objects: &[],
            executable: Path::new("/app"),
        };
        let line = |args: Vec<OsString>| -> String {
            let args: Vec<_> = args
                .iter()
                .map(|a| a.to_string_lossy().replace('\\', "/"))
                .collect();
            args.join("|")
        };
        assert_eq!(
            line(swiftc_args(&job)),
            "-target|arm64-apple-ios17.0|-sdk|/s d k|-resource-dir|/res|-module-cache-path|/cache|\
             -diagnostic-style|llvm|-parse-as-library|-module-name|App1|-Xfrontend|-enable-cross-import-overlays|-wmo|-c|a b.swift|\
             c.swift|-o|/main.o"
        );
        let with = Job {
            plugin: Some(Path::new("/p/openios-macros")),
            shim: Some(Path::new("/shim")),
            ..job
        };
        let text = line(swiftc_args(&with));
        assert!(
            text.contains("-load-plugin-executable|/p/openios-macros#SwiftDataMacros|"),
            "{text}"
        );
        assert!(
            text.contains(
                "-I|/shim|-Xfrontend|-import-module|-Xfrontend|FoundationEssentials|-wmo"
            ),
            "{text}"
        );
        assert_eq!(
            line(linker_args(&job)),
            "-flavor|darwin|-arch|arm64|-platform_version|ios|17.0|27.1|-syslibroot|/s d k|\
             -L|/s d k/usr/lib/swift|-L|/res/iphoneos|-F|/s d k/System/Library/Frameworks|\
             -F|/s d k/System/Library/SubFrameworks|-lSystem|-lobjc|-lswiftCore|\
             -framework|SwiftUI|-framework|Foundation|/rt.a|-rpath|/usr/lib/swift|-ObjC|\
             -S|/main.o|-o|/app"
        );
    }
}
