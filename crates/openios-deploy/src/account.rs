//! The App Store Connect account (IDs and the path of the `.p8`) and the
//! local state directory. The `.p8` is never copied, and neither it nor the
//! state directory may live inside the project directory.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const ENV_KEY_ID: &str = "OPENIOS_ASC_KEY_ID";
pub const ENV_ISSUER_ID: &str = "OPENIOS_ASC_ISSUER_ID";
pub const ENV_KEY_PATH: &str = "OPENIOS_ASC_KEY_PATH";
/// Overrides the folder that holds one subfolder per Key ID.
pub const ENV_STATE_DIR: &str = "OPENIOS_STATE_DIR";

#[derive(Debug, thiserror::Error)]
pub enum AccountError {
    #[error("{0} is inside the project directory; keep it outside so it cannot be committed")]
    InsideProject(String),
    #[error("no App Store Connect account is configured; run `openios signing setup --key-id K --issuer-id I --key-path P8` or set {ENV_KEY_ID}, {ENV_ISSUER_ID} and {ENV_KEY_PATH}")]
    NotConfigured,
    #[error("several accounts are saved ({0}); set {ENV_KEY_ID} to pick one")]
    Ambiguous(String),
    #[error("the key file {0} does not exist")]
    NoKeyFile(String),
    #[error("cannot find a place for the signing state: set {ENV_STATE_DIR}")]
    NoStateRoot,
    #[error("{what}: {source}")]
    Io {
        what: String,
        source: std::io::Error,
    },
    #[error("account.json is damaged: {0}")]
    Damaged(String),
}

fn io(what: impl Into<String>) -> impl FnOnce(std::io::Error) -> AccountError {
    let what = what.into();
    move |source| AccountError::Io { what, source }
}

/// The account: two IDs and where the key file is. No key bytes.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub key_id: String,
    pub issuer_id: String,
    pub key_path: PathBuf,
}

// Only the Key ID is ever shown.
impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Account(key id {})", self.key_id)
    }
}

/// Where per-key state lives: `<root>/<key-id>/`.
pub fn state_root() -> Result<PathBuf, AccountError> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    if let Some(dir) = var(ENV_STATE_DIR) {
        return Ok(PathBuf::from(dir));
    }
    if cfg!(windows) {
        let base = var("LOCALAPPDATA").ok_or(AccountError::NoStateRoot)?;
        return Ok(PathBuf::from(base).join("OpenIOS").join("signing"));
    }
    let base = match var("XDG_DATA_HOME") {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(var("HOME").ok_or(AccountError::NoStateRoot)?)
            .join(".local")
            .join("share"),
    };
    Ok(base.join("openios").join("signing"))
}

/// Resolves a path that may not exist yet: the nearest existing ancestor is
/// canonicalized and the missing tail is appended.
fn resolve(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let mut tail = Vec::new();
    let mut head = absolute.as_path();
    loop {
        if let Ok(real) = head.canonicalize() {
            return tail.iter().rev().fold(real, |acc, part| acc.join(part));
        }
        match (head.parent(), head.file_name()) {
            (Some(parent), Some(name)) => {
                tail.push(name.to_owned());
                head = parent;
            }
            _ => return absolute,
        }
    }
}

/// Refuses `path` when it is `project` or below it.
pub fn refuse_inside(path: &Path, project: &Path) -> Result<(), AccountError> {
    if resolve(path).starts_with(resolve(project)) {
        return Err(AccountError::InsideProject(path.display().to_string()));
    }
    Ok(())
}

impl Account {
    /// Checks the key file exists and that neither it nor `state_dir` is in
    /// `project`.
    pub fn validate(&self, state_dir: &Path, project: &Path) -> Result<(), AccountError> {
        if !self.key_path.is_file() {
            return Err(AccountError::NoKeyFile(self.key_path.display().to_string()));
        }
        refuse_inside(&self.key_path, project)?;
        refuse_inside(state_dir, project)
    }

    fn dir(&self, root: &Path) -> PathBuf {
        root.join(&self.key_id)
    }

    /// Writes `account.json` (IDs and path only) and returns the state dir.
    pub fn save(&self, root: &Path, project: &Path) -> Result<PathBuf, AccountError> {
        let dir = self.dir(root);
        self.validate(&dir, project)?;
        std::fs::create_dir_all(&dir).map_err(io(format!("creating {}", dir.display())))?;
        let json =
            serde_json::to_string_pretty(self).map_err(|e| AccountError::Damaged(e.to_string()))?;
        let file = dir.join("account.json");
        std::fs::write(&file, json).map_err(io(format!("writing {}", file.display())))?;
        Ok(dir)
    }

