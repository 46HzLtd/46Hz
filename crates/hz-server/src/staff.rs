//! Personal staff accounts on the server side: the three-word passphrases
//! (issuing them, their keyed digest at the configured cost, authenticating
//! by words), the development accounts and the production start checks. The
//! authenticator app of the second step is in [`authenticator`], the routes
//! in `routes::admin::{session, account, staff}`, the token, the idle lock
//! and the per-request account check in [`crate::auth`].
//!
//! Staff sign in with three generated English words (no login id) and the
//! six digits of their authenticator app: the
//! account is looked up by the digest of the words. A new or reset account's
//! words expire after `staffEnrollmentDays` if never used to sign in; once
//! used to sign in (or rotated by the holder on `/admin/account`), the
//! expiry clears and the words stay valid until rotated or reset. The words
//! are shown exactly once, in the response (or the console line) that issued
//! them; the database holds only
//! `hex(HMAC-SHA256(staff_key, PBKDF2(words)))`, with `staff_key` derived
//! from `HZ_SESSION_SECRET`.
//!
//! Nothing here logs passphrases, a login id, a token or a client
//! address; account ids only.

use std::future::Future;
use std::num::NonZeroU32;
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use hz_core::crypto::constant_time_eq;
use hz_core::settings::SharedSettings;
use hz_core::staff::{self as rules, normalize_passphrase, stored_iterations};
use hz_core::{ErrorCode, StaffRole};
use hz_storage::{
    NewStaffAccount, StaffAccount, StaffPassphrase, StorageEngine, StorageError, StorageResult,
};
use ring::aead::{AES_256_GCM, LessSafeKey, UnboundKey};
use ring::hmac;
use tokio::sync::Semaphore;

use crate::config::ServerConfig;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

pub mod alerts;
pub mod authenticator;
pub mod code_alone;

/// HMAC context deriving the staff key (the key of every passphrase digest)
/// from `HZ_SESSION_SECRET`.
const PASSPHRASE_KEY_CONTEXT: &[u8] = b"46hz-staff-passphrase-key\0";
/// ... the key that seals authenticator secrets at rest,
const AUTHENTICATOR_KEY_CONTEXT: &[u8] = b"46hz-staff-authenticator-key\0";
/// ... the one that encrypts the ticket between two steps,
const TICKET_KEY_CONTEXT: &[u8] = b"46hz-staff-ticket-key\0";
/// ... and the one that seals what the alerts outside the console need.
const PUSH_KEY_CONTEXT: &[u8] = b"46hz-staff-push-key\0";
/// ... and the one that digests the connections of the sign-in with the code
/// alone.
const CONNECTION_KEY_CONTEXT: &[u8] = b"46hz-staff-connection-key\0";

/// The development accounts (login id, role, display name, three words).
/// Their words are public and never expire on a development server, which
/// refreshes their digests at every start so local tools and tests can sign
/// in with them directly. Production disables these accounts at start
/// (erasing the words), never signs one in or accepts its token
/// ([`may_sign_in`]). The generator can never issue these words: they are
/// not made of list words.
pub const DEV_ACCOUNTS: [(&str, StaffRole, &str, &str); 2] = [
    ("admin", StaffRole::Admin, "Dev admin", "local dev admin"),
    (
        "moderator",
        StaffRole::Moderator,
        "Dev moderator",
        "local dev moderator",
    ),
];

/// How often new words are generated when their digest is already another
/// account's (one collision in 6,216^3 per account; a second is unheard of).
pub const ISSUE_TRIES: usize = 5;

/// Iteration counts besides the configured one that a sign-in tries,
/// newest (highest) first. Counts only change when the server's cost is
/// raised, so more than a few in one database do not occur.
const OTHER_COUNTS_TRIED: usize = 4;

/// When newly issued or reset words expire if never used to sign in
/// (`staffEnrollmentDays`).
pub fn enrollment_expiry(days: u32, now: DateTime<Utc>) -> DateTime<Utc> {
    now + Duration::days(i64::from(days))
}

