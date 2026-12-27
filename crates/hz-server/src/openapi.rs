//! The OpenAPI 3.1 document of `/api/v1` (`hz-server emit-openapi <path>`,
//! written to `shared/openapi/openapi.v1.json` and turned into web TS / MAUI
//! C# models by `shared/scripts/sync-contracts.ts`).
//!
//! Output is deterministic: utoipa keeps paths, components and properties in
//! sorted maps and the JSON is pretty-printed with a trailing newline.
//! Each route module contributes a `#[derive(OpenApi)]` part; add new parts
//! to [`document`].

use std::path::Path;

use hz_core::settings::FieldError;
use hz_core::{
    AccessLogOutcome, ActorRole, AgeRange, DisclosureGround, DisclosureItemKind, ErrorCode,
    HoldEnd, HoldTargetType, LetterPool, LetterStatus, MaskState, MatchStatus,
    ModerationTargetType, OnboardAgeRange, OriginTargetType, OriginTier, OsFamily,
    RegisterEntryKind, ReplyStatus, ReplyType, RiskLevel, StaffAccountStatus, StaffEventAction,
    StaffRole, TranslationTargetType,
};
use serde_json::Value;
use utoipa::openapi::security::{ApiKey, ApiKeyValue, HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa::openapi::{RefOr, Required, Schema};
use utoipa::{Modify, OpenApi};

use crate::api::common::{ErrorBody, ErrorDetail};
use crate::routes::ai::AiApi;
use crate::routes::comments::CommentsApi;
use crate::routes::config::ConfigApi;
use crate::routes::diagnosis::DiagnosisApi;
use crate::routes::events::EventsApi;
use crate::routes::feedback::FeedbackApi;
use crate::routes::health::HealthApi;
use crate::routes::letters::LettersApi;
use crate::routes::pool::PoolApi;
use crate::routes::replies::RepliesApi;
use crate::routes::session::SessionApi;
use crate::routes::support::SupportApi;
use crate::routes::translations::TranslationsApi;

#[derive(OpenApi)]
#[openapi(
    info(
        title = "46Hz API",
        description = "Anonymous emotional-support letterbox API (`/api/v1`). JSON is camelCase, enums are UPPER_SNAKE, timestamps are RFC 3339 UTC. Errors are `{\"error\":{\"code\",\"fields\"?,\"message\"?}}`; clients render the `error.<CODE>` locale key (`message`, the server's localized text, comes only with a code older clients cannot know)."
    ),
    modifiers(&SecuritySchemes),
    components(schemas(ErrorBody, ErrorDetail, ErrorCode, FieldError)),
    tags(
        (name = "meta", description = "Health and public configuration"),
        (name = "session", description = "Anonymous device sessions, migration codes and preferences"),
        (name = "events", description = "Server-Sent Events")
    )
)]
struct BaseDoc;

struct SecuritySchemes;

impl Modify for SecuritySchemes {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        let components = openapi.components.get_or_insert_with(Default::default);
        components.add_security_scheme(
            "sessionCookie",
            SecurityScheme::ApiKey(ApiKey::Cookie(ApiKeyValue::new("46hz_session"))),
        );
        components.add_security_scheme(
            "bearerAuth",
            SecurityScheme::Http(HttpBuilder::new().scheme(HttpAuthScheme::Bearer).build()),
        );
        components.add_security_scheme(
            "staffCookie",
            SecurityScheme::ApiKey(ApiKey::Cookie(ApiKeyValue::new("46hz_admin"))),
        );
        components.add_security_scheme(
            "staffToken",
            SecurityScheme::ApiKey(ApiKey::Header(ApiKeyValue::new("X-Hz-Staff-Token"))),
        );
    }
}

