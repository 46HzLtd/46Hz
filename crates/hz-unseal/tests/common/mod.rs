//! Shared helpers of the pure post-quantum v4 `hz-unseal` tests.
#![allow(dead_code, unused_imports)]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use chrono::{SecondsFormat, Utc};
use hz_seal::format::{
    AES_GCM_NONCE_BYTES, ALG_CIPHER, ALG_KDF, ALG_KEM, ALG_ROOT, ALG_SIGNER, ARMOR_PUBLIC_KEY,
    ARMOR_SEALED_RECORD, ARMOR_SIGNER_SECRET, CEK_BYTES, ML_KEM_1024_CT_BYTES, PUBLIC_KEY_FORMAT,
    PublicKeyDoc, SEAL_ENVELOPE_FORMAT, SIGNED_RECORD_FORMAT, SealedEnvelope, SignedRecordPayload,
    decode_b64, decode_b64_exact, decode_single_armor, derive_wrap_key, encode_armor, encode_b64,
    envelope_aad, kem_fingerprint, key_binding_statement, record_signature_input, root_fingerprint,
    wrap_cek_aad,
};
use hz_seal::{SealSigner, parse_sealed_envelope};
use ml_dsa::{
    Keypair as MlDsaKeypair, MlDsa87, Signer as MlDsaSigner, SigningKey as MlDsaSigningKey,
};
use ml_kem::{
    Ciphertext, Decapsulate, DecapsulationKey, Encapsulate, EncapsulationKey, Kem, MlKem1024,
};
use pkcs8::{DecodePrivateKey, DecodePublicKey, EncodePublicKey, LineEnding};
use rand_core::UnwrapErr;
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};
use slh_dsa::signature::{Keypair, Signer};
use slh_dsa::{Shake256s, SigningKey as SlhSigningKey};

/// The throwaway passphrase of the keys the tests generate (never a real one).
pub const PASSPHRASE: &str = "throwaway test passphrase 46Hz";

/// A legacy OpenPGP message block (refused as SEALED_CLASSICAL before passphrase).
pub const CLASSICAL_SEALED: &str =
    "-----BEGIN PGP MESSAGE-----\n\nwcBMAQAAAAAAAA==\n-----END PGP MESSAGE-----\n";

/// A legacy OpenPGP public key block (refused as KEY_CLASSICAL).
pub const CLASSICAL_PUBLIC: &str = "-----BEGIN PGP PUBLIC KEY BLOCK-----\n\nmDMEAAAAAAAAAAAAAAAAAAAA\n=AAAA\n-----END PGP PUBLIC KEY BLOCK-----\n";

/// A legacy OpenPGP private key block (refused as KEY_CLASSICAL).
pub const CLASSICAL_SECRET: &str = "-----BEGIN PGP PRIVATE KEY BLOCK-----\n\nlQIEAAAAAAAAAAAAAAAAAAAA\n=AAAA\n-----END PGP PRIVATE KEY BLOCK-----\n";

pub struct TestKey {
    pub root_sk: SlhSigningKey<Shake256s>,
    pub kem_dk: DecapsulationKey<MlKem1024>,
    pub kem_ek: EncapsulationKey<MlKem1024>,
    pub root_fpr: String,
    pub kem_fpr: String,
    pub public_doc: PublicKeyDoc,
    pub public_armored: String,
}

pub fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("hz-seal")
        .join("tests")
        .join("fixtures")
        .join(name)
}

pub fn fixture(name: &str) -> String {
    std::fs::read_to_string(fixture_path(name)).unwrap()
}

pub fn fixture_arg(name: &str) -> String {
    fixture_path(name).to_str().unwrap().to_owned()
}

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

    let stmt = key_binding_statement(name, &created_at, None, &root_fpr, &kem_fpr);
    let sig = root_sk.sign(stmt.as_bytes());
    let public_doc = PublicKeyDoc {
        format: PUBLIC_KEY_FORMAT.to_owned(),
        user_id: name.to_owned(),
        created_at,
        expires_at: None,
        root_algorithm: ALG_ROOT.to_owned(),
        root_public_key_pem: root_pem,
        encryption_algorithm: ALG_KEM.to_owned(),
        encryption_public_key_pem: kem_pem,
        binding_signature: encode_b64(&sig.to_bytes()),
    };
    let public_armored = encode_armor(ARMOR_PUBLIC_KEY, &serde_json::to_vec(&public_doc).unwrap());
    TestKey {
        root_sk,
        kem_dk,
        kem_ek,
        root_fpr,
        kem_fpr,
        public_doc,
        public_armored,
    }
}