/// How many passphrase digests may be computed at once: half the cores, at
/// least one. PBKDF2 at the production cost takes a few hundred
/// milliseconds of one core, so a burst of sign-ins can never occupy the
/// whole machine.
fn hashing_permits_for(cores: usize) -> usize {
    (cores / 2).max(1)
}

fn hashing_permits() -> usize {
    std::thread::available_parallelism().map_or(1, |cores| hashing_permits_for(cores.get()))
}

/// Newly issued three-word passphrase: the clear words, for the one response
/// or console line that shows them, and what storage keeps. `Debug` redacts
/// the words.
#[derive(Clone)]
pub struct IssuedPassphrase {
    pub words: String,
    pub stored: StaffPassphrase,
}

impl std::fmt::Debug for IssuedPassphrase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IssuedPassphrase")
            .field("words", &hz_core::Redacted)
            .field("stored", &self.stored)
            .finish()
    }
}

/// The staff keys (passphrase digests at the configured cost, authenticator
/// secrets and tickets). `Debug` shows nothing secret.
///
/// Requests compute digests through [`Self::digest_async`],
/// [`Self::issue_async`] and [`Self::matches_async`]: the work runs on the
/// blocking pool, never on an async worker, and at most [`hashing_permits`]
/// at a time. The synchronous methods are for the start-up and tests.
pub struct StaffCrypto {
    passphrase_key: [u8; 32],
    /// Seals the secret of an authenticator app at rest.
    authenticator_key: LessSafeKey,
    /// Encrypts the ticket between the two steps of a sign-in.
    ticket_key: LessSafeKey,
    /// Seals the browsers that take alerts and the key pair they belong to.
    push_key: LessSafeKey,
    /// Digests of the browsers and addresses sign-ins come from.
    connection_key: hmac::Key,
    iterations: NonZeroU32,
    /// Bounds the digests being computed on the blocking pool.
    hashing: Arc<Semaphore>,
}

impl std::fmt::Debug for StaffCrypto {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StaffCrypto")
            .field("iterations", &self.iterations)
            .finish_non_exhaustive()
    }
}

impl StaffCrypto {
    /// `session_secret` is `HZ_SESSION_SECRET` (or the development
    /// process's ephemeral secret): rotating it makes every stored
    /// passphrase digest unmatchable and every authenticator secret
    /// unreadable, so every staff account then needs a reset.
    pub fn new(session_secret: &[u8], iterations: NonZeroU32) -> Self {
        let secret = hmac::Key::new(hmac::HMAC_SHA256, session_secret);
        let derive = |context: &[u8]| {
            let mut key = [0u8; 32];
            key.copy_from_slice(hmac::sign(&secret, context).as_ref());
            key
        };
        let cipher = |context: &[u8]| {
            LessSafeKey::new(
                UnboundKey::new(&AES_256_GCM, &derive(context)).expect("a 32-byte key is valid"),
            )
        };
        Self {
            passphrase_key: derive(PASSPHRASE_KEY_CONTEXT),
            authenticator_key: cipher(AUTHENTICATOR_KEY_CONTEXT),
            ticket_key: cipher(TICKET_KEY_CONTEXT),
            push_key: cipher(PUSH_KEY_CONTEXT),
            connection_key: hmac::Key::new(hmac::HMAC_SHA256, &derive(CONNECTION_KEY_CONTEXT)),
            iterations,
            hashing: Arc::new(Semaphore::new(hashing_permits())),
        }
    }

    /// The configured PBKDF2 iteration count.
    pub fn iterations(&self) -> NonZeroU32 {
        self.iterations
    }

    /// The digest of normalized words at `iterations`. Blocks the calling
    /// thread for one PBKDF2 run: requests use [`Self::digest_async`].
    pub fn digest_at(&self, words: &str, iterations: NonZeroU32) -> String {
        rules::passphrase_digest(&self.passphrase_key, words, iterations)
    }

