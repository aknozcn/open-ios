//! The user-supplied Apple SDK, the compiler and linker, and their arguments.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const SDK_VAR: &str = "OPENIOS_SDK";
pub const SWIFTC_VAR: &str = "OPENIOS_SWIFTC";
pub const LLD_VAR: &str = "OPENIOS_LLD";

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

fn executable(name: &str) -> String {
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

/// What one build compiles and links.
pub struct Job<'a> {
    pub sdk: &'a Sdk,
    pub min_ios: &'a str,
    pub module: &'a str,
    pub module_cache: &'a Path,
    pub sources: &'a [PathBuf],
    pub object: &'a Path,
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
            &"-wmo",
            &"-c",
        ],
    );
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
            &job.object,
            &"-o",
            &job.executable,
        ],
    );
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

    fn touch(path: PathBuf, contents: &str) -> PathBuf {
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
            module_cache: Path::new("/cache"),
            sources: &sources,
            object: Path::new("/main.o"),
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
             -diagnostic-style|llvm|-parse-as-library|-module-name|App1|-wmo|-c|a b.swift|c.swift|\
             -o|/main.o"
        );
        assert_eq!(
            line(linker_args(&job)),
            "-flavor|darwin|-arch|arm64|-platform_version|ios|17.0|27.1|-syslibroot|/s d k|\
             -L|/s d k/usr/lib/swift|-L|/res/iphoneos|-F|/s d k/System/Library/Frameworks|\
             -F|/s d k/System/Library/SubFrameworks|-lSystem|-lobjc|-lswiftCore|\
             -framework|SwiftUI|-framework|Foundation|/rt.a|-rpath|/usr/lib/swift|-ObjC|\
             /main.o|-o|/app"
        );
    }
}