pub fn signer() -> (SealSigner, hz_seal::GeneratedSigner) {
    let generated = SealSigner::generate("test").unwrap();
    let signer = SealSigner::from_armored(&generated.secret_armored).unwrap();
    (signer, generated)
}

/// Signs arbitrary `json` bytes into an inner `46hz-signed-record-v4` payload
/// using the armored `ML-DSA-87` server signer secret (even for stale format
/// tags that `hz_seal` would refuse to seal).
pub fn unwrapped(json: &[u8], signer_secret: &str) -> Vec<u8> {
    let bytes = decode_single_armor(signer_secret, ARMOR_SIGNER_SECRET).unwrap();
    let doc: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let sk =
        MlDsaSigningKey::<MlDsa87>::from_pkcs8_pem(doc["privateKeyPem"].as_str().unwrap()).unwrap();
    let vk_der = sk.verifying_key().to_public_key_der().unwrap();
    let fpr = hz_seal::format::signer_fingerprint(vk_der.as_bytes());
    let signed_at = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
    let msg = record_signature_input(&signed_at, json);
    let sig = sk.sign(&msg);
    let payload = SignedRecordPayload {
        format: SIGNED_RECORD_FORMAT.to_owned(),
        algorithm: ALG_SIGNER.to_owned(),
        signer_fingerprint: fpr,
        signed_at,
        payload_base64: encode_b64(json),
        signature_base64: encode_b64(sig.encode().as_slice()),
    };
    serde_json::to_vec(&payload).unwrap()
}

/// An inner record payload with an invalid all-zero signature.
pub fn unsigned(json: &[u8]) -> Vec<u8> {
    let payload = SignedRecordPayload {
        format: SIGNED_RECORD_FORMAT.to_owned(),
        algorithm: ALG_SIGNER.to_owned(),
        signer_fingerprint: "0".repeat(64),
        signed_at: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
        payload_base64: encode_b64(json),
        signature_base64: encode_b64(&vec![0u8; hz_seal::format::ML_DSA_87_SIG_BYTES]),
    };
    serde_json::to_vec(&payload).unwrap()
}

/// Seals arbitrary `json` bytes (including stale tags like `46hz-origin-v3`)
/// to a v4 public key, bypassing `hz-seal`'s record validation.
pub fn seal_raw_v4(json: &[u8], signer_secret: &str, recipient_public: &str) -> String {
    let pub_bytes = decode_single_armor(recipient_public, ARMOR_PUBLIC_KEY).unwrap();
    let pub_doc: PublicKeyDoc = serde_json::from_slice(&pub_bytes).unwrap();
    let ek = EncapsulationKey::<MlKem1024>::from_public_key_pem(&pub_doc.encryption_public_key_pem)
        .unwrap();
    let kem_der = ek.to_public_key_der().unwrap();
    let kem_fpr = kem_fingerprint(kem_der.as_bytes());

    let mut padded = json.to_vec();
    let size = padded.len().div_ceil(1024).max(1) * 1024;
    padded.resize(size, b' ');
    let inner_bytes = unwrapped(&padded, signer_secret);

    let rng = SystemRandom::new();
    let mut cek = [0u8; CEK_BYTES];
    rng.fill(&mut cek).unwrap();
    let mut payload_nonce = [0u8; AES_GCM_NONCE_BYTES];
    rng.fill(&mut payload_nonce).unwrap();
    let mut wrap_nonce = [0u8; AES_GCM_NONCE_BYTES];
    rng.fill(&mut wrap_nonce).unwrap();

    let (ct, ss) = ek.encapsulate();
    let kek = derive_wrap_key(ss.as_slice(), &kem_fpr, ct.as_slice());
    let wrap_aad = wrap_cek_aad(&kem_fpr, ct.as_slice());
    let mut wrapped = cek.to_vec();
    let wrap_key = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &kek[..]).unwrap());
    wrap_key
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(wrap_nonce),
            Aad::from(&wrap_aad),
            &mut wrapped,
        )
        .unwrap();

    let recipients = vec![hz_seal::EnvelopeRecipient {
        key_id: kem_fpr,
        kem_ciphertext: encode_b64(ct.as_slice()),
        wrap_nonce: encode_b64(&wrap_nonce),
        wrapped_cek: encode_b64(&wrapped),
    }];
    let aad = envelope_aad(ALG_KEM, ALG_KDF, ALG_CIPHER, &payload_nonce, &recipients);
    let mut ciphertext = inner_bytes;
    let data_key = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &cek).unwrap());
    data_key
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(payload_nonce),
            Aad::from(&aad),
            &mut ciphertext,
        )
        .unwrap();

    let env = SealedEnvelope {
        format: SEAL_ENVELOPE_FORMAT.to_owned(),
        kem: ALG_KEM.to_owned(),
        kdf: ALG_KDF.to_owned(),
        cipher: ALG_CIPHER.to_owned(),
        recipients,
        nonce: encode_b64(&payload_nonce),
        ciphertext: encode_b64(&ciphertext),
    };
    encode_armor(ARMOR_SEALED_RECORD, &serde_json::to_vec(&env).unwrap())
}

