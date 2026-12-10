//! What `openios mirror` remembers per app, under the OpenIOS state folder
//! (`OPENIOS_STATE_DIR`, else the folder the signing state uses):
//! `<state>/mirror/<bundle id>/token` and `.../last-address`.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

const TOKEN: &str = "token";
const LAST: &str = "last-address";

/// `<state root>/mirror`
fn root() -> Result<PathBuf, String> {
    openios_deploy::state_root()
        .map(|dir| dir.join("mirror"))
        .map_err(|e| e.to_string())
}

fn app_dir(root: &Path, bundle_id: &str) -> Result<PathBuf, String> {
    let plain = !bundle_id.is_empty()
        && bundle_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
        && !bundle_id.starts_with('.');
    if plain {
        Ok(root.join(bundle_id))
    } else {
        Err(format!("'{bundle_id}' is not a bundle identifier"))
    }
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("cannot create {parent:?}: {e}"))?;
    }
    std::fs::write(path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

fn read(path: &Path) -> Option<String> {
    Some(std::fs::read_to_string(path).ok()?.trim().to_string()).filter(|t| !t.is_empty())
}

pub fn save_token(bundle_id: &str, token: &str) -> Result<PathBuf, String> {
    save_token_in(&root()?, bundle_id, token)
}

pub fn load_token(bundle_id: &str) -> Option<String> {
    read(&app_dir(&root().ok()?, bundle_id).ok()?.join(TOKEN))
}

pub fn save_last(bundle_id: &str, addr: SocketAddr) {
    // A remembered address is a convenience; failing to keep it is no error.
    let _ = root().and_then(|r| save_last_in(&r, bundle_id, addr));
}

pub fn load_last(bundle_id: &str) -> Option<SocketAddr> {
    load_last_in(&root().ok()?, bundle_id)
}

/// The app whose token was written last.
pub fn newest_app() -> Option<String> {
    newest_in(&root().ok()?)
}

fn save_token_in(root: &Path, bundle_id: &str, token: &str) -> Result<PathBuf, String> {
    let file = app_dir(root, bundle_id)?.join(TOKEN);
    write(&file, token)?;
    Ok(file)
}

fn save_last_in(root: &Path, bundle_id: &str, addr: SocketAddr) -> Result<(), String> {
    write(&app_dir(root, bundle_id)?.join(LAST), &addr.to_string())
}

fn load_last_in(root: &Path, bundle_id: &str) -> Option<SocketAddr> {
    read(&app_dir(root, bundle_id).ok()?.join(LAST))?
        .parse()
        .ok()
}

fn newest_in(root: &Path) -> Option<String> {
    std::fs::read_dir(root)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let modified = std::fs::metadata(entry.path().join(TOKEN))
                .ok()?
                .modified()
                .ok()?;
            Some((modified, entry.file_name().into_string().ok()?))
        })
        .max()
        .map(|(_, name)| name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("openios-mirror-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn token_and_address_round_trip() {
        let root = scratch("state");
        let file = save_token_in(&root, "com.example.app", "abc123").unwrap();
        assert!(
            file.ends_with("com.example.app/token") || file.ends_with("com.example.app\\token")
        );
        assert_eq!(read(&file).as_deref(), Some("abc123"));
        let addr: SocketAddr = "192.168.1.109:47011".parse().unwrap();
        save_last_in(&root, "com.example.app", addr).unwrap();
        assert_eq!(load_last_in(&root, "com.example.app"), Some(addr));
        assert_eq!(load_last_in(&root, "com.other"), None);
        assert_eq!(newest_in(&root).as_deref(), Some("com.example.app"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn odd_bundle_ids_cannot_leave_the_folder() {
        let root = scratch("odd");
        for bad in ["", "..", "../x", "a/b", "a\\b", ".hidden"] {
            assert!(app_dir(&root, bad).is_err(), "{bad}");
        }
        let _ = std::fs::remove_dir_all(root);
    }
}
