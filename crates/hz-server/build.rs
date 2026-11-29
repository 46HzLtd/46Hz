//! Embeds the commit the server is built from as `HZ_BUILD_COMMIT_SHORT` (seven lowercase hex digits). The public
//! config serves it as `brand.commit`, the home page states it as the running version, and the footer's source link
//! points at it (`brand.sourceUrl`).
//!
//! The input is `HZ_BUILD_COMMIT`: when it is set, it decides alone (a valid hash is stated, anything else, the empty
//! value included, states none). A container build context has no `.git`, so the images take it as a build argument,
//! and `npm run package:windows` sets it (empty for a package from an unclean tree). When it is unset, the commit comes
//! from `git rev-parse HEAD`; without git nothing is stated. The output has its own name so an unusable input never
//! reaches the binary.

use std::path::{Path, PathBuf};
use std::process::Command;

include!("build_commit.rs");

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=build_commit.rs");
    println!("cargo:rerun-if-env-changed=HZ_BUILD_COMMIT");
    let manifest_dir = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default());
    let commit = match std::env::var("HZ_BUILD_COMMIT") {
        Ok(value) => normalized_commit(&value),
        Err(_) => git_commit(&manifest_dir),
    };
    if let Some(commit) = commit {
        println!("cargo:rustc-env=HZ_BUILD_COMMIT_SHORT={commit}");
    }
}

/// HEAD's commit, with rerun triggers on everything that changes when HEAD moves: HEAD itself, the HEAD reflog
/// (appended on every commit, reset, rebase and pull, even when the branch ref was packed and comes back as a new
/// loose file), the directory of the branch ref, packed-refs and a reftable store. Worktrees resolve through
/// `--git-path`.
fn git_commit(dir: &Path) -> Option<String> {
    let commit = normalized_commit(&git(dir, &["rev-parse", "HEAD"])?)?;
    let mut watched = vec![
        "HEAD".to_owned(),
        "logs/HEAD".to_owned(),
        "packed-refs".to_owned(),
        "reftable".to_owned(),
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
            // A watched path that does not exist would make every build rerun this script.
            if path.exists() {
                println!("cargo:rerun-if-changed={}", path.display());
            }
        }
    }
    Some(commit)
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
