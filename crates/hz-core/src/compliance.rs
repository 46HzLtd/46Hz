//! Requests from authorities (plan P9) and the retired `46HZ-LE-PACKET-V1`.
//!
//! What leaves the server on a court-involved paper (or a written emergency
//! request) is a **bundle** ([`DisclosureBundle`], `46hz-bundle-v1`): sealed
//! values exactly as the database holds them, the text of the named letters,
//! replies and comments sealed at export time, and clear metadata the server
//! signs. Nothing in a bundle is readable without the representative's key,
//! which is never on the server; the representative opens it offline with
//! `hz-unseal` on the key PC (crate `hz-unseal`; the checks live in `hz-seal`).
//!
//! Every provision, preservation request and receipt is one entry of the
//! disclosure register: append-only, each entry carrying the SHA-256 of the
//! one before it ([`register_entry_hash`], [`check_register_link`]).
//!
//! The older incident packet (flagged text in clear, no network origin) stays
//! only so the published contract keeps its schema; its route refuses every
//! caller and nothing builds one for an authority any more.

use chrono::{DateTime, Duration, FixedOffset, NaiveDate, SecondsFormat, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::crypto::sha256_hex;
use crate::domain::{
    DisclosureGround, DisclosureItemKind, HoldTargetType, OriginTargetType, RedactedCount,
    RedactedText,
};
use crate::settings::{EditableSystemSettings, LE_PROTOCOL_VERSION};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum IncidentTargetType {
    Letter,
    Reply,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ComplianceIncidentPacket {
    pub packet_header: PacketHeader,
    pub incident: Incident,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PacketHeader {
    pub protocol_version: String,
    pub packet_id: String,
    pub generated_at: String,
    pub legal_basis: String,
    pub data_minimization_notice: String,
}

#[derive(Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Incident {
    pub target_type: IncidentTargetType,
    pub target_id: String,
    pub author_pseudonym: String,
    pub created_at: String,
    /// Letter risk level, or reply status for replies (v0.2.2 semantics).
    pub risk_classification: String,
    pub content_hash_sha256: String,
    pub raw_content: String,
    pub moderation_trail: Vec<TrailEntry>,
}

// Written by hand: the flagged text and the trail never reach logs or panic
// messages (only their size is shown).
impl std::fmt::Debug for Incident {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Incident")
            .field("target_type", &self.target_type)
            .field("target_id", &self.target_id)
            .field("author_pseudonym", &self.author_pseudonym)
            .field("created_at", &self.created_at)
            .field("risk_classification", &self.risk_classification)
            .field("content_hash_sha256", &self.content_hash_sha256)
            .field("raw_content", &RedactedText::of(&self.raw_content))
            .field(
                "moderation_trail",
                &RedactedCount(self.moderation_trail.len()),
            )
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TrailEntry {
    pub action: String,
    pub reason: Option<String>,
    pub timestamp: String,
}

/// Everything storage must gather for one packet. `Debug` is written by hand
/// (flagged text and the trail are shown as sizes only).
#[derive(Clone)]
pub struct IncidentSource {
    pub target_type: IncidentTargetType,
    pub target_id: String,
    pub author_pseudonym: String,
    pub created_at: DateTime<Utc>,
    pub risk_classification: String,
    pub raw_content: String,
    /// `(action, reason, created_at)` in ascending time order.
    pub moderation_trail: Vec<(String, Option<String>, DateTime<Utc>)>,
}

impl std::fmt::Debug for IncidentSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IncidentSource")
            .field("target_type", &self.target_type)
            .field("target_id", &self.target_id)
            .field("author_pseudonym", &self.author_pseudonym)
            .field("created_at", &self.created_at)
            .field("risk_classification", &self.risk_classification)
            .field("raw_content", &RedactedText::of(&self.raw_content))
            .field(
                "moderation_trail",
                &RedactedCount(self.moderation_trail.len()),
            )
            .finish()
    }
}

pub fn iso(ts: DateTime<Utc>) -> String {
    ts.to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// SHA-256 digest of UTF-8 content (evidentiary chain of custody).
pub fn compute_content_hash(content: &str) -> String {
    sha256_hex(content.as_bytes())
}

/// `46HZ-INCIDENT-<base36 epoch ms>-<last 6 of target id>` (uppercased).
pub fn packet_id(target_id: &str, now: DateTime<Utc>) -> String {
    let mut ms = now.timestamp_millis().max(0) as u64;
    let mut base36 = Vec::new();
    loop {
        base36.push(std::char::from_digit((ms % 36) as u32, 36).unwrap());
        ms /= 36;
        if ms == 0 {
            break;
        }
    }
    let stamp: String = base36.iter().rev().collect::<String>().to_uppercase();
    let tail: String = target_id
        .chars()
        .rev()
        .take(6)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("46HZ-INCIDENT-{stamp}-{}", tail.to_uppercase())
}

pub fn generate_incident_packet(
    source: &IncidentSource,
    settings: &EditableSystemSettings,
    now: DateTime<Utc>,
) -> ComplianceIncidentPacket {
    ComplianceIncidentPacket {
        packet_header: PacketHeader {
            protocol_version: LE_PROTOCOL_VERSION.into(),
            packet_id: packet_id(&source.target_id, now),
            generated_at: iso(now),
            legal_basis: settings.legal_basis.clone(),
            data_minimization_notice: settings.data_minimization_notice.clone(),
        },
        incident: Incident {
            target_type: source.target_type,
            target_id: source.target_id.clone(),
            author_pseudonym: source.author_pseudonym.clone(),
            created_at: iso(source.created_at),
            risk_classification: source.risk_classification.clone(),
            content_hash_sha256: compute_content_hash(&source.raw_content),
            raw_content: source.raw_content.clone(),
            moderation_trail: source
                .moderation_trail
                .iter()
                .map(|(action, reason, at)| TrailEntry {
                    action: action.clone(),
                    reason: reason.clone(),
                    timestamp: iso(*at),
                })
                .collect(),
        },
    }
}

// ───────────────────── requests from authorities (P9) ─────────────────────

/// Format tag of an exported bundle (v2 carries submission-time `46hz-raw-v1`
/// sealed originals alongside each text / copy item).
pub const BUNDLE_FORMAT: &str = "46hz-bundle-v2";

/// Previous bundle format tag kept readable by `hz-unseal` so bundles exported
/// before schema 18 continue to open and verify.
pub const BUNDLE_FORMAT_V1: &str = "46hz-bundle-v1";

/// `prev_hash` of the first register entry.
pub const REGISTER_GENESIS_HASH: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";

/// Domain separation of [`register_entry_hash`].
const REGISTER_HASH_DOMAIN: &str = "46hz-register-v1";

/// Longest agency name and document number (characters).
pub const DISCLOSURE_TEXT_MAX: usize = 200;
/// Longest note on a request (characters).
pub const DISCLOSURE_NOTE_MAX: usize = 1000;
/// Most targets one request names.
pub const DISCLOSURE_MAX_TARGETS: usize = 500;

/// Whether `value` is a SHA-256 digest as 64 lowercase hexadecimal digits.
pub fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// RFC 3339, UTC, whole seconds, `Z`: the form every time inside a bundle and
/// a register payload takes.
pub fn iso_secs(ts: DateTime<Utc>) -> String {
    ts.to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// When a preservation request received at `received_at` runs out.
pub fn hold_expiry(received_at: DateTime<Utc>, hold_days: u32) -> DateTime<Utc> {
    received_at + Duration::days(i64::from(hold_days))
}

/// The date from which the person may see a provision in "my records", as
/// offered by default: `delay_days` after an emergency provision
/// (`disclosureNoticeDelayDays`), and none for every other ground (the
/// representative sets it once the authority's own duty to notify allows).
pub fn default_notice_from(
    ground: DisclosureGround,
    provided_at: DateTime<Utc>,
    delay_days: u32,
) -> Option<DateTime<Utc>> {
    (ground == DisclosureGround::Emergency)
        .then(|| provided_at + Duration::days(i64::from(delay_days)))
}

/// Korea Standard Time (UTC+9, no daylight saving): the zone the documents
/// handed to an authority state next to UTC, and the zone the half-yearly
/// report's periods are counted in.
pub fn kst() -> FixedOffset {
    FixedOffset::east_opt(9 * 3600).expect("UTC+9 is a valid offset")
}

/// `ts` in Korea Standard Time as `YYYY-MM-DD HH:MM:SS KST`.
pub fn kst_text(ts: DateTime<Utc>) -> String {
    ts.with_timezone(&kst())
        .format("%Y-%m-%d %H:%M:%S KST")
        .to_string()
}

/// `ts` as `YYYY-MM-DD HH:MM:SS UTC`.
pub fn utc_text(ts: DateTime<Utc>) -> String {
    ts.format("%Y-%m-%d %H:%M:%S UTC").to_string()
}

/// The half-open range `[from, to)` of the month `yyyy-mm`, counted in Korea
/// Standard Time (the half-yearly report builds its periods from it). `None`
/// for anything that is not a month.
pub fn month_bounds(month: &str) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
    let (year, number) = month.split_once('-')?;
    if year.len() != 4
        || number.len() != 2
        || !month.bytes().all(|b| b.is_ascii_digit() || b == b'-')
    {
        return None;
    }
    let year: i32 = year.parse().ok()?;
    let number: u32 = number.parse().ok()?;
    let first = NaiveDate::from_ymd_opt(year, number, 1)?;
    let next = if number == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1)?
    } else {
        NaiveDate::from_ymd_opt(year, number + 1, 1)?
    };
    let start = |day: NaiveDate| {
        kst()
            .from_local_datetime(&day.and_hms_opt(0, 0, 0)?)
            .single()
            .map(|t| t.with_timezone(&Utc))
    };
    Some((start(first)?, start(next)?))
}

