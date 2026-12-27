//! The connections that have to give the three words before they may sign in
//! with the code alone ([`crate::staff::code_alone`]), for admins.
//!
//! | route | auth |
//! |---|---|
//! | `GET /api/v1/admin/code-bans` | ADMIN |
//! | `POST /api/v1/admin/code-bans/lift` | ADMIN |
//!
//! No address is shown, because none is kept: what is listed is that there
//! was one, when, and whether it is the caller's own.

use axum::extract::State;
use axum::http::{HeaderMap, Uri};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Duration;
use hz_core::ErrorCode;
use hz_storage::StaffCodeBanKind;
use utoipa::OpenApi;

use crate::access_log::TrackedAccess;
use crate::api::admin::{
    LiftStaffCodeBanRequest, StaffCodeBanItem, StaffCodeBanTarget, StaffCodeBansResponse,
    StaffSessionAccount,
};
use crate::api::common::ErrorBody;
use crate::api::rfc3339;
use crate::auth::{Admin, StaffSession};
use crate::client_ip::ClientIp;
use crate::error::{ApiError, ApiResult};
use crate::extract::{Fields, JsonBody};
use crate::routes::admin::session::secure;
use crate::staff::code_alone::{Caller, limits, risk};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/admin/code-bans", get(list))
        .route("/api/v1/admin/code-bans/lift", post(lift))
}

async fn answer(
    state: &AppState,
    caller: &Caller,
    admin: &StaffSession,
) -> ApiResult<Json<StaffCodeBansResponse>> {
    let settings = state.settings();
    let bans = state
        .storage
        .list_staff_code_bans(limits(&settings, state.now()))
        .await?;
    let accounts = state.storage.list_staff_accounts().await?;
    let days = settings.staff_code_ban_days;
    let items = bans.entries.into_iter().map(|ban| {
        let (target, mine) = match ban.kind {
            StaffCodeBanKind::Address => (
                StaffCodeBanTarget::Address,
                ban.id == caller.who().address_id,
            ),
            StaffCodeBanKind::Device => {
                (StaffCodeBanTarget::Device, ban.id == caller.who().device_id)
            }
            StaffCodeBanKind::Account => (StaffCodeBanTarget::Account, ban.id == admin.account_id),
        };
        let account = (target == StaffCodeBanTarget::Account)
            .then(|| accounts.iter().find(|a| a.id == ban.id))
            .flatten()
            .map(StaffSessionAccount::from_account);
        StaffCodeBanItem {
            kind: target,
            account,
            wrong: ban.wrong,
            last_at: rfc3339(ban.last_at),
            until: rfc3339(ban.last_at + Duration::days(days.into())),
            mine,
            id: ban.id,
        }
    });
    let limit = settings.staff_code_ban_total;
    let (with_app, yearly_chance) = risk(state).await?;
    Ok(Json(StaffCodeBansResponse {
        enabled: settings.staff_code_alone,
        wrong: bans.wrong,
        limit,
        closed: bans.wrong >= i64::from(limit),
        days,
        accounts: i64::try_from(with_app).unwrap_or(i64::MAX),
        yearly_chance,
        items: items.collect(),
    }))
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/code-bans",
    tag = "admin",
    operation_id = "listStaffCodeBans",
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "The connections that sent too many wrong codes at the staff sign-in, newest first within each kind, and how close the wrong codes from everywhere are to closing it for everybody unknown", body = StaffCodeBansResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (MODERATOR)", body = ErrorBody)
    )
)]
pub async fn list(
    Admin(admin): Admin,
    State(state): State<AppState>,
    client: ClientIp,
    headers: HeaderMap,
    uri: Uri,
) -> ApiResult<Json<StaffCodeBansResponse>> {
    let caller = Caller::of(&state, &headers, &client, secure(&state, &headers, &uri));
    answer(&state, &caller, &admin).await
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/code-bans/lift",
    tag = "admin",
    operation_id = "liftStaffCodeBan",
    request_body = LiftStaffCodeBanRequest,
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "What is left once that ban is lifted. The wrong codes of an address or a browser still count for everybody together, so nobody gets more guesses by it; those of an account are forgotten", body = StaffCodeBansResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (MODERATOR)", body = ErrorBody),
        (status = 409, description = "SELF_CHANGE_REFUSED (the caller's own account: another admin lifts that)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`kind`: `type`, `enum`; `id`: `type`)", body = ErrorBody)
    )
)]
pub async fn lift(
    Admin(admin): Admin,
    State(state): State<AppState>,
    tracked: TrackedAccess,
    client: ClientIp,
    headers: HeaderMap,
    uri: Uri,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<StaffCodeBansResponse>> {
    let mut f = Fields::new(&body);
    let kind = f.enum_value("kind", StaffCodeBanTarget::parse);
    let id = f.string("id");
    f.finish()?;
    let (kind, id) = kind.zip(id).ok_or_else(ApiError::bad_request)?;
    let kind = match kind {
        StaffCodeBanTarget::Address => StaffCodeBanKind::Address,
        StaffCodeBanTarget::Device => StaffCodeBanKind::Device,
        StaffCodeBanTarget::Account => {
            if id == admin.account_id {
                // It hands out new guesses, which nobody gives themselves.
                return Err(ErrorCode::SelfChangeRefused.into());
            }
            tracked.set_target("STAFF_ACCOUNT", Some(&id), None);
            StaffCodeBanKind::Account
        }
    };
    let wrong = state.storage.lift_staff_code_ban(kind, &id).await?;
    tracing::info!(account = %admin.account_id, ?kind, wrong, "a ban of the staff sign-in was lifted");
    let caller = Caller::of(&state, &headers, &client, secure(&state, &headers, &uri));
    answer(&state, &caller, &admin).await
}

#[derive(OpenApi)]
#[openapi(
    paths(list, lift),
    components(schemas(
        LiftStaffCodeBanRequest,
        StaffCodeBanItem,
        StaffCodeBanTarget,
        StaffCodeBansResponse
    ))
)]
pub struct CodeBansApi;
