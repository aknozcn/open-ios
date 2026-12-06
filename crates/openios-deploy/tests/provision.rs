//! The ensure flows against a fake App Store Connect on 127.0.0.1. No test
//! touches the network, a real account or a real key.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use openios_deploy::test_only::{test_macho, test_profile, TestIdentity, TEST_TEAM_ID};
use openios_deploy::{
    check_app, generate_rsa_key, provision, sign_app, AscClient, AscError, InMemorySigningKeyPair,
    Jwt, Outcome, ProvisionError, SigningInput,
};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;
use x509_certificate::{CapturedX509Certificate, X509CertificateBuilder};

/// The UDID `test_profile` puts in its profiles.
const UDID: &str = "00000000-0000000000000000";
const BUNDLE: &str = "dev.openios.fake";

fn p8() -> String {
    use ring::rand::SystemRandom;
    use ring::signature::{EcdsaKeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};
    let doc = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new())
        .expect("p256");
    format!(
        "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
        STANDARD.encode(doc.as_ref())
    )
}

/// One RSA key for the whole file: generating it is the slow part.
fn shared_key_der() -> &'static Vec<u8> {
    static KEY: OnceLock<Vec<u8>> = OnceLock::new();
    KEY.get_or_init(|| {
        let key = generate_rsa_key().expect("rsa key");
        key.to_pkcs8_one_asymmetric_key_der().to_vec()
    })
}

fn shared_key() -> InMemorySigningKeyPair {
    InMemorySigningKeyPair::from_pkcs8_der(shared_key_der()).expect("reload key")
}

/// One certificate for the whole file: the builder stamps the current time
/// into it, so building it per call gives different DER across a second
/// boundary and the profile no longer lists the returned certificate.
fn shared_cert() -> CapturedX509Certificate {
    static CERT: OnceLock<CapturedX509Certificate> = OnceLock::new();
    CERT.get_or_init(|| {
        let mut builder = X509CertificateBuilder::default();
        builder
            .subject()
            .append_common_name_utf8_string("OpenIOS fake Apple Development")
            .expect("subject");
        builder.validity_duration(chrono::Duration::days(365));
        builder.create_with_key_pair(&shared_key()).expect("cert")
    })
    .clone()
}

#[derive(Default)]
struct Fake {
    devices: Vec<(String, String)>,
    certs: Vec<(String, String)>,
    bundles: Vec<(String, String)>,
    profiles: Vec<(String, String, String)>,
    /// Every request as "METHOD /path".
    log: Vec<String>,
    /// Bodies of the POSTs, in order.
    posts: Vec<(String, Value)>,
    /// Answer every request with this status and an Apple-style error.
    fail: Option<u16>,
    next: u32,
}

impl Fake {
    fn id(&mut self, prefix: &str) -> String {
        self.next += 1;
        format!("{prefix}{}", self.next)
    }
}

fn identity() -> TestIdentity {
    TestIdentity {
        key: shared_key(),
        certificate: shared_cert(),
        team_id: TEST_TEAM_ID.to_owned(),
    }
}

fn query_value(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k.replace("%5B", "[").replace("%5D", "]") == key).then(|| v.to_owned())
    })
}

fn resource(kind: &str, id: &str, attributes: Value) -> Value {
    json!({"type": kind, "id": id, "attributes": attributes})
}

