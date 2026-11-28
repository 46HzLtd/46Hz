// Shared by build.rs and tests/build_commit.rs (both `include!` it): what may be stated as the build commit.

/// Shown length of the build commit: the abbreviated form git prints by default.
pub const BUILD_COMMIT_LEN: usize = 7;

/// Seven lowercase hex digits from a hash of 7..=40 hex digits (surrounding whitespace allowed); anything else is
/// `None`, so nothing but a commit hash can reach the binary, the API or the home page.
pub fn normalized_commit(value: &str) -> Option<String> {
    let value = value.trim().to_ascii_lowercase();
    let valid = (BUILD_COMMIT_LEN..=40).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_hexdigit());
    valid.then(|| value[..BUILD_COMMIT_LEN].to_owned())
}
