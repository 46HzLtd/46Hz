//! What the external AI used, month by month (`ai_usage_months`, migration
//! 0025): numbers only, the month's budget is measured against them.

use chrono::{DateTime, Utc};

use super::{RowExt, SqlStorage, ms};
use crate::engine::AiUsageMonth;
use crate::error::{StorageError, StorageResult};

const COLUMNS: &str = "month, calls, input_tokens, output_tokens, cost_micro_usd";

fn usage_from_row(row: &sqlx::any::AnyRow) -> StorageResult<AiUsageMonth> {
    Ok(AiUsageMonth {
        month: row.text("month")?,
        calls: row.int("calls")?,
        input_tokens: row.int("input_tokens")?,
        output_tokens: row.int("output_tokens")?,
        cost_micro_usd: row.int("cost_micro_usd")?,
    })
}

impl SqlStorage {
    pub(super) async fn add_ai_usage_impl(
        &self,
        used: &AiUsageMonth,
        now: DateTime<Utc>,
    ) -> StorageResult<AiUsageMonth> {
        let mut w = self.begin_write("add_ai_usage").await?;
        let sql = format!(
            "INSERT INTO ai_usage_months ({COLUMNS}, updated_at) VALUES ($1, $2, $3, $4, $5, $6) \
             ON CONFLICT (month) DO UPDATE SET calls = ai_usage_months.calls + excluded.calls, \
             input_tokens = ai_usage_months.input_tokens + excluded.input_tokens, \
             output_tokens = ai_usage_months.output_tokens + excluded.output_tokens, \
             cost_micro_usd = ai_usage_months.cost_micro_usd + excluded.cost_micro_usd, \
             updated_at = excluded.updated_at RETURNING {COLUMNS}"
        );
        let result = sqlx::query(&sql)
            .bind(used.month.as_str())
            .bind(used.calls)
            .bind(used.input_tokens)
            .bind(used.output_tokens)
            .bind(used.cost_micro_usd)
            .bind(ms(now))
            .fetch_one(w.conn())
            .await
            .map_err(StorageError::from)
            .and_then(|row| usage_from_row(&row));
        w.finish(result).await
    }

    pub(super) async fn list_ai_usage_impl(&self, months: u32) -> StorageResult<Vec<AiUsageMonth>> {
        let sql = format!("SELECT {COLUMNS} FROM ai_usage_months ORDER BY month DESC LIMIT $1");
        sqlx::query(&sql)
            .bind(i64::from(months))
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(usage_from_row)
            .collect()
    }
}
