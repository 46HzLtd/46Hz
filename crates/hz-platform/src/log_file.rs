//! A daily log file for processes without a console.
//!
//! [`DailyLogFile`] appends to `<dir>/<prefix>.<YYYY-MM-DD>.log` (UTC date),
//! starts a new file at the first write of a new day and then deletes the
//! files of its prefix that are older than the retention window. The log
//! directory is created private ([`Readers::OwnerAndAdministrators`]); the
//! servers never log letter text, IP addresses, tokens or codes, but a log
//! is still nobody else's business.
//!
//! Old files are deleted by a pruning date that the monotonic clock keeps
//! honest: while the process runs it moves at most one day further than the
//! days that really passed, and at start at most one day past the newest
//! file. A clock that jumps ahead (which would delete every log file still
//! needed, the evidence of what happened) only gets files written under its
//! date; nothing older is deleted early, and a line in the new file says so.
//!
//! A day's file stops growing at a size cap ([`DEFAULT_MAX_FILE_BYTES`], or
//! [`DailyLogFile::with_max_file_bytes`]) with one line that says so, so a
//! flood of requests cannot fill the disk; the next day starts a new file. When
//! the next day's file cannot be opened (a full disk, a changed ACL), lines go
//! on into the open file and the new one is tried again a minute later.
//!
//! Wrap it in a `Mutex` to use it as a `tracing_subscriber` writer.

use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use chrono::{Days, NaiveDate, Utc};

use crate::private_fs::{Readers, create_private_dir_all};

pub struct DailyLogFile {
    dir: PathBuf,
    prefix: String,
    retention_days: u32,
    day: NaiveDate,
    file: File,
    /// The last pruning date the wall clock was believed for, and when
    /// (monotonic); pruning never goes further than the days passed since.
    anchor: (NaiveDate, Instant),
    /// The current file's size cap, its size so far, and whether the cap
    /// line was written.
    max_bytes: u64,
    written: u64,
    capped: bool,
    /// After a failed roll: when to try opening the new day's file again.
    retry_roll_at: Option<Instant>,
}

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// The default size cap of one day's file.
pub const DEFAULT_MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;

/// How long a failed roll waits before the new day's file is tried again.
const ROLL_RETRY: Duration = Duration::from_secs(60);

impl DailyLogFile {
    /// Opens today's file in `dir` (created when missing) and prunes old
    /// files. `retention_days` counts today: `1` keeps only today's file.
    pub fn open(dir: impl Into<PathBuf>, prefix: &str, retention_days: u32) -> io::Result<Self> {
        Self::open_on(
            dir.into(),
            prefix,
            retention_days,
            Utc::now().date_naive(),
            Instant::now(),
        )
    }

    fn open_on(
        dir: PathBuf,
        prefix: &str,
        retention_days: u32,
        today: NaiveDate,
        now: Instant,
    ) -> io::Result<Self> {
        create_private_dir_all(&dir, Readers::OwnerAndAdministrators)?;
        let file = open_append(&path_for(&dir, prefix, today))?;
        let written = file.metadata().map(|m| m.len()).unwrap_or(0);
        let mut log = Self {
            dir,
            prefix: prefix.to_owned(),
            retention_days: retention_days.max(1),
            day: today,
            file,
            anchor: (today, now),
            max_bytes: DEFAULT_MAX_FILE_BYTES,
            written,
            capped: false,
            retry_roll_at: None,
        };
        // At start the newest file stands in for the last pruning date.
        let allowed = log
            .newest_day_before(today)
            .and_then(|newest| newest.checked_add_days(Days::new(1)))
            .unwrap_or(today);
        log.prune_by(today, allowed, now);
        Ok(log)
    }

    /// Sets the size cap of one day's file (at least 64 KiB).
    #[must_use]
    pub fn with_max_file_bytes(mut self, max_bytes: u64) -> Self {
        self.max_bytes = max_bytes.max(64 * 1024);
        self
    }

    /// The directory the files are written to.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The file written on `day`.
    pub fn path_on(&self, day: NaiveDate) -> PathBuf {
        path_for(&self.dir, &self.prefix, day)
    }

