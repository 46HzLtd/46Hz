//! The counselor pool (migration 0016): the letters of people who said they
//! are 14 to 17 never reach the peer pool and they answer no peer letter;
//! counselors read the queue (HIGH first, masked text only) and answer, one
//! reply per counselor per letter, delivered after the delay by the
//! counselor's own `users` row, which counts as nobody (no user list or
//! count, no mailbox expiry, no trust score); only counselors (and ADMIN)
//! answer and only moderators moderate; the representative's mark goes with
//! any role but ADMIN; and the upgrade from schema 15 keeps every passkey,
//! staff account and audit row while moving the minors' letters.

#[macro_use]
mod common;

use chrono::Duration;
use common::*;
use hz_core::crypto::sha256_hex;
use hz_core::{
    ActorRole, AgeRange, Letter, LetterPool, LetterStatus, ModerationTargetType, OriginTargetType,
    Reply, ReplyStatus, RiskLevel, StaffAccountStatus, StaffEventAction, StaffRole, User, new_id,
};
use hz_storage::{
    AdminLetterQuery, CounselLetterRow, CounselQuery, CounselState, ModerateLetter, ModerateReply,
    NewComment, NewStaffAccount, NewUser, OverrideLetterRisk, SqlStorage, StaffAccount,
    StaffAccountUpdate, StaffPassphrase, StorageEngine, StorageError, SubmitCounselorReply,
    SubmitFeedback, SubmittedCounselorReply, testing,
};
use sqlx::Row;

dual!(
    minors_letters_stay_out_of_the_peer_pool,
    minors_answer_no_peer_letter,
    the_counselor_queue_lists_high_first_and_masked_text_only,
    answered_and_all_list_newest_first,
    a_counselor_reply_is_delivered_to_the_minor,
    a_counselor_pool_letter_is_its_writers_alone,
    counselor_rows_count_as_nobody,
    moderators_answer_counselor_pool_and_disabled_staff_refused,
    the_representative_mark_goes_with_any_other_role,
);

/// The delivery delay of the suite (seconds).
const DELAY: u32 = 60;

async fn staff(s: &SqlStorage, login_id: &str, role: StaffRole) -> StaffAccount {
    s.create_staff_account(
        NewStaffAccount {
            login_id: login_id.to_owned(),
            display_name: format!("{login_id} name"),
            role,
            passphrase: StaffPassphrase {
                digest: sha256_hex(format!("words of {login_id}")),
                iterations: 1,
            },
            enrollment_expires_at: Some(t0() + Duration::days(7)),
            dev_seeded: false,
        },
        None,
        t0(),
    )
    .await
    .unwrap()
}

/// Someone who said they are 14 to 17 (with a device session).
async fn minor(s: &SqlStorage) -> User {
    s.create_user(
        NewUser {
            age_range: AgeRange::Under18,
            ..testing::new_user_input()
        },
        t0(),
    )
    .await
    .unwrap()
}

fn queue(account: &StaffAccount, state: CounselState) -> CounselQuery {
    CounselQuery {
        state,
        account_id: account.id.clone(),
        limit: 0,
    }
}

