//! Opening sealed pure post-quantum v4 values (`46hz-seal-v4`) in memory:
//!
//! 1. inspect the envelope header ([`inspect`]): legacy OpenPGP or non-ML-KEM-1024
//!    envelopes are `SEALED_CLASSICAL`, envelopes not sealed to this key are
//!    `NOT_RECIPIENT` (before any passphrase is asked for);
//! 2. unlock `secret.asc` once ([`crate::secret::unlock`], `BAD_PASSPHRASE`);
//! 3. decapsulate `ML-KEM-1024`, derive KEK via `HKDF-SHA-512`, unwrap CEK with
//!    `AES-256-GCM` + `wrap_cek_aad`, decrypt inner `46hz-signed-record-v4` with
//!    `AES-256-GCM` + full `envelope_aad`, and verify the server `ML-DSA-87`
//!    signature.

use hz_seal::format::{
    AES_GCM_NONCE_BYTES, ALG_CIPHER, ALG_KDF, ALG_KEM, CEK_BYTES, ML_KEM_1024_CT_BYTES, decode_b64,
    decode_b64_exact, derive_wrap_key, envelope_aad, wrap_cek_aad,
};
use hz_seal::{SealedRecipient, SignerKey, parse_sealed_envelope, sealed_recipients};
use ml_kem::{Ciphertext, Decapsulate, MlKem1024};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use serde_json::{Value, json};
use zeroize::{Zeroize, Zeroizing};

use crate::check::{verify_expected, write_out};
use crate::cli::OpenArgs;
use crate::files;
use crate::passphrase;
use crate::report::{Failure, Report, code};
use crate::secret::{self, UnlockedKey};

/// Whether a recipient header is legacy/classical/hybrid (anything other than
/// pure post-quantum v4 `ML-KEM-1024`).
pub fn is_classical(recipient: &SealedRecipient) -> bool {
    !recipient.is_post_quantum()
}

/// Who a sealed value is sealed to, as `encryptedTo` reports it.
pub fn encrypted_to_json(recipients: &[SealedRecipient]) -> Value {
    Value::Array(
        recipients
            .iter()
            .map(|r| {
                json!({
                    "version": r.version,
                    "keyId": r.key_id,
                    "algorithm": r.algorithm,
                    "postQuantum": r.is_post_quantum(),
                })
            })
            .collect(),
    )
}

/// Step 1: reads the envelope header of `sealed` and refuses a value this key
/// cannot open, before any passphrase is asked for.
pub fn inspect(sealed: &str, key_ids: &[String]) -> Result<Vec<SealedRecipient>, Failure> {
    let recipients =
        sealed_recipients(sealed).map_err(|err| Failure::new(code::FORMAT, err.to_string()))?;
    if recipients.is_empty() {
        return Err(Failure::new(
            code::FORMAT,
            "not a sealed value: it names no recipient key",
        ));
    }
    if recipients.iter().any(is_classical) {
        return Err(Failure::new(
            code::SEALED_CLASSICAL,
            "sealed with a legacy classical or hybrid OpenPGP format (before pure post-quantum v4): hz-unseal v4 cannot open it",
        ));
    }
    if !recipients
        .iter()
        .any(|r| key_ids.iter().any(|id| r.is_for(id)))
    {
        let named: Vec<&str> = recipients
            .iter()
            .filter_map(|r| r.key_id.as_deref())
            .collect();
        return Err(Failure::new(
            code::NOT_RECIPIENT,
            format!(
                "not sealed to this key (sealed to key {}, this key's ML-KEM-1024 fingerprint is {}): open it with the key it was sealed to",
                if named.is_empty() {
                    "unknown".to_owned()
                } else {
                    named.join(", ")
                },
                key_ids.join(", ")
            ),
        ));
    }
    Ok(recipients)
}