/// The hz-core enums whose `#[serde(rename = ...)]` sits inside a macro
/// (`wire_enum!` / `error_codes!`): utoipa's derive cannot see those
/// renames and would document the Rust variant names (`Adult`) instead of
/// the UPPER_SNAKE wire values (`ADULT`) the server reads and writes.
pub fn wire_enum_values() -> Vec<(&'static str, Vec<&'static str>)> {
    fn all<T: Copy>(values: &[T], as_str: fn(T) -> &'static str) -> Vec<&'static str> {
        values.iter().map(|v| as_str(*v)).collect()
    }
    vec![
        (
            "AccessLogOutcome",
            all(AccessLogOutcome::ALL, AccessLogOutcome::as_str),
        ),
        ("ActorRole", all(ActorRole::ALL, ActorRole::as_str)),
        ("AgeRange", all(AgeRange::ALL, AgeRange::as_str)),
        (
            "DisclosureGround",
            all(DisclosureGround::ALL, DisclosureGround::as_str),
        ),
        (
            "DisclosureItemKind",
            all(DisclosureItemKind::ALL, DisclosureItemKind::as_str),
        ),
        ("ErrorCode", all(ErrorCode::ALL, ErrorCode::as_str)),
        ("HoldEnd", all(HoldEnd::ALL, HoldEnd::as_str)),
        (
            "HoldTargetType",
            all(HoldTargetType::ALL, HoldTargetType::as_str),
        ),
        ("LetterPool", all(LetterPool::ALL, LetterPool::as_str)),
        ("LetterStatus", all(LetterStatus::ALL, LetterStatus::as_str)),
        ("MaskState", all(MaskState::ALL, MaskState::as_str)),
        ("MatchStatus", all(MatchStatus::ALL, MatchStatus::as_str)),
        (
            "ModerationTargetType",
            all(ModerationTargetType::ALL, ModerationTargetType::as_str),
        ),
        (
            "OnboardAgeRange",
            all(OnboardAgeRange::ALL, OnboardAgeRange::as_str),
        ),
        (
            "OriginTargetType",
            all(OriginTargetType::ALL, OriginTargetType::as_str),
        ),
        ("OriginTier", all(OriginTier::ALL, OriginTier::as_str)),
        ("OsFamily", all(OsFamily::ALL, OsFamily::as_str)),
        (
            "RegisterEntryKind",
            all(RegisterEntryKind::ALL, RegisterEntryKind::as_str),
        ),
        ("ReplyStatus", all(ReplyStatus::ALL, ReplyStatus::as_str)),
        ("ReplyType", all(ReplyType::ALL, ReplyType::as_str)),
        ("RiskLevel", all(RiskLevel::ALL, RiskLevel::as_str)),
        (
            "StaffAccountStatus",
            all(StaffAccountStatus::ALL, StaffAccountStatus::as_str),
        ),
        (
            "StaffEventAction",
            all(StaffEventAction::ALL, StaffEventAction::as_str),
        ),
        ("StaffRole", all(StaffRole::ALL, StaffRole::as_str)),
        (
            "TranslationTargetType",
            all(TranslationTargetType::ALL, TranslationTargetType::as_str),
        ),
    ]
}

/// Replaces the derived `enum` lists of [`wire_enum_values`] with the wire values.
struct WireEnums;

impl Modify for WireEnums {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        let Some(components) = openapi.components.as_mut() else {
            return;
        };
        for (name, values) in wire_enum_values() {
            if let Some(RefOr::T(Schema::Object(schema))) = components.schemas.get_mut(name) {
                schema.enum_values = Some(values.into_iter().map(Value::from).collect());
            }
        }
    }
}

/// The sparse `PUT /admin/settings` patch schema (every key optional).
pub const SETTINGS_PATCH_SCHEMA: &str = "EditableSystemSettings";
/// The same keys as returned by the settings responses (every key required).
pub const SETTINGS_FULL_SCHEMA: &str = "SystemSettings";

/// `hz_core::EditableSystemSettings` doubles as the sparse PUT patch, so its
/// derived schema has no `required` list. The GET / PUT / reset responses
/// always carry every key: they reference a copy with all keys required.
struct FullSettings;

