//! The passphrase of the representative's key: read from standard input
//! (`--passphrase-stdin`, what the key-PC app uses) or asked for without echo
//! on the console, and from nowhere else. It is never an argument, an
//! environment variable or a file, never printed, logged or put in JSON.
//!
//! It lives in a buffer that is wiped on drop (`Zeroizing<Vec<u8>>`).
//! Residuals accepted on the offline key PC: Rust's standard-input buffer and
//! the console reader's line are not wiped.

use std::io::{BufRead, IsTerminal};

use zeroize::Zeroizing;

use crate::report::{Failure, code};

/// At least this many characters (Unicode scalar values) for a new
/// passphrase.
pub const MIN_CHARS: usize = 16;
/// At most this many bytes (UTF-8) in a passphrase line.
pub const MAX_BYTES: usize = 1024;

/// A passphrase, wiped on drop. Its bytes are valid UTF-8, exactly as typed.
pub struct Passphrase(Zeroizing<Vec<u8>>);

impl Passphrase {
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self(Zeroizing::new(bytes.to_vec()))
    }
}

impl std::fmt::Debug for Passphrase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Passphrase(<redacted>)")
    }
}

/// Where the passphrase comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    /// One line of standard input (`--passphrase-stdin`).
    Stdin,
    /// A no-echo prompt on the console.
    Console,
}

/// `--passphrase-stdin` reads standard input; without it the console is
/// asked when standard input is a terminal; otherwise nothing can be asked.
pub fn input(passphrase_stdin: bool) -> Result<Input, Failure> {
    if passphrase_stdin {
        Ok(Input::Stdin)
    } else if std::io::stdin().is_terminal() {
        Ok(Input::Console)
    } else {
        Err(missing())
    }
}

fn missing() -> Failure {
    Failure::new(
        code::PASSPHRASE_MISSING,
        "no passphrase: give it as one line on standard input with --passphrase-stdin, or run hz-unseal in a console to be asked for it (it is never taken from an argument, a file or the environment)",
    )
}

fn weak(why: &str) -> Failure {
    Failure::new(
        code::PASSPHRASE_WEAK,
        format!(
            "the passphrase {why}: use at least {MIN_CHARS} characters, no control characters and no space at the start or end (a long ASCII passphrase is easiest to type again on any keyboard)"
        ),
    )
}

/// The passphrase of an existing key: one non-empty line.
pub fn existing(input: Input, what: &str) -> Result<Passphrase, Failure> {
    let line = match input {
        Input::Stdin => read_line(&mut std::io::stdin().lock())?.ok_or_else(missing)?,
        Input::Console => prompt(&format!("passphrase for {what}: "))?,
    };
    if line.is_empty() {
        return Err(missing());
    }
    if std::str::from_utf8(&line).is_err() {
        return Err(weak("is not valid UTF-8"));
    }
    Ok(Passphrase(line))
}

/// A new passphrase, given twice (two lines on standard input, or two
/// prompts) and compared here; it must follow the rule of [`check_new`].
pub fn new_passphrase(input: Input) -> Result<Passphrase, Failure> {
    let (first, second) = match input {
        Input::Stdin => {
            let mut stdin = std::io::stdin().lock();
            let first = read_line(&mut stdin)?.ok_or_else(missing)?;
            let second = read_line(&mut stdin)?;
            (first, second)
        }
        Input::Console => {
            let first = prompt("new passphrase for the seal key: ")?;
            let second = prompt("the same passphrase again: ")?;
            (first, Some(second))
        }
    };
    if first.is_empty() {
        return Err(missing());
    }
    check_new(&first)?;
    match second {
        Some(second) if second == first => Ok(Passphrase(first)),
        Some(_) => Err(Failure::new(
            code::PASSPHRASE_MISMATCH,
            "the two passphrases differ: give the same passphrase twice",
        )),
        None => Err(Failure::new(
            code::PASSPHRASE_MISMATCH,
            "a new passphrase is given twice (two lines on standard input), to catch a typing mistake",
        )),
    }
}

/// The rule for a new passphrase: valid UTF-8, at least [`MIN_CHARS`]
/// characters, no control characters, no whitespace at either end.
pub fn check_new(bytes: &[u8]) -> Result<(), Failure> {
    let text = std::str::from_utf8(bytes).map_err(|_| weak("is not valid UTF-8"))?;
    if text.chars().count() < MIN_CHARS {
        return Err(weak("is too short"));
    }
    if text.chars().any(char::is_control) {
        return Err(weak("holds a control character"));
    }
    if text.starts_with(char::is_whitespace) || text.ends_with(char::is_whitespace) {
        return Err(weak("starts or ends with a space"));
    }
    Ok(())
}

