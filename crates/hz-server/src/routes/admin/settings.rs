//! System settings and the AI connection probe (spec-api §7.29–§7.30). ADMIN only.
//!
//! | route | notes |
//! |---|---|
//! | `GET /api/v1/admin/settings` | live settings redacted (`aiApiKey` `********` when set), factory defaults, form options, the bounds `PUT` validates |
//! | `PUT /api/v1/admin/settings` | sparse camelCase patch (256 KiB body limit); `unknown_field` / `type` / bounds as field codes; `********` keeps the stored key; DB row + audit in one transaction, then the override file, then the live swap |
//! | `POST /api/v1/admin/settings/reset` | back to factory ← `settings.toml`; audit `SYSTEM_SETTINGS_RESET` |
//! | `GET /api/v1/admin/ai/usage` | what the external AI cost this month and before, against `aiMonthlyBudgetUsd` ([`crate::ai_budget`]) |
//! | `POST /api/v1/admin/ai/test-connection` | probe unsaved values; `200` when ok else `400`, body = the probe result |
//!
//! Secrets never leave the server: responses, logs and audit reasons carry
//! no key material.

use axum::extract::{DefaultBodyLimit, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use hz_core::EditableSystemSettings;
use hz_core::ai::{
    AiConnectionOverrides, AiConnectionTestResult, AiEnvironment, AiMeter, AiModelOption,
    AiModelsListResult, AiRefusal,
};
use hz_core::domain::{SUPPORTED_LOCALES, SUPPORTED_THEMES};
use hz_core::settings::{
    Bounds, REDACTED_SECRET, SUPPORTED_AI_PROVIDERS, SUPPORTED_GEMINI_MODELS,
    SUPPORTED_THINKING_LEVELS,
};
use serde_json::Value;
use utoipa::OpenApi;

use crate::api::admin::{
    AdminSettingsResponse, AiModelsListRequest, AiMonthUsage, AiTestConnectionRequest,
    AiUsageResponse, SettingsOptions, SettingsSavedResponse,
};
use crate::api::common::ErrorBody;
use crate::api::rfc3339;
use crate::auth::Admin;
use crate::error::{ApiError, ApiResult};
use crate::extract::{JsonBody, JsonObject, SETTINGS_BODY_LIMIT};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/admin/settings",
            get(get_settings)
                .put(put_settings)
                .layer(DefaultBodyLimit::max(SETTINGS_BODY_LIMIT)),
        )
        .route("/api/v1/admin/settings/reset", post(reset_settings))
        .route("/api/v1/admin/ai/test-connection", post(test_connection))
        .route("/api/v1/admin/ai/models", post(list_ai_models))
        .route("/api/v1/admin/ai/usage", get(ai_usage))
}

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

fn saved(state: &AppState, settings: EditableSystemSettings) -> SettingsSavedResponse {
    SettingsSavedResponse {
        settings,
        ai_api_key_configured: state.settings_store.ai_api_key_configured(),
        encrypts_at_rest: state.settings_store.encrypts_at_rest(),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/settings",
    tag = "admin",
    operation_id = "getAdminSettings",
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Live settings (redacted), factory defaults, form options and bounds", body = AdminSettingsResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (MODERATOR)", body = ErrorBody)
    )
)]
pub async fn get_settings(
    Admin(_admin): Admin,
    State(state): State<AppState>,
) -> Json<AdminSettingsResponse> {
    let store = &state.settings_store;
    Json(AdminSettingsResponse {
        settings: store.redacted(),
        can_edit: true,
        ai_api_key_configured: store.ai_api_key_configured(),
        encrypts_at_rest: store.encrypts_at_rest(),
        factory_defaults: EditableSystemSettings::factory().redacted(),
        options: SettingsOptions {
            ai_providers: strings(SUPPORTED_AI_PROVIDERS),
            thinking_levels: strings(SUPPORTED_THINKING_LEVELS),
            gemini_models: strings(SUPPORTED_GEMINI_MODELS),
            locales: strings(SUPPORTED_LOCALES),
            themes: strings(SUPPORTED_THEMES),
            time_zone: super::calendar::default_time_zone().name().to_owned(),
        },
        ai_environment: state.ai.environment(),
        bounds: EditableSystemSettings::bounds(),
    })
}

#[utoipa::path(
    put,
    path = "/api/v1/admin/settings",
    tag = "admin",
    operation_id = "updateAdminSettings",
    request_body(content = EditableSystemSettings, description = "Sparse patch: any subset of the settings keys"),
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Saved and live; audit `SYSTEM_SETTINGS_UPDATED`", body = SettingsSavedResponse),
        (status = 400, description = "BAD_REQUEST (malformed JSON or body over 256 KiB)", body = ErrorBody),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (MODERATOR)", body = ErrorBody),
        (status = 422, description = "VALIDATION_FAILED (`unknown_field`, `type`, bounds, `below_default_max_replies`)", body = ErrorBody)
    )
)]
pub async fn put_settings(
    Admin(admin): Admin,
    State(state): State<AppState>,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<SettingsSavedResponse>> {
    let next = state
        .settings_store
        .update(&Value::Object(body), &admin.actor(), state.now())
        .await?;
    tracing::info!("system settings updated");
    Ok(Json(saved(&state, next)))
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/settings/reset",
    tag = "admin",
    operation_id = "resetAdminSettings",
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Factory defaults ← settings.toml are live; audit `SYSTEM_SETTINGS_RESET`", body = SettingsSavedResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (MODERATOR)", body = ErrorBody)
    )
)]
pub async fn reset_settings(
    Admin(admin): Admin,
    State(state): State<AppState>,
) -> ApiResult<Json<SettingsSavedResponse>> {
    let next = state
        .settings_store
        .reset(&admin.actor(), state.now())
        .await?;
    tracing::info!("system settings reset to defaults");
    Ok(Json(saved(&state, next)))
}

