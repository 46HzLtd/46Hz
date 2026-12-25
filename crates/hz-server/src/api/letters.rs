//! Author-side letter DTOs (spec-api §5, §7.1–§7.9).
//!
//! Masking (`hz_core::routing::should_mask_letter_content`) applies to every
//! viewer including the author: masked letters carry `processedText: null`
//! (and `rawText: null`), no replies and no comments. The one exception is
//! the author of a counselor-pool letter, who always gets its delivered
//! counselor replies (`ReplyView::visible`). Other users' ids are never
//! serialized; ownership is expressed with `isMine` / `canDelete`.

use hz_core::ai::AiMode;
use hz_core::lease::RESONANCE_NODE_LABELS;
use hz_core::routing::{should_mask_letter_content, should_show_support_resources};
use hz_core::{Letter, LetterPool, LetterStatus, MaskState, ReplyStatus, ReplyType, RiskLevel};
use hz_storage::{DetailComment, DetailReply, LetterPreview, ReceivedReply, SentReply};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::translations::ContentTranslationView;
use super::{rfc3339, rfc3339_opt};

/// A DRAFT as shown on the review screen (author only).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LetterDraft {
    pub id: String,
    #[serde(serialize_with = "super::text_lines")]
    pub raw_text: String,
    #[serde(serialize_with = "super::text_lines")]
    pub processed_text: String,
    pub emotion_tags: Vec<String>,
    pub situation_tags: Vec<String>,
    pub desired_reply_type: ReplyType,
    pub risk_level: RiskLevel,
    /// Always `DRAFT`.
    pub status: LetterStatus,
    pub language: String,
    pub max_replies: i32,
    #[schema(format = DateTime)]
    pub created_at: String,
    /// `riskLevel` is HIGH or BLOCKED: confirming routes to crisis support.
    pub safety_routed: bool,
    /// Only in the `POST /letters/preview` response (never persisted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub analysis: Option<DraftAnalysis>,
    /// Stage 1 local PII masking state (`FULL` or `PENDING` when the local
    /// model was temporarily unavailable). Absent from older servers (`FULL`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask_state: Option<MaskState>,
    /// Cached Korean translation of `processedText` for non-Korean drafts
    /// (generated after Stage 1+2 masking so authors & Korean staff can review
    /// the Korean text with a dropdown for the original). Absent for Korean
    /// drafts or when translation is disabled/unavailable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub korean_translation: Option<ContentTranslationView>,
}

impl LetterDraft {
    pub fn from_letter(letter: &Letter, analysis: Option<DraftAnalysis>) -> Self {
        Self {
            id: letter.id.clone(),
            raw_text: letter.raw_text.clone(),
            processed_text: letter.processed_text.clone(),
            emotion_tags: letter.emotion_tags.clone(),
            situation_tags: letter.situation_tags.clone(),
            desired_reply_type: letter.desired_reply_type,
            risk_level: letter.risk_level,
            status: letter.status,
            language: letter.language.clone(),
            max_replies: letter.max_replies,
            created_at: rfc3339(letter.created_at),
            safety_routed: should_show_support_resources(letter.risk_level),
            analysis,
            mask_state: Some(letter.mask_state),
            korean_translation: None,
        }
    }
}

/// AI screening of a fresh draft (preview response only).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DraftAnalysis {
    pub risk: DraftRisk,
    pub anonymization: DraftAnonymization,
    /// `OFFLINE_FALLBACK` ⇒ the letter is held for human review.
    pub ai_mode: AiMode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DraftRisk {
    pub level: RiskLevel,
    pub reasons: Vec<String>,
    pub peer_safe: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub support_message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DraftAnonymization {
    /// The author's own terms that were replaced in `processedText`.
    pub flagged_terms: Vec<String>,
}

/// `POST /letters/preview`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PreviewRequest {
    /// Trimmed, 40..=4000 UTF-16 units.
    pub raw_text: String,
    /// `ko_KR` | `en_US` | `zh_CN` (`debug` for ADMIN staff); defaults to the request locale.
    pub language: Option<String>,
}

