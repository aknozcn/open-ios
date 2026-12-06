//! The copies `openios build` compiles for a package: a staged copy of the
//! package itself, and rewrites inside SwiftPM's dependency checkouts. Every
//! path written or removed here lies below `<package>/.build/openios`.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use openios_preview::{Diagnostic, Severity, CANNOT_WRITE, INTERNAL_ERROR};

use super::rewrite::{self, Rewritten};
use super::{CANNOT_READ, PACKAGE_UNSUPPORTED};

/// The file that declares the `@State` alias in a target.
pub const SUPPORT_NAME: &str = "__openios-support.swift";
const RESOLVED: &str = "Package.resolved";

pub const SKIPPED_LINK: &str = "OI2009";
const NOT_REWRITTEN: &str = "OI2010";

/// Files with rewrites, keyed by [`key`] so that spellings do not matter.
pub type RewrittenFiles = BTreeMap<PathBuf, PathBuf>;

pub fn warning(code: &'static str, file: &Path, message: &str) -> Diagnostic {
    Diagnostic {
        severity: Severity::Warning,
        ..Diagnostic::file_error(code, &file.display().to_string(), message.to_string())
    }
}

fn cannot_read(path: &Path, error: &io::Error) -> Diagnostic {
    let shown = path.display().to_string();
    Diagnostic::file_error(CANNOT_READ, &shown, format!("cannot read {shown}: {error}"))
}

pub fn cannot_write(path: &Path, error: &io::Error) -> Diagnostic {
    let shown = path.display().to_string();
    let message = format!("cannot write {shown}: {error}");
    Diagnostic::file_error(CANNOT_WRITE, &shown, message)
}

pub fn refused(path: &Path, message: String) -> Diagnostic {
    Diagnostic::file_error(PACKAGE_UNSUPPORTED, &path.display().to_string(), message)
}

/// A comparable form of a path: links resolved as far as it exists, and case
/// folded on Windows.
pub fn key(path: &Path) -> PathBuf {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let resolved = path.ancestors().find_map(|ancestor| {
        let real = ancestor.canonicalize().ok()?;
        let rest = path.strip_prefix(ancestor).ok()?;
        Some(if rest.as_os_str().is_empty() {
            real
        } else {
            real.join(rest)
        })
    });
    let resolved = resolved.unwrap_or(path);
    if cfg!(windows) {
        PathBuf::from(resolved.to_string_lossy().to_lowercase())
    } else {
        resolved
    }
}

pub fn is_manifest(name: &OsStr) -> bool {
    name.to_str().is_some_and(|name| {
        name == "Package.swift" || (name.starts_with("Package@swift-") && name.ends_with(".swift"))
    })
}

fn is_source(path: &Path) -> bool {
    path.extension() == Some(OsStr::new("swift")) && !path.file_name().is_some_and(is_manifest)
}

/// Folders that are never staged or searched.
fn is_private(name: &OsStr) -> bool {
    name == ".build" || name == ".git"
}

/// A cheap test that spares parsing most files.
fn may_need_rewrite(bytes: &[u8]) -> bool {
    [&b"State"[..], b"#Preview"]
        .iter()
        .any(|word| bytes.windows(word.len()).any(|w| w == *word))
}

fn rewrite_text(text: &str, path: &Path) -> Result<Rewritten, Diagnostic> {
    let shown = path.display().to_string();
    // No `#sourceLocation`: lines stay put, and a second name for the same
    // file would make the compiler warn about `#fileID`.
    rewrite::rewrite_in_place(text, &shown)
        .map_err(|e| Diagnostic::file_error(INTERNAL_ERROR, &shown, e.to_string()))
}

/// Writes one diagnostic. A closed stderr is no reason to stop the build.
pub fn report(log: &mut dyn Write, note: &Diagnostic) {
    let _ = writeln!(log, "{note}");
}

fn not_utf8(path: &Path, log: &mut dyn Write) {
    let message = "not UTF-8, so it is compiled without rewrites";
    report(log, &warning(NOT_REWRITTEN, path, message));
}

