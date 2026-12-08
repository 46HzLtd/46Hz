//! Helpers shared by the letter / reply integration tests: drive the real
//! endpoints, and moderate through storage (the staff API is tested on its own).

#![allow(dead_code)]

use std::time::Duration;

use chrono::{SecondsFormat, Utc};
use hz_core::{LetterStatus, ReplyStatus, RiskLevel, StaffRole};
use hz_seal::format::{
    AES_GCM_NONCE_BYTES, ALG_CIPHER, ALG_KDF, ALG_KEM, ALG_ROOT, ARMOR_PUBLIC_KEY, CEK_BYTES,
    ML_KEM_1024_CT_BYTES, PUBLIC_KEY_FORMAT, PublicKeyDoc, decode_b64, decode_b64_exact,
    derive_wrap_key, encode_armor, encode_b64, envelope_aad, kem_fingerprint,
    key_binding_statement, root_fingerprint, wrap_cek_aad,
};
use hz_server::testing::{TestApp, TestResponse, TestUser};
use hz_storage::{ModerateLetter, ModerateReply, ModerationLogQuery};
use ml_kem::{Ciphertext, Decapsulate, DecapsulationKey, Kem, MlKem1024};
use pkcs8::{EncodePublicKey, LineEnding};
use rand_core::UnwrapErr;
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use serde_json::{Value, json};
use slh_dsa::signature::{Keypair, Signer};
use slh_dsa::{Shake256s, SigningKey as SlhSigningKey};

/// ≥ 40 UTF-16 units; FakeAi tags it `lonely` / `work`.
pub const LETTER: &str =
    "I have been feeling lonely at work lately and I do not know who to talk to about it.";
/// ≥ 20 UTF-16 units.
pub const REPLY: &str = "Thank you for sharing this. You are not alone in feeling this way.";
pub const FRAME_WAIT: Duration = Duration::from_secs(5);

pub async fn preview(app: &TestApp, user: &TestUser, text: &str) -> Value {
    let res = app
        .post("/api/v1/letters/preview")
        .user(user)
        .json(&json!({ "rawText": text }))
        .send()
        .await;
    res.assert_status(201);
    res.json()
}

pub async fn confirm(app: &TestApp, user: &TestUser, id: &str, text: &str) -> TestResponse {
    app.post("/api/v1/letters")
        .user(user)
        .json(&json!({ "letterId": id, "processedText": text }))
        .send()
        .await
}

/// Preview + confirm with the processed text unchanged; returns the letter id.
pub async fn submitted_letter(app: &TestApp, user: &TestUser, text: &str) -> String {
    let draft = preview(app, user, text).await;
    let id = draft["id"].as_str().unwrap().to_owned();
    confirm(app, user, &id, draft["processedText"].as_str().unwrap())
        .await
        .assert_status(200);
    id
}

pub async fn approve_letter(app: &TestApp, id: &str) {
    app.storage()
        .moderate_letter(
            ModerateLetter {
                letter_id: id.to_owned(),
                status: LetterStatus::Approved,
                risk_level: RiskLevel::Normal,
                reason: None,
                actor: hz_storage::testing::test_actor(StaffRole::Moderator),
            },
            app.now(),
            app.state.settings().delivery_delay_seconds,
        )
        .await
        .unwrap();
}

static APPROVED_SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A letter by `author` that peers can reply to (delivery delay permitting).
/// Uses `LETTER` verbatim when it would not trip the duplicate-letter guard for
/// `author`, otherwise adds a distinct suffix so tests creating multiple
/// letters from one author exercise the full HTTP pipeline cleanly.
pub async fn approved_letter(app: &TestApp, author: &TestUser) -> String {
    let text = if app
        .state
        .spam_guard
        .check_duplicate(&author.id, LETTER, app.now())
    {
        let seq = APPROVED_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        format!("{LETTER} (entry #{seq})")
    } else {
        LETTER.to_owned()
    };
    let id = submitted_letter(app, author, &text).await;
    approve_letter(app, &id).await;
    id
}

