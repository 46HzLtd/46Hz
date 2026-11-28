//! Shared test helpers for pure post-quantum v4 `hz-seal` tests.
//!
//! Tests only: the `hz-seal` library itself never decapsulates a seal or holds
//! a representative secret key.
#![allow(dead_code)]

use std::path::PathBuf;

use chrono::{SecondsFormat, Utc};
use hz_seal::format::{
    AES_GCM_NONCE_BYTES, ALG_CIPHER, ALG_KDF, ALG_KEM, ALG_ROOT, ARMOR_PUBLIC_KEY,
    ARMOR_REVOCATION, ARMOR_SECRET_KEY, CEK_BYTES, ML_KEM_1024_CT_BYTES, PUBLIC_KEY_FORMAT,
    PublicKeyDoc, REVOCATION_FORMAT, RevocationDoc, SIGNED_RECORD_FORMAT, SignedRecordPayload,
    decode_b64, decode_b64_exact, derive_wrap_key, encode_armor, encode_b64, envelope_aad,
    kem_fingerprint, key_binding_statement, key_revocation_statement, record_signature_input,
    root_fingerprint, wrap_cek_aad,
};
use hz_seal::{SealSigner, SignerKey, parse_sealed_envelope, verify_unwrapped};
use ml_kem::{Ciphertext, Decapsulate, DecapsulationKey, EncapsulationKey, Kem, MlKem1024};
use pkcs8::EncodePublicKey;
use rand_core::UnwrapErr;
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use slh_dsa::signature::{Keypair, Signer};
use slh_dsa::{Shake256s, SigningKey as SlhSigningKey};

pub struct TestKey {
    pub root_sk: SlhSigningKey<Shake256s>,
    pub kem_dk: DecapsulationKey<MlKem1024>,
    pub kem_ek: EncapsulationKey<MlKem1024>,
    pub root_fpr: String,
    pub kem_fpr: String,
    pub public_doc: PublicKeyDoc,
    pub public_armored: String,
    pub revocation_doc: RevocationDoc,
    pub revocation_armored: String,
}

pub fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

pub fn fixture(name: &str) -> String {
    std::fs::read_to_string(fixture_path(name)).unwrap()
}

/// `primary <FPR>` and `encryption <FPR>` from a `.fpr` file.
pub fn fingerprints(name: &str) -> (String, String) {
    let text = fixture(name);
    let field = |label: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(label))
            .unwrap()
            .trim()
            .to_owned()
    };
    (field("primary "), field("encryption "))
}

pub fn generate_key(name: &str) -> TestKey {
    let created = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
    generate_key_at(name, &created, None)
}

pub fn generate_key_at(name: &str, created_at: &str, expires_at: Option<&str>) -> TestKey {
    let mut rng = UnwrapErr(getrandom::SysRng);
    let root_sk = SlhSigningKey::<Shake256s>::new(&mut rng);
    let root_vk = root_sk.verifying_key();
    let root_pem = root_vk.to_public_key_pem(pkcs8::LineEnding::LF).unwrap();
    let root_der = root_vk.to_public_key_der().unwrap();
    let root_fpr = root_fingerprint(root_der.as_bytes());

    let (kem_dk, kem_ek) = MlKem1024::generate_keypair_from_rng(&mut rng);
    let kem_pem = kem_ek.to_public_key_pem(pkcs8::LineEnding::LF).unwrap();
    let kem_der = kem_ek.to_public_key_der().unwrap();
    let kem_fpr = kem_fingerprint(kem_der.as_bytes());

    let statement = key_binding_statement(name, created_at, expires_at, &root_fpr, &kem_fpr);
    let sig = root_sk.sign(statement.as_bytes());
    let public_doc = PublicKeyDoc {
        format: PUBLIC_KEY_FORMAT.to_owned(),
        user_id: name.to_owned(),
        created_at: created_at.to_owned(),
        expires_at: expires_at.map(str::to_owned),
        root_algorithm: ALG_ROOT.to_owned(),
        root_public_key_pem: root_pem,
        encryption_algorithm: ALG_KEM.to_owned(),
        encryption_public_key_pem: kem_pem,
        binding_signature: encode_b64(&sig.to_bytes()),
    };
    let public_armored = encode_armor(ARMOR_PUBLIC_KEY, &serde_json::to_vec(&public_doc).unwrap());

    let rev_reason = "key compromised";
    let rev_stmt = key_revocation_statement(&root_fpr, &kem_fpr, name, created_at, rev_reason);
    let rev_sig = root_sk.sign(rev_stmt.as_bytes());
    let revocation_doc = RevocationDoc {
        format: REVOCATION_FORMAT.to_owned(),
        root_fingerprint: root_fpr.clone(),
        encryption_fingerprint: kem_fpr.clone(),
        user_id: name.to_owned(),
        created_at: created_at.to_owned(),
        reason: rev_reason.to_owned(),
        signature: encode_b64(&rev_sig.to_bytes()),
    };
    let revocation_armored = encode_armor(
        ARMOR_REVOCATION,
        &serde_json::to_vec(&revocation_doc).unwrap(),
    );

    TestKey {
        root_sk,
        kem_dk,
        kem_ek,
        root_fpr,
        kem_fpr,
        public_doc,
        public_armored,
        revocation_doc,
        revocation_armored,
    }
}

pub fn fake_secret_block() -> String {
    encode_armor(ARMOR_SECRET_KEY, b"{\"format\":\"46hz-seal-secret-v4\"}")
}

