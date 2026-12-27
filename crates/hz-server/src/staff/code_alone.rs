//! Signing in with the six digits of an authenticator app alone
//! (`staffCodeAlone`, `POST /admin/login/code` without a ticket): no login id
//! and no words, from any browser. The account is the one whose app shows the
//! code.
//!
//! So a guess hits when it is anybody's code, and the more staff there are
//! the likelier that is: with N accounts about 2 N in a million (see
//! [`totp::matching_step_alone`]). What keeps guessing out is that a
//! connection gets very few wrong codes ([`StaffCodeLimits`], counted by
//! storage over `staffCodeBanDays`):
//!
//! - `staffCodeBanDevice` in a row on one browser, wherever it is;
//! - `staffCodeBanAddress` from one address, on browsers nobody signed in on
//!   lately;
//! - `staffCodeBanTotal` of those from everywhere together, which is what a
//!   great many addresses run into, and what the whole risk comes down to
//!   ([`yearly_chance`]).
//!
//! Beyond that the connection is banned: its codes are refused unseen
//! (`401 STAFF_WORDS_REQUIRED`) until somebody signs in there with the three
//! words as well. A browser staff signed in on lately does not notice what
//! strangers do, not even on its own network. What is mistyped on it counts for
//! the person who signs in there next; whoever collects `staffCodeBanTotal` of
//! those loses that privilege for a while.
//!
//! **No free guesses.** A try is counted before its code is looked at and
//! taken back when it was right, so neither requests that arrive together nor
//! a connection dropped in between gets one. A code that two apps show signs
//! nobody in and is used up for both, unless one of the two signed in on this
//! very browser: otherwise somebody could tell from their own code being
//! refused that a colleague's is the same, and then use it.
//!
//! **What is kept.** A browser is recognised by a random id in a cookie of
//! its own (HttpOnly, SameSite=Strict), a new one at every sign-in, so that a
//! copy of it is soon worth nothing; an address by its IPv4 address or IPv6
//! /48. Storage only gets keyed digests of both
//! ([`StaffCrypto::connection_digest`]), for `staffCodeBanDays`. Browsers are
//! remembered whether or not the code signs in alone: the sign-in with the
//! three words has a limit of requests as well, which a known browser does not
//! share with its network.

use axum::http::{HeaderMap, HeaderValue};
use chrono::{DateTime, Duration, Utc};
use hz_core::EditableSystemSettings;
use hz_core::ErrorCode;
use hz_core::totp;
use hz_storage::{StaffAccount, StaffCodeLimits, StaffCodeTry};
use ring::hmac;
use tokio::sync::Mutex;

use super::authenticator::registered_app;
use super::{StaffCrypto, may_sign_in, needs_code};
use crate::api::admin::StaffCodeAlone;
use crate::client_ip::ClientIp;
use crate::cookies::{CookieOptions, SameSite, build_cookie, get_cookie};
use crate::error::{ApiError, ApiResult};
use crate::rate_limit::{RateRule, keys};
use crate::secrets::random_bytes;
use crate::state::AppState;

/// The browser's id, plain-http name.
const DEVICE_COOKIE: &str = "46hz_staff_device";
/// Its name whenever cookies are `Secure` (production).
const HOST_DEVICE_COOKIE: &str = "__Host-46hz_staff_device";
/// Bytes of the id; it is written in lower-case hex.
const DEVICE_ID_LEN: usize = 16;
/// As long as browsers keep a cookie at most (400 days).
const DEVICE_MAX_AGE_SECONDS: i64 = 400 * 24 * 60 * 60;

/// What one address may ask on browsers nobody signed in on lately, as a
/// multiple of the `adminLogin` rule: the end of a flood. A known browser has
/// as much of its own, so nobody on the same network can use it up for it.
const TIMES_THE_LOGIN_LIMIT: u32 = 60;

/// One try after the other in this process: a try counts until it was judged,
/// and people who sign in at the same moment must not run into each other's.
/// (With several servers on one database that can happen, for milliseconds. No
/// guess goes uncounted by it: storage counts one after the other.)
static TURN: Mutex<()> = Mutex::const_new(());

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl StaffCrypto {
    /// What storage recognises a browser or an address by.
    fn connection_digest(&self, kind: &str, value: &str) -> String {
        let mut context = hmac::Context::with_key(&self.connection_key);
        for part in [kind, "\0", value] {
            context.update(part.as_bytes());
        }
        hex(context.sign().as_ref())
    }
}

/// The connection a sign-in comes from.
#[derive(Clone)]
pub struct Caller {
    /// The browser's id: the one it brought, or a new one.
    device: String,
    brought_one: bool,
    who: StaffCodeTry,
    secure: bool,
}

impl std::fmt::Debug for Caller {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Caller").finish_non_exhaustive()
    }
}

/// A new id for a browser.
fn new_device() -> String {
    hex(&random_bytes::<DEVICE_ID_LEN>())
}

