//! A sorted walk over a bundle directory.

use std::path::{Path, PathBuf};

pub struct Item {
    /// Path below the root, with `/` separators.
    pub rel: String,
    pub path: PathBuf,
    pub is_dir: bool,
}

pub fn walk(root: &Path) -> std::io::Result<Vec<Item>> {
    let mut out = Vec::new();
    visit(root, "", &mut out)?;
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(out)
}

fn visit(dir: &Path, prefix: &str, out: &mut Vec<Item>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let rel = format!("{prefix}{}", entry.file_name().to_string_lossy());
        let is_dir = entry.file_type()?.is_dir();
        let path = entry.path();
        if is_dir {
            visit(&path, &format!("{rel}/"), out)?;
        }
        out.push(Item { rel, path, is_dir });
    }
    Ok(())
}