pub async fn claim(app: &TestApp, user: &TestUser, id: &str) -> TestResponse {
    app.post(&format!("/api/v1/letters/{id}/claim"))
        .user(user)
        .send()
        .await
}

pub async fn submit_reply(app: &TestApp, user: &TestUser, id: &str) -> TestResponse {
    app.post("/api/v1/replies")
        .user(user)
        .json(&json!({ "letterId": id, "rawText": REPLY, "coachedText": REPLY }))
        .send()
        .await
}

/// Claim + submit; returns the reply id.
pub async fn replied(app: &TestApp, user: &TestUser, id: &str) -> String {
    claim(app, user, id).await.assert_status(200);
    let res = submit_reply(app, user, id).await;
    res.assert_status(201);
    res.json()["reply"]["id"].as_str().unwrap().to_owned()
}

pub async fn approve_reply(app: &TestApp, reply_id: &str) {
    app.storage()
        .moderate_reply(
            ModerateReply {
                reply_id: reply_id.to_owned(),
                status: ReplyStatus::Approved,
                risk_level: None,
                reason: None,
                actor: hz_storage::testing::test_actor(StaffRole::Moderator),
            },
            app.now(),
            app.state.settings().delivery_delay_seconds,
        )
        .await
        .unwrap();
}

pub async fn get_json(app: &TestApp, user: &TestUser, path: &str) -> Value {
    let res = app.get(path).user(user).send().await;
    res.assert_status(200);
    res.json()
}

/// Audit actions for one target, newest first.
pub async fn audit_actions(app: &TestApp, target_id: &str) -> Vec<String> {
    app.storage()
        .list_moderation_events(ModerationLogQuery {
            target_type: None,
            target_id: Some(target_id.to_owned()),
            limit: 50,
        })
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.action)
        .collect()
}

pub fn ids(list: &Value) -> Vec<String> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|v| v["id"].as_str().unwrap().to_owned())
        .collect()
}

pub fn fields(res: &TestResponse) -> Vec<(String, String)> {
    res.error_fields()
}

pub fn field(name: &str, code: &str) -> (String, String) {
    (name.to_owned(), code.to_owned())
}

/// A throwaway pure post-quantum v4 representative key (`SLH-DSA-SHAKE-256s`
/// root + `ML-KEM-1024` encryption key). Tests use it to open what the server
/// sealed; the server itself never holds such a key and has no code that opens
/// a seal.
pub struct TestRepresentativeKey {
    pub kem_dk: DecapsulationKey<MlKem1024>,
    pub kem_fpr: String,
    pub public_armored: String,
}

pub fn representative_key(user_id: &str) -> TestRepresentativeKey {
    let mut rng = UnwrapErr(getrandom::SysRng);
    let created_at = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
    let root_sk = SlhSigningKey::<Shake256s>::new(&mut rng);
    let root_vk = root_sk.verifying_key();
    let root_pem = root_vk.to_public_key_pem(LineEnding::LF).unwrap();
    let root_der = root_vk.to_public_key_der().unwrap();
    let root_fpr = root_fingerprint(root_der.as_bytes());

    let (kem_dk, kem_ek) = MlKem1024::generate_keypair_from_rng(&mut rng);
    let kem_pem = kem_ek.to_public_key_pem(LineEnding::LF).unwrap();
    let kem_der = kem_ek.to_public_key_der().unwrap();
    let kem_fpr = kem_fingerprint(kem_der.as_bytes());

    let stmt = key_binding_statement(user_id, &created_at, None, &root_fpr, &kem_fpr);
    let sig = root_sk.sign(stmt.as_bytes());
    let public_doc = PublicKeyDoc {
        format: PUBLIC_KEY_FORMAT.to_owned(),
        user_id: user_id.to_owned(),
        created_at,
        expires_at: None,
        root_algorithm: ALG_ROOT.to_owned(),
        root_public_key_pem: root_pem,
        encryption_algorithm: ALG_KEM.to_owned(),
        encryption_public_key_pem: kem_pem,
        binding_signature: encode_b64(&sig.to_bytes()),
    };
    let public_armored = encode_armor(ARMOR_PUBLIC_KEY, &serde_json::to_vec(&public_doc).unwrap());
    TestRepresentativeKey {
        kem_dk,
        kem_fpr,
        public_armored,
    }
}

