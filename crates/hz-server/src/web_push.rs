//! Web Push, as far as the staff alerts need it. A message for a browser is
//! encrypted so that the push service in between reads nothing of it (RFC
//! 8291 with the `aes128gcm` coding of RFC 8188), and the server says who it
//! is with a key pair of its own (VAPID, RFC 8292). Who is told what:
//! [`crate::staff::alerts`].
//!
//! The address a message goes to comes from a staff member's browser. Only
//! the push services that browsers really use are taken, so nobody can make
//! this server call an address of their choice.

use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Utc};
use reqwest::Url;
use reqwest::header::{AUTHORIZATION, CONTENT_ENCODING, CONTENT_TYPE, HeaderValue};
use ring::aead::{AES_128_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use ring::agreement::{ECDH_P256, EphemeralPrivateKey, UnparsedPublicKey, agree_ephemeral};
use ring::hmac;
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// Chrome and its relatives (Google), Firefox, Edge on Windows, Safari. A
/// name stands for itself and for the hosts below it.
const PUSH_SERVICES: [&str; 4] = [
    "fcm.googleapis.com",
    "push.services.mozilla.com",
    "notify.windows.com",
    "push.apple.com",
];
/// Longer than any push service's.
const ENDPOINT_MAX: usize = 2_048;
/// An uncompressed P-256 point.
const PUBLIC_KEY_LEN: usize = 65;
const AUTH_LEN: usize = 16;
const SALT_LEN: usize = 16;
const RECORD_SIZE: u32 = 4_096;
/// Every message is filled up to this length: the push service cannot tell
/// one kind from another by its size.
const PADDED_LEN: usize = 1_024;
/// How long a push service keeps a message for a browser that is off.
const TTL_SECONDS: u32 = 12 * 60 * 60;
/// A token names the server for this long (RFC 8292 allows 24 hours).
const TOKEN_HOURS: i64 = 12;
const TIMEOUT: Duration = Duration::from_secs(10);
/// The waits before a message is tried again.
const RETRIES: [Duration; 2] = [Duration::from_secs(2), Duration::from_secs(15)];

/// Where a browser takes messages, checked.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subscription {
    /// The secret address at its push service.
    endpoint: String,
    /// The browser's public key and the secret it shares with this server
    /// (base64url).
    p256dh: String,
    auth: String,
    /// The origin of the page that asked, which the push service gets as the
    /// contact for this server.
    origin: String,
}

impl std::fmt::Debug for Subscription {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Subscription")
            .field("service", &self.service())
            .finish_non_exhaustive()
    }
}

fn decode(value: &str, len: usize) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD
        .decode(value.trim_end_matches('='))
        .ok()
        .filter(|bytes| bytes.len() == len)
}

fn is_push_service(url: &Url, development: bool) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    if development && url.scheme() == "http" && host == "127.0.0.1" {
        return true;
    }
    let known = PUSH_SERVICES.iter().any(|service| {
        host.strip_suffix(service)
            .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
    });
    known
        && url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
}

impl Subscription {
    /// Checks what a browser's `PushSubscription` says. `Err`: the name of
    /// the field that is wrong. `development` also takes a push service on
    /// this computer (tests).
    pub fn new(
        endpoint: &str,
        p256dh: &str,
        auth: &str,
        origin: &str,
        development: bool,
    ) -> Result<Self, &'static str> {
        if endpoint.len() > ENDPOINT_MAX
            || !Url::parse(endpoint).is_ok_and(|url| is_push_service(&url, development))
        {
            return Err("endpoint");
        }
        if decode(auth, AUTH_LEN).is_none() {
            return Err("auth");
        }
        let subscription = Self {
            endpoint: endpoint.to_owned(),
            p256dh: p256dh.to_owned(),
            auth: auth.to_owned(),
            origin: origin.to_owned(),
        };
        // Whether the key is a point of the curve shows when it is used.
        encrypt(&subscription, b"").map_err(|_| "p256dh")?;
        Ok(subscription)
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    /// The push service's host, for the log: the rest of the address is
    /// secret.
    pub fn service(&self) -> String {
        Url::parse(&self.endpoint)
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned))
            .unwrap_or_default()
    }
}

/// The key pair this server names itself with to the push services. A
/// browser's subscription belongs to its public key.
pub struct ServerKey(EcdsaKeyPair);

impl std::fmt::Debug for ServerKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("ServerKey")
            .field(&self.public_key())
            .finish()
    }
}

