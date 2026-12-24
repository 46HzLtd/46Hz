//! Checking a bundle the server exported on an authority's paper
//! (`46hz-bundle-v1`, plan P9), offline, on the key PC.
//!
//! The bundle holds a clear manifest the server signed (FIPS 204 `ML-DSA-87`)
//! and one sealed value per item (an origin record `46hz-origin-v4`, a text
//! `46hz-text-v3` or a sealed copy `46hz-copy-v3`). `hz-unseal open --bundle`
//! opens every item in memory with the representative's key; nothing here
//! decrypts. (Only as the OpenSSL 3.5+ fallback are items opened externally and
//! the decrypted `*.inner.json` files checked here.) What this module does:
//!
//! 1. [`check_bundle`]: the manifest's detached signature verifies with the
//!    server's public key, and the bundle carries exactly the sealed values
//!    the manifest lists (by SHA-256).
//! 2. [`check_bundle_item`]: an opened item carries the server's signature
//!    and is the record the manifest names (record id, target, time, text
//!    hash). A record moved onto another row, or sealed by someone else,
//!    fails here.
//! 3. [`disclosure_documents`]: the provision document (per-item and overall
//!    hashes, times in UTC and Korea Standard Time), the draft of the request
//!    under Art. 18(5) of the Personal Information Protection Act, and the
//!    completion receipt. Their text comes from `shared/locales`
//!    (`disclosureDoc.*`, embedded by `hz-core`).

use chrono::{DateTime, Utc};
use hz_core::compliance::{
    BundleItemEntry, BundleManifest, DisclosureBundle, bundle_sha256, kst_text, utc_text,
};
use hz_core::i18n::translate;
use hz_core::{DisclosureItemKind, OriginTargetType};

use crate::SealError;
use crate::copy::SealedCopyBinding;
use crate::origin::{OriginBinding, OriginKind};
use crate::signer::{
    Opened, SignerKey, verify_unwrapped, verify_unwrapped_copy, verify_unwrapped_raw,
    verify_unwrapped_text,
};
use crate::text::SealedTextBinding;
use zeroize::Zeroizing;

/// A bundle whose manifest signature verified and whose sealed values are
/// the ones the manifest lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedBundle {
    pub bundle: DisclosureBundle,
    pub manifest: BundleManifest,
    /// SHA-256 of the bundle file: what the register entry records.
    pub bundle_sha256: String,
    pub signer_fingerprint: String,
    pub signed_at: Option<DateTime<Utc>>,
}

/// An opened `46hz-raw-v1` attachment verified alongside a bundle item
/// (`46hz-bundle-v2`: submission-time raw text or confirm-time edited text).
/// `Debug` never shows the record.
#[derive(Clone, PartialEq, Eq)]
pub struct CheckedRawAttachment {
    /// The `46hz-raw-v1` JSON exactly as the server signed it (padded). Wiped on drop.
    pub json: Zeroizing<Vec<u8>>,
    /// SHA-256 of `json`, lowercase hex.
    pub opened_sha256: String,
    pub signed_at: Option<DateTime<Utc>>,
}

impl std::fmt::Debug for CheckedRawAttachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CheckedRawAttachment")
            .field(
                "json",
                &format_args!("<{} bytes redacted>", self.json.len()),
            )
            .field("opened_sha256", &self.opened_sha256)
            .field("signed_at", &self.signed_at)
            .finish()
    }
}

/// One item of a bundle, opened and verified against the manifest. `Debug`
/// never shows the record.
#[derive(Clone, PartialEq, Eq)]
pub struct CheckedItem {
    pub item_id: String,
    /// The record exactly as the server signed it (padded JSON): what
    /// `--out` writes. Wiped on drop.
    pub json: Zeroizing<Vec<u8>>,
    /// SHA-256 of `json`, lowercase hex: the per-item hash of the provision
    /// document.
    pub opened_sha256: String,
    pub signed_at: Option<DateTime<Utc>>,
    /// `46hz-bundle-v2`: verified submission-time `46hz-raw-v1` original text.
    pub raw: Option<CheckedRawAttachment>,
    /// `46hz-bundle-v2`: verified confirm-time `46hz-raw-v1` edited text.
    pub edit: Option<CheckedRawAttachment>,
}

impl std::fmt::Debug for CheckedItem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CheckedItem")
            .field("item_id", &self.item_id)
            .field(
                "json",
                &format_args!("<{} bytes redacted>", self.json.len()),
            )
            .field("opened_sha256", &self.opened_sha256)
            .field("signed_at", &self.signed_at)
            .field("raw", &self.raw)
            .field("edit", &self.edit)
            .finish()
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(ring::digest::digest(&ring::digest::SHA256, bytes).as_ref())
}

