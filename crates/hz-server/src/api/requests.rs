//! DTOs of the requests screen (`/api/v1/admin/requests/*`, plan P9):
//! preservation requests, provisions to authorities and the disclosure
//! register. Only the representative's account ever receives them.
//!
//! Nothing here is a sealed value in clear. A provision answers with the
//! bundle file ([`ProvisionResponse::bundle_base64`]): the sealed values as
//! the database holds them and the texts sealed for that bundle, with a clear
//! manifest the server signs. The representative opens it offline in the
//! key-PC app (`hz-unseal open --bundle`); this server holds no key that opens
//! it.

use std::collections::BTreeMap;

use hz_core::compliance::{
    DISCLOSURE_MAX_TARGETS, DISCLOSURE_NOTE_MAX, DISCLOSURE_TEXT_MAX, RegisterPayload,
};
use hz_core::{
    DisclosureGround, DisclosureItemKind, HoldEnd, HoldTargetType, OriginTargetType,
    RegisterEntryKind,
};
use hz_storage::{
    DisclosureCase, DisclosureItem, DisclosureReport, HoldItem, PreservationHold, RegisterEntry,
    RegisterVerification,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::api::{rfc3339, rfc3339_opt};

// ───────────────────────────── preservation requests ─────────────────────────────

/// One thing a preservation request names: a letter, reply or comment, every
/// record of one person (`USER`), or one sealed copy of a deleted letter
/// (`SEALED_COPY`). The server adds `SEALED_COPY` targets by itself when
/// something a request covers is deleted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HoldTargetDto {
    pub target_type: HoldTargetType,
    pub target_id: String,
}

impl HoldTargetDto {
    pub fn from_item(item: &HoldItem) -> Self {
        Self {
            target_type: item.target_type,
            target_id: item.target_id.clone(),
        }
    }
}

/// One thing a new preservation request names (the request form of
/// [`HoldTargetDto`]): a letter, reply or comment, every record of one
/// person (`USER`), or one sealed copy of a deleted letter (`SEALED_COPY`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HoldTargetInput {
    pub target_type: HoldTargetType,
    pub target_id: String,
}

/// A preservation request. It opens nothing: while it is active the scheduled
/// deletion skips what it names, and a letter, reply or comment deleted
/// meanwhile leaves a sealed copy. No answer to a user ever shows that it exists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PreservationHoldDto {
    pub id: String,
    /// The requesting agency, as the paper names it.
    pub agency: String,
    pub document_number: String,
    /// SHA-256 of the scan of the request, which the representative files
    /// offline (the scan itself is never stored here).
    #[schema(required = true)]
    pub request_sha256: Option<String>,
    #[schema(required = true)]
    pub note: Option<String>,
    /// When the request was received: its period counts from here.
    #[schema(format = DateTime)]
    pub received_at: String,
    /// When its period runs out (the scheduler ends it then).
    #[schema(format = DateTime)]
    pub expires_at: String,
    /// When its one extension was granted; `null` while none was.
    #[schema(required = true, format = DateTime)]
    pub extended_at: Option<String>,
    /// When it ended; `null` while it is active.
    #[schema(required = true, format = DateTime)]
    pub released_at: Option<String>,
    /// How it ended; `null` while it is active.
    #[schema(required = true)]
    pub end: Option<HoldEnd>,
    /// The scheduled deletion still skips what it names.
    pub active: bool,
    /// It is active and has not been extended yet (one extension only).
    pub can_extend: bool,
    /// The account that recorded it.
    pub staff_id: String,
    pub staff_login: String,
    #[schema(format = DateTime)]
    pub created_at: String,
    pub targets: Vec<HoldTargetDto>,
}

impl PreservationHoldDto {
    pub fn from_hold(hold: &PreservationHold) -> Self {
        let active = hold.is_active();
        Self {
            id: hold.id.clone(),
            agency: hold.agency.clone(),
            document_number: hold.document_number.clone(),
            request_sha256: hold.request_sha256.clone(),
            note: hold.note.clone(),
            received_at: rfc3339(hold.received_at),
            expires_at: rfc3339(hold.expires_at),
            extended_at: rfc3339_opt(hold.extended_at),
            released_at: rfc3339_opt(hold.released_at),
            end: hold.end,
            active,
            can_extend: active && hold.extended_at.is_none(),
            staff_id: hold.staff_id.clone(),
            staff_login: hold.staff_login.clone(),
            created_at: rfc3339(hold.created_at),
            targets: hold.items.iter().map(HoldTargetDto::from_item).collect(),
        }
    }
}

