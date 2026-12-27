//! The staff console API (`/api/v1/admin/*`, spec-api §7.20–§7.30).
//!
//! | area | module | guard |
//! |---|---|---|
//! | sign-in (three words, the code of an authenticator app) / logout / session | [`session`] | public / optional staff |
//! | my account (account details, rotate own three words) | [`account`] | any staff |
//! | alerts outside the console for one's own browsers | [`push`] | any staff |
//! | staff accounts (create, rename, role, enable/disable, reset, events) | [`staff`] | ADMIN |
//! | connections banned from signing in with the code alone | [`code_bans`] | ADMIN |
//! | dashboard (metrics, Emotion Climate Radar, calendar) | [`dashboard`] | ADMIN, MODERATOR |
//! | letter & reply queues and details | [`content`] | ADMIN, MODERATOR |
//! | moderation (`/moderate`, `/letters/{id}/risk`) | [`moderation`] | ADMIN, MODERATOR |
//! | users + suspension | [`users`] | ADMIN |
//! | reports, moderation log | [`users`] | ADMIN, MODERATOR |
//! | the counselor console (letters of people aged 14 to 17, staff replies) | [`counsel`] | ADMIN, MODERATOR |
//! | crisis support directory | [`resources`] | ADMIN |
//! | settings, reset, AI connection test | [`settings`] | ADMIN |
//! | compliance candidates / packet | [`compliance`] | ADMIN, MODERATOR / disabled |
//! | staff access log and review marks | [`access_log`] | ADMIN |
//! | requests from authorities (preservation, provisions, register) | [`requests`] | the representative's account only |
//!
//! Role matrix (spec-domain §7.3): ADMIN ⊇ MODERATOR; both ADMIN and MODERATOR
//! moderate peer content and answer the counselor pool (`/admin/counsel`).
//! No staff token is `401 UNAUTHENTICATED`, and a MODERATOR on an ADMIN route
//! gets `403 FORBIDDEN`. The requests routes are narrower than a role: only the
//! one ADMIN account the server console marked as the representative's passes,
//! every other ADMIN gets `403 FORBIDDEN` too.
//! Guards are the first extractor of every handler, so nothing is parsed or
//! read before authorization. Audit rows are written by storage in the same
//! transaction as each change; handlers only publish SSE side effects.

pub mod access_log;
pub mod account;
pub mod calendar;
pub mod code_bans;
pub mod compliance;
pub mod content;
pub mod counsel;
pub mod dashboard;
pub mod moderation;
pub mod push;
pub mod requests;
pub mod resources;
pub mod session;
pub mod settings;
pub mod staff;
pub mod translations;
pub mod users;

use axum::Router;
use hz_core::{Letter, LetterStatus, ModerationTargetType};
use hz_storage::ModerationLogQuery;
use utoipa::OpenApi;

use crate::api::admin::ModerationEventDto;
use crate::api::limits::STAFF_REASON_MAX;
use crate::error::{ApiError, ApiResult};
use crate::extract::Fields;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .merge(session::routes())
        .merge(account::routes())
        .merge(push::routes())
        .merge(staff::routes())
        .merge(code_bans::routes())
        .merge(dashboard::routes())
        .merge(content::routes())
        .merge(moderation::routes())
        .merge(counsel::routes())
        .merge(users::routes())
        .merge(resources::routes())
        .merge(settings::routes())
        .merge(compliance::routes())
        .merge(access_log::routes())
        .merge(requests::routes())
        .merge(translations::routes())
}

/// The admin part of the OpenAPI document.
pub fn openapi() -> utoipa::openapi::OpenApi {
    let mut doc = session::AdminSessionApi::openapi();
    for part in [
        account::AccountApi::openapi(),
        push::PushApi::openapi(),
        staff::StaffApi::openapi(),
        code_bans::CodeBansApi::openapi(),
        dashboard::DashboardApi::openapi(),
        content::ContentApi::openapi(),
        moderation::ModerationApi::openapi(),
        counsel::CounselApi::openapi(),
        users::UsersApi::openapi(),
        resources::ResourcesApi::openapi(),
        settings::SettingsApi::openapi(),
        compliance::ComplianceApi::openapi(),
        access_log::AccessLogApi::openapi(),
        requests::RequestsApi::openapi(),
        translations::AdminTranslationsApi::openapi(),
    ] {
        doc.merge(part);
    }
    doc
}

/// Optional `reason` (trimmed, at most [`STAFF_REASON_MAX`] UTF-16 units);
/// blank means none.
pub(crate) fn opt_reason(f: &mut Fields<'_>) -> Option<String> {
    f.opt_string_len("reason", 0, STAFF_REASON_MAX)
        .filter(|r| !r.is_empty())
}

/// The letter a staff route acts on. One its writer never sent (a `DRAFT`) is
/// as unknown to staff as one that does not exist.
pub(crate) async fn letter_for_staff(state: &AppState, id: &str) -> ApiResult<Letter> {
    state
        .storage
        .get_letter(id)
        .await?
        .filter(|letter| letter.status != LetterStatus::Draft)
        .ok_or_else(ApiError::not_found)
}

/// The newest audit row of a target (the one a mutation just wrote).
pub(crate) async fn latest_event(
    state: &AppState,
    target_type: ModerationTargetType,
    target_id: &str,
) -> ApiResult<Option<ModerationEventDto>> {
    let events = state
        .storage
        .list_moderation_events(ModerationLogQuery {
            target_type: Some(target_type),
            target_id: Some(target_id.to_owned()),
            limit: 1,
        })
        .await?;
    Ok(events.first().map(ModerationEventDto::from_event))
}

/// `ceil(n / size)`, at least 1.
pub(crate) fn total_pages(n: i64, size: u32) -> i64 {
    let size = i64::from(size.max(1));
    ((n + size - 1) / size).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_math() {
        assert_eq!(total_pages(0, 50), 1);
        assert_eq!(total_pages(50, 50), 1);
        assert_eq!(total_pages(51, 50), 2);
        assert_eq!(total_pages(7, 0), 7);
    }
}