    fn roll_to(&mut self, day: NaiveDate, now: Instant) -> io::Result<()> {
        if day != self.day {
            if self.retry_roll_at.is_some_and(|at| now < at) {
                return Ok(());
            }
            let _ = self.file.flush();
            let file = match open_append(&self.path_on(day)) {
                Ok(file) => file,
                Err(error) => {
                    // Keep the open file rather than drop every line.
                    if self.retry_roll_at.is_none() {
                        let _ = writeln!(
                            self.file,
                            "{} WARN {}: cannot open the log file for {day} ({error}); writing on here and trying again in a minute",
                            Utc::now().format("%Y-%m-%dT%H:%M:%SZ"),
                            self.prefix,
                        );
                    }
                    self.retry_roll_at = Some(now + ROLL_RETRY);
                    return Ok(());
                }
            };
            self.retry_roll_at = None;
            self.written = file.metadata().map(|m| m.len()).unwrap_or(0);
            self.capped = false;
            self.file = file;
            self.day = day;
            // The anchor's date plus the days that really passed since, and
            // one more (a roll comes at the first write after midnight).
            let (anchor, at) = self.anchor;
            let passed = now.saturating_duration_since(at).as_secs() / DAY.as_secs();
            let allowed = anchor
                .checked_add_days(Days::new(passed.saturating_add(1)))
                .unwrap_or(day);
            self.prune_by(day, allowed, now);
        }
        Ok(())
    }

    /// Prunes by `today`, but never by a date later than `allowed`: then a
    /// line in today's file says so, and the anchor stays where it was, so
    /// the pruning date moves on only with the days that really pass.
    fn prune_by(&mut self, today: NaiveDate, allowed: NaiveDate, now: Instant) {
        if today > allowed {
            let _ = writeln!(
                self.file,
                "{} WARN {}: the date moved to {} faster than time passed (a clock that jumped ahead?): old log files are deleted as of {} instead",
                Utc::now().format("%Y-%m-%dT%H:%M:%SZ"),
                self.prefix,
                today,
                allowed
            );
            self.prune(allowed);
            return;
        }
        self.prune(today);
        self.anchor = (today, now);
    }

    /// The newest date of this prefix's files before `today`, if any.
    fn newest_day_before(&self, today: NaiveDate) -> Option<NaiveDate> {
        std::fs::read_dir(&self.dir)
            .ok()?
            .flatten()
            .filter_map(|entry| entry.file_name().to_str().and_then(|n| self.day_of(n)))
            .filter(|day| *day < today)
            .max()
    }