fn route(fake: &mut Fake, method: &str, path: &str, query: &str, body: &Value) -> (u16, String) {
    let list = |items: Vec<Value>| (200, json!({"data": items}).to_string());
    let one = |item: Value| (201, json!({"data": item}).to_string());
    let attrs = &body["data"]["attributes"];
    match (method, path) {
        ("GET", "/v1/devices") => {
            let udid = query_value(query, "filter[udid]").unwrap_or_default();
            list(
                fake.devices
                    .iter()
                    .filter(|(_, u)| *u == udid)
                    .map(|(id, u)| resource("devices", id, json!({"udid": u, "status": "ENABLED"})))
                    .collect(),
            )
        }
        ("POST", "/v1/devices") => {
            let id = fake.id("D");
            let udid = attrs["udid"].as_str().unwrap_or_default().to_owned();
            fake.devices.push((id.clone(), udid.clone()));
            one(resource(
                "devices",
                &id,
                json!({"udid": udid, "status": "ENABLED"}),
            ))
        }
        ("GET", "/v1/certificates") => list(
            fake.certs
                .iter()
                .map(|(id, content)| {
                    resource(
                        "certificates",
                        id,
                        json!({"certificateContent": content, "serialNumber": "SER1"}),
                    )
                })
                .collect(),
        ),
        ("POST", "/v1/certificates") => {
            let csr = attrs["csrContent"].as_str().unwrap_or_default();
            assert!(
                csr.starts_with("-----BEGIN CERTIFICATE REQUEST-----"),
                "{csr}"
            );
            assert_eq!(attrs["certificateType"], "DEVELOPMENT");
            let id = fake.id("C");
            let content = STANDARD.encode(shared_cert().encode_der().expect("der"));
            fake.certs.push((id.clone(), content.clone()));
            one(resource(
                "certificates",
                &id,
                json!({"certificateContent": content, "serialNumber": "SER1"}),
            ))
        }
        ("GET", "/v1/bundleIds") => list(
            fake.bundles
                .iter()
                .map(|(id, ident)| resource("bundleIds", id, json!({"identifier": ident})))
                .collect(),
        ),
        ("POST", "/v1/bundleIds") => {
            let id = fake.id("B");
            let ident = attrs["identifier"].as_str().unwrap_or_default().to_owned();
            fake.bundles.push((id.clone(), ident.clone()));
            one(resource("bundleIds", &id, json!({"identifier": ident})))
        }
        ("GET", "/v1/profiles") => {
            let name = query_value(query, "filter[name]").unwrap_or_default();
            list(
                fake.profiles
                    .iter()
                    .filter(|(_, n, _)| name.replace('+', " ").replace("%20", " ") == *n)
                    .map(|(id, n, content)| {
                        resource(
                            "profiles",
                            id,
                            json!({"name": n, "profileContent": content,
                                   "profileState": "ACTIVE", "uuid": format!("uuid-{id}")}),
                        )
                    })
                    .collect(),
            )
        }
        ("POST", "/v1/profiles") => {
            let bundle_ref = body["data"]["relationships"]["bundleId"]["data"]["id"]
                .as_str()
                .unwrap_or_default();
            let ident = fake
                .bundles
                .iter()
                .find(|(id, _)| id == bundle_ref)
                .map(|(_, i)| i.clone())
                .unwrap_or_default();
            let ours = identity();
            let plist = test_profile(
                &ours,
                &ident,
                SystemTime::now() + std::time::Duration::from_secs(30 * 86_400),
            )
            .expect("profile");
            let (id, content) = (fake.id("P"), STANDARD.encode(plist));
            let name = attrs["name"].as_str().unwrap_or_default().to_owned();
            fake.profiles
                .push((id.clone(), name.clone(), content.clone()));
            one(resource(
                "profiles",
                &id,
                json!({"name": name, "profileContent": content,
                       "profileState": "ACTIVE", "uuid": format!("uuid-{id}")}),
            ))
        }
        ("DELETE", p) if p.starts_with("/v1/profiles/") => {
            let id = &p["/v1/profiles/".len()..];
            fake.profiles.retain(|(i, _, _)| i != id);
            (204, String::new())
        }
        _ => (
            404,
            json!({"errors": [{"detail": "no such route"}]}).to_string(),
        ),
    }
}

