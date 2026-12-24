//! Live, admin-editable settings.
//!
//! Boot layering (lowest → highest): factory → `settings.toml` →
//! `.settings.override.json` → `system_settings` DB row. A malformed
//! `settings.toml` is fatal (operator-authored); a malformed override file or
//! DB row is skipped with a warning so a bad admin save can never brick boot.
//!
//! `aiApiKey` at rest (contract §9): with `HZ_SETTINGS_ENCRYPTION_KEY` it is
//! stored as `enc:v1:…` (AES-256-GCM) in the DB row and the override file;
//! without it an admin-entered key is kept in memory only. Reads are
//! redacted (`********`) and a patch carrying `********` keeps the stored key.

use std::path::PathBuf;

use chrono::{DateTime, Utc};
use hz_core::moderation::{action, reason};
use hz_core::settings::{
    FieldError, REDACTED_SECRET, SettingsError, SettingsFile, SharedSettings, shared, snapshot,
    write_override_json,
};
use hz_core::{EditableSystemSettings, StaffActor};
use hz_storage::{DynStorage, SettingsAudit, StorageError};
use serde_json::{Map, Value};

use crate::error::ApiError;
use crate::secrets::SettingsCipher;

const AI_API_KEY: &str = "aiApiKey";
const BRAND_VERSION: &str = "brandVersion";

#[derive(Debug, Clone, Default)]
pub struct SettingsPaths {
    pub toml: Option<PathBuf>,
    pub override_json: Option<PathBuf>,
}

/// Non-fatal findings while loading (operator log; never contains values).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsWarning {
    OverrideFileUnreadable,
    OverrideFileInvalid,
    DatabaseRowInvalid,
    /// An `enc:v1:` key could not be decrypted (missing or wrong key).
    EncryptedKeyUnreadable,
    /// A v0.2.2-style plaintext key was found at rest.
    PlaintextKeyAtRest,
}

#[derive(Debug, thiserror::Error)]
pub enum SettingsStoreError {
    #[error("settings validation failed")]
    Invalid(Vec<FieldError>),
    #[error("settings.toml is invalid: {0}")]
    File(String),
    #[error(transparent)]
    Storage(#[from] StorageError),
}

impl From<SettingsStoreError> for ApiError {
    fn from(err: SettingsStoreError) -> Self {
        match err {
            SettingsStoreError::Invalid(fields) => ApiError::validation(fields),
            SettingsStoreError::Storage(e) => e.into(),
            SettingsStoreError::File(_) => ApiError::internal(),
        }
    }
}

pub struct SettingsStore {
    live: SharedSettings,
    storage: DynStorage,
    paths: SettingsPaths,
    cipher: Option<SettingsCipher>,
    /// Factory + `settings.toml` at boot (fallback for resets).
    base: EditableSystemSettings,
    warnings: Vec<SettingsWarning>,
    writes: tokio::sync::Mutex<()>,
}

impl std::fmt::Debug for SettingsStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SettingsStore")
            .field("paths", &self.paths)
            .field("encrypts_at_rest", &self.cipher.is_some())
            .finish_non_exhaustive()
    }
}

