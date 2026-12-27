//! What the external AI costs this month, and the limit on it
//! (`aiMonthlyBudgetUsd`).
//!
//! `hz-ai` tells every call's token counts to [`AiBudget`] ([`AiMeter`]); the
//! cost comes from the operator's prices (`aiInputPriceUsd`,
//! `aiOutputPriceUsd`: what the provider's price list states for a million
//! tokens) as they are when the call is made. The month is UTC's, as
//! providers bill, and stands in `ai_usage_months`, so a restart forgets
//! nothing and several server instances share one account.
//!
//! With the budget used up the AI is off until the next month
//! ([`AppState::ai_settings`]), exactly as if `enableAi` were: letters and
//! replies are held for staff, who read them anyway, and the helpers step
//! aside. A call that is under way when the limit is reached is finished and
//! paid for, so a month can end a call or two above it.
//!
//! [`AppState::take_ai_allowance`] keeps one person from using up the month
//! for everyone (`aiMaxPerUserDaily`).

use std::sync::{Arc, Mutex, MutexGuard};

use async_trait::async_trait;
use chrono::{DateTime, Datelike, TimeZone, Utc};
use hz_core::EditableSystemSettings;
use hz_core::ai::{AiMeter, AiUsage};
use hz_core::settings::{SharedSettings, snapshot};
use hz_scheduler::Clock;
use hz_storage::{AiUsageMonth, DynStorage, StorageResult};

use crate::state::AppState;

const MICRO: f64 = 1_000_000.0;
/// The share of the budget at which the operator's log says so, before the
/// AI stops at the whole of it.
const EARLY_WARNING: f64 = 0.8;
const DAY_SECONDS: u32 = 24 * 60 * 60;

/// `YYYY-MM` of `now` in UTC.
fn month_of(now: DateTime<Utc>) -> String {
    now.format("%Y-%m").to_string()
}

/// The first moment of the month after `now` (UTC): when the account starts
/// again.
pub fn next_month(now: DateTime<Utc>) -> DateTime<Utc> {
    let (year, month) = match now.month() {
        12 => (now.year() + 1, 1),
        month => (now.year(), month + 1),
    };
    Utc.with_ymd_and_hms(year, month, 1, 0, 0, 0)
        .single()
        .expect("the first of a month exists in UTC")
}

/// Millionths of a dollar as dollars.
#[allow(clippy::cast_precision_loss)] // far below 2^53
pub fn usd(micro: i64) -> f64 {
    micro as f64 / MICRO
}

/// Adds `used` to a month's totals.
fn add(month: &mut AiUsageMonth, used: &AiUsageMonth) {
    month.calls = month.calls.saturating_add(used.calls);
    month.input_tokens = month.input_tokens.saturating_add(used.input_tokens);
    month.output_tokens = month.output_tokens.saturating_add(used.output_tokens);
    month.cost_micro_usd = month.cost_micro_usd.saturating_add(used.cost_micro_usd);
}

/// Adds `used` to its month's entry in `months`.
fn add_to(months: &mut Vec<AiUsageMonth>, used: AiUsageMonth) {
    match months.iter_mut().find(|m| m.month == used.month) {
        Some(month) => add(month, &used),
        None => months.push(used),
    }
}

/// The running account of the month.
pub struct AiBudget {
    storage: DynStorage,
    clock: Arc<dyn Clock>,
    settings: SharedSettings,
    /// The totals as last written or read.
    latest: Mutex<AiUsageMonth>,
    /// Calls the database has not taken yet: the next one writes them too.
    unwritten: Mutex<Vec<AiUsageMonth>>,
}

impl std::fmt::Debug for AiBudget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiBudget")
            .field("this_month", &self.this_month())
            .finish_non_exhaustive()
    }
}

impl AiBudget {
    /// Takes up the account where the last run left it.
    pub async fn load(
        storage: DynStorage,
        clock: Arc<dyn Clock>,
        settings: SharedSettings,
    ) -> StorageResult<Self> {
        let month = month_of(clock.now());
        let months = storage.list_ai_usage(12).await?;
        let latest = months.into_iter().find(|m| m.month == month);
        Ok(Self {
            storage,
            clock,
            settings,
            latest: Mutex::new(latest.unwrap_or_default()),
            unwritten: Mutex::default(),
        })
    }