/// `POST /admin/requests/holds`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreatePreservationHoldRequest {
    /// The requesting agency, as the paper names it (one line).
    pub agency: String,
    /// The document number on the paper (one line).
    pub document_number: String,
    /// SHA-256 (64 hexadecimal digits) of the scan of the request. The scan
    /// stays with the representative, offline.
    pub request_sha256: String,
    pub note: Option<String>,
    /// When the request was received (default: now; never in the future).
    #[schema(format = DateTime)]
    pub received_at: Option<String>,
    /// What the paper names; each must exist.
    pub targets: Vec<HoldTargetInput>,
}

// ───────────────────────────── provisions ─────────────────────────────

/// One letter, reply or comment a paper names, and what of it to provide.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProvisionTargetDto {
    pub target_type: OriginTargetType,
    pub target_id: String,
    /// The sealed origin record(s) of the target (default `false`).
    pub origin: Option<bool>,
    /// The text: sealed for the bundle when the target still exists; for a
    /// deleted letter, the sealed copies kept of it (default `false`). Every
    /// ground that exports may carry it, `EMERGENCY` too.
    pub text: Option<bool>,
}

/// `POST /admin/requests/provisions`: a provision as the representative
/// enters it from the paper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateProvisionRequest {
    /// `WARRANT`, `COURT_APPROVED_REQUEST`, `COURT_ORDER` or `EMERGENCY`.
    /// `PRESERVATION` exports nothing (`ground`: `no_export`): record it as a
    /// preservation request instead. So does `SUBJECT_REQUEST` here: a
    /// person's own records are named by their numbers
    /// (`POST /admin/requests/own-records`).
    pub ground: DisclosureGround,
    pub agency: String,
    pub document_number: String,
    /// SHA-256 of the scan of the request. Required for every ground but
    /// `EMERGENCY` (such a request may come by telephone first).
    pub request_sha256: Option<String>,
    /// The period the paper names: a record made outside it is refused.
    #[schema(format = DateTime)]
    pub period_from: Option<String>,
    #[schema(format = DateTime)]
    pub period_to: Option<String>,
    pub note: Option<String>,
    /// Only what the paper names (at least one, each with `origin` or `text`).
    pub targets: Vec<ProvisionTargetDto>,
    /// From when the person may see the provision in "my records". Absent: at
    /// once for an emergency provision (unless `noticeReason` puts it off),
    /// and no date for the other grounds (hidden until the representative sets
    /// one).
    #[schema(format = DateTime)]
    pub notice_from: Option<String>,
    /// A secrecy duty hides the provision from the person whatever
    /// `noticeFrom` says (default `false`).
    pub secrecy: Option<bool>,
    /// Why telling the person is put off: required for an `EMERGENCY`
    /// provision that is not to be visible at once. The register keeps it.
    pub notice_reason: Option<String>,
}

/// `POST /admin/requests/own-records`: a person asked for their own sealed
/// records (`SUBJECT_REQUEST`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProvideOwnRecordsRequest {
    /// The record numbers the person quoted from "my records" (at least one,
    /// all of one person).
    pub records: Vec<String>,
    /// Also the text each record was made for, as far as it still exists
    /// (default `false`). A sealed copy of a deleted letter is its text.
    pub include_text: Option<bool>,
    /// The representative's own number for the request (one line).
    pub document_number: String,
    /// SHA-256 (64 hexadecimal digits) of the saved request. The request
    /// itself stays with the representative, offline.
    pub request_sha256: String,
    pub note: Option<String>,
}

