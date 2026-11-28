//! `KEY=VALUE` environment files.
//!
//! A Windows service has no shell to export variables from, so its
//! environment (secrets included) lives in a file next to the binary, the
//! counterpart of systemd's `EnvironmentFile=`. The format is the common
//! subset of dotenv files:
//!
//! - one `KEY=VALUE` per line; `KEY` is `[A-Za-z_][A-Za-z0-9_]*`;
//! - blank lines and lines starting with `#` are ignored;
//! - the value is everything after the first `=`, trimmed; one pair of
//!   matching `"` or `'` around it is removed (no escapes, no variable
//!   expansion, no inline comments: `#` inside a value is kept);
//! - a UTF-8 byte order mark at the start is ignored (Notepad writes one).
//!
//! Errors name the line number and never echo a value.
//!
//! [`edit`] changes values in place (comments, order and line endings are
//! kept), [`redacted_rendering`] is the form the configuration history
//! records (secret values replaced by their [`fingerprint`]).

use std::path::Path;

/// What a secret value is recorded as: `set:` and the first 8 hexadecimal
/// characters of its SHA-256 (enough to see that it changed, nothing to
/// recover it from).
pub const FINGERPRINT_PREFIX: &str = "set:";

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum EnvFileError {
    #[error("cannot read {path}: {reason}")]
    Read { path: String, reason: String },
    #[error("line {line}: expected KEY=VALUE")]
    MissingEquals { line: usize },
    #[error("line {line}: `{key}` is not a valid variable name")]
    InvalidKey { line: usize, key: String },
    #[error("line {line}: `{key}` is set twice (first on line {first})")]
    Duplicate {
        line: usize,
        first: usize,
        key: String,
    },
    #[error("line {line}: the value of `{key}` contains a NUL character")]
    Nul { line: usize, key: String },
    #[error("`{key}` is not a valid variable name")]
    InvalidName { key: String },
    #[error("the value of `{key}` cannot be written to an environment file: {reason}")]
    InvalidValue { key: String, reason: &'static str },
}

/// Reads and parses an environment file.
pub fn read(path: &Path) -> Result<Vec<(String, String)>, EnvFileError> {
    let text = std::fs::read_to_string(path).map_err(|e| EnvFileError::Read {
        path: path.display().to_string(),
        reason: e.to_string(),
    })?;
    parse(&text)
}

/// Parses environment-file text into `(key, value)` pairs in file order.
pub fn parse(text: &str) -> Result<Vec<(String, String)>, EnvFileError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut entries: Vec<(String, String)> = Vec::new();
    let mut lines_of: Vec<usize> = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let line = index + 1;
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((key, value)) = trimmed.split_once('=') else {
            return Err(EnvFileError::MissingEquals { line });
        };
        let key = key.trim();
        if !is_valid_key(key) {
            return Err(EnvFileError::InvalidKey {
                line,
                key: key.to_owned(),
            });
        }
        if let Some(position) = entries.iter().position(|(k, _)| k == key) {
            return Err(EnvFileError::Duplicate {
                line,
                first: lines_of[position],
                key: key.to_owned(),
            });
        }
        let value = unquote(value.trim());
        if value.contains('\0') {
            return Err(EnvFileError::Nul {
                line,
                key: key.to_owned(),
            });
        }
        entries.push((key.to_owned(), value.to_owned()));
        lines_of.push(line);
    }
    Ok(entries)
}

/// Whether `key` is a variable name this format accepts
/// (`[A-Za-z_][A-Za-z0-9_]*`).
pub fn is_valid_key(key: &str) -> bool {
    let mut chars = key.chars();
    matches!(chars.next(), Some(c) if c == '_' || c.is_ascii_alphabetic())
        && chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
}

fn unquote(value: &str) -> &str {
    for quote in ['"', '\''] {
        if value.len() >= 2 && value.starts_with(quote) && value.ends_with(quote) {
            return &value[1..value.len() - 1];
        }
    }
    value
}

/// `value` as it is written after `KEY=` so that [`parse`] reads it back
/// unchanged: as it is, or inside one pair of `"` when it has surrounding
/// whitespace or surrounding quotes of its own. Line breaks and NUL cannot be
/// written.
pub fn render_value(key: &str, value: &str) -> Result<String, EnvFileError> {
    if value.contains(['\n', '\r']) {
        return Err(EnvFileError::InvalidValue {
            key: key.to_owned(),
            reason: "it contains a line break",
        });
    }
    if value.contains('\0') {
        return Err(EnvFileError::InvalidValue {
            key: key.to_owned(),
            reason: "it contains a NUL character",
        });
    }
    let looks_quoted = value.len() >= 2
        && ((value.starts_with('"') && value.ends_with('"'))
            || (value.starts_with('\'') && value.ends_with('\'')));
    if value != value.trim() || looks_quoted {
        Ok(format!("\"{value}\""))
    } else {
        Ok(value.to_owned())
    }
}