impl Caller {
    /// `secure`: cookies of this request are `Secure`. Only then the plain
    /// name does not count, which a neighbouring host could set.
    pub fn of(state: &AppState, headers: &HeaderMap, client: &ClientIp, secure: bool) -> Self {
        let brought = get_cookie(headers, cookie_name(secure)).filter(|id| {
            id.len() == 2 * DEVICE_ID_LEN
                && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        });
        let brought_one = brought.is_some();
        let device = brought.unwrap_or_else(new_device);
        let address = client.aggregate_key().unwrap_or_else(|| client.key());
        let who = StaffCodeTry {
            device_id: state.staff_crypto.connection_digest("device", &device),
            address_id: state.staff_crypto.connection_digest("address", &address),
        };
        Self {
            device,
            brought_one,
            who,
            secure,
        }
    }

    /// The digests storage knows this connection by.
    pub fn who(&self) -> &StaffCodeTry {
        &self.who
    }

    /// The cookie that lets a browser without one be recognised again. (One
    /// that has an id keeps it: this answer may arrive after that of a sign-in
    /// that gave it a new one.)
    pub fn first_cookie(&self) -> Option<HeaderValue> {
        (!self.brought_one).then(|| device_cookie(&self.device, self.secure))
    }

    /// Who signed in on this browser last, if that was lately.
    pub async fn staff_here(&self, state: &AppState) -> ApiResult<Option<String>> {
        if !self.brought_one {
            return Ok(None);
        }
        let since = limits(&state.settings(), state.now()).since;
        let device = &self.who.device_id;
        Ok(state.storage.staff_browser_account(device, since).await?)
    }
}

fn cookie_name(secure: bool) -> &'static str {
    if secure {
        HOST_DEVICE_COOKIE
    } else {
        DEVICE_COOKIE
    }
}

fn device_cookie(device: &str, secure: bool) -> HeaderValue {
    let options = CookieOptions {
        http_only: true,
        same_site: SameSite::Strict,
        max_age: DEVICE_MAX_AGE_SECONDS,
        secure,
    };
    let mut cookie = build_cookie(cookie_name(secure), device, options);
    cookie.set_sensitive(true);
    cookie
}

pub fn limits(settings: &EditableSystemSettings, now: DateTime<Utc>) -> StaffCodeLimits {
    StaffCodeLimits {
        device: settings.staff_code_ban_device,
        address: settings.staff_code_ban_address,
        total: settings.staff_code_ban_total,
        since: now - Duration::days(settings.staff_code_ban_days.into()),
    }
}

/// The accounts that may sign in with a code.
async fn accounts_with_app(state: &AppState) -> ApiResult<Vec<StaffAccount>> {
    let production = state.config.env.is_production();
    let mut accounts = state.storage.list_staff_accounts().await?;
    accounts.retain(|a| may_sign_in(a, production) && needs_code(a) && a.authenticator.is_some());
    Ok(accounts)
}

/// How many codes of one account count at a moment, on average: the current one
/// and the one before it, and the next one for its last seconds.
const CODES_AT_A_TIME: f64 = 2.0 + totp::HURRY_SECONDS as f64 / totp::STEP_SECONDS as f64;

/// How likely a stranger who never stops guessing hits a code within a year (0
/// to 1): `staffCodeBanTotal` guesses are to be had in `staffCodeBanDays`. A
/// staff member has as many again on browsers of their own, and what colleagues
/// they share a browser with are charged for.
pub fn yearly_chance(settings: &EditableSystemSettings, accounts: usize) -> f64 {
    let accounts = u32::try_from(accounts).unwrap_or(u32::MAX);
    let hit = (CODES_AT_A_TIME * f64::from(accounts) / 1_000_000.0).min(1.0);
    let guesses = f64::from(settings.staff_code_ban_total) * 365.0
        / f64::from(settings.staff_code_ban_days.max(1));
    1.0 - (1.0 - hit).powf(guesses)
}

/// [`yearly_chance`] with the accounts there are now, and how many those are.
pub async fn risk(state: &AppState) -> ApiResult<(usize, f64)> {
    let accounts = accounts_with_app(state).await?.len();
    Ok((accounts, yearly_chance(&state.settings(), accounts)))
}

/// What the sign-in page offers this connection.
pub async fn offer(state: &AppState, caller: &Caller) -> ApiResult<StaffCodeAlone> {
    let settings = state.settings();
    if !settings.staff_code_alone || accounts_with_app(state).await?.is_empty() {
        return Ok(StaffCodeAlone::Off);
    }
    let limits = limits(&settings, state.now());
    Ok(
        match state.storage.staff_code_ban(&caller.who, limits).await? {
            None => StaffCodeAlone::Open,
            Some(_) => StaffCodeAlone::WordsFirst,
        },
    )
}

