//! A small App Store Connect client for the four resources signing needs:
//! devices, certificates, bundle ids and profiles. Blocking, no retries.

use crate::jwt::{Jwt, JwtError};
use reqwest::blocking::Client;
use reqwest::Method;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

pub const DEFAULT_BASE: &str = "https://api.appstoreconnect.apple.com";
const PAGE: &str = "200";

fn details_text(details: &[String]) -> String {
    details
        .iter()
        .map(|d| format!("\n  Apple says: {d}"))
        .collect()
}

#[derive(Debug, thiserror::Error)]
pub enum AscError {
    #[error("Apple rejected the API key (401). Check the Key ID, the Issuer ID and the key file, and that this PC's clock is correct.{}", details_text(.0))]
    Unauthorized(Vec<String>),
    #[error("Apple refused (403): the API key's role cannot manage Certificates, Identifiers & Profiles. Use a key with the Admin role.{}", details_text(.0))]
    Forbidden(Vec<String>),
    #[error("Apple reports a conflict (409): a name or identifier is already taken, or a limit was reached.{}", details_text(.0))]
    Conflict(Vec<String>),
    #[error("Apple answered HTTP {status}.{}", details_text(.details))]
    Api { status: u16, details: Vec<String> },
    #[error("cannot reach App Store Connect: {0}")]
    Transport(String),
    #[error("unexpected answer from App Store Connect: {0}")]
    Response(String),
    #[error(transparent)]
    Jwt(#[from] JwtError),
}

#[derive(Debug, Deserialize)]
pub struct Resource<A> {
    pub id: String,
    pub attributes: A,
}

#[derive(Deserialize)]
struct List<A> {
    data: Vec<Resource<A>>,
}

#[derive(Deserialize)]
struct One<A> {
    data: Resource<A>,
}

#[derive(Debug, Deserialize)]
pub struct DeviceAttrs {
    pub udid: String,
    pub status: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CertAttrs {
    pub certificate_content: Option<String>,
    pub serial_number: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct BundleAttrs {
    pub identifier: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileAttrs {
    pub name: String,
    pub uuid: Option<String>,
    pub profile_content: Option<String>,
    pub profile_state: Option<String>,
}

pub fn device_body(name: &str, udid: &str) -> Value {
    json!({"data": {"type": "devices",
        "attributes": {"name": name, "platform": "IOS", "udid": udid}}})
}

pub fn certificate_body(csr_pem: &str) -> Value {
    json!({"data": {"type": "certificates",
        "attributes": {"certificateType": "DEVELOPMENT", "csrContent": csr_pem}}})
}

pub fn bundle_id_body(identifier: &str, name: &str) -> Value {
    json!({"data": {"type": "bundleIds",
        "attributes": {"identifier": identifier, "name": name, "platform": "IOS"}}})
}

pub fn profile_body(name: &str, bundle_id: &str, certificate: &str, device: &str) -> Value {
    json!({"data": {"type": "profiles",
        "attributes": {"name": name, "profileType": "IOS_APP_DEVELOPMENT"},
        "relationships": {
            "bundleId": {"data": {"type": "bundleIds", "id": bundle_id}},
            "certificates": {"data": [{"type": "certificates", "id": certificate}]},
            "devices": {"data": [{"type": "devices", "id": device}]}}}})
}

pub struct AscClient {
    http: Client,
    base: String,
    jwt: Jwt,
}

impl std::fmt::Debug for AscClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AscClient({}, key id {})", self.base, self.jwt.key_id())
    }
}

impl AscClient {
    /// `base` is normally [`DEFAULT_BASE`]; tests point it at a local server.
    pub fn new(base: &str, jwt: Jwt) -> Result<Self, AscError> {
        let http = Client::builder()
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| AscError::Transport(e.to_string()))?;
        Ok(Self {
            http,
            base: base.trim_end_matches('/').to_owned(),
            jwt,
        })
    }

