//! `hz-server staff …`: staff accounts from the server console.
//!
//! ```text
//! hz-server staff add <loginId> --role admin|moderator [--name <display name>] [--env-file <path>]
//! hz-server staff list [--env-file <path>]
//! hz-server staff disable <loginId> [--env-file <path>]
//! hz-server staff enable <loginId> [--env-file <path>]
//! hz-server staff reset <loginId> [--env-file <path>]
//! hz-server staff representative <loginId> [--clear] [--env-file <path>]
//! ```
//!
//! Every command takes `--json` and then prints one JSON document instead
//! of text (for the server manager app): the account(s) as
//! [`StaffAccountJson`], and for `add` / `reset` the three words in `words`,
//! once, in that document only.
//!
//! This is how the first ADMIN account is made (and how a console whose
//! admins lost their words or their phone is recovered). Staff sign in with
//! three generated words (no login id) and the code of their authenticator
//! app, which the console asks them to register at their first sign-in, and
//! with the code alone from then on: `add` and `reset` generate three words
//! and print
//! them once, on stdout, with when unused words stop working
//! (`staffEnrollmentDays`, read from the server's settings). Once the holder
//! signs in at `/admin` with them, they stay active until the holder rotates
//! them on `/admin/account` or an administrator resets the account; `reset`
//! replaces the words, takes the authenticator app away (the next sign-in
//! registers one) and ends every active session. The database keeps only
//! the words' digest, keyed with `HZ_SESSION_SECRET` (so the command needs the
//! server's secret: without one it refuses instead of printing words the server
//! could not recognize). Nothing else ever prints words, and nothing is asked
//! for here. Events are written with no actor (the server console).
//!
//! `representative` marks one ADMIN account as the representative's: the only
//! account that may receive requests from authorities (preservation requests,
//! provisions, the disclosure register). The mark exists nowhere in the staff
//! console: only this command sets it, moves it (at most one account carries
//! it) or, with `--clear`, takes it away. It needs no secret and issues no
//! words.
//!
//! The database is the server's: with `--env-file` (the Windows service's
//! environment file, read like `service install` does) the command works
//! from that file's folder, so relative paths mean what they mean to the
//! service; otherwise the process environment and working directory are
//! used. A missing embedded database is never created: the command refuses
//! instead, because a fresh empty database would silently take the account.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, Utc};
use hz_core::staff::{normalize_display_name, normalize_login_id};
use hz_core::{EditableSystemSettings, StaffAccountStatus, StaffRole};
use hz_storage::{
    DynStorage, NewStaffAccount, StaffAccount, StaffAccountUpdate, StorageConfig, StorageEngine,
    StorageError,
};
use serde::Serialize;

use crate::api::rfc3339;
use crate::config::ServerConfig;
use crate::secrets::SettingsCipher;
use crate::service::{service_environment, service_home};
use crate::settings_store::{SettingsPaths, SettingsStore};
use crate::staff::{IssueError, StaffCrypto, enrollment_expiry, issue_passphrase};

pub const USAGE: &str = "hz-server staff add <loginId> --role admin|moderator [--name <display name>] [--env-file <path>] [--json]
       hz-server staff list | disable <loginId> | enable <loginId> | reset <loginId>   [--env-file <path>] [--json]
       hz-server staff representative <loginId> [--clear] [--env-file <path>] [--json]   mark (or unmark) the one ADMIN account that may receive requests from authorities";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StaffCommand {
    Add {
        login_id: String,
        role: StaffRole,
        name: Option<String>,
    },
    List,
    Disable {
        login_id: String,
    },
    Enable {
        login_id: String,
    },
    Reset {
        login_id: String,
    },
    /// Marks the account as the representative's, or with `clear` takes the
    /// mark away.
    Representative {
        login_id: String,
        clear: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaffArgs {
    pub command: StaffCommand,
    pub env_file: Option<PathBuf>,
    /// One JSON document on stdout instead of text.
    pub json: bool,
}

/// One account as `--json` prints it (never a digest or a secret).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StaffAccountJson {
    pub login_id: String,
    pub display_name: String,
    /// `ADMIN` | `MODERATOR`.
    pub role: String,
    /// `ACTIVE` | `DISABLED`.
    pub status: String,
    /// The representative's account (requests from authorities).
    pub representative: bool,
    /// A development account (`admin` / `moderator` with public words).
    pub dev_seeded: bool,
    /// Whether the account holds a set of sign-in words (active or waiting for
    /// first sign-in).
    pub has_words: bool,
    /// The account holds newly issued words that have not been signed in with
    /// yet (they expire at `enrollment_expires_at` unless used first).
    pub enrollment_pending: bool,
    /// When the account's unused sign-in words stop working (RFC 3339); `null`
    /// once the holder has signed in with them or when the account holds none.
    /// The account can sign in while `has_words` is true and this is either
    /// `null` or in the future; otherwise it needs `staff reset`.
    pub enrollment_expires_at: Option<String>,
    /// When the holder registered their authenticator app (RFC 3339); `null`
    /// until their first sign-in, after a reset, and for a development
    /// account.
    pub authenticator_since: Option<String>,
    pub created_at: String,
    pub last_login_at: Option<String>,
}