/// The entries of a folder, sorted, with their types; links are not followed.
fn list(dir: &Path) -> Result<Vec<(OsString, std::fs::FileType)>, Diagnostic> {
    let read = || -> io::Result<Vec<_>> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            found.push((entry.file_name(), entry.file_type()?));
        }
        found.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(found)
    };
    read().map_err(|e| cannot_read(dir, &e))
}

/// Every regular file below `dir`, without following links or entering
/// `.build` and `.git`.
pub fn files_below(dir: &Path) -> Result<Vec<PathBuf>, Diagnostic> {
    let mut files = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for (name, kind) in list(&dir)? {
            if kind.is_dir() && !is_private(&name) {
                pending.push(dir.join(name));
            } else if kind.is_file() {
                files.push(dir.join(name));
            }
        }
    }
    files.sort();
    Ok(files)
}

/// Makes `path` a real folder. A link or junction is refused, because writing
/// and removing through it would reach outside our folder.
pub fn real_dir(path: &Path) -> Result<(), Diagnostic> {
    match std::fs::symlink_metadata(path) {
        Ok(found) if found.is_dir() => Ok(()),
        Ok(_) => {
            let shown = path.display();
            let message = format!("{shown} is a link or a file, not a folder; refusing to use it");
            Err(refused(path, message))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            std::fs::create_dir(path).map_err(|e| cannot_write(path, &e))
        }
        Err(e) => Err(cannot_read(path, &e)),
    }
}

/// Clears the read-only state, returning what to restore.
fn make_writable(path: &Path) -> io::Result<Option<std::fs::Permissions>> {
    let before = std::fs::metadata(path)?.permissions();
    if !before.readonly() {
        return Ok(None);
    }
    let mut after = before.clone();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        after.set_mode(after.mode() | 0o200);
    }
    // Elsewhere this only clears the read-only attribute.
    #[cfg(not(unix))]
    #[allow(clippy::permissions_set_readonly_false)]
    after.set_readonly(false);
    std::fs::set_permissions(path, after)?;
    Ok(Some(before))
}

/// Removes a file, folder or link below our folder. Links are removed, never
/// followed.
pub fn remove(path: &Path) -> io::Result<()> {
    let kind = match std::fs::symlink_metadata(path) {
        Ok(found) => found.file_type(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if kind.is_symlink() {
        // A junction on Windows is removed as a folder.
        std::fs::remove_file(path).or_else(|_| std::fs::remove_dir(path))
    } else if kind.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        make_writable(path)?;
        std::fs::remove_file(path)
    }
}

fn holds(path: &Path, contents: &[u8]) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
        && std::fs::read(path).is_ok_and(|old| old == contents)
}

/// Writes `contents` unless the file already holds them, so that unchanged
/// files keep their time stamps for incremental builds. Read-only files and
/// folders (SwiftPM's checkouts) stay read-only afterwards.
pub fn write_if_changed(path: &Path, contents: &[u8]) -> Result<(), Diagnostic> {
    if holds(path, contents) {
        return Ok(());
    }
    let write = || -> io::Result<()> {
        if std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) {
            let before = make_writable(path)?;
            std::fs::write(path, contents)?;
            if let Some(permissions) = before {
                std::fs::set_permissions(path, permissions)?;
            }
            return Ok(());
        }
        // Never write through a link.
        remove(path)?;
        let parent = path.parent().unwrap_or(Path::new("."));
        let before = make_writable(parent)?;
        std::fs::write(path, contents)?;
        if let Some(permissions) = before {
            std::fs::set_permissions(parent, permissions)?;
        }
        Ok(())
    };
    write().map_err(|e| cannot_write(path, &e))
}

/// Copies one unrewritten file, if its staged copy differs.
fn copy_if_changed(from: &Path, to: &Path, contents: &[u8]) -> Result<(), Diagnostic> {
    if holds(to, contents) {
        return Ok(());
    }
    // `copy` keeps the permissions, such as the executable bit of a script.
    remove(to)
        .and_then(|()| std::fs::copy(from, to))
        .map(|_| ())
        .map_err(|e| cannot_write(to, &e))
}

