//! Crisis support directory DTOs (spec-api §7.18). Strict geographic
//! boundary: KR and CN only; CN rows and hotlines only when
//! `enableChinaSupportInfo` is on, and a client shows them on a Chinese
//! screen only (AGENTS.md section 4).

use hz_core::SupportResource;
use hz_core::resources::CrisisHotline;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

/// A curated support resource (rendered as stored; not localized).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SupportResourceDto {
    pub id: String,
    pub title: String,
    pub description: String,
    /// `KR` | `CN`.
    pub region: String,
    pub language: String,
    #[schema(required = true)]
    pub url: Option<String>,
    #[schema(required = true)]
    pub phone: Option<String>,
}

impl SupportResourceDto {
    /// `region` is the row's normalized crisis region (`KR` | `CN`): legacy
    /// free-form stored values (`대한민국`, `중국`) never reach the wire.
    pub fn from_resource(r: &SupportResource, region: &str) -> Self {
        Self {
            id: r.id.clone(),
            title: r.title.clone(),
            description: r.description.clone(),
            region: region.to_owned(),
            language: r.language.clone(),
            url: r.url.clone().filter(|u| !u.trim().is_empty()),
            phone: r.phone.clone().filter(|p| !p.trim().is_empty()),
        }
    }
}

/// `GET /support-resources` (public; never fails because of the database).
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SupportResourcesResponse {
    pub enable_china_support_info: bool,
    /// The applied `region` filter (`KR` | `CN`), `null` for all visible regions.
    #[schema(required = true)]
    pub region: Option<String>,
    pub resources: Vec<SupportResourceDto>,
    /// Built-in hotlines (copy via locale keys); clients also bundle them offline.
    pub hotlines: Vec<CrisisHotline>,
    /// The directory could not be read: `resources` is empty, hotlines still apply.
    pub degraded: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SupportQuery {
    /// `KR` | `CN` (case-insensitive).
    pub region: Option<String>,
}