/// One provision: a bundle that left the server on a paper. Neither the
/// bundle nor the scan of the paper is stored, only their SHA-256.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DisclosureCaseDto {
    pub id: String,
    pub ground: DisclosureGround,
    pub agency: String,
    pub document_number: String,
    #[schema(required = true)]
    pub request_sha256: Option<String>,
    #[schema(required = true, format = DateTime)]
    pub period_from: Option<String>,
    #[schema(required = true, format = DateTime)]
    pub period_to: Option<String>,
    #[schema(required = true)]
    pub note: Option<String>,
    /// SHA-256 of the bundle file that left the server.
    pub bundle_sha256: String,
    pub bundle_bytes: i64,
    /// Fingerprint of the server signing key that signed the manifest.
    #[schema(required = true)]
    pub signer: Option<String>,
    /// Fingerprints of the keys the text items were sealed to.
    pub recipients: Vec<String>,
    pub item_count: i64,
    /// The account that made the provision.
    pub staff_id: String,
    pub staff_login: String,
    /// When the bundle was made.
    #[schema(format = DateTime)]
    pub created_at: String,
    /// From when the person may see the provision; `null`: not until a date
    /// is set.
    #[schema(required = true, format = DateTime)]
    pub notice_from: Option<String>,
    /// A secrecy duty hides it from the person whatever `noticeFrom` says.
    pub secrecy: bool,
    /// Whether the person sees it in "my records" right now.
    pub visible_to_person: bool,
    /// SHA-256 of the scanned completion receipt, once it was filed.
    #[schema(required = true)]
    pub receipt_sha256: Option<String>,
    #[schema(required = true, format = DateTime)]
    pub receipt_at: Option<String>,
}

impl DisclosureCaseDto {
    pub fn from_case(case: &DisclosureCase, now: chrono::DateTime<chrono::Utc>) -> Self {
        Self {
            id: case.id.clone(),
            ground: case.ground,
            agency: case.agency.clone(),
            document_number: case.document_number.clone(),
            request_sha256: case.request_sha256.clone(),
            period_from: rfc3339_opt(case.period_from),
            period_to: rfc3339_opt(case.period_to),
            note: case.note.clone(),
            bundle_sha256: case.bundle_sha256.clone(),
            bundle_bytes: case.bundle_bytes,
            signer: case.signer.clone(),
            recipients: case.recipients.clone(),
            item_count: case.item_count,
            staff_id: case.staff_id.clone(),
            staff_login: case.staff_login.clone(),
            created_at: rfc3339(case.created_at),
            notice_from: rfc3339_opt(case.notice_from),
            secrecy: case.secrecy,
            visible_to_person: case.visible_to_person(now),
            receipt_sha256: case.receipt_sha256.clone(),
            receipt_at: rfc3339_opt(case.receipt_at),
        }
    }
}

/// One item of a provision: which sealed value left, never the value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DisclosureItemDto {
    pub id: String,
    pub ordinal: i64,
    pub kind: DisclosureItemKind,
    pub target_type: OriginTargetType,
    pub target_id: String,
    /// Whose record it is.
    pub user_id: String,
    /// The origin record id, the sealed copy id, or (text) the item id.
    pub record_id: String,
    /// SHA-256 of the sealed value the bundle carried.
    pub sealed_sha256: String,
}

impl DisclosureItemDto {
    pub fn from_item(item: &DisclosureItem) -> Self {
        Self {
            id: item.id.clone(),
            ordinal: item.ordinal,
            kind: item.kind,
            target_type: item.target_type,
            target_id: item.target_id.clone(),
            user_id: item.user_id.clone(),
            record_id: item.record_id.clone(),
            sealed_sha256: item.sealed_sha256.clone(),
        }
    }
}

/// `GET /admin/requests/provisions/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProvisionDetailResponse {
    pub provision: DisclosureCaseDto,
    pub items: Vec<DisclosureItemDto>,
    /// The reason the present notice state was given with, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice_reason: Option<String>,
}

/// `POST /admin/requests/provisions` (201, `Cache-Control: no-store`): what
/// was recorded and the bundle file, this once. The server keeps no copy of
/// the bundle. `Debug` shows the bundle's size only.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProvisionResponse {
    pub provision: DisclosureCaseDto,
    pub items: Vec<DisclosureItemDto>,
    /// The register entry written in the same transaction as the bundle.
    pub entry: RegisterEntryDto,
    /// The name to save the bundle under (`46hz-bundle-<id>.json`).
    pub bundle_file_name: String,
    /// The bundle file (`46hz-bundle-v1`, UTF-8 JSON), base64 (standard
    /// alphabet, padded). Decoded byte for byte it has the SHA-256
    /// `provision.bundleSha256`. Everything readable in it is the manifest;
    /// every item is sealed to the representative's key.
    pub bundle_base64: String,
}

impl std::fmt::Debug for ProvisionResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProvisionResponse")
            .field("provision", &self.provision.id)
            .field("items", &self.items.len())
            .field("entry", &self.entry.seq)
            .field("bundle_file_name", &self.bundle_file_name)
            .field("bundle_base64", &self.bundle_base64.len())
            .finish()
    }
}