/// Starts the fake and returns its base URL.
fn serve(fake: Arc<Mutex<Fake>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let base = format!("http://{}", listener.local_addr().expect("addr"));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut data = Vec::new();
            let mut buf = [0u8; 4096];
            let (head_end, length) = loop {
                let Ok(n) = stream.read(&mut buf) else {
                    break (0, 0);
                };
                if n == 0 {
                    break (0, 0);
                }
                data.extend_from_slice(&buf[..n]);
                let Some(at) = data.windows(4).position(|w| w == b"\r\n\r\n") else {
                    continue;
                };
                let head = String::from_utf8_lossy(&data[..at]).to_lowercase();
                let length = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .and_then(|v| v.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if data.len() >= at + 4 + length {
                    break (at + 4, length);
                }
            };
            if head_end == 0 {
                continue;
            }
            let head = String::from_utf8_lossy(&data[..head_end]).into_owned();
            let body: Value =
                serde_json::from_slice(&data[head_end..head_end + length]).unwrap_or(Value::Null);
            let mut first = head.lines().next().unwrap_or("").split(' ');
            let (method, target) = (first.next().unwrap_or(""), first.next().unwrap_or(""));
            let (path, query) = target.split_once('?').unwrap_or((target, ""));
            let bearer = head
                .lines()
                .find_map(|l| {
                    l.to_lowercase()
                        .strip_prefix("authorization: bearer ")
                        .map(str::to_owned)
                })
                .unwrap_or_default();
            let (status, text) = {
                let mut fake = fake.lock().expect("lock");
                fake.log.push(format!("{method} {path}"));
                if method == "POST" {
                    fake.posts.push((path.to_owned(), body.clone()));
                }
                if bearer.split('.').count() != 3 {
                    (401, json!({"errors": [{"detail": "no token"}]}).to_string())
                } else if let Some(status) = fake.fail {
                    let detail = format!("fake Apple says {status}");
                    (status, json!({"errors": [{"detail": detail}]}).to_string())
                } else {
                    route(&mut fake, method, path, query, &body)
                }
            };
            let reply = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                text.len()
            );
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    base
}

struct Harness {
    fake: Arc<Mutex<Fake>>,
    client: AscClient,
    state: PathBuf,
}

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("provision-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create dir");
    dir
}

fn harness(name: &str) -> Harness {
    let fake = Arc::new(Mutex::new(Fake::default()));
    let base = serve(fake.clone());
    let jwt = Jwt::from_p8(&p8(), "KEYID", "ISSUER").expect("jwt");
    Harness {
        fake,
        client: AscClient::new(&base, jwt).expect("client"),
        state: scratch(name).join("state"),
    }
}

fn run(h: &Harness, register: bool) -> Result<openios_deploy::Provisioned, ProvisionError> {
    provision(
        &h.client,
        &h.state,
        BUNDLE,
        UDID,
        register,
        &|| Ok(shared_key()),
        SystemTime::now(),
    )
}

fn posts(h: &Harness) -> usize {
    h.fake.lock().expect("lock").posts.len()
}

#[test]
fn first_run_creates_and_second_run_reuses() {
    let h = harness("flow");
    let first = run(&h, true).expect("first run");
    assert_eq!(
        [
            first.actions.device,
            first.actions.certificate,
            first.actions.bundle_id,
            first.actions.profile
        ],
        [Outcome::Created; 4]
    );
    assert_eq!(posts(&h), 4);
    let order: Vec<String> = h
        .fake
        .lock()
        .expect("lock")
        .posts
        .iter()
        .map(|p| p.0.clone())
        .collect();
    assert_eq!(
        order,
        [
            "/v1/devices",
            "/v1/certificates",
            "/v1/bundleIds",
            "/v1/profiles"
        ]
    );
    assert_eq!(first.team_id, TEST_TEAM_ID);
    for file in ["cert.key.pem", "cert.der", "cert.json"] {
        assert!(h.state.join(file).is_file(), "{file}");
    }
    assert!(h
        .state
        .join("profiles")
        .join(format!("{BUNDLE}.mobileprovision"))
        .is_file());
    assert!(h
        .state
        .join("profiles")
        .join(format!("{BUNDLE}.json"))
        .is_file());

    let second = run(&h, false).expect("second run");
    assert_eq!(
        [
            second.actions.device,
            second.actions.certificate,
            second.actions.bundle_id,
            second.actions.profile
        ],
        [Outcome::Reused; 4]
    );
    assert_eq!(posts(&h), 4, "the second run creates nothing");
    assert!(!h
        .fake
        .lock()
        .expect("lock")
        .log
        .iter()
        .any(|l| l.starts_with("DELETE")));
    assert_eq!(second.profile, first.profile);
    assert_eq!(
        second.certificate.encode_der().expect("der"),
        first.certificate.encode_der().expect("der")
    );
}