impl StaffAccountJson {
    pub fn new(account: &StaffAccount) -> Self {
        Self {
            login_id: account.login_id.clone(),
            display_name: account.display_name.clone(),
            role: account.role.as_str().to_owned(),
            status: account.status.as_str().to_owned(),
            representative: account.is_representative,
            dev_seeded: account.dev_seeded,
            has_words: account.has_passphrase(),
            enrollment_pending: account.enrollment_pending(),
            enrollment_expires_at: account
                .has_passphrase()
                .then_some(account.enrollment_expires_at)
                .flatten()
                .map(rfc3339),
            authenticator_since: account
                .authenticator
                .as_ref()
                .map(|app| rfc3339(app.enabled_at)),
            created_at: rfc3339(account.created_at),
            last_login_at: account.last_login_at.map(rfc3339),
        }
    }
}

/// Parses the arguments after `staff`.
pub fn parse_args(args: &[String]) -> Result<StaffArgs, String> {
    let mut positional = Vec::new();
    let mut role = None;
    let mut name = None;
    let mut env_file = None;
    let mut clear = false;
    let mut json = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value.to_owned())),
            _ => (arg.as_str(), None),
        };
        let mut value = |what: &str| -> Result<String, String> {
            match &inline {
                Some(v) => Ok(v.clone()),
                None => iter
                    .next()
                    .cloned()
                    .ok_or_else(|| format!("{flag} needs {what}")),
            }
        };
        match flag {
            "--clear" if inline.is_none() => clear = true,
            "--json" if inline.is_none() => json = true,
            "--role" => {
                let raw = value("admin or moderator")?;
                role = Some(match raw.to_ascii_lowercase().as_str() {
                    "admin" => StaffRole::Admin,
                    "moderator" => StaffRole::Moderator,
                    _ => {
                        return Err(format!("--role must be admin or moderator, not `{raw}`"));
                    }
                });
            }
            "--name" => name = Some(value("a display name")?),
            "--env-file" => env_file = Some(PathBuf::from(value("a path")?)),
            other if other.starts_with('-') => return Err(format!("unknown option `{other}`")),
            _ => positional.push(arg.clone()),
        }
    }
    let mut positional = positional.into_iter();
    let action = positional
        .next()
        .ok_or("staff needs add, list, disable, enable, reset or representative")?;
    let login_id = positional.next();
    if let Some(extra) = positional.next() {
        return Err(format!("unexpected argument `{extra}`"));
    }
    let extras = role.is_some() || name.is_some();
    let needs_id = |login_id: Option<String>| {
        login_id.ok_or_else(|| format!("staff {action} needs a login id"))
    };
    let command = match action.as_str() {
        "add" => StaffCommand::Add {
            login_id: needs_id(login_id)?,
            role: role.ok_or("staff add needs --role admin or moderator")?,
            name,
        },
        "list" if login_id.is_none() => StaffCommand::List,
        "list" => return Err("staff list takes no login id".to_owned()),
        "disable" => StaffCommand::Disable {
            login_id: needs_id(login_id)?,
        },
        "enable" => StaffCommand::Enable {
            login_id: needs_id(login_id)?,
        },
        "reset" => StaffCommand::Reset {
            login_id: needs_id(login_id)?,
        },
        "representative" => StaffCommand::Representative {
            login_id: needs_id(login_id)?,
            clear,
        },
        other => return Err(format!("unknown staff command `{other}`")),
    };
    if !matches!(command, StaffCommand::Add { .. }) && extras {
        return Err("--role and --name belong to staff add".to_owned());
    }
    if !matches!(command, StaffCommand::Representative { .. }) && clear {
        return Err("--clear belongs to staff representative".to_owned());
    }
    Ok(StaffArgs {
        command,
        env_file,
        json,
    })
}

/// The server configuration the command works with: the environment file
/// (plus the service defaults, then the process environment) from its own
/// folder, or the process environment as is.
pub fn load_config(env_file: Option<&Path>) -> Result<ServerConfig, String> {
    load_config_and_vars(env_file).map(|(config, _)| config)
}

