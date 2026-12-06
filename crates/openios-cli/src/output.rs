//! Output paths, and atomic writes: readers see the old file or the new one,
//! never a part.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

/// How often a refused rename is tried again, and the pause in between. On
/// Windows a viewer or scanner can hold the target open for a moment.
const RENAME_ATTEMPTS: u32 = 10;
const RENAME_PAUSE: Duration = Duration::from_millis(20);

/// Whether two spellings name the same file, which need not exist yet.
pub fn same_file(a: &Path, b: &Path) -> bool {
    let (a, b) = (resolve(a), resolve(b));
    if cfg!(windows) {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

/// The absolute path with links resolved, as far as the file system knows it.
fn resolve(path: &Path) -> PathBuf {
    if let Ok(resolved) = path.canonicalize() {
        return resolved;
    }
    if let Some(name) = path.file_name() {
        let parent = match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        };
        if let Ok(parent) = parent.canonicalize() {
            return parent.join(name);
        }
    }
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Replaces `path` with `contents` through a temporary file next to it. On
/// failure the previous file is left untouched.
pub fn write_atomic(path: &Path, contents: &[u8]) -> io::Result<()> {
    // Devices and pipes cannot be replaced, only written to.
    if std::fs::metadata(path).is_ok_and(|m| !m.is_file() && !m.is_dir()) {
        return std::fs::write(path, contents);
    }
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a file path"))?;
    let mut temp_name = OsString::from(".");
    temp_name.push(name);
    temp_name.push(format!(".{}.tmp", std::process::id()));
    let temp = path.with_file_name(temp_name);

    let result = std::fs::write(&temp, contents).and_then(|()| rename(&temp, path));
    if result.is_err() {
        // The write or rename error is the one worth reporting.
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// A rename that waits out a refusal for a moment.
pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    let mut attempt = 1;
    loop {
        match std::fs::rename(from, to) {
            Err(_) if attempt < RENAME_ATTEMPTS => {
                attempt += 1;
                thread::sleep(RENAME_PAUSE);
            }
            result => return result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("openios-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn entries(dir: &Path) -> Vec<OsString> {
        let mut names: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn spellings_of_one_file_are_recognized() {
        let dir = scratch("same-file");
        std::fs::create_dir(dir.join("sub")).unwrap();
        // First while the file is missing, then once it exists.
        for _ in 0..2 {
            let file = dir.join("a.swift");
            assert!(same_file(&file, &dir.join("sub/../a.swift")));
            assert!(!same_file(&file, &dir.join("sub/a.swift")));
            assert_eq!(same_file(&file, &dir.join("A.SWIFT")), cfg!(windows));
            std::fs::write(&file, "x").unwrap();
        }
        assert!(same_file(Path::new("a.png"), Path::new("./a.png")));
        let absolute = std::env::current_dir().unwrap().join("a.png");
        assert!(same_file(Path::new("a.png"), &absolute));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn creates_and_replaces_without_leftovers() {
        let dir = scratch("atomic");
        let path = dir.join("out.png");
        write_atomic(&path, b"first").unwrap();
        write_atomic(&path, b"second").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"second");
        assert_eq!(entries(&dir), ["out.png"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_failed_write_leaves_no_temporary_file() {
        let dir = scratch("atomic-fail");
        // A directory cannot be replaced by a file.
        let target = dir.join("taken");
        std::fs::create_dir(&target).unwrap();
        assert!(write_atomic(&target, b"data").is_err());
        assert!(write_atomic(&dir.join("missing/out.png"), b"data").is_err());
        assert_eq!(entries(&dir), ["taken"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn devices_are_written_in_place() {
        write_atomic(Path::new("/dev/null"), b"data").unwrap();
    }
}