fn counselor_input(
    account: &StaffAccount,
    letter_id: &str,
    counselor_user_id: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> SubmitCounselorReply {
    SubmitCounselorReply {
        reply_id: new_id(),
        letter_id: letter_id.to_owned(),
        counselor_user_id: counselor_user_id.to_owned(),
        text: "편지를 보내줘서 고마워요. 오늘 많이 힘들었겠어요. 천천히 이야기해 줘도 괜찮아요."
            .into(),
        actor: account.actor(),
        origin: testing::origin_input(counselor_user_id, now),
        raw_seal: hz_storage::RawSealData::default(),
    }
}

/// A counselor's reply through the linked row (or a new one).
async fn counselor_reply(
    s: &SqlStorage,
    account: &StaffAccount,
    letter_id: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> Reply {
    submit_as_counselor(s, account, letter_id, now).await.reply
}

/// [`counselor_reply`] with the letter's author the storage reports.
async fn submit_as_counselor(
    s: &SqlStorage,
    account: &StaffAccount,
    letter_id: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> SubmittedCounselorReply {
    let user_id = s
        .counselor_user_id(&account.id)
        .await
        .unwrap()
        .unwrap_or_else(new_id);
    s.submit_counselor_reply(
        counselor_input(account, letter_id, &user_id, now),
        now,
        DELAY,
    )
    .await
    .unwrap()
}

/// A passage comment by `author_id` on `letter_id`.
fn comment_input(letter_id: &str, author_id: &str) -> NewComment {
    NewComment {
        comment_id: new_id(),
        letter_id: letter_id.to_owned(),
        author_id: author_id.to_owned(),
        selected_text: "마음".into(),
        content: "이 문장이 오래 남아요.".into(),
        max_per_user: 20,
        origin: testing::origin_input(author_id, t0()),
        raw_seal: hz_storage::RawSealData::default(),
        mask_state: hz_core::MaskState::Full,
        pending_text: None,
    }
}

fn queue_ids(rows: Vec<CounselLetterRow>) -> Vec<String> {
    rows.into_iter().map(|r| r.id).collect()
}

async fn text_of(s: &SqlStorage, sql: &str, id: &str) -> Option<String> {
    sqlx::query(sql)
        .bind(id)
        .fetch_optional(s.pool())
        .await
        .unwrap()
        .and_then(|row| row.try_get::<Option<String>, _>(0).unwrap())
}

async fn approve(s: &SqlStorage, letter: &Letter) -> Letter {
    s.moderate_letter(
        ModerateLetter {
            letter_id: letter.id.clone(),
            status: LetterStatus::Approved,
            risk_level: RiskLevel::Normal,
            reason: None,
            actor: testing::test_actor(StaffRole::Admin),
        },
        t0(),
        0,
    )
    .await
    .unwrap()
}

async fn minors_letters_stay_out_of_the_peer_pool(s: SqlStorage) {
    let adult = user(&s).await;
    let young = minor(&s).await;
    let responder = user(&s).await;
    let peer = approved(&s, &adult.id).await;
    assert_eq!(peer.pool, LetterPool::Peer);
    let theirs = testing::create_submitted_letter(&s, &young.id, RiskLevel::Normal, t0()).await;
    assert_eq!(theirs.pool, LetterPool::Counselor);
    assert_eq!(theirs.status, LetterStatus::Pending);
    assert_eq!(
        s.get_letter(&theirs.id).await.unwrap().unwrap().pool,
        LetterPool::Counselor,
        "stored with the confirmed letter"
    );
    let draft = s
        .create_draft(testing::draft_input(&young.id, RiskLevel::Normal), t0())
        .await
        .unwrap();
    assert_eq!(draft.pool, LetterPool::Counselor, "already the draft");

    // Even approved by a moderator, it never reaches peers.
    approve(&s, &theirs).await;
    let pool = s
        .find_available_reply_letters(&responder.id, mins(1), LEASE, 0)
        .await
        .unwrap();
    assert_eq!(
        pool.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
        [peer.id.as_str()]
    );
    assert_eq!(
        claim_err(
            s.claim_letter_for_reply(&theirs.id, &responder.id, mins(1), LEASE)
                .await
        ),
        hz_core::lease::ClaimError::IneligibleLetter
    );
    assert_eq!(
        claim_err(
            s.claim_letter_capped(&theirs.id, &responder.id, mins(1), LEASE, 3)
                .await
        ),
        hz_core::lease::ClaimError::IneligibleLetter
    );
    // The dispatch hands it out with its pool (the scheduler announces no
    // counselor-pool letter to peers).
    let dispatched = s.take_due_letter_dispatches(mins(2), 0).await.unwrap();
    let pool_of = |id: &str| {
        dispatched
            .iter()
            .find(|d| d.letter_id == id)
            .map(|d| d.pool)
    };
    assert_eq!(pool_of(&peer.id), Some(LetterPool::Peer));
    assert_eq!(pool_of(&theirs.id), Some(LetterPool::Counselor));
    // No peer harmonic to expand.
    assert!(matches!(
        s.expand_resonance(&young.id, &theirs.id, 15, mins(3)).await,
        Err(StorageError::Claim(
            hz_core::lease::ClaimError::IneligibleLetter
        ))
    ));

    // The moderation queues list the peer pool unless asked for the other.
    let peer_page = s
        .admin_list_letters(AdminLetterQuery::default())
        .await
        .unwrap();
    assert_eq!(
        peer_page
            .rows
            .iter()
            .map(|r| r.letter.id.as_str())
            .collect::<Vec<_>>(),
        [peer.id.as_str()]
    );
    assert_eq!(peer_page.status_counts["ALL"], 1);
    assert!(
        peer_page
            .rows
            .iter()
            .all(|r| r.letter.pool == LetterPool::Peer)
    );
    let counsel_page = s
        .admin_list_letters(AdminLetterQuery {
            pool: Some(LetterPool::Counselor),
            ..AdminLetterQuery::default()
        })
        .await
        .unwrap();
    let mut listed: Vec<&str> = counsel_page
        .rows
        .iter()
        .map(|r| r.letter.id.as_str())
        .collect();
    listed.sort_unstable();
    let mut expected = vec![theirs.id.as_str(), draft.id.as_str()];
    expected.sort_unstable();
    assert_eq!(listed, expected);
    assert_eq!(counsel_page.status_counts["APPROVED"], 1);
    assert_eq!(counsel_page.status_counts["DRAFT"], 1);

    // The dashboard's pending letters are the peer pool's.
    let pending = testing::create_submitted_letter(&s, &young.id, RiskLevel::Normal, mins(4)).await;
    assert_eq!(pending.status, LetterStatus::Pending);
    let metrics = s.dashboard_metrics(t0()).await.unwrap();
    assert_eq!(metrics.pending_letters, 0);
    assert_eq!(metrics.counselor_queue, 2);
}

async fn minors_answer_no_peer_letter(s: SqlStorage) {
    let adult = user(&s).await;
    let young = minor(&s).await;
    let peer = approved(&s, &adult.id).await;
    assert!(
        s.find_available_reply_letters(&young.id, mins(1), LEASE, 0)
            .await
            .unwrap()
            .is_empty()
    );
    for result in [
        s.claim_letter_for_reply(&peer.id, &young.id, mins(1), LEASE)
            .await
            .map(|_| ()),
        s.claim_letter_capped(&peer.id, &young.id, mins(1), LEASE, 3)
            .await
            .map(|_| ()),
        s.reply_context(&peer.id, &young.id, mins(1), LEASE)
            .await
            .map(|_| ()),
    ] {
        assert_eq!(
            claim_err(result),
            hz_core::lease::ClaimError::MinorResponder
        );
    }
    assert!(s.get_match(&peer.id, &young.id).await.unwrap().is_none());
}

async fn the_counselor_queue_lists_high_first_and_masked_text_only(s: SqlStorage) {
    let counselor = staff(&s, "hana", StaffRole::Moderator).await;
    let young = minor(&s).await;
    let other = minor(&s).await;
    let normal = testing::create_submitted_letter(&s, &young.id, RiskLevel::Normal, t0()).await;
    let high = testing::create_submitted_letter(&s, &other.id, RiskLevel::High, mins(1)).await;
    assert_eq!(high.status, LetterStatus::RoutedToSupport);
    let blocked =
        testing::create_submitted_letter(&s, &young.id, RiskLevel::Blocked, mins(2)).await;
    assert_eq!(blocked.status, LetterStatus::Rejected);
    let draft = s
        .create_draft(testing::draft_input(&young.id, RiskLevel::Normal), mins(3))
        .await
        .unwrap();
    let adult = user(&s).await;
    let peer = approved(&s, &adult.id).await;

    let rows = s
        .list_counsel_letters(queue(&counselor, CounselState::Unanswered))
        .await
        .unwrap();
    assert_eq!(
        rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        [high.id.as_str(), normal.id.as_str()],
        "HIGH first, then oldest first; never a REJECTED, a DRAFT or a peer letter"
    );
    let first = &rows[1];
    assert_eq!(first.processed_text, normal.processed_text);
    assert_ne!(first.processed_text, normal.raw_text);
    assert_eq!(
        (
            first.risk_level,
            first.status,
            first.counselor_reply_count,
            first.answered_by_me
        ),
        (RiskLevel::Normal, LetterStatus::Pending, 0, false)
    );
    assert!(
        s.list_counsel_letters(queue(&counselor, CounselState::Answered))
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        s.list_counsel_letters(queue(&counselor, CounselState::All))
            .await
            .unwrap()
            .len(),
        2
    );
    for hidden in [&blocked.id, &draft.id, &peer.id] {
        assert!(
            s.counsel_letter_detail(hidden, &counselor.id)
                .await
                .unwrap()
                .is_none(),
            "{hidden}"
        );
    }
    let detail = s
        .counsel_letter_detail(&high.id, &counselor.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(detail.letter.id, high.id);
    assert_eq!(detail.letter.risk_level, RiskLevel::High);
    assert!(detail.replies.is_empty());
    assert_eq!(
        detail.author_id, other.id,
        "for the staff access log (the data subject)"
    );
}

/// `unanswered` keeps HIGH first, then the letter waiting longest; `answered`
/// and `all` list newest first, so a capped list drops the oldest and a
/// counselor finds what was just answered.
async fn answered_and_all_list_newest_first(s: SqlStorage) {
    let counselor = staff(&s, "hana", StaffRole::Moderator).await;
    let young = minor(&s).await;
    let oldest = testing::create_submitted_letter(&s, &young.id, RiskLevel::Normal, t0()).await;
    let high = testing::create_submitted_letter(&s, &young.id, RiskLevel::High, mins(1)).await;
    let newest = testing::create_submitted_letter(&s, &young.id, RiskLevel::Normal, mins(2)).await;
    for letter in [&oldest, &high, &newest] {
        counselor_reply(&s, &counselor, &letter.id, mins(3)).await;
    }
    let open = testing::create_submitted_letter(&s, &young.id, RiskLevel::Normal, mins(4)).await;
    let open_high = testing::create_submitted_letter(&s, &young.id, RiskLevel::High, mins(5)).await;
    let list = |state: CounselState, limit: u32| {
        let query = CounselQuery {
            limit,
            ..queue(&counselor, state)
        };
        let s = s.clone();
        async move { queue_ids(s.list_counsel_letters(query).await.unwrap()) }
    };
    assert_eq!(
        list(CounselState::Answered, 0).await,
        [newest.id.as_str(), high.id.as_str(), oldest.id.as_str()]
    );
    assert_eq!(
        list(CounselState::All, 0).await,
        [
            open_high.id.as_str(),
            open.id.as_str(),
            newest.id.as_str(),
            high.id.as_str(),
            oldest.id.as_str()
        ]
    );
    assert_eq!(
        list(CounselState::Answered, 2).await,
        [newest.id.as_str(), high.id.as_str()],
        "the cap drops the oldest"
    );
    assert_eq!(
        list(CounselState::Unanswered, 0).await,
        [open_high.id.as_str(), open.id.as_str()],
        "HIGH first, then the one waiting longest"
    );
}

async fn a_counselor_reply_is_delivered_to_the_minor(s: SqlStorage) {
    let counselor = staff(&s, "hana", StaffRole::Moderator).await;
    let second = staff(&s, "jun", StaffRole::Moderator).await;
    let lead = staff(&s, "lead", StaffRole::Admin).await;
    let young = minor(&s).await;
    let letter = testing::create_submitted_letter(&s, &young.id, RiskLevel::Normal, t0()).await;
    assert!(s.counselor_user_id(&counselor.id).await.unwrap().is_none());

    let submitted = submit_as_counselor(&s, &counselor, &letter.id, mins(1)).await;
    assert_eq!(
        submitted.letter_author_id, young.id,
        "for the staff access log (the data subject)"
    );
    let reply = submitted.reply;
    assert_eq!(reply.status, ReplyStatus::Approved);
    assert_eq!(reply.risk_level, None, "staff-authored: not screened");
    assert_eq!(
        reply.delivered_at,
        Some(mins(1) + Duration::seconds(i64::from(DELAY)))
    );
    assert_eq!(reply.raw_text, reply.coached_text);
    let linked = s.counselor_user_id(&counselor.id).await.unwrap().unwrap();
    assert_eq!(reply.responder_id, linked);
    assert_eq!(
        text_of(&s, "SELECT kind FROM users WHERE id = $1", &linked)
            .await
            .as_deref(),
        Some("COUNSELOR")
    );
    assert_eq!(
        s.get_reply(&reply.id).await.unwrap().unwrap().status,
        ReplyStatus::Approved
    );

    // The PENDING letter is APPROVED now, its risk unchanged; both are audited.
    let stored = s.get_letter(&letter.id).await.unwrap().unwrap();
    assert_eq!(
        (stored.status, stored.risk_level),
        (LetterStatus::Approved, RiskLevel::Normal)
    );
    let on_reply = last_event(&s, ModerationTargetType::Reply, &reply.id).await;
    assert_eq!(on_reply.action, "COUNSELOR_REPLIED");
    assert_eq!(on_reply.actor_role, ActorRole::Moderator);
    assert_eq!(on_reply.actor_id.as_deref(), Some(counselor.id.as_str()));
    assert_eq!(on_reply.new_status.as_deref(), Some("APPROVED"));
    let on_letter = last_event(&s, ModerationTargetType::Letter, &letter.id).await;
    assert_eq!(on_letter.action, "COUNSELOR_REPLIED");
    assert_eq!(on_letter.previous_status.as_deref(), Some("PENDING/NORMAL"));
    assert_eq!(on_letter.new_status.as_deref(), Some("APPROVED/NORMAL"));
    // Its origin record, like any submitted reply's: the counselor's row.
    let origins = s
        .list_origin_records(OriginTargetType::Reply, &reply.id)
        .await
        .unwrap();
    assert_eq!(origins.len(), 1);
    assert_eq!(origins[0].user_id, linked);

    // One reply per counselor per letter; a row linked meanwhile conflicts.
    assert_eq!(
        claim_err(
            s.submit_counselor_reply(
                counselor_input(&counselor, &letter.id, &linked, mins(2)),
                mins(2),
                DELAY
            )
            .await
        ),
        hz_core::lease::ClaimError::AlreadyReplied
    );
    let stale = new_id();
    assert!(matches!(
        s.submit_counselor_reply(
            counselor_input(&counselor, &letter.id, &stale, mins(2)),
            mins(2),
            DELAY
        )
        .await,
        Err(StorageError::Conflict(_))
    ));
    // Other counselors, and an ADMIN, answer too (each with a row of their own).
    let from_second = counselor_reply(&s, &second, &letter.id, mins(3)).await;
    let from_lead = counselor_reply(&s, &lead, &letter.id, mins(4)).await;
    assert_ne!(from_second.responder_id, linked);
    assert_eq!(
        last_event(&s, ModerationTargetType::Reply, &from_lead.id)
            .await
            .actor_role,
        ActorRole::Admin
    );

    // The queue: answered now.
    assert!(
        s.list_counsel_letters(queue(&counselor, CounselState::Unanswered))
            .await
            .unwrap()
            .is_empty()
    );
    let answered = s
        .list_counsel_letters(queue(&counselor, CounselState::Answered))
        .await
        .unwrap();
    assert_eq!(answered.len(), 1);
    assert_eq!(answered[0].counselor_reply_count, 3);
    assert!(answered[0].answered_by_me);
    let detail = s
        .counsel_letter_detail(&letter.id, &second.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        detail
            .replies
            .iter()
            .map(|r| (r.id.as_str(), r.mine))
            .collect::<Vec<_>>(),
        [
            (reply.id.as_str(), false),
            (from_second.id.as_str(), true),
            (from_lead.id.as_str(), false)
        ]
    );

    // Delivered to the minor's inbox after the delay, marked as a counselor's.
    assert!(
        s.list_received_replies(&young.id, mins(1) + Duration::seconds(59), 0)
            .await
            .unwrap()
            .is_empty()
    );
    let received = s
        .list_received_replies(&young.id, mins(5), 0)
        .await
        .unwrap();
    assert_eq!(received.len(), 3);
    assert!(received.iter().all(|r| r.from_counselor));
    let handed = s.take_due_reply_dispatches(mins(5), 0).await.unwrap();
    assert!(
        handed
            .iter()
            .any(|d| d.reply_id == reply.id && d.letter_author_id == young.id)
    );
    let page = s
        .letter_detail(&letter.id, &young.id, mins(5))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(page.replies.len(), 3);
    assert!(page.replies.iter().all(|r| r.from_counselor && !r.is_mine));
}

/// After migration 0016 an adult who answered a minor's letter before the
/// upgrade (the backfill keeps that reply) is a stranger to it: no letter
/// page and no comment, so neither the letter nor the counselors' answers
/// reach them. The minor, who answered a peer letter before the upgrade, may
/// no longer comment on it (`MinorResponder`), while its writer and other
/// adults still may, and a minor with no relation to it learns nothing.
async fn a_counselor_pool_letter_is_its_writers_alone(s: SqlStorage) {
    let counselor = staff(&s, "hana", StaffRole::Moderator).await;
    // Before the upgrade the writer was an adult like everyone else.
    let writer = user(&s).await;
    let adult = user(&s).await;
    let other = user(&s).await;
    let theirs = approved(&s, &writer.id).await;
    let peer = approved(&s, &adult.id).await;
    let on_theirs = reply_as(&s, &theirs.id, &adult.id, t0()).await;
    moderate_reply(&s, &on_theirs.id, ReplyStatus::Approved, t0(), 0).await;
    let on_peer = reply_as(&s, &peer.id, &writer.id, t0()).await;
    moderate_reply(&s, &on_peer.id, ReplyStatus::Approved, t0(), 0).await;
    reply_as(&s, &peer.id, &other.id, t0()).await;
    testing::backfill_minor(&s, &writer.id).await;
    assert_eq!(
        s.get_letter(&theirs.id).await.unwrap().unwrap().pool,
        LetterPool::Counselor
    );
    let answer = counselor_reply(&s, &counselor, &theirs.id, mins(1)).await;
    let later = mins(2);

    // The writer reads the letter and every answer; the adult nothing.
    let page = s
        .letter_detail(&theirs.id, &writer.id, later)
        .await
        .unwrap()
        .unwrap();
    assert!(page.viewer_is_author);
    assert!(
        page.replies
            .iter()
            .any(|r| r.id == answer.id && r.from_counselor)
    );
    assert!(
        s.letter_detail(&theirs.id, &adult.id, later)
            .await
            .unwrap()
            .is_none(),
        "a peer reply from before the upgrade opens nothing"
    );

    // Comments: the adult is a stranger to it, its writer is not.
    let refused = s
        .add_comment(comment_input(&theirs.id, &adult.id), later)
        .await;
    assert!(
        matches!(refused, Err(StorageError::NotFound)),
        "{refused:?}"
    );
    s.add_comment(comment_input(&theirs.id, &writer.id), later)
        .await
        .unwrap();
    // The minor keeps no channel to the peer letter they answered.
    assert_eq!(
        claim_err(
            s.add_comment(comment_input(&peer.id, &writer.id), later)
                .await
        ),
        hz_core::lease::ClaimError::MinorResponder
    );
    // A minor with no relation to it learns nothing more than a stranger.
    let young = minor(&s).await;
    let refused = s
        .add_comment(comment_input(&peer.id, &young.id), later)
        .await;
    assert!(
        matches!(refused, Err(StorageError::NotFound)),
        "{refused:?}"
    );
    // The peer letter's writer and another adult responder still comment.
    for who in [&adult.id, &other.id] {
        s.add_comment(comment_input(&peer.id, who), later)
            .await
            .unwrap();
    }
    assert_eq!(
        count(
            &s,
            &format!(
                "SELECT COUNT(*) AS n FROM letter_comments WHERE author_id = '{}'",
                writer.id
            )
        )
        .await,
        1,
        "only the comment on the writer's own letter"
    );
}

async fn counselor_rows_count_as_nobody(s: SqlStorage) {
    let counselor = staff(&s, "hana", StaffRole::Moderator).await;
    let young = minor(&s).await;
    let letter = testing::create_submitted_letter(&s, &young.id, RiskLevel::Normal, t0()).await;
    let reply = counselor_reply(&s, &counselor, &letter.id, mins(1)).await;

    let users = s.list_users(0).await.unwrap();
    assert_eq!(
        users.iter().map(|u| u.id.as_str()).collect::<Vec<_>>(),
        [young.id.as_str()]
    );
    let metrics = s.dashboard_metrics(t0()).await.unwrap();
    assert_eq!(metrics.total_users, 1);
    assert_eq!(metrics.counselor_queue, 0);
    assert_eq!(metrics.active_counselors, 1);
    testing::create_submitted_letter(&s, &young.id, RiskLevel::Normal, mins(2)).await;
    assert_eq!(s.dashboard_metrics(t0()).await.unwrap().counselor_queue, 1);

    // The mailbox expiry never stamps a counselor's row (it has no session).
    assert_eq!(s.mark_sessionless_mailboxes(mins(3)).await.unwrap(), 0);
    assert_eq!(
        text_of(
            &s,
            "SELECT CAST(sessions_expired_at AS TEXT) FROM users WHERE id = $1",
            &reply.responder_id
        )
        .await,
        None
    );

    // Feedback on a counselor's reply is kept, and scores nothing.
    let outcome = s
        .submit_feedback(
            SubmitFeedback {
                reply_id: reply.id.clone(),
                from_user_id: young.id.clone(),
                felt_understood: true,
                helpful: true,
                too_judgmental: false,
                too_much_advice: false,
                report_reason: None,
            },
            mins(10),
        )
        .await
        .unwrap();
    assert_eq!(
        outcome.responder_trust_score,
        hz_core::moderation::TRUST_DEFAULT
    );
    assert_eq!(
        count(
            &s,
            &format!(
                "SELECT COUNT(*) AS n FROM users WHERE id = '{}' AND trust_score = {}",
                reply.responder_id,
                hz_core::moderation::TRUST_DEFAULT
            )
        )
        .await,
        1
    );
}

async fn moderators_answer_counselor_pool_and_disabled_staff_refused(s: SqlStorage) {
    let moderator = staff(&s, "mod", StaffRole::Moderator).await;
    let disabled = staff(&s, "hana", StaffRole::Moderator).await;
    let young = minor(&s).await;
    let letter = testing::create_submitted_letter(&s, &young.id, RiskLevel::Normal, t0()).await;

    // A peer letter is nobody's to answer from the counsel console.
    let adult = user(&s).await;
    let peer = approved(&s, &adult.id).await;
    let refused = s
        .submit_counselor_reply(
            counselor_input(&moderator, &peer.id, &new_id(), t0()),
            t0(),
            DELAY,
        )
        .await;
    assert!(
        matches!(refused, Err(StorageError::NotFound)),
        "{refused:?}"
    );
    // A disabled staff account answers nothing.
    s.update_staff_account(
        &disabled.id,
        StaffAccountUpdate {
            status: Some(StaffAccountStatus::Disabled),
            ..StaffAccountUpdate::default()
        },
        None,
        mins(1),
    )
    .await
    .unwrap();
    let refused = s
        .submit_counselor_reply(
            counselor_input(&disabled, &letter.id, &new_id(), mins(2)),
            mins(2),
            DELAY,
        )
        .await;
    assert!(
        matches!(refused, Err(StorageError::Forbidden)),
        "{refused:?}"
    );
    assert_eq!(
        count(&s, "SELECT COUNT(*) AS n FROM replies").await,
        0,
        "nothing was written"
    );

    // An active MODERATOR answers the counselor pool and moderates peer content.
    let answered = counselor_reply(&s, &moderator, &letter.id, mins(3)).await;
    assert_eq!(answered.status, ReplyStatus::Approved);
    let actor = testing::test_actor(StaffRole::Moderator);
    s.moderate_letter(
        ModerateLetter {
            letter_id: peer.id.clone(),
            status: LetterStatus::Approved,
            risk_level: RiskLevel::Normal,
            reason: None,
            actor: actor.clone(),
        },
        mins(4),
        0,
    )
    .await
    .unwrap();
    s.override_letter_risk(
        OverrideLetterRisk {
            letter_id: peer.id.clone(),
            risk_level: RiskLevel::Sensitive,
            reason: None,
            actor: actor.clone(),
        },
        mins(5),
    )
    .await
    .unwrap();
    let responder = user(&s).await;
    let pending = reply_as(&s, &peer.id, &responder.id, mins(6)).await;
    s.moderate_reply(
        ModerateReply {
            reply_id: pending.id.clone(),
            status: ReplyStatus::Approved,
            risk_level: None,
            reason: None,
            actor,
        },
        mins(7),
        0,
    )
    .await
    .unwrap();
}

async fn the_representative_mark_goes_with_any_other_role(s: SqlStorage) {
    let lead = staff(&s, "lead", StaffRole::Admin).await;
    let rep = staff(&s, "rep", StaffRole::Admin).await;
    let marked = s
        .set_staff_representative(&rep.id, true, mins(1))
        .await
        .unwrap();
    assert!(marked.is_representative);
    let changed = s
        .update_staff_account(
            &rep.id,
            StaffAccountUpdate {
                role: Some(StaffRole::Moderator),
                ..StaffAccountUpdate::default()
            },
            Some(&lead.actor()),
            mins(2),
        )
        .await
        .unwrap();
    assert_eq!(changed.role, StaffRole::Moderator);
    assert!(!changed.is_representative, "the mark goes with the role");
    let events = s.list_staff_account_events(&rep.id, 0).await.unwrap();
    assert!(
        events
            .iter()
            .any(|e| e.action == StaffEventAction::RepresentativeCleared)
    );
    assert!(
        events
            .iter()
            .any(|e| e.action == StaffEventAction::RoleChanged
                && e.detail.as_deref() == Some("ADMIN->MODERATOR"))
    );
}

/// Migration 0016 on a v15 database: the staff accounts are rebuilt with
/// their passkeys intact, the audit rows keep their order, the minors'
/// letters move to the counselor pool and the leases on them end, everything
/// else stays.
async fn upgrade_to_v16_keeps_passkeys_and_moves_minors_letters(s: SqlStorage) {
    assert_eq!(s.schema_version().await.unwrap(), 15);
    let at = t0().timestamp_millis();
    for (id, handle, age) in [
        ("u-adult", "Letter ADULT", "ADULT"),
        ("u-minor", "Letter YOUNG", "UNDER_18"),
    ] {
        sqlx::query(
            "INSERT INTO users (id, anonymous_handle, language, age_range, preferred_reply_type, created_at) \
             VALUES ($1, $2, 'ko_KR', $3, 'COMFORT', $4)",
        )
        .bind(id)
        .bind(handle)
        .bind(age)
        .bind(at)
        .execute(s.pool())
        .await
        .unwrap();
    }
    for (id, author) in [("l-adult", "u-adult"), ("l-minor", "u-minor")] {
        sqlx::query(
            "INSERT INTO letters (id, author_id, raw_text, processed_text, desired_reply_type, risk_level, \
             language, status, available_at, created_at, updated_at) \
             VALUES ($1, $2, 'raw text', 'processed text', 'COMFORT', 'NORMAL', 'ko_KR', 'APPROVED', $3, $3, $3)",
        )
        .bind(id)
        .bind(author)
        .bind(at)
        .execute(s.pool())
        .await
        .unwrap();
    }
    for (id, letter, responder) in [("m-1", "l-minor", "u-adult"), ("m-2", "l-adult", "u-minor")] {
        sqlx::query(
            "INSERT INTO matches (id, letter_id, responder_id, status, match_reason, created_at) \
             VALUES ($1, $2, $3, 'OFFERED', 'reserved', $4)",
        )
        .bind(id)
        .bind(letter)
        .bind(responder)
        .bind(at)
        .execute(s.pool())
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO replies (id, letter_id, responder_id, raw_text, coached_text, status, created_at, updated_at) \
         VALUES ('r-1', 'l-minor', 'u-adult', 'a reply', 'a reply', 'PENDING', $1, $1)",
    )
    .bind(at)
    .execute(s.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO staff_accounts (id, login_id, display_name, role, status, credential_version, dev_seeded, \
         created_at, updated_at, webauthn_user_handle, is_representative) \
         VALUES ('staff-1', 'lead', 'Lead', 'ADMIN', 'ACTIVE', 3, FALSE, $1, $1, 'handle-1', TRUE)",
    )
    .bind(at)
    .execute(s.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO staff_passkeys (id, account_id, credential_id, public_key_cose, alg, sign_count, nickname, created_at) \
         VALUES ('pk-1', 'staff-1', $1, $2, -7, 4, 'lead phone', $3)",
    )
    .bind(vec![7_u8; 16])
    .bind(vec![0xa5_u8, 1, 2])
    .bind(at)
    .execute(s.pool())
    .await
    .unwrap();
    for (id, role, actor) in [
        ("e1", "ADMIN", Some("staff-1")),
        ("e2", "SYSTEM", None),
        ("e3", "MODERATOR", None),
    ] {
        sqlx::query(
            "INSERT INTO moderation_events (id, target_type, target_id, actor_role, actor_id, action, created_at) \
             VALUES ($1, 'LETTER', 'l-minor', $2, $3, 'ADMIN_MODERATED', $4)",
        )
        .bind(id)
        .bind(role)
        .bind(actor)
        .bind(at)
        .execute(s.pool())
        .await
        .unwrap();
    }
    // v15 knows no counselor.
    assert!(
        sqlx::query(
            "INSERT INTO moderation_events (id, target_type, target_id, actor_role, action, created_at) \
             VALUES ('e4', 'LETTER', 'l-minor', 'COUNSELOR', 'X', 0)"
        )
        .execute(s.pool())
        .await
        .is_err()
    );
    let events_before: Vec<String> = s
        .list_moderation_events(Default::default())
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.id)
        .collect();

    // At schema 16 itself the passkey row survived the rebuild; running all
    // pending migrations to schema 19 then retires passkeys and bumps
    // credential_version once.
    assert_eq!(testing::migrate_until(&s, 16).await.unwrap(), 16);
    let passkey_rows =
        sqlx::query("SELECT COUNT(*) AS n FROM staff_passkeys WHERE account_id = 'staff-1'")
            .fetch_one(s.pool())
            .await
            .unwrap()
            .try_get::<i64, _>("n")
            .unwrap();
    assert_eq!(passkey_rows, 1);

    assert_eq!(s.run_migrations().await.unwrap(), 20);
    let report = s.verify_data_contract().await.unwrap();
    assert!(report.ok, "{:?}", report.errors);

    let lead = s.get_staff_account("staff-1").await.unwrap().unwrap();
    assert_eq!(
        (
            lead.login_id.as_str(),
            lead.role,
            lead.credential_version,
            lead.is_representative
        ),
        ("lead", StaffRole::Admin, 4, true)
    );
    assert_eq!(s.counselor_user_id("staff-1").await.unwrap(), None);
    // The audit rows, in their order, and a moderator may counsel now.
    let events_after: Vec<String> = s
        .list_moderation_events(Default::default())
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.id)
        .collect();
    assert_eq!(events_after, events_before);
    assert_eq!(
        s.list_moderation_events(Default::default()).await.unwrap()[2]
            .actor_name
            .as_deref(),
        Some("Lead"),
        "the actor still joins"
    );
    let counselor = staff(&s, "hana", StaffRole::Moderator).await;
    assert_eq!(counselor.role, StaffRole::Moderator);

    // The minor's letter is a counselor letter, its open lease ended; the
    // rest stays as it was.
    assert_eq!(
        s.get_letter("l-minor").await.unwrap().unwrap().pool,
        LetterPool::Counselor
    );
    assert_eq!(
        s.get_letter("l-adult").await.unwrap().unwrap().pool,
        LetterPool::Peer
    );
    assert_eq!(
        text_of(&s, "SELECT status FROM matches WHERE id = $1", "m-1")
            .await
            .as_deref(),
        Some("EXPIRED")
    );
    assert_eq!(
        text_of(&s, "SELECT status FROM matches WHERE id = $1", "m-2")
            .await
            .as_deref(),
        Some("OFFERED")
    );
    assert_eq!(
        s.get_reply("r-1").await.unwrap().unwrap().status,
        ReplyStatus::Pending,
        "left for the moderators"
    );
    for id in ["u-adult", "u-minor"] {
        assert_eq!(
            text_of(&s, "SELECT kind FROM users WHERE id = $1", id)
                .await
                .as_deref(),
            Some("PERSON")
        );
    }
    // (after the minor's own lease on the adult letter elapsed)
    let probe = user(&s).await;
    assert_eq!(
        s.find_available_reply_letters(&probe.id, mins(20), LEASE, 0)
            .await
            .unwrap()
            .iter()
            .map(|p| p.id.as_str())
            .collect::<Vec<_>>(),
        ["l-adult"]
    );
    assert!(
        sqlx::query("UPDATE letters SET pool = 'BOGUS' WHERE id = 'l-adult'")
            .execute(s.pool())
            .await
            .is_err()
    );
}

mod upgrade_to_v16_keeps_passkeys_and_moves_minors_letters {
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn embedded() {
        let (storage, _dir) = hz_storage::testing::temp_storage_at(15).await;
        super::upgrade_to_v16_keeps_passkeys_and_moves_minors_letters(storage.clone()).await;
        storage.close().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn postgres() {
        match hz_storage::testing::postgres_storage_at(15).await {
            Some(storage) => {
                super::upgrade_to_v16_keeps_passkeys_and_moves_minors_letters(storage.clone())
                    .await;
                storage.close().await;
            }
            None => eprintln!(
                "skipped upgrade_to_v16_keeps_passkeys_and_moves_minors_letters::postgres: HZ_TEST_DATABASE_URL is not set"
            ),
        }
    }
}

/// Migration 0020 on a v19 database: existing COUNSELOR accounts become
/// MODERATOR (keeping their three words and linked `counselor_user_id`, with
/// `credential_version + 1`), the retired development `counselor` account is
/// disabled and emptied, `ck_staff_accounts_role` refuses COUNSELOR, and
/// historical `moderation_events` rows with `actor_role = 'COUNSELOR'` still
/// read.
async fn upgrade_to_v20_unifies_counselor_into_moderator(s: SqlStorage) {
    assert_eq!(s.schema_version().await.unwrap(), 19);
    let at = t0().timestamp_millis();
    sqlx::query(
        "INSERT INTO users (id, anonymous_handle, language, age_range, preferred_reply_type, kind, created_at) \
         VALUES ('u-counsel-row', 'Counselor u-counsel-row', 'ko_KR', 'ADULT', 'COMFORT', 'COUNSELOR', $1)",
    )
    .bind(at)
    .execute(s.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO staff_accounts (id, login_id, display_name, role, status, passphrase_digest, \
         passphrase_iterations, credential_version, dev_seeded, created_at, updated_at, is_representative, counselor_user_id) \
         VALUES \
         ('st-rep', 'rep', 'Representative', 'ADMIN', 'ACTIVE', 'digest-rep', 600000, 3, FALSE, $1, $1, TRUE, NULL), \
         ('st-coun', 'tstcounseol', 'Hana', 'COUNSELOR', 'ACTIVE', 'digest-hana', 600000, 2, FALSE, $1, $1, FALSE, 'u-counsel-row'), \
         ('st-dev', 'counselor', 'Dev counselor', 'COUNSELOR', 'ACTIVE', 'digest-dev', 1, 1, TRUE, $1, $1, FALSE, NULL)",
    )
    .bind(at)
    .execute(s.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO moderation_events (id, target_type, target_id, actor_role, actor_id, action, created_at) \
         VALUES ('ev-hist', 'REPLY', 'r-old', 'COUNSELOR', 'st-coun', 'COUNSELOR_REPLIED', $1)",
    )
    .bind(at)
    .execute(s.pool())
    .await
    .unwrap();

    assert_eq!(s.run_migrations().await.unwrap(), 20);
    let report = s.verify_data_contract().await.unwrap();
    assert!(report.ok, "{:?}", report.errors);

    let rep = s.get_staff_account("st-rep").await.unwrap().unwrap();
    assert_eq!(
        (
            rep.role,
            rep.status,
            rep.credential_version,
            rep.is_representative
        ),
        (StaffRole::Admin, StaffAccountStatus::Active, 3, true)
    );

    let hana = s.get_staff_account("st-coun").await.unwrap().unwrap();
    assert_eq!(
        (hana.role, hana.status, hana.credential_version),
        (StaffRole::Moderator, StaffAccountStatus::Active, 3)
    );
    assert_eq!(hana.passphrase_digest.as_deref(), Some("digest-hana"));
    assert_eq!(
        s.counselor_user_id("st-coun").await.unwrap().as_deref(),
        Some("u-counsel-row")
    );

    let dev = s.get_staff_account("st-dev").await.unwrap().unwrap();
    assert_eq!(
        (dev.role, dev.status, dev.has_passphrase()),
        (StaffRole::Moderator, StaffAccountStatus::Disabled, false)
    );

    // CHECK constraint now refuses COUNSELOR in staff_accounts.role.
    assert!(
        sqlx::query(
            "INSERT INTO staff_accounts (id, login_id, display_name, role, status, credential_version, dev_seeded, created_at, updated_at, is_representative) \
             VALUES ('st-bad', 'bad', 'Bad', 'COUNSELOR', 'ACTIVE', 1, FALSE, 0, 0, FALSE)"
        )
        .execute(s.pool())
        .await
        .is_err()
    );

    // Historical COUNSELOR moderation event still reads cleanly.
    let hist = s.list_moderation_events(Default::default()).await.unwrap();
    assert_eq!(hist.len(), 1);
    assert_eq!(hist[0].actor_role, ActorRole::Counselor);
    assert_eq!(hist[0].actor_name.as_deref(), Some("Hana"));

    // Migrated moderator answers a minor's letter using its preserved link.
    let young = minor(&s).await;
    let letter = testing::create_submitted_letter(&s, &young.id, RiskLevel::Normal, mins(1)).await;
    let reply = counselor_reply(&s, &hana, &letter.id, mins(2)).await;
    assert_eq!(reply.responder_id, "u-counsel-row");
    assert_eq!(
        s.dashboard_metrics(t0()).await.unwrap().active_counselors,
        2
    );
}

mod upgrade_to_v20_unifies_counselor_into_moderator {
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn embedded() {
        let (storage, _dir) = hz_storage::testing::temp_storage_at(19).await;
        super::upgrade_to_v20_unifies_counselor_into_moderator(storage.clone()).await;
        storage.close().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn postgres() {
        match hz_storage::testing::postgres_storage_at(19).await {
            Some(storage) => {
                super::upgrade_to_v20_unifies_counselor_into_moderator(storage.clone()).await;
                storage.close().await;
            }
            None => eprintln!(
                "skipped upgrade_to_v20_unifies_counselor_into_moderator::postgres: HZ_TEST_DATABASE_URL is not set"
            ),
        }
    }
}
