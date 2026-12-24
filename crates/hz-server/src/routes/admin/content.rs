//! Staff letter / reply queues and details (spec-api §7.22–§7.24). ADMIN |
//! MODERATOR (a COUNSELOR gets `403`); views are never masked.
//!
//! List filters: `pool` (letters: `PEER` by default, `COUNSELOR` for the
//! letters of people aged 14 to 17), `status` (`ALL` = none), `risk`, `filter=today`
//! (letters also `unreviewed` and `withheld`),
//! `tag` (letters, lower-cased emotion tag), `date=YYYY-MM-DD` (local day),
//! `sort=asc|attention`, `page` (1-based), `pageSize` (1..100, default 50), `month`
//! (calendar) and `tz`. Unknown enum values and zones are `422`; malformed
//! `date` / `month` / `page` are ignored and the effective values echoed in
//! `appliedFilters` (v0.2.2 parity).

use std::collections::BTreeMap;

use axum::extract::State;
use axum::http::Uri;
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, NaiveDate, Utc};
use chrono_tz::Tz;
use hz_core::moderation::{can_transition_letter, can_transition_reply};
use hz_core::settings::FieldError;
use hz_core::{LetterPool, LetterStatus, MaskState, ReplyStatus, RiskLevel, TranslationTargetType};
use hz_storage::{AdminLetterQuery, AdminListOrder, AdminReplyQuery, LetterAttention};
use utoipa::OpenApi;

use crate::access_log::TrackedAccess;
use crate::api::admin::{
    AdminLetterDetail, AdminLetterItem, AdminLetterListResponse, AdminLetterQueryParams,
    AdminReplyDetail, AdminReplyItem, AdminReplyListResponse, AdminReplyQueryParams,
    AppliedLetterFilters, AppliedReplyFilters, LetterStatusCounts, ReplyStatusCounts,
};
use crate::api::common::ErrorBody;
use crate::api::{rfc3339, rfc3339_opt};
use crate::auth::Moderator;
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiPath, query_pairs};
use crate::routes::admin::calendar::{
    Month, date_key, day_window, default_time_zone, letter_calendar, month_param, parse_date,
    parse_zone, reply_calendar, today_start,
};
use crate::routes::admin::total_pages;
use crate::routes::letters::query_u32;
use crate::state::AppState;

pub const PAGE_SIZE_DEFAULT: u32 = 50;
pub const PAGE_SIZE_MAX: u32 = 100;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/admin/letters", get(list_letters))
        .route("/api/v1/admin/letters/{id}", get(letter_detail))
        .route("/api/v1/admin/replies", get(list_replies))
        .route("/api/v1/admin/replies/{id}", get(reply_detail))
}

/// `KEY` or `ALL`/blank (no filter); unknown values are `enum`.
pub(crate) fn enum_param<E>(
    pairs: &BTreeMap<String, String>,
    key: &str,
    parse: impl Fn(&str) -> Option<E>,
    errors: &mut Vec<FieldError>,
) -> Option<E> {
    let raw = pairs.get(key)?.trim();
    if raw.is_empty() || raw.eq_ignore_ascii_case("ALL") {
        return None;
    }
    let parsed = parse(&raw.to_ascii_uppercase());
    if parsed.is_none() {
        errors.push(FieldError::new(key, "enum"));
    }
    parsed
}

/// `pool`: `PEER` (also when absent or blank) or `COUNSELOR`, any case;
/// anything else (`ALL` included: the two pools are never listed together)
/// is `enum`.
pub(crate) fn pool_param(
    pairs: &BTreeMap<String, String>,
    errors: &mut Vec<FieldError>,
) -> LetterPool {
    match pairs
        .get("pool")
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())
    {
        None => LetterPool::Peer,
        Some(raw) => LetterPool::parse(&raw.to_ascii_uppercase()).unwrap_or_else(|| {
            errors.push(FieldError::new("pool", "enum"));
            LetterPool::Peer
        }),
    }
}

/// `filter` of the letter list, besides `today` (any case; an unknown value is
/// no filter, as before).
fn attention_param(pairs: &BTreeMap<String, String>) -> Option<LetterAttention> {
    let raw = pairs.get("filter")?.trim();
    [LetterAttention::Unreviewed, LetterAttention::Withheld]
        .into_iter()
        .find(|a| raw.eq_ignore_ascii_case(attention_key(*a)))
}

const fn attention_key(attention: LetterAttention) -> &'static str {
    match attention {
        LetterAttention::Unreviewed => "unreviewed",
        LetterAttention::Withheld => "withheld",
    }
}

