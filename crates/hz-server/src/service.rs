//! `hz-server service …`: running the server as a Windows service.
//!
//! ```text
//! hz-server service install --env-file <path> [--name <name>]   (elevated)
//! hz-server service uninstall [--name <name>]                   (elevated)
//! hz-server service run --env-file <path> [--name <name>]       (the service manager calls this)
//! hz-server service start|restart [--name <name>] [--env-file <path>] [--json]   (elevated)
//! hz-server service stop [--name <name>] [--json]               (elevated)
//! hz-server service status [--name <name>] [--json]
//! ```
//!
//! `start`, `stop`, `restart` and `status` are in [`crate::manage_cli`].
//!
//! A service has no shell, so its environment, secrets included, comes from
//! an environment file ([`hz_platform::env_file`]) whose folder is the
//! service's *home*: the working directory, so relative paths in the file
//! (`HZ_DATABASE_PATH=data/46hz.db`, `HZ_SETTINGS_PATH=settings.toml`) mean
//! the same as when the server is run from that folder. Values from the file
//! override inherited ones. Two variables get service defaults when neither
//! the file nor the system sets them ([`SERVICE_DEFAULTS`]): logs go to
//! `logs` (a service has no console) and the settings override file goes to
//! `data`, so the service never needs write access to its home.
//!
//! `install` validates the configuration first, registers the service (see
//! [`hz_platform::service`]: virtual account `NT SERVICE\<name>`, delayed
//! automatic start, restart on failure) and grants the account exactly the
//! files in [`service_files`]: the environment file becomes readable by
//! Administrators, SYSTEM and the service only.

use std::path::{Path, PathBuf};

use hz_platform::service::ServiceFiles;
use hz_storage::StorageConfig;

use crate::ServerConfig;
use crate::secrets::dev_pepper_path;

/// Default Windows service name.
pub const DEFAULT_SERVICE_NAME: &str = "hz-server";
/// Prefix of the daily log files (`<prefix>.<YYYY-MM-DD>.log`).
pub const LOG_PREFIX: &str = "hz-server";
/// Log directory variable: daily log files instead of stdout.
pub const LOG_DIR_VAR: &str = "HZ_LOG_DIR";
/// Days of daily log files kept, today included.
pub const LOG_RETENTION_VAR: &str = "HZ_LOG_RETENTION_DAYS";
pub const DEFAULT_LOG_RETENTION_DAYS: u32 = 14;
pub const MAX_LOG_RETENTION_DAYS: u32 = 3650;
pub const LOG_MAX_FILE_VAR: &str = "HZ_LOG_MAX_FILE_MB";
/// The default size cap of one day's log file, in MiB
/// (`hz_platform::log_file::DEFAULT_MAX_FILE_BYTES`).
pub const DEFAULT_LOG_MAX_FILE_MB: u64 = 256;
pub const MAX_LOG_MAX_FILE_MB: u64 = 65_536;

