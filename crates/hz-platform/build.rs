//! Embeds the deterministic 4-part build version (`HZ_BUILD_VERSION`, e.g. `1.2.0.3`) and its monotonic build number
//! (`HZ_BUILD_NUMBER`, e.g. `3`), matching `crates/hz-core/build.rs` without adding a dependency on `hz-core` so
//! `hz-indexer` keeps its narrow dependency graph.

use std::path::{Path, PathBuf};
use std::process::Command;

fn normalized_build_number(value: &str) -> Option<u64> {
    let trimmed = value.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    trimmed.parse::<u64>().ok()
}

fn format_build_version(base: &str, build_number: u64) -> String {
    let base = base.trim();
    match base.split_once('-') {
        Some((core, suffix)) => format!("{core}.{build_number}-{suffix}"),
        None => format!("{base}.{build_number}"),
    }
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=HZ_BUILD_NUMBER");
    let base = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_owned());
    let manifest_dir = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default());
    let build_number = match std::env::var("HZ_BUILD_NUMBER") {
        Ok(value) => normalized_build_number(&value).unwrap_or(0),
        Err(_) => git_build_number(&manifest_dir, &base),
    };
    let full = format_build_version(&base, build_number);
    println!("cargo:rustc-env=HZ_BUILD_NUMBER={build_number}");
    println!("cargo:rustc-env=HZ_BUILD_VERSION={full}");
}

fn git_build_number(dir: &Path, base: &str) -> u64 {
    let tag = format!("v{}", base.trim());
    watch_git_state(dir, &tag);
    let range = format!("{tag}..HEAD");
    git(dir, &["rev-list", "--count", &range])
        .and_then(|out| normalized_build_number(&out))
        .unwrap_or(0)
}

fn watch_git_state(dir: &Path, tag: &str) {
    if git(dir, &["rev-parse", "--git-dir"]).is_none() {
        return;
    }
    let mut watched = vec![
        "HEAD".to_owned(),
        "logs/HEAD".to_owned(),
        "packed-refs".to_owned(),
        "reftable".to_owned(),
        "refs/tags".to_owned(),
        format!("refs/tags/{tag}"),
    ];
    if let Some(reference) = git(dir, &["symbolic-ref", "-q", "HEAD"]) {
        if let Some((parent, _)) = reference.rsplit_once('/') {
            watched.push(parent.to_owned());
        }
        watched.push(reference);
    }
    for name in watched {
        if let Some(path) = git(dir, &["rev-parse", "--git-path", &name]) {
            let path = dir.join(path);
            if path.exists() {
                println!("cargo:rerun-if-changed={}", path.display());
            }
        }
    }
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}
