//! Removes paths of the build machine from a linked, unsigned executable.
//!
//! The linker is told to leave out the debug map, but `#filePath` literals and
//! the build-folder fallback of SwiftPM's `Bundle.module` accessor are program
//! data. Their host prefixes are overwritten in place with a neutral text of
//! the same length, which moves nothing and keeps strings valid.

use std::ffi::OsString;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use openios_preview::{Diagnostic, Severity};

use super::NO_FILE;

const REPLACED: &str = "OI2013";
const LEFT: &str = "OI2014";

/// What a replaced prefix reads, cut or padded with `_` to its length.
const NEUTRAL: &[u8] = b"/openios";

/// The folders and user names that must not appear in an output.
pub struct HostPaths {
    /// Longest first.
    prefixes: Vec<Vec<u8>>,
    names: Vec<Vec<u8>>,
    /// Windows paths ignore the case of letters.
    fold: bool,
}

fn is_separator(byte: u8) -> bool {
    byte == b'/' || byte == b'\\'
}

/// Whether a byte can continue a file name, so that a match ending before it
/// would be only part of another name.
fn continues_name(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.') || !byte.is_ascii()
}

/// Whether `text` starts with `path`, with either separator.
fn starts_with(text: &[u8], path: &[u8], fold: bool) -> bool {
    text.len() >= path.len()
        && path.iter().zip(text).all(|(&p, &t)| {
            if is_separator(p) {
                is_separator(t)
            } else if fold {
                p.eq_ignore_ascii_case(&t)
            } else {
                p == t
            }
        })
}

/// The spellings of a folder to look for. A folder with fewer than `depth`
/// names, such as a root, is too unspecific to replace.
fn spellings(dir: &Path, depth: usize) -> Vec<Vec<u8>> {
    let absolute = std::path::absolute(dir).ok();
    let real = dir.canonicalize().ok().map(plain);
    [absolute, real]
        .into_iter()
        .flatten()
        .filter(|path| {
            let names = path.components();
            names.filter(|c| matches!(c, Component::Normal(_))).count() >= depth
        })
        .map(|path| {
            let mut bytes = path.into_os_string().into_encoded_bytes();
            while bytes.last().copied().is_some_and(is_separator) {
                bytes.pop();
            }
            bytes
        })
        .collect()
}