/// Mirrors the package into `stage`, rewriting Swift sources on the way.
/// `.build`, `.git` and links are left out; staged files that are gone from
/// the package are removed. Without a `Package.resolved` in the package, the
/// one SwiftPM wrote into the copy is kept.
pub fn sync(
    package: &Path,
    stage: &Path,
    log: &mut dyn Write,
) -> Result<RewrittenFiles, Diagnostic> {
    let mut rewritten = RewrittenFiles::new();
    let mut pending = vec![(package.to_path_buf(), stage.to_path_buf())];
    while let Some((from, to)) = pending.pop() {
        if std::fs::symlink_metadata(&to).is_ok_and(|m| !m.is_dir()) {
            remove(&to).map_err(|e| cannot_write(&to, &e))?;
        }
        real_dir(&to)?;
        let mut kept = Vec::new();
        for (name, kind) in list(&from)? {
            if is_private(&name) {
                continue;
            }
            let (source, copy) = (from.join(&name), to.join(&name));
            if kind.is_symlink() {
                let message = "link or junction not followed; it is missing from the compiled copy";
                report(log, &warning(SKIPPED_LINK, &source, message));
                continue;
            }
            if name == SUPPORT_NAME {
                let message = format!("{SUPPORT_NAME} is a file name reserved by openios build");
                return Err(refused(&source, message));
            }
            if kind.is_dir() {
                pending.push((source, copy));
            } else if kind.is_file() {
                if std::fs::symlink_metadata(&copy).is_ok_and(|m| m.is_dir()) {
                    remove(&copy).map_err(|e| cannot_write(&copy, &e))?;
                }
                let bytes = std::fs::read(&source).map_err(|e| cannot_read(&source, &e))?;
                match changed_source(&source, &bytes, log)? {
                    Some(text) => {
                        write_if_changed(&copy, text.as_bytes())?;
                        rewritten.insert(key(&copy), copy);
                    }
                    None => copy_if_changed(&source, &copy, &bytes)?,
                }
            } else {
                continue;
            }
            kept.push(name);
        }
        for (name, _) in list(&to)? {
            // Support files are dealt with once the targets are known.
            let ours = name == SUPPORT_NAME || (to == stage && name == RESOLVED);
            if !ours && !kept.contains(&name) {
                let stale = to.join(&name);
                remove(&stale).map_err(|e| cannot_write(&stale, &e))?;
            }
        }
    }
    Ok(rewritten)
}

/// The rewritten text of a source file, if it needs any rewrite.
fn changed_source(
    path: &Path,
    bytes: &[u8],
    log: &mut dyn Write,
) -> Result<Option<String>, Diagnostic> {
    if !is_source(path) || !may_need_rewrite(bytes) {
        return Ok(None);
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        not_utf8(path, log);
        return Ok(None);
    };
    let result = rewrite_text(text, path)?;
    for note in &result.notes {
        report(log, note);
    }
    Ok((!result.notes.is_empty()).then_some(result.source))
}

/// What is appended to a source file when a support file would not be compiled.
pub fn appended_support() -> String {
    format!("\n{}", rewrite::SUPPORT_SOURCE)
}

/// A dependency source file that needs rewrites.
pub struct Candidate {
    path: PathBuf,
    saved: PathBuf,
    original: String,
    rewritten: Rewritten,
}