/// Whose code `typed` is now.
enum Match {
    One(Box<StaffAccount>, i64),
    /// It was used already.
    Used,
    /// The apps of several accounts show the same digits right now. The steps
    /// not used yet are given: they must not work any more.
    Several(Vec<(StaffAccount, i64)>),
    Nobody,
}

/// `own`: who signed in on this browser before.
fn match_code(
    state: &AppState,
    accounts: Vec<StaffAccount>,
    own: &[String],
    typed: &str,
    now: DateTime<Utc>,
) -> Match {
    let (mut fresh, mut used) = (Vec::new(), 0);
    for account in accounts {
        // One whose secret does not open is logged there; it must not keep
        // everybody else out.
        let Ok(Some((secret, last_step))) = registered_app(state, &account) else {
            continue;
        };
        match totp::matching_step_alone(&secret, typed, now) {
            Some(step) if step > last_step => fresh.push((account, step)),
            Some(_) => used += 1,
            None => {}
        }
    }
    // Whoever uses this browser typed their own code, whoever else has it too.
    let of_browser = |(account, _): &(StaffAccount, i64)| own.contains(&account.id);
    if fresh.iter().filter(|hit| of_browser(hit)).count() == 1 {
        fresh.retain(of_browser);
        used = 0;
    }
    match (fresh.len(), used) {
        (0, 0) => Match::Nobody,
        (0, _) => Match::Used,
        (1, 0) => {
            let (account, step) = fresh.remove(0);
            Match::One(Box::new(account), step)
        }
        _ => Match::Several(fresh),
    }
}

/// The account whose app shows `typed` now, and the step of that code for
/// storage to use up.
pub async fn account_of_code(
    state: &AppState,
    caller: &Caller,
    client: &ClientIp,
    typed: &str,
) -> ApiResult<(StaffAccount, i64)> {
    let settings = state.settings();
    let words_first = || ApiError::from(ErrorCode::StaffWordsRequired);
    let wrong = || ApiError::from(ErrorCode::StaffCodeInvalid);
    let (max, window) = RateRule::AdminLogin.limits(&settings);
    let (key, max) = (
        keys::staff_code_alone,
        max.saturating_mul(TIMES_THE_LOGIN_LIMIT),
    );
    let calls = match caller.staff_here(state).await? {
        Some(account) => {
            let key = key(&keys::staff_browser(&account));
            state.rate_limiter.check(&key, max, window)
        }
        None => state.rate_limiter.check_client(key, client, max, window),
    };
    if !calls.allowed {
        return Err(ApiError::rate_limited(calls.retry_after_secs()));
    }
    if !settings.staff_code_alone {
        return Err(words_first());
    }
    let (storage, who) = (&state.storage, &caller.who);
    let _turn = TURN.lock().await;
    let now = state.now();
    let limits = limits(&settings, now);
    // Whoever is banned is refused here, without a write.
    if storage.staff_code_ban(who, limits).await?.is_some() {
        return Err(words_first());
    }
    if totp::normalize_code(typed).is_none() {
        // Not six digits: a slip of the hand, no guess.
        return Err(wrong());
    }
    let Ok(this_try) = storage.begin_staff_code_try(who, limits, now).await? else {
        return Err(words_first());
    };
    let accounts = accounts_with_app(state).await?;
    match match_code(state, accounts, &this_try.accounts, typed, now) {
        Match::One(account, step) => {
            storage.take_back_staff_code_try(&this_try.id).await?;
            Ok((*account, step))
        }
        Match::Used => {
            storage.take_back_staff_code_try(&this_try.id).await?;
            Err(wrong())
        }
        // Nobody guessed. The next code tells them apart.
        Match::Several(hits) => {
            for (account, step) in hits {
                storage
                    .use_staff_code(&account.id, account.credential_version, step)
                    .await?;
            }
            storage.take_back_staff_code_try(&this_try.id).await?;
            Err(wrong())
        }
        // It stays counted. Was it the last one?
        Match::Nobody => Err(match storage.staff_code_ban(who, limits).await? {
            Some(ban) => {
                tracing::warn!(
                    ?ban,
                    "too many wrong codes at the staff sign-in: the three words are asked for first"
                );
                words_first()
            }
            None => wrong(),
        }),
    }
}

/// `account` signed in on this browser, whichever way: it is known from now
/// on. The cookie it is recognised by next time, which is a new one. Failing
/// to remember it undoes no sign-in.
pub async fn remember(
    state: &AppState,
    caller: &Caller,
    account: &StaffAccount,
) -> Option<HeaderValue> {
    let (now, next) = (state.now(), new_device());
    let next_id = state.staff_crypto.connection_digest("device", &next);
    let limits = limits(&state.settings(), now);
    let remembered = state
        .storage
        .staff_signed_in_on(&caller.who.device_id, &next_id, &account.id, limits, now)
        .await;
    match remembered {
        Ok(()) => Some(device_cookie(&next, caller.secure)),
        Err(error) => {
            tracing::warn!(%error, "the browser of a staff sign-in could not be remembered");
            None
        }
    }
}
