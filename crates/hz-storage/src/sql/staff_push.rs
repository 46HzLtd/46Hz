//! Alerts to staff whose console is closed (migration 0026): the browsers
//! that take them (`staff_push_subscriptions`) and the key pair the server
//! names itself with (`staff_push_key`). What is sealed here only the server
//! that holds the session secret reads.

use chrono::{DateTime, Utc};

use super::{Conn, RowExt, SqlStorage, ms};
use crate::engine::{NewStaffPushSubscription, StaffPushRecipient};
use crate::error::{StorageError, StorageResult};

async fn count(conn: &mut Conn, account_id: &str) -> StorageResult<i64> {
    sqlx::query("SELECT COUNT(*) AS n FROM staff_push_subscriptions WHERE account_id = $1")
        .bind(account_id)
        .fetch_one(&mut *conn)
        .await?
        .int("n")
}

/// The subscriptions of an account go with its sign-in: after a reset (a lost
/// device) and while it is disabled nobody is told anything there.
pub(super) async fn forget_account(conn: &mut Conn, account_id: &str) -> StorageResult<()> {
    sqlx::query("DELETE FROM staff_push_subscriptions WHERE account_id = $1")
        .bind(account_id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

impl SqlStorage {
    pub(super) async fn staff_push_key_impl(&self) -> StorageResult<Option<String>> {
        sqlx::query("SELECT sealed FROM staff_push_key WHERE id = 1")
            .fetch_optional(&self.pool)
            .await?
            .map(|row| row.text("sealed"))
            .transpose()
    }

    pub(super) async fn put_staff_push_key_impl(
        &self,
        sealed: &str,
        replaces: Option<&str>,
        now: DateTime<Utc>,
    ) -> StorageResult<String> {
        let mut w = self.begin_write("put_staff_push_key").await?;
        let result = async {
            let conn = w.conn();
            if let Some(old) = replaces {
                let gone = sqlx::query("DELETE FROM staff_push_key WHERE id = 1 AND sealed = $1")
                    .bind(old)
                    .execute(&mut *conn)
                    .await?;
                if gone.rows_affected() > 0 {
                    sqlx::query("DELETE FROM staff_push_subscriptions")
                        .execute(&mut *conn)
                        .await?;
                }
            }
            // Another instance may have been first: its key stands.
            sqlx::query(
                "INSERT INTO staff_push_key (id, sealed, created_at) VALUES (1, $1, $2) \
                 ON CONFLICT (id) DO NOTHING",
            )
            .bind(sealed)
            .bind(ms(now))
            .execute(&mut *conn)
            .await?;
            sqlx::query("SELECT sealed FROM staff_push_key WHERE id = 1")
                .fetch_one(&mut *conn)
                .await?
                .text("sealed")
        }
        .await;
        w.finish(result).await
    }

    pub(super) async fn put_staff_push_subscription_impl(
        &self,
        new: &NewStaffPushSubscription,
        keep: u32,
        now: DateTime<Utc>,
    ) -> StorageResult<i64> {
        let mut w = self.begin_write("put_staff_push_subscription").await?;
        let result: StorageResult<i64> = async {
            let conn = w.conn();
            // A browser belongs to whoever switched the alerts on in it last.
            sqlx::query(
                "INSERT INTO staff_push_subscriptions \
                 (id, account_id, subscription, locale, created_at) VALUES ($1, $2, $3, $4, $5) \
                 ON CONFLICT (id) DO UPDATE SET account_id = excluded.account_id, \
                 subscription = excluded.subscription, locale = excluded.locale, \
                 created_at = CASE \
                   WHEN staff_push_subscriptions.account_id = excluded.account_id \
                   THEN staff_push_subscriptions.created_at ELSE excluded.created_at END",
            )
            .bind(new.id.as_str())
            .bind(new.account_id.as_str())
            .bind(new.sealed.as_str())
            .bind(new.locale.as_str())
            .bind(ms(now))
            .execute(&mut *conn)
            .await?;
            // The browsers added longest ago make room; never the one just
            // added.
            sqlx::query(
                "DELETE FROM staff_push_subscriptions WHERE account_id = $1 AND id <> $2 \
                 AND id NOT IN (SELECT s.id FROM staff_push_subscriptions s \
                 WHERE s.account_id = $1 AND s.id <> $2 \
                 ORDER BY s.created_at DESC, s.id ASC LIMIT $3)",
            )
            .bind(new.account_id.as_str())
            .bind(new.id.as_str())
            .bind(i64::from(keep.saturating_sub(1)))
            .execute(&mut *conn)
            .await?;
            count(conn, &new.account_id).await
        }
        .await;
        w.finish(result).await
    }

    pub(super) async fn count_staff_push_subscriptions_impl(
        &self,
        account_id: &str,
    ) -> StorageResult<i64> {
        let mut conn = self.pool.acquire().await?;
        count(&mut conn, account_id).await
    }

    pub(super) async fn list_staff_push_recipients_impl(
        &self,
    ) -> StorageResult<Vec<StaffPushRecipient>> {
        sqlx::query(
            "SELECT s.id, s.account_id, s.subscription, s.locale, a.role, a.dev_seeded \
             FROM staff_push_subscriptions s JOIN staff_accounts a ON a.id = s.account_id \
             WHERE a.status = 'ACTIVE' ORDER BY s.created_at ASC, s.id ASC",
        )
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(|row| {
            Ok(StaffPushRecipient {
                id: row.text("id")?,
                account_id: row.text("account_id")?,
                sealed: row.text("subscription")?,
                locale: row.text("locale")?,
                role: row.wire("role")?,
                dev_seeded: row.flag("dev_seeded")?,
            })
        })
        .collect()
    }

    pub(super) async fn delete_staff_push_subscription_impl(&self, id: &str) -> StorageResult<()> {
        let mut w = self.begin_write("delete_staff_push_subscription").await?;
        let result = sqlx::query("DELETE FROM staff_push_subscriptions WHERE id = $1")
            .bind(id)
            .execute(w.conn())
            .await
            .map(|_| ())
            .map_err(StorageError::from);
        w.finish(result).await
    }

    pub(super) async fn delete_staff_push_subscriptions_of_impl(
        &self,
        account_id: &str,
    ) -> StorageResult<()> {
        let mut w = self
            .begin_write("delete_staff_push_subscriptions_of")
            .await?;
        let result = forget_account(w.conn(), account_id).await;
        w.finish(result).await
    }

    pub(super) async fn mark_staff_push_sent_impl(
        &self,
        id: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<()> {
        let mut w = self.begin_write("mark_staff_push_sent").await?;
        let result =
            sqlx::query("UPDATE staff_push_subscriptions SET last_sent_at = $1 WHERE id = $2")
                .bind(ms(now))
                .bind(id)
                .execute(w.conn())
                .await
                .map(|_| ())
                .map_err(StorageError::from);
        w.finish(result).await
    }
}