/// Trimmed non-empty string, else unset.
fn non_empty(body: &JsonObject, key: &str) -> Option<String> {
    body.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
}

/// JavaScript truthiness of a JSON value (`Boolean(v)`).
fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(_) | Value::Object(_)) => true,
    }
}

/// spec-ai §10.3: a stated provider (`openai` or `bedrock`, else `gemini`) or,
/// left out, the one in use, which the environment may have chosen
/// (`AI_PROVIDER`): an empty body asks the AI that letters go to. A valid
/// thinking level or the live one, `storeInteractions` from the body (missing →
/// false), a blank model or key falls back to settings / environment and
/// `********` means the stored key. A blank `baseUrl` is an address field left
/// empty (the provider's own address); left out, it is the saved address. A
/// limit counts when the settings would take it.
pub fn connection_overrides(
    body: &JsonObject,
    settings: &EditableSystemSettings,
) -> AiConnectionOverrides {
    let provider = body
        .get("provider")
        .and_then(Value::as_str)
        .map(|stated| match stated {
            "openai" => "openai",
            "bedrock" => "bedrock",
            _ => "gemini",
        });
    let thinking_level = body
        .get("thinkingLevel")
        .and_then(Value::as_str)
        .filter(|l| SUPPORTED_THINKING_LEVELS.contains(l))
        .map_or_else(|| settings.ai_thinking_level.clone(), str::to_owned);
    let bounds = EditableSystemSettings::bounds();
    let limit = |field: &str, setting: &str| {
        body.get(field)
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| {
                bounds
                    .get(setting)
                    .is_some_and(|b| b.contains(f64::from(*n)))
            })
    };
    AiConnectionOverrides {
        provider: provider.map(str::to_owned),
        model: non_empty(body, "model"),
        api_key: non_empty(body, "apiKey").filter(|k| k != REDACTED_SECRET),
        base_url: body
            .get("baseUrl")
            .and_then(Value::as_str)
            .map(|url| url.trim().to_owned()),
        thinking_level: Some(thinking_level),
        store_interactions: Some(truthy(body.get("storeInteractions"))),
        max_tokens: limit("maxTokens", "aiMaxTokens"),
        timeout_ms: limit("timeoutMs", "aiTimeoutMs"),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/ai/test-connection",
    tag = "admin",
    operation_id = "testAiConnection",
    request_body(content = AiTestConnectionRequest, description = "Optional unsaved form values"),
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "The provider answered (`ok: true`)", body = AiConnectionTestResult),
        (status = 400, description = "The probe failed (`ok: false`; `message` is a stable status code, `error` that code plus the HTTP status, `reason` why the service turned the call down when its answer tells; never the provider's response)", body = AiConnectionTestResult),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (MODERATOR)", body = ErrorBody)
    )
)]
pub async fn test_connection(
    Admin(_admin): Admin,
    State(state): State<AppState>,
    body: Result<JsonBody, ApiError>,
) -> (StatusCode, Json<AiConnectionTestResult>) {
    // A malformed body probes with defaults (v0.2.2: parse failure → `{}`).
    let body = body.map(|b| b.0).unwrap_or_default();
    let overrides = connection_overrides(&body, &state.settings());
    let result = state.ai.test_connection(overrides).await;
    let status = if result.ok {
        StatusCode::OK
    } else {
        StatusCode::BAD_REQUEST
    };
    (status, Json(result))
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/ai/models",
    tag = "admin",
    operation_id = "listAdminAiModels",
    request_body(content = AiModelsListRequest, description = "Optional unsaved provider, API key and base URL"),
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Curated provider models merged with live fetched models when configured and reachable", body = AiModelsListResult),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (MODERATOR)", body = ErrorBody)
    )
)]
pub async fn list_ai_models(
    Admin(_admin): Admin,
    State(state): State<AppState>,
    body: Result<JsonBody, ApiError>,
) -> Json<AiModelsListResult> {
    let body = body.map(|b| b.0).unwrap_or_default();
    let overrides = connection_overrides(&body, &state.settings());
    Json(state.ai.list_models(overrides).await)
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/ai/usage",
    tag = "admin",
    operation_id = "getAiUsage",
    security(("staffCookie" = []), ("staffToken" = []), ("bearerAuth" = [])),
    responses(
        (status = 200, description = "Calls, tokens and cost of the external AI this month (UTC) and up to eleven months before, with the live limit", body = AiUsageResponse),
        (status = 401, description = "UNAUTHENTICATED", body = ErrorBody),
        (status = 403, description = "FORBIDDEN (MODERATOR)", body = ErrorBody)
    )
)]
pub async fn ai_usage(
    Admin(_admin): Admin,
    State(state): State<AppState>,
) -> ApiResult<Json<AiUsageResponse>> {
    let (settings, this_month) = (state.settings(), state.ai_budget.this_month());
    let earlier = state.storage.list_ai_usage(12).await?;
    Ok(Json(AiUsageResponse {
        this_month: AiMonthUsage::from(&this_month),
        budget_usd: settings.ai_monthly_budget_usd,
        spent: state.ai_budget.is_spent(&settings),
        resets_at: rfc3339(crate::ai_budget::next_month(state.now())),
        earlier: earlier
            .iter()
            .filter(|m| m.month != this_month.month)
            .take(11)
            .map(AiMonthUsage::from)
            .collect(),
    }))
}