/// [`load_config`] together with the variables the environment file set
/// (plus the service defaults; empty without a file). A value the
/// configuration did not keep is looked up there first, then in the process
/// environment: `hz-server transfer` reads `DATABASE_URL` that way while
/// `HZ_DB_ENGINE` is still `embedded`.
pub fn load_config_and_vars(
    env_file: Option<&Path>,
) -> Result<(ServerConfig, Vec<(String, String)>), String> {
    let Some(env_file) = env_file else {
        return ServerConfig::from_env()
            .map(|config| (config, Vec::new()))
            .map_err(|e| e.to_string());
    };
    let env_file = std::path::absolute(env_file)
        .map_err(|e| format!("cannot resolve {}: {e}", env_file.display()))?;
    let entries = hz_platform::env_file::read(&env_file)
        .map_err(|e| format!("{}: {e}", env_file.display()))?;
    let home = service_home(&env_file);
    std::env::set_current_dir(&home)
        .map_err(|e| format!("cannot enter {}: {e}", home.display()))?;
    let vars = service_environment(entries, |key| std::env::var(key).ok());
    let config = ServerConfig::from_lookup(|key| {
        vars.iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
            .or_else(|| std::env::var(key).ok())
    })
    .map_err(|e| format!("{e} (in {})", env_file.display()))?;
    Ok((config, vars))
}

/// Refuses a missing embedded database (it would be created empty).
pub fn ensure_database_exists(config: &ServerConfig) -> Result<(), String> {
    if let StorageConfig::Embedded { path } = &config.storage
        && !path.is_file()
    {
        let shown = std::path::absolute(path).unwrap_or_else(|_| path.clone());
        return Err(format!(
            "no database at {}: run from the server's folder or pass --env-file",
            shown.display()
        ));
    }
    Ok(())
}

fn refusal(error: StorageError, login_id: &str) -> String {
    match error {
        StorageError::NotFound => format!("no staff account `{login_id}`"),
        StorageError::LoginIdTaken => format!("the login id `{login_id}` is taken"),
        StorageError::LastAdmin => {
            format!("refused: `{login_id}` is the last ACTIVE ADMIN (add another admin first)")
        }
        StorageError::Validation { field, code } if field == "status" && code == "needs_reset" => {
            format!(
                "refused: `{login_id}` has no sign-in words that still work (expired, or a development account that a production start emptied); run `hz-server staff reset {login_id}` first, then enable it"
            )
        }
        StorageError::Validation { field, code } if field == "role" && code == "not_admin" => {
            format!(
                "refused: `{login_id}` is not an ADMIN account; only an ADMIN can be the representative's account"
            )
        }
        other => other.to_string(),
    }
}

fn issue_refusal(error: IssueError, login_id: &str) -> String {
    match error {
        IssueError::Storage(error) => refusal(error, login_id),
        IssueError::Hashing => "the sign-in words could not be hashed".to_owned(),
        IssueError::Exhausted => {
            "every generated set of sign-in words was already taken: try again".to_owned()
        }
    }
}

/// The staff key of the server this command works for. Words issued under
/// another key would never sign anyone in, so a missing `HZ_SESSION_SECRET`
/// (a development server then uses a new random key at every start) is
/// refused.
fn staff_crypto(config: &ServerConfig) -> Result<Arc<StaffCrypto>, String> {
    let secret = config.session_secret.as_ref().ok_or(
        "HZ_SESSION_SECRET is not set: sign-in words are stored as a digest keyed with it, so words issued here could not sign anyone in. Set the server's HZ_SESSION_SECRET (or pass its --env-file) and run the command again",
    )?;
    Ok(Arc::new(StaffCrypto::new(
        secret.expose(),
        config.staff_passphrase_iterations,
    )))
}

async fn find(storage: &dyn StorageEngine, raw: &str) -> Result<StaffAccount, String> {
    let login_id = normalize_login_id(raw).ok_or_else(|| format!("`{raw}` is not a login id"))?;
    storage
        .find_staff_account_by_login(&login_id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("no staff account `{login_id}`"))
}

fn words_lines(account: &StaffAccount, words: &str) -> String {
    let until = account
        .enrollment_expires_at
        .map(rfc3339)
        .unwrap_or_else(|| "-".to_owned());
    format!(
        "sign-in words for {} ({}): {words}\nshown only once: hand them to their holder, who opens the staff console (/admin) and types these three words (no login id), then registers an authenticator app (Google Authenticator or any other) on their phone and types the code it shows. Sign in at least once before {until}; once used the words stay active until rotated on /admin/account or reset. Only a digest is kept; if the words or the phone are lost, or the words expire, run `hz-server staff reset {}`",
        account.login_id,
        account.role.as_str(),
        account.login_id
    )
}