    /// Normalized words as storage keeps them, at the configured cost
    /// (blocking).
    pub fn stored(&self, words: &str) -> StaffPassphrase {
        StaffPassphrase {
            digest: self.digest_at(words, self.iterations),
            iterations: self.iterations.get(),
        }
    }

    /// New words and their digest (blocking).
    pub fn issue(&self) -> IssuedPassphrase {
        let words = rules::generate_passphrase();
        IssuedPassphrase {
            stored: self.stored(&words),
            words,
        }
    }

    /// Whether normalized `words` are the account's (constant-time compare
    /// of the digest at the account's own iteration count). An account
    /// without words, or with an unusable count, matches nothing. Blocking.
    pub fn matches(&self, account: &StaffAccount, words: &str) -> bool {
        let (Some(stored), Some(iterations)) = (
            account.passphrase_digest.as_deref(),
            account.passphrase_iterations.and_then(stored_iterations),
        ) else {
            return false;
        };
        constant_time_eq(
            self.digest_at(words, iterations).as_bytes(),
            stored.as_bytes(),
        )
    }

    /// Runs `work` on the blocking pool, holding one of the hashing permits
    /// until it returns (also when the request that asked is dropped
    /// meanwhile, so the bound holds for the work, not for the waiting).
    async fn hashing<T: Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(&StaffCrypto) -> T + Send + 'static,
    ) -> ApiResult<T> {
        let permit = Arc::clone(&self.hashing)
            .acquire_owned()
            .await
            .map_err(|_| ApiError::internal())?;
        let crypto = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            work(&crypto)
        })
        .await
        .map_err(|error| {
            tracing::error!(%error, "a staff passphrase hashing task failed");
            ApiError::internal()
        })
    }

    /// [`Self::digest_at`] off the async workers.
    pub async fn digest_async(
        self: &Arc<Self>,
        words: &str,
        iterations: NonZeroU32,
    ) -> ApiResult<String> {
        let words = words.to_owned();
        self.hashing(move |crypto| crypto.digest_at(&words, iterations))
            .await
    }

    /// [`Self::issue`] off the async workers.
    pub async fn issue_async(self: &Arc<Self>) -> ApiResult<IssuedPassphrase> {
        self.hashing(StaffCrypto::issue).await
    }

    /// [`Self::matches`] off the async workers.
    pub async fn matches_async(
        self: &Arc<Self>,
        account: &StaffAccount,
        words: &str,
    ) -> ApiResult<bool> {
        let account = account.clone();
        let words = words.to_owned();
        self.hashing(move |crypto| crypto.matches(&account, &words))
            .await
    }
}

/// Why issuing words failed.
#[derive(Debug)]
pub enum IssueError {
    /// The write refused for a reason of its own (login id taken, last
    /// admin, not found, …).
    Storage(StorageError),
    /// The digest could not be computed.
    Hashing,
    /// Every generated set of words was already another account's.
    Exhausted,
}

impl From<IssueError> for ApiError {
    fn from(error: IssueError) -> Self {
        match error {
            IssueError::Storage(error) => error.into(),
            IssueError::Hashing | IssueError::Exhausted => ApiError::internal(),
        }
    }
}

/// Generates enrollment words and hands their digest to `store` (create or
/// reset). When `store` answers that another account holds that digest,
/// other words are generated, up to [`ISSUE_TRIES`] times. Returns the clear
/// words that were stored (to be shown once, and never logged) with what
/// `store` returned.
pub async fn issue_passphrase<T, F, Fut>(
    crypto: &Arc<StaffCrypto>,
    mut store: F,
) -> Result<(String, T), IssueError>
where
    F: FnMut(StaffPassphrase) -> Fut,
    Fut: Future<Output = StorageResult<T>>,
{
    for _ in 0..ISSUE_TRIES {
        let issued = crypto
            .issue_async()
            .await
            .map_err(|_| IssueError::Hashing)?;
        match store(issued.stored).await {
            Ok(value) => return Ok((issued.words, value)),
            Err(StorageError::PassphraseTaken) => {}
            Err(error) => return Err(IssueError::Storage(error)),
        }
    }
    tracing::error!(
        tries = ISSUE_TRIES,
        "every generated staff passphrase was already taken"
    );
    Err(IssueError::Exhausted)
}

