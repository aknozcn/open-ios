//! Source adaptation for the simulator build: a staged copy of the app's
//! `.swift` files with the few constructs rewritten that cannot compile on
//! Windows at all (no Objective-C runtime). The Rust twin of
//! `runtime/adapt.ps1`; the rules and their reasons are the same.
//!
//! The original sources are never touched. Line numbers are preserved, so a
//! compiler message that names a staged file points at the same line of the
//! original. Every rewrite is reported, nothing is changed silently. Staged
//! files are rewritten only when their text changes, so an incremental build
//! sees an unchanged file as unchanged.
//!
//! | rule | rewrite |
//! |---|---|
//! | `#selector(x)` | `Selector("x")`, an inert name that is never dispatched |
//! | `@objc`, `@objc(n)`, `@objcMembers` | dropped |
//! | `NSAttributedString()` | `NSAttributedString(string: "")` |
//! | `class X: Bundle` | `class X: OpenIOSBundleShim` |
//!
//! Behaviour that relied on Objective-C dispatch (selector-based observers,
//! `CADisplayLink` targets, `Bundle` re-classing) is inert in the simulator.
//! Comment lines are left alone.

use std::path::{Path, PathBuf};

/// One rewrite, for the report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adaptation {
    /// Path relative to the source root, with `/`.
    pub file: String,
    pub line: usize,
    pub reason: &'static str,
}

const SELECTOR: &str =
    "#selector needs the Objective-C runtime; replaced by an inert Selector name";
const OBJC: &str = "@objc needs the Objective-C runtime; attribute dropped";
const ATTRIBUTED: &str =
    "Windows Foundation has no empty NSAttributedString initialiser; uses init(string: \"\")";
const BUNDLE: &str = "Windows Foundation cannot subclass Bundle; inherits OpenIOSBundleShim (never installed as Bundle.main)";

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Rewrites `#selector(...)` (balanced parentheses) in `line`.
fn selectors(line: &str) -> Option<String> {
    const OPEN: &str = "#selector(";
    if !line.contains(OPEN) {
        return None;
    }
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    let mut changed = false;
    while let Some(at) = rest.find(OPEN) {
        let inner_start = at + OPEN.len();
        let mut depth = 1usize;
        let mut end = None;
        for (i, c) in rest[inner_start..].char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(inner_start + i);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(end) = end else {
            break;
        };
        out.push_str(&rest[..at]);
        out.push_str("Selector(\"");
        out.push_str(&rest[inner_start..end].replace('"', "\\\""));
        out.push_str("\")");
        rest = &rest[end + 1..];
        changed = true;
    }
    out.push_str(rest);
    changed.then_some(out)
}

/// Drops `@objc`, `@objc(name)` and `@objcMembers` plus the blanks after them.
fn objc(line: &str) -> Option<String> {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    let mut changed = false;
    while let Some(at) = rest.find("@objc") {
        let mut end = at + "@objc".len();
        if rest[end..].starts_with("Members") {
            end += "Members".len();
        }
        // `@objcFoo` is another attribute, not this one.
        if rest[end..].chars().next().is_some_and(is_ident) {
            out.push_str(&rest[..end]);
            rest = &rest[end..];
            continue;
        }
        if rest[end..].starts_with('(') {
            if let Some(close) = rest[end..].find(')') {
                end += close + 1;
            }
        }
        while rest[end..].starts_with([' ', '\t']) {
            end += 1;
        }
        out.push_str(&rest[..at]);
        rest = &rest[end..];
        changed = true;
    }
    out.push_str(rest);
    changed.then_some(out)
}

/// `NSAttributedString()` and `NSMutableAttributedString()` get a `string:`.
fn attributed(line: &str) -> Option<String> {
    let mut out = line.to_string();
    let mut changed = false;
    for name in ["NSAttributedString()", "NSMutableAttributedString()"] {
        let mut search = 0;
        while let Some(found) = out[search..].find(name) {
            let at = search + found;
            let before_ok = !out[..at].chars().next_back().is_some_and(is_ident);
            if before_ok {
                let replacement = format!("{}(string: \"\")", &name[..name.len() - 2]);
                out.replace_range(at..at + name.len(), &replacement);
                search = at + replacement.len();
                changed = true;
            } else {
                search = at + name.len();
            }
        }
    }
    changed.then_some(out)
}

