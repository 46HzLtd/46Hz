//! Checks that need no secret key: `key-check`, `signer-check`, and `check`,
//! which verifies a decrypted inner record (the OpenSSL 3.5+ emergency
//! fallback). The verification of one opened value against the request
//! ([`verify_expected`]) is shared with `open`, which opens in memory.

use std::path::Path;
use std::time::SystemTime;

use hz_seal::{
    Opened, OriginBinding, SealError, SealKeys, SealedCopyBinding, SealedRawBinding, SignerKey,
    verify_unwrapped, verify_unwrapped_copy, verify_unwrapped_raw,
};
use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use crate::cli::{CheckArgs, ExpectKind};
use crate::files;
use crate::report::{Failure, Report, code, rfc3339, signed_text};

/// The keys as `key-check` describes them, with a warning for each one that
/// expires soon.
pub fn describe_keys(keys: &SealKeys, now: SystemTime) -> Report {
    let mut lines = Vec::new();
    let mut warnings = Vec::new();
    let mut list = Vec::new();
    for (index, recipient) in keys.recipients().enumerate() {
        lines.push(format!("key {}: ok", index + 1));
        lines.push(format!("  fingerprint:        {}", recipient.fingerprint));
        lines.push(format!(
            "  encryption key:     {} (ML-KEM-1024)",
            recipient.encryption_fingerprint
        ));
        for user_id in &recipient.user_ids {
            lines.push(format!("  user id:            {user_id}"));
        }
        lines.push(format!(
            "  created:            {}",
            recipient.created_at.format("%Y-%m-%d")
        ));
        lines.push(match recipient.expires_at {
            Some(at) => format!("  expires:            {}", at.format("%Y-%m-%d")),
            None => "  expires:            never".to_owned(),
        });
        let expires_soon = recipient.expires_within(now);
        if expires_soon {
            warnings.push(format!(
                "key {} expires within {} days: make a new key with hz-unseal and switch HZ_SEAL_PUBLIC_KEYS to its public.asc",
                index + 1,
                hz_seal::EXPIRY_WARNING_DAYS
            ));
        }
        list.push(json!({
            "fingerprint": recipient.fingerprint,
            "encryptionSubkey": recipient.encryption_fingerprint,
            "userIds": recipient.user_ids,
            "createdAt": rfc3339(recipient.created_at),
            "expiresAt": recipient.expires_at.map(rfc3339),
            "expiresSoon": expires_soon,
        }));
    }
    Report {
        text: lines.join("\n"),
        warnings,
        json: Value::Array(list),
    }
}

pub fn run_key_check(paths: &[std::path::PathBuf]) -> Result<Report, Failure> {
    let now = SystemTime::now();
    let keys = SealKeys::load(paths, now)?;
    let described = describe_keys(&keys, now);
    Ok(Report {
        text: described.text,
        warnings: described.warnings,
        json: json!({
            "keys": described.json,
            "expiryWarningDays": hz_seal::EXPIRY_WARNING_DAYS,
        }),
    })
}

/// `signer-check`: reads the server's signing public key the way `check`
/// and `open` do, so its fingerprint can be compared with the one on paper.
pub fn run_signer_check(path: &Path) -> Result<Report, Failure> {
    let key = SignerKey::load(path)?;
    Ok(Report::new(
        format!(
            "server signing key: ok\n  fingerprint:        {}",
            key.fingerprint()
        ),
        json!({ "fingerprint": key.fingerprint() }),
    ))
}

/// One opened value that matched the request.
pub struct Verified {
    /// The record exactly as the server signed it (what `--out` writes),
    /// wiped on drop.
    pub json: Zeroizing<Vec<u8>>,
    /// The lines `check` / `open` print (never an opened value).
    pub lines: Vec<String>,
    /// The `result` fields of `--json`.
    pub result: Map<String, Value>,
}