/// The live `staffEnrollmentDays` of the server this command works for (its
/// settings file, override file and database row, as a start would read
/// them); the factory value when they cannot be read.
async fn enrollment_days(config: &ServerConfig, storage: &DynStorage) -> u32 {
    let paths = SettingsPaths {
        toml: config.settings_path.clone(),
        override_json: config.settings_override_path.clone(),
    };
    match SettingsStore::load(storage.clone(), paths, SettingsCipher::from_config(config)).await {
        Ok(store) => store.snapshot().staff_enrollment_days,
        Err(error) => {
            eprintln!(
                "warning: the server's settings could not be read ({error}); the sign-in words get the factory first-use validity"
            );
            EditableSystemSettings::factory().staff_enrollment_days
        }
    }
}

/// What `staff representative` prints: what changed, and what the mark means
/// for an account that cannot use it right now.
fn representative_lines(before: &StaffAccount, after: &StaffAccount) -> String {
    let login_id = &after.login_id;
    match (before.is_representative, after.is_representative) {
        (true, true) => {
            format!("{login_id} is already the representative's account (nothing changed)")
        }
        (false, false) => {
            format!("{login_id} is not the representative's account (nothing changed)")
        }
        (true, false) => format!(
            "{login_id} is no longer the representative's account: no account can receive requests from authorities until one is marked"
        ),
        (false, true) => {
            let mut out = format!(
                "{login_id} is now the representative's account: the only one that may receive requests from authorities (any other account lost the mark)"
            );
            if !after.is_active() {
                out.push_str(&format!(
                    "\n{login_id} is DISABLED: it can use the mark only once `hz-server staff enable {login_id}` lets it sign in"
                ));
            }
            out
        }
    }
}

/// Sets the account's status; returns it before and after.
async fn change_status(
    storage: &dyn StorageEngine,
    login_id: &str,
    status: StaffAccountStatus,
    now: chrono::DateTime<Utc>,
) -> Result<(StaffAccount, StaffAccount), String> {
    let account = find(storage, login_id).await?;
    let changed = storage
        .update_staff_account(
            &account.id,
            StaffAccountUpdate {
                status: Some(status),
                ..StaffAccountUpdate::default()
            },
            None,
            now,
        )
        .await
        .map_err(|e| refusal(e, &account.login_id))?;
    Ok((account, changed))
}

async fn set_status(
    storage: &dyn StorageEngine,
    login_id: &str,
    status: StaffAccountStatus,
    now: chrono::DateTime<Utc>,
) -> Result<String, String> {
    let (account, changed) = change_status(storage, login_id, status, now).await?;
    Ok(match (account.status == changed.status, changed.status) {
        (true, _) => format!(
            "{} is already {} (nothing changed)",
            changed.login_id,
            changed.status.as_str()
        ),
        (false, status) => format!(
            "{} is now {} (its sessions ended)",
            changed.login_id,
            status.as_str()
        ),
    })
}

/// Runs one command against the configured database and returns what to
/// print on stdout (text, or one JSON document with `json`).
///
/// The database is opened as it is ([`hz_storage::connect_existing`]): these
/// commands run next to a live server, often from a newer release's folder
/// before the switch, and a migration here would leave the running (older)
/// server unable to start again. A schema of another version is refused;
/// migrating is left to the server start and `hz-server migrate`.
pub async fn run(
    config: &ServerConfig,
    command: StaffCommand,
    json: bool,
) -> Result<String, String> {
    ensure_database_exists(config)?;
    let sql = hz_storage::connect_existing(&config.storage)
        .await
        .map_err(|e| e.to_string())?;
    let storage: DynStorage = Arc::new(sql.clone());
    let result = if json {
        execute_json(config, storage, command).await
    } else {
        execute(config, storage, command).await
    };
    sql.close().await;
    result
}

fn to_json(value: serde_json::Value) -> Result<String, String> {
    serde_json::to_string_pretty(&value).map_err(|e| e.to_string())
}

