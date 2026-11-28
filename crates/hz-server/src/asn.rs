//! Offline ASN lookup table loaded from an iptoasn 5-column TSV file.
//!
//! Its only consumer is the `GET /api/v1/diagnosis` self-echo
//! ([`crate::routes::diagnosis`]), which shows the requester the network
//! (autonomous system) of their own address, live. Nothing it resolves is
//! stored: origin records, staff summaries and "my records" carry no ASN
//! (schema 15).
//!
//! Expected format per non-empty, non-comment line:
//! `range_start \t range_end \t AS_number \t country_code \t AS_description`
//!
//! Design invariants:
//! - `country_code` is strictly ignored at parse time and never stored or
//!   returned anywhere.
//! - Missing, unreadable or malformed tables never fail a request: lookups
//!   gracefully return `None` (/diagnosis then shows an unknown network).
//! - Changes on disk (`modified`, `len`) trigger transparent hot reload without
//!   restarting the server. One caller parses the new file at a time; the
//!   others keep using the table they have (the monthly table is large, and a
//!   burst of submissions after the swap used to parse it once each).
//! - Resolved client addresses are never logged here.

use std::cmp::Reverse;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::net::IpAddr;
use std::ops::Sub;
use std::path::{Path, PathBuf};
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::SystemTime;

use chrono::{DateTime, Utc};

/// AS number and operator description resolved for a client IP address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AsnInfo {
    pub asn: i64,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileStamp {
    modified: Option<SystemTime>,
    len: u64,
}

#[derive(Debug, Clone)]
struct Range<A> {
    start: A,
    end: A,
    max_end: A,
    asn: i64,
    name: Option<String>,
}

#[derive(Debug, Default)]
struct AsnState {
    stamp: Option<FileStamp>,
    updated_at: Option<DateTime<Utc>>,
    v4: Vec<Range<u32>>,
    v6: Vec<Range<u128>>,
}

/// Thread-safe, hot-reloading IP-to-ASN lookup table backed by an offline TSV.
#[derive(Debug)]
pub struct AsnTable {
    path: Option<PathBuf>,
    state: RwLock<AsnState>,
    /// A reload is parsing the file (single flight).
    reloading: AtomicBool,
    /// How many times the file was parsed (tests).
    parses: AtomicUsize,
}

/// Clears the single-flight flag when the reload ends, even by a panic.
struct ReloadDone<'a>(&'a AtomicBool);

impl Drop for ReloadDone<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl AsnTable {
    /// Creates an empty lookup table that never reads the filesystem (tests).
    pub fn empty() -> Self {
        Self {
            path: None,
            state: RwLock::new(AsnState::default()),
            reloading: AtomicBool::new(false),
            parses: AtomicUsize::new(0),
        }
    }

    /// Loads the TSV at `path` if it exists; a missing or unreadable file
    /// starts empty and is retried lazily on future lookups when placed on disk.
    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let table = Self {
            path: Some(path),
            state: RwLock::new(AsnState::default()),
            reloading: AtomicBool::new(false),
            parses: AtomicUsize::new(0),
        };
        table.maybe_reload();
        table
    }

    /// Parses an iptoasn TSV string in memory (useful for unit tests).
    pub fn from_tsv(content: &str, updated_at: Option<DateTime<Utc>>) -> Self {
        let mut state = parse_tsv_bytes(content.as_bytes());
        state.updated_at = updated_at;
        Self {
            path: None,
            state: RwLock::new(state),
            reloading: AtomicBool::new(false),
            parses: AtomicUsize::new(0),
        }
    }

    /// Resolves `ip` to its routed ASN, reloading the backing file first if its
    /// size or modification timestamp changed.
    pub fn lookup(&self, ip: IpAddr) -> Option<AsnInfo> {
        self.maybe_reload();
        let canonical = ip.to_canonical();
        let guard = self.state.read().unwrap_or_else(|e| e.into_inner());
        match canonical {
            IpAddr::V4(v4) => lookup_range(&guard.v4, u32::from(v4)),
            IpAddr::V6(v6) => lookup_range(&guard.v6, u128::from(v6)),
        }
    }

    /// How many times the backing file was parsed.
    #[cfg(test)]
    fn parse_count(&self) -> usize {
        self.parses.load(Ordering::Relaxed)
    }

    /// Modification timestamp of the currently loaded TSV file, if present.
    pub fn updated_at(&self) -> Option<DateTime<Utc>> {
        self.maybe_reload();
        let guard = self.state.read().unwrap_or_else(|e| e.into_inner());
        guard.updated_at
    }

    fn maybe_reload(&self) {
        let Some(path) = self.path.as_deref() else {
            return;
        };
        let meta = match std::fs::metadata(path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                let already_empty = {
                    let guard = self.state.read().unwrap_or_else(|e| e.into_inner());
                    guard.stamp.is_none() && guard.updated_at.is_none()
                };
                if !already_empty {
                    let mut guard = self.state.write().unwrap_or_else(|e| e.into_inner());
                    *guard = AsnState::default();
                }
                return;
            }
            Err(err) => {
                tracing::warn!(
                    path = %path.display(),
                    error = %err,
                    "could not stat ASN table; keeping previous state"
                );
                return;
            }
        };

        let stamp = FileStamp {
            modified: meta.modified().ok(),
            len: meta.len(),
        };
        let current = || {
            let guard = self.state.read().unwrap_or_else(|e| e.into_inner());
            guard.stamp.as_ref() == Some(&stamp)
        };
        if current() {
            return;
        }
        // One reload at a time: a caller that finds one running keeps using
        // the table it has.
        if self.reloading.swap(true, Ordering::AcqRel) {
            return;
        }
        let _done = ReloadDone(&self.reloading);
        // A reload that ended just before this one may have read it already.
        if current() {
            return;
        }

        self.parses.fetch_add(1, Ordering::Relaxed);
        match read_tsv_file(path, stamp) {
            Ok(next) => {
                let mut guard = self.state.write().unwrap_or_else(|e| e.into_inner());
                *guard = next;
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                let mut guard = self.state.write().unwrap_or_else(|e| e.into_inner());
                *guard = AsnState::default();
            }
            Err(err) => {
                tracing::warn!(
                    path = %path.display(),
                    error = %err,
                    "could not read ASN table; keeping previous state"
                );
            }
        }
    }
}

