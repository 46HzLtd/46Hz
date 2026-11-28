//! The `system_settings` singleton row (camelCase JSON of
//! `EditableSystemSettings`) and its audit trail.

use chrono::{DateTime, Utc};
use hz_core::ModerationTargetType;

use super::{Audit, AuditActor, Conn, RowExt, SqlStorage, insert_event, ms};
use crate::engine::SettingsAudit;
use crate::error::{StorageError, StorageResult};

/// Primary key of the singleton row; also the audit `target_id`.
pub(crate) const SETTINGS_ROW_ID: &str = "singleton";

impl SqlStorage {
    pub(super) async fn load_settings_json_impl(&self) -> StorageResult<Option<serde_json::Value>> {
        let row = sqlx::query("SELECT \"json\" FROM system_settings WHERE id = $1")
            .bind(SETTINGS_ROW_ID)
            .fetch_optional(&self.pool)
            .await?;
        let Some(row) = row else { return Ok(None) };
        let text = row.text("json")?;
        serde_json::from_str(&text)
            .map(Some)
            .map_err(|_| StorageError::Corrupt("system_settings.json is not valid JSON".into()))
    }

    pub(super) async fn save_settings_json_impl(
        &self,
        json: &serde_json::Value,
        audit: SettingsAudit,
        now: DateTime<Utc>,
    ) -> StorageResult<()> {
        let text = serde_json::to_string(json)
            .map_err(|e| StorageError::Database(format!("cannot encode settings: {e}")))?;
        let mut w = self.begin_write("save_settings_json").await?;
        let result = save_tx(w.conn(), &text, &audit, now).await;
        w.finish(result).await
    }
}

async fn save_tx(
    conn: &mut Conn,
    text: &str,
    audit: &SettingsAudit,
    now: DateTime<Utc>,
) -> StorageResult<()> {
    sqlx::query(
        "INSERT INTO system_settings (id, \"json\", updated_at) VALUES ($1, $2, $3) \
         ON CONFLICT (id) DO UPDATE SET \"json\" = excluded.\"json\", updated_at = excluded.updated_at",
    )
    .bind(SETTINGS_ROW_ID)
    .bind(text)
    .bind(ms(now))
    .execute(&mut *conn)
    .await?;
    insert_event(
        conn,
        Audit {
            target_type: ModerationTargetType::SystemSettings,
            target_id: SETTINGS_ROW_ID,
            actor: AuditActor::Staff(&audit.actor),
            action: &audit.action,
            reason: Some(&audit.reason),
            previous_status: Some(&audit.previous_status),
            new_status: Some(&audit.new_status),
        },
        now,
    )
    .await?;
    Ok(())
}