/// Decrypts a `46hz-seal-v4` envelope in test code, returning the inner
/// `46hz-signed-record-v4` JSON bytes.
pub fn decrypt_inner(sealed: &str, key: &TestKey) -> Result<Vec<u8>, String> {
    let env = parse_sealed_envelope(sealed).map_err(|e| e.to_string())?;
    let r = env
        .recipients
        .iter()
        .find(|r| r.key_id.eq_ignore_ascii_case(&key.kem_fpr))
        .ok_or("not recipient")?;
    let ct_bytes = decode_b64_exact::<ML_KEM_1024_CT_BYTES>(&r.kem_ciphertext, "kem")
        .map_err(|e| e.to_string())?;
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
        .map_err(|_| "unwrap failed")?;
    let nonce = decode_b64_exact::<AES_GCM_NONCE_BYTES>(&env.nonce, "nonce").unwrap();
    let mut ct_payload = decode_b64(&env.ciphertext, "ciphertext").unwrap();
    let aad = envelope_aad(&env.kem, &env.kdf, &env.cipher, &nonce, &env.recipients);
    let data_key = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, cek).unwrap());
    let plain = data_key
        .open_in_place(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(&aad),
            &mut ct_payload,
        )
        .map_err(|_| "open failed")?;
    Ok(plain.to_vec())
}

pub fn unseal(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hz-unseal"))
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .output()
        .expect("run hz-unseal")
}

pub fn unseal_with(dir: &Path, args: &[&str], input: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_hz-unseal"))
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run hz-unseal");
    let mut stdin = child.stdin.take().unwrap();
    let _ = stdin.write_all(input);
    drop(stdin);
    child.wait_with_output().expect("wait for hz-unseal")
}

pub fn line(passphrase: &str) -> Vec<u8> {
    format!("{passphrase}\n").into_bytes()
}

pub fn twice(passphrase: &str) -> Vec<u8> {
    format!("{passphrase}\n{passphrase}\n").into_bytes()
}

pub fn generate_cli(dir: &Path, name: &str, passphrase: &str) -> PathBuf {
    let output = unseal_with(
        dir,
        &[
            "generate",
            "--out",
            name,
            "--user-id",
            &format!("46Hz test key {name} (throwaway)"),
            "--passphrase-stdin",
        ],
        &twice(passphrase),
    );
    assert!(output.status.success(), "{}", stderr(&output));
    dir.join(name)
}

pub fn arg(path: &Path) -> String {
    path.to_str().unwrap().to_owned()
}

pub fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

pub fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

pub fn json_of(output: &Output) -> serde_json::Value {
    assert!(
        output.stderr.is_empty(),
        "--json writes nothing to standard error: {}",
        stderr(output)
    );
    let text = stdout(output);
    assert_eq!(text.trim_end().lines().count(), 1, "one line: {text}");
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["schema"], "hz-unseal-v3");
    assert_eq!(value["version"], env!("CARGO_PKG_VERSION"));
    value
}
