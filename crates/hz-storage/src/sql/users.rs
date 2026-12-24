//! Pillar A — anonymous users, hashed credentials, preferences and suspension.
//! No network origin is kept on a user: origins are sealed per letter and
//! reply (`origin_records`, see `origins.rs`).

use chrono::{DateTime, Utc};
use hz_core::moderation::{TRUST_DEFAULT, action, reason, troubling_reason};
use hz_core::{
    DEBUG_LOCALE, ModerationTargetType, StaffActor, User, is_supported_locale, is_supported_theme,
    is_valid_consent_version, new_id,
};

use super::origins::{
    escalate_user_origins_tx, latest_for_user, summary_columns, summary_from_row,
};
use super::sessions::{delete_user_sessions, insert_session};
use super::{
    Audit, AuditActor, Conn, Dialect, RowExt, SqlStorage, USER_COLS, clean_reason, fetch_user,
    insert_event, limit_or, ms, trunc, user_from_row,
};
use crate::engine::{AdminUserRow, NewUser, PreferencesPatch, SessionClient, UserActivityCounts};
use crate::error::{StorageError, StorageResult};

/// Handle collisions are retried this many times before giving up.
const MAX_HANDLE_ATTEMPTS: usize = 16;
const DEFAULT_USER_LIST: u32 = 80;
const MAX_USER_LIST: u32 = 500;

pub(super) const SUSPENDED: &str = "SUSPENDED";
pub(super) const ACTIVE: &str = "ACTIVE";
const ROTATED: &str = "ROTATED";

fn validate_language(language: &str) -> StorageResult<()> {
    if is_supported_locale(language) || language == DEBUG_LOCALE {
        Ok(())
    } else {
        Err(StorageError::validation("language", "unsupported_locale"))
    }
}

fn validate_theme(theme: &str) -> StorageResult<()> {
    if is_supported_theme(theme) {
        Ok(())
    } else {
        Err(StorageError::validation(
            "themePreference",
            "unsupported_theme",
        ))
    }
}

/// A consent, when one is given, names a well-formed wording version.
fn validate_consent_version(version: Option<&str>) -> StorageResult<()> {
    match version {
        Some(version) if !is_valid_consent_version(version) => {
            Err(StorageError::validation("consentVersion", "invalid"))
        }
        _ => Ok(()),
    }
}

fn non_empty(value: &str) -> Option<&str> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then_some(trimmed)
}

/// `LIKE` pattern (escape `!`) of a handle that contains `text`, in upper case.
fn contains_pattern(text: &str) -> String {
    let mut pattern = String::from("%");
    for c in text.to_uppercase().chars() {
        if matches!(c, '%' | '_' | '!') {
            pattern.push('!');
        }
        pattern.push(c);
    }
    pattern.push('%');
    pattern
}

impl SqlStorage {
    /// Inserts a user (plus its first device session when the input carries
    /// a session digest), drawing handles from `next_handle` until one is free.
    pub(crate) async fn insert_user(
        &self,
        new: NewUser,
        client: SessionClient,
        now: DateTime<Utc>,
        next_handle: &mut (dyn FnMut() -> String + Send),
    ) -> StorageResult<User> {
        validate_language(&new.language)?;
        validate_theme(&new.theme_preference)?;
        validate_consent_version(new.consent_version.as_deref())?;
        let mut w = self.begin_write("create_user").await?;
        let result = insert_user_tx(w.conn(), &new, client, now, next_handle).await;
        w.finish(result).await
    }

    pub(super) async fn get_user_impl(&self, user_id: &str) -> StorageResult<Option<User>> {
        let mut conn = self.pool.acquire().await?;
        fetch_user(&mut conn, self.dialect, user_id, false).await
    }

    pub(super) async fn find_user_by(
        &self,
        column: &'static str,
        hash: &str,
    ) -> StorageResult<Option<User>> {
        if hash.trim().is_empty() {
            return Ok(None);
        }
        let sql = format!("SELECT {USER_COLS} FROM users u WHERE u.{column} = $1");
        let row = sqlx::query(&sql)
            .bind(hash)
            .fetch_optional(&self.pool)
            .await?;
        row.as_ref().map(user_from_row).transpose()
    }