/// `class X: Bundle` becomes `class X: OpenIOSBundleShim` (first one on the line).
fn bundle(line: &str) -> Option<String> {
    let skip_blanks = |from: usize| from + (line[from..].len() - line[from..].trim_start().len());
    let mut search = 0;
    while let Some(found) = line[search..].find("class") {
        let at = search + found;
        search = at + "class".len();
        if line[..at].chars().next_back().is_some_and(is_ident) {
            continue;
        }
        let name = skip_blanks(search);
        if name == search {
            continue;
        }
        let name_len = line[name..]
            .find(|c: char| !is_ident(c))
            .unwrap_or(line.len() - name);
        if name_len == 0 {
            continue;
        }
        let colon = skip_blanks(name + name_len);
        if !line[colon..].starts_with(':') {
            continue;
        }
        let at_super = skip_blanks(colon + 1);
        let rest = &line[at_super..];
        if rest.starts_with("Bundle")
            && !rest["Bundle".len()..].chars().next().is_some_and(is_ident)
        {
            return Some(format!(
                "{}OpenIOSBundleShim{}",
                &line[..at_super],
                &rest["Bundle".len()..]
            ));
        }
    }
    None
}

/// One rewrite: the new line, if the rule applies.
type Rule = fn(&str) -> Option<String>;

/// Applies every rule to one line; pushes the reasons of the rules that fired.
fn adapt_line(line: &str, reasons: &mut Vec<&'static str>) -> String {
    if line.trim_start().starts_with("//") {
        return line.to_string();
    }
    let mut text = line.to_string();
    let rules: [(Rule, &'static str); 4] = [
        (selectors, SELECTOR),
        (objc, OBJC),
        (attributed, ATTRIBUTED),
        (bundle, BUNDLE),
    ];
    for (rule, reason) in rules {
        if let Some(next) = rule(&text) {
            text = next;
            reasons.push(reason);
        }
    }
    text
}

/// Adapts the text of one file.
pub fn adapt_text(text: &str, file: &str) -> (String, Vec<Adaptation>) {
    let mut out = String::with_capacity(text.len());
    let mut found = Vec::new();
    for (index, raw) in text.split_inclusive('\n').enumerate() {
        let body = raw.trim_end_matches(['\n', '\r']);
        let ending = &raw[body.len()..];
        let mut reasons = Vec::new();
        let line = adapt_line(body, &mut reasons);
        for reason in reasons {
            found.push(Adaptation {
                file: file.to_string(),
                line: index + 1,
                reason,
            });
        }
        out.push_str(&line);
        out.push_str(ending);
    }
    (out, found)
}

/// What a staging pass produced.
#[derive(Debug, Default)]
pub struct Staged {
    /// The staged files, in the order of the sources.
    pub files: Vec<PathBuf>,
    pub adaptations: Vec<Adaptation>,
}

/// Writes the adapted copy of `sources` (all under `root`) below `staging`.
/// Files that are no longer sources are removed from `staging`.
pub fn stage(root: &Path, sources: &[PathBuf], staging: &Path) -> Result<Staged, String> {
    let mut staged = Staged::default();
    let mut keep = std::collections::HashSet::new();
    for source in sources {
        let relative = source.strip_prefix(root).unwrap_or(source);
        let dest = staging.join(relative);
        let name = relative.to_string_lossy().replace('\\', "/");
        let bytes =
            std::fs::read(source).map_err(|e| format!("cannot read {}: {e}", source.display()))?;
        let adapted = match String::from_utf8(bytes.clone()) {
            Ok(text) => {
                let (adapted, found) = adapt_text(&text, &name);
                staged.adaptations.extend(found);
                adapted.into_bytes()
            }
            // Not UTF-8: the compiler will say so; stage it as it is.
            Err(_) => bytes,
        };
        if std::fs::read(&dest).ok().as_deref() != Some(adapted.as_slice()) {
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
            }
            std::fs::write(&dest, &adapted)
                .map_err(|e| format!("cannot write {}: {e}", dest.display()))?;
        }
        keep.insert(dest.clone());
        staged.files.push(dest);
    }
    remove_stale(staging, &keep);
    Ok(staged)
}

fn remove_stale(dir: &Path, keep: &std::collections::HashSet<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            remove_stale(&path, keep);
        } else if path.extension().is_some_and(|e| e == "swift") && !keep.contains(&path) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// A compiler message names a staged file: point it back at the original.
