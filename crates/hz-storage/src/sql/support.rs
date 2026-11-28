//! Crisis support resources (strict KR / CN geographic boundary).

use chrono::{DateTime, Utc};
use hz_core::moderation::action;
use hz_core::resources::is_allowed_region;
use hz_core::{ModerationTargetType, StaffActor, SupportResource, new_id};

use super::{
    Audit, AuditActor, Conn, Dialect, RESOURCE_COLS, RowExt, SqlStorage, insert_event, ms,
    resource_from_row,
};
use crate::engine::{SupportResourceInput, SupportResourceOrder};
use crate::error::{StorageError, StorageResult};

const ACTIVE: &str = "ACTIVE";
const INACTIVE: &str = "INACTIVE";
const DELETED: &str = "DELETED";

const fn state(active: bool) -> &'static str {
    if active { ACTIVE } else { INACTIVE }
}

fn optional(value: Option<String>) -> Option<String> {
    value.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

/// Trims and validates an admin form submission.
fn normalize(input: SupportResourceInput) -> StorageResult<SupportResourceInput> {
    let region = input.region.trim().to_owned();
    if !is_allowed_region(&region) {
        return Err(StorageError::validation("region", "unsupported_region"));
    }
    let title = input.title.trim().to_owned();
    if title.is_empty() {
        return Err(StorageError::validation("title", "required"));
    }
    let description = input.description.trim().to_owned();
    if description.is_empty() {
        return Err(StorageError::validation("description", "required"));
    }
    let language = input.language.trim().to_owned();
    if language.is_empty() {
        return Err(StorageError::validation("language", "required"));
    }
    Ok(SupportResourceInput {
        id: optional(input.id),
        title,
        description,
        region,
        language,
        url: optional(input.url),
        phone: optional(input.phone),
        active: input.active,
    })
}

impl SqlStorage {
    pub(super) async fn list_support_resources_impl(
        &self,
        order: SupportResourceOrder,
    ) -> StorageResult<Vec<SupportResource>> {
        let c = self.dialect.collate_c();
        let sql = match order {
            SupportResourceOrder::Public => format!(
                "SELECT {RESOURCE_COLS} FROM support_resources s WHERE s.active = TRUE \
                 ORDER BY s.region{c} ASC, s.language{c} ASC, s.title{c} ASC, s.id ASC"
            ),
            SupportResourceOrder::Admin => format!(
                "SELECT {RESOURCE_COLS} FROM support_resources s \
                 ORDER BY s.active DESC, s.region{c} ASC, s.title{c} ASC, s.id ASC"
            ),
        };
        let rows = sqlx::query(&sql).fetch_all(&self.pool).await?;
        rows.iter().map(resource_from_row).collect()
    }

    pub(super) async fn save_support_resource_impl(
        &self,
        input: SupportResourceInput,
        actor: &StaffActor,
        now: DateTime<Utc>,
    ) -> StorageResult<SupportResource> {
        let input = normalize(input)?;
        let mut w = self.begin_write("save_support_resource").await?;
        let result = save_tx(w.conn(), self.dialect, input, actor, now).await;
        w.finish(result).await
    }

    pub(super) async fn delete_support_resource_impl(
        &self,
        resource_id: &str,
        actor: &StaffActor,
        now: DateTime<Utc>,
    ) -> StorageResult<bool> {
        let mut w = self.begin_write("delete_support_resource").await?;
        let result = delete_tx(w.conn(), self.dialect, resource_id, actor, now).await;
        w.finish(result).await
    }
}

pub(crate) async fn insert_resource(
    conn: &mut Conn,
    id: &str,
    input: &SupportResourceInput,
    now: DateTime<Utc>,
) -> StorageResult<()> {
    sqlx::query(
        "INSERT INTO support_resources (id, title, description, region, language, url, phone, active, created_at, \
         updated_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $9)",
    )
    .bind(id)
    .bind(input.title.as_str())
    .bind(input.description.as_str())
    .bind(input.region.as_str())
    .bind(input.language.as_str())
    .bind(input.url.as_deref())
    .bind(input.phone.as_deref())
    .bind(input.active)
    .bind(ms(now))
    .execute(&mut *conn)
    .await?;
    Ok(())
}

async fn save_tx(
    conn: &mut Conn,
    d: Dialect,
    input: SupportResourceInput,
    actor: &StaffActor,
    now: DateTime<Utc>,
) -> StorageResult<SupportResource> {
    let existing = match &input.id {
        Some(id) => {
            let sql = format!(
                "SELECT {RESOURCE_COLS} FROM support_resources s WHERE s.id = $1{}",
                d.lock()
            );
            let row = sqlx::query(&sql)
                .bind(id.as_str())
                .fetch_optional(&mut *conn)
                .await?;
            row.as_ref().map(resource_from_row).transpose()?
        }
        None => None,
    };
    let id = input.id.clone().unwrap_or_else(new_id);
    let previous = match &existing {
        Some(old) => {
            sqlx::query(
                "UPDATE support_resources SET title = $1, description = $2, region = $3, language = $4, url = $5, \
                 phone = $6, active = $7, updated_at = $8 WHERE id = $9",
            )
            .bind(input.title.as_str())
            .bind(input.description.as_str())
            .bind(input.region.as_str())
            .bind(input.language.as_str())
            .bind(input.url.as_deref())
            .bind(input.phone.as_deref())
            .bind(input.active)
            .bind(ms(now))
            .bind(id.as_str())
            .execute(&mut *conn)
            .await?;
            Some(state(old.active))
        }
        None => {
            insert_resource(conn, &id, &input, now).await?;
            None
        }
    };
    insert_event(
        conn,
        Audit {
            target_type: ModerationTargetType::SupportResource,
            target_id: &id,
            actor: AuditActor::Staff(actor),
            action: action::RESOURCE_SAVED,
            reason: None,
            previous_status: previous,
            new_status: Some(state(input.active)),
        },
        now,
    )
    .await?;
    Ok(SupportResource {
        created_at: existing.as_ref().map_or(now, |old| old.created_at),
        id,
        title: input.title,
        description: input.description,
        region: input.region,
        language: input.language,
        url: input.url,
        phone: input.phone,
        active: input.active,
        updated_at: now,
    })
}

async fn delete_tx(
    conn: &mut Conn,
    d: Dialect,
    resource_id: &str,
    actor: &StaffActor,
    now: DateTime<Utc>,
) -> StorageResult<bool> {
    let sql = format!(
        "SELECT s.active FROM support_resources s WHERE s.id = $1{}",
        d.lock()
    );
    let Some(row) = sqlx::query(&sql)
        .bind(resource_id)
        .fetch_optional(&mut *conn)
        .await?
    else {
        return Ok(false);
    };
    let was_active = row.flag("active")?;
    sqlx::query("DELETE FROM support_resources WHERE id = $1")
        .bind(resource_id)
        .execute(&mut *conn)
        .await?;
    insert_event(
        conn,
        Audit {
            target_type: ModerationTargetType::SupportResource,
            target_id: resource_id,
            actor: AuditActor::Staff(actor),
            action: action::RESOURCE_DELETED,
            reason: None,
            previous_status: Some(state(was_active)),
            new_status: Some(DELETED),
        },
        now,
    )
    .await?;
    Ok(true)
}
