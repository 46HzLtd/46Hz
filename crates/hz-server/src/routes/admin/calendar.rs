//! Local-day arithmetic for the staff console (spec-api §0.12, §7.21–§7.24).
//!
//! "Today", `date=YYYY-MM-DD` filters and the moderation calendar are
//! evaluated in an IANA time zone: the `tz` query parameter, else
//! `HZ_TIMEZONE`, else `Asia/Seoul` (v0.2.2 used the Node process zone).
//! Boundaries are local midnights converted to UTC; a midnight skipped by a
//! DST jump falls forward to the first valid local instant.

use std::collections::BTreeMap;
use std::str::FromStr;
use std::sync::OnceLock;

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveTime, TimeZone, Utc};
use chrono_tz::Tz;
use hz_core::{LetterPool, LetterStatus, ReplyStatus};
use hz_storage::{AdminLetterQuery, AdminListOrder, AdminReplyQuery, StorageEngine};

use crate::api::admin::{CalendarMonth, DayStats};
use crate::error::{ApiError, ApiResult};

/// Default staff time zone when neither `tz` nor `HZ_TIMEZONE` is given.
pub const DEFAULT_TIME_ZONE: Tz = chrono_tz::Asia::Seoul;
/// Optional server-wide default zone (IANA name).
pub const TIME_ZONE_ENV: &str = "HZ_TIMEZONE";
/// Rows read per page while bucketing a calendar month.
pub const CALENDAR_PAGE_SIZE: u32 = 500;
/// Pages read at most per calendar (beyond that the month is `truncated`).
pub const CALENDAR_MAX_PAGES: u32 = 20;

/// An IANA zone name (exact spelling, e.g. `Asia/Seoul`, `UTC`).
pub fn parse_zone(raw: &str) -> Option<Tz> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    Tz::from_str(raw).ok()
}

/// `HZ_TIMEZONE` (read once; invalid values fall back) or `Asia/Seoul`.
pub fn default_time_zone() -> Tz {
    static ZONE: OnceLock<Tz> = OnceLock::new();
    *ZONE.get_or_init(|| {
        std::env::var(TIME_ZONE_ENV)
            .ok()
            .and_then(|v| parse_zone(&v))
            .unwrap_or(DEFAULT_TIME_ZONE)
    })
}

/// The `tz` query parameter: blank → default, unknown → `422 tz/timezone`.
pub fn zone_param(raw: Option<&String>) -> ApiResult<Tz> {
    match raw.map(|v| v.trim()).filter(|v| !v.is_empty()) {
        None => Ok(default_time_zone()),
        Some(v) => parse_zone(v).ok_or_else(|| ApiError::field("tz", "timezone")),
    }
}

/// The UTC instant of local midnight of `date` in `tz`.
pub fn local_day_start(tz: Tz, date: NaiveDate) -> DateTime<Utc> {
    let midnight = date.and_time(NaiveTime::MIN);
    for minutes in [0_i64, 30, 60, 120] {
        let candidate = midnight + Duration::minutes(minutes);
        if let Some(local) = tz.from_local_datetime(&candidate).earliest() {
            return local.with_timezone(&Utc);
        }
    }
    Utc.from_utc_datetime(&midnight)
}

pub fn local_date(tz: Tz, at: DateTime<Utc>) -> NaiveDate {
    at.with_timezone(&tz).date_naive()
}

/// Local midnight of the day containing `now`.
pub fn today_start(tz: Tz, now: DateTime<Utc>) -> DateTime<Utc> {
    local_day_start(tz, local_date(tz, now))
}

/// `[start, next start)` of a local day.
pub fn day_window(tz: Tz, date: NaiveDate) -> (DateTime<Utc>, DateTime<Utc>) {
    let next = date.succ_opt().unwrap_or(date);
    (local_day_start(tz, date), local_day_start(tz, next))
}

pub fn date_key(date: NaiveDate) -> String {
    format!("{:04}-{:02}-{:02}", date.year(), date.month(), date.day())
}