/// Variables a service sets when neither its environment file nor the system
/// does.
pub const SERVICE_DEFAULTS: [(&str, &str); 2] = [
    (LOG_DIR_VAR, "logs"),
    ("HZ_SETTINGS_OVERRIDE_PATH", "data/.settings.override.json"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceAction {
    Install,
    Uninstall,
    Run,
    Start,
    Stop,
    Restart,
    Status,
}

impl ServiceAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            ServiceAction::Install => "install",
            ServiceAction::Uninstall => "uninstall",
            ServiceAction::Run => "run",
            ServiceAction::Start => "start",
            ServiceAction::Stop => "stop",
            ServiceAction::Restart => "restart",
            ServiceAction::Status => "status",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceArgs {
    pub action: ServiceAction,
    pub name: String,
    pub env_file: Option<PathBuf>,
    /// One JSON document on stdout (`start`, `stop`, `restart`, `status`).
    pub json: bool,
}

/// Parses the arguments after `service`.
pub fn parse_args(args: &[String]) -> Result<ServiceArgs, String> {
    let mut action = None;
    let mut name = None;
    let mut env_file = None;
    let mut json = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--name" => name = Some(iter.next().ok_or("--name needs a service name")?.clone()),
            "--env-file" => {
                env_file = Some(PathBuf::from(iter.next().ok_or("--env-file needs a path")?));
            }
            "--json" => json = true,
            other if other.starts_with("--name=") => name = Some(other[7..].to_owned()),
            other if other.starts_with("--env-file=") => {
                env_file = Some(PathBuf::from(&other[11..]));
            }
            other if other.starts_with('-') => return Err(format!("unknown option `{other}`")),
            other if action.is_none() => {
                action = Some(match other {
                    "install" => ServiceAction::Install,
                    "uninstall" => ServiceAction::Uninstall,
                    "run" => ServiceAction::Run,
                    "start" => ServiceAction::Start,
                    "stop" => ServiceAction::Stop,
                    "restart" => ServiceAction::Restart,
                    "status" => ServiceAction::Status,
                    _ => return Err(format!("unknown service command `{other}`")),
                });
            }
            other => return Err(format!("unexpected argument `{other}`")),
        }
    }
    let action =
        action.ok_or("service needs install, uninstall, run, start, stop, restart or status")?;
    let name = name.unwrap_or_else(|| DEFAULT_SERVICE_NAME.to_owned());
    if !hz_platform::service::is_valid_name(&name) {
        return Err(format!(
            "invalid service name `{name}` (1-64 characters of [A-Za-z0-9._-])"
        ));
    }
    match action {
        ServiceAction::Install | ServiceAction::Run if env_file.is_none() => {
            return Err("this command needs --env-file <path>".to_owned());
        }
        ServiceAction::Uninstall | ServiceAction::Stop | ServiceAction::Status
            if env_file.is_some() =>
        {
            return Err(format!("{} takes no --env-file", action.as_str()));
        }
        ServiceAction::Install | ServiceAction::Uninstall | ServiceAction::Run if json => {
            return Err("--json belongs to start, stop, restart and status".to_owned());
        }
        _ => {}
    }
    Ok(ServiceArgs {
        action,
        name,
        env_file,
        json,
    })
}