/// Checks a bundle file against the server's signing key. An unsigned
/// bundle (made by a development server without a signing key) is refused.
pub fn check_bundle(bytes: &[u8], signer: &SignerKey) -> Result<CheckedBundle, SealError> {
    let bundle = DisclosureBundle::from_bytes(bytes).map_err(|e| SealError::Format(e.0))?;
    let manifest = bundle.check().map_err(|e| SealError::Format(e.0))?;
    let Some(signature) = bundle.manifest_signature.as_deref() else {
        return Err(SealError::Signature(
            "the bundle's manifest carries no signature: the server did not sign it; do not hand it over"
                .to_owned(),
        ));
    };
    let signed_at = signer.verify_detached(bundle.manifest.as_bytes(), signature)?;
    if let Some(named) = &manifest.signer
        && !named.eq_ignore_ascii_case(signer.fingerprint())
    {
        return Err(SealError::Signature(format!(
            "the manifest names the signing key {named}, not {}",
            signer.fingerprint()
        )));
    }
    // Item ids become file names (sealed_file_name, opened_file_name and the
    // verified records): only the characters of the server's own ids, so no
    // id can name a path, even in a bundle the server key signed.
    if let Some(entry) = manifest
        .items
        .iter()
        .find(|entry| !is_file_name_part(&entry.item_id))
    {
        return Err(SealError::Format(format!(
            "item id {:?} is not a plain id (letters, digits, - and _ only); do not open this bundle",
            entry.item_id
        )));
    }
    Ok(CheckedBundle {
        bundle_sha256: bundle_sha256(bytes),
        bundle,
        manifest,
        signer_fingerprint: signer.fingerprint().to_owned(),
        signed_at,
    })
}

fn origin_kind(target_type: OriginTargetType) -> OriginKind {
    match target_type {
        OriginTargetType::Letter => OriginKind::Letter,
        OriginTargetType::Reply => OriginKind::Reply,
        OriginTargetType::Comment => OriginKind::Comment,
    }
}

fn mismatch(entry: &BundleItemEntry, fields: &[&str]) -> SealError {
    SealError::Mismatch(format!(
        "item {} differs from the signed manifest in {}",
        entry.item_id,
        fields.join(", ")
    ))
}

/// Checks one opened item ([`Opened`]: a message hz-unseal decrypted in
/// memory, or what `gpg --allow-9980 --decrypt --unwrap` wrote) against its
/// manifest entry: the server's signature over the record itself, and every
/// bound value (record id, target, time, text hash).
pub fn check_bundle_item<'a>(
    entry: &BundleItemEntry,
    opened: impl Into<Opened<'a>>,
    signer: &SignerKey,
) -> Result<CheckedItem, SealError> {
    let opened = opened.into();
    let (json, signed_at) = match entry.kind {
        DisclosureItemKind::Origin => {
            let verified = verify_unwrapped(opened, signer)?;
            let expected = OriginBinding {
                record_id: entry.record_id.clone(),
                kind: origin_kind(entry.target_type),
                target_id: entry.target_id.clone(),
                collected_at: entry.bound_at.clone(),
                body_sha256: entry.content_sha256.clone(),
            };
            let differ = verified.record.binding.differences(&expected);
            if !differ.is_empty() {
                return Err(mismatch(entry, &differ));
            }
            (verified.json, verified.signed_at)
        }
        DisclosureItemKind::Text => {
            let verified = verify_unwrapped_text(opened, signer)?;
            let expected = SealedTextBinding {
                item_id: entry.record_id.clone(),
                kind: origin_kind(entry.target_type),
                target_id: entry.target_id.clone(),
                sealed_at: entry.bound_at.clone(),
                content_sha256: entry.content_sha256.clone(),
            };
            let differ = verified.text.binding.differences(&expected);
            if !differ.is_empty() {
                return Err(mismatch(entry, &differ));
            }
            (verified.json, verified.signed_at)
        }
        DisclosureItemKind::SealedCopy => {
            let verified = verify_unwrapped_copy(opened, signer)?;
            let expected = SealedCopyBinding {
                item_id: entry.record_id.clone(),
                letter_id: entry.target_id.clone(),
                troubling_since: entry.bound_at.clone(),
                troubling_reason: entry.reason.clone().unwrap_or_default(),
                content_sha256: entry.content_sha256.clone(),
            };
            let differ = verified.copy.binding.differences(&expected);
            if !differ.is_empty() {
                return Err(mismatch(entry, &differ));
            }
            (verified.json, verified.signed_at)
        }
    };
    Ok(CheckedItem {
        item_id: entry.item_id.clone(),
        opened_sha256: sha256_hex(&json),
        json,
        signed_at,
        raw: None,
        edit: None,
    })
}