impl Modify for FullSettings {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        let Some(components) = openapi.components.as_mut() else {
            return;
        };
        let Some(RefOr::T(Schema::Object(patch))) =
            components.schemas.get_mut(SETTINGS_PATCH_SCHEMA)
        else {
            return;
        };
        // Keep the committed OpenAPI document independent of the commit-count build suffix
        // (runtime settings still report `hz_core::BUILD_VERSION`).
        if let Some(RefOr::T(Schema::Object(brand_version))) =
            patch.properties.get_mut("brandVersion")
        {
            brand_version.default = Some(Value::from(env!("CARGO_PKG_VERSION")));
        }
        let mut full = patch.clone();
        full.required = full.properties.keys().cloned().collect();
        full.description = Some(
            "Every live system setting (all keys always present; `aiApiKey` is `********` when set, else `\"\"`). `EditableSystemSettings` is the sparse patch of the same keys."
                .to_owned(),
        );
        components.schemas.insert(
            SETTINGS_FULL_SCHEMA.to_owned(),
            RefOr::T(Schema::Object(full)),
        );
        let target = format!("#/components/schemas/{SETTINGS_FULL_SCHEMA}");
        for (schema, properties) in [
            (
                "AdminSettingsResponse",
                &["settings", "factoryDefaults"][..],
            ),
            ("SettingsSavedResponse", &["settings"][..]),
        ] {
            let Some(RefOr::T(Schema::Object(object))) = components.schemas.get_mut(schema) else {
                continue;
            };
            for property in properties {
                if let Some(RefOr::Ref(reference)) = object.properties.get_mut(*property) {
                    reference.ref_location.clone_from(&target);
                }
            }
        }
    }
}

/// Schemas whose property `default`s the generated clients embed as their
/// fallback until the server answers (`shared/scripts/lib/openapi.ts` emits
/// `<Name>Defaults` in TypeScript and `<Name>.Defaults` in C#). Every property
/// of a listed schema must declare a `default`.
pub const CLIENT_DEFAULT_SCHEMAS: &[&str] = &["ConfigValidation"];
/// The schema extension that marks [`CLIENT_DEFAULT_SCHEMAS`].
pub const CLIENT_DEFAULTS_EXTENSION: &str = "x-hz-client-defaults";

struct ClientDefaults;

impl Modify for ClientDefaults {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        let Some(components) = openapi.components.as_mut() else {
            return;
        };
        for name in CLIENT_DEFAULT_SCHEMAS {
            if let Some(RefOr::T(Schema::Object(schema))) = components.schemas.get_mut(*name) {
                schema
                    .extensions
                    .get_or_insert_with(Default::default)
                    .insert(CLIENT_DEFAULTS_EXTENSION.to_owned(), Value::Bool(true));
            }
        }
    }
}

/// `POST` operations whose JSON body may be omitted (the handlers read an
/// empty body as `{}`). utoipa marks every typed body `required` (only an
/// `Option<T>` content opts out, and that would also document a JSON `null`).
pub const OPTIONAL_BODY_OPERATIONS: &[&str] = &[
    "/api/v1/session/logout",
    "/api/v1/admin/users/{id}/suspend",
    "/api/v1/admin/users/{id}/unsuspend",
    "/api/v1/admin/ai/test-connection",
    "/api/v1/admin/access-log/reviews",
];

struct OptionalBodies;

impl Modify for OptionalBodies {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        for path in OPTIONAL_BODY_OPERATIONS {
            if let Some(body) = openapi
                .paths
                .paths
                .get_mut(*path)
                .and_then(|item| item.post.as_mut())
                .and_then(|operation| operation.request_body.as_mut())
            {
                body.required = Some(Required::False);
            }
        }
    }
}

/// The merged document.
pub fn document() -> utoipa::openapi::OpenApi {
    let mut doc = BaseDoc::openapi();
    for part in [
        HealthApi::openapi(),
        ConfigApi::openapi(),
        DiagnosisApi::openapi(),
        SessionApi::openapi(),
        EventsApi::openapi(),
        LettersApi::openapi(),
        PoolApi::openapi(),
        RepliesApi::openapi(),
        FeedbackApi::openapi(),
        CommentsApi::openapi(),
        AiApi::openapi(),
        SupportApi::openapi(),
        TranslationsApi::openapi(),
        crate::routes::admin::openapi(),
        crate::mcp::McpApi::openapi(),
    ] {
        doc.merge(part);
    }
    // After the merge: the enum and settings schemas come from the parts.
    WireEnums.modify(&mut doc);
    FullSettings.modify(&mut doc);
    OptionalBodies.modify(&mut doc);
    ClientDefaults.modify(&mut doc);
    doc
}

/// Pretty JSON + trailing newline.
pub fn to_json() -> String {
    let mut json = document()
        .to_pretty_json()
        .expect("the OpenAPI document serializes");
    json.push('\n');
    json
}