    fn call<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<&Value>,
    ) -> Result<Option<T>, AscError> {
        let mut request = self
            .http
            .request(method, format!("{}{path}", self.base))
            .query(query)
            .bearer_auth(self.jwt.token()?);
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = request
            .send()
            .map_err(|e| AscError::Transport(e.without_url().to_string()))?;
        let status = response.status();
        let bytes = response
            .bytes()
            .map_err(|e| AscError::Transport(e.without_url().to_string()))?;
        if status.is_success() {
            if bytes.is_empty() {
                return Ok(None);
            }
            return serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|e| AscError::Response(e.to_string()));
        }
        let details = error_details(&bytes);
        Err(match status.as_u16() {
            401 => AscError::Unauthorized(details),
            403 => AscError::Forbidden(details),
            409 => AscError::Conflict(details),
            status => AscError::Api { status, details },
        })
    }

    fn list<A: DeserializeOwned>(
        &self,
        path: &str,
        filter: (&str, &str),
    ) -> Result<Vec<Resource<A>>, AscError> {
        let query = [(filter.0, filter.1), ("limit", PAGE)];
        let list: Option<List<A>> = self.call(Method::GET, path, &query, None)?;
        Ok(list.map(|l| l.data).unwrap_or_default())
    }

    fn create<A: DeserializeOwned>(
        &self,
        path: &str,
        body: &Value,
    ) -> Result<Resource<A>, AscError> {
        let one: Option<One<A>> = self.call(Method::POST, path, &[], Some(body))?;
        one.map(|o| o.data)
            .ok_or_else(|| AscError::Response("empty answer to a create request".into()))
    }

    pub fn devices(&self, udid: &str) -> Result<Vec<Resource<DeviceAttrs>>, AscError> {
        self.list("/v1/devices", ("filter[udid]", udid))
    }

    pub fn create_device(&self, name: &str, udid: &str) -> Result<Resource<DeviceAttrs>, AscError> {
        self.create("/v1/devices", &device_body(name, udid))
    }

    pub fn certificates(&self) -> Result<Vec<Resource<CertAttrs>>, AscError> {
        self.list(
            "/v1/certificates",
            ("filter[certificateType]", "DEVELOPMENT"),
        )
    }

    pub fn create_certificate(&self, csr_pem: &str) -> Result<Resource<CertAttrs>, AscError> {
        self.create("/v1/certificates", &certificate_body(csr_pem))
    }

    pub fn bundle_ids(&self, identifier: &str) -> Result<Vec<Resource<BundleAttrs>>, AscError> {
        self.list("/v1/bundleIds", ("filter[identifier]", identifier))
    }

    pub fn create_bundle_id(
        &self,
        identifier: &str,
        name: &str,
    ) -> Result<Resource<BundleAttrs>, AscError> {
        self.create("/v1/bundleIds", &bundle_id_body(identifier, name))
    }

    pub fn profiles(&self, name: &str) -> Result<Vec<Resource<ProfileAttrs>>, AscError> {
        self.list("/v1/profiles", ("filter[name]", name))
    }

    pub fn create_profile(
        &self,
        name: &str,
        bundle_id: &str,
        certificate: &str,
        device: &str,
    ) -> Result<Resource<ProfileAttrs>, AscError> {
        self.create(
            "/v1/profiles",
            &profile_body(name, bundle_id, certificate, device),
        )
    }

    pub fn delete_profile(&self, id: &str) -> Result<(), AscError> {
        self.call::<Value>(Method::DELETE, &format!("/v1/profiles/{id}"), &[], None)
            .map(|_| ())
    }
}

/// Apple's `errors[].detail` texts, verbatim (the title when there is no
/// detail, a note when the body is not Apple's JSON).
fn error_details(body: &[u8]) -> Vec<String> {
    serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|v| v.get("errors").and_then(Value::as_array).cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|e| {
            let text = |k: &str| e.get(k).and_then(Value::as_str).map(str::to_owned);
            text("detail").or_else(|| text("title"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_bodies_match_the_snapshots() {
        assert_eq!(
            device_body("OpenIOS ABCD", "U-1").to_string(),
            r#"{"data":{"attributes":{"name":"OpenIOS ABCD","platform":"IOS","udid":"U-1"},"type":"devices"}}"#
        );
        assert_eq!(
            certificate_body("CSR").to_string(),
            r#"{"data":{"attributes":{"certificateType":"DEVELOPMENT","csrContent":"CSR"},"type":"certificates"}}"#
        );
        assert_eq!(
            bundle_id_body("com.x.app", "OpenIOS com x app").to_string(),
            r#"{"data":{"attributes":{"identifier":"com.x.app","name":"OpenIOS com x app","platform":"IOS"},"type":"bundleIds"}}"#
        );
        assert_eq!(
            profile_body("OpenIOS Dev com.x.app", "B1", "C1", "D1").to_string(),
            concat!(
                r#"{"data":{"attributes":{"name":"OpenIOS Dev com.x.app","profileType":"IOS_APP_DEVELOPMENT"},"#,
                r#""relationships":{"bundleId":{"data":{"id":"B1","type":"bundleIds"}},"#,
                r#""certificates":{"data":[{"id":"C1","type":"certificates"}]},"#,
                r#""devices":{"data":[{"id":"D1","type":"devices"}]}},"type":"profiles"}}"#
            )
        );
    }

    #[test]
    fn canned_responses_parse() {
        let certs: List<CertAttrs> = serde_json::from_str(
            r#"{"data":[{"type":"certificates","id":"C1","attributes":{
                "serialNumber":"ABC","certificateContent":"AAAA","certificateType":"DEVELOPMENT",
                "displayName":"x","expirationDate":"2027-01-01T00:00:00.000+0000"}}],
                "links":{"self":"u"},"meta":{"paging":{"total":1,"limit":200}}}"#,
        )
        .unwrap();
        assert_eq!(certs.data[0].id, "C1");
        assert_eq!(
            certs.data[0].attributes.serial_number.as_deref(),
            Some("ABC")
        );
        let profile: One<ProfileAttrs> = serde_json::from_str(
            r#"{"data":{"type":"profiles","id":"P1","attributes":{"name":"n","uuid":"u",
                "profileContent":"AAAA","profileState":"ACTIVE","platform":"IOS"}}}"#,
        )
        .unwrap();
        assert_eq!(
            profile.data.attributes.profile_state.as_deref(),
            Some("ACTIVE")
        );
        let device: List<DeviceAttrs> = serde_json::from_str(
            r#"{"data":[{"type":"devices","id":"D1","attributes":{"udid":"U","status":"ENABLED","name":"n"}}]}"#,
        )
        .unwrap();
        assert_eq!(device.data[0].attributes.udid, "U");
    }

    #[test]
    fn apple_details_are_kept_verbatim() {
        let body = br#"{"errors":[{"status":"409","code":"X","title":"T","detail":"There is already a certificate for 'x'."},{"title":"Only a title"}]}"#;
        assert_eq!(
            error_details(body),
            ["There is already a certificate for 'x'.", "Only a title"]
        );
        assert!(error_details(b"<html>").is_empty());
        let message = AscError::Conflict(error_details(body)).to_string();
        assert!(message.contains("Apple says: There is already a certificate for 'x'."));
    }
}