/// One line of `reader` into a wiped buffer that never grows (so no copy is
/// left behind by a reallocation): the line end (`\n` or `\r\n`) and a UTF-8
/// byte order mark at the start are dropped. `None` at the end of input.
pub fn read_line(reader: &mut impl BufRead) -> Result<Option<Zeroizing<Vec<u8>>>, Failure> {
    let mut line = Zeroizing::new(Vec::with_capacity(MAX_BYTES + 8));
    let mut seen_any = false;
    loop {
        let buffer = reader.fill_buf().map_err(|err| {
            Failure::new(
                code::PASSPHRASE_MISSING,
                format!("cannot read the passphrase from standard input: {err}"),
            )
        })?;
        if buffer.is_empty() {
            break;
        }
        seen_any = true;
        let (chunk, used, done) = match buffer.iter().position(|&b| b == b'\n') {
            Some(at) => (&buffer[..at], at + 1, true),
            None => (buffer, buffer.len(), false),
        };
        if line.len() + chunk.len() > MAX_BYTES + 4 {
            reader.consume(used);
            return Err(weak(&format!("is longer than {MAX_BYTES} bytes")));
        }
        line.extend_from_slice(chunk);
        reader.consume(used);
        if done {
            break;
        }
    }
    if !seen_any {
        return Ok(None);
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    if line.starts_with(b"\xEF\xBB\xBF") {
        line.drain(..3);
    }
    if line.len() > MAX_BYTES {
        return Err(weak(&format!("is longer than {MAX_BYTES} bytes")));
    }
    Ok(Some(line))
}

/// Asks on the console without echo (the prompt goes to the console, never
/// to standard output, so `--json` output stays one object).
fn prompt(text: &str) -> Result<Zeroizing<Vec<u8>>, Failure> {
    let answer = rpassword::prompt_password(text).map_err(|err| {
        Failure::new(
            code::PASSPHRASE_MISSING,
            format!("cannot ask for the passphrase on the console: {err}"),
        )
    })?;
    let bytes = Zeroizing::new(answer.into_bytes());
    if bytes.len() > MAX_BYTES {
        return Err(weak(&format!("is longer than {MAX_BYTES} bytes")));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(input: &[u8]) -> Vec<Option<Vec<u8>>> {
        let mut reader = input;
        (0..3)
            .map(|_| read_line(&mut reader).unwrap().map(|l| l.to_vec()))
            .collect()
    }

    #[test]
    fn lines_drop_their_ends_and_a_byte_order_mark() {
        assert_eq!(
            lines(b"\xEF\xBB\xBFfirst line\r\nsecond\nthird"),
            vec![
                Some(b"first line".to_vec()),
                Some(b"second".to_vec()),
                Some(b"third".to_vec())
            ]
        );
        assert_eq!(lines(b""), vec![None, None, None]);
        assert_eq!(lines(b"\n"), vec![Some(Vec::new()), None, None]);
        let long = vec![b'a'; MAX_BYTES + 1];
        let mut reader = &long[..];
        assert_eq!(read_line(&mut reader).unwrap_err().code, "PASSPHRASE_WEAK");
        let exact = vec![b'a'; MAX_BYTES];
        let mut reader = &exact[..];
        assert_eq!(read_line(&mut reader).unwrap().unwrap().len(), MAX_BYTES);
    }

    #[test]
    fn the_rule_for_a_new_passphrase() {
        for good in [
            "correct horse battery staple",
            "sixteen-chars-ok",
            "대표의 봉인 열쇠 암호문구 열여섯 글자",
        ] {
            check_new(good.as_bytes()).unwrap();
        }
        for bad in [
            &b"fifteen-chars-x"[..],
            b" leading space in it",
            b"trailing space in it ",
            b"a tab\tin the middle of it",
            b"\xFF\xFE not utf-8 at all here",
        ] {
            assert_eq!(
                check_new(bad).unwrap_err().code,
                "PASSPHRASE_WEAK",
                "{bad:?}"
            );
        }
        check_new("가".repeat(16).as_bytes()).unwrap();
        assert!(check_new("가".repeat(15).as_bytes()).is_err());
    }

    #[test]
    fn debug_never_shows_the_passphrase() {
        let pass = Passphrase::from_bytes(b"sentinel-passphrase-46hz");
        assert!(!format!("{pass:?}").contains("sentinel"));
    }
}