    fn latest(&self) -> MutexGuard<'_, AiUsageMonth> {
        self.latest.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn unwritten(&self) -> MutexGuard<'_, Vec<AiUsageMonth>> {
        self.unwritten.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The totals of the current month: zeros on its first day.
    pub fn this_month(&self) -> AiUsageMonth {
        let month = month_of(self.clock.now());
        let latest = self.latest();
        if latest.month == month {
            latest.clone()
        } else {
            AiUsageMonth {
                month,
                ..AiUsageMonth::default()
            }
        }
    }
}

#[async_trait]
impl AiMeter for AiBudget {
    fn is_spent(&self, settings: &EditableSystemSettings) -> bool {
        settings.ai_monthly_budget_usd > 0.0
            && usd(self.this_month().cost_micro_usd) >= settings.ai_monthly_budget_usd
    }

    async fn record(&self, usage: AiUsage) {
        let (now, settings) = (self.clock.now(), snapshot(&self.settings));
        let whole = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
        let used = AiUsageMonth {
            month: month_of(now),
            calls: 1,
            input_tokens: whole(usage.input_tokens),
            output_tokens: whole(usage.output_tokens),
            cost_micro_usd: whole(usage.cost_micro_usd(&settings)),
        };
        let before = self.this_month();
        // Counted in this process whatever the database says: the limit must
        // not open because it is busy.
        let mut total = before.clone();
        add(&mut total, &used);
        let mut entries = std::mem::take(&mut *self.unwritten());
        add_to(&mut entries, used);
        for entry in entries {
            match self.storage.add_ai_usage(entry.clone(), now).await {
                Ok(written) if written.month == total.month => total = written,
                Ok(_) => {}
                Err(error) => {
                    tracing::error!(%error, "the AI usage was not written down; the next call tries again");
                    add_to(&mut self.unwritten(), entry);
                }
            }
        }
        let budget = settings.ai_monthly_budget_usd;
        if budget > 0.0 {
            let crossed =
                |line: f64| usd(before.cost_micro_usd) < line && usd(total.cost_micro_usd) >= line;
            if crossed(budget) {
                tracing::warn!(
                    month = %total.month,
                    budget_usd = budget,
                    "the AI budget of the month is used up: the AI is off until the next month, letters and replies are held for staff"
                );
            } else if crossed(budget * EARLY_WARNING) {
                tracing::warn!(
                    month = %total.month,
                    spent_usd = usd(total.cost_micro_usd),
                    budget_usd = budget,
                    "most of the month's AI budget is used"
                );
            }
        }
        // Calls that end together may report in either order: within a month
        // the totals only grow.
        let mut latest = self.latest();
        if latest.month != total.month || total.calls > latest.calls {
            *latest = total;
        }
    }
}

impl AppState {
    /// The live settings as the external AI finds them: with the month's
    /// budget used up it is off in them. For whatever decides about a call or
    /// tells a client which helpers there are; the settings themselves are
    /// [`Self::settings`].
    pub fn ai_settings(&self) -> EditableSystemSettings {
        let mut settings = self.settings();
        if self.ai_budget.is_spent(&settings) {
            settings.enable_ai = false;
        }
        settings
    }

    /// When the AI comes back, while the budget of the month keeps it off.
    pub fn ai_paused_until(&self) -> Option<DateTime<Utc>> {
        let settings = self.settings();
        (settings.enable_ai && self.ai_budget.is_spent(&settings)).then(|| next_month(self.now()))
    }

    /// Takes one from what a person may ask of the external AI in a day
    /// (`aiMaxPerUserDaily`; `key` of [`crate::rate_limit::keys`]). `false`:
    /// handle what they wrote as if the AI were off. No letter or reply is
    /// refused for it.
    pub fn take_ai_allowance(&self, key: &str) -> bool {
        let max = self.settings().ai_max_per_user_daily;
        self.rate_limiter.check(key, max, DAY_SECONDS).allowed
    }
}

#[cfg(test)]
mod tests {
    use hz_core::settings::shared;
    use hz_scheduler::ManualClock;
    use hz_storage::StorageEngine;
    use hz_storage::testing::hide_ai_usage_table;

    use super::*;

    fn at(text: &str) -> DateTime<Utc> {
        text.parse().unwrap()
    }

    #[test]
    fn a_month_ends_at_midnight_utc() {
        assert_eq!(month_of(at("2026-12-31T23:59:59Z")), "2026-12");
        assert_eq!(
            next_month(at("2026-12-31T23:59:59Z")),
            at("2027-01-01T00:00:00Z")
        );
        assert_eq!(
            next_month(at("2027-01-01T00:00:00Z")),
            at("2027-02-01T00:00:00Z")
        );
    }