/// Whether `account` may sign in or stay signed in, on this server: ACTIVE,
/// and in production not a development account. The start-up sweep
/// ([`prepare_accounts`]) is not enough for the second part: a development
/// process pointed at the production database (a bare `hz-server` in the
/// service folder, say) creates the development accounts while production is
/// running, so production refuses them at every sign-in and every request.
pub fn may_sign_in(account: &StaffAccount, production: bool) -> bool {
    account.is_active() && !(production && account.dev_seeded)
}

/// Whether signing in with `account` takes a code after the words: every
/// account but a development one, whose words are public and which
/// production refuses anyway.
pub fn needs_code(account: &StaffAccount) -> bool {
    !account.dev_seeded
}

/// How long a staff console may be left alone before it locks
/// (`staffIdleLockMinutes`), read live.
pub fn idle_lock(settings: &SharedSettings) -> Duration {
    let minutes = match settings.read() {
        Ok(guard) => guard.staff_idle_lock_minutes,
        Err(poisoned) => poisoned.into_inner().staff_idle_lock_minutes,
    };
    Duration::minutes(i64::from(minutes))
}

/// Start-up account checks over an already-migrated engine.
///
/// - Development: creates the missing [`DEV_ACCOUNTS`] (`dev_seeded`,
///   ACTIVE, no expiry) and refreshes the public words of existing ones,
///   storing their digest again when the staff key or cost changed (a
///   process without `HZ_SESSION_SECRET` has another key at every start).
/// - Production: disables every ACTIVE development account and erases the
///   public words of every development account (their tokens die; enabling
///   one later needs a reset first), and warns when no ACTIVE ADMIN account
///   holds working three-word credentials.
pub async fn prepare_accounts(
    storage: &dyn StorageEngine,
    config: &ServerConfig,
    crypto: &StaffCrypto,
    now: DateTime<Utc>,
) -> StorageResult<()> {
    if config.env.is_production() {
        for account in storage.disable_dev_staff_accounts(now).await? {
            tracing::warn!(
                account = %account.id,
                "a development staff account was disabled: its three-word passphrase is public"
            );
        }
        let accounts = storage.list_staff_accounts().await?;
        if !accounts
            .iter()
            .any(|a| a.is_active() && a.role == StaffRole::Admin && a.has_credential(now))
        {
            tracing::warn!(
                "no ACTIVE ADMIN staff account holds a working three-word passphrase: issue words with `hz-server staff add <loginId> --role admin` or `hz-server staff reset <loginId>` (Windows service: add --env-file <hz-server.env>)"
            );
        }
        return Ok(());
    }
    for (login_id, role, display_name, words) in DEV_ACCOUNTS {
        let stored = crypto.stored(words);
        match storage.find_staff_account_by_login(login_id).await? {
            // An account that was reset or rotated is no longer a development
            // account and keeps its own words.
            Some(account) if account.dev_seeded => {
                let new_digest =
                    account.passphrase_digest.as_deref() != Some(stored.digest.as_str());
                if storage
                    .refresh_dev_staff_passphrase(&account.id, stored, now)
                    .await?
                    && new_digest
                {
                    tracing::info!(
                        account = %account.id,
                        "stored the public passphrase of a DEVELOPMENT staff account again (the staff key or cost changed)"
                    );
                }
            }
            Some(_) => {}
            None => {
                let created = storage
                    .create_staff_account(
                        NewStaffAccount {
                            login_id: login_id.to_owned(),
                            display_name: display_name.to_owned(),
                            role,
                            passphrase: stored,
                            enrollment_expires_at: None,
                            dev_seeded: true,
                        },
                        None,
                        now,
                    )
                    .await;
                match created {
                    Ok(account) => tracing::info!(
                        account = %account.id,
                        role = role.as_str(),
                        "created a DEVELOPMENT staff account with its public three-word passphrase (disabled at a production start)"
                    ),
                    // Another instance created it first, or another account
                    // already holds these words.
                    Err(StorageError::LoginIdTaken | StorageError::PassphraseTaken) => {}
                    Err(error) => return Err(error),
                }
            }
        }
    }
    Ok(())
}