fn read_tsv_file(path: &Path, stamp: FileStamp) -> std::io::Result<AsnState> {
    let file = File::open(path)?;
    // Re-stat the opened file handle when available so updated_at matches what
    // was actually read.
    let actual_stamp = match file.metadata() {
        Ok(meta) => FileStamp {
            modified: meta.modified().ok(),
            len: meta.len(),
        },
        Err(_) => stamp,
    };
    let reader = BufReader::new(file);
    let mut next = parse_tsv_reader(reader);
    next.updated_at = actual_stamp.modified.map(DateTime::<Utc>::from);
    next.stamp = Some(actual_stamp);
    Ok(next)
}

fn parse_tsv_bytes(bytes: &[u8]) -> AsnState {
    parse_tsv_reader(BufReader::new(bytes))
}

fn parse_tsv_reader<R: BufRead>(mut reader: R) -> AsnState {
    let mut v4: Vec<Range<u32>> = Vec::new();
    let mut v6: Vec<Range<u128>> = Vec::new();
    let mut buf = Vec::with_capacity(256);

    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) => break,
            Ok(_) => {
                let Ok(line) = std::str::from_utf8(&buf) else {
                    continue;
                };
                match parse_line(line) {
                    Some(ParsedRange::V4(range)) => v4.push(range),
                    Some(ParsedRange::V6(range)) => v6.push(range),
                    None => {}
                }
            }
            Err(_) => break,
        }
    }

    build_index(&mut v4);
    build_index(&mut v6);

    AsnState {
        stamp: None,
        updated_at: None,
        v4,
        v6,
    }
}

enum ParsedRange {
    V4(Range<u32>),
    V6(Range<u128>),
}

fn parse_line(line: &str) -> Option<ParsedRange> {
    let trimmed = line.trim_end_matches(['\r', '\n']);
    if trimmed.trim().is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let mut cols = trimmed.split('\t');
    let start_str = cols.next()?.trim();
    let end_str = cols.next()?.trim();
    let asn_str = cols.next()?.trim();
    let _country_code = cols.next()?;
    let desc_str = cols.next()?;
    if cols.next().is_some() {
        return None;
    }

    let start = start_str.parse::<IpAddr>().ok()?.to_canonical();
    let end = end_str.parse::<IpAddr>().ok()?.to_canonical();
    let asn = parse_asn_number(asn_str)?;
    let desc = desc_str.trim();
    let name = (!desc.is_empty()).then(|| desc.to_owned());

    match (start, end) {
        (IpAddr::V4(s), IpAddr::V4(e)) => {
            let s = u32::from(s);
            let e = u32::from(e);
            (s <= e).then_some(ParsedRange::V4(Range {
                start: s,
                end: e,
                max_end: e,
                asn,
                name,
            }))
        }
        (IpAddr::V6(s), IpAddr::V6(e)) => {
            let s = u128::from(s);
            let e = u128::from(e);
            (s <= e).then_some(ParsedRange::V6(Range {
                start: s,
                end: e,
                max_end: e,
                asn,
                name,
            }))
        }
        _ => None,
    }
}