fn digits(s: &str, min: usize, max: usize) -> Option<u32> {
    ((min..=max).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
}

/// Strict `YYYY-MM-DD` (anything else is ignored by the list routes).
pub fn parse_date(raw: &str) -> Option<NaiveDate> {
    let mut parts = raw.trim().split('-');
    let (y, m, d) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let year = i32::try_from(digits(y, 4, 4)?).ok()?;
    NaiveDate::from_ymd_opt(year, digits(m, 2, 2)?, digits(d, 2, 2)?)
}

/// A calendar month (`YYYY-MM`, also `YYYY-M`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Month {
    pub year: i32,
    pub month: u32,
}

impl Month {
    pub fn parse(raw: &str) -> Option<Self> {
        let (y, m) = raw.trim().split_once('-')?;
        let year = i32::try_from(digits(y, 4, 4)?).ok()?;
        let month = digits(m, 1, 2)?;
        NaiveDate::from_ymd_opt(year, month, 1).map(|_| Self { year, month })
    }

    pub fn of(date: NaiveDate) -> Self {
        Self {
            year: date.year(),
            month: date.month(),
        }
    }

    pub fn first_day(self) -> NaiveDate {
        NaiveDate::from_ymd_opt(self.year, self.month, 1).unwrap_or(NaiveDate::MIN)
    }

    pub fn next(self) -> Self {
        if self.month == 12 {
            Self {
                year: self.year + 1,
                month: 1,
            }
        } else {
            Self {
                year: self.year,
                month: self.month + 1,
            }
        }
    }

    pub fn previous(self) -> Self {
        if self.month == 1 {
            Self {
                year: self.year - 1,
                month: 12,
            }
        } else {
            Self {
                year: self.year,
                month: self.month - 1,
            }
        }
    }

    pub fn key(self) -> String {
        format!("{:04}-{:02}", self.year, self.month)
    }

    pub fn days(self) -> u32 {
        let days = (self.next().first_day() - self.first_day()).num_days();
        u32::try_from(days).unwrap_or(31)
    }

    /// `[local midnight of the 1st, local midnight of the next 1st)`.
    pub fn window(self, tz: Tz) -> (DateTime<Utc>, DateTime<Utc>) {
        (
            local_day_start(tz, self.first_day()),
            local_day_start(tz, self.next().first_day()),
        )
    }
}

/// The calendar month to show: the `month` parameter, else the current local month.
pub fn month_param(raw: Option<&String>, tz: Tz, now: DateTime<Utc>) -> Month {
    raw.and_then(|m| Month::parse(m))
        .unwrap_or_else(|| Month::of(local_date(tz, now)))
}

/// Which counter a row increments (besides `total`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bucket {
    Pending,
    Approved,
    Rejected,
    Routed,
    /// Counted in `total` only (DRAFT, which no staff list holds).
    TotalOnly,
}

impl From<LetterStatus> for Bucket {
    fn from(status: LetterStatus) -> Self {
        match status {
            LetterStatus::Draft => Bucket::TotalOnly,
            LetterStatus::Pending => Bucket::Pending,
            LetterStatus::Approved => Bucket::Approved,
            LetterStatus::Rejected => Bucket::Rejected,
            LetterStatus::RoutedToSupport => Bucket::Routed,
        }
    }
}

impl From<ReplyStatus> for Bucket {
    fn from(status: ReplyStatus) -> Self {
        match status {
            ReplyStatus::Pending => Bucket::Pending,
            ReplyStatus::Approved => Bucket::Approved,
            ReplyStatus::Rejected => Bucket::Rejected,
        }
    }
}

/// Buckets rows by local day.
#[derive(Debug, Clone)]
pub struct CalendarBuilder {
    tz: Tz,
    month: Month,
    with_routed: bool,
    stats: BTreeMap<String, DayStats>,
    truncated: bool,
}

impl CalendarBuilder {
    pub fn new(tz: Tz, month: Month, with_routed: bool) -> Self {
        Self {
            tz,
            month,
            with_routed,
            stats: BTreeMap::new(),
            truncated: false,
        }
    }