/// `POST /admin/requests/provisions/{id}/receipt`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RecordReceiptRequest {
    /// SHA-256 (64 hexadecimal digits) of the scan of the completion receipt.
    pub receipt_sha256: String,
}

/// `PUT /admin/requests/provisions/{id}/notice`: the whole notice state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateNoticeRequest {
    /// From when the person may see the provision; `null` or absent: no date
    /// (hidden), and for an `EMERGENCY` provision without `noticeReason` and
    /// secrecy: from now on.
    #[schema(format = DateTime)]
    pub notice_from: Option<String>,
    /// A secrecy duty hides the provision whatever `noticeFrom` says.
    pub secrecy: bool,
    /// Why telling the person is put off (see `CreateProvisionRequest`).
    pub notice_reason: Option<String>,
}

// ───────────────────────────── the register ─────────────────────────────

/// One thing a register entry lists: an item that was provided (`kind` set)
/// or a target a preservation request names (`kind` absent).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RegisterItemDto {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<DisclosureItemKind>,
    pub target_type: HoldTargetType,
    pub target_id: String,
}

/// What a register entry records besides who, when and which request: only
/// the fields its kind is about are present. No address, and no text of any
/// letter.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RegisterPayloadDto {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agency: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ground: Option<DisclosureGround>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_number: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(format = DateTime)]
    pub period_from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(format = DateTime)]
    pub period_to: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<RegisterItemDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signer: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recipients: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(format = DateTime)]
    pub received_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(format = DateTime)]
    pub expires_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(format = DateTime)]
    pub notice_from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secrecy: Option<bool>,
    /// Why telling the person of an emergency provision was put off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl RegisterPayloadDto {
    pub fn from_payload(payload: RegisterPayload) -> Self {
        Self {
            agency: payload.agency,
            ground: payload.ground,
            document_number: payload.document_number,
            request_sha256: payload.request_sha256,
            period_from: payload.period_from,
            period_to: payload.period_to,
            items: payload
                .items
                .into_iter()
                .map(|item| RegisterItemDto {
                    kind: item.kind,
                    target_type: item.target_type,
                    target_id: item.target_id,
                })
                .collect(),
            bundle_sha256: payload.bundle_sha256,
            signer: payload.signer,
            recipients: payload.recipients,
            received_at: payload.received_at,
            expires_at: payload.expires_at,
            notice_from: payload.notice_from,
            notice_reason: payload.notice_reason,
            secrecy: payload.secrecy,
            receipt_sha256: payload.receipt_sha256,
            note: payload.note,
        }
    }
}

/// One entry of the disclosure register. The register is append-only: each
/// entry carries the SHA-256 of the one before it, and the database refuses
/// to change or delete one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RegisterEntryDto {
    /// Position in the register, from 1, without gaps.
    pub seq: i64,
    pub id: String,
    pub kind: RegisterEntryKind,
    /// The provision it belongs to, if any.
    #[schema(required = true)]
    pub case_id: Option<String>,
    /// The preservation request it belongs to, if any.
    #[schema(required = true)]
    pub hold_id: Option<String>,
    #[schema(format = DateTime)]
    pub created_at: String,
    /// The account that acted; `null` for an entry the system wrote (a
    /// preservation request that ran out).
    #[schema(required = true)]
    pub staff_id: Option<String>,
    #[schema(required = true)]
    pub staff_login: Option<String>,
    pub payload: RegisterPayloadDto,
    /// `entryHash` of the entry before this one (64 zeros for the first).
    pub prev_hash: String,
    pub entry_hash: String,
}

impl RegisterEntryDto {
    pub fn from_entry(entry: &RegisterEntry) -> Self {
        Self {
            seq: entry.seq,
            id: entry.id.clone(),
            kind: entry.kind,
            case_id: entry.case_id.clone(),
            hold_id: entry.hold_id.clone(),
            created_at: rfc3339(entry.created_at),
            staff_id: entry.staff_id.clone(),
            staff_login: entry.staff_login.clone(),
            // A payload that does not read back is shown empty; the chain
            // check still covers the stored text.
            payload: entry
                .parsed_payload()
                .map(RegisterPayloadDto::from_payload)
                .unwrap_or_default(),
            prev_hash: entry.prev_hash.clone(),
            entry_hash: entry.entry_hash.clone(),
        }
    }
}

