//! Shared harness: every scenario is an `async fn(SqlStorage)` run on the
//! embedded engine and — when `HZ_TEST_DATABASE_URL` is set — on Postgres.
#![allow(dead_code)]

use chrono::{DateTime, Duration, Utc};
use hz_core::lease::ClaimError;
use hz_core::{
    ActorRole, Letter, ModerationEvent, ModerationTargetType, Reply, ReplyStatus, StaffRole, User,
};
use hz_storage::testing;
use hz_storage::{
    ModerateReply, ModerationLogQuery, SqlStorage, StorageEngine, StorageError, StorageResult,
    SubmitReply,
};
use sqlx::Row;

/// Lease window used by the suite (minutes).
pub const LEASE: u32 = 15;

pub struct Harness {
    pub storage: SqlStorage,
    _dir: Option<tempfile::TempDir>,
}

impl Harness {
    pub async fn embedded() -> Self {
        let (storage, dir) = testing::temp_storage().await;
        Self {
            storage,
            _dir: Some(dir),
        }
    }

    pub async fn postgres() -> Option<Self> {
        testing::postgres_storage().await.map(|storage| Self {
            storage,
            _dir: None,
        })
    }

    pub async fn close(self) {
        self.storage.close().await;
    }
}

/// Generates `<name>::embedded` and `<name>::postgres` tests for each scenario.
macro_rules! dual {
    ($($name:ident),+ $(,)?) => {
        $(
            mod $name {
                #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
                async fn embedded() {
                    let harness = crate::common::Harness::embedded().await;
                    super::$name(harness.storage.clone()).await;
                    harness.close().await;
                }

                #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
                async fn postgres() {
                    match crate::common::Harness::postgres().await {
                        Some(harness) => {
                            super::$name(harness.storage.clone()).await;
                            harness.close().await;
                        }
                        None => eprintln!(
                            "skipped {}::postgres: HZ_TEST_DATABASE_URL is not set",
                            stringify!($name)
                        ),
                    }
                }
            }
        )+
    };
}

pub fn t0() -> DateTime<Utc> {
    testing::base_time()
}

pub fn mins(n: i64) -> DateTime<Utc> {
    t0() + Duration::minutes(n)
}

pub fn secs(n: i64) -> DateTime<Utc> {
    t0() + Duration::seconds(n)
}

pub async fn user(s: &SqlStorage) -> User {
    testing::create_user(s, t0()).await
}

pub async fn approved(s: &SqlStorage, author_id: &str) -> Letter {
    testing::create_approved_letter(s, author_id, t0()).await
}

pub fn reply_input(letter_id: &str, responder_id: &str) -> SubmitReply {
    SubmitReply {
        reply_id: hz_core::new_id(),
        letter_id: letter_id.to_owned(),
        responder_id: responder_id.to_owned(),
        raw_text: "천천히 읽어 내려가며 그 마음이 얼마나 무거웠을지 느껴졌어요. 오늘 하루도 잘 버텨주셨어요.".into(),
        coached_text: "그 마음이 얼마나 무거웠을지 느껴졌어요. 오늘 하루도 정말 잘 버텨주셨어요.".into(),
        risk_level: hz_core::RiskLevel::Normal,
        origin: testing::origin_input(responder_id, t0()),
        raw_seal: hz_storage::RawSealData::default(),
        mask_state: hz_core::MaskState::Full,
        pending_text: None,
    }
}

/// Claim + submit at `now`.
pub async fn reply_as(
    s: &SqlStorage,
    letter_id: &str,
    responder_id: &str,
    now: DateTime<Utc>,
) -> Reply {
    s.claim_letter_for_reply(letter_id, responder_id, now, LEASE)
        .await
        .expect("claim");
    let mut input = reply_input(letter_id, responder_id);
    input.origin.collected_at = now;
    s.submit_reply(input, now, LEASE)
        .await
        .expect("submit reply")
}

pub async fn moderate_reply(
    s: &SqlStorage,
    reply_id: &str,
    status: ReplyStatus,
    now: DateTime<Utc>,
    delay_seconds: u32,
) -> Reply {
    s.moderate_reply(
        ModerateReply {
            reply_id: reply_id.to_owned(),
            status,
            risk_level: None,
            reason: None,
            actor: hz_storage::testing::test_actor(StaffRole::Admin),
        },
        now,
        delay_seconds,
    )
    .await
    .expect("moderate reply")
}

pub fn claim_err<T: std::fmt::Debug>(result: StorageResult<T>) -> ClaimError {
    match result {
        Err(StorageError::Claim(e)) => e,
        other => panic!("expected a claim refusal, got {other:?}"),
    }
}

/// Events of one target, oldest first.
pub async fn events_for(
    s: &SqlStorage,
    target_type: ModerationTargetType,
    target_id: &str,
) -> Vec<ModerationEvent> {
    let mut events = s
        .list_moderation_events(ModerationLogQuery {
            target_type: Some(target_type),
            target_id: Some(target_id.to_owned()),
            limit: 0,
        })
        .await
        .expect("list events");
    events.reverse();
    events
}

pub async fn last_event(
    s: &SqlStorage,
    target_type: ModerationTargetType,
    target_id: &str,
) -> ModerationEvent {
    events_for(s, target_type, target_id)
        .await
        .pop()
        .expect("an audit event")
}

#[track_caller]
pub fn assert_event(
    event: &ModerationEvent,
    action: &str,
    reason: Option<&str>,
    previous: Option<&str>,
    next: Option<&str>,
    actor: ActorRole,
) {
    assert_eq!(event.action, action, "action of {event:?}");
    assert_eq!(event.reason.as_deref(), reason, "reason of {event:?}");
    assert_eq!(
        event.previous_status.as_deref(),
        previous,
        "previousStatus of {event:?}"
    );
    assert_eq!(event.new_status.as_deref(), next, "newStatus of {event:?}");
    assert_eq!(event.actor_role, actor, "actorRole of {event:?}");
    // Every staff action of the suite is made by `testing::test_actor`, and
    // every system action names no account.
    let expected_id = match actor {
        ActorRole::Admin => Some("test-admin"),
        ActorRole::Moderator => Some("test-moderator"),
        ActorRole::Counselor => Some("test-counselor"),
        ActorRole::System => None,
    };
    assert_eq!(
        event.actor_id.as_deref(),
        expected_id,
        "actorId of {event:?}"
    );
}

/// `SELECT COUNT(*) AS n ...` helper for raw assertions.
pub async fn count(s: &SqlStorage, sql: &str) -> i64 {
    sqlx::query(sql)
        .fetch_one(s.pool())
        .await
        .expect("count query")
        .try_get::<i64, _>("n")
        .expect("count column")
}