    pub(super) async fn set_session_token_hash_impl(
        &self,
        user_id: &str,
        token_hash: Option<&str>,
    ) -> StorageResult<()> {
        let token_hash = token_hash.and_then(non_empty);
        let now = trunc(Utc::now());
        let mut w = self.begin_write("set_session_token_hash").await?;
        let result = async {
            let conn = w.conn();
            // Also proves the user exists; the legacy column stays cleared.
            let done = sqlx::query("UPDATE users SET session_token_hash = NULL WHERE id = $1")
                .bind(user_id)
                .execute(&mut *conn)
                .await?;
            expect_one(done.rows_affected())?;
            delete_user_sessions(conn, user_id).await?;
            if let Some(hash) = token_hash {
                insert_session(conn, user_id, hash, SessionClient::Other, now).await?;
            }
            Ok(())
        }
        .await;
        w.finish(result).await
    }

    pub(super) async fn rotate_migration_code_impl(
        &self,
        user_id: &str,
        new_code_hash: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<()> {
        let hash = non_empty(new_code_hash)
            .ok_or_else(|| StorageError::validation("migrationCodeHash", "required"))?;
        let mut w = self.begin_write("rotate_migration_code").await?;
        let result = rotate_tx(w.conn(), user_id, hash, now).await;
        w.finish(result).await
    }

    pub(super) async fn update_preferences_impl(
        &self,
        user_id: &str,
        patch: PreferencesPatch,
    ) -> StorageResult<User> {
        if let Some(language) = &patch.language {
            validate_language(language)?;
        }
        if let Some(theme) = &patch.theme_preference {
            validate_theme(theme)?;
        }
        let mut w = self.begin_write("update_preferences").await?;
        let result = update_preferences_tx(w.conn(), self.dialect, user_id, &patch).await;
        w.finish(result).await
    }

    pub(super) async fn renew_consent_impl(
        &self,
        user_id: &str,
        version: &str,
        now: DateTime<Utc>,
    ) -> StorageResult<User> {
        if !is_valid_consent_version(version) {
            return Err(StorageError::validation("consentVersion", "invalid"));
        }
        let mut w = self.begin_write("renew_consent").await?;
        let result = renew_consent_tx(w.conn(), self.dialect, user_id, version, now).await;
        w.finish(result).await
    }

    pub(super) async fn set_suspension(
        &self,
        user_id: &str,
        suspend: bool,
        reason: Option<String>,
        actor: &StaffActor,
        now: DateTime<Utc>,
    ) -> StorageResult<User> {
        let reason = clean_reason(reason);
        let mut w = self
            .begin_write(if suspend {
                "suspend_user"
            } else {
                "unsuspend_user"
            })
            .await?;
        let result = suspension_tx(
            w.conn(),
            self.dialect,
            user_id,
            suspend,
            reason.as_deref(),
            actor,
            now,
        )
        .await;
        w.finish(result).await
    }

    /// Newest first; with `handle`, only the people whose handle contains it,
    /// or the one whose id it is.
    pub(super) async fn list_users_impl(
        &self,
        handle: Option<&str>,
        limit: u32,
    ) -> StorageResult<Vec<AdminUserRow>> {
        let pattern = match handle.map(str::trim) {
            None => None,
            Some("") => return Ok(Vec::new()),
            Some(handle) => Some(contains_pattern(handle)),
        };
        let id = handle.map(str::trim).unwrap_or_default();
        let latest = |col: &str| latest_for_user(self.dialect, col, "u.id");
        let rows = sqlx::query(&format!(
            "SELECT u.id, u.anonymous_handle, u.trust_score, u.suspended_at, u.created_at, \
             (SELECT COUNT(*) FROM letters l WHERE l.author_id = u.id AND l.status <> 'DRAFT') AS letter_count, \
             (SELECT COUNT(*) FROM replies r WHERE r.responder_id = u.id) AS reply_count, \
             {} \
             FROM users u WHERE u.kind = 'PERSON' \
             AND ($2 = '' OR UPPER(u.anonymous_handle) LIKE $2 ESCAPE '!' OR u.id = $3) \
             ORDER BY u.created_at DESC, u.id DESC LIMIT $1",
            summary_columns("origin_", latest),
        ))
        .bind(limit_or(limit, DEFAULT_USER_LIST, MAX_USER_LIST))
        .bind(pattern.as_deref().unwrap_or_default())
        .bind(id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                Ok(AdminUserRow {
                    id: row.text("id")?,
                    anonymous_handle: row.text("anonymous_handle")?,
                    trust_score: row.int32("trust_score")?,
                    suspended_at: row.opt_ts("suspended_at")?,
                    created_at: row.ts("created_at")?,
                    letter_count: row.int("letter_count")?,
                    reply_count: row.int("reply_count")?,
                    latest_origin: summary_from_row(row, "origin_")?,
                })
            })
            .collect()
    }