/// A bundle, its manifest or a register payload that is not what it must be.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid bundle: {0}")]
pub struct BundleError(pub String);

fn bundle_err(message: impl Into<String>) -> BundleError {
    BundleError(message.into())
}

fn check_line(field: &str, value: &str, max: usize) -> Result<(), BundleError> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed != value {
        return Err(bundle_err(format!(
            "{field} must not be empty or padded with spaces"
        )));
    }
    if value.chars().any(char::is_control) {
        return Err(bundle_err(format!("{field} holds control characters")));
    }
    if value.chars().count() > max {
        return Err(bundle_err(format!(
            "{field} is longer than {max} characters"
        )));
    }
    Ok(())
}

fn check_time(field: &str, value: &str) -> Result<DateTime<Utc>, BundleError> {
    let parsed = DateTime::parse_from_rfc3339(value)
        .map(|t| t.with_timezone(&Utc))
        .map_err(|_| bundle_err(format!("{field} is not an RFC 3339 time")))?;
    if iso_secs(parsed) != value {
        return Err(bundle_err(format!(
            "{field} must be UTC in whole seconds with a Z suffix"
        )));
    }
    Ok(parsed)
}

fn check_digest(field: &str, value: &str) -> Result<(), BundleError> {
    if is_sha256_hex(value) {
        Ok(())
    } else {
        Err(bundle_err(format!(
            "{field} must be 64 lowercase hexadecimal digits"
        )))
    }
}

/// One item of a bundle as the signed manifest describes it: what it is,
/// which letter, reply or comment it belongs to, the values its sealed record
/// must repeat once opened (`hz-unseal open --bundle` compares them), and
/// the SHA-256 of the sealed value the bundle carries for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BundleItemEntry {
    /// Id of the `disclosure_items` row.
    pub item_id: String,
    pub kind: DisclosureItemKind,
    /// What the item belongs to. A sealed copy belongs to its deleted letter.
    pub target_type: OriginTargetType,
    pub target_id: String,
    /// `ORIGIN`: the origin record id. `SEALED_COPY`: the `sealed_items` id.
    /// `TEXT`: the item id (the text was sealed for this bundle).
    pub record_id: String,
    /// `ORIGIN`: when the origin was collected. `SEALED_COPY`: since when
    /// the copy counts as troubling. `TEXT`: when the text was sealed.
    pub bound_at: String,
    /// `ORIGIN`: SHA-256 of the submitted text (the record's `bodySha256`).
    /// `SEALED_COPY` and `TEXT`: SHA-256 of the sealed text.
    pub content_sha256: String,
    /// `SEALED_COPY` only: the reason code sealed with the copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// SHA-256 of the sealed value (the ASCII-armored message as carried).
    pub sealed_sha256: String,
    /// `46hz-bundle-v2` only (`TEXT` / `SEALED_COPY`): SHA-256 of the
    /// submission-time `46hz-raw-v1` sealed original text carried verbatim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_sealed_sha256: Option<String>,
    /// `46hz-bundle-v2` only (`TEXT` / `SEALED_COPY`): SHA-256 of the
    /// confirm-time `46hz-raw-v1` sealed edited text when the letter was
    /// edited on confirmation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit_sealed_sha256: Option<String>,
}