/// `POST /letters` (confirm a DRAFT).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmRequest {
    pub letter_id: String,
    /// Trimmed, 20..=4000 UTF-16 units. Edited text is re-screened (risk only escalates).
    pub processed_text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmedLetter {
    pub id: String,
    pub status: LetterStatus,
    pub risk_level: RiskLevel,
    #[serde(serialize_with = "super::text_lines")]
    pub processed_text: String,
    /// Later reads hide this letter's text (as `masked` on inbox cards and the
    /// letter page), so clients must not keep a copy of it.
    pub masked: bool,
    /// `COUNSELOR` for someone aged 14 to 17: a counselor will answer it
    /// (it may take longer), never a peer. Absent from older servers (`PEER`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool: Option<LetterPool>,
    /// Stage 1 local PII masking state (`FULL` or `PENDING`). Absent from
    /// older servers (`FULL`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask_state: Option<MaskState>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmResponse {
    pub letter: ConfirmedLetter,
    /// HIGH/BLOCKED: navigate to `/support-resources?routed=1`.
    pub routed_to_support: bool,
    /// The author edited the text, so it was anonymized and screened again.
    pub reprocessed: bool,
}

/// One of the caller's own letters (inbox card).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct InboxLetter {
    pub id: String,
    /// `null` when `masked`.
    #[schema(required = true)]
    #[serde(serialize_with = "super::opt_text_lines")]
    pub processed_text: Option<String>,
    pub masked: bool,
    pub emotion_tags: Vec<String>,
    pub situation_tags: Vec<String>,
    pub desired_reply_type: ReplyType,
    pub risk_level: RiskLevel,
    pub status: LetterStatus,
    pub max_replies: i32,
    /// APPROVED replies already delivered (`deliveredAt <= now`).
    pub reply_count: i64,
    #[schema(format = DateTime)]
    pub created_at: String,
    /// `COUNSELOR`: counselors answer it (no peer resonance). Absent from
    /// older servers (`PEER`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool: Option<LetterPool>,
    /// Stage 1 local PII masking state (`FULL` or `PENDING`). When `PENDING`,
    /// `processedText` is `null` until local PII masking finishes. Absent from
    /// older servers (`FULL`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask_state: Option<MaskState>,
}

impl InboxLetter {
    pub fn from_preview(p: &LetterPreview) -> Self {
        let masked = should_mask_letter_content(p.status, p.risk_level);
        let pending_masking = p.mask_state == MaskState::Pending;
        Self {
            id: p.id.clone(),
            processed_text: (!masked && !pending_masking).then(|| p.processed_text.clone()),
            masked,
            emotion_tags: p.emotion_tags.clone(),
            situation_tags: p.situation_tags.clone(),
            desired_reply_type: p.desired_reply_type,
            risk_level: p.risk_level,
            status: p.status,
            max_replies: p.max_replies,
            reply_count: p.delivered_reply_count,
            created_at: rfc3339(p.created_at),
            pool: Some(p.pool),
            mask_state: Some(p.mask_state),
        }
    }
}

/// A reply the caller wrote.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SentReplyDto {
    pub id: String,
    pub letter_id: String,
    pub status: ReplyStatus,
    #[serde(serialize_with = "super::text_lines")]
    pub coached_text: String,
    #[schema(format = DateTime)]
    pub created_at: String,
    pub letter_desired_reply_type: ReplyType,
    /// Stage 1 local PII masking state (`FULL` or `PENDING`). Absent from
    /// older servers (`FULL`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask_state: Option<MaskState>,
}

impl SentReplyDto {
    pub fn from_row(r: &SentReply) -> Self {
        Self {
            id: r.id.clone(),
            letter_id: r.letter_id.clone(),
            status: r.status,
            coached_text: r.coached_text.clone(),
            created_at: rfc3339(r.created_at),
            letter_desired_reply_type: r.letter_desired_reply_type,
            mask_state: Some(r.mask_state),
        }
    }
}