/// `sort`: `attention` or `asc`, any case; anything else is newest first.
fn order_param(pairs: &BTreeMap<String, String>) -> AdminListOrder {
    match pairs.get("sort").map(|s| s.trim().to_ascii_lowercase()) {
        Some(s) if s == "attention" => AdminListOrder::AttentionFirst,
        Some(s) if s == "asc" => AdminListOrder::OldestFirst,
        _ => AdminListOrder::NewestFirst,
    }
}

/// The filters every staff list shares.
#[derive(Debug, Clone)]
struct ListWindow {
    tz: Tz,
    today: bool,
    date: Option<NaiveDate>,
    created_from: Option<DateTime<Utc>>,
    created_to: Option<DateTime<Utc>>,
    order: AdminListOrder,
    page: u32,
    page_size: u32,
    month: Month,
}

impl ListWindow {
    fn parse(
        pairs: &BTreeMap<String, String>,
        now: DateTime<Utc>,
        errors: &mut Vec<FieldError>,
    ) -> Self {
        let tz = match pairs.get("tz").map(|v| v.trim()).filter(|v| !v.is_empty()) {
            None => default_time_zone(),
            Some(v) => parse_zone(v).unwrap_or_else(|| {
                errors.push(FieldError::new("tz", "timezone"));
                default_time_zone()
            }),
        };
        let today = pairs
            .get("filter")
            .is_some_and(|f| f.trim().eq_ignore_ascii_case("today"));
        let date = pairs.get("date").and_then(|d| parse_date(d));
        let today_from = today.then(|| today_start(tz, now));
        let (day_from, day_to) = date.map(|d| day_window(tz, d)).unzip();
        let created_from = [today_from, day_from].into_iter().flatten().max();
        let page = pairs
            .get("page")
            .and_then(|p| p.trim().parse::<u32>().ok())
            .filter(|p| *p >= 1)
            .unwrap_or(1);
        let page_size = query_u32(
            pairs,
            "pageSize",
            PAGE_SIZE_DEFAULT,
            (1, PAGE_SIZE_MAX),
            errors,
        );
        let month = month_param(pairs.get("month"), tz, now);
        Self {
            tz,
            today,
            date,
            created_from,
            created_to: day_to,
            order: order_param(pairs),
            page,
            page_size,
            month,
        }
    }