impl BundleItemEntry {
    fn validate(&self, index: usize, is_v1: bool) -> Result<(), BundleError> {
        let at = |name: &str| format!("items[{index}].{name}");
        check_line(&at("itemId"), &self.item_id, 64)?;
        check_line(&at("targetId"), &self.target_id, 64)?;
        check_line(&at("recordId"), &self.record_id, 64)?;
        check_time(&at("boundAt"), &self.bound_at)?;
        check_digest(&at("contentSha256"), &self.content_sha256)?;
        check_digest(&at("sealedSha256"), &self.sealed_sha256)?;
        for (name, digest) in [
            ("rawSealedSha256", &self.raw_sealed_sha256),
            ("editSealedSha256", &self.edit_sealed_sha256),
        ] {
            if let Some(digest) = digest {
                if is_v1 {
                    return Err(bundle_err(format!(
                        "{} is not permitted in {BUNDLE_FORMAT_V1}",
                        at(name)
                    )));
                }
                if self.kind == DisclosureItemKind::Origin {
                    return Err(bundle_err(format!(
                        "{} does not belong to origin items",
                        at(name)
                    )));
                }
                check_digest(&at(name), digest)?;
            }
        }
        match (&self.reason, self.kind) {
            (Some(reason), DisclosureItemKind::SealedCopy) => {
                check_line(&at("reason"), reason, 128)
            }
            (None, DisclosureItemKind::SealedCopy) => {
                Err(bundle_err(format!("{} is missing", at("reason"))))
            }
            (Some(_), _) => Err(bundle_err(format!(
                "{} belongs to sealed copies only",
                at("reason")
            ))),
            (None, _) => Ok(()),
        }
    }
}

/// The clear part of a bundle, which the server signs: the request it answers
/// and the list of its items. It names no person and holds no address and no
/// text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BundleManifest {
    pub format: String,
    /// Id of the `disclosure_cases` row (and of its register entry).
    pub case_id: String,
    pub ground: DisclosureGround,
    /// The requesting agency, as the paper names it.
    pub agency: String,
    pub document_number: String,
    /// SHA-256 of the scan of the request the representative files offline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_sha256: Option<String>,
    /// The period the paper names, when it names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period_from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period_to: Option<String>,
    /// When the bundle was made.
    pub created_at: String,
    /// Login id of the staff account that made it (the representative's).
    pub staff_login: String,
    /// Fingerprint of the server signing key that signed the manifest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signer: Option<String>,
    /// Fingerprints of the keys the text items were sealed to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recipients: Vec<String>,
    pub items: Vec<BundleItemEntry>,
}

impl BundleManifest {
    /// Checks the manifest is whole and allowed: the format, a ground that
    /// exports (every such ground may carry every item kind, an emergency
    /// provision too), unique item ids and canonical values.
    pub fn validate(&self) -> Result<(), BundleError> {
        let is_v1 = match self.format.as_str() {
            BUNDLE_FORMAT => false,
            BUNDLE_FORMAT_V1 => true,
            _ => {
                return Err(bundle_err(format!(
                    "format {:?} is not {BUNDLE_FORMAT} (or {BUNDLE_FORMAT_V1})",
                    self.format
                )));
            }
        };
        check_line("caseId", &self.case_id, 64)?;
        check_line("agency", &self.agency, DISCLOSURE_TEXT_MAX)?;
        check_line("documentNumber", &self.document_number, DISCLOSURE_TEXT_MAX)?;
        check_line("staffLogin", &self.staff_login, 64)?;
        if let Some(digest) = &self.request_sha256 {
            check_digest("requestSha256", digest)?;
        }
        let from = self
            .period_from
            .as_deref()
            .map(|value| check_time("periodFrom", value))
            .transpose()?;
        let to = self
            .period_to
            .as_deref()
            .map(|value| check_time("periodTo", value))
            .transpose()?;
        if let (Some(from), Some(to)) = (from, to)
            && to < from
        {
            return Err(bundle_err("periodTo is before periodFrom"));
        }
        check_time("createdAt", &self.created_at)?;
        if !self.ground.allows_export() {
            return Err(bundle_err(format!(
                "nothing is exported on the ground {}",
                self.ground
            )));
        }
        if self.items.is_empty() {
            return Err(bundle_err("a bundle holds at least one item"));
        }
        if self.items.len() > DISCLOSURE_MAX_TARGETS * 4 {
            return Err(bundle_err("too many items"));
        }
        let mut seen = std::collections::HashSet::new();
        for (index, item) in self.items.iter().enumerate() {
            item.validate(index, is_v1)?;
            if !seen.insert(item.item_id.as_str()) {
                return Err(bundle_err(format!("items[{index}].itemId is listed twice")));
            }
        }
        Ok(())
    }

    /// The manifest as compact JSON: the exact text that is signed and
    /// carried in [`DisclosureBundle::manifest`].
    pub fn to_json(&self) -> Result<String, BundleError> {
        self.validate()?;
        serde_json::to_string(self).map_err(|e| bundle_err(e.to_string()))
    }

    /// Reads and validates a manifest.
    pub fn from_json(text: &str) -> Result<Self, BundleError> {
        let manifest: Self =
            serde_json::from_str(text).map_err(|e| bundle_err(format!("manifest: {e}")))?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// The entry of one item.
    pub fn item(&self, item_id: &str) -> Option<&BundleItemEntry> {
        self.items.iter().find(|item| item.item_id == item_id)
    }
}

/// The sealed value of one bundle item. `Debug` shows its size only.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BundleSealedItem {
    pub item_id: String,
    /// ASCII-armored `46hz-seal-v4` envelope, exactly as stored or as sealed
    /// for this bundle.
    pub sealed: String,
    /// `46hz-bundle-v2`: submission-time `46hz-raw-v1` sealed original text
    /// carried verbatim (when the row has one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_sealed: Option<String>,
    /// `46hz-bundle-v2`: confirm-time `46hz-raw-v1` sealed edited text carried
    /// verbatim (when a letter was edited on confirmation).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit_sealed: Option<String>,
}