/// A delivered reply to one of the caller's letters (keepsake vault).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReceivedReplyDto {
    pub id: String,
    pub letter_id: String,
    #[serde(serialize_with = "super::text_lines")]
    pub coached_text: String,
    #[schema(format = DateTime)]
    pub delivered_at: String,
    #[schema(format = DateTime)]
    pub created_at: String,
    pub feedback_given: bool,
    /// Written by a counselor (an answer to a letter of the counselor pool).
    /// Absent from older servers, which means `false`.
    #[serde(default)]
    pub from_counselor: bool,
    /// Auto-cached translation of this reply into the letter author's language
    /// when the reply was written in another language. Absent when already in
    /// the author's language or unavailable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_translation: Option<ContentTranslationView>,
}

impl ReceivedReplyDto {
    pub fn from_row(r: &ReceivedReply) -> Self {
        Self {
            id: r.id.clone(),
            letter_id: r.letter_id.clone(),
            coached_text: r.coached_text.clone(),
            delivered_at: rfc3339(r.delivered_at),
            created_at: rfc3339(r.created_at),
            feedback_given: r.feedback_given,
            from_counselor: r.from_counselor,
            auto_translation: None,
        }
    }
}

/// `GET /letters/inbox`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct InboxResponse {
    /// Every own letter (all statuses incl. DRAFT), newest first.
    pub letters: Vec<InboxLetter>,
    pub sent_replies: Vec<SentReplyDto>,
    pub received_replies: Vec<ReceivedReplyDto>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct InboxQuery {
    /// 1..=500, default 10 (servers before 2026-12-25: at most 50).
    pub sent_limit: Option<u32>,
    /// 1..=50, default 10.
    pub received_limit: Option<u32>,
}

/// Resonance meter of a letter (live harmonic caps).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ResonanceState {
    /// Visible replies (delivered APPROVED ones plus the viewer's own).
    pub current: i64,
    pub max: i32,
    /// `max >= expandedMaxReplies` (live).
    pub expanded: bool,
    pub fulfilled: bool,
    /// The viewer is the author, the letter is not masked and it is below the
    /// expanded harmonic.
    pub can_expand: bool,
    pub default_max_replies: i32,
    pub expanded_max_replies: i32,
    /// Schumann node labels for nodes `1..=min(max, 15)`.
    pub node_labels: Vec<String>,
}