/// The sources of a checkout that need rewrites. A file rewritten by an earlier
/// run is recognized through the original saved below `pristine`.
pub fn candidates(
    checkout: &Path,
    pristine: &Path,
    log: &mut dyn Write,
) -> Result<Vec<Candidate>, Diagnostic> {
    let mut found = Vec::new();
    for path in files_below(checkout)? {
        if !is_source(&path) {
            continue;
        }
        let bytes = std::fs::read(&path).map_err(|e| cannot_read(&path, &e))?;
        let saved = pristine.join(path.strip_prefix(checkout).unwrap_or(&path));
        if let Ok(original) = std::fs::read_to_string(&saved) {
            let rewritten = rewrite_text(&original, &path)?;
            let ours = bytes
                .strip_prefix(rewritten.source.as_bytes())
                .is_some_and(|rest| rest.is_empty() || rest == appended_support().as_bytes());
            if ours {
                found.push(Candidate {
                    path,
                    saved,
                    original,
                    rewritten,
                });
                continue;
            }
        }
        if !may_need_rewrite(&bytes) {
            continue;
        }
        let Ok(original) = String::from_utf8(bytes) else {
            not_utf8(&path, log);
            continue;
        };
        let rewritten = rewrite_text(&original, &path)?;
        if !rewritten.notes.is_empty() {
            found.push(Candidate {
                path,
                saved,
                original,
                rewritten,
            });
        }
    }
    Ok(found)
}

impl Candidate {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Saves the original, rewrites the file in the checkout and reports it.
    pub fn apply(&self, log: &mut dyn Write) -> Result<(), Diagnostic> {
        if let Some(parent) = self.saved.parent() {
            std::fs::create_dir_all(parent).map_err(|e| cannot_write(parent, &e))?;
        }
        write_if_changed(&self.saved, self.original.as_bytes())?;
        write_if_changed(&self.path, self.rewritten.source.as_bytes())?;
        for note in &self.rewritten.notes {
            report(log, note);
        }
        Ok(())
    }
}