    fn sort(&self) -> String {
        match self.order {
            AdminListOrder::AttentionFirst => "attention",
            AdminListOrder::OldestFirst => "asc",
            AdminListOrder::NewestFirst => "desc",
        }
        .to_owned()
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/letters",
    tag = "admin",
    operation_id = "listAdminLetters",
    params(AdminLetterQueryParams),
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Filtered page, status counts and the month calendar", body = AdminLetterListResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`pool` / `status` / `risk` enum, `pageSize` range_1_100, `tz` timezone)", body = ErrorBody)
    )
)]
pub async fn list_letters(
    Moderator(_staff): Moderator,
    State(state): State<AppState>,
    uri: Uri,
) -> ApiResult<Json<AdminLetterListResponse>> {
    let pairs = query_pairs(uri.query());
    let mut errors = Vec::new();
    let pool = pool_param(&pairs, &mut errors);
    let status = enum_param(&pairs, "status", LetterStatus::parse, &mut errors);
    let risk = enum_param(&pairs, "risk", RiskLevel::parse, &mut errors);
    let tag = pairs
        .get("tag")
        .map(|t| t.trim().to_lowercase())
        .filter(|t| !t.is_empty());
    let attention = attention_param(&pairs);
    let window = ListWindow::parse(&pairs, state.now(), &mut errors);
    if !errors.is_empty() {
        return Err(ApiError::validation(errors));
    }
    let (page, calendar) = tokio::try_join!(
        async {
            state
                .storage
                .admin_list_letters(AdminLetterQuery {
                    attention,
                    pool: Some(pool),
                    status,
                    risk_level: risk,
                    emotion_tag: tag.clone(),
                    created_from: window.created_from,
                    created_to: window.created_to,
                    order: window.order,
                    page: window.page - 1,
                    page_size: window.page_size,
                })
                .await
                .map_err(ApiError::from)
        },
        letter_calendar(state.storage.as_ref(), window.tz, window.month, pool),
    )?;
    let counts = LetterStatusCounts::from_map(&page.status_counts);
    Ok(Json(AdminLetterListResponse {
        total_count: counts.all,
        status_counts: counts,
        filtered_count: page.total_filtered,
        page: window.page,
        page_size: window.page_size,
        total_pages: total_pages(page.total_filtered, window.page_size),
        applied_filters: AppliedLetterFilters {
            status,
            risk,
            today: window.today,
            tag,
            date: window.date.map(date_key),
            attention: attention.map(|a| attention_key(a).to_owned()),
            sort: window.sort(),
            month: window.month.key(),
            time_zone: window.tz.name().to_owned(),
            pool: Some(pool),
        },
        items: page.rows.iter().map(AdminLetterItem::from_row).collect(),
        calendar,
    }))
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/letters/{id}",
    tag = "admin",
    operation_id = "getAdminLetter",
    params(("id" = String, Path, description = "Letter id")),
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "The full letter (masked original and processed text) and its legal next statuses", body = AdminLetterDetail),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN", body = ErrorBody),
        (status = 404, description = "NOT_FOUND", body = ErrorBody)
    )
)]
pub async fn letter_detail(
    Moderator(_staff): Moderator,
    State(state): State<AppState>,
    tracked: TrackedAccess,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Json<AdminLetterDetail>> {
    let detail = state
        .storage
        .admin_letter_detail(&id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let l = &detail.letter;
    tracked.set_target("LETTER", Some(&l.id), Some(&l.author_id));
    let korean_translation = crate::translations::load_cached_view(
        &state,
        TranslationTargetType::Letter,
        &l.id,
        "ko_KR",
        &l.processed_text,
        l.mask_state,
    )
    .await;
    Ok(Json(AdminLetterDetail {
        id: l.id.clone(),
        author_handle: detail.author_handle.clone(),
        author_trust_score: detail.author_trust_score,
        raw_text: l.raw_text.clone(),
        processed_text: l.processed_text.clone(),
        emotion_tags: l.emotion_tags.clone(),
        situation_tags: l.situation_tags.clone(),
        desired_reply_type: l.desired_reply_type,
        risk_level: l.risk_level,
        status: l.status,
        language: l.language.clone(),
        max_replies: l.max_replies,
        reply_count: detail.total_reply_count,
        created_at: rfc3339(l.created_at),
        updated_at: rfc3339(l.updated_at),
        available_at: rfc3339(l.available_at),
        dispatched_at: rfc3339_opt(l.dispatched_at),
        allowed_status_transitions: LetterStatus::ALL
            .iter()
            .copied()
            .filter(|to| can_transition_letter(l.status, *to))
            .collect(),
        korean_translation,
        pool: Some(l.pool),
        needs_review: Some(detail.needs_review),
    }))
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/replies",
    tag = "admin",
    operation_id = "listAdminReplies",
    params(AdminReplyQueryParams),
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Filtered page, status counts and the month calendar", body = AdminReplyListResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`status` / `risk` enum, `pageSize` range_1_100, `tz` timezone)", body = ErrorBody)
    )
)]
pub async fn list_replies(
    Moderator(_staff): Moderator,
    State(state): State<AppState>,
    uri: Uri,
) -> ApiResult<Json<AdminReplyListResponse>> {
    let pairs = query_pairs(uri.query());
    let mut errors = Vec::new();
    let status = enum_param(&pairs, "status", ReplyStatus::parse, &mut errors);
    let risk = enum_param(&pairs, "risk", RiskLevel::parse, &mut errors);
    let window = ListWindow::parse(&pairs, state.now(), &mut errors);
    if !errors.is_empty() {
        return Err(ApiError::validation(errors));
    }
    let (page, calendar) = tokio::try_join!(
        async {
            state
                .storage
                .admin_list_replies(AdminReplyQuery {
                    status,
                    risk_level: risk,
                    created_from: window.created_from,
                    created_to: window.created_to,
                    order: window.order,
                    page: window.page - 1,
                    page_size: window.page_size,
                })
                .await
                .map_err(ApiError::from)
        },
        reply_calendar(state.storage.as_ref(), window.tz, window.month),
    )?;
    let counts = ReplyStatusCounts::from_map(&page.status_counts);
    Ok(Json(AdminReplyListResponse {
        total_count: counts.all,
        status_counts: counts,
        filtered_count: page.total_filtered,
        page: window.page,
        page_size: window.page_size,
        total_pages: total_pages(page.total_filtered, window.page_size),
        applied_filters: AppliedReplyFilters {
            status,
            risk,
            today: window.today,
            date: window.date.map(date_key),
            sort: window.sort(),
            month: window.month.key(),
            time_zone: window.tz.name().to_owned(),
        },
        items: page.rows.iter().map(AdminReplyItem::from_row).collect(),
        calendar,
    }))
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/replies/{id}",
    tag = "admin",
    operation_id = "getAdminReply",
    params(("id" = String, Path, description = "Reply id")),
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "The full reply (masked original and coached text) and its legal next statuses", body = AdminReplyDetail),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN", body = ErrorBody),
        (status = 404, description = "NOT_FOUND", body = ErrorBody)
    )
)]
pub async fn reply_detail(
    Moderator(_staff): Moderator,
    State(state): State<AppState>,
    tracked: TrackedAccess,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Json<AdminReplyDetail>> {
    let detail = state
        .storage
        .admin_reply_detail(&id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let r = &detail.reply;
    tracked.set_target("REPLY", Some(&r.id), Some(&r.responder_id));
    let (korean_translation, letter_korean_translation) = tokio::join!(
        crate::translations::load_cached_view(
            &state,
            TranslationTargetType::Reply,
            &r.id,
            "ko_KR",
            &r.coached_text,
            r.mask_state,
        ),
        crate::translations::load_cached_view(
            &state,
            TranslationTargetType::Letter,
            &r.letter_id,
            "ko_KR",
            &detail.letter_processed_text,
            MaskState::Full,
        ),
    );
    Ok(Json(AdminReplyDetail {
        id: r.id.clone(),
        status: r.status,
        risk_level: r.risk_level,
        raw_text: r.raw_text.clone(),
        coached_text: r.coached_text.clone(),
        created_at: rfc3339(r.created_at),
        updated_at: rfc3339(r.updated_at),
        delivered_at: rfc3339_opt(r.delivered_at),
        dispatched_at: rfc3339_opt(r.dispatched_at),
        letter_id: r.letter_id.clone(),
        letter_processed_text: detail.letter_processed_text.clone(),
        responder_handle: detail.responder_handle.clone(),
        responder_trust_score: detail.responder_trust_score,
        from_counselor: Some(detail.from_counselor),
        allowed_status_transitions: ReplyStatus::ALL
            .iter()
            .copied()
            .filter(|to| can_transition_reply(r.status, *to))
            .collect(),
        korean_translation,
        letter_korean_translation,
    }))
}

#[derive(OpenApi)]
#[openapi(
    paths(list_letters, letter_detail, list_replies, reply_detail),
    components(schemas(
        AdminLetterListResponse,
        AdminLetterItem,
        AdminLetterDetail,
        AppliedLetterFilters,
        LetterStatusCounts,
        AdminReplyListResponse,
        AdminReplyItem,
        AdminReplyDetail,
        AppliedReplyFilters,
        ReplyStatusCounts
    ))
)]
pub struct ContentApi;

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    fn pairs(list: &[(&str, &str)]) -> BTreeMap<String, String> {
        list.iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn list_windows_combine_today_and_date() {
        let now = Utc.with_ymd_and_hms(2026, 3, 1, 9, 0, 0).unwrap();
        let mut errors = Vec::new();
        let w = ListWindow::parse(
            &pairs(&[
                ("tz", "UTC"),
                ("filter", "today"),
                ("date", "2026-03-01"),
                ("page", "0"),
                ("sort", "ASC"),
            ]),
            now,
            &mut errors,
        );
        assert!(errors.is_empty());
        assert_eq!(
            w.created_from,
            Some(Utc.with_ymd_and_hms(2026, 3, 1, 0, 0, 0).unwrap())
        );
        assert_eq!(
            w.created_to,
            Some(Utc.with_ymd_and_hms(2026, 3, 2, 0, 0, 0).unwrap())
        );
        assert_eq!((w.page, w.page_size, w.sort()), (1, 50, "asc".to_owned()));

        let w = ListWindow::parse(
            &pairs(&[("date", "03/01/2026"), ("page", "x"), ("month", "bad")]),
            now,
            &mut errors,
        );
        assert!(errors.is_empty(), "malformed values are ignored");
        assert_eq!((w.date, w.created_from, w.page), (None, None, 1));
        assert_eq!(w.month.key(), "2026-03");

        ListWindow::parse(
            &pairs(&[("tz", "Nowhere/City"), ("pageSize", "500")]),
            now,
            &mut errors,
        );
        let codes: Vec<_> = errors.iter().map(|e| e.code.as_str()).collect();
        assert_eq!(codes, ["timezone", "range_1_100"]);
    }

    #[test]
    fn enum_params_accept_all_and_any_case() {
        let mut errors = Vec::new();
        let p = pairs(&[("status", "approved"), ("risk", "ALL"), ("bad", "NOPE")]);
        assert_eq!(
            enum_param(&p, "status", LetterStatus::parse, &mut errors),
            Some(LetterStatus::Approved)
        );
        assert_eq!(enum_param(&p, "risk", RiskLevel::parse, &mut errors), None);
        assert_eq!(enum_param(&p, "bad", RiskLevel::parse, &mut errors), None);
        assert_eq!(errors, vec![FieldError::new("bad", "enum")]);
    }
}