/// Step 3: decrypts a `46hz-seal-v4` envelope in memory with `unlocked`,
/// returning the wiped `46hz-signed-record-v4` JSON bytes ready for server
/// `ML-DSA-87` signature verification.
pub fn decrypt(sealed: &str, unlocked: &UnlockedKey) -> Result<Zeroizing<Vec<u8>>, Failure> {
    let damaged = |why: String| {
        Failure::new(
            code::FORMAT,
            format!("the sealed value cannot be decrypted with this key (it is damaged): {why}"),
        )
    };
    let env = parse_sealed_envelope(sealed).map_err(|e| damaged(e.to_string()))?;
    if env.kem != ALG_KEM || env.kdf != ALG_KDF || env.cipher != ALG_CIPHER {
        return Err(Failure::new(
            code::SEALED_CLASSICAL,
            format!(
                "unsupported sealed algorithms ({} / {} / {}): expected {ALG_KEM} / {ALG_KDF} / {ALG_CIPHER}",
                env.kem, env.kdf, env.cipher
            ),
        ));
    }
    let recipient = env
        .recipients
        .iter()
        .find(|r| r.key_id.eq_ignore_ascii_case(&unlocked.kem_fpr))
        .ok_or_else(|| {
            Failure::new(
                code::NOT_RECIPIENT,
                "not sealed to this key's ML-KEM-1024 encryption key",
            )
        })?;

    let ct_bytes =
        decode_b64_exact::<ML_KEM_1024_CT_BYTES>(&recipient.kem_ciphertext, "kemCiphertext")
            .map_err(|e| damaged(e.to_string()))?;
    let ct: Ciphertext<MlKem1024> = ct_bytes.into();
    let ss = unlocked.kem_dk.decapsulate(&ct);
    let mut ss_zero = Zeroizing::new([0u8; CEK_BYTES]);
    ss_zero.copy_from_slice(ss.as_slice());

    let kek = derive_wrap_key(&ss_zero[..], &recipient.key_id, &ct_bytes);
    let wrap_nonce = decode_b64_exact::<AES_GCM_NONCE_BYTES>(&recipient.wrap_nonce, "wrapNonce")
        .map_err(|e| damaged(e.to_string()))?;
    let mut wrapped =
        decode_b64(&recipient.wrapped_cek, "wrappedCek").map_err(|e| damaged(e.to_string()))?;
    let wrap_aad = wrap_cek_aad(&recipient.key_id, &ct_bytes);
    let wrap_key = LessSafeKey::new(
        UnboundKey::new(&AES_256_GCM, &kek[..]).map_err(|_| damaged("wrap key init".to_owned()))?,
    );
    let cek_slice = wrap_key
        .open_in_place(
            Nonce::assume_unique_for_key(wrap_nonce),
            Aad::from(&wrap_aad),
            &mut wrapped,
        )
        .map_err(|_| damaged("CEK authentication failed".to_owned()))?;
    if cek_slice.len() != CEK_BYTES {
        return Err(damaged(format!(
            "unexpected CEK length {}",
            cek_slice.len()
        )));
    }
    let mut cek = Zeroizing::new([0u8; CEK_BYTES]);
    cek.copy_from_slice(cek_slice);
    wrapped.zeroize();

    let payload_nonce = decode_b64_exact::<AES_GCM_NONCE_BYTES>(&env.nonce, "nonce")
        .map_err(|e| damaged(e.to_string()))?;
    let mut ciphertext =
        decode_b64(&env.ciphertext, "ciphertext").map_err(|e| damaged(e.to_string()))?;
    let aad = envelope_aad(
        &env.kem,
        &env.kdf,
        &env.cipher,
        &payload_nonce,
        &env.recipients,
    );
    let data_key = LessSafeKey::new(
        UnboundKey::new(&AES_256_GCM, &cek[..]).map_err(|_| damaged("data key init".to_owned()))?,
    );
    let plain = data_key
        .open_in_place(
            Nonce::assume_unique_for_key(payload_nonce),
            Aad::from(&aad),
            &mut ciphertext,
        )
        .map_err(|_| damaged("payload AES-256-GCM authentication failed".to_owned()))?;
    let out = Zeroizing::new(plain.to_vec());
    ciphertext.zeroize();
    Ok(out)
}

/// `open`: one sealed value, opened in memory and verified.
pub fn run_open(args: &OpenArgs) -> Result<Report, Failure> {
    let signer = SignerKey::load(&args.signer)?;
    let sealed = files::read_text(&args.sealed, code::FORMAT)?;
    let loaded = secret::load(&args.secret)?;
    let recipients = inspect(&sealed, &loaded.key_ids).map_err(|failure| {
        Failure {
            message: format!("{}: {}", args.sealed.display(), failure.message),
            ..failure
        }
        .at(&args.sealed)
    })?;
    if let Some(out) = &args.out {
        files::ensure_absent([out.as_path()])?;
    }
    let input = passphrase::input(args.passphrase_stdin)?;
    let pass = passphrase::existing(input, &args.secret.display().to_string())?;
    let unlocked = secret::unlock(&loaded, &pass)?;
    drop(pass);
    let inner = decrypt(&sealed, &unlocked).map_err(|failure| failure.at(&args.sealed))?;
    let verified = verify_expected(
        (&inner).into(),
        &signer,
        &args.expect,
        args.binding.as_deref(),
        args.body.as_deref(),
        &args.sealed,
    )?;
    let mut lines = vec![format!(
        "opened in memory with the key {} (ML-KEM-1024 {})",
        loaded.fingerprint(),
        loaded.encryption_key_id()
    )];
    lines.extend(verified.lines);
    let mut result = verified.result;
    let mut warnings = Vec::new();
    if let Some(out) = &args.out {
        warnings = write_out(out, &verified.json)?;
        lines.push(format!("wrote the verified record to {}", out.display()));
    }
    result.insert(
        "out".into(),
        json!(args.out.as_ref().map(|p| p.display().to_string())),
    );
    result.insert("encryptedTo".into(), encrypted_to_json(&recipients));
    result.insert("keyFingerprint".into(), json!(loaded.fingerprint()));
    Ok(Report::new(lines.join("\n"), Value::Object(result)).with_warnings(warnings))
}