/// The account that holds these normalized three words. Normally exactly one
/// PBKDF2 run: the other counts are tried only when nothing matches at the
/// configured one and other counts exist among the accounts.
async fn find_by_words(state: &AppState, words: &str) -> ApiResult<Option<StaffAccount>> {
    let crypto = &state.staff_crypto;
    let configured = crypto.iterations();
    let digest = crypto.digest_async(words, configured).await?;
    if let Some(account) = state
        .storage
        .find_staff_account_by_passphrase(&digest)
        .await?
    {
        return Ok(Some(account));
    }
    let others: Vec<NonZeroU32> = state
        .storage
        .list_staff_passphrase_iterations()
        .await?
        .into_iter()
        .rev()
        .filter_map(stored_iterations)
        .filter(|count| *count != configured)
        .collect();
    if others.len() > OTHER_COUNTS_TRIED {
        tracing::warn!(
            counts = others.len(),
            tried = OTHER_COUNTS_TRIED,
            "staff passphrase digests exist at more iteration counts than a sign-in tries"
        );
    }
    for count in others.into_iter().take(OTHER_COUNTS_TRIED) {
        let older = crypto.digest_async(words, count).await?;
        if let Some(account) = state
            .storage
            .find_staff_account_by_passphrase(&older)
            .await?
        {
            return Ok(Some(account));
        }
    }
    Ok(None)
}

