//! The command line: usage text and argument parsing.

use std::path::PathBuf;

use hz_seal::OriginKind;

pub const JSON_FLAG: &str = "--json";
pub const PASSPHRASE_STDIN_FLAG: &str = "--passphrase-stdin";

pub const USAGE: &str = "\
usage:
  making and keeping the key (on the offline key PC):
  hz-unseal generate --out <dir> --user-id <text> [--passphrase-stdin]
                     make the pure post-quantum v4 seal key (FIPS 205 SLH-DSA-SHAKE-256s
                     root + FIPS 203 ML-KEM-1024 encryption key, no expiry), protected by
                     a new passphrase (Argon2id + AES-256-GCM) given twice, and write into
                     the empty or new <dir>:
                       secret.asc          the secret key (passphrase-protected)
                       secret-openssl.pem  standard encrypted PKCS#8 PEM of ML-KEM-1024
                                           (same passphrase), for OpenSSL 3.5+ recovery
                       public.asc          what goes to the server (HZ_SEAL_PUBLIC_KEYS)
                       revocation.asc      the SLH-DSA revocation certificate (disarmed)
                       fingerprint.txt     the text of the fingerprint card
                     then checks the new key end to end
  hz-unseal key-info <secret.asc>
                     describe a secret key file without its passphrase, and
                     refuse a damaged, unprotected or wrongly protected one
  hz-unseal export-public <secret.asc> --out <file>
                     write the key's public half again (never overwriting)
  hz-unseal backup <secret.asc> --out <dir> [--passphrase-stdin]
                     copy secret.asc and the files beside it into the empty or
                     new <dir> (a second drive), compare them, write a missing
                     secret-openssl.pem anew, then run practice on the copy
  hz-unseal practice <secret.asc> [--passphrase-stdin]
                     restore drill on any copy: seal samples to the key, open and
                     verify them in memory, check secret-openssl.pem beside it;
                     writes nothing

  opening (on the key PC):
  hz-unseal open <sealed.asc> --secret <secret.asc> --signer <signer.asc>
                 --expect <letter|reply|comment|copy|raw:letter|raw:reply|raw:comment>:<id>
                 [--binding <binding.json>] [--body <text file>] [--out <opened.json>]
                 [--passphrase-stdin]
                     open one sealed value in memory, check the server ML-DSA-87
                     signature, the target named in the request (--expect), the
                     binding and the text; --out writes the verified record
  hz-unseal bundle-info <bundle.json> --signer <signer.asc>
                     check a bundle's signed manifest and list its items and the
                     keys each one is sealed to
  hz-unseal open --bundle <bundle.json> --signer <signer.asc> --secret <secret.asc>
                 --out <dir> [--lang <locale>] [--passphrase-stdin]
                     open every item in memory (one unlock) and check it against
                     the signed manifest; only when every item matches, write the
                     verified records, the provision document, the draft of the
                     Art. 18(5) request and the receipt into --out (never
                     overwriting). --lang is ko_KR (default), en_US or zh_CN

  checks without the secret key:
  hz-unseal key-check <public.asc> [<second.asc>]
                     check one or two public key files the way hz-server will
  hz-unseal signer-check <signer.asc>
                     check the server's ML-DSA-87 signing public key and print its
                     fingerprint (compare it with the paper)
  hz-unseal selftest seal, open and verify a sample of each format (46hz-origin-v4,
                     46hz-copy-v4, 46hz-text-v3, 46hz-raw-v1) and a bundle in memory with a
                     throwaway protected key, and make and reopen secret-openssl.pem

  the OpenSSL 3.5+ emergency fallback (OpenSSL decapsulates, hz-unseal checks):
  hz-unseal check <inner.json> <binding.json> --signer <signer.asc>
                  --expect <letter|reply|comment|copy|raw:letter|raw:reply|raw:comment>:<id>
                  [--body <file>] [--out <file>]
  hz-unseal bundle-unpack <bundle.json> --signer <signer.asc> --out <dir>
  hz-unseal check --bundle <bundle.json> --signer <signer.asc> --opened <dir> --out <dir>
                  [--lang <locale>]
  hz-unseal --help | --version

--json (with any command): print one JSON object (hz-unseal-v3) instead of
text, with a stable error code when it fails; the exit code is the same.