    pub(super) async fn user_activity_counts_impl(
        &self,
        user_id: &str,
    ) -> StorageResult<UserActivityCounts> {
        let row = sqlx::query(
            "SELECT \
             (SELECT COUNT(*) FROM letters WHERE author_id = $1) AS letters, \
             (SELECT COUNT(*) FROM replies WHERE responder_id = $1) AS replies, \
             (SELECT COUNT(*) FROM letter_comments WHERE author_id = $1) AS comments",
        )
        .bind(user_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(UserActivityCounts {
            letters: row.int("letters")?,
            replies: row.int("replies")?,
            comments: row.int("comments")?,
        })
    }
}

pub(super) fn expect_one(rows_affected: u64) -> StorageResult<()> {
    if rows_affected == 0 {
        Err(StorageError::NotFound)
    } else {
        Ok(())
    }
}

async fn insert_user_tx(
    conn: &mut Conn,
    new: &NewUser,
    client: SessionClient,
    now: DateTime<Utc>,
    next_handle: &mut (dyn FnMut() -> String + Send),
) -> StorageResult<User> {
    let migration_code_hash = non_empty(&new.migration_code_hash).map(str::to_owned);
    let session_token_hash = non_empty(&new.session_token_hash);
    for _ in 0..MAX_HANDLE_ATTEMPTS {
        let id = new_id();
        let handle = next_handle();
        // Sessions live in `user_sessions` (migration 0002); the legacy
        // single-session column is never written.
        let inserted = sqlx::query(
            "INSERT INTO users (id, anonymous_handle, migration_code_hash, session_token_hash, language, \
             theme_preference, age_range, preferred_reply_type, trust_score, suspended_at, created_at) \
             VALUES ($1, $2, $3, NULL, $4, $5, $6, $7, $8, NULL, $9) \
             ON CONFLICT (anonymous_handle) DO NOTHING",
        )
        .bind(id.as_str())
        .bind(handle.as_str())
        .bind(migration_code_hash.as_deref())
        .bind(new.language.as_str())
        .bind(new.theme_preference.as_str())
        .bind(new.age_range.as_str())
        .bind(new.preferred_reply_type.as_str())
        .bind(i64::from(TRUST_DEFAULT))
        .bind(ms(now))
        .execute(&mut *conn)
        .await?
        .rows_affected();
        if inserted == 1 {
            if let Some(hash) = session_token_hash {
                insert_session(conn, &id, hash, client, now).await?;
            }
            // The consent columns (migration 0010) are written by their own
            // statement in this transaction, so a user without a consent can
            // still be created on an older schema (the upgrade tests build
            // their rows that way).
            if let Some(version) = new.consent_version.as_deref() {
                let done = sqlx::query(
                    "UPDATE users SET sensitive_consent_at = $1, consent_version = $2 WHERE id = $3",
                )
                .bind(ms(now))
                .bind(version)
                .bind(id.as_str())
                .execute(&mut *conn)
                .await?;
                expect_one(done.rows_affected())?;
            }
            return Ok(User {
                id,
                anonymous_handle: handle,
                migration_code_hash,
                session_token_hash: None,
                language: new.language.clone(),
                theme_preference: new.theme_preference.clone(),
                age_range: new.age_range,
                preferred_reply_type: new.preferred_reply_type,
                trust_score: TRUST_DEFAULT,
                suspended_at: None,
                created_at: now,
                sensitive_consent_at: new.consent_version.as_ref().map(|_| now),
                consent_version: new.consent_version.clone(),
            });
        }
    }
    Err(StorageError::Conflict("users.anonymous_handle".into()))
}

async fn rotate_tx(
    conn: &mut Conn,
    user_id: &str,
    hash: &str,
    now: DateTime<Utc>,
) -> StorageResult<()> {
    let done = sqlx::query("UPDATE users SET migration_code_hash = $1 WHERE id = $2")
        .bind(hash)
        .bind(user_id)
        .execute(&mut *conn)
        .await?;
    expect_one(done.rows_affected())?;
    insert_event(
        conn,
        Audit {
            target_type: ModerationTargetType::User,
            target_id: user_id,
            actor: AuditActor::System,
            action: action::MIGRATION_CODE_REGENERATED,
            reason: Some(reason::MIGRATION_CODE_REGENERATED),
            previous_status: Some(ROTATED),
            new_status: Some(ACTIVE),
        },
        now,
    )
    .await?;
    Ok(())
}

async fn update_preferences_tx(
    conn: &mut Conn,
    d: Dialect,
    user_id: &str,
    patch: &PreferencesPatch,
) -> StorageResult<User> {
    let done = sqlx::query(
        "UPDATE users SET language = COALESCE($1, language), theme_preference = COALESCE($2, theme_preference), \
         preferred_reply_type = COALESCE($3, preferred_reply_type) WHERE id = $4",
    )
    .bind(patch.language.as_deref())
    .bind(patch.theme_preference.as_deref())
    .bind(patch.preferred_reply_type.map(|t| t.as_str()))
    .bind(user_id)
    .execute(&mut *conn)
    .await?;
    expect_one(done.rows_affected())?;
    fetch_user(conn, d, user_id, false)
        .await?
        .ok_or(StorageError::NotFound)
}

async fn renew_consent_tx(
    conn: &mut Conn,
    d: Dialect,
    user_id: &str,
    version: &str,
    now: DateTime<Utc>,
) -> StorageResult<User> {
    let user = fetch_user(conn, d, user_id, true)
        .await?
        .ok_or(StorageError::NotFound)?;
    // A version without a time is no consent.
    let before = user
        .sensitive_consent_at
        .and(user.consent_version.as_deref());
    if before == Some(version) {
        return Ok(user);
    }
    sqlx::query("UPDATE users SET sensitive_consent_at = $1, consent_version = $2 WHERE id = $3")
        .bind(ms(now))
        .bind(version)
        .bind(user_id)
        .execute(&mut *conn)
        .await?;
    insert_event(
        conn,
        Audit {
            target_type: ModerationTargetType::User,
            target_id: user_id,
            actor: AuditActor::System,
            action: action::CONSENT_RENEWED,
            reason: Some(reason::CONSENT_RENEWED),
            previous_status: before,
            new_status: Some(version),
        },
        now,
    )
    .await?;
    fetch_user(conn, d, user_id, false)
        .await?
        .ok_or(StorageError::NotFound)
}

async fn suspension_tx(
    conn: &mut Conn,
    d: Dialect,
    user_id: &str,
    suspend: bool,
    reason: Option<&str>,
    actor: &StaffActor,
    now: DateTime<Utc>,
) -> StorageResult<User> {
    let user = fetch_user(conn, d, user_id, true)
        .await?
        .ok_or(StorageError::NotFound)?;
    let previous = if user.suspended_at.is_some() {
        SUSPENDED
    } else {
        ACTIVE
    };
    let (act, next, reason) = if suspend {
        // Keep the original timestamp when the user is already suspended.
        sqlx::query("UPDATE users SET suspended_at = COALESCE(suspended_at, $1) WHERE id = $2")
            .bind(ms(now))
            .bind(user_id)
            .execute(&mut *conn)
            .await?;
        escalate_user_origins_tx(conn, user_id, now, troubling_reason::AUTHOR_SUSPENDED).await?;
        (
            action::SUSPENDED,
            SUSPENDED,
            Some(reason.unwrap_or(reason::ADMIN_SUSPENSION_DEFAULT)),
        )
    } else {
        sqlx::query("UPDATE users SET suspended_at = NULL WHERE id = $1")
            .bind(user_id)
            .execute(&mut *conn)
            .await?;
        (action::UNSUSPENDED, ACTIVE, reason)
    };
    insert_event(
        conn,
        Audit {
            target_type: ModerationTargetType::User,
            target_id: user_id,
            actor: AuditActor::Staff(actor),
            action: act,
            reason,
            previous_status: Some(previous),
            new_status: Some(next),
        },
        now,
    )
    .await?;
    fetch_user(conn, d, user_id, false)
        .await?
        .ok_or(StorageError::NotFound)
}

#[cfg(test)]
mod tests {
    use hz_core::{AgeRange, ReplyType};

