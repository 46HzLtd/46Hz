//! Crisis support directory management (spec-api §7.27). ADMIN only.
//!
//! Strict geographic boundary: `region` is `KR` or `CN` (case-insensitive,
//! stored upper-case); anything else is `422 region`. Every write and its
//! `RESOURCE_SAVED` / `RESOURCE_DELETED` audit row commit together (storage).
//! The public `GET /api/v1/support-resources` reflects changes immediately.

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use hz_core::settings::Bounds;
use hz_storage::{SupportResourceInput, SupportResourceOrder};
use utoipa::OpenApi;

use crate::access_log::TrackedAccess;
use crate::api::admin::{
    SupportResourceAdmin, SupportResourceLimits, SupportResourceListResponse,
    SupportResourceRequest,
};
use crate::api::common::ErrorBody;
use crate::auth::Admin;
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiPath, Fields, JsonBody, JsonObject};
use crate::state::AppState;

pub const TITLE_RANGE: (usize, usize) = (2, 120);
pub const DESCRIPTION_RANGE: (usize, usize) = (2, 300);
pub const LANGUAGE_RANGE: (usize, usize) = (2, 12);
pub const PHONE_MAX: usize = 40;
pub const URL_MAX: usize = 500;

/// The length rules [`parse_resource`] checks, as the directory forms receive
/// them (`GET /admin/support-resources` `limits`).
pub fn limits() -> SupportResourceLimits {
    SupportResourceLimits {
        title: Bounds::lengths(TITLE_RANGE.0, TITLE_RANGE.1),
        description: Bounds::lengths(DESCRIPTION_RANGE.0, DESCRIPTION_RANGE.1),
        language: Bounds::lengths(LANGUAGE_RANGE.0, LANGUAGE_RANGE.1),
        url: Bounds::lengths(0, URL_MAX),
        phone: Bounds::lengths(0, PHONE_MAX),
    }
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/admin/support-resources",
            get(list_resources).post(create_resource),
        )
        .route(
            "/api/v1/admin/support-resources/{id}",
            put(update_resource).delete(delete_resource),
        )
}

/// Absolute `http(s)://host…` without whitespace or credentials.
pub fn is_http_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    let Some(rest) = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
    else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    !host.is_empty()
        && !host.contains('@')
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'))
}

/// Validated form fields (`active` required on update).
fn parse_resource(
    body: &JsonObject,
    id: Option<String>,
    active_required: bool,
) -> ApiResult<SupportResourceInput> {
    let mut f = Fields::new(body);
    let title = f.string_len("title", TITLE_RANGE.0, TITLE_RANGE.1);
    let description = f.string_len("description", DESCRIPTION_RANGE.0, DESCRIPTION_RANGE.1);
    let region = match f.string("region") {
        Some(r) => match r.to_ascii_uppercase().as_str() {
            region @ ("KR" | "CN") => Some(region.to_owned()),
            _ => {
                f.push("region", "region");
                None
            }
        },
        None => None,
    };
    let language = f.string_len("language", LANGUAGE_RANGE.0, LANGUAGE_RANGE.1);
    let url = match f.opt_string_len("url", 0, URL_MAX) {
        Some(u) if u.is_empty() => None,
        Some(u) if is_http_url(&u) => Some(u),
        Some(_) => {
            f.push("url", "url");
            None
        }
        None => None,
    };
    let phone = f
        .opt_string_len("phone", 0, PHONE_MAX)
        .filter(|p| !p.is_empty());
    let active = if active_required && !f.has("active") {
        f.push("active", "type");
        None
    } else {
        f.opt_bool("active")
    };
    f.finish()?;
    let (Some(title), Some(description), Some(region), Some(language)) =
        (title, description, region, language)
    else {
        return Err(ApiError::field("*", "type"));
    };
    Ok(SupportResourceInput {
        id,
        title,
        description,
        region,
        language,
        url,
        phone,
        active: active.unwrap_or(true),
    })
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/support-resources",
    tag = "admin",
    operation_id = "listAdminSupportResources",
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Every directory row (inactive included), active first, and the form length rules", body = SupportResourceListResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (MODERATOR, COUNSELOR)", body = ErrorBody)
    )
)]
pub async fn list_resources(
    Admin(_admin): Admin,
    State(state): State<AppState>,
) -> ApiResult<Json<SupportResourceListResponse>> {
    let rows = state
        .storage
        .list_support_resources(SupportResourceOrder::Admin)
        .await?;
    Ok(Json(SupportResourceListResponse {
        items: rows
            .iter()
            .map(SupportResourceAdmin::from_resource)
            .collect(),
        limits: limits(),
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/support-resources",
    tag = "admin",
    operation_id = "createSupportResource",
    request_body = SupportResourceRequest,
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 201, description = "Created (server-generated id); audit `RESOURCE_SAVED`", body = SupportResourceAdmin),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (MODERATOR, COUNSELOR)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`region` region, `url` url, length rules)", body = ErrorBody)
    )
)]
pub async fn create_resource(
    Admin(admin): Admin,
    State(state): State<AppState>,
    tracked: TrackedAccess,
    JsonBody(body): JsonBody,
) -> ApiResult<(StatusCode, Json<SupportResourceAdmin>)> {
    let input = parse_resource(&body, None, false)?;
    let saved = state
        .storage
        .save_support_resource(input, &admin.actor(), state.now())
        .await?;
    tracked.set_target("SUPPORT_RESOURCE", Some(&saved.id), None);
    Ok((
        StatusCode::CREATED,
        Json(SupportResourceAdmin::from_resource(&saved)),
    ))
}

