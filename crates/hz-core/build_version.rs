// Shared by crates/hz-core/build.rs and tests: deterministic 4-part build version (`<major>.<minor>.<patch>.<n>`).

/// Parses a non-negative base-10 build number (surrounding whitespace allowed); anything else is `None`.
pub fn normalized_build_number(value: &str) -> Option<u64> {
    let trimmed = value.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    trimmed.parse::<u64>().ok()
}

/// Inserts the monotonic 4th version component before any SemVer pre-release suffix:
/// `"1.2.0"` + `3` -> `"1.2.0.3"`, `"1.3.0-rc.1"` + `2` -> `"1.3.0.2-rc.1"`.
pub fn format_build_version(base: &str, build_number: u64) -> String {
    let base = base.trim();
    match base.split_once('-') {
        Some((core, suffix)) => format!("{core}.{build_number}-{suffix}"),
        None => format!("{base}.{build_number}"),
    }
}