/// The folder of the environment file: the service's working directory.
pub fn service_home(env_file: &Path) -> PathBuf {
    env_file
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// The variables a service process sets: every entry of its environment
/// file, then the [`SERVICE_DEFAULTS`] that neither the file nor
/// `inherited` (the system environment) provides.
pub fn service_environment(
    file: Vec<(String, String)>,
    inherited: impl Fn(&str) -> Option<String>,
) -> Vec<(String, String)> {
    let mut vars = file;
    for (key, value) in SERVICE_DEFAULTS {
        if !vars.iter().any(|(k, _)| k == key) && inherited(key).is_none() {
            vars.push((key.to_owned(), value.to_owned()));
        }
    }
    vars
}

/// Sets `vars` in the process environment.
#[cfg(windows)]
pub fn apply_environment(vars: &[(String, String)]) {
    for (key, value) in vars {
        // SAFETY: on Windows `set_var` is sound even with other threads
        // running (std documents it as always safe to call there); callers
        // apply the environment before the server's runtime starts.
        unsafe { std::env::set_var(key, value) };
    }
}

/// `HZ_LOG_DIR`: where daily log files go (`None`: stdout).
pub fn log_dir(get: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    get(LOG_DIR_VAR)
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// `HZ_LOG_RETENTION_DAYS`, 1 to 3650, default 14.
pub fn log_retention_days(get: impl Fn(&str) -> Option<String>) -> Result<u32, String> {
    match get(LOG_RETENTION_VAR).map(|v| v.trim().to_owned()) {
        None => Ok(DEFAULT_LOG_RETENTION_DAYS),
        Some(v) if v.is_empty() => Ok(DEFAULT_LOG_RETENTION_DAYS),
        Some(v) => v
            .parse::<u32>()
            .ok()
            .filter(|days| (1..=MAX_LOG_RETENTION_DAYS).contains(days))
            .ok_or_else(|| {
                format!("{LOG_RETENTION_VAR} must be a whole number of days from 1 to {MAX_LOG_RETENTION_DAYS}")
            }),
    }
}

/// `HZ_LOG_MAX_FILE_MB` in bytes: the size cap of one day's log file, 1 to
/// 65536 MiB, default 256 (a request flood cannot fill the disk).
pub fn log_max_file_bytes(get: impl Fn(&str) -> Option<String>) -> Result<u64, String> {
    let mib = match get(LOG_MAX_FILE_VAR).map(|v| v.trim().to_owned()) {
        None => DEFAULT_LOG_MAX_FILE_MB,
        Some(v) if v.is_empty() => DEFAULT_LOG_MAX_FILE_MB,
        Some(v) => v
            .parse::<u64>()
            .ok()
            .filter(|mib| (1..=MAX_LOG_MAX_FILE_MB).contains(mib))
            .ok_or_else(|| {
                format!("{LOG_MAX_FILE_VAR} must be a whole number of MiB from 1 to {MAX_LOG_MAX_FILE_MB}")
            })?,
    };
    Ok(mib * 1024 * 1024)
}

/// `path` resolved against `home` unless it is absolute.
pub fn absolute_in(home: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        home.join(path)
    }
}

fn push_unique(list: &mut Vec<PathBuf>, path: PathBuf) {
    if !list.contains(&path) {
        list.push(path);
    }
}

/// What the service account may access: read its home, read the
/// environment file and the origin signing key (which only Administrators
/// and SYSTEM keep besides it), read the settings file and the
/// representative's public seal keys, and write the directories of the
/// embedded database, the settings override file, the development pepper
/// and the logs, and those files themselves when they already exist (made
/// private by a run before the install). Relative paths are resolved
/// against `home`.
pub fn service_files(
    home: &Path,
    env_file: &Path,
    config: &ServerConfig,
    log_dir: &Path,
) -> ServiceFiles {
    let mut writable_dirs = Vec::new();
    let mut writable_files = Vec::new();
    let parent = |path: &Path| {
        absolute_in(home, path)
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| home.to_path_buf())
    };
    if let StorageConfig::Embedded { path } = &config.storage {
        push_unique(&mut writable_dirs, parent(path));
        let database = absolute_in(home, path);
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut name = database.clone().into_os_string();
            name.push(suffix);
            push_unique(&mut writable_files, PathBuf::from(name));
        }
    }
    if let Some(path) = &config.settings_override_path {
        push_unique(&mut writable_dirs, parent(path));
        push_unique(&mut writable_files, absolute_in(home, path));
    }
    if config.migration_code_pepper.is_none() {
        let pepper = dev_pepper_path(config);
        push_unique(&mut writable_dirs, parent(&pepper));
        push_unique(&mut writable_files, absolute_in(home, &pepper));
    }
    push_unique(&mut writable_dirs, absolute_in(home, log_dir));
    let mut readable_files: Vec<PathBuf> = config
        .settings_path
        .iter()
        .map(|path| absolute_in(home, path))
        .filter(|path| path.is_file())
        .collect();
    for key in &config.seal_public_keys {
        push_unique(&mut readable_files, absolute_in(home, key));
    }
    if !config.asn_data_path.as_os_str().is_empty() {
        let asn_path = absolute_in(home, &config.asn_data_path);
        if asn_path.is_file() {
            push_unique(&mut readable_files, asn_path);
        }
    }
    let mut secret_files = vec![absolute_in(home, env_file)];
    if let Some(key) = &config.seal_signing_key {
        push_unique(&mut secret_files, absolute_in(home, key));
    }
    ServiceFiles {
        home: home.to_path_buf(),
        secret_files,
        readable_files,
        writable_dirs,
        writable_files,
    }
}