/// The result of walking the whole register and checking every entry
/// continues the chain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RegisterVerificationDto {
    /// Every entry continues the chain.
    pub ok: bool,
    /// Entries that continue the chain, counted from the first.
    pub verified: i64,
    /// Position of the last entry that continues the chain (0: none).
    pub head_seq: i64,
    /// Its `entryHash` (64 zeros while the register is empty).
    pub head_hash: String,
    /// Position of the first entry that does not, if any.
    #[schema(required = true)]
    pub fault_seq: Option<i64>,
    /// What is wrong with it (no content of the entry).
    #[schema(required = true)]
    pub fault: Option<String>,
}

impl RegisterVerificationDto {
    pub fn from_verification(verification: &RegisterVerification) -> Self {
        Self {
            ok: verification.ok(),
            verified: verification.verified,
            head_seq: verification.head.seq,
            head_hash: verification.head.entry_hash.clone(),
            fault_seq: verification.fault_seq,
            fault: verification.fault.clone(),
        }
    }
}

/// `GET /admin/requests/register`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RegisterListResponse {
    /// Entries after `afterSeq`, oldest first.
    pub items: Vec<RegisterEntryDto>,
    /// Pass as `afterSeq` to read on; `null` when the list reached the end.
    #[schema(required = true)]
    pub next_after_seq: Option<i64>,
    /// The chain check of the whole register, made for this answer.
    pub verification: RegisterVerificationDto,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct RegisterQuery {
    /// Only entries with a greater `seq` (default 0: from the first).
    pub after_seq: Option<i64>,
    /// 1..=1000, default 200.
    pub limit: Option<u32>,
}

// ───────────────────────────── overview and report ─────────────────────────────

/// The live settings the requests screen works with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RequestsSettings {
    /// Live `preservationHoldDays`: how long a preservation request holds.
    pub preservation_hold_days: u32,
    /// Live `preservationExtensionDays`: what its one extension adds.
    pub preservation_extension_days: u32,
}

/// Input rules of the requests forms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RequestsLimits {
    /// Longest agency name and document number (one line each).
    pub text_max: usize,
    /// Longest note.
    pub note_max: usize,
    /// Most targets one request names.
    pub max_targets: usize,
}

impl Default for RequestsLimits {
    fn default() -> Self {
        Self {
            text_max: DISCLOSURE_TEXT_MAX,
            note_max: DISCLOSURE_NOTE_MAX,
            max_targets: DISCLOSURE_MAX_TARGETS,
        }
    }
}

/// The keys a bundle is signed with and its texts are sealed to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RequestsSealKeys {
    /// Fingerprint of the server signing key (it opens nothing).
    pub signer_fingerprint: String,
    /// Fingerprints of the representative's key(s).
    pub recipient_fingerprints: Vec<String>,
}

/// `GET /admin/requests`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RequestsOverviewResponse {
    /// Preservation requests, newest first, active and ended.
    pub holds: Vec<PreservationHoldDto>,
    /// Provisions, newest first.
    pub provisions: Vec<DisclosureCaseDto>,
    /// The chain check of the whole register, made for this answer.
    pub register: RegisterVerificationDto,
    pub settings: RequestsSettings,
    pub limits: RequestsLimits,
    /// The seal keys; `null` on a server without any (development only),
    /// which can make no provision.
    #[schema(required = true)]
    pub seal: Option<RequestsSealKeys>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct RequestsReportQuery {
    /// Start of the period, inclusive (RFC 3339).
    #[param(format = DateTime)]
    pub from: String,
    /// End of the period, exclusive (RFC 3339).
    #[param(format = DateTime)]
    pub to: String,
}

/// `GET /admin/requests/report`: counts for the half-yearly report over
/// `[from, to)`. No id and no content of any request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RequestsReportResponse {
    #[schema(format = DateTime)]
    pub from: String,
    #[schema(format = DateTime)]
    pub to: String,
    /// Register entries written in the period, per entry kind (every kind,
    /// zeros included).
    pub entries_by_kind: BTreeMap<String, i64>,
    /// Provisions made in the period, per ground (zeros included).
    pub provisions_by_ground: BTreeMap<String, i64>,
    /// Items provided in the period, per item kind (zeros included).
    pub items_by_kind: BTreeMap<String, i64>,
    /// How many different people the provided items belong to.
    pub people: i64,
    /// Preservation requests received in the period.
    pub preservation_requests: i64,
}