    /// Deletes this prefix's files dated before the retention window.
    fn prune(&self, today: NaiveDate) {
        let Some(oldest_kept) =
            today.checked_sub_days(Days::new(u64::from(self.retention_days - 1)))
        else {
            return;
        };
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(day) = name.to_str().and_then(|n| self.day_of(n)) else {
                continue;
            };
            if day < oldest_kept {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }

    /// The date of a file name of this prefix (`<prefix>.<YYYY-MM-DD>.log`).
    fn day_of(&self, name: &str) -> Option<NaiveDate> {
        let date = name
            .strip_prefix(self.prefix.as_str())?
            .strip_prefix('.')?
            .strip_suffix(".log")?;
        if date.len() != 10 {
            return None;
        }
        NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()
    }

    fn write_on(&mut self, day: NaiveDate, now: Instant, buf: &[u8]) -> io::Result<usize> {
        self.roll_to(day, now)?;
        let len = buf.len() as u64;
        // Once capped, the day's file takes nothing more (a shorter line that
        // would still fit must not follow the "dropped" line).
        if self.capped || self.written.saturating_add(len) > self.max_bytes {
            if !self.capped {
                self.capped = true;
                let _ = writeln!(
                    self.file,
                    "{} WARN {}: this log file reached its size cap ({} bytes); further lines today are dropped",
                    Utc::now().format("%Y-%m-%dT%H:%M:%SZ"),
                    self.prefix,
                    self.max_bytes
                );
            }
            // Reported as written: a dropped line must not fail the logger.
            return Ok(buf.len());
        }
        let written = self.file.write(buf)?;
        self.written = self.written.saturating_add(written as u64);
        Ok(written)
    }
}

impl Write for DailyLogFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.write_on(Utc::now().date_naive(), Instant::now(), buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

fn path_for(dir: &Path, prefix: &str, day: NaiveDate) -> PathBuf {
    dir.join(format!("{prefix}.{}.log", day.format("%Y-%m-%d")))
}

fn open_append(path: &Path) -> io::Result<File> {
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
    }

    fn days(n: u64) -> Duration {
        DAY * u32::try_from(n).unwrap()
    }

    fn note_count(log: &DailyLogFile, on: NaiveDate) -> usize {
        std::fs::read_to_string(log.path_on(on))
            .unwrap()
            .matches("faster than time passed")
            .count()
    }

    #[test]
    fn rolls_daily_and_prunes_old_files() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("logs");
        let t = Instant::now();
        let mut log =
            DailyLogFile::open_on(dir.clone(), "hz-server", 3, day("2030-01-01"), t).unwrap();
        assert_eq!(log.dir(), dir.as_path());

        // Files of other prefixes and other names are never touched.
        let other = dir.join("hz-indexer.2000-01-01.log");
        let stray = dir.join("notes.txt");
        std::fs::write(&other, "x").unwrap();
        std::fs::write(&stray, "x").unwrap();

        log.write_on(day("2030-01-01"), t, b"first\n").unwrap();
        log.write_on(day("2030-01-01"), t, b"again\n").unwrap();
        log.write_on(day("2030-01-02"), t + days(1), b"second\n")
            .unwrap();
        log.write_on(day("2030-01-03"), t + days(2), b"third\n")
            .unwrap();
        log.flush().unwrap();
        assert_eq!(
            std::fs::read_to_string(log.path_on(day("2030-01-01"))).unwrap(),
            "first\nagain\n"
        );
        // Day four: 2030-01-01 falls out of the three-day window.
        log.write_on(day("2030-01-04"), t + days(3), b"fourth\n")
            .unwrap();
        assert!(!log.path_on(day("2030-01-01")).exists());
        for kept in ["2030-01-02", "2030-01-03", "2030-01-04"] {
            assert!(log.path_on(day(kept)).exists(), "{kept}");
        }
        assert!(other.exists() && stray.exists());
        // Quiet for a week (no log line), then a write: pruned as usual.
        log.write_on(day("2030-01-11"), t + days(10), b"later\n")
            .unwrap();
        for gone in ["2030-01-02", "2030-01-03", "2030-01-04"] {
            assert!(!log.path_on(day(gone)).exists(), "{gone}");
        }
    }

    #[test]
    fn a_date_that_jumps_ahead_deletes_nothing_early() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("logs");
        let t = Instant::now();
        let mut log =
            DailyLogFile::open_on(dir.clone(), "hz-server", 3, day("2030-01-01"), t).unwrap();
        log.write_on(day("2030-01-01"), t, b"first\n").unwrap();
        log.write_on(day("2030-01-02"), t + days(1), b"second\n")
            .unwrap();
        // The clock jumps 400 days ahead while running.
        let jumped = t + days(1) + Duration::from_secs(3600);
        log.write_on(day("2031-02-06"), jumped, b"jumped\n")
            .unwrap();
        log.flush().unwrap();
        assert!(log.path_on(day("2030-01-01")).exists());
        assert!(log.path_on(day("2030-01-02")).exists());
        let note = std::fs::read_to_string(log.path_on(day("2031-02-06"))).unwrap();
        assert!(note.contains("faster than time passed"), "{note}");
        assert!(note.ends_with("jumped\n"), "{note}");
        // The jumped clock rolls daily: pruning follows the days that really
        // passed (at most one day early, as a roll comes just after midnight),
        // not the jumped date. A day later (really 01-03) 01-02 is still kept.
        log.write_on(
            day("2031-02-07"),
            t + days(2) + Duration::from_secs(60),
            b"x\n",
        )
        .unwrap();
        assert!(log.path_on(day("2030-01-02")).exists());
        assert!(
            note_count(&log, day("2031-02-07")) == 1,
            "still ahead: noted"
        );
        // And while the server was down: a start far past the newest file.
        drop(log);
        let log = DailyLogFile::open_on(
            dir.clone(),
            "hz-server",
            3,
            day("2032-06-01"),
            Instant::now(),
        )
        .unwrap();
        assert!(log.path_on(day("2031-02-06")).exists());
        drop(log);