#[derive(OpenApi)]
#[openapi(
    paths(
        get_settings,
        put_settings,
        reset_settings,
        test_connection,
        list_ai_models,
        ai_usage
    ),
    components(schemas(
        AdminSettingsResponse,
        SettingsSavedResponse,
        SettingsOptions,
        AiTestConnectionRequest,
        AiConnectionTestResult,
        AiRefusal,
        AiEnvironment,
        AiModelsListRequest,
        AiModelOption,
        AiModelsListResult,
        AiMonthUsage,
        AiUsageResponse,
        EditableSystemSettings,
        Bounds
    ))
)]
pub struct SettingsApi;

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn overrides(body: Value) -> AiConnectionOverrides {
        let mut settings = EditableSystemSettings::factory();
        settings.ai_thinking_level = "medium".into();
        connection_overrides(body.as_object().unwrap(), &settings)
    }

    #[test]
    fn probe_overrides_follow_v022_rules() {
        let o = overrides(json!({"provider": "anthropic", "apiKey": "   "}));
        assert_eq!(o.provider.as_deref(), Some("gemini"));
        assert_eq!(o.api_key, None);
        assert_eq!(o.thinking_level.as_deref(), Some("medium"), "live level");
        assert_eq!(o.store_interactions, Some(false), "missing → false");

        let o = overrides(json!({
            "provider": "openai",
            "apiKey": " sk-live ",
            "baseUrl": "https://llm.example/v1",
            "model": "  ",
            "thinkingLevel": "high",
            "storeInteractions": "yes"
        }));
        assert_eq!(o.provider.as_deref(), Some("openai"));
        assert_eq!(o.api_key.as_deref(), Some("sk-live"));
        assert_eq!(o.base_url.as_deref(), Some("https://llm.example/v1"));
        assert_eq!(o.model, None);
        let limits = |body: Value| {
            let o = overrides(body);
            (o.max_tokens, o.timeout_ms)
        };
        assert_eq!(
            limits(json!({"maxTokens": 32768, "timeoutMs": 5000})),
            (Some(32_768), Some(5_000))
        );
        assert_eq!(
            limits(json!({"maxTokens": 1, "timeoutMs": 4_000_000_000_u64})),
            (None, None),
            "what the settings would refuse is no limit to test with"
        );
        let base_url = |body: Value| overrides(body).base_url;
        assert_eq!(base_url(json!({"provider": "openai"})), None, "live one");
        assert_eq!(base_url(json!({"baseUrl": null})), None);
        assert_eq!(
            base_url(json!({"baseUrl": " "})).as_deref(),
            Some(""),
            "an address field left empty"
        );
        assert_eq!(o.thinking_level.as_deref(), Some("high"));
        assert_eq!(o.store_interactions, Some(true));

        let o = overrides(json!({"apiKey": "********", "thinkingLevel": "extreme"}));
        assert_eq!(o.api_key, None, "the mask means the stored key");
        assert_eq!(o.thinking_level.as_deref(), Some("medium"));
        assert_eq!(o.provider, None, "left out: the provider in use");

        let o = overrides(json!({
            "provider": "bedrock",
            "apiKey": "ABSK-test",
            "baseUrl": "https://bedrock-runtime.ap-southeast-2.amazonaws.com",
            "model": "amazon.nova-lite-v1:0"
        }));
        assert_eq!(o.provider.as_deref(), Some("bedrock"));
        assert_eq!(o.api_key.as_deref(), Some("ABSK-test"));
        assert_eq!(
            o.base_url.as_deref(),
            Some("https://bedrock-runtime.ap-southeast-2.amazonaws.com")
        );
        assert_eq!(o.model.as_deref(), Some("amazon.nova-lite-v1:0"));
    }

    #[test]
    fn js_truthiness() {
        assert!(!truthy(None));
        assert!(!truthy(Some(&json!(null))));
        assert!(!truthy(Some(&json!(0))));
        assert!(!truthy(Some(&json!(""))));
        assert!(truthy(Some(&json!(1))));
        assert!(truthy(Some(&json!("false"))));
        assert!(truthy(Some(&json!([]))));
    }
}