/// Checks an opened `46hz-raw-v1` attachment (`rawSealed` or `editSealed` on a
/// `46hz-bundle-v2` item) against the manifest entry's target and server key.
pub fn check_bundle_item_raw<'a>(
    entry: &BundleItemEntry,
    opened: impl Into<Opened<'a>>,
    signer: &SignerKey,
) -> Result<CheckedRawAttachment, SealError> {
    let verified = verify_unwrapped_raw(opened.into(), signer)?;
    let mut differ = Vec::new();
    if verified.raw.binding.kind != origin_kind(entry.target_type) {
        differ.push("kind");
    }
    if verified.raw.binding.target_id != entry.target_id {
        differ.push("targetId");
    }
    if !differ.is_empty() {
        return Err(mismatch(entry, &differ));
    }
    Ok(CheckedRawAttachment {
        opened_sha256: sha256_hex(&verified.json),
        json: verified.json,
        signed_at: verified.signed_at,
    })
}

/// Whether an item id can be part of a file name: 1 to 64 ASCII letters,
/// digits, `-` and `_` (what the server's ids are made of), so it never holds
/// a separator, a drive, `..` or a name Windows reserves for a device.
fn is_file_name_part(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// File name of an item's sealed value as `hz-unseal bundle-unpack` writes
/// it (the OpenSSL 3.5+ fallback): its position in the bundle (from 1) and its id.
pub fn sealed_file_name(position: usize, item_id: &str) -> String {
    format!("{position:03}-{item_id}.sealed.asc")
}

/// File name the OpenSSL 3.5+ fallback writes the decrypted signed inner
/// record (`46hz-signed-record-v4` JSON) to, next to the sealed one.
pub fn opened_file_name(position: usize, item_id: &str) -> String {
    format!("{position:03}-{item_id}.inner.json")
}

/// File name of an item's `46hz-raw-v1` submission-time raw seal as
/// `hz-unseal bundle-unpack` writes it (`46hz-bundle-v2`).
pub fn raw_sealed_file_name(position: usize, item_id: &str) -> String {
    format!("{position:03}-{item_id}.raw.sealed.asc")
}

/// File name the OpenSSL 3.5+ fallback writes the decrypted signed inner
/// `46hz-raw-v1` record to (`46hz-bundle-v2`).
pub fn raw_opened_file_name(position: usize, item_id: &str) -> String {
    format!("{position:03}-{item_id}.raw.inner.json")
}

/// File name of an item's confirm-time `edit_sealed` `46hz-raw-v1` seal as
/// `hz-unseal bundle-unpack` writes it (`46hz-bundle-v2`).
pub fn edit_sealed_file_name(position: usize, item_id: &str) -> String {
    format!("{position:03}-{item_id}.edit.sealed.asc")
}

/// File name the OpenSSL 3.5+ fallback writes the decrypted signed inner
/// confirm-time `edit_sealed` `46hz-raw-v1` record to (`46hz-bundle-v2`).
pub fn edit_opened_file_name(position: usize, item_id: &str) -> String {
    format!("{position:03}-{item_id}.edit.inner.json")
}

/// The documents that go with a provision, as plain text: three for an
/// authority, and one for a person who asked for their own records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisclosureDocuments {
    /// What was provided: the request, every item with its hashes, the
    /// overall hash and the times in UTC and Korea Standard Time. For a
    /// person it is written as the answer to them.
    pub provision: String,
    /// Draft of the written request to the receiving agency under Art. 18(5)
    /// of the Personal Information Protection Act (use only for the stated
    /// purpose, keep safe, destroy after). `None` when no agency received it.
    pub request: Option<String>,
    /// The completion receipt the agency signs; its scan is filed and its
    /// SHA-256 goes into the register. `None` when no agency received it.
    pub receipt: Option<String>,
}

fn time_pair(value: &str) -> (String, String) {
    match DateTime::parse_from_rfc3339(value) {
        Ok(at) => {
            let at = at.with_timezone(&Utc);
            (utc_text(at), kst_text(at))
        }
        Err(_) => (value.to_owned(), value.to_owned()),
    }
}