The passphrase is read from standard input with --passphrase-stdin (one line;
generate reads it twice, on two lines) or asked for without echo on the
console, never from an argument, a file or the environment. The secret key is
read only from the path given. Opened values go only into --out files, never to
the screen or the JSON.

Only pure post-quantum v4 formats are read (46hz-origin-v4, 46hz-copy-v4/v3,
46hz-text-v3, 46hz-raw-v1, 46hz-bundle-v2/v1); earlier formats and classical or
hybrid OpenPGP seals are refused.";

/// What `--expect` names: an origin record of a letter, reply or comment,
/// a sealed copy of a letter, or a submission-time sealed raw text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpectKind {
    Origin(OriginKind),
    Copy,
    Raw(OriginKind),
}

#[derive(Debug, PartialEq, Eq)]
pub struct CheckArgs {
    pub inner: PathBuf,
    pub binding: PathBuf,
    pub signer: PathBuf,
    pub expect: (ExpectKind, String),
    pub body: Option<PathBuf>,
    pub out: Option<PathBuf>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct BundleCheckArgs {
    pub bundle: PathBuf,
    pub signer: PathBuf,
    pub opened: PathBuf,
    pub out: PathBuf,
    pub lang: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct OpenArgs {
    pub sealed: PathBuf,
    pub secret: PathBuf,
    pub signer: PathBuf,
    pub expect: (ExpectKind, String),
    pub binding: Option<PathBuf>,
    pub body: Option<PathBuf>,
    pub out: Option<PathBuf>,
    pub passphrase_stdin: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct OpenBundleArgs {
    pub bundle: PathBuf,
    pub signer: PathBuf,
    pub secret: PathBuf,
    pub out: PathBuf,
    pub lang: Option<String>,
    pub passphrase_stdin: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Generate {
        out: PathBuf,
        user_id: String,
        passphrase_stdin: bool,
    },
    KeyInfo(PathBuf),
    KeyCheck(Vec<PathBuf>),
    ExportPublic {
        secret: PathBuf,
        out: PathBuf,
    },
    Backup {
        secret: PathBuf,
        out: PathBuf,
        passphrase_stdin: bool,
    },
    Practice {
        secret: PathBuf,
        passphrase_stdin: bool,
    },
    Open(OpenArgs),
    BundleInfo {
        bundle: PathBuf,
        signer: PathBuf,
    },
    OpenBundle(OpenBundleArgs),
    SignerCheck(PathBuf),
    Check(CheckArgs),
    BundleUnpack {
        bundle: PathBuf,
        signer: PathBuf,
        out: PathBuf,
    },
    CheckBundle(BundleCheckArgs),
    SelfTest,
    Help,
    Version,
}

impl Command {
    /// The `command` of `--json` output.
    pub fn name(&self) -> &'static str {
        match self {
            Command::Generate { .. } => "generate",
            Command::KeyInfo(_) => "key-info",
            Command::KeyCheck(_) => "key-check",
            Command::ExportPublic { .. } => "export-public",
            Command::Backup { .. } => "backup",
            Command::Practice { .. } => "practice",
            Command::Open(_) => "open",
            Command::BundleInfo { .. } => "bundle-info",
            Command::OpenBundle(_) => "open-bundle",
            Command::SignerCheck(_) => "signer-check",
            Command::Check(_) => "check",
            Command::BundleUnpack { .. } => "bundle-unpack",
            Command::CheckBundle(_) => "check-bundle",
            Command::SelfTest => "selftest",
            Command::Help => "help",
            Command::Version => "version",
        }
    }
}

pub fn parse_expect(value: &str) -> Result<(ExpectKind, String), String> {
    if let Some(rest) = value.strip_prefix("raw:") {
        let (kind, id) = rest.split_once(':').ok_or(
            "--expect takes <letter|reply|comment|copy|raw:letter|raw:reply|raw:comment>:<id>, the target named in the request",
        )?;
        let Some(origin_kind) = OriginKind::parse(kind) else {
            return Err(format!(
                "--expect: unknown raw kind `{kind}` (raw:letter, raw:reply or raw:comment)"
            ));
        };
        if id.is_empty() {
            return Err("--expect needs the id after the colon".to_owned());
        }
        return Ok((ExpectKind::Raw(origin_kind), id.to_owned()));
    }
    let (kind, id) = value.split_once(':').ok_or(
        "--expect takes <letter|reply|comment|copy|raw:letter|raw:reply|raw:comment>:<id>, the target named in the request",
    )?;
    let kind = if kind == "copy" {
        ExpectKind::Copy
    } else if let Some(origin_kind) = OriginKind::parse(kind) {
        ExpectKind::Origin(origin_kind)
    } else {
        return Err(format!(
            "--expect: unknown kind `{kind}` (letter, reply, comment, copy or raw:<kind>)"
        ));
    };
    if id.is_empty() {
        return Err("--expect needs the id after the colon".to_owned());
    }
    Ok((kind, id.to_owned()))
}

/// The longest user id `generate` takes, in bytes.
pub const MAX_USER_ID_BYTES: usize = 256;

/// A user id for a new key: what the representative typed, trimmed, not
/// empty, without control characters.
pub fn parse_user_id(value: &str) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() {
        return Err("--user-id needs a name for the key".to_owned());
    }
    if value.chars().any(char::is_control) {
        return Err("--user-id must not hold control characters".to_owned());
    }
    if value.len() > MAX_USER_ID_BYTES {
        return Err(format!(
            "--user-id is longer than {MAX_USER_ID_BYTES} bytes"
        ));
    }
    Ok(value.to_owned())
}

const VALUE_OPTIONS: &[&str] = &[
    "--out",
    "--signer",
    "--expect",
    "--body",
    "--bundle",
    "--opened",
    "--lang",
    "--secret",
    "--binding",
    "--user-id",
];

pub fn parse_args(args: &[String]) -> Result<Command, String> {
    let mut options: Vec<(&'static str, String)> = Vec::new();
    let mut passphrase_stdin = false;
    let mut positional = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value.to_owned())),
            _ => (arg.as_str(), None),
        };
        if let Some(&option) = VALUE_OPTIONS.iter().find(|&&option| option == name) {
            let value = match inline {
                Some(v) => v,
                None => iter
                    .next()
                    .cloned()
                    .ok_or(format!("{name} needs a value"))?,
            };
            if value.is_empty() {
                return Err(format!("{name} needs a value"));
            }
            if options.iter().any(|(n, _)| *n == option) {
                return Err(format!("{name} is given more than once"));
            }
            options.push((option, value));
            continue;
        }
        match name {
            "-h" | "--help" | "help" => return Ok(Command::Help),
            "-V" | "--version" => return Ok(Command::Version),
            PASSPHRASE_STDIN_FLAG if inline.is_none() => {
                if passphrase_stdin {
                    return Err(format!("{PASSPHRASE_STDIN_FLAG} is given more than once"));
                }
                passphrase_stdin = true;
            }
            other if other.starts_with('-') => return Err(format!("unknown option `{other}`")),
            other => positional.push(other.to_owned()),
        }
    }
    let has_bundle = options.iter().any(|(name, _)| *name == "--bundle");
    let mut take = |name: &str| {
        options
            .iter()
            .position(|(n, _)| *n == name)
            .map(|i| options.remove(i).1)
    };
    let Some((command, rest)) = positional.split_first() else {
        return Err("a command is needed".to_owned());
    };
    let paths = |n: std::ops::RangeInclusive<usize>, what: &str| {
        if n.contains(&rest.len()) {
            Ok(rest.iter().map(PathBuf::from).collect::<Vec<_>>())
        } else {
            Err(format!("{command} needs {what}"))
        }
    };
    let one =
        |what: &str| paths(1..=1, what).map(|files| files.into_iter().next().unwrap_or_default());
    // Whether this command reads a passphrase (and so takes the flag).
    let mut uses_passphrase = false;
    let parsed = match command.as_str() {
        "generate" => {
            paths(0..=0, "no file besides --out <dir>")?;
            uses_passphrase = true;
            Command::Generate {
                out: take("--out")
                    .map(PathBuf::from)
                    .ok_or("generate needs --out <dir> (an empty or new folder)")?,
                user_id: parse_user_id(
                    &take("--user-id").ok_or("generate needs --user-id <text> (the key's name)")?,
                )?,
                passphrase_stdin,
            }
        }
        "key-info" => Command::KeyInfo(one("the secret key file (secret.asc)")?),
        "key-check" => Command::KeyCheck(paths(1..=2, "one or two public key files")?),
        "export-public" => Command::ExportPublic {
            secret: one("the secret key file (secret.asc)")?,
            out: take("--out")
                .map(PathBuf::from)
                .ok_or("export-public needs --out <file>")?,
        },
        "backup" => {
            uses_passphrase = true;
            Command::Backup {
                secret: one("the secret key file (secret.asc)")?,
                out: take("--out").map(PathBuf::from).ok_or(
                    "backup needs --out <dir> (an empty or new folder on the other drive)",
                )?,
                passphrase_stdin,
            }
        }
        "practice" => {
            uses_passphrase = true;
            Command::Practice {
                secret: one("the secret key file (secret.asc)")?,
                passphrase_stdin,
            }
        }
        "open" if has_bundle => {
            paths(0..=0, "no file besides --bundle <bundle.json>")?;
            uses_passphrase = true;
            Command::OpenBundle(OpenBundleArgs {
                bundle: take("--bundle").map(PathBuf::from).unwrap_or_default(),
                signer: take("--signer")
                    .map(PathBuf::from)
                    .ok_or("open --bundle needs --signer <file> (the server signing public key)")?,
                secret: take("--secret")
                    .map(PathBuf::from)
                    .ok_or("open --bundle needs --secret <secret.asc>")?,
                out: take("--out")
                    .map(PathBuf::from)
                    .ok_or("open --bundle needs --out <dir> (where the documents are written)")?,
                lang: take("--lang"),
                passphrase_stdin,
            })
        }
        "open" => {
            uses_passphrase = true;
            Command::Open(OpenArgs {
                sealed: one("the sealed value (<sealed.asc>)")?,
                secret: take("--secret")
                    .map(PathBuf::from)
                    .ok_or("open needs --secret <secret.asc>")?,
                signer: take("--signer")
                    .map(PathBuf::from)
                    .ok_or("open needs --signer <file> (the server signing public key)")?,
                expect: parse_expect(&take("--expect").ok_or(
                    "open needs --expect <letter|reply|comment|copy>:<id> (the target named in the request)",
                )?)?,
                binding: take("--binding").map(PathBuf::from),
                body: take("--body").map(PathBuf::from),
                out: take("--out").map(PathBuf::from),
                passphrase_stdin,
            })
        }
        "bundle-info" => Command::BundleInfo {
            bundle: one("<bundle.json>")?,
            signer: take("--signer")
                .map(PathBuf::from)
                .ok_or("bundle-info needs --signer <file> (the server signing public key)")?,
        },
        "signer-check" => Command::SignerCheck(one("the server signing public key file")?),
        "check" if has_bundle => {
            paths(0..=0, "no file besides --bundle <bundle.json>")?;
            Command::CheckBundle(BundleCheckArgs {
                bundle: take("--bundle").map(PathBuf::from).unwrap_or_default(),
                signer: take("--signer")
                    .map(PathBuf::from)
                    .ok_or("check needs --signer <file> (the server signing public key)")?,
                opened: take("--opened").map(PathBuf::from).ok_or(
                    "check --bundle needs --opened <dir> (where the decrypted *.inner.json items live)",
                )?,
                out: take("--out")
                    .map(PathBuf::from)
                    .ok_or("check --bundle needs --out <dir> (where the documents are written)")?,
                lang: take("--lang"),
            })
        }
        "bundle-unpack" => Command::BundleUnpack {
            bundle: one("<bundle.json>")?,
            signer: take("--signer")
                .map(PathBuf::from)
                .ok_or("bundle-unpack needs --signer <file> (the server signing public key)")?,
            out: take("--out")
                .map(PathBuf::from)
                .ok_or("bundle-unpack needs --out <dir>")?,
        },
        "check" => {
            let mut files = paths(2..=2, "<inner.json> <binding.json>")?.into_iter();
            Command::Check(CheckArgs {
                inner: files.next().unwrap_or_default(),
                binding: files.next().unwrap_or_default(),
                signer: take("--signer")
                    .map(PathBuf::from)
                    .ok_or("check needs --signer <file> (the server signing public key)")?,
                expect: parse_expect(&take("--expect").ok_or(
                    "check needs --expect <letter|reply|comment|copy>:<id> (the target named in the request)",
                )?)?,
                body: take("--body").map(PathBuf::from),
                out: take("--out").map(PathBuf::from),
            })
        }
        "selftest" if rest.is_empty() => Command::SelfTest,
        "selftest" => return Err("selftest takes no arguments".to_owned()),
        other => return Err(format!("unknown command `{other}`")),
    };
    if let Some((name, _)) = options.first() {
        return Err(format!("{name} does not apply to `{command}`"));
    }
    if passphrase_stdin && !uses_passphrase {
        return Err(format!(
            "{PASSPHRASE_STDIN_FLAG} does not apply to `{command}` (it asks for no passphrase)"
        ));
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Command, String> {
        parse_args(&args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>())
    }

    #[test]
    fn checks_without_the_secret_key() {
        assert_eq!(
            parse(&["key-check", "a.asc"]).unwrap(),
            Command::KeyCheck(vec![PathBuf::from("a.asc")])
        );
        assert!(parse(&["key-check"]).is_err());
        assert!(parse(&["key-check", "a", "b", "c"]).is_err());
        assert!(parse(&["key-check", "a.asc", "--out", "d"]).is_err());
        assert_eq!(
            parse(&["key-check", "a=b.asc"]).unwrap(),
            Command::KeyCheck(vec![PathBuf::from("a=b.asc")])
        );
        assert!(parse(&["key-check", "--bogus"]).is_err());
        assert!(parse(&["selftest", "--bogus"]).is_err());
        assert_eq!(parse(&["selftest"]).unwrap(), Command::SelfTest);
        assert!(parse(&["selftest", "x"]).is_err());
        assert_eq!(parse(&["--help"]).unwrap(), Command::Help);
        assert_eq!(parse(&["-V"]).unwrap(), Command::Version);
        assert!(parse(&[]).is_err());
        assert!(parse(&["no-such-command", "x"]).is_err());
        assert!(
            parse(&["sample", "--out", "d", "a.asc"]).is_err(),
            "sample is gone"
        );
        assert!(parse(&["--verbose"]).is_err());
        assert_eq!(
            parse(&["signer-check", "s.asc"]).unwrap(),
            Command::SignerCheck(PathBuf::from("s.asc"))
        );
        assert!(parse(&["signer-check"]).is_err());
        assert!(parse(&["signer-check", "a.asc", "b.asc"]).is_err());
        assert!(parse(&["signer-check", "a.asc", "--out", "d"]).is_err());
        assert_eq!(
            parse(&["bundle-info", "b.json", "--signer", "s.asc"]).unwrap(),
            Command::BundleInfo {
                bundle: PathBuf::from("b.json"),
                signer: PathBuf::from("s.asc")
            }
        );
        assert!(parse(&["bundle-info", "b.json"]).is_err());
    }

    #[test]
    fn the_passphrase_flag_goes_only_where_a_passphrase_is_read() {
        assert_eq!(
            parse(&[
                "generate",
                "--out",
                "k",
                "--user-id",
                "  46Hz seal key  ",
                "--passphrase-stdin"
            ])
            .unwrap(),
            Command::Generate {
                out: PathBuf::from("k"),
                user_id: "46Hz seal key".to_owned(),
                passphrase_stdin: true
            }
        );
        assert_eq!(
            parse(&["generate", "--out=k", "--user-id=a=b"]).unwrap(),
            Command::Generate {
                out: PathBuf::from("k"),
                user_id: "a=b".to_owned(),
                passphrase_stdin: false
            }
        );
        for bad in [
            &["generate", "--out", "k"][..],
            &["generate", "--user-id", "x"][..],
            &["generate", "--out", "k", "--user-id", "   "][..],
            &["generate", "--out", "k", "--user-id", "a\tb"][..],
            &["generate", "x", "--out", "k", "--user-id", "u"][..],
            &[
                "generate",
                "--out",
                "k",
                "--user-id",
                "u",
                "--passphrase-stdin",
                "--passphrase-stdin",
            ][..],
            &[
                "generate",
                "--out",
                "k",
                "--user-id",
                "u",
                "--passphrase-stdin=yes",
            ][..],
            &["key-info", "s.asc", "--passphrase-stdin"][..],
            &["key-check", "p.asc", "--passphrase-stdin"][..],
            &["selftest", "--passphrase-stdin"][..],
            &["export-public", "s.asc"][..],
            &["backup", "s.asc"][..],
            &["practice"][..],
            &["practice", "a", "b"][..],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
        assert_eq!(
            parse(&["key-info", "s.asc"]).unwrap(),
            Command::KeyInfo(PathBuf::from("s.asc"))
        );
        assert_eq!(
            parse(&["export-public", "s.asc", "--out", "p.asc"]).unwrap(),
            Command::ExportPublic {
                secret: PathBuf::from("s.asc"),
                out: PathBuf::from("p.asc")
            }
        );
        assert_eq!(
            parse(&["backup", "s.asc", "--out", "b", "--passphrase-stdin"]).unwrap(),
            Command::Backup {
                secret: PathBuf::from("s.asc"),
                out: PathBuf::from("b"),
                passphrase_stdin: true
            }
        );
        assert_eq!(
            parse(&["practice", "s.asc"]).unwrap(),
            Command::Practice {
                secret: PathBuf::from("s.asc"),
                passphrase_stdin: false
            }
        );
        assert_eq!(
            parse_user_id(&"x".repeat(257)).unwrap_err(),
            "--user-id is longer than 256 bytes"
        );
    }

    #[test]
    fn open_one_value_or_a_bundle() {
        assert_eq!(
            parse(&[
                "open",
                "v.asc",
                "--secret",
                "s.asc",
                "--signer",
                "k.asc",
                "--expect",
                "copy:l1",
                "--binding",
                "b.json",
                "--out",
                "o.json",
                "--passphrase-stdin"
            ])
            .unwrap(),
            Command::Open(OpenArgs {
                sealed: PathBuf::from("v.asc"),
                secret: PathBuf::from("s.asc"),
                signer: PathBuf::from("k.asc"),
                expect: (ExpectKind::Copy, "l1".to_owned()),
                binding: Some(PathBuf::from("b.json")),
                body: None,
                out: Some(PathBuf::from("o.json")),
                passphrase_stdin: true,
            })
        );
        assert_eq!(
            parse(&[
                "open", "--bundle", "b.json", "--signer", "k.asc", "--secret", "s.asc", "--out",
                "d", "--lang", "en_US",
            ])
            .unwrap(),
            Command::OpenBundle(OpenBundleArgs {
                bundle: PathBuf::from("b.json"),
                signer: PathBuf::from("k.asc"),
                secret: PathBuf::from("s.asc"),
                out: PathBuf::from("d"),
                lang: Some("en_US".to_owned()),
                passphrase_stdin: false,
            })
        );
        for bad in [
            &["open", "v.asc", "--signer", "k.asc", "--expect", "letter:a"][..],
            &["open", "v.asc", "--secret", "s.asc", "--expect", "letter:a"][..],
            &["open", "v.asc", "--secret", "s.asc", "--signer", "k.asc"][..],
            &[
                "open", "--secret", "s.asc", "--signer", "k.asc", "--expect", "letter:a",
            ][..],
            &[
                "open", "--bundle", "b.json", "--signer", "k.asc", "--out", "d",
            ][..],
            &[
                "open", "--bundle", "b.json", "--secret", "s.asc", "--out", "d",
            ][..],
            &[
                "open", "--bundle", "b.json", "--signer", "k.asc", "--secret", "s.asc",
            ][..],
            &[
                "open", "x.asc", "--bundle", "b.json", "--signer", "k", "--secret", "s", "--out",
                "d",
            ][..],
            &[
                "open", "--bundle", "b.json", "--signer", "k", "--secret", "s", "--out", "d",
                "--expect", "letter:a",
            ][..],
            &[
                "open", "--bundle", "b.json", "--signer", "k", "--secret", "s", "--out", "d",
                "--opened", "o",
            ][..],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_gnupg_fallback_commands() {
        let check = Command::Check(CheckArgs {
            inner: PathBuf::from("i.pgp"),
            binding: PathBuf::from("b.json"),
            signer: PathBuf::from("k.asc"),
            expect: (ExpectKind::Origin(OriginKind::Letter), "abc".to_owned()),
            body: None,
            out: None,
        });
        assert_eq!(
            parse(&[
                "check",
                "i.pgp",
                "b.json",
                "--signer",
                "k.asc",
                "--expect",
                "letter:abc"
            ])
            .unwrap(),
            check
        );
        assert_eq!(
            parse(&[
                "check",
                "--expect=letter:abc",
                "i.pgp",
                "--signer=k.asc",
                "b.json"
            ])
            .unwrap(),
            check
        );
        let full = parse(&[
            "check", "i.pgp", "b.json", "--signer", "k.asc", "--expect", "reply:r1", "--body",
            "t.txt", "--out", "o.json",
        ])
        .unwrap();
        let Command::Check(full) = full else { panic!() };
        assert_eq!(
            full.expect,
            (ExpectKind::Origin(OriginKind::Reply), "r1".to_owned())
        );
        assert_eq!(full.body, Some(PathBuf::from("t.txt")));
        assert_eq!(full.out, Some(PathBuf::from("o.json")));
        assert_eq!(
            parse_expect("comment:c1"),
            Ok((ExpectKind::Origin(OriginKind::Comment), "c1".to_owned()))
        );
        assert_eq!(
            parse_expect("copy:l1"),
            Ok((ExpectKind::Copy, "l1".to_owned()))
        );
        assert!(parse_expect("Comment:c1").is_err(), "kinds are lowercase");
        for bad in [
            &["check", "i.pgp", "b.json", "--signer", "k.asc"][..],
            &["check", "i.pgp", "b.json", "--expect", "letter:abc"][..],
            &[
                "check", "i.pgp", "b.json", "--signer", "k.asc", "--expect", "post:abc",
            ][..],
            &[
                "check", "i.pgp", "b.json", "--signer", "k.asc", "--expect", "letter:",
            ][..],
            &[
                "check", "i.pgp", "b.json", "--signer", "k.asc", "--expect", "abc",
            ][..],
            &[
                "check",
                "i.pgp",
                "--signer",
                "k.asc",
                "--expect",
                "letter:abc",
            ][..],
            &[
                "check", "i.pgp", "b.json", "--signer", "k", "--signer", "k2", "--expect",
                "letter:a",
            ][..],
            &[
                "check",
                "i.pgp",
                "b.json",
                "--signer=",
                "--expect",
                "letter:a",
            ][..],
            &[
                "check",
                "i.pgp",
                "b.json",
                "--signer",
                "k",
                "--expect",
                "letter:a",
                "--passphrase-stdin",
            ][..],
            &["key-check", "a.asc", "--signer", "k.asc"][..],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
        assert_eq!(
            parse(&["bundle-unpack", "b.json", "--signer", "k.asc", "--out", "d"]).unwrap(),
            Command::BundleUnpack {
                bundle: PathBuf::from("b.json"),
                signer: PathBuf::from("k.asc"),
                out: PathBuf::from("d"),
            }
        );
        assert!(parse(&["bundle-unpack", "b.json", "--signer", "k.asc"]).is_err());
        assert!(parse(&["bundle-unpack", "b.json", "--out", "d"]).is_err());
        assert!(parse(&["bundle-unpack", "--signer", "k.asc", "--out", "d"]).is_err());
        assert_eq!(
            parse(&[
                "check", "--bundle", "b.json", "--signer", "k.asc", "--opened", "o", "--out=d",
                "--lang", "en_US",
            ])
            .unwrap(),
            Command::CheckBundle(BundleCheckArgs {
                bundle: PathBuf::from("b.json"),
                signer: PathBuf::from("k.asc"),
                opened: PathBuf::from("o"),
                out: PathBuf::from("d"),
                lang: Some("en_US".to_owned()),
            })
        );
        for bad in [
            &[
                "check", "--bundle", "b.json", "--signer", "k.asc", "--opened", "o",
            ][..],
            &[
                "check", "--bundle", "b.json", "--signer", "k.asc", "--out", "d",
            ][..],
            &["check", "--bundle", "b.json", "--opened", "o", "--out", "d"][..],
            &[
                "check",
                "extra.pgp",
                "--bundle",
                "b.json",
                "--signer",
                "k.asc",
                "--opened",
                "o",
                "--out",
                "d",
            ][..],
            &[
                "check", "--bundle", "b.json", "--signer", "k.asc", "--opened", "o", "--out", "d",
                "--expect", "letter:a",
            ][..],
            &["key-check", "a.asc", "--bundle", "b.json"][..],
            &[
                "check", "i.pgp", "b.json", "--signer", "k.asc", "--expect", "letter:a", "--lang",
                "ko_KR",
            ][..],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }
}