impl ResonanceState {
    pub fn new(
        current: i64,
        max: i32,
        may_expand: bool,
        default_max_replies: i32,
        expanded_max_replies: i32,
    ) -> Self {
        let nodes = usize::try_from(max)
            .unwrap_or(0)
            .min(RESONANCE_NODE_LABELS.len());
        Self {
            current,
            max,
            expanded: max >= expanded_max_replies,
            fulfilled: current >= i64::from(max),
            can_expand: may_expand && max < expanded_max_replies,
            default_max_replies,
            expanded_max_replies,
            node_labels: RESONANCE_NODE_LABELS[..nodes]
                .iter()
                .map(|l| (*l).to_owned())
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReplyView {
    pub id: String,
    /// Written by the viewer.
    pub is_mine: bool,
    pub status: ReplyStatus,
    #[serde(serialize_with = "super::text_lines")]
    pub coached_text: String,
    #[schema(format = DateTime)]
    pub created_at: String,
    #[schema(format = DateTime, required = true)]
    pub delivered_at: Option<String>,
    /// The viewer (letter author) already left feedback.
    pub feedback_given: bool,
    /// The viewer (letter author) already submitted an anonymous satisfaction score. Absent from older servers.
    #[serde(default)]
    pub satisfaction_given: bool,
    /// Written by a counselor. Absent from older servers, which means `false`.
    #[serde(default)]
    pub from_counselor: bool,
    /// Stage 1 local PII masking state (`FULL` or `PENDING`). Absent from
    /// older servers (`FULL`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask_state: Option<MaskState>,
    /// Auto-cached translation into the letter author's language (populated ONLY
    /// for the letter author on replies written in another language).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_translation: Option<ContentTranslationView>,
}

impl ReplyView {
    pub fn from_detail(r: &DetailReply) -> Self {
        Self {
            id: r.id.clone(),
            is_mine: r.is_mine,
            status: r.status,
            coached_text: r.coached_text.clone(),
            created_at: rfc3339(r.created_at),
            delivered_at: rfc3339_opt(r.delivered_at),
            feedback_given: r.feedback_given,
            satisfaction_given: r.satisfaction_given,
            from_counselor: r.from_counselor,
            mask_state: Some(r.mask_state),
            auto_translation: None,
        }
    }

    /// The replies `GET /letters/{id}` shows. A masked letter shows none, with
    /// one exception: the author of a counselor-pool letter always reads its
    /// delivered counselor replies, so someone aged 14 to 17 whose letter is
    /// held as SENSITIVE (every letter while no AI is set up) or routed to
    /// support still gets the counselor's answer. Peers' replies keep the
    /// masking rule, and the letter's own text stays masked. Counselors answer
    /// the author alone: nobody else ever reads their replies (storage serves
    /// a counselor-pool letter to its author only; this holds regardless).
    pub fn visible(
        replies: &[DetailReply],
        masked: bool,
        pool: LetterPool,
        viewer_is_author: bool,
    ) -> Vec<Self> {
        if !masked {
            return replies
                .iter()
                .filter(|r| viewer_is_author || !r.from_counselor)
                .map(Self::from_detail)
                .collect();
        }
        if !(viewer_is_author && pool == LetterPool::Counselor) {
            return Vec::new();
        }
        // For its author `letter_detail` lists only APPROVED, delivered
        // replies; the status is checked again so nothing else slips through.
        replies
            .iter()
            .filter(|r| r.from_counselor && !r.is_mine && r.status == ReplyStatus::Approved)
            .map(Self::from_detail)
            .collect()
    }
}

/// A passage comment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CommentView {
    pub id: String,
    pub is_mine: bool,
    /// Comment author or letter author.
    pub can_delete: bool,
    #[serde(serialize_with = "super::text_lines")]
    pub selected_text: String,
    #[serde(serialize_with = "super::text_lines")]
    pub content: String,
    #[schema(format = DateTime)]
    pub created_at: String,
    /// Stage 1 local PII masking state (`FULL` or `PENDING`). Absent from
    /// older servers (`FULL`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask_state: Option<MaskState>,
}

impl CommentView {
    pub fn from_detail(c: &DetailComment) -> Self {
        Self {
            id: c.id.clone(),
            is_mine: c.is_mine,
            can_delete: c.can_delete,
            selected_text: c.selected_text.clone(),
            content: c.content.clone(),
            created_at: rfc3339(c.created_at),
            mask_state: Some(c.mask_state),
        }
    }
}

/// `GET /letters/{id}` (author, or a responder who replied in any status).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LetterDetailResponse {
    pub id: String,
    pub is_author: bool,
    pub status: LetterStatus,
    pub risk_level: RiskLevel,
    pub desired_reply_type: ReplyType,
    pub emotion_tags: Vec<String>,
    pub situation_tags: Vec<String>,
    pub language: String,
    pub max_replies: i32,
    #[schema(format = DateTime)]
    pub created_at: String,
    /// Peer-visible from (APPROVED letters; the Schumann delay).
    #[schema(format = DateTime)]
    pub available_at: String,
    pub masked: bool,
    /// Author only. `COUNSELOR`: counselors answer it, there is no peer
    /// resonance to expand (`resonance.canExpand` is false); nobody but its
    /// author is ever served such a letter. Absent for a responder and from
    /// older servers (`PEER`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool: Option<LetterPool>,
    /// `null` when masked.
    #[schema(required = true)]
    #[serde(serialize_with = "super::opt_text_lines")]
    pub processed_text: Option<String>,
    /// Author only, `null` when masked.
    #[schema(required = true)]
    #[serde(serialize_with = "super::opt_text_lines")]
    pub raw_text: Option<String>,
    pub resonance: ResonanceState,
    /// Newest first. Empty when masked, except that the author of a
    /// counselor-pool letter (`pool` `COUNSELOR`) always gets its delivered
    /// counselor replies (`fromCounselor`); peers' replies stay hidden.
    pub replies: Vec<ReplyView>,
    /// Empty when masked. Oldest first.
    pub comments: Vec<CommentView>,
    /// Author only: `true` when deleting this troubling letter retains a
    /// sealed backup copy until `retainedUntil`. Absent for peer responders.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retained_on_delete: Option<bool>,
    /// Author only: scheduled expiry (`troublingSince + troublingRetentionMonths`,
    /// RFC 3339 UTC) when `retainedOnDelete` is `true`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(format = DateTime)]
    pub retained_until: Option<String>,
    /// Author only: administrator-configured retention appeal contact when
    /// `retainedOnDelete` is `true` and the setting is non-blank.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appeal_contact: Option<String>,
    /// Stage 1 local PII masking state (`FULL` or `PENDING`). When `PENDING`,
    /// `processedText` and `rawText` are `null` until local PII masking finishes.
    /// Absent from older servers (`FULL`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask_state: Option<MaskState>,
}

/// `PATCH /letters/{id}/reply-type`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReplyTypeRequest {
    pub desired_reply_type: ReplyType,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReplyTypeResponse {
    pub letter_id: String,
    pub desired_reply_type: ReplyType,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ExpandResponse {
    pub letter_id: String,
    pub max_replies: i32,
    pub changed: bool,
}

#[cfg(test)]
mod tests {
    use chrono::DateTime;

    use super::*;

    fn reply(id: &str, from_counselor: bool, is_mine: bool, status: ReplyStatus) -> DetailReply {
        DetailReply {
            id: id.to_owned(),
            coached_text: format!("text of {id}"),
            status,
            created_at: DateTime::UNIX_EPOCH,
            delivered_at: Some(DateTime::UNIX_EPOCH),
            is_mine,
            feedback_given: false,
            satisfaction_given: false,
            from_counselor,
            mask_state: MaskState::Full,
        }
    }

    fn ids(views: &[ReplyView]) -> Vec<&str> {
        views.iter().map(|v| v.id.as_str()).collect()
    }

    #[test]
    fn an_open_letter_shows_its_author_every_reply_and_others_no_counselor_reply() {
        let replies = [
            reply("peer", false, false, ReplyStatus::Approved),
            reply("counselor", true, false, ReplyStatus::Approved),
        ];
        for pool in [LetterPool::Peer, LetterPool::Counselor] {
            let shown = ReplyView::visible(&replies, false, pool, true);
            assert_eq!(ids(&shown), ["peer", "counselor"], "{pool:?}");
            let shown = ReplyView::visible(&replies, false, pool, false);
            assert_eq!(ids(&shown), ["peer"], "{pool:?}: a responder");
        }
    }

    #[test]
    fn a_masked_counselor_pool_letter_shows_its_author_the_counselor_replies_only() {
        let replies = [
            reply("counselor", true, false, ReplyStatus::Approved),
            reply("peer", false, false, ReplyStatus::Approved),
            reply("held", true, false, ReplyStatus::Pending),
        ];
        let shown = ReplyView::visible(&replies, true, LetterPool::Counselor, true);
        assert_eq!(ids(&shown), ["counselor"]);
        assert!(shown[0].from_counselor);
    }

    #[test]
    fn a_masked_letter_shows_nothing_to_anyone_else() {
        let replies = [
            reply("counselor", true, false, ReplyStatus::Approved),
            reply("peer", false, false, ReplyStatus::Approved),
            reply("mine", false, true, ReplyStatus::Approved),
        ];
        // A peer letter keeps today's rule, and so does a responder (not the
        // author) on a counselor-pool letter.
        assert!(ReplyView::visible(&replies, true, LetterPool::Peer, true).is_empty());
        assert!(ReplyView::visible(&replies, true, LetterPool::Counselor, false).is_empty());
    }
}