/// [`service_files`] for the service whose environment file is `env_file`,
/// as `service install` computes them (the file plus the service defaults).
/// `service start|restart` grants them again before starting, so a key or
/// database file made after the install is readable by the service.
pub fn service_files_for(env_file: &Path) -> Result<ServiceFiles, String> {
    let env_file = std::path::absolute(env_file)
        .map_err(|e| format!("cannot resolve {}: {e}", env_file.display()))?;
    let entries = hz_platform::env_file::read(&env_file)
        .map_err(|e| format!("{}: {e}", env_file.display()))?;
    let home = service_home(&env_file);
    let vars = service_environment(entries, |_| None);
    let lookup = |key: &str| vars.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
    let config = ServerConfig::from_lookup(lookup)
        .map_err(|e| format!("{e} (in {})", env_file.display()))?;
    let log_dir = log_dir(lookup).unwrap_or_else(|| PathBuf::from("logs"));
    Ok(service_files(&home, &env_file, &config, &log_dir))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn args(list: &[&str]) -> Result<ServiceArgs, String> {
        parse_args(&list.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>())
    }

    #[test]
    fn argument_parsing() {
        let parsed = args(&["install", "--env-file", r"C:\46Hz\hz-server.env"]).unwrap();
        assert_eq!(parsed.action, ServiceAction::Install);
        assert_eq!(parsed.name, "hz-server");
        assert_eq!(
            parsed.env_file,
            Some(PathBuf::from(r"C:\46Hz\hz-server.env"))
        );
        let parsed = args(&["run", "--name=kr-1", "--env-file=a.env"]).unwrap();
        assert_eq!(parsed.action, ServiceAction::Run);
        assert_eq!(parsed.name, "kr-1");
        assert_eq!(
            args(&["uninstall"]).unwrap().action,
            ServiceAction::Uninstall
        );
        let start = args(&["start", "--json"]).unwrap();
        assert_eq!(start.action, ServiceAction::Start);
        assert!(start.json && start.env_file.is_none());
        let restart = args(&["restart", "--name", "kr-1", "--env-file", "a.env"]).unwrap();
        assert_eq!(restart.action, ServiceAction::Restart);
        assert_eq!(restart.env_file, Some(PathBuf::from("a.env")));
        assert_eq!(args(&["stop"]).unwrap().action, ServiceAction::Stop);
        assert_eq!(
            args(&["status", "--json"]).unwrap().action,
            ServiceAction::Status
        );
        for bad in [
            &[][..],
            &["begin"],
            &["stop", "--env-file", "a.env"],
            &["status", "--env-file", "a.env"],
            &["install", "--env-file", "a.env", "--json"],
            &["uninstall", "--json"],
            &["install"],
            &["run", "--name", "x"],
            &["uninstall", "--env-file", "a.env"],
            &["install", "--env-file"],
            &["install", "--env-file", "a.env", "--name", "bad name"],
            &["install", "--env-file", "a.env", "--force"],
            &["install", "extra", "--env-file", "a.env"],
        ] {
            assert!(args(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn environment_file_values_win_and_defaults_fill_gaps() {
        let file = vec![
            ("HZ_ENV".to_owned(), "production".to_owned()),
            ("HZ_LOG_DIR".to_owned(), r"D:\logs".to_owned()),
        ];
        let system: HashMap<&str, &str> = HashMap::new();
        let vars = service_environment(file.clone(), |k| system.get(k).map(|v| (*v).to_owned()));
        assert_eq!(
            vars,
            [
                ("HZ_ENV", "production"),
                ("HZ_LOG_DIR", r"D:\logs"),
                ("HZ_SETTINGS_OVERRIDE_PATH", "data/.settings.override.json"),
            ]
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
        );
        // A system-wide value is not overridden by a default.
        let system: HashMap<&str, &str> = [("HZ_SETTINGS_OVERRIDE_PATH", "x.json")].into();
        let vars = service_environment(file, |k| system.get(k).map(|v| (*v).to_owned()));
        assert_eq!(vars.len(), 2);
        assert_eq!(service_home(Path::new("hz.env")), PathBuf::from("."));
        assert_eq!(
            service_home(Path::new("/var/lib/46hz/hz.env")),
            PathBuf::from("/var/lib/46hz")
        );
        #[cfg(windows)]
        assert_eq!(
            service_home(Path::new(r"C:\46Hz\hz.env")),
            PathBuf::from(r"C:\46Hz")
        );
    }

    #[test]
    fn log_settings() {
        let none = |_: &str| None;
        assert_eq!(log_dir(none), None);
        assert_eq!(log_retention_days(none), Ok(14));
        let set = |k: &str| match k {
            "HZ_LOG_DIR" => Some(" logs ".to_owned()),
            "HZ_LOG_RETENTION_DAYS" => Some("30".to_owned()),
            _ => None,
        };
        assert_eq!(log_dir(set), Some(PathBuf::from("logs")));
        assert_eq!(log_retention_days(set), Ok(30));
        for bad in ["0", "3651", "two weeks", "-1"] {
            assert!(
                log_retention_days(|_| Some(bad.to_owned())).is_err(),
                "{bad}"
            );
        }
        assert_eq!(log_dir(|_| Some("  ".to_owned())), None);
        assert_eq!(
            log_max_file_bytes(none),
            Ok(DEFAULT_LOG_MAX_FILE_MB * 1024 * 1024)
        );
        assert_eq!(
            hz_platform::log_file::DEFAULT_MAX_FILE_BYTES,
            DEFAULT_LOG_MAX_FILE_MB * 1024 * 1024,
            "one default"
        );
        assert_eq!(log_max_file_bytes(|_| Some("64".to_owned())), Ok(64 << 20));
        for bad in ["0", "65537", "lots", "-1"] {
            assert!(
                log_max_file_bytes(|_| Some(bad.to_owned())).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn service_files_cover_every_written_path() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        std::fs::write(home.join("settings.toml"), "").unwrap();
        let vars: HashMap<&str, &str> = [
            ("HZ_ENV", "production"),
            (
                "HZ_MIGRATION_CODE_PEPPER",
                "0123456789abcdef0123456789abcdef",
            ),
            (
                "HZ_SESSION_SECRET",
                "0123456789abcdef0123456789abcdef-secret",
            ),
            ("HZ_COOKIE_SECURE", "true"),
            ("HZ_DATABASE_PATH", "data/46hz.db"),
            ("HZ_SETTINGS_PATH", "settings.toml"),
            ("HZ_SETTINGS_OVERRIDE_PATH", "data/.settings.override.json"),
            ("HZ_SEAL_SIGNING_KEY", "keys/seal-signer.asc"),
            (
                "HZ_SEAL_PUBLIC_KEYS",
                "keys/representative.asc;keys/backup.asc",
            ),
            ("HZ_WEBAUTHN_RP_ID", "zetin.46hz.kr"),
            ("HZ_WEBAUTHN_ORIGINS", "https://zetin.46hz.kr"),
        ]
        .into();
        let config = ServerConfig::from_lookup(|k| vars.get(k).map(|v| (*v).to_owned())).unwrap();
        let files = service_files(home, Path::new("hz-server.env"), &config, Path::new("logs"));
        assert_eq!(files.home, home);
        assert_eq!(
            files.secret_files,
            [
                home.join("hz-server.env"),
                home.join("keys/seal-signer.asc")
            ],
            "the signing key is locked down like the environment file"
        );
        assert_eq!(
            files.readable_files,
            [
                home.join("settings.toml"),
                home.join("keys/representative.asc"),
                home.join("keys/backup.asc")
            ]
        );
        assert_eq!(files.writable_dirs, [home.join("data"), home.join("logs")]);
        assert_eq!(
            files.writable_files,
            [
                home.join("data/46hz.db"),
                home.join("data/46hz.db-wal"),
                home.join("data/46hz.db-shm"),
                home.join("data/46hz.db-journal"),
                home.join("data/.settings.override.json"),
            ],
            "only the files the service writes; never the env file or a key"
        );

        // When the offline ASN TSV file exists on disk, the service receives read access.
        std::fs::create_dir_all(home.join("data")).unwrap();
        std::fs::write(home.join("data/ip2asn-combined.tsv"), "").unwrap();
        let files_with_asn =
            service_files(home, Path::new("hz-server.env"), &config, Path::new("logs"));
        assert_eq!(
            files_with_asn.readable_files,
            [
                home.join("settings.toml"),
                home.join("keys/representative.asc"),
                home.join("keys/backup.asc"),
                home.join("data/ip2asn-combined.tsv"),
            ]
        );

        // Development without a pepper: the pepper file's folder too; an
        // absolute log directory stays as it is.
        let mut dev = config.clone();
        dev.migration_code_pepper = None;
        dev.storage = StorageConfig::postgres("postgres://localhost/46hz");
        dev.settings_override_path = None;
        let elsewhere = std::path::absolute("elsewhere-logs").unwrap();
        let files = service_files(home, Path::new("hz-server.env"), &dev, &elsewhere);
        assert_eq!(files.writable_dirs, [home.join("./data"), elsewhere]);
    }

    #[test]
    fn service_files_for_an_environment_file_match_the_install() {
        let home = tempfile::tempdir().unwrap();
        let home = std::path::absolute(home.path()).unwrap();
        let env_file = home.join("hz-server.env");
        std::fs::write(
            &env_file,
            "HZ_ENV=development\nHZ_DATABASE_PATH=data/46hz.db\nHZ_SEAL_SIGNING_KEY=keys/seal-signer-2027.asc\nHZ_SEAL_PUBLIC_KEYS=keys/representative.asc\nHZ_LOG_DIR=var/logs\n",
        )
        .unwrap();
        let files = service_files_for(&env_file).unwrap();
        assert_eq!(files.home, home);
        assert_eq!(
            files.secret_files,
            [env_file.clone(), home.join("keys/seal-signer-2027.asc")],
            "a rotated signing key is granted at the next start"
        );
        assert_eq!(files.readable_files, [home.join("keys/representative.asc")]);
        assert!(files.writable_dirs.contains(&home.join("data")));
        assert!(files.writable_dirs.contains(&home.join("var/logs")));

        let error = service_files_for(&home.join("missing.env")).unwrap_err();
        assert!(error.contains("missing.env"), "{error}");
    }
}