impl std::fmt::Debug for BundleSealedItem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BundleSealedItem")
            .field("item_id", &self.item_id)
            .field("sealed", &self.sealed.len())
            .field("raw_sealed", &self.raw_sealed.as_ref().map(String::len))
            .field("edit_sealed", &self.edit_sealed.as_ref().map(String::len))
            .finish()
    }
}

/// What the server hands the representative on a request: the signed
/// manifest and one sealed value per item. Nothing in it is readable without
/// the representative's key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DisclosureBundle {
    pub format: String,
    /// [`BundleManifest`] as JSON text, byte for byte what was signed.
    pub manifest: String,
    /// Detached, ASCII-armored OpenPGP signature of the server signing key
    /// over the UTF-8 bytes of `manifest`. Absent only on a development
    /// server without a signing key; `hz-unseal` refuses such a bundle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_signature: Option<String>,
    pub items: Vec<BundleSealedItem>,
}

impl DisclosureBundle {
    /// Puts a bundle together: `sign` signs the manifest text (and returns
    /// `None` when the server has no signing key). Fails unless every
    /// manifest item has its sealed value, with the digest the manifest
    /// states, and nothing else is carried.
    pub fn build(
        manifest: &BundleManifest,
        items: Vec<BundleSealedItem>,
        sign: impl FnOnce(&[u8]) -> Result<Option<String>, String>,
    ) -> Result<Self, BundleError> {
        let text = manifest.to_json()?;
        let manifest_signature =
            sign(text.as_bytes()).map_err(|e| bundle_err(format!("signing failed: {e}")))?;
        let bundle = Self {
            format: manifest.format.clone(),
            manifest: text,
            manifest_signature,
            items,
        };
        bundle.check()?;
        Ok(bundle)
    }

    /// Checks the bundle against its own manifest and returns the manifest:
    /// one sealed value per manifest item, each with the stated SHA-256, and
    /// no value the manifest does not list. The signature is not checked
    /// here (that needs the server's public key: `hz-seal`).
    pub fn check(&self) -> Result<BundleManifest, BundleError> {
        if self.format != BUNDLE_FORMAT && self.format != BUNDLE_FORMAT_V1 {
            return Err(bundle_err(format!(
                "format {:?} is not {BUNDLE_FORMAT} (or {BUNDLE_FORMAT_V1})",
                self.format
            )));
        }
        let manifest = BundleManifest::from_json(&self.manifest)?;
        if manifest.format != self.format {
            return Err(bundle_err(format!(
                "bundle format {:?} does not match manifest format {:?}",
                self.format, manifest.format
            )));
        }
        if self.items.len() != manifest.items.len() {
            return Err(bundle_err(format!(
                "the bundle carries {} sealed values but its manifest lists {}",
                self.items.len(),
                manifest.items.len()
            )));
        }
        for entry in &manifest.items {
            let mut carried = self.items.iter().filter(|i| i.item_id == entry.item_id);
            let Some(item) = carried.next() else {
                return Err(bundle_err(format!(
                    "item {} has no sealed value",
                    entry.item_id
                )));
            };
            if carried.next().is_some() {
                return Err(bundle_err(format!(
                    "item {} is carried twice",
                    entry.item_id
                )));
            }
            if sha256_hex(item.sealed.as_bytes()) != entry.sealed_sha256 {
                return Err(bundle_err(format!(
                    "the sealed value of item {} does not have the SHA-256 the manifest states",
                    entry.item_id
                )));
            }
            for (label, want, got) in [
                ("rawSealed", &entry.raw_sealed_sha256, &item.raw_sealed),
                ("editSealed", &entry.edit_sealed_sha256, &item.edit_sealed),
            ] {
                match (want, got) {
                    (Some(want_hash), Some(sealed_val)) => {
                        if sha256_hex(sealed_val.as_bytes()) != *want_hash {
                            return Err(bundle_err(format!(
                                "the {label} value of item {} does not have the SHA-256 the manifest states",
                                entry.item_id
                            )));
                        }
                    }
                    (Some(_), None) => {
                        return Err(bundle_err(format!(
                            "item {} is missing its {label} value",
                            entry.item_id
                        )));
                    }
                    (None, Some(_)) => {
                        return Err(bundle_err(format!(
                            "item {} carries an unmanifested {label} value",
                            entry.item_id
                        )));
                    }
                    (None, None) => {}
                }
            }
        }
        Ok(manifest)
    }

    /// The sealed value of one item.
    pub fn sealed(&self, item_id: &str) -> Option<&str> {
        self.items
            .iter()
            .find(|item| item.item_id == item_id)
            .map(|item| item.sealed.as_str())
    }

    /// The submission-time `46hz-raw-v1` sealed original carried with one item,
    /// if any (`46hz-bundle-v2`).
    pub fn raw_sealed(&self, item_id: &str) -> Option<&str> {
        self.items
            .iter()
            .find(|item| item.item_id == item_id)
            .and_then(|item| item.raw_sealed.as_deref())
    }

    /// The confirm-time `46hz-raw-v1` sealed edited text carried with one item,
    /// if any (`46hz-bundle-v2`).
    pub fn edit_sealed(&self, item_id: &str) -> Option<&str> {
        self.items
            .iter()
            .find(|item| item.item_id == item_id)
            .and_then(|item| item.edit_sealed.as_deref())
    }

    /// The bundle file: pretty JSON with a final newline. Its SHA-256
    /// ([`bundle_sha256`]) is what the register entry records.
    pub fn to_bytes(&self) -> Result<Vec<u8>, BundleError> {
        self.check()?;
        let mut bytes = serde_json::to_vec_pretty(self).map_err(|e| bundle_err(e.to_string()))?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    /// Reads a bundle file (a UTF-8 byte order mark is tolerated) and checks
    /// it.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, BundleError> {
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        let bundle: Self =
            serde_json::from_slice(bytes).map_err(|e| bundle_err(format!("bundle: {e}")))?;
        bundle.check()?;
        Ok(bundle)
    }
}