/// Removes the support files below `dir` that are not in `needed`.
pub fn drop_stale_support(dir: &Path, needed: &[PathBuf]) -> Result<(), Diagnostic> {
    let needed: Vec<PathBuf> = needed.iter().map(|p| key(p)).collect();
    for path in files_below(dir)? {
        if path.file_name() == Some(OsStr::new(SUPPORT_NAME)) && !needed.contains(&key(&path)) {
            remove(&path).map_err(|e| cannot_write(&path, &e))?;
        }
    }
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::build::toolchain::tests::{scratch, touch};

    const STATE: &str = "struct A {\n    @State var a = 0\n}\n";

    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    #[cfg(windows)]
    pub fn link_dir(target: &Path, link: &Path) -> bool {
        // A junction needs no special rights.
        std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .is_ok_and(|o| o.status.success())
    }

    #[cfg(unix)]
    pub fn link_dir(target: &Path, link: &Path) -> bool {
        std::os::unix::fs::symlink(target, link).is_ok()
    }

    #[test]
    fn stages_a_rewritten_copy_and_drops_stale_files() {
        let dir = scratch("stage");
        let package = dir.join("pkg");
        let stage = dir.join("stage");
        let manifest = "// @State #Preview in a manifest\n";
        touch(package.join("Package.swift"), manifest);
        touch(package.join("Package@swift-6.0.swift"), manifest);
        let source = touch(package.join("Sources").join("A").join("A.swift"), STATE);
        touch(package.join("Sources/A/seed.json"), "[]");
        touch(package.join("Sources/B/B.swift"), "let b = 1\n");
        touch(package.join(".build/x"), "x");
        touch(package.join("Sources/.git/x"), "x");
        let outside = dir.join("outside");
        let kept = touch(outside.join("keep.txt"), "keep");
        let linked = package.join("Sources").join("linked");
        assert!(link_dir(&outside, &linked));

        let mut log = Vec::new();
        let rewritten = sync(&package, &stage, &mut log).unwrap();
        let log = String::from_utf8(log).unwrap();
        assert!(
            log.contains("warning[OI2009]") && log.contains("linked"),
            "{log}"
        );
        assert_eq!(log.matches("info[OI2007]").count(), 1, "{log}");
        assert_eq!(rewritten.len(), 1);
        let copy = stage.join("Sources/A/A.swift");
        assert!(read(&copy).contains("@__OpenIOSState var a"));
        assert_eq!(read(&copy).lines().count(), STATE.lines().count());
        assert!(!read(&copy).contains("#sourceLocation"));
        assert_eq!(read(&source), STATE);
        assert_eq!(read(&stage.join("Package.swift")), manifest);
        assert_eq!(read(&stage.join("Package@swift-6.0.swift")), manifest);
        assert_eq!(read(&stage.join("Sources/B/B.swift")), "let b = 1\n");
        for absent in [".build", "Sources/.git", "Sources/linked"] {
            assert!(!stage.join(absent).exists(), "{absent}");
        }

        // A second run keeps unchanged files and what SwiftPM and we added.
        let stamp = std::fs::metadata(&copy).unwrap().modified().unwrap();
        let resolved = touch(stage.join(RESOLVED), "pins");
        let support = touch(stage.join("Sources/A").join(SUPPORT_NAME), "x");
        touch(stage.join("Sources/old/Old.swift"), "");
        touch(stage.join("stale.swift"), "");
        assert!(link_dir(&outside, &stage.join("Sources").join("planted")));
        std::fs::remove_dir_all(package.join("Sources/B")).unwrap();
        sync(&package, &stage, &mut Vec::new()).unwrap();
        assert_eq!(std::fs::metadata(&copy).unwrap().modified().unwrap(), stamp);
        assert!(resolved.exists() && support.exists());
        for gone in ["Sources/B", "Sources/old", "stale.swift", "Sources/planted"] {
            assert!(!stage.join(gone).exists(), "{gone}");
        }
        assert_eq!(read(&kept), "keep");
        drop_stale_support(&stage, std::slice::from_ref(&support)).unwrap();
        assert!(support.exists());
        drop_stale_support(&stage, &[]).unwrap();
        assert!(!support.exists());

        // The package's own pins win.
        touch(package.join(RESOLVED), "theirs");
        sync(&package, &stage, &mut Vec::new()).unwrap();
        assert_eq!(read(&resolved), "theirs");

        touch(package.join(SUPPORT_NAME), "");
        let error = sync(&package, &stage, &mut Vec::new()).unwrap_err();
        assert_eq!(error.code, "OI9008");
        remove(&linked).unwrap();
        assert!(kept.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_linked_folder_of_ours_is_refused() {
        let dir = scratch("real-dir");
        let target = dir.join("target");
        std::fs::create_dir(&target).unwrap();
        let link = dir.join("link");
        assert!(link_dir(&target, &link));
        assert_eq!(real_dir(&link).unwrap_err().code, "OI9008");
        real_dir(&dir.join("new")).unwrap();
        remove(&link).unwrap();
        assert!(target.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rewrites_read_only_checkouts_once_and_reports_every_run() {
        let dir = scratch("checkout");
        let checkout = dir.join("dep");
        let pristine = dir.join("pristine");
        let file = touch(checkout.join("Sources/D/D.swift"), STATE);
        touch(checkout.join("Sources/D/E.swift"), "let e = 1\n");
        let mut permissions = std::fs::metadata(&file).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&file, permissions).unwrap();

        let run = || {
            let mut log = Vec::new();
            let found = candidates(&checkout, &pristine, &mut log).unwrap();
            assert_eq!(found.len(), 1);
            found[0].apply(&mut log).unwrap();
            String::from_utf8(log).unwrap()
        };
        assert!(run().contains("OI2007"));
        let once = read(&file);
        assert!(once.contains("@__OpenIOSState var a"));
        assert!(std::fs::metadata(&file).unwrap().permissions().readonly());
        assert!(run().contains("OI2007"));
        assert_eq!(read(&file), once);
        // An appended declaration is recognized and taken off again.
        write_if_changed(&file, format!("{once}{}", appended_support()).as_bytes()).unwrap();
        assert!(run().contains("OI2007"));
        assert_eq!(read(&file), once);
        // A new checkout replaces the saved original.
        let newer = format!("{STATE}// newer\n");
        write_if_changed(&file, newer.as_bytes()).unwrap();
        run();
        assert!(read(&file).ends_with("// newer\n"));
        assert_eq!(read(&pristine.join("Sources/D/D.swift")), newer);
        make_writable(&file).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
}