/// [`execute`] with JSON output:
///
/// - `list`: `{"accounts": [StaffAccountJson]}`
/// - `add`: `{"account": StaffAccountJson, "words": "<three words>"}`
/// - `reset`: `{"account": StaffAccountJson, "words": "<three words>"}`
///   (`account.status` says whether it is still `DISABLED`)
/// - `disable` / `enable` / `representative`:
///   `{"account": StaffAccountJson, "changed": bool}`
async fn execute_json(
    config: &ServerConfig,
    storage: DynStorage,
    command: StaffCommand,
) -> Result<String, String> {
    use serde_json::json;
    let now = Utc::now();
    match command {
        StaffCommand::List => {
            let accounts = storage
                .list_staff_accounts()
                .await
                .map_err(|e| e.to_string())?;
            let accounts: Vec<StaffAccountJson> =
                accounts.iter().map(StaffAccountJson::new).collect();
            to_json(json!({ "accounts": accounts }))
        }
        StaffCommand::Add {
            login_id,
            role,
            name,
        } => {
            let (account, words) = add(config, &storage, &login_id, role, name, now).await?;
            to_json(json!({
                "account": StaffAccountJson::new(&account),
                "words": words,
            }))
        }
        StaffCommand::Reset { login_id } => {
            let (account, words) = reset(config, &storage, &login_id, now).await?;
            to_json(json!({
                "account": StaffAccountJson::new(&account),
                "words": words,
            }))
        }
        StaffCommand::Disable { login_id } => {
            let (before, after) = change_status(
                storage.as_ref(),
                &login_id,
                StaffAccountStatus::Disabled,
                now,
            )
            .await?;
            to_json(json!({
                "account": StaffAccountJson::new(&after),
                "changed": before.status != after.status,
            }))
        }
        StaffCommand::Enable { login_id } => {
            let (before, after) =
                change_status(storage.as_ref(), &login_id, StaffAccountStatus::Active, now).await?;
            to_json(json!({
                "account": StaffAccountJson::new(&after),
                "changed": before.status != after.status,
            }))
        }
        StaffCommand::Representative { login_id, clear } => {
            let account = find(storage.as_ref(), &login_id).await?;
            let changed = storage
                .set_staff_representative(&account.id, !clear, now)
                .await
                .map_err(|e| refusal(e, &account.login_id))?;
            to_json(json!({
                "account": StaffAccountJson::new(&changed),
                "changed": account.is_representative != changed.is_representative,
            }))
        }
    }
}

/// Creates an account and issues its words: (account, words).
async fn add(
    config: &ServerConfig,
    storage: &DynStorage,
    login_id: &str,
    role: StaffRole,
    name: Option<String>,
    now: chrono::DateTime<Utc>,
) -> Result<(StaffAccount, String), String> {
    let id = normalize_login_id(login_id).ok_or_else(|| {
        format!(
            "`{login_id}` is not a valid login id ({}..={} of a-z 0-9 . _ -, starting with a letter or digit)",
            hz_core::staff::LOGIN_ID_MIN,
            hz_core::staff::LOGIN_ID_MAX
        )
    })?;
    let display_name = normalize_display_name(name.as_deref().unwrap_or(&id))
        .map_err(|code| format!("invalid --name ({code})"))?;
    let crypto = staff_crypto(config)?;
    let enrollment_expires_at = enrollment_expiry(enrollment_days(config, storage).await, now);
    let (login_id, name) = (id.as_str(), display_name.as_str());
    let (words, account) = issue_passphrase(&crypto, |passphrase| async move {
        storage
            .create_staff_account(
                NewStaffAccount {
                    login_id: login_id.to_owned(),
                    display_name: name.to_owned(),
                    role,
                    passphrase,
                    enrollment_expires_at: Some(enrollment_expires_at),
                    dev_seeded: false,
                },
                None,
                now,
            )
            .await
    })
    .await
    .map_err(|e| issue_refusal(e, &id))?;
    Ok((account, words))
}

/// Issues new sign-in words for an account and ends its sessions:
/// (account after, words).
async fn reset(
    config: &ServerConfig,
    storage: &DynStorage,
    login_id: &str,
    now: chrono::DateTime<Utc>,
) -> Result<(StaffAccount, String), String> {
    let account = find(storage.as_ref(), login_id).await?;
    let crypto = staff_crypto(config)?;
    let enrollment_expires_at = enrollment_expiry(enrollment_days(config, storage).await, now);
    let target = account.id.as_str();
    let (words, reset) = issue_passphrase(&crypto, |passphrase| async move {
        storage
            .reset_staff_account(target, passphrase, enrollment_expires_at, None, now)
            .await
    })
    .await
    .map_err(|e| issue_refusal(e, &account.login_id))?;
    Ok((reset, words))
}