        // A start the day after the newest file prunes as usual.
        let log =
            DailyLogFile::open_on(dir, "hz-server", 3, day("2032-06-02"), Instant::now()).unwrap();
        assert!(!log.path_on(day("2030-01-02")).exists());
        assert!(!log.path_on(day("2031-02-07")).exists());
        assert!(log.path_on(day("2032-06-01")).exists());
        assert!(log.path_on(day("2032-06-02")).exists());
    }

    #[test]
    fn a_file_stops_at_its_size_cap_with_one_line_saying_so() {
        let root = tempfile::tempdir().unwrap();
        let t = Instant::now();
        let mut log = DailyLogFile::open_on(
            root.path().to_path_buf(),
            "hz-server",
            3,
            day("2030-01-01"),
            t,
        )
        .unwrap()
        .with_max_file_bytes(64 * 1024);
        let line = vec![b'x'; 1000];
        for _ in 0..200 {
            assert_eq!(log.write_on(day("2030-01-01"), t, &line).unwrap(), 1000);
        }
        log.flush().unwrap();
        let text = std::fs::read_to_string(log.path_on(day("2030-01-01"))).unwrap();
        assert!(text.len() <= 64 * 1024 + 200, "{}", text.len());
        assert_eq!(text.matches("reached its size cap").count(), 1);
        // A short line that would still fit is dropped too, once capped.
        log.write_on(day("2030-01-01"), t, b"short\n").unwrap();
        log.flush().unwrap();
        let again = std::fs::read_to_string(log.path_on(day("2030-01-01"))).unwrap();
        assert_eq!(again, text, "nothing after the cap line");
        assert!(text.trim_end().ends_with("further lines today are dropped"));
        // The next day starts a new file.
        log.write_on(day("2030-01-02"), t + days(1), b"fresh\n")
            .unwrap();
        log.flush().unwrap();
        assert_eq!(
            std::fs::read_to_string(log.path_on(day("2030-01-02"))).unwrap(),
            "fresh\n"
        );
    }

    #[test]
    fn a_new_day_that_cannot_be_opened_keeps_the_open_file() {
        let root = tempfile::tempdir().unwrap();
        let t = Instant::now();
        let mut log = DailyLogFile::open_on(
            root.path().to_path_buf(),
            "hz-server",
            3,
            day("2030-01-01"),
            t,
        )
        .unwrap();
        log.write_on(day("2030-01-01"), t, b"first\n").unwrap();
        // The next day's file cannot be created (a directory has its name).
        std::fs::create_dir(log.path_on(day("2030-01-02"))).unwrap();
        log.write_on(day("2030-01-02"), t + days(1), b"kept\n")
            .unwrap();
        log.write_on(day("2030-01-02"), t + days(1), b"also\n")
            .unwrap();
        log.flush().unwrap();
        let text = std::fs::read_to_string(log.path_on(day("2030-01-01"))).unwrap();
        assert!(text.starts_with("first\n"), "{text}");
        assert!(
            text.contains("cannot open the log file for 2030-01-02"),
            "{text}"
        );
        assert!(text.ends_with("kept\nalso\n"), "{text}");
        // A minute later, once it can be opened, the roll happens.
        std::fs::remove_dir(log.path_on(day("2030-01-02"))).unwrap();
        log.write_on(
            day("2030-01-02"),
            t + days(1) + Duration::from_secs(61),
            b"rolled\n",
        )
        .unwrap();
        log.flush().unwrap();
        assert_eq!(
            std::fs::read_to_string(log.path_on(day("2030-01-02"))).unwrap(),
            "rolled\n"
        );
    }

    #[test]
    fn only_dated_names_of_the_prefix_match() {
        let root = tempfile::tempdir().unwrap();
        let log = DailyLogFile::open(root.path(), "hz-server", 14).unwrap();
        assert_eq!(
            log.day_of("hz-server.2030-02-03.log"),
            Some(day("2030-02-03"))
        );
        assert_eq!(log.day_of("hz-server.2030-2-3.log"), None);
        assert_eq!(log.day_of("hz-server-old.2030-02-03.log"), None);
        assert_eq!(log.day_of("hz-server.2030-02-03.log.bak"), None);
        assert_eq!(log.day_of("hz-server.not-a-date.log"), None);
    }
}