impl RequestsReportResponse {
    pub fn from_report(report: &DisclosureReport) -> Self {
        Self {
            from: rfc3339(report.from),
            to: rfc3339(report.to),
            entries_by_kind: report.entries_by_kind.clone(),
            provisions_by_ground: report.provisions_by_ground.clone(),
            items_by_kind: report.items_by_kind.clone(),
            people: report.people,
            preservation_requests: report.preservation_requests,
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono::{Duration, TimeZone, Utc};
    use hz_core::compliance::{REGISTER_GENESIS_HASH, RegisterHead, RegisterItem};

    use super::*;

    fn at(minutes: i64) -> chrono::DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 16, 3, 0, 0).unwrap() + Duration::minutes(minutes)
    }

    fn hold() -> PreservationHold {
        PreservationHold {
            id: "hold-1".into(),
            agency: "서울중앙지방검찰청".into(),
            document_number: "2026-보존-1".into(),
            request_sha256: Some("ab".repeat(32)),
            note: None,
            received_at: at(0),
            expires_at: at(0) + Duration::days(60),
            extended_at: None,
            released_at: None,
            end: None,
            staff_id: "acct-1".into(),
            staff_login: "lead".into(),
            created_at: at(1),
            items: vec![HoldItem::new(HoldTargetType::Letter, "letter-1")],
        }
    }

    fn case() -> DisclosureCase {
        DisclosureCase {
            id: "case-1".into(),
            ground: DisclosureGround::Emergency,
            agency: "경찰청".into(),
            document_number: "2026-긴급-7".into(),
            request_sha256: None,
            period_from: None,
            period_to: None,
            note: None,
            bundle_sha256: "cd".repeat(32),
            bundle_bytes: 4096,
            signer: Some("A".repeat(40)),
            recipients: vec!["B".repeat(40)],
            item_count: 1,
            staff_id: "acct-1".into(),
            staff_login: "lead".into(),
            created_at: at(0),
            notice_from: Some(at(0) + Duration::days(30)),
            secrecy: false,
            receipt_sha256: None,
            receipt_at: None,
        }
    }

    #[test]
    fn a_hold_says_whether_it_is_active_and_can_still_be_extended() {
        let active = PreservationHoldDto::from_hold(&hold());
        assert!(active.active && active.can_extend);
        let json = serde_json::to_value(&active).unwrap();
        assert_eq!(json["receivedAt"], "2026-11-16T03:00:00.000Z");
        assert_eq!(json["expiresAt"], "2027-01-15T03:00:00.000Z");
        assert_eq!(
            json["targets"],
            serde_json::json!([{"targetType": "LETTER", "targetId": "letter-1"}])
        );
        for null in ["note", "extendedAt", "releasedAt", "end"] {
            assert!(json[null].is_null() && json.get(null).is_some(), "{null}");
        }

        let extended = PreservationHoldDto::from_hold(&PreservationHold {
            extended_at: Some(at(5)),
            ..hold()
        });
        assert!(
            extended.active && !extended.can_extend,
            "one extension only"
        );

        let ended = PreservationHoldDto::from_hold(&PreservationHold {
            released_at: Some(at(9)),
            end: Some(HoldEnd::Released),
            ..hold()
        });
        assert!(!ended.active && !ended.can_extend);
        assert_eq!(serde_json::to_value(&ended).unwrap()["end"], "RELEASED");
    }

    #[test]
    fn a_provision_is_visible_to_the_person_only_from_its_notice_date_without_secrecy() {
        let before = DisclosureCaseDto::from_case(&case(), at(10));
        assert!(!before.visible_to_person);
        let after = DisclosureCaseDto::from_case(&case(), at(0) + Duration::days(30));
        assert!(after.visible_to_person);
        let secret = DisclosureCase {
            secrecy: true,
            ..case()
        };
        assert!(
            !DisclosureCaseDto::from_case(&secret, at(0) + Duration::days(400)).visible_to_person
        );
        let undated = DisclosureCase {
            notice_from: None,
            ..case()
        };
        assert!(
            !DisclosureCaseDto::from_case(&undated, at(0) + Duration::days(400)).visible_to_person
        );
        let json = serde_json::to_value(&before).unwrap();
        assert_eq!(json["ground"], "EMERGENCY");
        assert_eq!(json["bundleSha256"], "cd".repeat(32));
        assert_eq!(json["noticeFrom"], "2026-12-16T03:00:00.000Z");
        for null in ["requestSha256", "periodFrom", "periodTo", "receiptSha256"] {
            assert!(json[null].is_null() && json.get(null).is_some(), "{null}");
        }
    }

