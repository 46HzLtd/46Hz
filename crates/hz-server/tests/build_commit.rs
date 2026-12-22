//! The build commit build.rs embeds (`HZ_BUILD_COMMIT_SHORT`): the rule for what may be stated, and that a build from
//! a git checkout states HEAD.

use std::path::Path;
use std::process::Command;

include!("../build_commit.rs");

#[test]
fn only_a_hash_of_seven_to_forty_hex_digits_is_stated_as_seven_lowercase_digits() {
    let full = "070E47562593012D6D2CF21C60B2CFDBA987563D";
    assert_eq!(normalized_commit(full).as_deref(), Some("070e475"));
    assert_eq!(normalized_commit("211b085").as_deref(), Some("211b085"));
    assert_eq!(normalized_commit(" 211b0855\n").as_deref(), Some("211b085"));
    for unusable in [
        "",
        "   ",
        "211b08",
        &format!("{full}0"),
        "211b08z",
        "unknown",
        "211b085-dirty",
        "211b085\ncargo:rustc-link-arg=x",
    ] {
        assert_eq!(normalized_commit(unusable), None, "{unusable:?}");
    }
}

#[test]
fn a_build_from_a_git_checkout_states_head() {
    let embedded = option_env!("HZ_BUILD_COMMIT_SHORT");
    if let Some(commit) = embedded {
        assert_eq!(normalized_commit(commit).as_deref(), Some(commit));
    }
    // An explicit HZ_BUILD_COMMIT at build time decides alone (images, package:windows): nothing to compare with git.
    if option_env!("HZ_BUILD_COMMIT").is_some() {
        return;
    }
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let head = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(manifest)
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| normalized_commit(&String::from_utf8_lossy(&output.stdout)));
    match head {
        // A stale value (HEAD moved without build.rs rerunning) fails here.
        Some(head) => assert_eq!(
            embedded,
            Some(head.as_str()),
            "the embedded commit is not HEAD"
        ),
        // No git (a source archive): nothing is stated.
        None => assert_eq!(embedded, None),
    }
}

mod version_rules {
    include!("../../hz-core/build_version.rs");
}

#[test]
fn build_version_parses_monotonic_build_numbers_and_formats_four_parts() {
    assert_eq!(version_rules::normalized_build_number("0"), Some(0));
    assert_eq!(version_rules::normalized_build_number(" 42\n"), Some(42));
    for bad in ["", "   ", "-1", "1a", "1.2", "3\ncargo:warning=x"] {
        assert_eq!(version_rules::normalized_build_number(bad), None, "{bad:?}");
    }
    assert_eq!(version_rules::format_build_version("1.2.0", 0), "1.2.0.0");
    assert_eq!(version_rules::format_build_version("1.2.0", 7), "1.2.0.7");
    assert_eq!(
        version_rules::format_build_version("1.3.0-rc.1", 2),
        "1.3.0.2-rc.1"
    );
}

#[test]
fn core_and_platform_embed_matching_four_part_build_version() {
    assert_eq!(hz_core::BUILD_NUMBER, hz_platform::BUILD_NUMBER);
    assert_eq!(hz_core::BUILD_VERSION, hz_platform::BUILD_VERSION);
    let n = version_rules::normalized_build_number(hz_core::BUILD_NUMBER)
        .expect("HZ_BUILD_NUMBER is a non-negative integer");
    assert_eq!(
        hz_core::BUILD_VERSION,
        version_rules::format_build_version(env!("CARGO_PKG_VERSION"), n)
    );
}
