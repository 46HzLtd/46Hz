//! The staff console API (`/api/v1/admin/*`, spec-api §7.20–§7.30).
//!
//! | area | module | guard |
//! |---|---|---|
//! | passkey sign-in (options, login) / logout / session | [`session`] | public / optional staff |
//! | enrolling the first passkey with the enrollment words | [`enroll`] | public |
//! | my account (passkeys: list, add with a fresh check, rename, remove) | [`account`] | any staff |
//! | staff accounts (create, rename, role, enable/disable, reset, events, passkeys) | [`staff`] | ADMIN |
//! | dashboard (metrics, Emotion Climate Radar, calendar) | [`dashboard`] | ADMIN, MODERATOR |
//! | letter & reply queues and details | [`content`] | ADMIN, MODERATOR |
//! | moderation (`/moderate`, `/letters/{id}/risk`) | [`moderation`] | ADMIN, MODERATOR |
//! | users + suspension | [`users`] | ADMIN |
//! | reports, moderation log | [`users`] | ADMIN, MODERATOR |
//! | the counselor console (letters of people aged 14 to 17, counselor replies) | [`counsel`] | COUNSELOR, ADMIN |
//! | crisis support directory | [`resources`] | ADMIN |
//! | settings, reset, AI connection test | [`settings`] | ADMIN |
//! | compliance candidates / packet | [`compliance`] | ADMIN, MODERATOR / disabled |
//! | staff access log and review marks | [`access_log`] | ADMIN |
//! | requests from authorities (preservation, provisions, register) | [`requests`] | the representative's account only |
//!
//! Role matrix (spec-domain §7.3): ADMIN ⊇ MODERATOR and ADMIN ⊇ COUNSELOR;
//! no staff token is `401 UNAUTHENTICATED`, a MODERATOR or COUNSELOR on an
//! ADMIN route `403 FORBIDDEN`, a COUNSELOR on a moderation route and a
//! MODERATOR on a counselor route `403 FORBIDDEN`. A COUNSELOR reaches only
//! its own account and the counselor console. The requests routes are
//! narrower than a role: only the one ADMIN account the server console
//! marked as the representative's passes, every other ADMIN gets `403
//! FORBIDDEN` too.
//! Guards are the first extractor of every handler, so nothing is parsed or
//! read before authorization. Audit rows are written by storage in the same
//! transaction as each change; handlers only publish SSE side effects.

pub mod access_log;
pub mod account;
pub mod calendar;
pub mod compliance;
pub mod content;
pub mod counsel;
pub mod dashboard;
pub mod enroll;
pub mod moderation;
pub mod requests;
pub mod resources;
pub mod session;
pub mod settings;
pub mod staff;
pub mod users;

use axum::Router;
use hz_core::ModerationTargetType;
use hz_storage::ModerationLogQuery;
use utoipa::OpenApi;

use crate::api::admin::ModerationEventDto;
use crate::api::limits::STAFF_REASON_MAX;
use crate::error::ApiResult;
use crate::extract::Fields;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .merge(session::routes())
        .merge(enroll::routes())
        .merge(account::routes())
        .merge(staff::routes())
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
}

/// The admin part of the OpenAPI document.
pub fn openapi() -> utoipa::openapi::OpenApi {
    let mut doc = session::AdminSessionApi::openapi();
    for part in [
        enroll::EnrollApi::openapi(),
        account::AccountApi::openapi(),
        staff::StaffApi::openapi(),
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