/// Authenticates the three words of a staff sign-in after the caller's rate
/// limit (`POST /admin/login`). The code of the authenticator app is the
/// next step ([`authenticator`]).
///
/// The words are normalized and the account is looked up by their digest
/// ([`find_by_words`]). Words that find nobody count against nobody: there
/// is no login id, so a stranger cannot aim at an account, and such guesses
/// are held back by the per-address limiter and the hashing permits alone.
/// Unknown words, a disabled account and in production a development account
/// all answer `INVALID_CREDENTIALS`; unused initial or reset words past
/// `enrollment_expires_at` answer `ENROLLMENT_EXPIRED` (an admin or the
/// server console issues new ones). When the stored digest used an older
/// PBKDF2 iteration count, an upgraded digest at the configured count is
/// returned alongside the account for `record_staff_login_success` to store.
pub async fn authenticate_passphrase(
    state: &AppState,
    typed: &str,
) -> ApiResult<(StaffAccount, Option<StaffPassphrase>)> {
    let refused = || ApiError::new(ErrorCode::InvalidCredentials);
    let Some(words) = normalize_passphrase(typed) else {
        return Err(refused());
    };
    let Some(account) = find_by_words(state, &words).await? else {
        return Err(refused());
    };
    if !may_sign_in(&account, state.config.env.is_production()) {
        return Err(refused());
    }
    if account.words_expired(state.now()) {
        return Err(ErrorCode::EnrollmentExpired.into());
    }
    let configured = state.staff_crypto.iterations();
    let upgraded = if account.passphrase_iterations != Some(i64::from(configured.get())) {
        Some(StaffPassphrase {
            digest: state.staff_crypto.digest_async(&words, configured).await?,
            iterations: configured.get(),
        })
    } else {
        None
    };
    Ok((account, upgraded))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    const SECRET: &[u8] = b"46hz-test-only-session-secret-000000001";

    fn crypto(secret: &[u8]) -> StaffCrypto {
        StaffCrypto::new(secret, NonZeroU32::new(1_000).unwrap())
    }

    fn account(
        status: hz_core::StaffAccountStatus,
        dev_seeded: bool,
        passphrase: Option<StaffPassphrase>,
    ) -> StaffAccount {
        let now = chrono::Utc::now();
        StaffAccount {
            id: "acct-1".into(),
            login_id: "admin".into(),
            display_name: "Dev admin".into(),
            role: StaffRole::Admin,
            status,
            passphrase_iterations: passphrase.as_ref().map(|p| i64::from(p.iterations)),
            passphrase_digest: passphrase.map(|p| p.digest),
            enrollment_expires_at: Some(now + Duration::days(7)),
            credential_version: 1,
            dev_seeded,
            created_at: now,
            updated_at: now,
            last_login_at: None,
            created_by: None,
            is_representative: false,
            authenticator: None,
        }
    }

    #[test]
    fn digests_are_keyed_by_the_session_secret_at_the_configured_cost() {
        let staff = crypto(SECRET);
        let stored = staff.stored("abacus river stone");
        assert_eq!(stored.iterations, 1_000);
        assert_eq!(stored.digest.len(), 64);
        assert_eq!(stored, staff.stored("abacus river stone"), "deterministic");
        assert_eq!(
            stored.digest,
            staff.digest_at("abacus river stone", NonZeroU32::new(1_000).unwrap())
        );
        assert_ne!(
            stored.digest,
            staff.digest_at("abacus river stone", NonZeroU32::new(500).unwrap())
        );
        assert_ne!(
            stored.digest,
            crypto(b"another-session-secret-0000000000000000")
                .stored("abacus river stone")
                .digest,
            "a rotated HZ_SESSION_SECRET matches nothing"
        );
        // The staff key is its own derivation: neither the raw secret nor
        // another key context gives the digest.
        for wrong_key in [
            SECRET.to_vec(),
            hmac::sign(
                &hmac::Key::new(hmac::HMAC_SHA256, SECRET),
                b"46hz-passkey-challenge-key\0",
            )
            .as_ref()
            .to_vec(),
        ] {
            assert_ne!(
                stored.digest,
                rules::passphrase_digest(
                    &wrong_key,
                    "abacus river stone",
                    NonZeroU32::new(1_000).unwrap()
                )
            );
        }
        let derived = hmac::sign(
            &hmac::Key::new(hmac::HMAC_SHA256, SECRET),
            b"46hz-staff-passphrase-key\0",
        );
        assert_eq!(
            stored.digest,
            rules::passphrase_digest(
                derived.as_ref(),
                "abacus river stone",
                NonZeroU32::new(1_000).unwrap()
            )
        );
    }

    #[test]
    fn issued_words_come_with_their_digest_and_never_print() {
        let staff = crypto(SECRET);
        let issued = staff.issue();
        assert_eq!(
            normalize_passphrase(&issued.words).as_deref(),
            Some(issued.words.as_str())
        );
        assert_eq!(issued.stored, staff.stored(&issued.words));
        assert_ne!(issued.words, staff.issue().words);
        let printed = format!("{issued:?}");
        assert!(
            printed.contains("IssuedPassphrase") && printed.contains("<redacted>"),
            "{printed}"
        );
        assert!(!printed.contains(&issued.words), "{printed}");
        assert!(!printed.contains(&issued.stored.digest), "{printed}");
    }

    #[test]
    fn words_match_an_account_at_its_own_cost() {
        use hz_core::StaffAccountStatus::Active;
        let staff = crypto(SECRET);
        let current = account(Active, false, Some(staff.stored("abacus river stone")));
        assert!(staff.matches(&current, "abacus river stone"));
        assert!(!staff.matches(&current, "abacus river stony"));
        // Stored at another count: compared at that count.
        let older = account(
            Active,
            false,
            Some(StaffPassphrase {
                digest: staff.digest_at("abacus river stone", NonZeroU32::new(500).unwrap()),
                iterations: 500,
            }),
        );
        assert!(staff.matches(&older, "abacus river stone"));
        // No words, or an unusable count: nothing matches.
        assert!(!staff.matches(&account(Active, false, None), "abacus river stone"));
        let mut corrupt = current.clone();
        corrupt.passphrase_iterations = Some(0);
        assert!(!staff.matches(&corrupt, "abacus river stone"));
        corrupt.passphrase_iterations = Some(i64::MAX);
        assert!(!staff.matches(&corrupt, "abacus river stone"));
    }

    /// The development words can never be issued to a real account: at
    /// least one word of each is not on the list.
    #[test]
    fn development_words_are_canonical_and_cannot_be_generated() {
        let list = hz_core::staff::passphrase_words();
        let mut seen = std::collections::HashSet::new();
        for (login_id, _, _, words) in DEV_ACCOUNTS {
            assert_eq!(
                normalize_passphrase(words).as_deref(),
                Some(words),
                "{login_id}"
            );
            assert!(
                words
                    .split(' ')
                    .any(|word| list.binary_search(&word).is_err()),
                "{words} could be generated"
            );
            assert!(seen.insert(words), "two accounts with the same words");
            assert_eq!(
                hz_core::staff::normalize_login_id(login_id).as_deref(),
                Some(login_id)
            );
        }
    }

    #[tokio::test]
    async fn request_hashing_runs_off_the_async_workers_behind_the_permits() {
        for (cores, expected) in [(0, 1), (1, 1), (2, 1), (3, 1), (4, 2), (8, 4)] {
            assert_eq!(hashing_permits_for(cores), expected, "{cores} cores");
        }
        let permits = hashing_permits();
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        assert_eq!(
            permits,
            hashing_permits_for(cores),
            "{permits} of {cores} cores"
        );
        let staff = Arc::new(crypto(SECRET));
        assert_eq!(staff.hashing.available_permits(), permits);

        let digest = staff
            .digest_async("abacus river stone", staff.iterations())
            .await
            .unwrap();
        assert_eq!(digest, staff.stored("abacus river stone").digest);
        let issued = staff.issue_async().await.unwrap();
        assert_eq!(issued.stored, staff.stored(&issued.words));
        let holder = account(
            hz_core::StaffAccountStatus::Active,
            false,
            Some(issued.stored.clone()),
        );
        assert!(staff.matches_async(&holder, &issued.words).await.unwrap());
        assert!(
            !staff
                .matches_async(&holder, "abacus river stone")
                .await
                .unwrap()
        );
        assert_eq!(
            staff.hashing.available_permits(),
            permits,
            "every permit came back"
        );

        // The work runs on the blocking pool, not on the caller's thread.
        let caller = std::thread::current().id();
        let worker = staff.hashing(|_| std::thread::current().id()).await;
        assert_ne!(worker.unwrap(), caller);

        // With every permit taken a digest waits instead of taking a core.
        let held = Arc::clone(&staff.hashing)
            .acquire_many_owned(u32::try_from(permits).unwrap())
            .await
            .unwrap();
        let waiting = tokio::time::timeout(
            std::time::Duration::from_millis(100),
            staff.digest_async("abacus river stone", staff.iterations()),
        )
        .await;
        assert!(waiting.is_err(), "no permit, no hashing");
        drop(held);
        assert!(
            staff
                .digest_async("abacus river stone", staff.iterations())
                .await
                .is_ok()
        );
    }

    /// A digest that is already another account's: other words are
    /// generated, a few times at most.
    #[tokio::test]
    async fn issuing_tries_other_words_when_the_digest_is_taken() {
        let staff = Arc::new(crypto(SECRET));
        let calls = Cell::new(0usize);
        let offered = std::cell::RefCell::new(Vec::new());
        let (words, stored) = issue_passphrase(&staff, |passphrase| {
            calls.set(calls.get() + 1);
            offered.borrow_mut().push(passphrase.clone());
            let taken = calls.get() <= 2;
            async move {
                if taken {
                    Err(StorageError::PassphraseTaken)
                } else {
                    Ok(passphrase)
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(calls.get(), 3, "two collisions, then stored");
        assert_eq!(
            stored,
            staff.stored(&words),
            "the words returned are the ones stored"
        );
        let offered = offered.into_inner();
        assert_ne!(offered[0], offered[1]);
        assert_ne!(offered[1], offered[2]);

        // Another refusal is passed on at once.
        calls.set(0);
        let refused = issue_passphrase(&staff, |_| {
            calls.set(calls.get() + 1);
            async { Err::<(), _>(StorageError::LoginIdTaken) }
        })
        .await;
        assert!(matches!(
            refused,
            Err(IssueError::Storage(StorageError::LoginIdTaken))
        ));
        assert_eq!(calls.get(), 1);
        assert_eq!(
            ApiError::from(refused.unwrap_err()).code,
            ErrorCode::LoginIdTaken
        );

        // It gives up instead of looping.
        calls.set(0);
        let exhausted = issue_passphrase(&staff, |_| {
            calls.set(calls.get() + 1);
            async { Err::<(), _>(StorageError::PassphraseTaken) }
        })
        .await;
        assert!(matches!(exhausted, Err(IssueError::Exhausted)));
        assert_eq!(calls.get(), ISSUE_TRIES);
        assert_eq!(
            ApiError::from(exhausted.unwrap_err()).code,
            ErrorCode::Internal
        );
    }

    #[test]
    fn production_never_signs_a_development_account_in() {
        use hz_core::StaffAccountStatus::{Active, Disabled};
        assert!(may_sign_in(&account(Active, false, None), true));
        assert!(may_sign_in(&account(Active, false, None), false));
        assert!(
            may_sign_in(&account(Active, true, None), false),
            "development"
        );
        assert!(
            !may_sign_in(&account(Active, true, None), true),
            "production"
        );
        assert!(!may_sign_in(&account(Disabled, false, None), false));
        assert!(!may_sign_in(&account(Disabled, false, None), true));
    }

    #[tokio::test]
    async fn development_starts_re_arm_the_public_words_and_follow_the_key() {
        let app = crate::testing::TestApp::builder().build().await;
        let t0 = app.now();
        let admin_t0 = app
            .storage()
            .find_staff_account_by_login("admin")
            .await
            .unwrap()
            .unwrap();
        assert!(admin_t0.dev_seeded);
        assert_eq!(admin_t0.enrollment_expires_at, None);
        assert!(app.state.staff_crypto.matches(&admin_t0, "local dev admin"));

        // A later start with the same key keeps the dev words working with no
        // expiry and no session revocation.
        let t1 = t0 + Duration::days(30);
        prepare_accounts(
            app.storage(),
            &app.state.config,
            &app.state.staff_crypto,
            t1,
        )
        .await
        .unwrap();
        let admin_same = app
            .storage()
            .find_staff_account_by_login("admin")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(admin_same.enrollment_expires_at, None);
        assert_eq!(admin_same.passphrase_digest, admin_t0.passphrase_digest);
        assert_eq!(
            admin_same.credential_version, admin_t0.credential_version,
            "no session ends"
        );
        assert!(admin_same.has_credential(t1));

        // Rotated key: the digest follows the new key.
        let t2 = t1 + Duration::minutes(10);
        let rotated = crypto(b"rotated-session-secret-0000000000000000");
        prepare_accounts(app.storage(), &app.state.config, &rotated, t2)
            .await
            .unwrap();
        let admin_rotated = app
            .storage()
            .find_staff_account_by_login("admin")
            .await
            .unwrap()
            .unwrap();
        assert!(rotated.matches(&admin_rotated, "local dev admin"));
        assert!(
            !app.state
                .staff_crypto
                .matches(&admin_rotated, "local dev admin")
        );
        assert_eq!(admin_rotated.enrollment_expires_at, None);
        app.close().await;
    }
}