fn format_staff_list(accounts: &[StaffAccount], now: DateTime<Utc>) -> String {
    if accounts.is_empty() {
        return "no staff accounts yet: add one with `hz-server staff add <loginId> --role admin`"
            .to_owned();
    }
    let mut out = format!(
        "{:<32}  {:<9}  {:<8}  {:<30}  {:<10}  {:<14}  last login",
        "login id", "role", "status", "sign-in words", "app", "representative"
    );
    for a in accounts {
        let words = match (a.has_passphrase(), a.enrollment_expires_at) {
            (true, None) => "active".to_owned(),
            (true, Some(until)) if !a.words_expired(now) => format!("until {}", rfc3339(until)),
            (true, Some(_)) => "expired".to_owned(),
            (false, _) => "-".to_owned(),
        };
        out.push_str(&format!(
            "\n{:<32}  {:<9}  {:<8}  {:<30}  {:<10}  {:<14}  {}",
            a.login_id,
            a.role.as_str(),
            a.status.as_str(),
            words,
            if a.authenticator.is_some() {
                "registered"
            } else {
                "-"
            },
            if a.is_representative { "yes" } else { "-" },
            a.last_login_at
                .map(rfc3339)
                .unwrap_or_else(|| "-".to_owned())
        ));
    }
    out
}