fn known_keys() -> Map<String, Value> {
    match serde_json::to_value(EditableSystemSettings::factory()) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

fn read_toml_layer(path: Option<&PathBuf>) -> Result<EditableSystemSettings, SettingsStoreError> {
    let factory = EditableSystemSettings::factory();
    let Some(path) = path.filter(|p| p.exists()) else {
        return Ok(factory);
    };
    let text =
        std::fs::read_to_string(path).map_err(|e| SettingsStoreError::File(e.to_string()))?;
    let file = SettingsFile::parse(&text).map_err(|e| SettingsStoreError::File(e.to_string()))?;
    for key in file.retired_keys() {
        let reason = if key == "staff.passkeys_max" {
            "WebAuthn passkeys were retired in favor of three-word sign-in"
        } else if key.starts_with("staff.") {
            "staff sign in with three generated words without account lockouts"
        } else if key == "compliance.disclosure_notice_delay_days" {
            "an emergency provision now shows to the person at once"
        } else {
            "the per-user IP trace was replaced by sealed origin records"
        };
        tracing::warn!(
            key,
            "settings.toml sets a retired key ({reason}); it is ignored, delete it"
        );
    }
    let merged = file.apply_to(&factory).normalized();
    merged.validate().map_err(|e| match e {
        SettingsError::Invalid(fields) => SettingsStoreError::Invalid(fields),
        other => SettingsStoreError::File(other.to_string()),
    })?;
    Ok(merged)
}

/// Parses and validates `settings.toml` the way a starting server does (a
/// missing file is fine: the factory values apply). The error names the
/// problem, never a value.
pub fn check_settings_file(path: &std::path::Path) -> Result<(), String> {
    match read_toml_layer(Some(&path.to_path_buf())) {
        Ok(_) => Ok(()),
        Err(SettingsStoreError::Invalid(fields)) => Err(format!(
            "invalid settings: {}",
            fields
                .iter()
                .map(|field| format!("{} ({})", field.field, field.code))
                .collect::<Vec<_>>()
                .join(", ")
        )),
        Err(other) => Err(other.to_string()),
    }
}

impl SettingsStore {
    /// Boot load (see the module docs for the layering rules).
    pub async fn load(
        storage: DynStorage,
        paths: SettingsPaths,
        cipher: Option<SettingsCipher>,
    ) -> Result<Self, SettingsStoreError> {
        let base = read_toml_layer(paths.toml.as_ref())?;
        let mut store = Self {
            live: shared(base.clone()),
            storage,
            paths,
            cipher,
            base: base.clone(),
            warnings: Vec::new(),
            writes: tokio::sync::Mutex::new(()),
        };
        let mut current = base;

        if let Some(path) = store.paths.override_json.clone().filter(|p| p.exists()) {
            match std::fs::read_to_string(&path) {
                Ok(text) => match serde_json::from_str::<Value>(&text) {
                    Ok(value) => {
                        current =
                            store.apply_layer(current, value, SettingsWarning::OverrideFileInvalid)
                    }
                    Err(_) => store.warnings.push(SettingsWarning::OverrideFileInvalid),
                },
                Err(_) => store.warnings.push(SettingsWarning::OverrideFileUnreadable),
            }
        }
        match store.storage.load_settings_json().await {
            Ok(Some(mut value)) => {
                // A row without `brandVersion` follows the build (see
                // `at_rest_json`): an older override file must not win then.
                if let Some(map) = value.as_object_mut() {
                    map.entry(BRAND_VERSION)
                        .or_insert_with(|| Value::String(store.base.brand_version.clone()));
                }
                current = store.apply_layer(current, value, SettingsWarning::DatabaseRowInvalid)
            }
            Ok(None) => {}
            Err(StorageError::Corrupt(_)) => {
                store.warnings.push(SettingsWarning::DatabaseRowInvalid)
            }
            Err(e) => return Err(e.into()),
        }
        store.live = shared(current);
        Ok(store)
    }

    /// A store over already-built settings (tests and tools); nothing is read.
    pub fn from_settings(
        storage: DynStorage,
        settings: EditableSystemSettings,
        paths: SettingsPaths,
        cipher: Option<SettingsCipher>,
    ) -> Self {
        Self {
            live: shared(settings.clone()),
            storage,
            paths,
            cipher,
            base: settings,
            warnings: Vec::new(),
            writes: tokio::sync::Mutex::new(()),
        }
    }

    /// Merges one stored layer; an invalid layer is skipped with `invalid`.
    fn apply_layer(
        &mut self,
        current: EditableSystemSettings,
        value: Value,
        invalid: SettingsWarning,
    ) -> EditableSystemSettings {
        let Value::Object(map) = value else {
            self.warnings.push(invalid);
            return current;
        };
        let known = known_keys();
        let mut layer: Map<String, Value> = map
            .into_iter()
            .filter(|(k, _)| known.contains_key(k))
            .collect();
        if let Some(Value::String(key)) = layer.get(AI_API_KEY).cloned() {
            match self.decode_key(&key) {
                Some(plain) => {
                    layer.insert(AI_API_KEY.into(), Value::String(plain));
                }
                None => {
                    layer.remove(AI_API_KEY);
                }
            }
        }
        match current.merged_with(&Value::Object(layer)) {
            Ok(merged) => {
                let merged = merged.normalized();
                if merged.validate().is_ok() {
                    merged
                } else {
                    self.warnings.push(invalid);
                    current
                }
            }
            Err(_) => {
                self.warnings.push(invalid);
                current
            }
        }
    }

    /// At-rest key → in-memory plaintext. `None` drops the stored value.
    fn decode_key(&mut self, stored: &str) -> Option<String> {
        if stored.is_empty() {
            return Some(String::new());
        }
        if stored == REDACTED_SECRET {
            return None;
        }
        if SettingsCipher::is_encrypted(stored) {
            return match self.cipher.as_ref().map(|c| c.decrypt(stored)) {
                Some(Ok(plain)) => Some(plain),
                _ => {
                    self.warnings.push(SettingsWarning::EncryptedKeyUnreadable);
                    None
                }
            };
        }
        self.warnings.push(SettingsWarning::PlaintextKeyAtRest);
        Some(stored.to_owned())
    }

    pub fn shared(&self) -> SharedSettings {
        self.live.clone()
    }

    /// `[ai] base_url` of factory ← `settings.toml` (`""` when unset): the
    /// operator's own setting, which the admin API cannot change, as opposed
    /// to the live `aiBaseUrl`.
    pub fn operator_ai_base_url(&self) -> &str {
        &self.base.ai_base_url
    }

    pub fn snapshot(&self) -> EditableSystemSettings {
        snapshot(&self.live)
    }

    /// The live settings with `aiApiKey` redacted.
    pub fn redacted(&self) -> EditableSystemSettings {
        self.snapshot().redacted()
    }

    pub fn ai_api_key_configured(&self) -> bool {
        !self.snapshot().ai_api_key.is_empty()
    }

    pub fn encrypts_at_rest(&self) -> bool {
        self.cipher.is_some()
    }

    pub fn warnings(&self) -> &[SettingsWarning] {
        &self.warnings
    }

    /// The camelCase JSON written to the DB row and override file: the key
    /// encrypted, or blanked when no encryption key is configured.
    pub fn at_rest_json(&self, settings: &EditableSystemSettings) -> Value {
        let mut value = serde_json::to_value(settings).unwrap_or(Value::Null);
        if let Some(map) = value.as_object_mut() {
            let stored = match (&self.cipher, settings.ai_api_key.is_empty()) {
                (_, true) => String::new(),
                (Some(cipher), false) => cipher.encrypt(&settings.ai_api_key),
                (None, false) => String::new(),
            };
            map.insert(AI_API_KEY.into(), Value::String(stored));
            // The factory `brandVersion` is the running build's version: a save
            // that leaves it alone must not pin it, or an upgraded server would
            // keep reporting the version of the build an admin last saved with.
            if settings.brand_version == self.base.brand_version {
                map.remove(BRAND_VERSION);
            }
        }
        value
    }

    /// Validates a sparse camelCase patch against the live settings and
    /// returns the normalized result without applying it.
    pub fn preview(&self, patch: &Value) -> Result<EditableSystemSettings, SettingsStoreError> {
        let current = self.snapshot();
        let Some(map) = patch.as_object() else {
            return Err(SettingsStoreError::Invalid(vec![FieldError::new(
                "*", "type",
            )]));
        };
        let mut map = map.clone();
        if map.get(AI_API_KEY).and_then(Value::as_str) == Some(REDACTED_SECRET) {
            map.remove(AI_API_KEY);
        }
        let fresh_key = map
            .get(AI_API_KEY)
            .and_then(Value::as_str)
            .is_some_and(|k| !k.trim().is_empty());
        let base = serde_json::to_value(&current).unwrap_or(Value::Null);
        let mut type_errors = Vec::new();
        for (key, value) in &map {
            match base.get(key) {
                None => type_errors.push(FieldError::new(key, "unknown_field")),
                Some(_) if value.is_null() => {}
                Some(expected) => {
                    let single = Value::Object(Map::from_iter([(key.clone(), value.clone())]));
                    if !same_json_kind(expected, value) || current.merged_with(&single).is_err() {
                        type_errors.push(FieldError::new(key, "type"));
                    }
                }
            }
        }
        if !type_errors.is_empty() {
            return Err(SettingsStoreError::Invalid(type_errors));
        }
        let merged = current
            .merged_with(&Value::Object(map))
            .map_err(|e| match e {
                SettingsError::Invalid(fields) => SettingsStoreError::Invalid(fields),
                _ => SettingsStoreError::Invalid(vec![FieldError::new("*", "type")]),
            })?;
        merged.validate().map_err(|e| match e {
            SettingsError::Invalid(fields) => SettingsStoreError::Invalid(fields),
            _ => SettingsStoreError::Invalid(vec![FieldError::new("*", "type")]),
        })?;
        let mut next = merged.normalized();
        // The stored key is bound to the provider and endpoint it was entered
        // for: moving either without typing a new key drops it, so a masked
        // key can never be replayed to an endpoint of the editor's choosing.
        if !fresh_key && !same_ai_endpoint(&current, &next) {
            next.ai_api_key.clear();
        }
        Ok(next)
    }

    /// `PUT /admin/settings`: validate → persist (DB row + audit in one
    /// transaction, then the override file) → swap the live settings.
    /// Returns the new settings redacted.
    pub async fn update(
        &self,
        patch: &Value,
        actor: &StaffActor,
        now: DateTime<Utc>,
    ) -> Result<EditableSystemSettings, SettingsStoreError> {
        let _guard = self.writes.lock().await;
        let previous = self.snapshot();
        let next = self.preview(patch)?;
        let runtime_only_key = self.cipher.is_none() && !next.ai_api_key.is_empty();
        let audit = SettingsAudit {
            action: action::SYSTEM_SETTINGS_UPDATED.to_owned(),
            reason: reason::settings_updated_for(Some(&previous), &next),
            previous_status: "LIVE".to_owned(),
            new_status: if runtime_only_key {
                "RUNTIME_OVERRIDDEN"
            } else {
                "PERSISTED"
            }
            .to_owned(),
            actor: actor.clone(),
        };
        let at_rest = self.at_rest_json(&next);
        self.storage
            .save_settings_json(&at_rest, audit, now)
            .await?;
        self.write_override(&at_rest);
        self.swap(next.clone());
        Ok(next.redacted())
    }

    /// `POST /admin/settings/reset`: back to factory ← `settings.toml`; the DB
    /// layer becomes `{}` (no override), the override file is removed.
    pub async fn reset(
        &self,
        actor: &StaffActor,
        now: DateTime<Utc>,
    ) -> Result<EditableSystemSettings, SettingsStoreError> {
        let _guard = self.writes.lock().await;
        let base = read_toml_layer(self.paths.toml.as_ref()).unwrap_or_else(|_| self.base.clone());
        let audit = SettingsAudit {
            action: action::SYSTEM_SETTINGS_RESET.to_owned(),
            reason: reason::SETTINGS_RESET.to_owned(),
            previous_status: "CUSTOM".to_owned(),
            new_status: "FACTORY_DEFAULT".to_owned(),
            actor: actor.clone(),
        };
        self.storage
            .save_settings_json(&Value::Object(Map::new()), audit, now)
            .await?;
        if let Some(path) = &self.paths.override_json {
            match std::fs::remove_file(path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => tracing::warn!("could not remove the settings override file"),
            }
        }
        self.swap(base.clone());
        Ok(base.redacted())
    }

    fn write_override(&self, at_rest: &Value) {
        let Some(path) = &self.paths.override_json else {
            return;
        };
        // The at-rest value as stored in the DB row, not a typed round trip:
        // that would fill in the `brandVersion` `at_rest_json` left out.
        if write_override_json(path, at_rest).is_err() {
            tracing::warn!(
                "could not write the settings override file; the database row is authoritative"
            );
        }
    }

    /// Replaces the live settings without persisting or auditing them
    /// (tests and tools only; admin edits go through [`SettingsStore::update`]).
    pub fn set_live(&self, settings: EditableSystemSettings) {
        self.swap(settings);
    }

    fn swap(&self, next: EditableSystemSettings) {
        match self.live.write() {
            Ok(mut guard) => *guard = next,
            Err(poisoned) => *poisoned.into_inner() = next,
        }
    }
}

/// Same AI provider and base URL (case-insensitive provider, trimmed URL
/// without trailing slashes).
fn same_ai_endpoint(a: &EditableSystemSettings, b: &EditableSystemSettings) -> bool {
    let url = |s: &EditableSystemSettings| s.ai_base_url.trim().trim_end_matches('/').to_owned();
    a.ai_default_provider
        .trim()
        .eq_ignore_ascii_case(b.ai_default_provider.trim())
        && url(a) == url(b)
}

fn same_json_kind(expected: &Value, actual: &Value) -> bool {
    match (expected, actual) {
        (Value::String(_), Value::String(_)) | (Value::Bool(_), Value::Bool(_)) => true,
        (Value::Number(e), Value::Number(a)) => {
            // Integer settings reject fractions; floats accept any number.
            if e.is_f64() { true } else { !a.is_f64() }
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hz_core::StaffRole;
    use hz_core::settings::DEFAULT_AI_SYSTEM_PROMPT;
    use hz_storage::testing::temp_storage;
    use serde_json::json;

    use super::*;

    fn cipher() -> SettingsCipher {
        SettingsCipher::new(&[5u8; 32]).unwrap()
    }

    async fn storage() -> (DynStorage, tempfile::TempDir) {
        let (sql, dir) = temp_storage().await;
        (Arc::new(sql), dir)
    }

    #[tokio::test]
    async fn layers_apply_in_order_and_bad_layers_are_skipped() {
        let (db, dir) = storage().await;
        let toml = dir.path().join("settings.toml");
        std::fs::write(
            &toml,
            "[resonance]\ndefault_max_replies = 5\n[claiming]\nlease_duration_minutes = 20\n",
        )
        .unwrap();
        let override_json = dir.path().join("override.json");
        std::fs::write(
            &override_json,
            r#"{"leaseDurationMinutes":11,"brandName":"Studio","futureSetting":true}"#,
        )
        .unwrap();
        db.save_settings_json(
            &json!({"brandName":"From DB","deliveryDelaySeconds":0}),
            SettingsAudit {
                action: "SYSTEM_SETTINGS_UPDATED".into(),
                reason: "test".into(),
                previous_status: "LIVE".into(),
                new_status: "PERSISTED".into(),
                actor: hz_storage::testing::test_actor(StaffRole::Admin),
            },
            Utc::now(),
        )
        .await
        .unwrap();
        let paths = SettingsPaths {
            toml: Some(toml),
            override_json: Some(override_json.clone()),
        };
        let store = SettingsStore::load(db.clone(), paths.clone(), None)
            .await
            .unwrap();
        let s = store.snapshot();
        assert_eq!(s.default_max_replies, 5, "settings.toml");
        assert_eq!(s.lease_duration_minutes, 11, "override file beats toml");
        assert_eq!(s.brand_name, "From DB", "DB row beats the override file");
        assert_eq!(s.delivery_delay_seconds, 0);
        assert!(store.warnings().is_empty(), "{:?}", store.warnings());

        // An invalid override layer is skipped, not fatal.
        std::fs::write(&override_json, r#"{"defaultMaxReplies":999}"#).unwrap();
        let store = SettingsStore::load(db.clone(), paths.clone(), None)
            .await
            .unwrap();
        assert_eq!(store.snapshot().default_max_replies, 5);
        assert_eq!(store.warnings(), &[SettingsWarning::OverrideFileInvalid]);
        std::fs::write(&override_json, "{not json").unwrap();
        assert!(
            SettingsStore::load(db.clone(), paths.clone(), None)
                .await
                .is_ok()
        );

        // A malformed settings.toml is fatal.
        std::fs::write(paths.toml.as_ref().unwrap(), "[resonance\n").unwrap();
        assert!(matches!(
            SettingsStore::load(db, paths, None).await,
            Err(SettingsStoreError::File(_))
        ));
    }

    #[tokio::test]
    async fn api_key_is_encrypted_at_rest_and_redacted_on_read() {
        let (db, dir) = storage().await;
        let override_json = dir.path().join("override.json");
        let paths = SettingsPaths {
            toml: None,
            override_json: Some(override_json.clone()),
        };
        let store = SettingsStore::load(db.clone(), paths.clone(), Some(cipher()))
            .await
            .unwrap();
        let redacted = store
            .update(
                &json!({"aiApiKey":"AQ.real-key","aiModel":"gemini-4-argon"}),
                &hz_storage::testing::test_actor(StaffRole::Admin),
                Utc::now(),
            )
            .await
            .unwrap();
        assert_eq!(redacted.ai_api_key, REDACTED_SECRET);
        assert_eq!(store.snapshot().ai_api_key, "AQ.real-key");
        assert!(store.ai_api_key_configured());

        let row = db.load_settings_json().await.unwrap().unwrap();
        let stored = row["aiApiKey"].as_str().unwrap();
        assert!(stored.starts_with("enc:v1:"), "{stored}");
        let file = std::fs::read_to_string(&override_json).unwrap();
        assert!(!file.contains("AQ.real-key"));
        assert!(file.contains("enc:v1:"));

        // The mask keeps the stored key; other fields still change.
        store
            .update(
                &json!({"aiApiKey":"********","brandName":"Kept"}),
                &hz_storage::testing::test_actor(StaffRole::Admin),
                Utc::now(),
            )
            .await
            .unwrap();
        assert_eq!(store.snapshot().ai_api_key, "AQ.real-key");

        // Restart with the key: decrypted. Without / with a wrong key: dropped.
        let again = SettingsStore::load(db.clone(), paths.clone(), Some(cipher()))
            .await
            .unwrap();
        assert_eq!(again.snapshot().ai_api_key, "AQ.real-key");
        assert_eq!(again.snapshot().brand_name, "Kept");
        let wrong = SettingsStore::load(
            db.clone(),
            paths.clone(),
            Some(SettingsCipher::new(&[6u8; 32]).unwrap()),
        )
        .await
        .unwrap();
        assert_eq!(wrong.snapshot().ai_api_key, "");
        assert!(
            wrong
                .warnings()
                .contains(&SettingsWarning::EncryptedKeyUnreadable)
        );
        let none = SettingsStore::load(db, paths, None).await.unwrap();
        assert_eq!(none.snapshot().ai_api_key, "");
        assert_eq!(none.snapshot().brand_name, "Kept");
    }

    #[tokio::test]
    async fn a_stored_key_never_follows_a_new_endpoint() {
        let (db, _dir) = storage().await;
        let store = SettingsStore::load(db, SettingsPaths::default(), Some(cipher()))
            .await
            .unwrap();
        let admin = |patch: Value| {
            let store = &store;
            async move {
                store
                    .update(
                        &patch,
                        &hz_storage::testing::test_actor(StaffRole::Admin),
                        Utc::now(),
                    )
                    .await
            }
        };
        admin(json!({"aiApiKey":"AQ.bound","aiBaseUrl":"https://llm.example/v1"}))
            .await
            .unwrap();
        // Unrelated edits and cosmetic URL changes keep the key.
        admin(
            json!({"aiApiKey":"********","aiBaseUrl":" https://llm.example/v1/ ","brandName":"K"}),
        )
        .await
        .unwrap();
        assert_eq!(store.snapshot().ai_api_key, "AQ.bound");
        // A new endpoint with the mask (or no key at all) drops the stored key.
        admin(json!({"aiApiKey":"********","aiBaseUrl":"https://attacker.example/v1"}))
            .await
            .unwrap();
        assert_eq!(store.snapshot().ai_api_key, "");
        assert!(!store.ai_api_key_configured());
        // A new endpoint with a freshly typed key keeps that key.
        admin(json!({"aiApiKey":"sk-new","aiDefaultProvider":"openai","aiBaseUrl":"https://llm.example/v1"}))
            .await
            .unwrap();
        assert_eq!(store.snapshot().ai_api_key, "sk-new");
        // Switching the provider alone drops it too.
        admin(json!({"aiDefaultProvider":"gemini"})).await.unwrap();
        assert_eq!(store.snapshot().ai_api_key, "");
        // Previews apply the same rule.
        store.set_live(EditableSystemSettings {
            ai_api_key: "k".into(),
            ..store.snapshot()
        });
        let preview = store
            .preview(&json!({"aiBaseUrl":"https://elsewhere.example"}))
            .unwrap();
        assert_eq!(preview.ai_api_key, "");
        assert_eq!(
            store.preview(&json!({"brandName":"x"})).unwrap().ai_api_key,
            "k"
        );
    }

    #[tokio::test]
    async fn without_an_encryption_key_the_api_key_stays_in_memory() {
        let (db, _dir) = storage().await;
        let store = SettingsStore::load(db.clone(), SettingsPaths::default(), None)
            .await
            .unwrap();
        store
            .update(
                &json!({"aiApiKey":"sk-memory-only"}),
                &hz_storage::testing::test_actor(StaffRole::Admin),
                Utc::now(),
            )
            .await
            .unwrap();
        assert_eq!(store.snapshot().ai_api_key, "sk-memory-only");
        let row = db.load_settings_json().await.unwrap().unwrap();
        assert_eq!(row["aiApiKey"], "");
        let events = db.list_moderation_events(Default::default()).await.unwrap();
        assert_eq!(events[0].new_status.as_deref(), Some("RUNTIME_OVERRIDDEN"));
        assert!(
            SettingsStore::load(db, SettingsPaths::default(), None)
                .await
                .unwrap()
                .snapshot()
                .ai_api_key
                .is_empty()
        );
    }

    #[tokio::test]
    async fn patches_are_validated_and_normalized() {
        let (db, _dir) = storage().await;
        let store = SettingsStore::load(db.clone(), SettingsPaths::default(), None)
            .await
            .unwrap();
        let fields = |r: Result<EditableSystemSettings, SettingsStoreError>| match r {
            Err(SettingsStoreError::Invalid(f)) => f,
            other => panic!("expected validation errors, got {other:?}"),
        };
        let unknown = fields(store.preview(&json!({"notASetting":1})));
        assert_eq!(
            unknown,
            vec![FieldError::new("notASetting", "unknown_field")]
        );
        let types = fields(
            store
                .preview(&json!({"defaultMaxReplies":"7","enableAi":1,"leaseDurationMinutes":1.5})),
        );
        assert_eq!(types.len(), 3, "{types:?}");
        assert!(types.iter().all(|f| f.code == "type"));
        let bounds =
            fields(store.preview(&json!({"defaultMaxReplies":20,"expandedMaxReplies":10})));
        assert!(bounds.iter().any(|f| f.code == "below_default_max_replies"));
        assert!(matches!(
            store.preview(&json!([1])),
            Err(SettingsStoreError::Invalid(_))
        ));
        let normalized = store
            .update(
                &json!({"aiSystemPrompt":"  ","aiTemperature":1,"deliveryDelaySeconds":0}),
                &hz_storage::testing::test_actor(StaffRole::Admin),
                Utc::now(),
            )
            .await
            .unwrap();
        assert_eq!(normalized.ai_system_prompt, DEFAULT_AI_SYSTEM_PROMPT);
        assert_eq!(store.snapshot().delivery_delay_seconds, 0);
        assert!((store.snapshot().ai_temperature - 1.0).abs() < f64::EPSILON);
        let event = &db.list_moderation_events(Default::default()).await.unwrap()[0];
        assert_eq!(event.action, "SYSTEM_SETTINGS_UPDATED");
        assert_eq!(event.new_status.as_deref(), Some("PERSISTED"));
        assert!(
            event
                .reason
                .as_deref()
                .unwrap()
                .starts_with("Updated system settings (Replies: 7->15")
        );
    }

    #[tokio::test]
    async fn reset_restores_the_toml_layer() {
        let (db, dir) = storage().await;
        let toml = dir.path().join("settings.toml");
        std::fs::write(&toml, "[resonance]\ndefault_max_replies = 6\n").unwrap();
        let override_json = dir.path().join("override.json");
        let paths = SettingsPaths {
            toml: Some(toml),
            override_json: Some(override_json.clone()),
        };
        let store = SettingsStore::load(db.clone(), paths.clone(), Some(cipher()))
            .await
            .unwrap();
        store
            .update(
                &json!({"defaultMaxReplies":3,"aiApiKey":"k"}),
                &hz_storage::testing::test_actor(StaffRole::Admin),
                Utc::now(),
            )
            .await
            .unwrap();
        assert!(override_json.exists());
        let reset = store
            .reset(
                &hz_storage::testing::test_actor(StaffRole::Admin),
                Utc::now(),
            )
            .await
            .unwrap();
        assert_eq!(reset.default_max_replies, 6);
        assert_eq!(
            store.snapshot().ai_api_key,
            "",
            "reset clears a UI-entered key"
        );
        assert!(!override_json.exists());
        let reloaded = SettingsStore::load(db.clone(), paths, Some(cipher()))
            .await
            .unwrap();
        assert_eq!(reloaded.snapshot().default_max_replies, 6);
        let event = &db.list_moderation_events(Default::default()).await.unwrap()[0];
        assert_eq!(event.action, "SYSTEM_SETTINGS_RESET");
        assert_eq!(event.new_status.as_deref(), Some("FACTORY_DEFAULT"));
    }

    #[tokio::test]
    async fn a_save_does_not_pin_the_build_version() {
        let (db, dir) = storage().await;
        let toml = dir.path().join("settings.toml");
        let override_json = dir.path().join("override.json");
        let paths = SettingsPaths {
            toml: Some(toml.clone()),
            override_json: Some(override_json.clone()),
        };
        let store = SettingsStore::load(db.clone(), paths.clone(), None)
            .await
            .unwrap();
        assert_eq!(store.snapshot().brand_version, hz_core::BUILD_VERSION);
        store
            .update(
                &json!({"brandName":"Saved"}),
                &hz_storage::testing::test_actor(StaffRole::Admin),
                Utc::now(),
            )
            .await
            .unwrap();
        let row = db.load_settings_json().await.unwrap().unwrap();
        assert!(row.get(BRAND_VERSION).is_none(), "{row}");
        assert_eq!(row["brandName"], "Saved");
        let file: Value =
            serde_json::from_str(&std::fs::read_to_string(&override_json).unwrap()).unwrap();
        assert!(file.get(BRAND_VERSION).is_none(), "{file}");
        assert_eq!(file["brandName"], "Saved");

        // A newer build (here: a new base version) is reported after the save.
        std::fs::write(&toml, "[brand]\nversion = \"9.9.9\"\n").unwrap();
        let upgraded = SettingsStore::load(db.clone(), paths.clone(), None)
            .await
            .unwrap();
        assert_eq!(upgraded.snapshot().brand_version, "9.9.9");
        assert_eq!(upgraded.snapshot().brand_name, "Saved");

        // A version an admin typed is theirs and stays.
        upgraded
            .update(
                &json!({"brandVersion":"1.0 Spring"}),
                &hz_storage::testing::test_actor(StaffRole::Admin),
                Utc::now(),
            )
            .await
            .unwrap();
        std::fs::write(&toml, "[brand]\nversion = \"9.9.10\"\n").unwrap();
        let again = SettingsStore::load(db, paths, None).await.unwrap();
        assert_eq!(again.snapshot().brand_version, "1.0 Spring");
    }

    #[tokio::test]
    async fn a_row_that_follows_the_build_beats_an_older_override_file() {
        // The override file still pins a version an admin once typed (its
        // write failed when they set it back); the DB row follows the build.
        let file = r#"{"brandVersion":"1.0 Spring","brandName":"File"}"#;
        let (db, dir) = storage().await;
        let override_json = dir.path().join("override.json");
        std::fs::write(&override_json, file).unwrap();
        let paths = SettingsPaths {
            toml: None,
            override_json: Some(override_json),
        };
        db.save_settings_json(
            &json!({"brandName":"Row"}),
            SettingsAudit {
                action: "SYSTEM_SETTINGS_UPDATED".into(),
                reason: "test".into(),
                previous_status: "LIVE".into(),
                new_status: "PERSISTED".into(),
                actor: hz_storage::testing::test_actor(StaffRole::Admin),
            },
            Utc::now(),
        )
        .await
        .unwrap();
        let s = SettingsStore::load(db, paths.clone(), None)
            .await
            .unwrap()
            .snapshot();
        assert_eq!(s.brand_version, hz_core::BUILD_VERSION);
        assert_eq!(s.brand_name, "Row");

        // With no DB row the override file is the newest layer and applies.
        let (empty, _empty_dir) = storage().await;
        let s = SettingsStore::load(empty, paths, None)
            .await
            .unwrap()
            .snapshot();
        assert_eq!(s.brand_version, "1.0 Spring");
        assert_eq!(s.brand_name, "File");
    }

    #[tokio::test]
    async fn legacy_plaintext_keys_are_read_then_encrypted_on_save() {
        let (db, dir) = storage().await;
        let override_json = dir.path().join("override.json");
        std::fs::write(&override_json, r#"{"aiApiKey":"legacy-plain"}"#).unwrap();
        let paths = SettingsPaths {
            toml: None,
            override_json: Some(override_json.clone()),
        };
        let store = SettingsStore::load(db, paths, Some(cipher()))
            .await
            .unwrap();
        assert_eq!(store.snapshot().ai_api_key, "legacy-plain");
        assert!(
            store
                .warnings()
                .contains(&SettingsWarning::PlaintextKeyAtRest)
        );
        store
            .update(
                &json!({"brandName":"46Hz"}),
                &hz_storage::testing::test_actor(StaffRole::Admin),
                Utc::now(),
            )
            .await
            .unwrap();
        assert!(
            !std::fs::read_to_string(&override_json)
                .unwrap()
                .contains("legacy-plain")
        );
    }
}