    /// The account from the three environment values when all are set, else
    /// the saved one (`OPENIOS_ASC_KEY_ID` may pick among several).
    pub fn load(root: &Path) -> Result<Self, AccountError> {
        let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
        let (id, issuer, path) = (var(ENV_KEY_ID), var(ENV_ISSUER_ID), var(ENV_KEY_PATH));
        if let (Some(key_id), Some(issuer_id), Some(path)) = (&id, &issuer, &path) {
            return Ok(Self {
                key_id: key_id.clone(),
                issuer_id: issuer_id.clone(),
                key_path: PathBuf::from(path),
            });
        }
        Self::load_saved(root, id.as_deref())
    }

    pub fn load_saved(root: &Path, key_id: Option<&str>) -> Result<Self, AccountError> {
        let mut found = Vec::new();
        if let Ok(entries) = std::fs::read_dir(root) {
            for entry in entries.flatten() {
                let file = entry.path().join("account.json");
                if key_id.is_some_and(|k| entry.file_name().to_string_lossy() != k) {
                    continue;
                }
                if file.is_file() {
                    found.push(file);
                }
            }
        }
        found.sort();
        match found.as_slice() {
            [] => Err(AccountError::NotConfigured),
            [file] => {
                let text =
                    std::fs::read_to_string(file).map_err(io(format!("{}", file.display())))?;
                serde_json::from_str(&text).map_err(|e| AccountError::Damaged(e.to_string()))
            }
            many => Err(AccountError::Ambiguous(
                many.iter()
                    .filter_map(|f| f.parent()?.file_name()?.to_str().map(str::to_owned))
                    .collect::<Vec<_>>()
                    .join(", "),
            )),
        }
    }

    /// The state directory of this key, created with private permissions.
    pub fn state_dir(&self, root: &Path) -> Result<PathBuf, AccountError> {
        let dir = self.dir(root);
        std::fs::create_dir_all(&dir).map_err(io(format!("creating {}", dir.display())))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        }
        Ok(dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("openios-account-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn account(key: &Path) -> Account {
        Account {
            key_id: "KEY123".into(),
            issuer_id: "issuer-uuid".into(),
            key_path: key.to_path_buf(),
        }
    }

    #[test]
    fn refuses_a_key_or_state_dir_inside_the_project() {
        let project = scratch("project");
        let outside = scratch("outside");
        let key_in = project.join("AuthKey.p8");
        let key_out = outside.join("AuthKey.p8");
        std::fs::write(&key_in, "x").unwrap();
        std::fs::write(&key_out, "x").unwrap();

        let err = account(&key_in)
            .validate(&outside.join("state"), &project)
            .unwrap_err();
        assert!(matches!(err, AccountError::InsideProject(_)));
        let err = account(&key_out)
            .validate(&project.join("state").join("KEY123"), &project)
            .unwrap_err();
        assert!(matches!(err, AccountError::InsideProject(_)));
        account(&key_out)
            .validate(&outside.join("state"), &project)
            .unwrap();
        // The project directory itself and a `..` detour count as inside.
        assert!(refuse_inside(&project, &project).is_err());
        assert!(refuse_inside(&project.join("a").join("..").join("b"), &project).is_err());
        assert!(refuse_inside(&outside, &project).is_ok());
    }

    #[test]
    fn saves_ids_and_path_but_never_key_bytes() {
        let project = scratch("p2");
        let outside = scratch("o2");
        let key = outside.join("AuthKey.p8");
        std::fs::write(&key, "SECRET-BYTES").unwrap();
        let root = outside.join("state");
        let dir = account(&key).save(&root, &project).unwrap();
        let text = std::fs::read_to_string(dir.join("account.json")).unwrap();
        assert!(text.contains("KEY123") && text.contains("issuer-uuid"));
        assert!(!text.contains("SECRET"));
        assert_eq!(Account::load_saved(&root, None).unwrap(), account(&key));
        assert_eq!(
            Account::load_saved(&root, Some("OTHER"))
                .unwrap_err()
                .to_string(),
            AccountError::NotConfigured.to_string()
        );
        assert_eq!(format!("{:?}", account(&key)), "Account(key id KEY123)");
    }

    #[test]
    fn save_refuses_a_missing_key() {
        let project = scratch("p3");
        let root = scratch("o3");
        let err = account(&root.join("nope.p8"))
            .save(&root, &project)
            .unwrap_err();
        assert!(matches!(err, AccountError::NoKeyFile(_)));
    }
}