async fn execute(
    config: &ServerConfig,
    storage: DynStorage,
    command: StaffCommand,
) -> Result<String, String> {
    let now = Utc::now();
    match command {
        StaffCommand::Add {
            login_id,
            role,
            name,
        } => {
            let (account, words) = add(config, &storage, &login_id, role, name, now).await?;
            Ok(format!(
                "created staff account {} ({})\n{}",
                account.login_id,
                account.role.as_str(),
                words_lines(&account, &words)
            ))
        }
        StaffCommand::List => {
            let accounts = storage
                .list_staff_accounts()
                .await
                .map_err(|e| e.to_string())?;
            Ok(format_staff_list(&accounts, now))
        }
        StaffCommand::Representative { login_id, clear } => {
            let account = find(storage.as_ref(), &login_id).await?;
            let changed = storage
                .set_staff_representative(&account.id, !clear, now)
                .await
                .map_err(|e| refusal(e, &account.login_id))?;
            Ok(representative_lines(&account, &changed))
        }
        StaffCommand::Disable { login_id } => {
            set_status(
                storage.as_ref(),
                &login_id,
                StaffAccountStatus::Disabled,
                now,
            )
            .await
        }
        StaffCommand::Enable { login_id } => {
            set_status(storage.as_ref(), &login_id, StaffAccountStatus::Active, now).await
        }
        StaffCommand::Reset { login_id } => {
            let (reset, words) = reset(config, &storage, &login_id, now).await?;
            let still_disabled = if reset.is_active() {
                String::new()
            } else {
                format!(
                    "\n{} is still DISABLED: run `hz-server staff enable {}` to let it sign in",
                    reset.login_id, reset.login_id
                )
            };
            Ok(format!(
                "reset {}: new sign-in words issued, sessions ended\n{}{still_disabled}",
                reset.login_id,
                words_lines(&reset, &words)
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Result<StaffArgs, String> {
        parse_args(&list.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>())
    }

    #[test]
    fn argument_parsing() {
        assert_eq!(
            args(&["add", "Mira", "--role", "ADMIN", "--name", "Mira Kim"]).unwrap(),
            StaffArgs {
                command: StaffCommand::Add {
                    login_id: "Mira".into(),
                    role: StaffRole::Admin,
                    name: Some("Mira Kim".into()),
                },
                env_file: None,
                json: false,
            }
        );
        for (raw, role) in [
            ("moderator", StaffRole::Moderator),
            ("Moderator", StaffRole::Moderator),
            ("admin", StaffRole::Admin),
        ] {
            assert_eq!(
                args(&["add", "hana", "--role", raw]).unwrap().command,
                StaffCommand::Add {
                    login_id: "hana".into(),
                    role,
                    name: None,
                },
                "{raw}"
            );
        }
        let refused = args(&["add", "hana", "--role", "counselor"]).unwrap_err();
        assert!(refused.contains("admin or moderator"), "{refused}");
        let listed = args(&["list", "--json"]).unwrap();
        assert!(listed.json);
        assert!(args(&["list", "--json=yes"]).is_err());
        let parsed = args(&["reset", "mira", r"--env-file=C:\46Hz\hz-server.env"]).unwrap();
        assert_eq!(
            parsed.command,
            StaffCommand::Reset {
                login_id: "mira".into()
            }
        );
        assert_eq!(
            parsed.env_file,
            Some(PathBuf::from(r"C:\46Hz\hz-server.env"))
        );
        assert_eq!(args(&["list"]).unwrap().command, StaffCommand::List);
        assert_eq!(
            args(&["--env-file", "a.env", "disable", "sol"]).unwrap(),
            StaffArgs {
                command: StaffCommand::Disable {
                    login_id: "sol".into()
                },
                env_file: Some(PathBuf::from("a.env")),
                json: false,
            }
        );
        assert_eq!(
            args(&["representative", "mira"]).unwrap().command,
            StaffCommand::Representative {
                login_id: "mira".into(),
                clear: false,
            }
        );
        assert_eq!(
            args(&["representative", "--clear", "mira", "--env-file=a.env"]).unwrap(),
            StaffArgs {
                command: StaffCommand::Representative {
                    login_id: "mira".into(),
                    clear: true,
                },
                env_file: Some(PathBuf::from("a.env")),
                json: false,
            }
        );
        for bad in [
            &["representative"][..],
            &["representative", "mira", "--clear=yes"],
            &["representative", "mira", "--role", "admin"],
            &["disable", "mira", "--clear"],
            &["list", "--clear"],
        ] {
            assert!(args(bad).is_err(), "{bad:?}");
        }
        for bad in [
            &[][..],
            &["add", "mira"],
            &["add", "--role", "admin"],
            &["add", "mira", "--role", "root"],
            &["add", "mira", "--role"],
            &["list", "mira"],
            &["disable"],
            &["reset", "a", "b"],
            &["remove", "mira"],
            &["enable", "mira", "--role", "admin"],
            &["disable", "mira", "--passphrase", "x"],
        ] {
            assert!(args(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn refusals_say_what_to_do_next() {
        // Enabling an account that can neither sign in nor enroll: reset it first.
        let needs_reset = refusal(StorageError::validation("status", "needs_reset"), "admin");
        assert!(
            needs_reset.contains("hz-server staff reset admin"),
            "{needs_reset}"
        );
        assert!(
            refusal(StorageError::LastAdmin, "lead").contains("last ACTIVE ADMIN"),
            "the last admin"
        );
        assert_eq!(
            refusal(StorageError::NotFound, "nobody"),
            "no staff account `nobody`"
        );
        assert!(
            issue_refusal(IssueError::Storage(StorageError::LoginIdTaken), "lead")
                .contains("`lead` is taken")
        );
        assert!(issue_refusal(IssueError::Exhausted, "lead").contains("try again"));
        // Words are keyed with the server's secret: without it none are issued.
        let mut config = ServerConfig::for_tests(StorageConfig::embedded("unused.db"));
        assert!(staff_crypto(&config).is_ok());
        config.session_secret = None;
        let refused = staff_crypto(&config).unwrap_err();
        assert!(refused.contains("HZ_SESSION_SECRET"), "{refused}");
        // The words are printed with what to do with them, once.
        let now = Utc::now();
        let account = StaffAccount {
            id: "acct-1".into(),
            login_id: "lead".into(),
            display_name: "Lead".into(),
            role: StaffRole::Admin,
            status: StaffAccountStatus::Active,
            passphrase_digest: Some("stored-digest-marker".into()),
            passphrase_iterations: Some(1_000),
            enrollment_expires_at: Some(now + chrono::Duration::days(7)),
            credential_version: 1,
            dev_seeded: false,
            created_at: now,
            updated_at: now,
            last_login_at: None,
            created_by: None,
            is_representative: false,
            authenticator: None,
        };
        let lines = words_lines(&account, "abacus river stone");
        assert!(
            lines.starts_with("sign-in words for lead (ADMIN): abacus river stone\n"),
            "{lines}"
        );
        assert_eq!(lines.matches("abacus river stone").count(), 1);
        assert!(lines.contains("hz-server staff reset lead"));
        assert!(lines.contains("/admin/account"), "{lines}");
        assert!(
            lines.contains(&rfc3339(account.enrollment_expires_at.unwrap())),
            "says until when: {lines}"
        );
        assert!(!lines.contains("stored-digest-marker"), "{lines}");

        // The representative's mark: what changed, never a secret.
        let marked = StaffAccount {
            is_representative: true,
            ..account.clone()
        };
        let set = representative_lines(&account, &marked);
        assert!(
            set.starts_with("lead is now the representative's account"),
            "{set}"
        );
        assert!(!set.contains("DISABLED"), "{set}");
        let disabled = StaffAccount {
            status: StaffAccountStatus::Disabled,
            ..marked.clone()
        };
        assert!(
            representative_lines(&account, &disabled).contains("hz-server staff enable lead"),
            "a disabled account is told how to use the mark"
        );
        assert!(representative_lines(&marked, &marked).contains("nothing changed"));
        assert!(representative_lines(&account, &account).contains("nothing changed"));
        assert!(representative_lines(&marked, &account).contains("no longer"));
        for lines in [
            set,
            representative_lines(&marked, &account),
            representative_lines(&account, &disabled),
        ] {
            assert!(!lines.contains("stored-digest-marker"), "{lines}");
        }
        let not_admin = refusal(StorageError::validation("role", "not_admin"), "sol");
        assert!(not_admin.contains("only an ADMIN"), "{not_admin}");
    }

    #[test]
    fn the_json_account_says_how_it_signs_in_and_never_a_secret() {
        let now = Utc::now();
        let mut account = StaffAccount {
            id: "acct-1".into(),
            login_id: "lead".into(),
            display_name: "Lead".into(),
            role: StaffRole::Admin,
            status: StaffAccountStatus::Active,
            passphrase_digest: Some("stored-digest-marker".into()),
            passphrase_iterations: Some(1_000),
            enrollment_expires_at: Some(now + chrono::Duration::days(7)),
            credential_version: 1,
            dev_seeded: false,
            created_at: now,
            updated_at: now,
            last_login_at: None,
            created_by: None,
            is_representative: true,
            authenticator: None,
        };
        let waiting = serde_json::to_value(StaffAccountJson::new(&account)).unwrap();
        assert_eq!(waiting["hasWords"], true);
        assert_eq!(waiting["enrollmentPending"], true);
        assert_eq!(
            waiting["enrollmentExpiresAt"],
            rfc3339(now + chrono::Duration::days(7)).as_str()
        );
        assert_eq!(waiting["representative"], true);
        for retired in ["totpEnabled", "locked", "passkeys"] {
            assert!(waiting.get(retired).is_none(), "{retired}");
        }
        let text = waiting.to_string();
        assert!(!text.contains("stored-digest-marker"));
        // After first sign-in: words stay active and the deadline clears.
        account.enrollment_expires_at = None;
        let active = serde_json::to_value(StaffAccountJson::new(&account)).unwrap();
        assert_eq!(active["hasWords"], true);
        assert_eq!(active["enrollmentPending"], false);
        assert!(active["enrollmentExpiresAt"].is_null());
        // Emptied (e.g. a dev account in production): no words, needs reset.
        account.passphrase_digest = None;
        account.passphrase_iterations = None;
        let emptied = serde_json::to_value(StaffAccountJson::new(&account)).unwrap();
        assert_eq!(emptied["hasWords"], false);
        assert_eq!(emptied["enrollmentPending"], false);
        assert!(emptied["enrollmentExpiresAt"].is_null());
    }

    #[test]
    fn a_missing_embedded_database_is_refused() {
        let dir = tempfile::TempDir::new().unwrap();
        let config = ServerConfig::for_tests(StorageConfig::embedded(dir.path().join("none.db")));
        let error = ensure_database_exists(&config).unwrap_err();
        assert!(error.starts_with("no database at "), "{error}");
        assert!(error.contains("--env-file"), "{error}");
        std::fs::write(dir.path().join("none.db"), b"").unwrap();
        assert!(ensure_database_exists(&config).is_ok());
        let postgres = ServerConfig::for_tests(StorageConfig::postgres("postgres://db/46hz"));
        assert!(ensure_database_exists(&postgres).is_ok());
    }

    #[test]
    fn list_formats_enrollment_expiry_as_rfc3339_and_keeps_columns_aligned() {
        let now = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let until = now + chrono::Duration::days(7);
        let pending = StaffAccount {
            id: "acct-1".into(),
            login_id: "lead".into(),
            display_name: "Lead".into(),
            role: StaffRole::Admin,
            status: StaffAccountStatus::Active,
            passphrase_digest: Some("stored-digest-marker".into()),
            passphrase_iterations: Some(1_000),
            enrollment_expires_at: Some(until),
            credential_version: 1,
            dev_seeded: false,
            created_at: now,
            updated_at: now,
            last_login_at: None,
            created_by: None,
            is_representative: true,
            authenticator: None,
        };
        let active = StaffAccount {
            id: "acct-2".into(),
            login_id: "mod.one".into(),
            display_name: "Mod".into(),
            role: StaffRole::Moderator,
            status: StaffAccountStatus::Active,
            passphrase_digest: Some("stored-digest-marker-2".into()),
            passphrase_iterations: Some(1_000),
            enrollment_expires_at: None,
            credential_version: 1,
            dev_seeded: false,
            created_at: now,
            updated_at: now,
            last_login_at: Some(now),
            created_by: None,
            is_representative: false,
            authenticator: None,
        };
        let table = format_staff_list(&[pending, active], now);
        let lines: Vec<&str> = table.lines().collect();
        assert_eq!(lines.len(), 3, "{table}");
        let rep_col = lines[0].find("representative").unwrap();
        assert!(
            lines[1].contains(&format!("until {}", rfc3339(until))),
            "{table}"
        );
        assert!(lines[2].contains("active"), "{table}");
        assert_eq!(
            lines[1][rep_col..].split_whitespace().next(),
            Some("yes"),
            "{table}"
        );
        assert_eq!(
            lines[2][rep_col..].split_whitespace().next(),
            Some("-"),
            "{table}"
        );
    }
}