impl ServerKey {
    /// A new key pair (PKCS#8).
    pub fn generate() -> Zeroizing<Vec<u8>> {
        let made =
            EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new())
                .expect("system RNG unavailable");
        Zeroizing::new(made.as_ref().to_vec())
    }

    pub fn read(pkcs8: &[u8]) -> Option<Self> {
        EcdsaKeyPair::from_pkcs8(
            &ECDSA_P256_SHA256_FIXED_SIGNING,
            pkcs8,
            &SystemRandom::new(),
        )
        .ok()
        .map(Self)
    }

    /// `applicationServerKey` of `PushManager.subscribe` (base64url).
    pub fn public_key(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.0.public_key().as_ref())
    }

    /// The `Authorization` value for a message to `subscription`.
    fn authorization(&self, subscription: &Subscription, now: DateTime<Utc>) -> Option<String> {
        let audience = Url::parse(&subscription.endpoint).ok()?.origin();
        // Push services want an address to reach the operator at.
        let contact = if subscription.origin.starts_with("https://") {
            subscription.origin.as_str()
        } else {
            env!("CARGO_PKG_REPOSITORY")
        };
        let claims = serde_json::json!({
            "aud": audience.ascii_serialization(),
            "exp": (now + chrono::Duration::hours(TOKEN_HOURS)).timestamp(),
            "sub": contact,
        });
        let token = format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(r#"{"typ":"JWT","alg":"ES256"}"#),
            URL_SAFE_NO_PAD.encode(claims.to_string())
        );
        let signature = self.0.sign(&SystemRandom::new(), token.as_bytes()).ok()?;
        Some(format!(
            "vapid t={token}.{}, k={}",
            URL_SAFE_NO_PAD.encode(signature.as_ref()),
            self.public_key()
        ))
    }
}

/// One block of HKDF-SHA-256: `extract` and `expand` are both one HMAC.
fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> Zeroizing<[u8; 32]> {
    let mut context = hmac::Context::with_key(&hmac::Key::new(hmac::HMAC_SHA256, key));
    for part in parts {
        context.update(part);
    }
    let mut out = Zeroizing::new([0u8; 32]);
    out.copy_from_slice(context.sign().as_ref());
    out
}

/// The content key and nonce of RFC 8291 section 3.4.
fn content_keys(
    shared: &[u8],
    auth: &[u8],
    browser_key: &[u8],
    message_key: &[u8],
    salt: &[u8],
) -> (LessSafeKey, [u8; NONCE_LEN]) {
    let prk_key = hmac_sha256(auth, &[shared]);
    let input = hmac_sha256(
        &*prk_key,
        &[b"WebPush: info\0", browser_key, message_key, &[1]],
    );
    let prk = hmac_sha256(salt, &[&*input]);
    let key = hmac_sha256(&*prk, &[b"Content-Encoding: aes128gcm\0", &[1]]);
    let nonce = hmac_sha256(&*prk, &[b"Content-Encoding: nonce\0", &[1]]);
    let key = UnboundKey::new(&AES_128_GCM, &key[..AES_128_GCM.key_len()])
        .expect("a 16-byte key is valid");
    let mut first = [0u8; NONCE_LEN];
    first.copy_from_slice(&nonce[..NONCE_LEN]);
    (LessSafeKey::new(key), first)
}

/// The one record of a message: its header, then `plain` with the mark of the
/// last record and the padding, encrypted.
fn record(
    (key, nonce): (LessSafeKey, [u8; NONCE_LEN]),
    salt: &[u8],
    message_key: &[u8],
    plain: &[u8],
    padded_len: usize,
) -> Vec<u8> {
    let mut sealed = plain.to_vec();
    sealed.push(2);
    sealed.resize(sealed.len().max(padded_len), 0);
    key.seal_in_place_append_tag(
        Nonce::assume_unique_for_key(nonce),
        Aad::empty(),
        &mut sealed,
    )
    .expect("AES-GCM sealing of an in-memory buffer cannot fail");
    let mut body = Vec::with_capacity(SALT_LEN + 5 + message_key.len() + sealed.len());
    body.extend_from_slice(salt);
    body.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    body.push(u8::try_from(message_key.len()).expect("a P-256 point has 65 bytes"));
    body.extend_from_slice(message_key);
    body.extend_from_slice(&sealed);
    body
}

