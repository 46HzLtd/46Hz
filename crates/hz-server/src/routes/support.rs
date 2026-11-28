//! `GET /api/v1/support-resources` (spec-api §7.18): public crisis directory.
//!
//! Strict geographic boundary: only Republic of Korea and Mainland China
//! entries are ever returned, and CN rows / hotlines only while the live
//! `enableChinaSupportInfo` flag is on (filtered server-side). The crisis
//! page must never fail: a database error still answers `200` with the
//! built-in hotlines, no directory rows and `degraded: true`.

use axum::extract::State;
use axum::http::Uri;
use axum::routing::get;
use axum::{Json, Router};
use hz_core::SupportResource;
use hz_core::resources::{is_allowed_region, is_cn_region, is_kr_region, visible_hotlines};
use hz_storage::SupportResourceOrder;
use utoipa::OpenApi;

use crate::api::common::ErrorBody;
use crate::api::support::{SupportQuery, SupportResourceDto, SupportResourcesResponse};
use crate::error::{ApiError, ApiResult};
use crate::extract::query_pairs;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new().route("/api/v1/support-resources", get(support_resources))
}

/// `KR` / `CN` (case-insensitive); blank or `ALL` → no filter.
fn region_filter(raw: Option<&String>) -> ApiResult<Option<&'static str>> {
    let Some(value) = raw.map(|v| v.trim().to_ascii_uppercase()) else {
        return Ok(None);
    };
    match value.as_str() {
        "" | "ALL" => Ok(None),
        "KR" => Ok(Some("KR")),
        "CN" => Ok(Some("CN")),
        _ => Err(ApiError::field("region", "enum")),
    }
}

/// The resource's crisis region, or `None` outside the KR/CN boundary.
fn resource_region(resource: &SupportResource) -> Option<&'static str> {
    let region = resource.region.trim();
    if is_allowed_region(region) {
        return Some(if region == "CN" { "CN" } else { "KR" });
    }
    // Legacy free-form values (v0.2.2 heuristics); CN wins on ambiguity.
    if is_cn_region(region) {
        Some("CN")
    } else if is_kr_region(region) {
        Some("KR")
    } else {
        None
    }
}

/// Active rows inside the boundary that `visible` accepts, each with its
/// normalized region (`KR` | `CN`) on the wire.
fn public_resources(
    rows: &[SupportResource],
    visible: impl Fn(&str) -> bool,
) -> Vec<SupportResourceDto> {
    rows.iter()
        .filter(|r| r.active)
        .filter_map(|r| {
            resource_region(r)
                .filter(|region| visible(region))
                .map(|region| SupportResourceDto::from_resource(r, region))
        })
        .collect()
}

#[utoipa::path(
    get,
    path = "/api/v1/support-resources",
    tag = "support",
    operation_id = "getSupportResources",
    params(SupportQuery),
    responses(
        (status = 200, description = "Active KR (and, when enabled, CN) resources plus the built-in hotlines", body = SupportResourcesResponse),
        (status = 422, description = "VALIDATION_FAILED (`region` enum)", body = ErrorBody)
    )
)]
pub async fn support_resources(
    State(state): State<AppState>,
    uri: Uri,
) -> ApiResult<Json<SupportResourcesResponse>> {
    let pairs = query_pairs(uri.query());
    let region = region_filter(pairs.get("region"))?;
    let china = state.settings().enable_china_support_info;
    let visible = |r: &str| (china || r != "CN") && region.is_none_or(|wanted| wanted == r);

    let (rows, degraded) = match state
        .storage
        .list_support_resources(SupportResourceOrder::Public)
        .await
    {
        Ok(rows) => (rows, false),
        Err(_) => {
            tracing::warn!("support directory unavailable; serving built-in hotlines only");
            (Vec::new(), true)
        }
    };
    let resources = public_resources(&rows, visible);
    let hotlines = visible_hotlines(china)
        .into_iter()
        .filter(|h| visible(h.region.as_str()))
        .collect();
    Ok(Json(SupportResourcesResponse {
        enable_china_support_info: china,
        region: region.map(str::to_owned),
        resources,
        hotlines,
        degraded,
    }))
}

#[derive(OpenApi)]
#[openapi(
    paths(support_resources),
    components(schemas(SupportResourceDto, SupportResourcesResponse)),
    tags((name = "support", description = "Crisis support directory (KR / CN)"))
)]
pub struct SupportApi;

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;

    fn resource(region: &str) -> SupportResource {
        SupportResource {
            id: "r".into(),
            title: "t".into(),
            description: "d".into(),
            region: region.into(),
            language: "ko_KR".into(),
            url: None,
            phone: None,
            active: true,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    #[test]
    fn regions_stay_inside_the_crisis_boundary() {
        assert_eq!(resource_region(&resource("KR")), Some("KR"));
        assert_eq!(resource_region(&resource("CN")), Some("CN"));
        assert_eq!(resource_region(&resource("중국")), Some("CN"));
        assert_eq!(resource_region(&resource("대한민국")), Some("KR"));
        assert_eq!(resource_region(&resource("US")), None);
        assert_eq!(region_filter(Some(&"kr".to_owned())).unwrap(), Some("KR"));
        assert_eq!(region_filter(Some(&"all".to_owned())).unwrap(), None);
        assert!(region_filter(Some(&"JP".to_owned())).is_err());
    }

    #[test]
    fn legacy_regions_reach_the_wire_normalized() {
        let mut inactive = resource("KR");
        inactive.active = false;
        let rows = [
            resource("중국"),
            resource(" 대한민국 "),
            resource("US"),
            inactive,
            resource("cn"),
        ];
        let all = public_resources(&rows, |_| true);
        let regions: Vec<&str> = all.iter().map(|r| r.region.as_str()).collect();
        assert_eq!(
            regions,
            ["CN", "KR", "CN"],
            "only KR | CN, never the stored text"
        );
        let kr_only = public_resources(&rows, |r| r == "KR");
        assert_eq!(kr_only.len(), 1);
        assert_eq!(kr_only[0].region, "KR");
    }
}
