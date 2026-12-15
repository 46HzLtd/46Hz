//! Translation wire DTOs (`/api/v1/translations`, `/api/v1/admin/translations`,
//! and embedded cached translations on letter/reply responses).

use hz_core::{ContentTranslation, TranslationTargetType};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// A cached or freshly produced translation of masked letter/reply text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ContentTranslationView {
    pub translated_text: String,
    /// Target locale (`ko_KR`, `en_US`, `zh_CN`).
    pub target_locale: String,
    /// Detected or declared source locale (`ko_KR`, `en_US`, `zh_CN`, or other tag).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_locale: Option<String>,
}

impl ContentTranslationView {
    pub fn from_record(record: &ContentTranslation) -> Self {
        Self {
            translated_text: record.translated_text.clone(),
            target_locale: record.target_locale.clone(),
            source_locale: record.source_locale.clone(),
        }
    }
}

/// `POST /api/v1/translations` and `POST /api/v1/admin/translations`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TranslateContentRequest {
    pub target_type: TranslationTargetType,
    pub target_id: String,
    /// Target locale (`ko_KR` | `en_US` | `zh_CN`). Defaults to the caller's
    /// locale for user requests and `ko_KR` for staff requests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_locale: Option<String>,
}

/// Response of `POST /api/v1/translations` and `POST /api/v1/admin/translations`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TranslateContentResponse {
    pub target_type: TranslationTargetType,
    pub target_id: String,
    pub translation: ContentTranslationView,
    /// `true` when served directly from the DB cache (or when already in the target language).
    pub cached: bool,
}