/// The key of an assignment line, or of a commented-out one (`# KEY=...`).
fn assignment_key(line: &str) -> Option<(&str, bool)> {
    let trimmed = line.trim();
    let (body, commented) = match trimmed.strip_prefix('#') {
        Some(rest) => (rest.trim_start(), true),
        None => (trimmed, false),
    };
    let (key, _) = body.split_once('=')?;
    let key = key.trim();
    is_valid_key(key).then_some((key, commented))
}

/// Applies `changes` (`Some(value)` sets, `None` removes) to environment-file
/// text and returns the new text. Comments, blank lines, the order of the
/// other entries, a byte order mark and the line ending style are kept; a
/// changed entry keeps its place, a new one goes right after a commented-out
/// `# KEY=...` line for it when there is one, else to the end. The result is
/// parsed again and must read back exactly the requested values.
pub fn edit(text: &str, changes: &[(String, Option<String>)]) -> Result<String, EnvFileError> {
    for (key, value) in changes {
        if !is_valid_key(key) {
            return Err(EnvFileError::InvalidName { key: key.clone() });
        }
        if let Some(value) = value {
            render_value(key, value)?;
        }
    }
    // The input must be a valid file (errors name lines, never values).
    parse(text)?;
    let bom = text.starts_with('\u{feff}');
    let body = text.strip_prefix('\u{feff}').unwrap_or(text);
    let newline = if body.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = body.lines().map(str::to_owned).collect();
    let mut done = vec![false; changes.len()];

    let mut index = 0;
    while index < lines.len() {
        let key = match assignment_key(&lines[index]) {
            Some((key, false)) => Some(key.to_owned()),
            _ => None,
        };
        if let Some(key) = key
            && let Some(position) = changes.iter().position(|(k, _)| *k == key)
        {
            done[position] = true;
            match &changes[position].1 {
                Some(value) => {
                    lines[index] = format!("{key}={}", render_value(&key, value)?);
                }
                None => {
                    lines.remove(index);
                    continue;
                }
            }
        }
        index += 1;
    }
    for (position, (key, value)) in changes.iter().enumerate() {
        let Some(value) = value else { continue };
        if done[position] {
            continue;
        }
        let line = format!("{key}={}", render_value(key, value)?);
        let commented = lines
            .iter()
            .rposition(|l| matches!(assignment_key(l), Some((k, true)) if k == key));
        match commented {
            Some(at) => lines.insert(at + 1, line),
            None => lines.push(line),
        }
    }

    let mut out = String::with_capacity(text.len() + 64);
    if bom {
        out.push('\u{feff}');
    }
    for line in &lines {
        out.push_str(line);
        out.push_str(newline);
    }
    // Read the result back: exactly the requested values, nothing broken.
    let parsed = parse(&out)?;
    for (key, value) in changes {
        let found = parsed.iter().find(|(k, _)| k == key).map(|(_, v)| v);
        if found != value.as_ref() {
            return Err(EnvFileError::InvalidValue {
                key: key.clone(),
                reason: "it would not read back unchanged",
            });
        }
    }
    Ok(out)
}

/// The fingerprint of a secret value (see [`FINGERPRINT_PREFIX`]).
pub fn fingerprint(value: &str) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, value.as_bytes());
    let hex: String = digest.as_ref()[..4]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("{FINGERPRINT_PREFIX}{hex}")
}