/// Writes [`to_json`] to `path` (parent directories are created).
pub fn emit(path: &Path) -> std::io::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, to_json())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn document_is_deterministic_and_complete() {
        let a = to_json();
        assert_eq!(a, to_json(), "byte-identical across runs");
        assert!(a.ends_with("}\n"));
        let doc: serde_json::Value = serde_json::from_str(&a).unwrap();
        assert!(doc["openapi"].as_str().unwrap().starts_with("3.1"));
        assert_eq!(doc["info"]["title"], "46Hz API");
        for path in [
            "/api/v1/health",
            "/api/v1/config/public",
            "/api/v1/diagnosis",
            "/api/v1/diagnosis/ping",
            "/api/v1/diagnosis/stream",
            "/api/v1/session/onboard",
            "/api/v1/session/recover",
            "/api/v1/session/rotate-code",
            "/api/v1/session/preferences",
            "/api/v1/session/me",
            "/api/v1/session/logout",
            "/api/v1/session/records",
            "/api/v1/session/mailbox",
            "/api/v1/session/mailbox/delete",
            "/api/v1/events/stream",
            "/api/v1/events/letters/{id}",
        ] {
            assert!(doc["paths"].get(path).is_some(), "missing path {path}");
        }
        let schemas = doc["components"]["schemas"].as_object().unwrap();
        for name in [
            "ErrorBody",
            "ErrorCode",
            "FieldError",
            "HealthResponse",
            "PublicConfig",
            "ConfigPrivacy",
            "DiagnosisResponse",
            "DiagnosisOrigin",
            "DiagnosisConnection",
            "DiagnosisSeal",
            "DiagnosisMailbox",
            "DiagnosisSession",
            "DiagnosisCounts",
            "DiagnosisPing",
            "DiagnosisStreamEvent",
            "AiProcessingRegion",
            "UserProfile",
            "OnboardResponse",
            "OnboardAgeRange",
            "MyRecordsResponse",
            "MyOriginRecord",
            "MySealedCopy",
            "MyProvision",
            "MailboxResponse",
            "MeResponse",
            "LeaseUpdated",
            "HeartbeatEvent",
            "AgeRange",
            "ReplyType",
        ] {
            assert!(schemas.contains_key(name), "missing schema {name}");
        }
        // The UDP origin probe and the monthly register notes are gone
        // (schema 17): no route, schema or property is left of them.
        for name in ["OriginProbe", "DiagnosisProbe", "CreateRegisterNoteRequest"] {
            assert!(!schemas.contains_key(name), "{name} is removed");
        }
        for path in [
            "/api/v1/origin-probes",
            "/api/v1/admin/requests/register/notes",
        ] {
            assert!(doc["paths"].get(path).is_none(), "{path} is removed");
        }
        assert!(
            schemas["DiagnosisResponse"]["properties"]
                .get("udpProbe")
                .is_none()
        );
        let profile = &schemas["UserProfile"]["properties"];
        assert!(
            profile.get("anonymousHandle").is_some(),
            "camelCase properties"
        );
        // The privacy policy's facts are optional (absent while unpublished)
        // and the processing region is an UPPER_SNAKE enum.
        let privacy = &schemas["ConfigPrivacy"];
        for fact in [
            "operatorName",
            "officerName",
            "contact",
            "aiProcessorName",
            "aiProcessingRegion",
            "aiProcessingCountry",
            "policyEffectiveDate",
            "staffAccessLogRetentionMonths",
            "staffCodeAlone",
            "staffCodeBanDays",
        ] {
            assert!(privacy["properties"].get(fact).is_some(), "{fact}");
            assert!(
                !privacy["required"]
                    .as_array()
                    .is_some_and(|r| r.contains(&Value::from(fact))),
                "{fact} is optional"
            );
        }
        assert!(privacy["properties"].get("udpProbeEnabled").is_none());
        assert_eq!(
            schemas["AiProcessingRegion"]["enum"],
            serde_json::json!(["DOMESTIC", "OVERSEAS"])
        );
        assert!(
            profile.get("migrationCodeHash").is_none(),
            "no credential digests"
        );
        let lease = &schemas["LeaseUpdated"]["properties"];
        assert!(
            lease.get("responderId").is_none(),
            "skipped routing fields stay private"
        );
        let schemes = doc["components"]["securitySchemes"].as_object().unwrap();
        assert!(schemes.contains_key("sessionCookie") && schemes.contains_key("bearerAuth"));
        assert!(doc["paths"]["/api/v1/health"]["get"]["operationId"] == "getHealth");
    }

    fn wire<T: serde::Serialize>(all: &[T]) -> Value {
        Value::Array(
            all.iter()
                .map(|v| serde_json::to_value(v).unwrap())
                .collect(),
        )
    }

    /// Every `enum` list anywhere in the document.
    fn enum_lists<'a>(value: &'a Value, path: String, out: &mut Vec<(String, &'a Value)>) {
        match value {
            Value::Array(items) => {
                for (i, item) in items.iter().enumerate() {
                    enum_lists(item, format!("{path}[{i}]"), out);
                }
            }
            Value::Object(map) => {
                for (key, item) in map {
                    if key == "enum" && item.is_array() {
                        out.push((path.clone(), item));
                    } else {
                        enum_lists(item, format!("{path}.{key}"), out);
                    }
                }
            }
            _ => {}
        }
    }

    #[test]
    fn enums_document_the_wire_values() {
        let doc: Value = serde_json::from_str(&to_json()).unwrap();
        let schemas = &doc["components"]["schemas"];
        let expected = [
            ("AccessLogOutcome", wire(AccessLogOutcome::ALL)),
            ("ActorRole", wire(ActorRole::ALL)),
            ("AgeRange", wire(AgeRange::ALL)),
            ("DisclosureGround", wire(DisclosureGround::ALL)),
            ("DisclosureItemKind", wire(DisclosureItemKind::ALL)),
            ("ErrorCode", wire(ErrorCode::ALL)),
            ("HoldEnd", wire(HoldEnd::ALL)),
            ("HoldTargetType", wire(HoldTargetType::ALL)),
            ("LetterPool", wire(LetterPool::ALL)),
            ("LetterStatus", wire(LetterStatus::ALL)),
            ("MaskState", wire(MaskState::ALL)),
            ("MatchStatus", wire(MatchStatus::ALL)),
            ("ModerationTargetType", wire(ModerationTargetType::ALL)),
            ("OnboardAgeRange", wire(OnboardAgeRange::ALL)),
            ("OriginTargetType", wire(OriginTargetType::ALL)),
            ("OriginTier", wire(OriginTier::ALL)),
            ("OsFamily", wire(OsFamily::ALL)),
            ("RegisterEntryKind", wire(RegisterEntryKind::ALL)),
            ("ReplyStatus", wire(ReplyStatus::ALL)),
            ("ReplyType", wire(ReplyType::ALL)),
            ("RiskLevel", wire(RiskLevel::ALL)),
            ("StaffAccountStatus", wire(StaffAccountStatus::ALL)),
            ("StaffEventAction", wire(StaffEventAction::ALL)),
            ("StaffRole", wire(StaffRole::ALL)),
            ("TranslationTargetType", wire(TranslationTargetType::ALL)),
        ];
        assert_eq!(expected.len(), wire_enum_values().len());
        for (name, values) in &expected {
            assert_eq!(&schemas[*name]["enum"], values, "{name}");
        }
        assert_eq!(
            schemas["AgeRange"]["enum"],
            serde_json::json!(["UNDER_18", "ADULT"])
        );
        // Staff roles (ADMIN, MODERATOR — COUNSELOR was unified into MODERATOR
        // in schema 20), actor roles (keeps COUNSELOR for historical audit
        // rows) and letter pools.
        assert_eq!(
            schemas["StaffRole"]["enum"],
            serde_json::json!(["ADMIN", "MODERATOR"])
        );
        assert_eq!(
            schemas["ActorRole"]["enum"],
            serde_json::json!(["ADMIN", "MODERATOR", "SYSTEM", "COUNSELOR"])
        );
        assert_eq!(
            schemas["LetterPool"]["enum"],
            serde_json::json!(["PEER", "COUNSELOR"])
        );
        // Requests from authorities (P9): the grounds, and that a provision
        // target is a letter, reply or comment while a preservation target
        // may also be a person or a sealed copy.
        assert_eq!(
            schemas["DisclosureGround"]["enum"],
            serde_json::json!([
                "WARRANT",
                "COURT_APPROVED_REQUEST",
                "COURT_ORDER",
                "EMERGENCY",
                "PRESERVATION",
                "SUBJECT_REQUEST"
            ])
        );
        assert_eq!(
            schemas["ProvisionTargetDto"]["properties"]["targetType"]["$ref"],
            "#/components/schemas/OriginTargetType"
        );
        assert_eq!(
            schemas["HoldTargetDto"]["properties"]["targetType"]["$ref"],
            "#/components/schemas/HoldTargetType"
        );
        // A provision never documents a sealed value or a text in clear: the
        // only carrier is the bundle file, whose items are all sealed.
        let provision = schemas["ProvisionResponse"]["properties"]
            .as_object()
            .unwrap();
        let mut carried: Vec<&str> = provision.keys().map(String::as_str).collect();
        carried.sort_unstable();
        assert_eq!(
            carried,
            [
                "bundleBase64",
                "bundleFileName",
                "entry",
                "items",
                "provision"
            ]
        );
        for hidden in ["sealed", "rawText", "text", "ip", "userAgent"] {
            assert!(
                schemas["DisclosureItemDto"]["properties"]
                    .get(hidden)
                    .is_none(),
                "{hidden}"
            );
        }
        // `UNDER_14` exists in the onboarding request only, never in a
        // response (the stored `AgeRange` stays as the compat baseline has it).
        assert_eq!(
            schemas["OnboardAgeRange"]["enum"],
            serde_json::json!(["UNDER_14", "UNDER_18", "ADULT"])
        );
        assert_eq!(
            schemas["OnboardRequest"]["properties"]["ageRange"]["$ref"],
            "#/components/schemas/OnboardAgeRange"
        );
        assert_eq!(
            schemas["UserProfile"]["properties"]["ageRange"]["$ref"],
            "#/components/schemas/AgeRange"
        );
        let mut required: Vec<&str> = schemas["OnboardRequest"]["required"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        required.sort_unstable();
        assert_eq!(
            required,
            [
                "ageRange",
                "consentVersion",
                "preferredReplyType",
                "sensitiveConsent"
            ]
        );
        assert!(
            schemas["ErrorCode"]["enum"]
                .as_array()
                .unwrap()
                .contains(&Value::from("LOCKED_BY_ANOTHER"))
        );

        // No enum anywhere documents a Rust variant name (`Adult`,
        // `RoutedToSupport`): values are UPPER_SNAKE or lower case.
        let mut lists = Vec::new();
        enum_lists(&doc, String::new(), &mut lists);
        assert!(lists.len() >= expected.len());
        for (path, list) in lists {
            for value in list.as_array().unwrap() {
                let Some(text) = value.as_str() else { continue };
                let upper = !text.chars().any(|c| c.is_ascii_lowercase());
                let lower = !text.chars().any(|c| c.is_ascii_uppercase());
                assert!(upper || lower, "{path}: mixed-case enum value {text:?}");
            }
        }
    }

    #[test]
    fn settings_responses_require_every_key_and_the_patch_stays_sparse() {
        let doc: Value = serde_json::from_str(&to_json()).unwrap();
        let schemas = &doc["components"]["schemas"];
        let patch = &schemas[SETTINGS_PATCH_SCHEMA];
        assert!(patch.get("required").is_none(), "the PUT patch is sparse");
        let full = &schemas[SETTINGS_FULL_SCHEMA];
        assert_eq!(full["properties"], patch["properties"]);
        assert_eq!(
            full["properties"]["brandVersion"]["default"],
            Value::from(env!("CARGO_PKG_VERSION"))
        );
        let mut required: Vec<String> = full["required"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect();
        required.sort();
        let factory = serde_json::to_value(hz_core::EditableSystemSettings::factory()).unwrap();
        let mut sent: Vec<String> = factory.as_object().unwrap().keys().cloned().collect();
        sent.sort();
        assert_eq!(required, sent, "every key the server sends is required");

        let full_ref = format!("#/components/schemas/{SETTINGS_FULL_SCHEMA}");
        for (schema, property) in [
            ("AdminSettingsResponse", "settings"),
            ("AdminSettingsResponse", "factoryDefaults"),
            ("SettingsSavedResponse", "settings"),
        ] {
            assert_eq!(
                schemas[schema]["properties"][property]["$ref"], full_ref,
                "{schema}.{property}"
            );
        }
        let put = &doc["paths"]["/api/v1/admin/settings"]["put"]["requestBody"];
        assert_eq!(
            put["content"]["application/json"]["schema"]["$ref"],
            format!("#/components/schemas/{SETTINGS_PATCH_SCHEMA}")
        );
    }

    #[test]
    fn optional_request_bodies_are_not_required() {
        let doc: Value = serde_json::from_str(&to_json()).unwrap();
        assert_eq!(OPTIONAL_BODY_OPERATIONS.len(), 5);
        for path in OPTIONAL_BODY_OPERATIONS {
            let body = &doc["paths"][*path]["post"]["requestBody"];
            assert!(body.is_object(), "{path} documents its body");
            assert_eq!(body["required"], Value::Bool(false), "{path}");
            let schema = &body["content"]["application/json"]["schema"];
            assert!(
                schema["$ref"]
                    .as_str()
                    .is_some_and(|r| r.starts_with("#/components/schemas/")),
                "{path} keeps the plain typed schema (no `null` body): {schema}"
            );
        }
        // Required bodies stay required.
        assert_eq!(
            doc["paths"]["/api/v1/session/onboard"]["post"]["requestBody"]["required"],
            Value::Bool(true)
        );
    }

    #[test]
    fn client_default_schemas_document_every_default() {
        let doc: Value = serde_json::from_str(&to_json()).unwrap();
        let schemas = doc["components"]["schemas"].as_object().unwrap();
        let marked: Vec<&str> = schemas
            .iter()
            .filter(|(_, schema)| schema.get(CLIENT_DEFAULTS_EXTENSION).is_some())
            .map(|(name, _)| name.as_str())
            .collect();
        assert_eq!(marked, CLIENT_DEFAULT_SCHEMAS, "only the listed schemas");
        for name in CLIENT_DEFAULT_SCHEMAS {
            let schema = &schemas[*name];
            assert_eq!(schema[CLIENT_DEFAULTS_EXTENSION], Value::Bool(true));
            for (property, value) in schema["properties"].as_object().unwrap() {
                assert!(value.get("default").is_some(), "{name}.{property}");
            }
        }

        // The documented defaults are the limits the routes enforce, and the
        // marker does not make any property optional.
        let enforced =
            serde_json::to_value(crate::api::config::ConfigValidation::default()).unwrap();
        let validation = &schemas["ConfigValidation"];
        let enforced = enforced.as_object().unwrap();
        assert_eq!(enforced["letterMin"], crate::api::limits::LETTER_MIN);
        assert_eq!(enforced["replyMax"], crate::api::limits::REPLY_MAX);
        assert_eq!(
            validation["properties"].as_object().unwrap().len(),
            enforced.len()
        );
        for (key, value) in enforced {
            assert_eq!(&validation["properties"][key]["default"], value, "{key}");
        }
        assert_eq!(
            validation["required"].as_array().unwrap().len(),
            enforced.len()
        );
    }

    #[test]
    fn emit_writes_the_file() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("nested").join("openapi.v1.json");
        emit(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), to_json());
    }

    fn collect_property_names<'a>(value: &'a Value, out: &mut Vec<&'a str>) {
        match value {
            Value::Array(items) => {
                for item in items {
                    collect_property_names(item, out);
                }
            }
            Value::Object(map) => {
                if let Some(props) = map.get("properties").and_then(Value::as_object) {
                    for key in props.keys() {
                        out.push(key.as_str());
                    }
                }
                for item in map.values() {
                    collect_property_names(item, out);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn no_non_diagnosis_schema_exposes_origin_fields() {
        const SENSITIVE_ORIGIN_PROPS: &[&str] = &[
            "ip",
            "port",
            "userAgent",
            "reportedDeviceModel",
            "reportedOs",
            "serverIp",
            "serverPort",
        ];
        let doc: Value = serde_json::from_str(&to_json()).unwrap();
        let schemas = doc["components"]["schemas"].as_object().unwrap();

        let mut diagnosis_props = Vec::new();
        collect_property_names(&schemas["DiagnosisOrigin"], &mut diagnosis_props);
        for prop in SENSITIVE_ORIGIN_PROPS {
            assert!(
                diagnosis_props.contains(prop),
                "DiagnosisOrigin must document {prop}"
            );
        }

        for (name, schema) in schemas {
            if name.starts_with("Diagnosis") {
                continue;
            }
            let mut props = Vec::new();
            collect_property_names(schema, &mut props);
            for sensitive in SENSITIVE_ORIGIN_PROPS {
                assert!(
                    !props.contains(sensitive),
                    "non-Diagnosis schema {name} must not expose {sensitive}"
                );
            }
        }
    }
}