/// SHA-256 of a bundle file, lowercase hex.
pub fn bundle_sha256(bytes: &[u8]) -> String {
    sha256_hex(bytes)
}

// ───────────────────────── the disclosure register ─────────────────────────

/// One thing a register entry lists: an item that was provided (`kind` set)
/// or a target a preservation request names (`kind` absent).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterItem {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<DisclosureItemKind>,
    pub target_type: HoldTargetType,
    pub target_id: String,
}

/// What a register entry records besides who, when and which case: the
/// details of the request, provision or receipt. Stored as JSON text
/// (`disclosure_register.payload`), which is part of the entry's hash. It
/// holds no address and no text of any letter. Fields a payload no longer
/// has (an old entry's) are ignored when read; the chain hashes the stored
/// text, so such an entry still verifies.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agency: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ground: Option<DisclosureGround>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_number: Option<String>,
    /// SHA-256 of the scanned request (the scan itself is filed offline).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period_from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period_to: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<RegisterItem>,
    /// SHA-256 of the bundle file that left the server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_sha256: Option<String>,
    /// Fingerprint of the server signing key that signed the manifest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signer: Option<String>,
    /// Fingerprints of the keys the bundle's text items were sealed to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recipients: Vec<String>,
    /// A preservation request: when it was received and when it runs out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub received_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    /// The date from which the person may see the provision, and whether a
    /// secrecy duty hides it meanwhile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice_from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secrecy: Option<bool>,
    /// SHA-256 of the scanned completion receipt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl RegisterPayload {
    /// The payload as compact JSON, the text that is stored and hashed.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_owned())
    }

    /// Reads a stored payload; `None` when it is not one (the chain check
    /// still covers the stored text itself).
    pub fn from_json(text: &str) -> Option<Self> {
        serde_json::from_str(text).ok()
    }
}

/// The fields of one register entry that its hash covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegisterLink<'a> {
    /// Position in the register, from 1, without gaps.
    pub seq: i64,
    pub id: &'a str,
    pub kind: crate::domain::RegisterEntryKind,
    pub case_id: Option<&'a str>,
    pub hold_id: Option<&'a str>,
    /// Epoch milliseconds, as stored.
    pub created_at_ms: i64,
    pub staff_id: Option<&'a str>,
    pub staff_login: Option<&'a str>,
    /// The payload JSON text exactly as stored.
    pub payload: &'a str,
    /// `entry_hash` of the entry before this one
    /// ([`REGISTER_GENESIS_HASH`] for the first).
    pub prev_hash: &'a str,
}

/// SHA-256 (lowercase hex) of one register entry: every field of
/// [`RegisterLink`], so changing any of them, or the entry before it, breaks
/// the chain from there on.
pub fn register_entry_hash(link: &RegisterLink<'_>) -> String {
    // A JSON array is an unambiguous encoding of the fields (no value can
    // run into the next), and the same on every platform.
    let fields = serde_json::json!([
        REGISTER_HASH_DOMAIN,
        link.seq,
        link.id,
        link.kind.as_str(),
        link.case_id,
        link.hold_id,
        link.created_at_ms,
        link.staff_id,
        link.staff_login,
        link.payload,
        link.prev_hash,
    ]);
    sha256_hex(fields.to_string().as_bytes())
}

/// Why a register entry does not continue the chain.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RegisterFault {
    #[error(
        "entry {found} stands where entry {expected} belongs (an entry is missing or out of order)"
    )]
    Sequence { expected: i64, found: i64 },
    #[error("entry {seq} does not name the hash of the entry before it")]
    PrevHash { seq: i64 },
    #[error("entry {seq} was changed after it was written (its hash does not match its content)")]
    EntryHash { seq: i64 },
}

impl RegisterFault {
    /// The position the fault was found at.
    pub const fn seq(&self) -> i64 {
        match self {
            RegisterFault::Sequence { found, .. } => *found,
            RegisterFault::PrevHash { seq } | RegisterFault::EntryHash { seq } => *seq,
        }
    }
}

/// Checks one entry continues the chain: it stands at `expected_seq`, names
/// `expected_prev` as the hash before it, and `stored_hash` is the hash of
/// its own content.
pub fn check_register_link(
    link: &RegisterLink<'_>,
    stored_hash: &str,
    expected_seq: i64,
    expected_prev: &str,
) -> Result<(), RegisterFault> {
    if link.seq != expected_seq {
        return Err(RegisterFault::Sequence {
            expected: expected_seq,
            found: link.seq,
        });
    }
    if link.prev_hash != expected_prev {
        return Err(RegisterFault::PrevHash { seq: link.seq });
    }
    if register_entry_hash(link) != stored_hash {
        return Err(RegisterFault::EntryHash { seq: link.seq });
    }
    Ok(())
}

/// The last entry of the disclosure register (`hz-server verify-register`
/// prints it; the representative keeps that line offline with each
/// half-yearly report).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterHead {
    /// 0 while the register is empty.
    pub seq: i64,
    /// [`REGISTER_GENESIS_HASH`] while the register is empty.
    pub entry_hash: String,
}

impl RegisterHead {
    pub fn empty() -> Self {
        Self {
            seq: 0,
            entry_hash: REGISTER_GENESIS_HASH.to_owned(),
        }
    }
}
#[cfg(test)]
mod disclosure_tests {
    use super::*;
    use crate::domain::RegisterEntryKind;