    use super::*;
    use crate::testing::{base_time, temp_storage};

    fn new_user(tag: &str) -> NewUser {
        NewUser {
            language: "ko_KR".into(),
            theme_preference: "system".into(),
            age_range: AgeRange::Adult,
            preferred_reply_type: ReplyType::Comfort,
            migration_code_hash: format!("code-hash-{tag}"),
            session_token_hash: format!("session-hash-{tag}"),
            consent_version: None,
        }
    }

    #[tokio::test]
    async fn handle_collisions_are_retried() {
        let (storage, _dir) = temp_storage().await;
        let mut first = || "Letter AAAAA".to_owned();
        let taken = storage
            .insert_user(new_user("a"), SessionClient::Other, base_time(), &mut first)
            .await
            .unwrap();
        assert_eq!(taken.anonymous_handle, "Letter AAAAA");

        let mut candidates = vec!["Letter BBBBB".to_owned(), "Letter AAAAA".to_owned()];
        let mut next = move || candidates.pop().unwrap();
        let second = storage
            .insert_user(new_user("b"), SessionClient::Other, base_time(), &mut next)
            .await
            .unwrap();
        assert_eq!(
            second.anonymous_handle, "Letter BBBBB",
            "collision must fall through to the next handle"
        );

        let mut always_taken = || "Letter AAAAA".to_owned();
        let err = storage
            .insert_user(
                new_user("c"),
                SessionClient::Other,
                base_time(),
                &mut always_taken,
            )
            .await
            .unwrap_err();
        assert!(matches!(err, StorageError::Conflict(_)));
        storage.close().await;
    }