    pub fn add(&mut self, at: DateTime<Utc>, bucket: Bucket) {
        let date = local_date(self.tz, at);
        if Month::of(date) != self.month {
            return;
        }
        let with_routed = self.with_routed;
        let day = self
            .stats
            .entry(date_key(date))
            .or_insert_with(|| DayStats {
                routed: with_routed.then_some(0),
                ..DayStats::default()
            });
        day.total += 1;
        match bucket {
            Bucket::Pending => day.pending += 1,
            Bucket::Approved => day.approved += 1,
            Bucket::Rejected => day.rejected += 1,
            Bucket::Routed => {
                if let Some(routed) = day.routed.as_mut() {
                    *routed += 1;
                }
            }
            Bucket::TotalOnly => {}
        }
    }

    pub fn mark_truncated(&mut self) {
        self.truncated = true;
    }

    pub fn finish(self) -> CalendarMonth {
        CalendarMonth {
            year: self.month.year,
            month: self.month.month,
            key: self.month.key(),
            time_zone: self.tz.name().to_owned(),
            days_in_month: self.month.days(),
            first_weekday: self.month.first_day().weekday().num_days_from_sunday(),
            previous_month: self.month.previous().key(),
            next_month: self.month.next().key(),
            stats_by_date: self.stats,
            truncated: self.truncated,
        }
    }
}

/// Letters of `pool` created in `month` (local days), by status: a list's
/// calendar counts the pool the list shows.
pub async fn letter_calendar(
    storage: &dyn StorageEngine,
    tz: Tz,
    month: Month,
    pool: LetterPool,
) -> ApiResult<CalendarMonth> {
    let (from, to) = month.window(tz);
    let mut calendar = CalendarBuilder::new(tz, month, true);
    let mut seen: i64 = 0;
    for page in 0..CALENDAR_MAX_PAGES {
        let rows = storage
            .admin_list_letters(AdminLetterQuery {
                pool: Some(pool),
                created_from: Some(from),
                created_to: Some(to),
                order: AdminListOrder::OldestFirst,
                page,
                page_size: CALENDAR_PAGE_SIZE,
                ..AdminLetterQuery::default()
            })
            .await?;
        for row in &rows.rows {
            calendar.add(row.letter.created_at, row.letter.status.into());
        }
        seen += i64::try_from(rows.rows.len()).unwrap_or(i64::MAX);
        if seen >= rows.total_filtered || rows.rows.is_empty() {
            return Ok(calendar.finish());
        }
    }
    calendar.mark_truncated();
    Ok(calendar.finish())
}