/// Writes the documents for a checked bundle whose every item was opened
/// and verified (`items`, in manifest order). `locale` is one of the
/// supported locales (Korean by default: the documents go to Korean
/// agencies); `now` is when the check was made.
pub fn disclosure_documents(
    checked: &CheckedBundle,
    items: &[CheckedItem],
    locale: &str,
    now: DateTime<Utc>,
) -> DisclosureDocuments {
    let manifest = &checked.manifest;
    let to_person = manifest.ground.is_subject_request();
    let t = |key: &str, values: &[(&str, &str)]| translate(locale, key, values);
    let ground = t(
        &format!("disclosureDoc.ground.{}", manifest.ground.as_str()),
        &[],
    );
    let count = manifest.items.len().to_string();
    let head = [
        t(
            "disclosureDoc.agencyLine",
            &[("agency", manifest.agency.as_str())],
        ),
        t(
            "disclosureDoc.documentLine",
            &[("documentNumber", manifest.document_number.as_str())],
        ),
        t("disclosureDoc.groundLine", &[("ground", ground.as_str())]),
    ];

    // The overall hash covers every opened record in manifest order.
    let mut joined = String::new();
    for item in items {
        joined.push_str(&item.item_id);
        joined.push(':');
        joined.push_str(&item.opened_sha256);
        joined.push('\n');
        if let Some(raw) = &item.raw {
            joined.push_str(&item.item_id);
            joined.push_str(":raw:");
            joined.push_str(&raw.opened_sha256);
            joined.push('\n');
        }
        if let Some(edit) = &item.edit {
            joined.push_str(&item.item_id);
            joined.push_str(":edit:");
            joined.push_str(&edit.opened_sha256);
            joined.push('\n');
        }
    }
    let total = sha256_hex(joined.as_bytes());

    let mut provision = Vec::new();
    if to_person {
        provision.push(t("disclosureDoc.answerTitle", &[]));
        provision.push(String::new());
        provision.push(t("disclosureDoc.answerBody", &[]));
        provision.push(String::new());
        provision.push(head[1].clone());
    } else {
        provision.push(t("disclosureDoc.provisionTitle", &[]));
        provision.push(String::new());
        provision.extend(head.iter().cloned());
    }
    if let (Some(from), Some(to)) = (&manifest.period_from, &manifest.period_to) {
        let (from_utc, from_kst) = time_pair(from);
        let (to_utc, to_kst) = time_pair(to);
        provision.push(t(
            "disclosureDoc.periodLine",
            &[
                ("fromUtc", from_utc.as_str()),
                ("fromKst", from_kst.as_str()),
                ("toUtc", to_utc.as_str()),
                ("toKst", to_kst.as_str()),
            ],
        ));
    }
    let (made_utc, made_kst) = time_pair(&manifest.created_at);
    provision.push(t(
        "disclosureDoc.madeAtLine",
        &[("utc", made_utc.as_str()), ("kst", made_kst.as_str())],
    ));
    provision.push(t(
        "disclosureDoc.checkedAtLine",
        &[
            ("utc", utc_text(now).as_str()),
            ("kst", kst_text(now).as_str()),
        ],
    ));
    provision.push(t(
        "disclosureDoc.bundleHashLine",
        &[("sha256", checked.bundle_sha256.as_str())],
    ));
    let signed_at = checked
        .signed_at
        .map_or_else(|| t("disclosureDoc.unknownTime", &[]), utc_text);
    provision.push(t(
        "disclosureDoc.signerLine",
        &[
            ("fingerprint", checked.signer_fingerprint.as_str()),
            ("signedAt", signed_at.as_str()),
        ],
    ));
    provision.push(String::new());
    provision.push(t("disclosureDoc.itemsTitle", &[("count", count.as_str())]));
    for (index, entry) in manifest.items.iter().enumerate() {
        let number = (index + 1).to_string();
        let kind = t(&format!("disclosureDoc.kind.{}", entry.kind.as_str()), &[]);
        let target = t(
            &format!("disclosureDoc.target.{}", entry.target_type.as_str()),
            &[],
        );
        let (utc, kst) = time_pair(&entry.bound_at);
        provision.push(t(
            "disclosureDoc.itemLine",
            &[
                ("number", number.as_str()),
                ("kind", kind.as_str()),
                ("target", target.as_str()),
                ("targetId", entry.target_id.as_str()),
                ("recordId", entry.record_id.as_str()),
                ("utc", utc.as_str()),
                ("kst", kst.as_str()),
            ],
        ));
        let checked_item = items.iter().find(|item| item.item_id == entry.item_id);
        let opened = checked_item.map_or("-", |item| item.opened_sha256.as_str());
        provision.push(t(
            "disclosureDoc.itemHashLine",
            &[
                ("sealedSha256", entry.sealed_sha256.as_str()),
                ("openedSha256", opened),
            ],
        ));
        if let Some(raw_sealed_hash) = entry.raw_sealed_sha256.as_deref() {
            let raw_opened = checked_item
                .and_then(|item| item.raw.as_ref())
                .map_or("-", |raw| raw.opened_sha256.as_str());
            provision.push(t(
                "disclosureDoc.itemHashLine",
                &[
                    ("sealedSha256", raw_sealed_hash),
                    ("openedSha256", raw_opened),
                ],
            ));
        }
        // The edited original of a deleted letter is inside its copy, which
        // the manifest names as a whole: it has an opened hash alone.
        let edit = checked_item.and_then(|item| item.edit.as_ref());
        if entry.edit_sealed_sha256.is_some() || edit.is_some() {
            let sealed = entry.edit_sealed_sha256.as_deref().unwrap_or("-");
            let opened = edit.map_or("-", |edit| edit.opened_sha256.as_str());
            provision.push(t(
                "disclosureDoc.itemHashLine",
                &[("sealedSha256", sealed), ("openedSha256", opened)],
            ));
        }
    }
    provision.push(String::new());
    provision.push(t(
        "disclosureDoc.totalHashLine",
        &[("sha256", total.as_str())],
    ));
    provision.push(String::new());
    provision.push(t("disclosureDoc.selfReportedNote", &[]));
    provision.push(String::new());
    provision.push(t("disclosureDoc.providerSignLines", &[]));

    let text = |lines: Vec<String>| {
        let mut text = lines.join("\n");
        text.push('\n');
        text
    };
    if to_person {
        return DisclosureDocuments {
            provision: text(provision),
            request: None,
            receipt: None,
        };
    }

    let mut request = vec![t("disclosureDoc.requestTitle", &[]), String::new()];
    request.push(t(
        "disclosureDoc.requestTo",
        &[("agency", manifest.agency.as_str())],
    ));
    request.push(head[1].clone());
    request.push(String::new());
    request.push(t(
        "disclosureDoc.requestBody",
        &[("documentNumber", manifest.document_number.as_str())],
    ));
    request.push(String::new());
    request.push(t("disclosureDoc.providerSignLines", &[]));
    request.push(String::new());
    request.push(t("disclosureDoc.draftNote", &[]));

    let mut receipt = vec![t("disclosureDoc.receiptTitle", &[]), String::new()];
    receipt.extend(head.iter().cloned());
    receipt.push(String::new());
    receipt.push(t(
        "disclosureDoc.receiptBody",
        &[
            ("count", count.as_str()),
            ("sha256", checked.bundle_sha256.as_str()),
        ],
    ));
    receipt.push(String::new());
    receipt.push(t("disclosureDoc.receiptSignLines", &[]));

    DisclosureDocuments {
        provision: text(provision),
        request: Some(text(request)),
        receipt: Some(text(receipt)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_keep_the_bundle_order() {
        assert_eq!(sealed_file_name(1, "abc"), "001-abc.sealed.asc");
        assert_eq!(opened_file_name(12, "abc"), "012-abc.inner.json");
        assert!(sealed_file_name(2, "x") > sealed_file_name(1, "x"));
    }

    #[test]
    fn every_document_key_exists_in_every_locale() {
        let mut keys: Vec<String> = [
            "provisionTitle",
            "answerTitle",
            "answerBody",
            "requestTitle",
            "receiptTitle",
            "agencyLine",
            "documentLine",
            "groundLine",
            "periodLine",
            "madeAtLine",
            "checkedAtLine",
            "bundleHashLine",
            "signerLine",
            "unknownTime",
            "itemsTitle",
            "itemLine",
            "itemHashLine",
            "totalHashLine",
            "selfReportedNote",
            "providerSignLines",
            "requestTo",
            "requestBody",
            "draftNote",
            "receiptBody",
            "receiptSignLines",
        ]
        .iter()
        .map(|name| format!("disclosureDoc.{name}"))
        .collect();
        keys.extend(
            hz_core::DisclosureGround::ALL
                .iter()
                .map(|g| format!("disclosureDoc.ground.{}", g.as_str())),
        );
        keys.extend(
            DisclosureItemKind::ALL
                .iter()
                .map(|k| format!("disclosureDoc.kind.{}", k.as_str())),
        );
        keys.extend(
            OriginTargetType::ALL
                .iter()
                .map(|k| format!("disclosureDoc.target.{}", k.as_str())),
        );
        for key in keys {
            assert!(
                hz_core::i18n::has_key(&key),
                "{key} is missing from a locale"
            );
        }
    }
}