/// Verifies one opened value: the server signature over the record itself,
/// the target named in the request (`--expect`, from the paper rather than
/// the database: a record copied onto another row names its own target), the
/// binding when one is given, and the text with `--body`. `source` names the
/// value in messages.
pub fn verify_expected(
    opened: Opened<'_>,
    signer: &SignerKey,
    expect: &(ExpectKind, String),
    binding: Option<&Path>,
    body: Option<&Path>,
    source: &Path,
) -> Result<Verified, Failure> {
    let unverified = |err: SealError| {
        Failure::of(
            &err,
            format!("{}: {err}; do not hand this record over", source.display()),
        )
        .at(source)
    };
    let read_binding = |path: &Path| -> Result<Vec<u8>, Failure> {
        let bytes = files::read(path)?;
        Ok(bytes
            .strip_prefix(b"\xEF\xBB\xBF")
            .map(<[u8]>::to_vec)
            .unwrap_or(bytes))
    };
    let not_binding = |path: &Path, what: &str, err: String| {
        Failure::new(code::FORMAT, format!("{}: {what}: {err}", path.display())).at(path)
    };
    let mismatch = |message: String, at: &Path| Failure::new(code::MISMATCH, message).at(at);
    let body_sha256 =
        |path: &Path| -> Result<String, Failure> { Ok(files::sha256_hex(&files::read(path)?)) };

    let (kind, target) = expect;
    match kind {
        ExpectKind::Copy => {
            let verified = verify_unwrapped_copy(opened, signer).map_err(unverified)?;
            let copy = &verified.copy;
            if copy.binding.letter_id != *target {
                return Err(mismatch(
                    format!(
                        "MISMATCH: the copy was sealed for letter {}, not for copy {target} named in the request; do not hand it over",
                        copy.binding.letter_id,
                    ),
                    source,
                ));
            }
            if let Some(path) = binding {
                let expected: SealedCopyBinding = serde_json::from_slice(&read_binding(path)?)
                    .map_err(|e| e.to_string())
                    .and_then(|b: SealedCopyBinding| {
                        b.validate().map(|()| b).map_err(|e| e.to_string())
                    })
                    .map_err(|err| not_binding(path, "not a copy binding", err))?;
                let differ = copy.binding.differences(&expected);
                if !differ.is_empty() {
                    return Err(mismatch(
                        format!(
                            "MISMATCH in {}: this sealed copy does not belong to that binding; do not hand it over",
                            differ.join(", ")
                        ),
                        path,
                    ));
                }
            }
            if let Some(path) = body
                && body_sha256(path)? != copy.binding.content_sha256
            {
                return Err(mismatch(
                    format!(
                        "MISMATCH: {} is not the raw letter text this copy was sealed for (contentSha256 differs); do not hand it over",
                        path.display()
                    ),
                    path,
                ));
            }
            let mut lines = vec![
                format!(
                    "match: the sealed copy was sealed for letter {} (item {}, troubling since {})",
                    copy.binding.letter_id, copy.binding.item_id, copy.binding.troubling_since,
                ),
                format!("format {}", copy.format),
                format!(
                    "signed by the server key {} at {}",
                    verified.signer_fingerprint,
                    signed_text(verified.signed_at),
                ),
            ];
            if binding.is_some() {
                lines.push("the binding matches".to_owned());
            }
            if body.is_some() {
                lines.push("the text matches the copy's contentSha256".to_owned());
            }
            let mut result = Map::new();
            result.insert("kind".into(), json!("copy"));
            result.insert(
                "target".into(),
                json!({ "kind": "copy", "id": copy.binding.letter_id }),
            );
            result.insert("recordId".into(), json!(copy.binding.item_id));
            result.insert("boundAt".into(), json!(copy.binding.troubling_since));
            result.insert("format".into(), json!(copy.format));
            result.insert(
                "signerFingerprint".into(),
                json!(verified.signer_fingerprint),
            );
            result.insert("signedAt".into(), json!(verified.signed_at.map(rfc3339)));
            result.insert("bindingChecked".into(), json!(binding.is_some()));
            result.insert("textChecked".into(), json!(body.is_some()));
            Ok(Verified {
                json: verified.json,
                lines,
                result,
            })
        }
        ExpectKind::Raw(expected_kind) => {
            let verified = verify_unwrapped_raw(opened, signer).map_err(unverified)?;
            let raw = &verified.raw;
            if raw.binding.kind != *expected_kind || raw.binding.target_id != *target {
                return Err(mismatch(
                    format!(
                        "MISMATCH: the raw text was sealed for {} {}, not for {} {target} named in the request; do not hand it over",
                        raw.binding.kind.as_str(),
                        raw.binding.target_id,
                        expected_kind.as_str(),
                    ),
                    source,
                ));
            }
            if let Some(path) = binding {
                let expected: SealedRawBinding = serde_json::from_slice(&read_binding(path)?)
                    .map_err(|e| e.to_string())
                    .and_then(|b: SealedRawBinding| {
                        b.validate().map(|()| b).map_err(|e| e.to_string())
                    })
                    .map_err(|err| not_binding(path, "not a raw binding", err))?;
                let differ = raw.binding.differences(&expected);
                if !differ.is_empty() {
                    return Err(mismatch(
                        format!(
                            "MISMATCH in {}: this sealed raw text does not belong to that binding; do not hand it over",
                            differ.join(", ")
                        ),
                        path,
                    ));
                }
            }
            if let Some(path) = body
                && body_sha256(path)? != raw.binding.content_sha256
            {
                return Err(mismatch(
                    format!(
                        "MISMATCH: {} is not the original text this record was sealed for (contentSha256 differs); do not hand it over",
                        path.display()
                    ),
                    path,
                ));
            }
            let mut lines = vec![
                format!(
                    "match: the sealed raw text was sealed for {} {} (sealed {})",
                    raw.binding.kind.as_str(),
                    raw.binding.target_id,
                    raw.binding.sealed_at,
                ),
                format!("format {}", raw.format),
                format!(
                    "signed by the server key {} at {}",
                    verified.signer_fingerprint,
                    signed_text(verified.signed_at),
                ),
            ];
            if binding.is_some() {
                lines.push("the binding matches".to_owned());
            }
            if body.is_some() {
                lines.push("the text matches the record's contentSha256".to_owned());
            }
            let mut result = Map::new();
            result.insert("kind".into(), json!("raw"));
            result.insert(
                "target".into(),
                json!({
                    "kind": raw.binding.kind.as_str(),
                    "id": raw.binding.target_id,
                }),
            );
            result.insert("recordId".into(), json!(raw.binding.target_id));
            result.insert("boundAt".into(), json!(raw.binding.sealed_at));
            result.insert("format".into(), json!(raw.format));
            result.insert(
                "signerFingerprint".into(),
                json!(verified.signer_fingerprint),
            );
            result.insert("signedAt".into(), json!(verified.signed_at.map(rfc3339)));
            result.insert("bindingChecked".into(), json!(binding.is_some()));
            result.insert("textChecked".into(), json!(body.is_some()));
            Ok(Verified {
                json: verified.json,
                lines,
                result,
            })
        }
        ExpectKind::Origin(expected_kind) => {
            let verified = verify_unwrapped(opened, signer).map_err(unverified)?;
            let record = &verified.record;
            if record.binding.kind != *expected_kind || record.binding.target_id != *target {
                return Err(mismatch(
                    format!(
                        "MISMATCH: the record was sealed for {} {}, not for {} {target} named in the request; do not hand it over",
                        record.binding.kind.as_str(),
                        record.binding.target_id,
                        expected_kind.as_str(),
                    ),
                    source,
                ));
            }
            if let Some(path) = binding {
                let expected: OriginBinding = serde_json::from_slice(&read_binding(path)?)
                    .map_err(|e| e.to_string())
                    .and_then(|b: OriginBinding| {
                        b.validate().map(|()| b).map_err(|e| e.to_string())
                    })
                    .map_err(|err| not_binding(path, "not a binding", err))?;
                let differ = record.binding.differences(&expected);
                if !differ.is_empty() {
                    return Err(mismatch(
                        format!(
                            "MISMATCH in {}: this sealed record does not belong to that binding; do not hand it over",
                            differ.join(", ")
                        ),
                        path,
                    ));
                }
            }
            if let Some(path) = body
                && body_sha256(path)? != record.binding.body_sha256
            {
                return Err(mismatch(
                    format!(
                        "MISMATCH: {} is not the text this record was sealed for (bodySha256 differs); do not hand it over",
                        path.display()
                    ),
                    path,
                ));
            }
            let mut lines = vec![
                format!(
                    "match: the record was sealed for {} {} (record {}, collected {})",
                    record.binding.kind.as_str(),
                    record.binding.target_id,
                    record.binding.record_id,
                    record.binding.collected_at,
                ),
                format!("format {}", record.format),
                format!(
                    "signed by the server key {} at {}",
                    verified.signer_fingerprint,
                    signed_text(verified.signed_at),
                ),
            ];
            if binding.is_some() {
                lines.push("the binding matches".to_owned());
            }
            if body.is_some() {
                lines.push("the text matches the record's bodySha256".to_owned());
            }
            let mut result = Map::new();
            result.insert("kind".into(), json!("origin"));
            result.insert(
                "target".into(),
                json!({
                    "kind": record.binding.kind.as_str(),
                    "id": record.binding.target_id,
                }),
            );
            result.insert("recordId".into(), json!(record.binding.record_id));
            result.insert("boundAt".into(), json!(record.binding.collected_at));
            result.insert("format".into(), json!(record.format));
            result.insert(
                "signerFingerprint".into(),
                json!(verified.signer_fingerprint),
            );
            result.insert("signedAt".into(), json!(verified.signed_at.map(rfc3339)));
            result.insert("bindingChecked".into(), json!(binding.is_some()));
            result.insert("textChecked".into(), json!(body.is_some()));
            Ok(Verified {
                json: verified.json,
                lines,
                result,
            })
        }
    }
}

/// Writes a verified record to `--out` (new, private, never overwriting).
pub fn write_out(out: &Path, json: &[u8]) -> Result<Vec<String>, Failure> {
    match files::write_private(out, json) {
        Ok(warning) => Ok(warning.into_iter().collect()),
        Err(err) => Err(files::write_failure(out, &err)),
    }
}

/// `check`: verifies a decrypted `46hz-signed-record-v4` JSON file (OpenSSL 3.5+ fallback).
pub fn run_check(args: &CheckArgs) -> Result<Report, Failure> {
    let signer = SignerKey::load(&args.signer)?;
    let inner = files::read(&args.inner)?;
    if let Some(out) = &args.out {
        files::ensure_absent([out.as_path()])?;
    }
    let verified = verify_expected(
        Opened::Bytes(&inner),
        &signer,
        &args.expect,
        Some(&args.binding),
        args.body.as_deref(),
        &args.inner,
    )?;
    let mut lines = verified.lines;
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
    Ok(Report::new(lines.join("\n"), Value::Object(result)).with_warnings(warnings))
}