#[test]
fn a_stale_profile_is_replaced_not_duplicated() {
    let h = harness("stale");
    run(&h, true).expect("first run");
    // Apple's side loses our device from the profile: simulate a profile for
    // another bundle id under our name.
    {
        let mut fake = h.fake.lock().expect("lock");
        let other = test_profile(
            &identity(),
            "other.bundle",
            SystemTime::now() + std::time::Duration::from_secs(86_400 * 30),
        )
        .expect("profile");
        fake.profiles[0].2 = STANDARD.encode(other);
    }
    let again = run(&h, false).expect("second run");
    assert_eq!(again.actions.profile, Outcome::Created);
    let fake = h.fake.lock().expect("lock");
    assert!(fake
        .log
        .iter()
        .any(|l| l.starts_with("DELETE /v1/profiles/")));
    assert_eq!(fake.profiles.len(), 1);
}

#[test]
fn an_unknown_device_needs_the_flag_and_posts_nothing() {
    let h = harness("unknown");
    let err = run(&h, false).err().expect("must fail");
    assert!(
        matches!(err, ProvisionError::UnknownDevice(ref u) if u == UDID),
        "{err}"
    );
    assert!(err.to_string().contains("--register-device"));
    assert_eq!(posts(&h), 0);
    assert!(!h.state.join("cert.key.pem").exists());
}

#[test]
fn apple_errors_map_to_clear_messages_with_verbatim_details() {
    for (status, needle) in [
        (401, "401"),
        (403, "Certificates, Identifiers & Profiles"),
        (409, "conflict"),
    ] {
        let h = harness(&format!("err{status}"));
        h.fake.lock().expect("lock").fail = Some(status);
        let err = run(&h, true).err().expect("must fail");
        let text = err.to_string();
        assert!(text.contains(needle), "{text}");
        assert!(
            text.contains(&format!("fake Apple says {status}")),
            "{text}"
        );
        match (status, &err) {
            (401, ProvisionError::Asc(AscError::Unauthorized(_)))
            | (403, ProvisionError::Asc(AscError::Forbidden(_)))
            | (409, ProvisionError::Asc(AscError::Conflict(_))) => {}
            _ => panic!("wrong variant for {status}: {err:?}"),
        }
        assert!(!text.contains("Bearer"));
    }
}

#[test]
fn the_provisioned_identity_signs_an_app_that_passes_the_checker() {
    let h = harness("sign");
    let result = run(&h, true).expect("provision");
    let app = scratch("sign-app").join("Probe.app");
    std::fs::create_dir_all(&app).expect("mkdir");
    std::fs::write(app.join("Probe"), test_macho()).expect("exe");
    std::fs::write(
        app.join("Info.plist"),
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\
             <key>CFBundleExecutable</key><string>Probe</string>\
             <key>CFBundleIdentifier</key><string>{BUNDLE}</string>\
             <key>CFBundlePackageType</key><string>APPL</string></dict></plist>"
        ),
    )
    .expect("info");
    sign_app(
        &app,
        &SigningInput {
            key: &result.key,
            certificate: &result.certificate,
            team_id: &result.team_id,
            bundle_id: BUNDLE,
            profile: &result.profile,
        },
    )
    .expect("sign");
    check_app(&app)
        .map_err(|p| p.iter().map(ToString::to_string).collect::<Vec<_>>())
        .expect("check");
}