pub fn original_path(file: &str, staging: &Path, root: &Path) -> String {
    let normal = |p: &str| p.replace('\\', "/").to_lowercase();
    // The compiler prints `C:\...`; a canonical path starts with `\\?\`.
    let plain = |p: &str| p.strip_prefix(r"\\?\").unwrap_or(p).replace('\\', "/");
    let staging_text = plain(&staging.to_string_lossy());
    let file_text = plain(file);
    if normal(&file_text).starts_with(&normal(&staging_text)) {
        let rest = file_text[staging_text.len()..].trim_start_matches('/');
        let mut path = PathBuf::from(plain(&root.to_string_lossy()));
        path.extend(rest.split('/'));
        return path.to_string_lossy().into_owned();
    }
    file.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(line: &str) -> (String, usize) {
        let (out, found) = adapt_text(line, "A.swift");
        (out, found.len())
    }

    #[test]
    fn selectors_become_inert_names() {
        assert_eq!(
            one("NotificationCenter.default.addObserver(self, selector: #selector(didTap(_:)), name: n)\n"),
            (
                "NotificationCenter.default.addObserver(self, selector: Selector(\"didTap(_:)\"), name: n)\n"
                    .to_string(),
                1
            )
        );
        assert_eq!(
            one("a(#selector(x), #selector(y(z: (1))))").0,
            "a(Selector(\"x\"), Selector(\"y(z: (1))\"))"
        );
        // An unbalanced one is left for the compiler to report.
        assert_eq!(one("#selector(oops").1, 0);
    }

    #[test]
    fn objc_attributes_are_dropped() {
        assert_eq!(one("    @objc func tap() {}").0, "    func tap() {}");
        assert_eq!(one("@objc(Name) class A {}").0, "class A {}");
        assert_eq!(one("@objcMembers class A {}").0, "class A {}");
        assert_eq!(one("@objc private var x = 1").0, "private var x = 1");
        // Another attribute that starts the same is not touched.
        assert_eq!(
            one("@objcFoo var x = 1"),
            ("@objcFoo var x = 1".to_string(), 0)
        );
    }

    #[test]
    fn empty_attributed_strings_and_bundles() {
        assert_eq!(
            one("let a = NSAttributedString(); let b = NSMutableAttributedString()").0,
            "let a = NSAttributedString(string: \"\"); let b = NSMutableAttributedString(string: \"\")"
        );
        assert_eq!(one("let a = MyNSAttributedString()").1, 0);
        assert_eq!(
            one("final class Fake: Bundle { }").0,
            "final class Fake: OpenIOSBundleShim { }"
        );
        assert_eq!(
            one("class  Fake : Bundle {").0,
            "class  Fake : OpenIOSBundleShim {"
        );
        assert_eq!(one("class Fake: BundleLike {").1, 0);
        assert_eq!(one("let c = classify: Bundle").1, 0);
    }

    #[test]
    fn comments_line_numbers_and_endings_survive() {
        let text = "// @objc is fine here\r\n@objc func a() {}\r\nlet x = 1\n";
        let (out, found) = adapt_text(text, "dir/A.swift");
        assert_eq!(out, "// @objc is fine here\r\nfunc a() {}\r\nlet x = 1\n");
        assert_eq!(
            found,
            vec![Adaptation {
                file: "dir/A.swift".into(),
                line: 2,
                reason: OBJC
            }]
        );
        assert_eq!(out.lines().count(), text.lines().count());
    }

    #[test]
    fn staging_keeps_unchanged_files_untouched_and_drops_stale_ones() {
        let base = std::env::temp_dir().join(format!("openios-adapt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (root, staging) = (base.join("src"), base.join("staged"));
        std::fs::create_dir_all(root.join("Sub")).unwrap();
        let a = root.join("A.swift");
        let b = root.join("Sub").join("B.swift");
        std::fs::write(&a, "@objc func a() {}\n").unwrap();
        std::fs::write(&b, "let b = 1\n").unwrap();
        let first = stage(&root, &[a.clone(), b.clone()], &staging).unwrap();
        assert_eq!(first.adaptations.len(), 1);
        assert_eq!(
            std::fs::read_to_string(&first.files[0]).unwrap(),
            "func a() {}\n"
        );
        let time = |p: &Path| std::fs::metadata(p).unwrap().modified().unwrap();
        let before = time(&first.files[1]);
        std::thread::sleep(std::time::Duration::from_millis(30));
        let second = stage(&root, std::slice::from_ref(&a), &staging).unwrap();
        assert_eq!(second.files.len(), 1);
        assert!(!first.files[1].exists(), "the stale copy of B is gone");
        // An unchanged file is not rewritten.
        std::fs::write(&b, "let b = 1\n").unwrap();
        let third = stage(&root, &[a, b], &staging).unwrap();
        assert!(third.files[1].exists());
        assert!(time(&third.files[1]) >= before);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn diagnostics_point_back_at_the_original() {
        let root = Path::new("C:/proj");
        let staging = Path::new("C:/proj/.openios-live/build/staged");
        assert_eq!(
            original_path(
                "C:\\proj\\.openios-live\\build\\staged\\Sub\\B.swift",
                staging,
                root
            ),
            Path::new("C:/proj").join("Sub\\B.swift").to_string_lossy()
        );
        assert_eq!(
            original_path("D:\\other\\X.swift", staging, root),
            "D:\\other\\X.swift"
        );
        // A canonical (verbatim) state folder still matches the compiler's text.
        let verbatim = Path::new(r"\\?\C:\proj\.openios-live\build\staged");
        assert_eq!(
            original_path(
                "C:\\proj\\.openios-live\\build\\staged\\A.swift",
                verbatim,
                Path::new(r"\\?\C:\proj")
            ),
            Path::new("C:/proj").join("A.swift").to_string_lossy()
        );
    }
}