    fn at() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 16, 3, 4, 5).unwrap()
    }

    fn entry(id: &str, kind: DisclosureItemKind, sealed: &str) -> BundleItemEntry {
        BundleItemEntry {
            item_id: id.to_owned(),
            kind,
            target_type: OriginTargetType::Letter,
            target_id: "letter-1".into(),
            record_id: format!("record-{id}"),
            bound_at: iso_secs(at()),
            content_sha256: sha256_hex("text"),
            reason: (kind == DisclosureItemKind::SealedCopy).then(|| "LETTER_REJECTED".to_owned()),
            sealed_sha256: sha256_hex(sealed),
            raw_sealed_sha256: None,
            edit_sealed_sha256: None,
        }
    }

    fn manifest(ground: DisclosureGround, items: Vec<BundleItemEntry>) -> BundleManifest {
        BundleManifest {
            format: BUNDLE_FORMAT.into(),
            case_id: "case-1".into(),
            ground,
            agency: "서울중앙지방검찰청".into(),
            document_number: "2026-영장-123".into(),
            request_sha256: Some(sha256_hex("scan")),
            period_from: Some("2026-10-01T00:00:00Z".into()),
            period_to: Some("2026-10-31T23:59:59Z".into()),
            created_at: iso_secs(at()),
            staff_login: "representative".into(),
            signer: Some("AB".repeat(20)),
            recipients: vec!["CD".repeat(20)],
            items,
        }
    }

    fn sealed(id: &str, value: &str) -> BundleSealedItem {
        BundleSealedItem {
            item_id: id.to_owned(),
            sealed: value.to_owned(),
            raw_sealed: None,
            edit_sealed: None,
        }
    }

    #[test]
    fn a_bundle_round_trips_and_carries_exactly_its_manifest_items() {
        let m = manifest(
            DisclosureGround::Warrant,
            vec![
                entry("i1", DisclosureItemKind::Origin, "sealed-origin"),
                entry("i2", DisclosureItemKind::Text, "sealed-text"),
                entry("i3", DisclosureItemKind::SealedCopy, "sealed-copy"),
            ],
        );
        let mut signed_over = Vec::new();
        let bundle = DisclosureBundle::build(
            &m,
            vec![
                sealed("i1", "sealed-origin"),
                sealed("i2", "sealed-text"),
                sealed("i3", "sealed-copy"),
            ],
            |bytes| {
                signed_over = bytes.to_vec();
                Ok(Some("signature".into()))
            },
        )
        .unwrap();
        assert_eq!(signed_over, bundle.manifest.as_bytes());
        assert_eq!(bundle.manifest_signature.as_deref(), Some("signature"));
        let bytes = bundle.to_bytes().unwrap();
        assert_eq!(bytes.last(), Some(&b'\n'));
        let back = DisclosureBundle::from_bytes(&bytes).unwrap();
        assert_eq!(back, bundle);
        assert_eq!(back.check().unwrap(), m);
        assert_eq!(back.sealed("i2"), Some("sealed-text"));
        assert_eq!(bundle_sha256(&bytes), sha256_hex(&bytes));
        // The manifest names the request, never a person, an address or text.
        let clear: serde_json::Value = serde_json::from_str(&bundle.manifest).unwrap();
        for hidden in ["userId", "ip", "userAgent", "rawText", "text"] {
            assert!(clear.get(hidden).is_none(), "{hidden}");
            assert!(clear["items"][0].get(hidden).is_none(), "{hidden}");
        }
        // A byte order mark in front is tolerated.
        let mut with_bom = b"\xEF\xBB\xBF".to_vec();
        with_bom.extend_from_slice(&bytes);
        assert_eq!(DisclosureBundle::from_bytes(&with_bom).unwrap(), bundle);
    }

    #[test]
    fn a_bundle_with_a_missing_extra_or_changed_value_is_refused() {
        let m = manifest(
            DisclosureGround::CourtOrder,
            vec![
                entry("i1", DisclosureItemKind::Origin, "one"),
                entry("i2", DisclosureItemKind::Origin, "two"),
            ],
        );
        let none = |_: &[u8]| Ok(None);
        assert!(DisclosureBundle::build(&m, vec![sealed("i1", "one")], none).is_err());
        assert!(
            DisclosureBundle::build(
                &m,
                vec![sealed("i1", "one"), sealed("i2", "two"), sealed("i9", "x")],
                none
            )
            .is_err()
        );
        assert!(
            DisclosureBundle::build(&m, vec![sealed("i1", "one"), sealed("i1", "one")], none)
                .is_err()
        );
        assert!(
            DisclosureBundle::build(&m, vec![sealed("i1", "one"), sealed("i2", "TWO")], none)
                .is_err(),
            "a changed sealed value no longer has the stated digest"
        );
        assert!(
            DisclosureBundle::build(&m, vec![sealed("i1", "one"), sealed("i2", "two")], |_| {
                Err("no key".into())
            })
            .is_err()
        );
        let ok = DisclosureBundle::build(&m, vec![sealed("i1", "one"), sealed("i2", "two")], none)
            .unwrap();
        assert_eq!(ok.manifest_signature, None);
        // A manifest edited after signing still parses, so only the signature
        // check (hz-seal) catches it; an edit that breaks the list is caught here.
        let mut tampered = ok.clone();
        tampered.manifest = tampered.manifest.replace("\"i2\"", "\"i3\"");
        assert!(tampered.check().is_err());
        let mut unknown: serde_json::Value =
            serde_json::from_slice(&ok.to_bytes().unwrap()).unwrap();
        unknown["extra"] = serde_json::json!(1);
        assert!(DisclosureBundle::from_bytes(unknown.to_string().as_bytes()).is_err());
    }

    #[test]
    fn every_exporting_ground_carries_every_kind_and_preservation_exports_nothing() {
        // An emergency provision may carry the text too: the server never
        // refuses what the representative judges a rescue needs.
        for ground in [
            DisclosureGround::Emergency,
            DisclosureGround::Warrant,
            DisclosureGround::CourtApprovedRequest,
            DisclosureGround::CourtOrder,
        ] {
            assert!(ground.allows_export());
            for kind in DisclosureItemKind::ALL {
                let with_kind = manifest(
                    ground,
                    vec![
                        entry("i1", DisclosureItemKind::Origin, "one"),
                        entry("i2", *kind, "two"),
                    ],
                );
                with_kind.validate().unwrap();
                with_kind.to_json().unwrap();
            }
        }
        let preservation = manifest(
            DisclosureGround::Preservation,
            vec![entry("i1", DisclosureItemKind::Origin, "one")],
        );
        assert!(preservation.validate().is_err());
        assert!(!DisclosureGround::Preservation.allows_export());
        assert!(
            manifest(DisclosureGround::Warrant, Vec::new())
                .validate()
                .is_err()
        );
    }

    #[test]
    fn a_manifest_refuses_values_that_are_not_canonical() {
        let good = manifest(
            DisclosureGround::Warrant,
            vec![entry("i1", DisclosureItemKind::Origin, "one")],
        );
        good.validate().unwrap();
        type Spoil = Box<dyn Fn(&mut BundleManifest)>;
        let cases: Vec<(&str, Spoil)> = vec![
            (
                "format",
                Box::new(|m: &mut BundleManifest| m.format = "46hz-bundle-v0".into()),
            ),
            (
                "agency",
                Box::new(|m: &mut BundleManifest| m.agency = " ".into()),
            ),
            (
                "document",
                Box::new(|m: &mut BundleManifest| m.document_number = "a\nb".into()),
            ),
            (
                "scan",
                Box::new(|m: &mut BundleManifest| m.request_sha256 = Some("ABC".into())),
            ),
            (
                "time",
                Box::new(|m: &mut BundleManifest| {
                    m.created_at = "2026-11-16T12:04:05+09:00".into()
                }),
            ),
            (
                "period",
                Box::new(|m: &mut BundleManifest| {
                    m.period_to = Some("2026-09-01T00:00:00Z".into())
                }),
            ),
            (
                "digest",
                Box::new(|m: &mut BundleManifest| m.items[0].sealed_sha256 = "00".into()),
            ),
            (
                "reason",
                Box::new(|m: &mut BundleManifest| m.items[0].reason = Some("X".into())),
            ),
            (
                "twice",
                Box::new(|m: &mut BundleManifest| {
                    let again = m.items[0].clone();
                    m.items.push(again);
                }),
            ),
        ];
        for (name, change) in cases {
            let mut bad = good.clone();
            change(&mut bad);
            assert!(bad.validate().is_err(), "{name}");
        }
        let mut copy = good.clone();
        copy.items[0].kind = DisclosureItemKind::SealedCopy;
        assert!(copy.validate().is_err(), "a sealed copy states its reason");
    }

    #[test]
    fn bundle_v2_carries_raw_and_edit_seals_and_still_reads_v1() {
        let mut text_entry = entry("i1", DisclosureItemKind::Text, "sealed-masked");
        text_entry.raw_sealed_sha256 = Some(sha256_hex("sealed-raw-v1"));
        text_entry.edit_sealed_sha256 = Some(sha256_hex("sealed-edit-v1"));
        let m = manifest(DisclosureGround::Warrant, vec![text_entry]);
        let item = BundleSealedItem {
            item_id: "i1".into(),
            sealed: "sealed-masked".into(),
            raw_sealed: Some("sealed-raw-v1".into()),
            edit_sealed: Some("sealed-edit-v1".into()),
        };
        let bundle = DisclosureBundle::build(&m, vec![item.clone()], |_| Ok(None)).unwrap();
        assert_eq!(bundle.format, BUNDLE_FORMAT);
        assert_eq!(bundle.raw_sealed("i1"), Some("sealed-raw-v1"));
        assert_eq!(bundle.edit_sealed("i1"), Some("sealed-edit-v1"));
        let bytes = bundle.to_bytes().unwrap();
        assert_eq!(DisclosureBundle::from_bytes(&bytes).unwrap(), bundle);

        // Tampering with raw_sealed fails digest verification.
        let mut tampered = item.clone();
        tampered.raw_sealed = Some("wrong-raw".into());
        assert!(DisclosureBundle::build(&m, vec![tampered], |_| Ok(None)).is_err());

        // Legacy 46hz-bundle-v1 still parses and validates when raw/edit seals are absent.
        let mut v1_m = manifest(
            DisclosureGround::CourtOrder,
            vec![entry("i1", DisclosureItemKind::Origin, "sealed-origin")],
        );
        v1_m.format = BUNDLE_FORMAT_V1.into();
        let v1 = DisclosureBundle::build(&v1_m, vec![sealed("i1", "sealed-origin")], |_| Ok(None))
            .unwrap();
        assert_eq!(v1.format, BUNDLE_FORMAT_V1);
        let v1_bytes = v1.to_bytes().unwrap();
        assert_eq!(DisclosureBundle::from_bytes(&v1_bytes).unwrap(), v1);

        // v1 refuses raw_sealed_sha256.
        let mut bad_v1 = v1_m.clone();
        bad_v1.items[0].kind = DisclosureItemKind::Text;
        bad_v1.items[0].raw_sealed_sha256 = Some(sha256_hex("raw"));
        assert!(bad_v1.validate().is_err());
    }

    fn link<'a>(seq: i64, payload: &'a str, prev: &'a str) -> RegisterLink<'a> {
        RegisterLink {
            seq,
            id: "entry",
            kind: RegisterEntryKind::Provision,
            case_id: Some("case-1"),
            hold_id: None,
            created_at_ms: 1_700_000_000_000,
            staff_id: Some("staff-1"),
            staff_login: Some("representative"),
            payload,
            prev_hash: prev,
        }
    }

    #[test]
    fn the_register_chain_notices_every_change() {
        let first = link(1, "{\"agency\":\"A\"}", REGISTER_GENESIS_HASH);
        let h1 = register_entry_hash(&first);
        assert!(is_sha256_hex(&h1));
        assert_eq!(h1, register_entry_hash(&first), "deterministic");
        check_register_link(&first, &h1, 1, REGISTER_GENESIS_HASH).unwrap();
        let second = link(2, "{}", &h1);
        let h2 = register_entry_hash(&second);
        check_register_link(&second, &h2, 2, &h1).unwrap();
        assert_ne!(h1, h2);

        // Every covered field changes the hash.
        let changed = [
            RegisterLink { seq: 3, ..first },
            RegisterLink {
                id: "other",
                ..first
            },
            RegisterLink {
                kind: RegisterEntryKind::Receipt,
                ..first
            },
            RegisterLink {
                case_id: None,
                ..first
            },
            RegisterLink {
                hold_id: Some("case-1"),
                ..first
            },
            RegisterLink {
                created_at_ms: 1_700_000_000_001,
                ..first
            },
            RegisterLink {
                staff_id: None,
                ..first
            },
            RegisterLink {
                staff_login: Some("other"),
                ..first
            },
            RegisterLink {
                payload: "{\"agency\":\"B\"}",
                ..first
            },
            RegisterLink {
                prev_hash: &h2,
                ..first
            },
        ];
        for other in &changed {
            assert_ne!(register_entry_hash(other), h1, "{other:?}");
        }

        // A changed entry, a removed entry and a re-linked entry are told apart.
        let edited = link(1, "{\"agency\":\"B\"}", REGISTER_GENESIS_HASH);
        assert_eq!(
            check_register_link(&edited, &h1, 1, REGISTER_GENESIS_HASH),
            Err(RegisterFault::EntryHash { seq: 1 })
        );
        assert_eq!(
            check_register_link(&second, &h2, 1, REGISTER_GENESIS_HASH),
            Err(RegisterFault::Sequence {
                expected: 1,
                found: 2
            })
        );
        assert_eq!(
            check_register_link(&second, &h2, 2, REGISTER_GENESIS_HASH),
            Err(RegisterFault::PrevHash { seq: 2 })
        );
        assert_eq!(RegisterFault::PrevHash { seq: 2 }.seq(), 2);
    }

    #[test]
    fn a_register_payload_is_compact_and_reads_back() {
        let payload = RegisterPayload {
            agency: Some("경찰청".into()),
            ground: Some(DisclosureGround::Emergency),
            document_number: Some("2026-1".into()),
            items: vec![RegisterItem {
                kind: Some(DisclosureItemKind::Origin),
                target_type: HoldTargetType::Letter,
                target_id: "letter-1".into(),
            }],
            bundle_sha256: Some(sha256_hex("bundle")),
            secrecy: Some(false),
            ..RegisterPayload::default()
        };
        let json = payload.to_json();
        assert!(!json.contains("null"), "absent fields are left out: {json}");
        assert!(json.contains("\"ground\":\"EMERGENCY\""));
        assert_eq!(RegisterPayload::from_json(&json), Some(payload));
        assert_eq!(RegisterPayload::default().to_json(), "{}");
        assert_eq!(RegisterPayload::from_json("not json"), None);
    }

    #[test]
    fn notice_default_hold_expiry_and_months() {
        let provided = at();
        assert_eq!(
            default_notice_from(DisclosureGround::Emergency, provided, 30),
            Some(provided + Duration::days(30))
        );
        assert_eq!(
            default_notice_from(DisclosureGround::Emergency, provided, 0),
            Some(provided)
        );
        for ground in [
            DisclosureGround::Warrant,
            DisclosureGround::CourtApprovedRequest,
            DisclosureGround::CourtOrder,
            DisclosureGround::Preservation,
        ] {
            assert_eq!(default_notice_from(ground, provided, 30), None);
        }
        assert_eq!(hold_expiry(provided, 60), provided + Duration::days(60));

        // A month is counted in Korea Standard Time (UTC+9).
        let (from, to) = month_bounds("2026-11").unwrap();
        assert_eq!(iso_secs(from), "2026-10-31T15:00:00Z");
        assert_eq!(iso_secs(to), "2026-11-30T15:00:00Z");
        let (_, december_end) = month_bounds("2026-12").unwrap();
        assert_eq!(iso_secs(december_end), "2026-12-31T15:00:00Z");
        for bad in [
            "2026-13",
            "2026-00",
            "26-11",
            "2026-1",
            "2026/11",
            "",
            "2026-11-01",
        ] {
            assert!(month_bounds(bad).is_none(), "{bad}");
        }
        assert_eq!(kst_text(provided), "2026-11-16 12:04:05 KST");
        assert_eq!(utc_text(provided), "2026-11-16 03:04:05 UTC");
    }

    #[test]
    fn a_payload_of_a_retired_kind_still_reads() {
        // Schema 17 retired the monthly manifest and the shredded disc: an
        // old payload's fields are ignored when read (its stored text, which
        // the chain hashes, is never rewritten).
        let old = r#"{"month":"2026-11","manifestSha256":"ab","signatureFingerprint":"CD","discLabel":"2026-11 A","note":"filed"}"#;
        let payload = RegisterPayload::from_json(old).unwrap();
        assert_eq!(payload.note.as_deref(), Some("filed"));
        assert_eq!(payload.to_json(), r#"{"note":"filed"}"#);
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn source() -> IncidentSource {
        let at = Utc.with_ymd_and_hms(2026, 10, 30, 1, 2, 3).unwrap();
        IncidentSource {
            target_type: IncidentTargetType::Letter,
            target_id: "clx0000000000abcdef".into(),
            author_pseudonym: "Letter RNJME".into(),
            created_at: at,
            risk_classification: "HIGH".into(),
            raw_content: "46Hz".into(),
            moderation_trail: vec![("SAFETY_ROUTED".into(), Some("risk".into()), at)],
        }
    }

    #[test]
    fn packet_is_minimized_and_hashed() {
        let now = Utc.with_ymd_and_hms(2026, 11, 2, 0, 0, 0).unwrap();
        let p = generate_incident_packet(&source(), &EditableSystemSettings::factory(), now);
        assert_eq!(p.packet_header.protocol_version, "46HZ-LE-PACKET-V1");
        assert!(p.packet_header.packet_id.starts_with("46HZ-INCIDENT-"));
        assert!(p.packet_header.packet_id.ends_with("-ABCDEF"));
        assert_eq!(p.incident.content_hash_sha256, sha256_hex("46Hz"));
        let json = serde_json::to_value(&p).unwrap();
        assert!(json.get("networkOrigin").is_none(), "no network origin");
        assert_eq!(json["incident"]["targetType"], "LETTER");
    }

    #[test]
    fn debug_output_hides_flagged_text() {
        let marked = IncidentSource {
            raw_content: "flagged-letter-body-marker".into(),
            ..source()
        };
        let now = Utc.with_ymd_and_hms(2026, 11, 2, 0, 0, 0).unwrap();
        let packet = generate_incident_packet(&marked, &EditableSystemSettings::factory(), now);
        let printed = format!("{marked:?} {packet:?} {packet:#?}");
        assert!(
            !printed.contains("flagged-letter-body-marker"),
            "the flagged text leaked: {printed}"
        );
        assert!(printed.contains("IncidentSource") && printed.contains("46HZ-INCIDENT-"));
        assert!(printed.contains("<26 chars redacted>"));
        // The packet itself keeps every documented field.
        let json = serde_json::to_value(&packet).unwrap();
        assert_eq!(json["incident"]["rawContent"], "flagged-letter-body-marker");
    }
}