#[utoipa::path(
    put,
    path = "/api/v1/admin/support-resources/{id}",
    tag = "admin",
    operation_id = "updateSupportResource",
    params(("id" = String, Path, description = "Resource id")),
    request_body = SupportResourceRequest,
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Replaced; audit `RESOURCE_SAVED`", body = SupportResourceAdmin),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (MODERATOR, COUNSELOR)", body = ErrorBody),
        (status = 404, description = "NOT_FOUND", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED", body = ErrorBody)
    )
)]
pub async fn update_resource(
    Admin(admin): Admin,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<String>,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<SupportResourceAdmin>> {
    let input = parse_resource(&body, Some(id.clone()), true)?;
    let exists = state
        .storage
        .list_support_resources(SupportResourceOrder::Admin)
        .await?
        .iter()
        .any(|r| r.id == id);
    if !exists {
        return Err(ApiError::not_found());
    }
    let saved = state
        .storage
        .save_support_resource(input, &admin.actor(), state.now())
        .await?;
    Ok(Json(SupportResourceAdmin::from_resource(&saved)))
}

#[utoipa::path(
    delete,
    path = "/api/v1/admin/support-resources/{id}",
    tag = "admin",
    operation_id = "deleteSupportResource",
    params(("id" = String, Path, description = "Resource id")),
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 204, description = "Deleted; audit `RESOURCE_DELETED` with the previous state"),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (MODERATOR, COUNSELOR)", body = ErrorBody),
        (status = 404, description = "NOT_FOUND", body = ErrorBody)
    )
)]
pub async fn delete_resource(
    Admin(admin): Admin,
    State(state): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<StatusCode> {
    if state
        .storage
        .delete_support_resource(&id, &admin.actor(), state.now())
        .await?
    {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found())
    }
}

#[derive(OpenApi)]
#[openapi(
    paths(list_resources, create_resource, update_resource, delete_resource),
    components(schemas(
        SupportResourceAdmin,
        SupportResourceRequest,
        SupportResourceListResponse,
        SupportResourceLimits,
        Bounds
    ))
)]
pub struct ResourcesApi;

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn urls_must_be_absolute_http() {
        assert!(is_http_url("https://www.bbbkorea.org"));
        assert!(is_http_url("http://localhost:3000/help?x=1"));
        for bad in [
            "ftp://x.org",
            "https://",
            "javascript:alert(1)",
            "https://user:pw@x.org",
            "https://exa mple.org",
            "www.x.org",
        ] {
            assert!(!is_http_url(bad), "{bad}");
        }
    }

    #[test]
    fn resource_fields_validate_and_normalize() {
        let body = json!({
            "title": "  청소년 상담전화 (1388) ",
            "description": "24시간 상담",
            "region": "kr",
            "language": "ko",
            "url": "",
            "phone": " 1388 ",
            "id": "client-chosen"
        });
        let input = parse_resource(body.as_object().unwrap(), None, false).unwrap();
        assert_eq!(input.title, "청소년 상담전화 (1388)");
        assert_eq!(input.region, "KR");
        assert_eq!(input.url, None);
        assert_eq!(input.phone.as_deref(), Some("1388"));
        assert!(input.active);
        assert!(input.id.is_none(), "client ids are ignored");

        let bad = json!({"title": "x", "description": "ok", "region": "US", "language": "ko", "url": "nope"});
        let err = parse_resource(bad.as_object().unwrap(), None, false).unwrap_err();
        let codes: Vec<_> = err
            .fields
            .iter()
            .map(|f| (f.field.as_str(), f.code.as_str()))
            .collect();
        assert_eq!(
            codes,
            [
                ("title", "length_2_120"),
                ("region", "region"),
                ("url", "url")
            ]
        );
        let missing_active =
            json!({"title": "ok", "description": "ok", "region": "CN", "language": "zh"});
        let err = parse_resource(missing_active.as_object().unwrap(), Some("r".into()), true)
            .unwrap_err();
        assert_eq!(err.fields[0].field, "active");
    }

    #[test]
    fn published_limits_are_the_enforced_ones() {
        let limits = limits();
        let valid = || {
            json!({
                "title": "ok",
                "description": "ok",
                "region": "KR",
                "language": "ko",
                "url": "",
                "phone": ""
            })
        };
        let long = |n: u32, unit: &str| unit.repeat(n as usize + 1);
        for (field, bounds, unit) in [
            ("title", limits.title, "x"),
            ("description", limits.description, "x"),
            ("language", limits.language, "x"),
            ("phone", limits.phone, "1"),
            ("url", limits.url, "a"),
        ] {
            let mut body = valid();
            let mut at_max = unit.repeat(bounds.max as usize);
            let mut over = long(bounds.max, unit);
            if field == "url" {
                // Stay a valid absolute URL at every length.
                let base = "https://a.kr/";
                at_max = format!("{base}{}", &at_max[base.len()..]);
                over = format!("{base}{}", &over[base.len()..]);
            }
            body[field] = json!(at_max);
            assert!(
                parse_resource(body.as_object().unwrap(), None, false).is_ok(),
                "{field} at max"
            );
            body[field] = json!(over);
            let err = parse_resource(body.as_object().unwrap(), None, false).unwrap_err();
            assert_eq!(err.fields[0].field, field);
            assert_eq!(
                err.fields[0].code,
                format!("length_{}_{}", bounds.min, bounds.max),
                "{field}"
            );
        }
    }
}
