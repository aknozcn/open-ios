//! Reading a provisioning profile. A real profile is a CMS blob with an XML
//! property list inside; a hand-made one may be the bare property list.

use plist::{Dictionary, Value};
use std::time::SystemTime;

#[derive(Debug, thiserror::Error)]
pub enum ProfileError {
    #[error("the provisioning profile is not a readable property list: {0}")]
    Unreadable(String),
    #[error("the provisioning profile has no usable {0}")]
    Missing(&'static str),
    #[error("the provisioning profile has expired")]
    Expired,
    #[error("the provisioning profile covers '{pattern}', not the bundle id '{bundle_id}'")]
    AppIdMismatch { pattern: String, bundle_id: String },
    #[error("the provisioning profile does not list team '{0}'")]
    TeamMismatch(String),
    #[error("the signing certificate is not in the provisioning profile")]
    CertificateNotListed,
}

/// The parts of a profile that signing and checking use.
#[derive(Debug, Clone)]
pub struct Profile {
    pub entitlements: Dictionary,
    pub expiration: SystemTime,
    pub certificates: Vec<Vec<u8>>,
    pub team_ids: Vec<String>,
    pub devices: Vec<String>,
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// The property list inside a profile: from `<?xml` to `</plist>` when both
/// are present, else the input as it is.
fn plist_bytes(data: &[u8]) -> &[u8] {
    const END: &[u8] = b"</plist>";
    match (find(data, b"<?xml"), find(data, END)) {
        (Some(start), Some(end)) if start < end => &data[start..end + END.len()],
        _ => data,
    }
}

impl Profile {
    pub fn parse(data: &[u8]) -> Result<Self, ProfileError> {
        let value = Value::from_reader(std::io::Cursor::new(plist_bytes(data)))
            .map_err(|e| ProfileError::Unreadable(e.to_string()))?;
        let dict = value
            .into_dictionary()
            .ok_or(ProfileError::Missing("root dictionary"))?;
        let entitlements = dict
            .get("Entitlements")
            .and_then(Value::as_dictionary)
            .ok_or(ProfileError::Missing("Entitlements"))?
            .clone();
        let expiration = dict
            .get("ExpirationDate")
            .and_then(Value::as_date)
            .ok_or(ProfileError::Missing("ExpirationDate"))?
            .into();
        let strings = |key: &str| -> Vec<String> {
            dict.get(key)
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_string().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default()
        };
        let certificates = dict
            .get("DeveloperCertificates")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_data().map(<[u8]>::to_vec))
                    .collect()
            })
            .unwrap_or_default();
        Ok(Self {
            entitlements,
            expiration,
            certificates,
            team_ids: strings("TeamIdentifier"),
            devices: strings("ProvisionedDevices"),
        })
    }

    /// The application identifier pattern after the team prefix, such as `*`.
    fn app_id_pattern(&self) -> Result<String, ProfileError> {
        let id = self
            .entitlements
            .get("application-identifier")
            .and_then(Value::as_string)
            .ok_or(ProfileError::Missing("application-identifier"))?;
        Ok(id.split_once('.').map_or(id, |(_, rest)| rest).to_owned())
    }

    /// Whether the profile may be used for the bundle id.
    pub fn check_app_id(&self, bundle_id: &str) -> Result<(), ProfileError> {
        let pattern = self.app_id_pattern()?;
        let ok = match pattern.strip_suffix('*') {
            Some(prefix) => bundle_id.starts_with(prefix),
            None => pattern == bundle_id,
        };
        if ok {
            Ok(())
        } else {
            Err(ProfileError::AppIdMismatch {
                pattern,
                bundle_id: bundle_id.to_owned(),
            })
        }
    }

    pub fn check_not_expired(&self, now: SystemTime) -> Result<(), ProfileError> {
        if self.expiration > now {
            Ok(())
        } else {
            Err(ProfileError::Expired)
        }
    }

    /// The entitlements to sign with: the profile's own, with `*` in
    /// `application-identifier` and `keychain-access-groups` replaced by the
    /// bundle id. Nothing else is added.
    pub fn derive_entitlements(&self, bundle_id: &str) -> Dictionary {
        let mut out = self.entitlements.clone();
        if let Some(Value::String(s)) = out.get_mut("application-identifier") {
            *s = s.replace('*', bundle_id);
        }
        if let Some(Value::Array(groups)) = out.get_mut("keychain-access-groups") {
            for group in groups {
                if let Value::String(s) = group {
                    *s = s.replace('*', bundle_id);
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(app_id: &str) -> Profile {
        let mut entitlements = Dictionary::new();
        entitlements.insert("application-identifier".into(), app_id.into());
        entitlements.insert(
            "keychain-access-groups".into(),
            Value::Array(vec!["T.*".into()]),
        );
        entitlements.insert("get-task-allow".into(), true.into());
        Profile {
            entitlements,
            expiration: SystemTime::now(),
            certificates: vec![],
            team_ids: vec![],
            devices: vec![],
        }
    }

    #[test]
    fn wildcards_become_the_bundle_id() {
        let e = profile("T.*").derive_entitlements("com.x.app");
        assert_eq!(e.get("application-identifier"), Some(&"T.com.x.app".into()));
        assert_eq!(
            e.get("keychain-access-groups"),
            Some(&Value::Array(vec!["T.com.x.app".into()]))
        );
        assert_eq!(e.len(), 3);
    }

    #[test]
    fn app_id_patterns() {
        assert!(profile("T.*").check_app_id("a.b").is_ok());
        assert!(profile("T.a.b").check_app_id("a.b").is_ok());
        assert!(profile("T.a.*").check_app_id("a.b").is_ok());
        assert!(profile("T.a.b").check_app_id("a.c").is_err());
        assert!(profile("T.z.*").check_app_id("a.b").is_err());
    }

    #[test]
    fn extracts_the_plist_from_a_wrapper() {
        let data = b"\x30\x82junk<?xml version=\"1.0\"?><plist><dict/></plist>\x00trailer";
        assert_eq!(
            plist_bytes(data),
            &b"<?xml version=\"1.0\"?><plist><dict/></plist>"[..]
        );
        assert_eq!(plist_bytes(b"bare"), b"bare");
    }

    #[test]
    fn garbage_is_an_error() {
        assert!(matches!(
            Profile::parse(b"nope"),
            Err(ProfileError::Unreadable(_))
        ));
    }
}