/// `plain` as only the browser of `subscription` can read it.
fn encrypt(subscription: &Subscription, plain: &[u8]) -> Result<Vec<u8>, ring::error::Unspecified> {
    let random = SystemRandom::new();
    let browser_key =
        decode(&subscription.p256dh, PUBLIC_KEY_LEN).ok_or(ring::error::Unspecified)?;
    let auth = decode(&subscription.auth, AUTH_LEN).ok_or(ring::error::Unspecified)?;
    let own = EphemeralPrivateKey::generate(&ECDH_P256, &random)?;
    let message_key = own.compute_public_key()?;
    let mut salt = [0u8; SALT_LEN];
    random.fill(&mut salt)?;
    let keys = agree_ephemeral(
        own,
        &UnparsedPublicKey::new(&ECDH_P256, &browser_key),
        |shared| content_keys(shared, &auth, &browser_key, message_key.as_ref(), &salt),
    )?;
    Ok(record(keys, &salt, message_key.as_ref(), plain, PADDED_LEN))
}

/// What became of a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Delivery {
    /// The push service has it.
    Taken,
    /// The browser no longer takes messages: its subscription is to be
    /// forgotten.
    Gone,
    /// Not even after another try: a status code, or what went wrong.
    Failed(String),
}

/// Sends messages to the push services.
#[derive(Debug, Clone)]
pub struct PushSender {
    http: reqwest::Client,
    retries: [Duration; 2],
}

impl PushSender {
    pub fn new(development: bool) -> Result<Self, reqwest::Error> {
        let http = reqwest::Client::builder()
            .timeout(TIMEOUT)
            // The address was checked; another one behind it was not.
            .redirect(reqwest::redirect::Policy::none())
            .https_only(!development)
            .build()?;
        Ok(Self {
            http,
            retries: RETRIES,
        })
    }

    /// The same without waiting between two tries.
    #[cfg(any(test, feature = "testing"))]
    pub fn impatient(mut self) -> Self {
        self.retries = [Duration::ZERO; 2];
        self
    }

    /// Sends `message` to one browser, up to three times.
    pub async fn send(
        &self,
        key: &ServerKey,
        to: &Subscription,
        message: &[u8],
        now: DateTime<Utc>,
    ) -> Delivery {
        let mut waits = self.retries.iter();
        loop {
            let failed = match self.try_once(key, to, message, now).await {
                Ok(delivery) => return delivery,
                Err(failed) => failed,
            };
            match waits.next() {
                Some(wait) => tokio::time::sleep(*wait).await,
                None => return Delivery::Failed(failed),
            }
        }
    }