/// A legacy OpenPGP public key block: every v4 seal key check refuses it as classical/legacy.
pub fn classical_representative_public() -> &'static str {
    "-----BEGIN PGP PUBLIC KEY BLOCK-----\n\nmDMEAAAAAAAAAAAAAAAAAAAA\n=AAAA\n-----END PGP PUBLIC KEY BLOCK-----\n"
}

/// The armored public half of `key` (what `HZ_SEAL_PUBLIC_KEYS` names).
pub fn public_armored(key: &TestRepresentativeKey) -> String {
    key.public_armored.clone()
}

/// Decrypts a `46hz-seal-v4` envelope in test code, returning the decrypted
/// inner `46hz-signed-record-v4` JSON bytes for `hz_seal::verify_unwrapped*`.
pub fn decrypt_v4_inner(sealed: &str, key: &TestRepresentativeKey) -> Vec<u8> {
    let env = hz_seal::parse_sealed_envelope(sealed).unwrap();
    assert_eq!(env.kem, ALG_KEM);
    assert_eq!(env.kdf, ALG_KDF);
    assert_eq!(env.cipher, ALG_CIPHER);
    let r = env
        .recipients
        .iter()
        .find(|r| r.key_id.eq_ignore_ascii_case(&key.kem_fpr))
        .expect("recipient present");
    let ct_bytes = decode_b64_exact::<ML_KEM_1024_CT_BYTES>(&r.kem_ciphertext, "kem").unwrap();
    let ct: Ciphertext<MlKem1024> = ct_bytes.into();
    let ss = key.kem_dk.decapsulate(&ct);
    let kek = derive_wrap_key(ss.as_slice(), &r.key_id, &ct_bytes);
    let wrap_nonce = decode_b64_exact::<AES_GCM_NONCE_BYTES>(&r.wrap_nonce, "wrapNonce").unwrap();
    let mut wrapped = decode_b64(&r.wrapped_cek, "wrappedCek").unwrap();
    let wrap_aad = wrap_cek_aad(&r.key_id, &ct_bytes);
    let wrap_key = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &kek[..]).unwrap());
    let cek = wrap_key
        .open_in_place(
            Nonce::assume_unique_for_key(wrap_nonce),
            Aad::from(&wrap_aad),
            &mut wrapped,
        )
        .unwrap();
    assert_eq!(cek.len(), CEK_BYTES);

    let nonce = decode_b64_exact::<AES_GCM_NONCE_BYTES>(&env.nonce, "nonce").unwrap();
    let mut ct_payload = decode_b64(&env.ciphertext, "ciphertext").unwrap();
    let aad = envelope_aad(&env.kem, &env.kdf, &env.cipher, &nonce, &env.recipients);
    let data_key = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, cek).unwrap());
    data_key
        .open_in_place(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(&aad),
            &mut ct_payload,
        )
        .unwrap()
        .to_vec()
}

/// Every recipient of `sealed` is pure post-quantum v4 (`ML-KEM-1024`), read
/// with the parse-only inspector (nothing is decrypted).
pub fn assert_post_quantum(sealed: &str) {
    let recipients = hz_seal::sealed_recipients(sealed).unwrap();
    assert!(!recipients.is_empty(), "a sealed value has a recipient");
    for recipient in &recipients {
        assert!(recipient.is_post_quantum(), "{recipient:?}");
        assert_eq!(recipient.version, 4);
        assert_eq!(recipient.algorithm.as_deref(), Some(hz_seal::ALG_KEM));
    }
}