/// The form of an environment file the configuration history records: one
/// `KEY=VALUE` line per entry in file order, no comments (a commented-out
/// old secret must not reach the history), and every value for which
/// `is_secret` is true replaced by its [`fingerprint`] (an empty secret
/// stays empty: "not set").
pub fn redacted_rendering(
    file_name: &str,
    entries: &[(String, String)],
    is_secret: impl Fn(&str) -> bool,
) -> String {
    let mut out = format!(
        "# {file_name} as the configuration history records it: comments are left out and every\n# secret value is replaced by {FINGERPRINT_PREFIX}<first 8 hex characters of its SHA-256>.\n"
    );
    for (key, value) in entries {
        let shown = if is_secret(key) && !value.is_empty() {
            fingerprint(value)
        } else {
            // A value that cannot be rendered never reached a parsed file.
            render_value(key, value).unwrap_or_default()
        };
        out.push_str(key);
        out.push('=');
        out.push_str(&shown);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(text: &str) -> Vec<(String, String)> {
        parse(text).unwrap()
    }

    #[test]
    fn parses_the_dotenv_subset() {
        let text = "\u{feff}# service environment\n\nHZ_ENV=production\n  HZ_BIND = 127.0.0.1:4646  \nQUOTED=\"a b\"\nSINGLE='c=d'\nEMPTY=\nHASH=abc#def\nB64=q83v+/A==\n";
        assert_eq!(
            pairs(text),
            [
                ("HZ_ENV", "production"),
                ("HZ_BIND", "127.0.0.1:4646"),
                ("QUOTED", "a b"),
                ("SINGLE", "c=d"),
                ("EMPTY", ""),
                ("HASH", "abc#def"),
                ("B64", "q83v+/A=="),
            ]
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
        );
        assert_eq!(pairs("CRLF=1\r\nNEXT=2\r\n").len(), 2);
        assert_eq!(pairs("Q=\"\"")[0].1, "");
        assert_eq!(pairs("Q=\"unbalanced")[0].1, "\"unbalanced");
    }

    #[test]
    fn errors_name_the_line_and_never_the_value() {
        assert_eq!(
            parse("A=1\nsecret-without-equals\n"),
            Err(EnvFileError::MissingEquals { line: 2 })
        );
        let error = parse("A=1\n1BAD=hunter2\n").unwrap_err();
        assert_eq!(
            error,
            EnvFileError::InvalidKey {
                line: 2,
                key: "1BAD".into()
            }
        );
        assert!(!error.to_string().contains("hunter2"));
        assert_eq!(
            parse("A=1\n\nA=2\n"),
            Err(EnvFileError::Duplicate {
                line: 3,
                first: 1,
                key: "A".into()
            })
        );
        assert!(parse("export A=1").is_err());
        assert!(matches!(
            parse("A=x\0y"),
            Err(EnvFileError::Nul { line: 1, .. })
        ));
    }

    fn set(key: &str, value: &str) -> (String, Option<String>) {
        (key.to_owned(), Some(value.to_owned()))
    }

    fn unset(key: &str) -> (String, Option<String>) {
        (key.to_owned(), None)
    }

    #[test]
    fn edits_keep_comments_order_and_line_endings() {
        let text = "# service environment\nHZ_ENV=development\n\n# HZ_SERVER_ID=kr-seoul-1\nHZ_BIND=127.0.0.1:4646\nOLD=1\n";
        let edited = edit(
            text,
            &[
                set("HZ_ENV", "production"),
                set("HZ_SERVER_ID", "kr-seoul-1"),
                unset("OLD"),
                set("NEW", " padded "),
                unset("NEVER_THERE"),
            ],
        )
        .unwrap();
        assert_eq!(
            edited,
            "# service environment\nHZ_ENV=production\n\n# HZ_SERVER_ID=kr-seoul-1\nHZ_SERVER_ID=kr-seoul-1\nHZ_BIND=127.0.0.1:4646\nNEW=\" padded \"\n"
        );
        assert_eq!(
            pairs(&edited)
                .into_iter()
                .find(|(k, _)| k == "NEW")
                .unwrap()
                .1,
            " padded "
        );
        // CRLF and a byte order mark survive.
        let crlf = edit("\u{feff}A=1\r\nB=2\r\n", &[set("B", "3")]).unwrap();
        assert_eq!(crlf, "\u{feff}A=1\r\nB=3\r\n");
        // Values that look quoted are quoted again, so they read back as given.
        for value in ["\"quoted\"", "'single'", "", "a#b", "x=y", "\"", " "] {
            let edited = edit("", &[set("V", value)]).unwrap();
            assert_eq!(
                pairs(&edited),
                [("V".to_owned(), value.to_owned())],
                "{value:?}"
            );
        }
    }

    #[test]
    fn edits_refuse_what_the_format_cannot_hold() {
        assert!(matches!(
            edit("A=1\n", &[set("1BAD", "x")]),
            Err(EnvFileError::InvalidName { .. })
        ));
        let error = edit("A=1\n", &[set("A", "two\nlines-secret")]).unwrap_err();
        assert!(matches!(error, EnvFileError::InvalidValue { .. }));
        assert!(!error.to_string().contains("lines-secret"));
        assert!(edit("A=1\n", &[set("A", "nul\0")]).is_err());
        // A broken file is not edited.
        assert!(edit("A=1\nbroken\n", &[set("A", "2")]).is_err());
    }

    #[test]
    fn redacted_rendering_never_contains_a_secret() {
        let entries = vec![
            ("HZ_ENV".to_owned(), "production".to_owned()),
            (
                "HZ_SESSION_SECRET".to_owned(),
                "very-secret-value".to_owned(),
            ),
            ("EMPTY_SECRET".to_owned(), String::new()),
            ("PADDED".to_owned(), " x ".to_owned()),
        ];
        let rendered = redacted_rendering("hz-server.env", &entries, |key| key.contains("SECRET"));
        assert!(!rendered.contains("very-secret-value"), "{rendered}");
        assert!(rendered.contains("HZ_ENV=production\n"));
        let fp = fingerprint("very-secret-value");
        assert!(fp.starts_with("set:") && fp.len() == 12, "{fp}");
        assert!(rendered.contains(&format!("HZ_SESSION_SECRET={fp}\n")));
        assert!(rendered.contains("EMPTY_SECRET=\n"));
        // It parses as an environment file itself.
        let parsed = parse(&rendered).unwrap();
        assert_eq!(parsed.len(), 4);
        assert_eq!(parsed[3].1, " x ");
        assert_ne!(fingerprint("a"), fingerprint("b"));
        assert_eq!(fingerprint("a"), fingerprint("a"));
    }

    #[test]
    fn reads_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hz.env");
        std::fs::write(&path, "A=1\n").unwrap();
        assert_eq!(read(&path).unwrap(), [("A".to_owned(), "1".to_owned())]);
        assert!(matches!(
            read(&dir.path().join("missing.env")),
            Err(EnvFileError::Read { .. })
        ));
    }
}