    /// `Err`: another try may do.
    async fn try_once(
        &self,
        key: &ServerKey,
        to: &Subscription,
        message: &[u8],
        now: DateTime<Utc>,
    ) -> Result<Delivery, String> {
        let (Ok(body), Some(authorization)) = (encrypt(to, message), key.authorization(to, now))
        else {
            return Ok(Delivery::Failed("ENCRYPTION".into()));
        };
        let Ok(mut authorization) = HeaderValue::from_str(&authorization) else {
            return Ok(Delivery::Failed("ENCRYPTION".into()));
        };
        authorization.set_sensitive(true);
        let answer = self
            .http
            .post(&to.endpoint)
            .header(AUTHORIZATION, authorization)
            .header(CONTENT_ENCODING, "aes128gcm")
            .header(CONTENT_TYPE, "application/octet-stream")
            .header("ttl", TTL_SECONDS)
            .header("urgency", "high")
            .body(body)
            .send()
            .await
            // Never the error's own words: they carry the secret address.
            .map_err(|error| {
                if error.is_timeout() {
                    "TIMEOUT"
                } else {
                    "NETWORK"
                }
                .to_owned()
            })?;
        let status = answer.status();
        match status.as_u16() {
            200..=299 => Ok(Delivery::Taken),
            404 | 410 => Ok(Delivery::Gone),
            429 | 500..=599 => Err(format!("HTTP_{}", status.as_u16())),
            code => Ok(Delivery::Failed(format!("HTTP_{code}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use ring::signature::{ECDSA_P256_SHA256_FIXED, UnparsedPublicKey as Verifier};

    use super::*;

    fn b64(value: &str) -> Vec<u8> {
        URL_SAFE_NO_PAD.decode(value).unwrap()
    }

    // The example of RFC 8291, section 5 and appendix A.
    const BROWSER_KEY: &str =
        "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
    const AUTH: &str = "BTBZMqHH6r4Tts7J_aSIgg";

    #[test]
    fn a_message_is_encrypted_as_in_the_example_of_the_standard() {
        let message_key = b64(
            "BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8",
        );
        let shared = b64("kyrL1jIIOHEzg3sM2ZWRHDRB62YACZhhSlknJ672kSs");
        let salt = b64("DGv6ra1nlYgDCS1FRnbzlw");
        let keys = content_keys(&shared, &b64(AUTH), &b64(BROWSER_KEY), &message_key, &salt);
        let body = record(
            keys,
            &salt,
            &message_key,
            b"When I grow up, I want to be a watermelon",
            0,
        );
        assert_eq!(
            URL_SAFE_NO_PAD.encode(body),
            "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN"
        );
    }

    fn subscription(endpoint: &str) -> Result<Subscription, &'static str> {
        Subscription::new(
            endpoint,
            BROWSER_KEY,
            AUTH,
            "https://letters.example.com",
            false,
        )
    }

    #[test]
    fn every_message_has_the_same_length_and_its_own_key() {
        let to = subscription("https://fcm.googleapis.com/fcm/send/abc").unwrap();
        let (short, long) = (
            encrypt(&to, b"a").unwrap(),
            encrypt(&to, &[b'x'; 900]).unwrap(),
        );
        assert_eq!(short.len(), long.len());
        assert!(short.len() < 4_096, "push services take 4 KiB");
        assert_ne!(short[..86], long[..86], "salt and key are used once");
    }

    #[test]
    fn only_the_push_services_of_browsers_are_called() {
        for taken in [
            "https://fcm.googleapis.com/fcm/send/abc:def",
            "https://updates.push.services.mozilla.com/wpush/v2/gAAA",
            "https://wns2-par02p.notify.windows.com/w/?token=BQY",
            "https://web.push.apple.com/QGuA",
        ] {
            assert!(subscription(taken).is_ok(), "{taken}");
        }
        for refused in [
            "http://fcm.googleapis.com/fcm/send/abc",
            "https://fcm.googleapis.com:8443/x",
            "https://user:word@fcm.googleapis.com/x",
            "https://fcm.googleapis.com.example.org/x",
            "https://evilfcm.googleapis.com/x",
            "https://169.254.169.254/latest/meta-data",
            "http://127.0.0.1:8080/",
            "https://localhost/x",
            "not an address",
            "",
        ] {
            assert_eq!(subscription(refused), Err("endpoint"), "{refused}");
        }
        // A push service on this computer: tests of a development server only.
        let local = |development| {
            Subscription::new("http://127.0.0.1:9/x", BROWSER_KEY, AUTH, "", development)
        };
        assert!(local(true).is_ok());
        assert_eq!(local(false), Err("endpoint"));
    }

    #[test]
    fn keys_that_are_none_are_refused() {
        let with = |p256dh: &str, auth: &str| {
            Subscription::new("https://web.push.apple.com/x", p256dh, auth, "", false).err()
        };
        assert_eq!(with(BROWSER_KEY, AUTH), None);
        assert_eq!(with(&format!("{BROWSER_KEY}="), &format!("{AUTH}==")), None);
        assert_eq!(with(BROWSER_KEY, "c2hvcnQ"), Some("auth"));
        assert_eq!(with("c2hvcnQ", AUTH), Some("p256dh"));
        // 65 bytes, but no point of the curve.
        let mut off = b64(BROWSER_KEY);
        off[64] ^= 1;
        assert_eq!(with(&URL_SAFE_NO_PAD.encode(off), AUTH), Some("p256dh"));
    }

    #[test]
    fn the_server_names_itself_with_a_signed_token() {
        let key = ServerKey::read(&ServerKey::generate()).unwrap();
        let now: DateTime<Utc> = "2026-12-27T10:00:00Z".parse().unwrap();
        for (origin, contact) in [
            ("https://letters.example.com", "https://letters.example.com"),
            // A development page has no address anybody could reach.
            ("http://localhost:3000", env!("CARGO_PKG_REPOSITORY")),
        ] {
            let to = Subscription::new(
                "https://web.push.apple.com/secret",
                BROWSER_KEY,
                AUTH,
                origin,
                false,
            )
            .unwrap();
            let header = key.authorization(&to, now).unwrap();
            let (token, public) = header
                .strip_prefix("vapid t=")
                .unwrap()
                .split_once(", k=")
                .unwrap();
            assert_eq!(public, key.public_key());
            assert_eq!(b64(public).len(), PUBLIC_KEY_LEN);
            let (signed, signature) = token.rsplit_once('.').unwrap();
            Verifier::new(&ECDSA_P256_SHA256_FIXED, b64(public))
                .verify(signed.as_bytes(), &b64(signature))
                .expect("signed with the key it names");
            let claims: serde_json::Value =
                serde_json::from_slice(&b64(signed.split_once('.').unwrap().1)).unwrap();
            assert_eq!(
                claims["aud"], "https://web.push.apple.com",
                "never the address itself"
            );
            assert_eq!(claims["sub"], contact);
            assert_eq!(
                claims["exp"],
                (now + chrono::Duration::hours(12)).timestamp()
            );
        }
        assert!(ServerKey::read(b"no key").is_none());
    }
}