fn parse_asn_number(raw: &str) -> Option<i64> {
    let s = raw.trim();
    let digits = s
        .strip_prefix("AS")
        .or_else(|| s.strip_prefix("as"))
        .or_else(|| s.strip_prefix("As"))
        .or_else(|| s.strip_prefix("aS"))
        .unwrap_or(s)
        .trim();
    let val = digits.parse::<u32>().ok()?;
    (val > 0).then(|| i64::from(val))
}

fn build_index<A: Ord + Copy>(ranges: &mut [Range<A>]) {
    ranges.sort_by_key(|r| (r.start, Reverse(r.end)));
    let mut running_max: Option<A> = None;
    for r in ranges {
        running_max = Some(match running_max {
            None => r.end,
            Some(prev) => prev.max(r.end),
        });
        r.max_end = running_max.expect("just assigned");
    }
}

fn lookup_range<A: Ord + Copy + Sub<Output = A>>(ranges: &[Range<A>], addr: A) -> Option<AsnInfo> {
    let mut idx = ranges.partition_point(|r| r.start <= addr);
    let mut best: Option<&Range<A>> = None;
    while idx > 0 {
        idx -= 1;
        let candidate = &ranges[idx];
        if addr > candidate.max_end {
            break;
        }
        if addr <= candidate.end {
            let tighter = match best {
                None => true,
                Some(prev) => (candidate.end - candidate.start) < (prev.end - prev.start),
            };
            if tighter {
                best = Some(candidate);
            }
        }
    }
    best.map(|r| AsnInfo {
        asn: r.asn,
        name: r.name.clone(),
    })
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, Ipv6Addr};
    use std::time::Duration;

    use super::*;

    const SAMPLE_TSV: &str = "\
# comment header
0.0.0.0\t0.255.255.255\t0\tNone\tNot routed
1.0.0.0\t1.0.0.255\t13335\tUS\tCLOUDFLARENET
1.0.1.0\t1.0.3.255\t4134\tCN\tCHINANET-BACKBONE
203.0.113.0\t203.0.113.255\tAS4766\tKR\tKIXS-AS-KR
203.0.113.128\t203.0.113.191\t9318\tKR\tSKB-AS
not-an-ip\t1.2.3.4\t123\tKR\tBad Start
1.2.3.4\t1.2.3.0\t123\tKR\tReversed Range
1.2.3.4\t1.2.3.5\t123\tKR\tExtra\tColumn
1.2.3.4\t1.2.3.5\tnotanumber\tKR\tBad ASN
1.2.3.4\t1.2.3.5\t123\tMissing Description
2001:4860:4860::\t2001:4860:4860::ffff\t15169\tUS\tGOOGLE
2400:cb00::\t2400:cb00:ffff:ffff:ffff:ffff:ffff:ffff\t13335\tUS\tCLOUDFLARENET
";

    #[test]
    fn resolves_ipv4_ipv6_mapped_and_ignores_as0_and_corrupt_lines() {
        let now = DateTime::from_timestamp(1_767_225_600, 0).unwrap();
        let table = AsnTable::from_tsv(SAMPLE_TSV, Some(now));
        assert_eq!(table.updated_at(), Some(now));

        // AS0 / unrouted returns None.
        assert_eq!(table.lookup(IpAddr::V4(Ipv4Addr::new(0, 1, 2, 3))), None);
        // Outside all ranges returns None.
        assert_eq!(table.lookup(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1))), None);

        // IPv4 routed hit (country code "US" is never present).
        assert_eq!(
            table.lookup(IpAddr::V4(Ipv4Addr::new(1, 0, 0, 42))),
            Some(AsnInfo {
                asn: 13335,
                name: Some("CLOUDFLARENET".into()),
            })
        );

        // Nested range picks the tightest prefix first, outer outside it.
        assert_eq!(
            table.lookup(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 150))),
            Some(AsnInfo {
                asn: 9318,
                name: Some("SKB-AS".into()),
            })
        );
        assert_eq!(
            table.lookup(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 10))),
            Some(AsnInfo {
                asn: 4766,
                name: Some("KIXS-AS-KR".into()),
            })
        );

        // IPv4-mapped IPv6 maps onto IPv4 ranges.
        let mapped = Ipv4Addr::new(1, 0, 1, 10).to_ipv6_mapped();
        assert_eq!(
            table.lookup(IpAddr::V6(mapped)),
            Some(AsnInfo {
                asn: 4134,
                name: Some("CHINANET-BACKBONE".into()),
            })
        );

        // Native IPv6 hit.
        let v6: Ipv6Addr = "2001:4860:4860::8888".parse().unwrap();
        assert_eq!(
            table.lookup(IpAddr::V6(v6)),
            Some(AsnInfo {
                asn: 15169,
                name: Some("GOOGLE".into()),
            })
        );
    }

    #[test]
    fn corrupt_non_utf8_lines_are_skipped_without_failing_valid_ones() {
        let mut raw = b"1.1.1.0\t1.1.1.255\t13335\t\xff\tBadCountry\n".to_vec();
        raw.extend_from_slice(b"8.8.8.0\t8.8.8.255\t15169\tUS\tGOOGLE\n");
        let parsed = parse_tsv_bytes(&raw);
        assert_eq!(
            lookup_range(&parsed.v4, u32::from(Ipv4Addr::new(8, 8, 8, 8))),
            Some(AsnInfo {
                asn: 15169,
                name: Some("GOOGLE".into()),
            })
        );
        assert_eq!(
            lookup_range(&parsed.v4, u32::from(Ipv4Addr::new(1, 1, 1, 1))),
            None
        );
    }

    #[test]
    fn missing_file_and_hot_reload_and_removal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ip2asn-combined.tsv");

        let table = AsnTable::load(&path);
        assert!(table.updated_at().is_none());
        assert_eq!(table.lookup(IpAddr::V4(Ipv4Addr::new(1, 0, 0, 1))), None);

        // Write initial table on disk: next lookup loads it automatically.
        std::fs::write(&path, "1.0.0.0\t1.0.0.255\t13335\tUS\tCLOUDFLARENET\n").unwrap();
        assert!(table.updated_at().is_some());
        assert_eq!(
            table.lookup(IpAddr::V4(Ipv4Addr::new(1, 0, 0, 1))),
            Some(AsnInfo {
                asn: 13335,
                name: Some("CLOUDFLARENET".into()),
            })
        );

        // Replace the file (different length and bumped mtime): next lookup reloads.
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(
            &path,
            "1.0.0.0\t1.0.0.255\t99999\tKR\tREPLACED-ORG-NAME-LONG\n",
        )
        .unwrap();
        assert_eq!(
            table.lookup(IpAddr::V4(Ipv4Addr::new(1, 0, 0, 1))),
            Some(AsnInfo {
                asn: 99999,
                name: Some("REPLACED-ORG-NAME-LONG".into()),
            })
        );

        // Remove the file: table gracefully drops back to empty.
        std::fs::remove_file(&path).unwrap();
        assert!(table.updated_at().is_none());
        assert_eq!(table.lookup(IpAddr::V4(Ipv4Addr::new(1, 0, 0, 1))), None);
    }

    #[test]
    fn a_new_table_is_parsed_once_however_many_lookups_meet_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ip2asn-combined.tsv");
        let table_text = |asn: u32| {
            let mut text = String::new();
            for i in 0..60_000u32 {
                let a = i >> 8;
                let b = i & 0xff;
                text.push_str(&format!(
                    "10.{a}.{b}.0\t10.{a}.{b}.255\t{asn}\tKR\tNET-{i}\n"
                ));
            }
            text
        };
        std::fs::write(&path, table_text(64_500)).unwrap();
        let table = std::sync::Arc::new(AsnTable::load(&path));
        assert_eq!(table.parse_count(), 1);

        // The monthly swap, then a burst of submissions at once.
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&path, table_text(64_501) + "# swapped\n").unwrap();
        let start = std::sync::Arc::new(std::sync::Barrier::new(8));
        let lookups: Vec<_> = (0..8)
            .map(|_| {
                let (table, start) = (table.clone(), start.clone());
                std::thread::spawn(move || {
                    start.wait();
                    table.lookup(IpAddr::V4(Ipv4Addr::new(10, 1, 2, 3)))
                })
            })
            .collect();
        for lookup in lookups {
            // Each answer comes from the old table or the new one, never none.
            let asn = lookup.join().unwrap().expect("a table answers").asn;
            assert!(asn == 64_500 || asn == 64_501, "{asn}");
        }
        assert_eq!(table.parse_count(), 2, "one reload, not one per lookup");
        assert_eq!(
            table
                .lookup(IpAddr::V4(Ipv4Addr::new(10, 1, 2, 3)))
                .unwrap()
                .asn,
            64_501
        );
        assert_eq!(table.parse_count(), 2);
    }
}