/// A canonical Windows path without its `\\?\` marker.
fn plain(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(|p| p.strip_prefix(r"\\?\")) {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => path,
    }
}

impl HostPaths {
    /// The build's own folders, plus the home folder and user name taken from
    /// the environment.
    pub fn new(dirs: &[&Path], var: impl Fn(&str) -> Option<OsString>) -> Self {
        let mut prefixes: Vec<Vec<u8>> = dirs.iter().flat_map(|d| spellings(d, 2)).collect();
        let set = |name| var(name).filter(|v| !v.is_empty());
        let mut names: Vec<OsString> = ["USERNAME", "USER"].into_iter().filter_map(set).collect();
        for home in ["USERPROFILE", "HOME"].into_iter().filter_map(set) {
            let home = PathBuf::from(home);
            prefixes.extend(spellings(&home, 1));
            names.extend(home.file_name().map(OsString::from));
        }
        let names = names.into_iter().map(OsString::into_encoded_bytes);
        Self::from_parts(prefixes, names.collect(), cfg!(windows))
    }

    fn from_parts(mut prefixes: Vec<Vec<u8>>, mut names: Vec<Vec<u8>>, fold: bool) -> Self {
        prefixes.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        prefixes.dedup();
        names.retain(|n| n.len() > 1);
        names.sort();
        names.dedup();
        Self {
            prefixes,
            names,
            fold,
        }
    }

    /// Overwrites every host prefix and returns how many there were.
    fn replace(&self, bytes: &mut [u8]) -> usize {
        let mut count = 0;
        let mut at = 0;
        while at < bytes.len() {
            let found = self.prefixes.iter().find(|prefix| {
                let rooted = prefix.first().copied().is_some_and(is_separator);
                let inside_name = rooted && at > 0 && continues_name(bytes[at - 1]);
                !inside_name
                    && starts_with(&bytes[at..], prefix, self.fold)
                    && !bytes
                        .get(at + prefix.len())
                        .copied()
                        .is_some_and(continues_name)
            });
            let Some(length) = found.map(Vec::len) else {
                at += 1;
                continue;
            };
            let neutral = NEUTRAL.iter().copied().chain(std::iter::repeat(b'_'));
            bytes[at..at + length]
                .iter_mut()
                .zip(neutral)
                .for_each(|(byte, new)| *byte = new);
            count += 1;
            at += length;
        }
        count
    }

    /// What still looks like a trace of the host: a user name as a folder in a
    /// path, or a host folder spelled in UTF-16.
    fn traces(&self, bytes: &[u8]) -> Vec<String> {
        let mut found = Vec::new();
        for name in &self.names {
            let hit = bytes.windows(name.len() + 1).enumerate().any(|(at, w)| {
                is_separator(w[0])
                    && starts_with(&w[1..], name, self.fold)
                    && !bytes.get(at + w.len()).copied().is_some_and(continues_name)
            });
            if hit {
                let name = String::from_utf8_lossy(name);
                found.push(format!("the user name '{name}' as part of a path"));
            }
        }
        for prefix in &self.prefixes {
            let text = String::from_utf8_lossy(prefix);
            let wide: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
            if !wide.is_empty() && bytes.windows(wide.len()).any(|w| w == wide) {
                found.push(format!("the folder '{text}' in UTF-16"));
            }
        }
        found
    }

    /// Scrubs `executable`, saying what was replaced and what could not be.
    pub fn scrub(&self, executable: &mut [u8], log: &mut dyn Write) {
        let note = |severity, code, message| {
            let diagnostic = Diagnostic {
                severity,
                ..Diagnostic::file_error(code, NO_FILE, message)
            };
            diagnostic.to_string()
        };
        let count = self.replace(executable);
        let mut notes = Vec::new();
        if count > 0 {
            let message = format!(
                "replaced {count} host path(s) in the executable with neutral text; \
                 '#filePath' and the build-folder fallback of 'Bundle.module' read differently"
            );
            notes.push(note(Severity::Info, REPLACED, message));
        }
        for trace in self.traces(executable) {
            let message = format!("the executable still contains {trace}; it was not replaced");
            notes.push(note(Severity::Warning, LEFT, message));
        }
        for line in notes {
            // A closed stderr is no reason to stop the build.
            let _ = writeln!(log, "{line}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::toolchain::tests::scratch;

    fn host(prefixes: &[&str], names: &[&str], fold: bool) -> HostPaths {
        let bytes = |all: &[&str]| all.iter().map(|s| s.as_bytes().to_vec()).collect();
        HostPaths::from_parts(bytes(prefixes), bytes(names), fold)
    }

    fn scrubbed(host: &HostPaths, text: &str) -> (String, String) {
        let mut bytes = text.as_bytes().to_vec();
        let mut log = Vec::new();
        host.scrub(&mut bytes, &mut log);
        assert_eq!(bytes.len(), text.len());
        (
            String::from_utf8(bytes).unwrap(),
            String::from_utf8(log).unwrap(),
        )
    }

    #[test]
    fn replaces_prefixes_in_both_slash_styles_keeping_the_length() {
        let host = host(&[r"C:\Users\zoë", r"C:\Users\zoë\pkg"], &["zoë"], true);
        let (text, log) = scrubbed(
            &host,
            "\0C:\\Users\\zoë\\pkg\\.build\\x\0c:/users/zoë/other.swift\0C:\\Users\\zoë\0",
        );
        // Each prefix, the longest that fits, keeps its length in bytes.
        let expected = "\0/openios_________\\.build\\x\0/openios_____/other.swift\0/openios_____\0";
        assert_eq!(text, expected);
        assert!(
            log.contains("info[OI2013]: replaced 3 host path(s)"),
            "{log}"
        );
        assert!(!log.contains("OI2014"), "{log}");
    }

    #[test]
    fn leaves_other_names_and_reports_what_it_cannot_replace() {
        let host = host(&["/home/al"], &["al"], false);
        let other = "/home/alice/x /Home/al/x x/home/al/ /usr/local value\0";
        let (text, log) = scrubbed(&host, other);
        assert_eq!(text, other);
        assert!(
            log.contains("warning[OI2014]") && log.contains("user name 'al'"),
            "{log}"
        );
        assert!(!log.contains("OI2013"));
        let (text, log) = scrubbed(&host, "file:///home/al/a\0");
        assert_eq!(text, "file:///openios/a\0");
        assert!(!log.contains("OI2014"), "{log}");
        assert_eq!(scrubbed(&host, "alpha /alt/ \0").1, "");
        let wide: Vec<u8> = "/home/al"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert!(host.traces(&wide)[0].contains("UTF-16"));
    }

    #[test]
    fn collects_folders_and_names_but_never_a_root() {
        let dir = scratch("scrub");
        let home = dir.join("people").join("someone");
        std::fs::create_dir_all(&home).unwrap();
        let var = |name: &str| (name == "HOME").then(|| home.clone().into_os_string());
        let root = if cfg!(windows) { r"C:\" } else { "/" };
        let host = HostPaths::new(&[Path::new(root), &dir], var);
        assert_eq!(host.names, [b"someone".to_vec()]);
        assert!(host.prefixes.iter().all(|p| p.len() > 4));
        let mut bytes = format!("{}/main.swift\0", home.display()).into_bytes();
        assert_eq!(host.replace(&mut bytes), 1);
        let text = String::from_utf8(bytes).unwrap();
        assert!(!text.contains("someone"), "{text}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