/// Replies created in `month` (local days), by status.
pub async fn reply_calendar(
    storage: &dyn StorageEngine,
    tz: Tz,
    month: Month,
) -> ApiResult<CalendarMonth> {
    let (from, to) = month.window(tz);
    let mut calendar = CalendarBuilder::new(tz, month, false);
    let mut seen: i64 = 0;
    for page in 0..CALENDAR_MAX_PAGES {
        let rows = storage
            .admin_list_replies(AdminReplyQuery {
                created_from: Some(from),
                created_to: Some(to),
                order: AdminListOrder::OldestFirst,
                page,
                page_size: CALENDAR_PAGE_SIZE,
                ..AdminReplyQuery::default()
            })
            .await?;
        for row in &rows.rows {
            calendar.add(row.reply.created_at, row.reply.status.into());
        }
        seen += i64::try_from(rows.rows.len()).unwrap_or(i64::MAX);
        if seen >= rows.total_filtered || rows.rows.is_empty() {
            return Ok(calendar.finish());
        }
    }
    calendar.mark_truncated();
    Ok(calendar.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, mo, d, h, mi, 0).unwrap()
    }

    #[test]
    fn zones_and_local_midnights() {
        assert_eq!(parse_zone("Asia/Seoul"), Some(chrono_tz::Asia::Seoul));
        assert_eq!(parse_zone(" UTC "), Some(chrono_tz::UTC));
        assert_eq!(parse_zone("Mars/Olympus"), None);
        assert_eq!(parse_zone(""), None);
        assert!(zone_param(Some(&"Nope/Nope".to_owned())).is_err());
        assert_eq!(
            zone_param(Some(&"Asia/Shanghai".to_owned())).unwrap(),
            chrono_tz::Asia::Shanghai
        );

        // 2026-03-01 09:00 UTC is 18:00 in Seoul: today began at 15:00 UTC the day before.
        let now = utc(2026, 3, 1, 9, 0);
        assert_eq!(
            today_start(chrono_tz::Asia::Seoul, now),
            utc(2026, 2, 28, 15, 0)
        );
        assert_eq!(today_start(chrono_tz::UTC, now), utc(2026, 3, 1, 0, 0));
        // 2026-02-28 20:00 UTC is already 03-01 05:00 in Seoul.
        assert_eq!(
            local_date(chrono_tz::Asia::Seoul, utc(2026, 2, 28, 20, 0)),
            NaiveDate::from_ymd_opt(2026, 3, 1).unwrap()
        );
    }

    #[test]
    fn dst_gaps_fall_forward() {
        // Havana skips 00:00 → 01:00 on 2026-03-08.
        let tz = chrono_tz::America::Havana;
        let start = local_day_start(tz, NaiveDate::from_ymd_opt(2026, 3, 8).unwrap());
        let local = start.with_timezone(&tz);
        assert_eq!(
            local.date_naive(),
            NaiveDate::from_ymd_opt(2026, 3, 8).unwrap()
        );
        let (a, b) = day_window(tz, NaiveDate::from_ymd_opt(2026, 3, 8).unwrap());
        assert_eq!(b - a, Duration::hours(23));
    }

    #[test]
    fn dates_and_months_parse_strictly() {
        assert_eq!(
            parse_date("2026-10-01"),
            NaiveDate::from_ymd_opt(2026, 10, 1)
        );
        for bad in ["2026-1-01", "2026-13-01", "2026-02-30", "20261001", "x", ""] {
            assert_eq!(parse_date(bad), None, "{bad}");
        }
        let october = Month::parse("2026-10").unwrap();
        assert_eq!(
            Month::parse("2026-1"),
            Some(Month {
                year: 2026,
                month: 1
            })
        );
        assert_eq!(Month::parse("2026-00"), None);
        assert_eq!(Month::parse("26-10"), None);
        assert_eq!(october.days(), 31);
        assert_eq!(october.previous().key(), "2026-09");
        assert_eq!(october.next().key(), "2026-11");
        assert_eq!(Month::parse("2026-12").unwrap().next().key(), "2027-01");
        assert_eq!(Month::parse("2026-01").unwrap().previous().key(), "2025-12");
        assert_eq!(Month::parse("2028-02").unwrap().days(), 29);
        let now = utc(2026, 3, 1, 9, 0);
        assert_eq!(
            month_param(Some(&"garbage".to_owned()), chrono_tz::UTC, now).key(),
            "2026-03"
        );
    }

    #[test]
    fn calendar_buckets_by_local_day() {
        let tz = chrono_tz::Asia::Seoul;
        let october = Month::parse("2026-10").unwrap();
        let mut calendar = CalendarBuilder::new(tz, october, true);
        calendar.add(utc(2026, 9, 30, 16, 0), LetterStatus::Pending.into()); // 10-01 01:00 KST
        calendar.add(utc(2026, 10, 1, 1, 0), LetterStatus::Draft.into());
        calendar.add(utc(2026, 10, 1, 2, 0), LetterStatus::RoutedToSupport.into());
        calendar.add(utc(2026, 9, 30, 14, 0), LetterStatus::Approved.into()); // 09-30 KST: other month
        let month = calendar.finish();
        assert_eq!(month.first_weekday, 4, "2026-10-01 is a Thursday");
        assert_eq!(month.days_in_month, 31);
        assert_eq!(month.time_zone, "Asia/Seoul");
        let day = &month.stats_by_date["2026-10-01"];
        assert_eq!(
            (day.total, day.pending, day.routed),
            (3, 1, Some(1)),
            "{day:?}"
        );
        assert_eq!(month.stats_by_date.len(), 1);

        let mut replies = CalendarBuilder::new(tz, october, false);
        replies.add(utc(2026, 10, 5, 0, 0), ReplyStatus::Rejected.into());
        let json = serde_json::to_value(replies.finish()).unwrap();
        let day = &json["statsByDate"]["2026-10-05"];
        assert_eq!(day["rejected"], 1);
        assert!(day.get("routed").is_none(), "replies have no routed bucket");
    }
}