    #[tokio::test]
    async fn duplicate_credential_hashes_conflict() {
        let (storage, _dir) = temp_storage().await;
        let mut a = || "Letter CCCCC".to_owned();
        storage
            .insert_user(new_user("same"), SessionClient::Other, base_time(), &mut a)
            .await
            .unwrap();
        let mut b = || "Letter DDDDD".to_owned();
        let err = storage
            .insert_user(new_user("same"), SessionClient::Other, base_time(), &mut b)
            .await
            .unwrap_err();
        assert!(matches!(err, StorageError::Conflict(_)), "{err:?}");
        storage.close().await;
    }

    #[test]
    fn language_and_theme_are_validated() {
        assert!(validate_language("zh_CN").is_ok());
        assert!(validate_language("debug").is_ok());
        assert!(validate_language("fr_FR").is_err());
        assert!(validate_theme("dark").is_ok());
        assert!(validate_theme("dim").is_err());
    }

    #[test]
    fn a_given_consent_names_a_well_formed_version() {
        assert!(validate_consent_version(None).is_ok());
        assert!(validate_consent_version(Some(hz_core::SENSITIVE_CONSENT_VERSION)).is_ok());
        for bad in ["", "  ", "2026 11", "v1\n"] {
            match validate_consent_version(Some(bad)) {
                Err(StorageError::Validation { field, code }) => {
                    assert_eq!(
                        (field.as_str(), code.as_str()),
                        ("consentVersion", "invalid")
                    );
                }
                other => panic!("{bad:?} was not refused: {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn the_consent_is_stored_with_the_user_or_not_at_all() {
        let (storage, _dir) = temp_storage().await;
        let mut a = || "Letter EEEEE".to_owned();
        let consented = storage
            .insert_user(
                NewUser {
                    consent_version: Some(hz_core::SENSITIVE_CONSENT_VERSION.into()),
                    ..new_user("consent")
                },
                SessionClient::Web,
                base_time(),
                &mut a,
            )
            .await
            .unwrap();
        assert_eq!(consented.sensitive_consent_at, Some(base_time()));
        assert_eq!(
            consented.consent_version.as_deref(),
            Some(hz_core::SENSITIVE_CONSENT_VERSION)
        );
        let stored = storage.get_user_impl(&consented.id).await.unwrap();
        assert_eq!(
            stored,
            Some(consented),
            "what the insert returned is what is stored"
        );

        let mut b = || "Letter FFFFF".to_owned();
        let plain = storage
            .insert_user(new_user("plain"), SessionClient::Web, base_time(), &mut b)
            .await
            .unwrap();
        assert_eq!(
            (plain.sensitive_consent_at, plain.consent_version.clone()),
            (None, None)
        );
        let stored = storage.get_user_impl(&plain.id).await.unwrap();
        assert_eq!(stored, Some(plain));

        // A malformed version is refused before anything is written.
        let mut c = || "Letter GGGGG".to_owned();
        let err = storage
            .insert_user(
                NewUser {
                    consent_version: Some("not a version".into()),
                    ..new_user("bad")
                },
                SessionClient::Web,
                base_time(),
                &mut c,
            )
            .await
            .unwrap_err();
        assert!(matches!(err, StorageError::Validation { .. }), "{err:?}");
        let users = sqlx::query("SELECT COUNT(*) AS n FROM users")
            .fetch_one(storage.pool())
            .await
            .unwrap()
            .int("n")
            .unwrap();
        assert_eq!(users, 2, "the refused request left no row");
        storage.close().await;
    }
}