/// A throwaway server ML-DSA-87 signing key: the loaded signer and its halves.
pub fn signer() -> (SealSigner, hz_seal::GeneratedSigner) {
    let generated = SealSigner::generate("test").unwrap();
    let signer = SealSigner::from_armored(&generated.secret_armored).unwrap();
    (signer, generated)
}

/// Decrypts a `46hz-seal-v4` envelope in test code, returning the decrypted
/// inner `46hz-signed-record-v4` JSON bytes.
pub fn decrypt_inner(sealed: &str, key: &TestKey) -> Result<Vec<u8>, String> {
    let env = parse_sealed_envelope(sealed).map_err(|e| e.to_string())?;
    if env.kem != ALG_KEM || env.kdf != ALG_KDF || env.cipher != ALG_CIPHER {
        return Err(format!(
            "unexpected algorithms: {} / {} / {}",
            env.kem, env.kdf, env.cipher
        ));
    }
    let recipient = env
        .recipients
        .iter()
        .find(|r| r.key_id.eq_ignore_ascii_case(&key.kem_fpr))
        .ok_or_else(|| "key is not a recipient".to_owned())?;
    let ct_bytes = decode_b64_exact::<ML_KEM_1024_CT_BYTES>(&recipient.kem_ciphertext, "kem")
        .map_err(|e| e.to_string())?;
    let ct: Ciphertext<MlKem1024> = ct_bytes.into();
    let ss = key.kem_dk.decapsulate(&ct);
    let kek = derive_wrap_key(ss.as_slice(), &recipient.key_id, &ct_bytes);
    let wrap_nonce = decode_b64_exact::<AES_GCM_NONCE_BYTES>(&recipient.wrap_nonce, "wrapNonce")
        .map_err(|e| e.to_string())?;
    let mut wrapped =
        decode_b64(&recipient.wrapped_cek, "wrappedCek").map_err(|e| e.to_string())?;
    let wrap_aad = wrap_cek_aad(&recipient.key_id, &ct_bytes);
    let wrap_key =
        LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &kek[..]).map_err(|_| "wrap key init")?);
    let cek = wrap_key
        .open_in_place(
            Nonce::assume_unique_for_key(wrap_nonce),
            Aad::from(&wrap_aad),
            &mut wrapped,
        )
        .map_err(|_| "CEK unwrap failed".to_owned())?;
    if cek.len() != CEK_BYTES {
        return Err(format!("CEK length {}", cek.len()));
    }

    let payload_nonce =
        decode_b64_exact::<AES_GCM_NONCE_BYTES>(&env.nonce, "nonce").map_err(|e| e.to_string())?;
    let mut ct_payload = decode_b64(&env.ciphertext, "ciphertext").map_err(|e| e.to_string())?;
    let aad = envelope_aad(
        &env.kem,
        &env.kdf,
        &env.cipher,
        &payload_nonce,
        &env.recipients,
    );
    let data_key =
        LessSafeKey::new(UnboundKey::new(&AES_256_GCM, cek).map_err(|_| "data key init")?);
    let plain = data_key
        .open_in_place(
            Nonce::assume_unique_for_key(payload_nonce),
            Aad::from(&aad),
            &mut ct_payload,
        )
        .map_err(|_| "payload AES-256-GCM open failed".to_owned())?;
    Ok(plain.to_vec())
}

/// Decrypts a `46hz-seal-v4` envelope and returns the inner record JSON bytes
/// without verifying the server ML-DSA-87 signature.
pub fn open(sealed: &str, key: &TestKey) -> Result<Vec<u8>, String> {
    let inner = decrypt_inner(sealed, key)?;
    let doc: SignedRecordPayload = serde_json::from_slice(&inner).map_err(|e| e.to_string())?;
    decode_b64(&doc.payload_base64, "payloadBase64").map_err(|e| e.to_string())
}

/// Decrypts a `46hz-seal-v4` envelope and verifies its ML-DSA-87 server signature.
pub fn open_verified(sealed: &str, key: &TestKey, signer_public: &str) -> Result<Vec<u8>, String> {
    let inner = decrypt_inner(sealed, key)?;
    let server = SignerKey::from_armored(signer_public).map_err(|e| e.to_string())?;
    let doc: SignedRecordPayload = serde_json::from_slice(&inner).map_err(|e| e.to_string())?;
    if doc.format != SIGNED_RECORD_FORMAT {
        return Err(format!("bad format {}", doc.format));
    }
    // Verify via hz-seal's public verifier when it's an origin record, or directly check signature:
    if let Ok(verified) = verify_unwrapped(&inner, &server) {
        return Ok(verified.json.to_vec());
    }
    if let Ok(verified) = hz_seal::verify_unwrapped_copy(&inner, &server) {
        return Ok(verified.json.to_vec());
    }
    if let Ok(verified) = hz_seal::verify_unwrapped_text(&inner, &server) {
        return Ok(verified.json.to_vec());
    }
    Err("signature or record format verification failed".to_owned())
}

/// Builds a tampered/unsigned inner JSON payload for negative tests.
pub fn unsigned_inner(json: &[u8]) -> Vec<u8> {
    let payload = SignedRecordPayload {
        format: SIGNED_RECORD_FORMAT.to_owned(),
        algorithm: hz_seal::ALG_SIGNER.to_owned(),
        signer_fingerprint: "0".repeat(64),
        signed_at: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
        payload_base64: encode_b64(json),
        signature_base64: encode_b64(&vec![0u8; hz_seal::format::ML_DSA_87_SIG_BYTES]),
    };
    let _ = record_signature_input;
    serde_json::to_vec(&payload).unwrap()
}