    #[test]
    fn a_register_entry_shows_its_payload_and_never_more_than_was_stored() {
        let payload = RegisterPayload {
            agency: Some("경찰청".into()),
            ground: Some(DisclosureGround::Emergency),
            document_number: Some("2026-긴급-7".into()),
            items: vec![RegisterItem {
                kind: Some(DisclosureItemKind::Origin),
                target_type: HoldTargetType::Letter,
                target_id: "letter-1".into(),
            }],
            bundle_sha256: Some("cd".repeat(32)),
            secrecy: Some(false),
            ..RegisterPayload::default()
        };
        let entry = RegisterEntry {
            seq: 1,
            id: "entry-1".into(),
            kind: RegisterEntryKind::Provision,
            case_id: Some("case-1".into()),
            hold_id: None,
            created_at: at(0),
            staff_id: Some("acct-1".into()),
            staff_login: Some("lead".into()),
            payload: payload.to_json(),
            prev_hash: REGISTER_GENESIS_HASH.into(),
            entry_hash: "ef".repeat(32),
        };
        let json = serde_json::to_value(RegisterEntryDto::from_entry(&entry)).unwrap();
        assert_eq!(json["seq"], 1);
        assert_eq!(json["kind"], "PROVISION");
        assert_eq!(json["caseId"], "case-1");
        assert!(json["holdId"].is_null());
        assert_eq!(
            json["payload"],
            serde_json::json!({
                "agency": "경찰청",
                "ground": "EMERGENCY",
                "documentNumber": "2026-긴급-7",
                "items": [{"kind": "ORIGIN", "targetType": "LETTER", "targetId": "letter-1"}],
                "bundleSha256": "cd".repeat(32),
                "secrecy": false
            })
        );
        assert_eq!(json["prevHash"], REGISTER_GENESIS_HASH);

        // A stored text that is not a payload is shown empty, not as an error.
        let odd = RegisterEntry {
            payload: "not json".into(),
            ..entry
        };
        let json = serde_json::to_value(RegisterEntryDto::from_entry(&odd)).unwrap();
        assert_eq!(json["payload"], serde_json::json!({}));
    }

    #[test]
    fn a_verification_names_the_head_and_the_first_fault() {
        let fine = RegisterVerification {
            verified: 3,
            head: RegisterHead {
                seq: 3,
                entry_hash: "aa".repeat(32),
            },
            fault_seq: None,
            fault: None,
        };
        let json = serde_json::to_value(RegisterVerificationDto::from_verification(&fine)).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "ok": true,
                "verified": 3,
                "headSeq": 3,
                "headHash": "aa".repeat(32),
                "faultSeq": null,
                "fault": null
            })
        );
        let broken = RegisterVerification {
            verified: 1,
            head: RegisterHead {
                seq: 1,
                entry_hash: "aa".repeat(32),
            },
            fault_seq: Some(2),
            fault: Some("entry 2 was changed after it was written".into()),
        };
        let dto = RegisterVerificationDto::from_verification(&broken);
        assert!(!dto.ok);
        assert_eq!(dto.fault_seq, Some(2));
    }

    #[test]
    fn a_provision_response_never_debug_prints_the_bundle() {
        let response = ProvisionResponse {
            provision: DisclosureCaseDto::from_case(&case(), at(0)),
            items: Vec::new(),
            entry: RegisterEntryDto::from_entry(&RegisterEntry {
                seq: 4,
                id: "entry-4".into(),
                kind: RegisterEntryKind::Provision,
                case_id: Some("case-1".into()),
                hold_id: None,
                created_at: at(0),
                staff_id: Some("acct-1".into()),
                staff_login: Some("lead".into()),
                payload: "{}".into(),
                prev_hash: REGISTER_GENESIS_HASH.into(),
                entry_hash: "ef".repeat(32),
            }),
            bundle_file_name: "46hz-bundle-case-1.json".into(),
            bundle_base64: "YnVuZGxlLW1hcmtlcg==".into(),
        };
        let printed = format!("{response:?} {response:#?}");
        assert!(!printed.contains("YnVuZGxl"), "{printed}");
        assert!(printed.contains("case-1") && printed.contains("46hz-bundle-case-1.json"));
        assert_eq!(RequestsLimits::default().text_max, DISCLOSURE_TEXT_MAX);
    }
}
