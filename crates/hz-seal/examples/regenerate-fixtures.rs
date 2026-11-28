//! Regenerates the pure post-quantum v4 PUBLIC key fixtures of
//! `crates/hz-seal/tests`:
//!
//! ```text
//! cargo run -p hz-seal --example regenerate-fixtures
//! ```
//!
//! Every key is generated in memory without a passphrase (`SLH-DSA-SHAKE-256s`
//! root + `ML-KEM-1024` encryption key), its binding signature is created with
//! the timestamps below, and only the PUBLIC half is written next to the tests.
//! Secret halves are dropped when the program exits.
//!
//! Files written into `tests/fixtures` (overwritten):
//!
//! - `good.asc` / `good.fpr`: pure PQC v4 key made `2026-01-01T00:00:00Z`, no expiry.
//! - `second-good.asc` / `second-good.fpr`: second valid pure PQC v4 key.
//! - `expired-primary.asc`: pure PQC v4 key made `2020-01-01T00:00:00Z`,
//!   expired `2020-01-02T00:00:00Z`.
//! - `bad-binding.asc`: pure PQC v4 key whose SLH-DSA binding signature was tampered.
//! - `revocation-block.asc`: active `46HZ SEAL REVOCATION V4` block.
//! - `classical-pgp.asc`: legacy OpenPGP block that must be refused as `ClassicalKey`.

use std::path::{Path, PathBuf};

use hz_seal::format::{
    ALG_KEM, ALG_ROOT, ARMOR_PUBLIC_KEY, ARMOR_REVOCATION, PUBLIC_KEY_FORMAT, PublicKeyDoc,
    REVOCATION_FORMAT, RevocationDoc, encode_armor, encode_b64, kem_fingerprint,
    key_binding_statement, key_revocation_statement, root_fingerprint,
};
use ml_kem::{Kem, MlKem1024};
use pkcs8::EncodePublicKey;
use rand_core::UnwrapErr;
use slh_dsa::signature::{Keypair, Signer};
use slh_dsa::{Shake256s, SigningKey as SlhSigningKey};

struct BuiltKey {
    public_doc: PublicKeyDoc,
    public_armored: String,
    revocation_armored: String,
    root_fpr: String,
    kem_fpr: String,
}

fn build_key(user_id: &str, created_at: &str, expires_at: Option<&str>) -> BuiltKey {
    let mut rng = UnwrapErr(getrandom::SysRng);
    let root_sk = SlhSigningKey::<Shake256s>::new(&mut rng);
    let root_vk = root_sk.verifying_key();
    let root_pem = root_vk.to_public_key_pem(pkcs8::LineEnding::LF).unwrap();
    let root_der = root_vk.to_public_key_der().unwrap();
    let root_fpr = root_fingerprint(root_der.as_bytes());

    let (_dk, ek) = MlKem1024::generate_keypair_from_rng(&mut rng);
    let kem_pem = ek.to_public_key_pem(pkcs8::LineEnding::LF).unwrap();
    let kem_der = ek.to_public_key_der().unwrap();
    let kem_fpr = kem_fingerprint(kem_der.as_bytes());

    let statement = key_binding_statement(user_id, created_at, expires_at, &root_fpr, &kem_fpr);
    let sig = root_sk.sign(statement.as_bytes());
    let public_doc = PublicKeyDoc {
        format: PUBLIC_KEY_FORMAT.to_owned(),
        user_id: user_id.to_owned(),
        created_at: created_at.to_owned(),
        expires_at: expires_at.map(str::to_owned),
        root_algorithm: ALG_ROOT.to_owned(),
        root_public_key_pem: root_pem,
        encryption_algorithm: ALG_KEM.to_owned(),
        encryption_public_key_pem: kem_pem,
        binding_signature: encode_b64(&sig.to_bytes()),
    };
    let public_armored = encode_armor(ARMOR_PUBLIC_KEY, &serde_json::to_vec(&public_doc).unwrap());

    let rev_reason = "test revocation";
    let rev_stmt = key_revocation_statement(&root_fpr, &kem_fpr, user_id, created_at, rev_reason);
    let rev_sig = root_sk.sign(rev_stmt.as_bytes());
    let rev_doc = RevocationDoc {
        format: REVOCATION_FORMAT.to_owned(),
        root_fingerprint: root_fpr.clone(),
        encryption_fingerprint: kem_fpr.clone(),
        user_id: user_id.to_owned(),
        created_at: created_at.to_owned(),
        reason: rev_reason.to_owned(),
        signature: encode_b64(&rev_sig.to_bytes()),
    };
    let revocation_armored = encode_armor(ARMOR_REVOCATION, &serde_json::to_vec(&rev_doc).unwrap());

    BuiltKey {
        public_doc,
        public_armored,
        revocation_armored,
        root_fpr,
        kem_fpr,
    }
}

fn write_text(dir: &Path, name: &str, text: &str) {
    let text = text.replace("\r\n", "\n");
    std::fs::write(dir.join(name), text).unwrap();
    println!("wrote {name}");
}

fn write_fpr(dir: &Path, name: &str, built: &BuiltKey) {
    write_text(
        dir,
        name,
        &format!("primary {}\nencryption {}\n", built.root_fpr, built.kem_fpr),
    );
}

fn main() {
    let dir: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures");

    let good = build_key("46Hz seal test key (good)", "2026-01-01T00:00:00Z", None);
    write_text(&dir, "good.asc", &good.public_armored);
    write_fpr(&dir, "good.fpr", &good);

    let second = build_key(
        "46Hz seal test key (second good)",
        "2026-01-02T00:00:00Z",
        None,
    );
    write_text(&dir, "second-good.asc", &second.public_armored);
    write_fpr(&dir, "second-good.fpr", &second);

    let expired = build_key(
        "46Hz seal test key (expired)",
        "2020-01-01T00:00:00Z",
        Some("2020-01-02T00:00:00Z"),
    );
    write_text(&dir, "expired-primary.asc", &expired.public_armored);

    let mut bad_binding = good.public_doc.clone();
    bad_binding.user_id = "46Hz seal test key (tampered)".to_owned();
    write_text(
        &dir,
        "bad-binding.asc",
        &encode_armor(ARMOR_PUBLIC_KEY, &serde_json::to_vec(&bad_binding).unwrap()),
    );

    write_text(&dir, "revocation-block.asc", &good.revocation_armored);

    // A synthetic legacy OpenPGP public key header: refused as ClassicalKey.
    write_text(
        &dir,
        "classical-pgp.asc",
        "-----BEGIN PGP PUBLIC KEY BLOCK-----\n\n\
         mDMEAAAAAAAAAAAAAAAAAAAAABYJKwYBBAHaRw8BAQdA\n\
         =AAAA\n\
         -----END PGP PUBLIC KEY BLOCK-----\n",
    );

    println!("v4 fixtures written to {}", dir.display());
}