    #[tokio::test]
    async fn the_account_survives_a_restart_and_starts_again_with_the_month() {
        let (sql, _dir) = hz_storage::testing::temp_storage().await;
        let storage: DynStorage = Arc::new(sql.clone());
        let clock = Arc::new(ManualClock::new(at("2026-12-30T10:00:00Z")));
        let settings = shared(EditableSystemSettings {
            ai_monthly_budget_usd: 1.0,
            ai_input_price_usd: 2.0,
            ai_output_price_usd: 10.0,
            ..EditableSystemSettings::factory()
        });
        let load = || AiBudget::load(storage.clone(), clock.clone(), settings.clone());
        let live = || snapshot(&settings);
        let budget = load().await.unwrap();
        assert_eq!(budget.this_month().calls, 0);
        assert!(!budget.is_spent(&live()));

        // 0.2 + 0.6 dollars.
        let call = AiUsage {
            input_tokens: 100_000,
            output_tokens: 60_000,
        };
        budget.record(call).await;
        assert_eq!(budget.this_month().cost_micro_usd, 800_000);
        assert!(!budget.is_spent(&live()));

        // Another run goes on from there, and the limit holds in both.
        let restarted = load().await.unwrap();
        restarted.record(call).await;
        let month = restarted.this_month();
        assert_eq!((month.calls, month.cost_micro_usd), (2, 1_600_000));
        assert!(restarted.is_spent(&live()));
        budget.record(AiUsage::default()).await;
        assert!(budget.is_spent(&live()), "the other instance's calls count");

        // A larger budget, or none, opens it at once.
        settings.write().unwrap().ai_monthly_budget_usd = 2.0;
        assert!(!budget.is_spent(&live()));
        settings.write().unwrap().ai_monthly_budget_usd = 0.0;
        assert!(!budget.is_spent(&live()));
        settings.write().unwrap().ai_monthly_budget_usd = 1.0;
        assert!(budget.is_spent(&live()));

        // The next month begins with nothing; the last one stays on record.
        clock.set(at("2027-01-01T00:00:00Z"));
        assert!(!budget.is_spent(&live()));
        assert_eq!(budget.this_month().month, "2027-01");
        budget.record(call).await;
        assert_eq!(budget.this_month().calls, 1);
        let months: Vec<(String, i64)> = storage
            .list_ai_usage(12)
            .await
            .unwrap()
            .into_iter()
            .map(|m| (m.month, m.calls))
            .collect();
        assert_eq!(months, [("2027-01".into(), 1), ("2026-12".into(), 3)]);
        sql.close().await;
    }

    #[tokio::test]
    async fn a_failing_database_does_not_open_the_limit_nor_lose_a_call() {
        let (sql, _dir) = hz_storage::testing::temp_storage().await;
        let settings = shared(EditableSystemSettings {
            ai_monthly_budget_usd: 0.5,
            ai_input_price_usd: 1.0,
            ai_output_price_usd: 1.0,
            ..EditableSystemSettings::factory()
        });
        let clock = Arc::new(ManualClock::new(at("2026-12-30T10:00:00Z")));
        let budget = AiBudget::load(Arc::new(sql.clone()), clock.clone(), settings.clone())
            .await
            .unwrap();
        let call = AiUsage {
            input_tokens: 200_000,
            output_tokens: 50_000,
        };
        hide_ai_usage_table(&sql, true).await.unwrap();
        budget.record(call).await;
        assert!(!budget.is_spent(&snapshot(&settings)));
        budget.record(call).await;
        assert!(budget.is_spent(&snapshot(&settings)));

        // Back again: the next call writes down the two it missed, the one of
        // the month before too.
        hide_ai_usage_table(&sql, false).await.unwrap();
        clock.set(at("2027-01-01T00:00:00Z"));
        budget.record(call).await;
        assert_eq!(budget.this_month().calls, 1);
        let months: Vec<(String, i64)> = sql
            .list_ai_usage(12)
            .await
            .unwrap()
            .into_iter()
            .map(|m| (m.month, m.calls))
            .collect();
        assert_eq!(months, [("2027-01".into(), 1), ("2026-12".into(), 2)]);
        sql.close().await;
    }
}
