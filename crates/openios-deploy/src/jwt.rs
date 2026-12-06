//! The ES256 token App Store Connect wants: header {alg, kid, typ}, claims
//! {iss, iat, exp, aud}, signature r||s over SHA-256 with the account's P-256
//! key. A token lives 15 minutes and is cached until a minute before expiry.
//! Neither the key nor a token is ever printed.

use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use ring::rand::SystemRandom;
use ring::signature::{EcdsaKeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};
use std::cell::RefCell;

const LIFETIME: u64 = 15 * 60;
const MARGIN: u64 = 60;

#[derive(Debug, thiserror::Error)]
pub enum JwtError {
    #[error("the key file is not a PEM private key (.p8)")]
    NotPem,
    #[error("the key file is not a usable P-256 private key (is it the .p8 App Store Connect gave you?)")]
    BadKey,
    #[error("signing the token failed")]
    Sign,
}

pub struct Jwt {
    key_id: String,
    issuer_id: String,
    key: EcdsaKeyPair,
    rng: SystemRandom,
    cache: RefCell<Option<(String, u64)>>,
}

// Never shows the key or a token.
impl std::fmt::Debug for Jwt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Jwt(key id {})", self.key_id)
    }
}

/// The DER inside a PEM block of any label.
fn pem_der(text: &str) -> Result<Vec<u8>, JwtError> {
    let mut lines = text.lines().map(str::trim);
    lines
        .by_ref()
        .find(|l| l.starts_with("-----BEGIN "))
        .ok_or(JwtError::NotPem)?;
    let body: String = lines.take_while(|l| !l.starts_with("-----END ")).collect();
    STANDARD.decode(body).map_err(|_| JwtError::NotPem)
}

impl Jwt {
    /// `pem` is the content of the `.p8` file (PKCS#8, P-256).
    pub fn from_p8(pem: &str, key_id: &str, issuer_id: &str) -> Result<Self, JwtError> {
        let rng = SystemRandom::new();
        let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &pem_der(pem)?, &rng)
            .map_err(|_| JwtError::BadKey)?;
        Ok(Self {
            key_id: key_id.to_owned(),
            issuer_id: issuer_id.to_owned(),
            key,
            rng,
            cache: RefCell::new(None),
        })
    }

    pub fn key_id(&self) -> &str {
        &self.key_id
    }

    /// A token valid at `now` (Unix seconds); the cached one while it has
    /// more than a minute left.
    pub fn token_at(&self, now: u64) -> Result<String, JwtError> {
        if let Some((token, exp)) = &*self.cache.borrow() {
            if now + MARGIN < *exp {
                return Ok(token.clone());
            }
        }
        let exp = now + LIFETIME;
        let header = serde_json::json!({"alg": "ES256", "kid": self.key_id, "typ": "JWT"});
        let claims = serde_json::json!({
            "iss": self.issuer_id, "iat": now, "exp": exp, "aud": "appstoreconnect-v1"
        });
        let part = |v: &serde_json::Value| URL_SAFE_NO_PAD.encode(v.to_string());
        let input = format!("{}.{}", part(&header), part(&claims));
        let signature = self
            .key
            .sign(&self.rng, input.as_bytes())
            .map_err(|_| JwtError::Sign)?;
        let token = format!("{input}.{}", URL_SAFE_NO_PAD.encode(signature.as_ref()));
        *self.cache.borrow_mut() = Some((token.clone(), exp));
        Ok(token)
    }

    pub fn token(&self) -> Result<String, JwtError> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        self.token_at(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{KeyPair, UnparsedPublicKey, ECDSA_P256_SHA256_FIXED};

    /// A throwaway P-256 key as a `.p8` text, plus its public half.
    pub fn test_p8() -> (String, Vec<u8>) {
        let rng = SystemRandom::new();
        let doc = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
        let pair =
            EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, doc.as_ref(), &rng).unwrap();
        let body = STANDARD.encode(doc.as_ref());
        let pem = format!("-----BEGIN PRIVATE KEY-----\n{body}\n-----END PRIVATE KEY-----\n");
        (pem, pair.public_key().as_ref().to_vec())
    }

    fn decode(part: &str) -> serde_json::Value {
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(part).unwrap()).unwrap()
    }

    #[test]
    fn token_verifies_with_the_public_half() {
        let (pem, public) = test_p8();
        let jwt = Jwt::from_p8(&pem, "KID1", "ISS1").unwrap();
        let token = jwt.token_at(1_000).unwrap();
        let parts: Vec<&str> = token.split('.').collect();
        assert_eq!(parts.len(), 3);
        assert_eq!(
            decode(parts[0]),
            serde_json::json!({"alg": "ES256", "kid": "KID1", "typ": "JWT"})
        );
        assert_eq!(
            decode(parts[1]),
            serde_json::json!({"iss": "ISS1", "iat": 1000, "exp": 1900, "aud": "appstoreconnect-v1"})
        );
        let signature = URL_SAFE_NO_PAD.decode(parts[2]).unwrap();
        assert_eq!(signature.len(), 64);
        let signed = format!("{}.{}", parts[0], parts[1]);
        UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, public)
            .verify(signed.as_bytes(), &signature)
            .unwrap();
    }

    #[test]
    fn token_is_cached_until_a_minute_before_expiry() {
        let (pem, _) = test_p8();
        let jwt = Jwt::from_p8(&pem, "K", "I").unwrap();
        let first = jwt.token_at(0).unwrap();
        assert_eq!(jwt.token_at(839).unwrap(), first);
        let second = jwt.token_at(840).unwrap();
        assert_ne!(second, first);
        assert_eq!(jwt.token_at(841).unwrap(), second);
    }

    #[test]
    fn bad_keys_are_errors_and_debug_hides_everything() {
        assert!(matches!(
            Jwt::from_p8("nope", "K", "I"),
            Err(JwtError::NotPem)
        ));
        assert!(matches!(
            Jwt::from_p8(
                "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----",
                "K",
                "I"
            ),
            Err(JwtError::BadKey)
        ));
        let (pem, _) = test_p8();
        let jwt = Jwt::from_p8(&pem, "K", "I").unwrap();
        assert_eq!(format!("{jwt:?}"), "Jwt(key id K)");
    }
}
