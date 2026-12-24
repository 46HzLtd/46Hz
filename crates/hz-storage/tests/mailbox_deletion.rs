//! Deleting a whole mailbox: everything the person wrote and the row that
//! identifies them go in one transaction, on both engines; sealed copies stay
//! only where deleting one letter or comment would have left one too.

#[macro_use]
mod common;

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use chrono::Duration;
use common::*;
use hz_core::crypto::{generate_session_token, hash_session_token, sha256_hex};
use hz_core::moderation::{action, reason, troubling_reason};
use hz_core::{
    ActorRole, HoldTargetType, LetterStatus, ModerationTargetType, ReplyStatus, RiskLevel,
    StaffRole, TranslationTargetType,
};
use hz_storage::{
    DeletedMailbox, HoldItem, MailboxContents, MailboxDeletion, NewComment, NewContentTranslation,
    NewPreservationHold, NewStaffAccount, NewUser, OverrideLetterRisk, PreservationHold,
    RegisterActor, SealCopyFactory, SealCopyFn, SealedCopyInput, SealedCopyPayload, SessionClient,
    SqlStorage, StaffAccount, StaffPassphrase, StorageEngine, StorageError, SubmitCounselorReply,
    SubmitFeedback, testing,
};

dual!(
    everything_the_person_wrote_goes_with_the_mailbox,
    a_troubling_letter_keeps_its_sealed_copy,
    held_writings_keep_a_silent_copy,
    nothing_slips_in_while_the_mailbox_goes,
    without_a_seal_the_mailbox_still_goes,
    staff_delete_a_mailbox_under_their_own_account,
    only_a_persons_mailbox_can_be_deleted,
    people_are_found_by_their_handle,
);

type Seen = Arc<Mutex<Vec<SealedCopyInput>>>;

/// A factory that seals every copy and keeps what it was asked to seal.
fn sealing(seen: &Seen) -> SealCopyFactory {
    let seen = Arc::clone(seen);
    Arc::new(move || {
        let seen = Arc::clone(&seen);
        let seal: SealCopyFn = Box::new(move |input: SealedCopyInput| {
            let payload = SealedCopyPayload {
                sealed: format!(
                    "-----BEGIN 46HZ SEALED RECORD V4-----sealed-{}",
                    input.item_id
                ),
                seal_signer: Some("SIGNER".into()),
                seal_recipients: vec!["RECIPIENT".into()],
                content_sha256: sha256_hex(input.raw_text.as_bytes()),
                raw_sealed: input.raw_sealed.clone(),
            };
            seen.lock().unwrap().push(input);
            Ok(Some(payload))
        });
        Some(seal)
    })
}

fn comment_input(letter_id: &str, author_id: &str, content: &str) -> NewComment {
    NewComment {
        comment_id: hz_core::new_id(),
        letter_id: letter_id.to_owned(),
        author_id: author_id.to_owned(),
        selected_text: "마음".into(),
        content: content.to_owned(),
        max_per_user: 10,
        origin: testing::origin_input(author_id, mins(3)),
        raw_seal: hz_storage::RawSealData::default(),
        mask_state: hz_core::MaskState::Full,
        pending_text: None,
    }
}

fn translation(target_type: TranslationTargetType, id: &str) -> NewContentTranslation {
    NewContentTranslation {
        target_type,
        target_id: id.to_owned(),
        target_locale: "en_US".into(),
        source_locale: Some("ko_KR".into()),
        source_hash: sha256_hex(id),
        translated_text: format!("translation of {id}"),
        model: "test-model".into(),
    }
}

async fn translate(s: &SqlStorage, target_type: TranslationTargetType, id: &str) {
    s.upsert_translation(translation(target_type, id), t0())
        .await
        .unwrap();
}

async fn staff(s: &SqlStorage, login_id: &str, role: StaffRole) -> StaffAccount {
    s.create_staff_account(
        NewStaffAccount {
            login_id: login_id.to_owned(),
            display_name: login_id.to_owned(),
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

async fn hold(s: &SqlStorage, actor: &RegisterActor, targets: Vec<HoldItem>) -> PreservationHold {
    s.create_preservation_hold(
        NewPreservationHold {
            agency: "서울중앙지방검찰청".into(),
            document_number: "2026-보존-41".into(),
            request_sha256: Some(sha256_hex("scan of the request")),
            note: None,
            received_at: t0(),
            hold_days: 60,
            targets,
            actor: actor.clone(),
        },
        mins(4),
    )
    .await
    .unwrap()
}

async fn flag(s: &SqlStorage, letter_id: &str) {
    s.override_letter_risk(
        OverrideLetterRisk {
            letter_id: letter_id.to_owned(),
            risk_level: RiskLevel::High,
            reason: Some("flag letter".into()),
            actor: testing::test_actor(StaffRole::Admin),
        },
        mins(5),
    )
    .await
    .unwrap();
}

/// The tables with a text column that contains `needle`.
async fn tables_with(s: &SqlStorage, needle: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for (table, column) in testing::text_columns(s).await.unwrap() {
        let values = testing::text_values(s, &table, &column).await.unwrap();
        if values.iter().any(|value| value.contains(needle)) {
            found.insert(table);
        }
    }
    found
}

fn tables(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

async fn everything_the_person_wrote_goes_with_the_mailbox(s: SqlStorage) {
    let leaving = user(&s).await;
    let other = user(&s).await;
    let third = user(&s).await;
    const MARK: &str = "떠나는-사람의-글";

    // Their own letters: one sent and answered, one never sent.
    let mut input = testing::draft_input(&leaving.id, RiskLevel::Normal);
    input.raw_text = format!("{MARK} 편지 원문이에요. {}", input.raw_text);
    input.processed_text = format!("{MARK} 편지예요. {}", input.processed_text);
    let sent = testing::submit_draft(&s, input.clone(), t0()).await;
    let own_letter = approved(&s, &leaving.id).await;
    let answer = reply_as(&s, &own_letter.id, &other.id, mins(1)).await;
    s.add_comment(comment_input(&own_letter.id, &leaving.id, MARK), mins(2))
        .await
        .unwrap();
    let draft = s.create_draft(input, mins(2)).await.unwrap();
    for id in [&sent.id, &draft.id] {
        translate(&s, TranslationTargetType::Letter, id).await;
    }

    // What they wrote on somebody else's letter, reported by its author.
    let others_letter = approved(&s, &other.id).await;
    s.claim_letter_for_reply(&others_letter.id, &leaving.id, mins(1), LEASE)
        .await
        .unwrap();
    let mut reply = reply_input(&others_letter.id, &leaving.id);
    reply.raw_text = format!("{MARK} 답장 원문이에요. {}", reply.raw_text);
    reply.coached_text = format!("{MARK} 답장이에요. {}", reply.coached_text);
    let reply = s.submit_reply(reply, mins(1), LEASE).await.unwrap();
    moderate_reply(&s, &reply.id, ReplyStatus::Approved, mins(2), 0).await;
    translate(&s, TranslationTargetType::Reply, &reply.id).await;
    let kept_reply = reply_as(&s, &others_letter.id, &third.id, mins(2)).await;
    s.add_comment(comment_input(&others_letter.id, &leaving.id, MARK), mins(3))
        .await
        .unwrap();
    s.submit_feedback(
        SubmitFeedback {
            reply_id: reply.id.clone(),
            from_user_id: other.id.clone(),
            felt_understood: false,
            helpful: false,
            too_judgmental: true,
            too_much_advice: false,
            report_reason: Some("신고-사유-글".into()),
        },
        mins(4),
    )
    .await
    .unwrap();
    // A letter they were about to answer.
    let claimed = approved(&s, &third.id).await;
    s.claim_letter_for_reply(&claimed.id, &leaving.id, mins(4), LEASE)
        .await
        .unwrap();

    assert_eq!(
        s.mailbox_contents(&leaving.id, 12).await.unwrap(),
        MailboxContents {
            letters: 3,
            replies: 1,
            comments: 2,
            retained_letters: 0,
            retained_until: None,
        }
    );
    let origins = "SELECT COUNT(*) AS n FROM origin_records";
    let origins_before = count(&s, origins).await;

    let seen = Seen::default();
    let done = s
        .delete_mailbox(
            &leaving.id,
            MailboxDeletion::Owner,
            mins(5),
            Some(sealing(&seen)),
        )
        .await
        .unwrap();
    assert_eq!(
        done,
        DeletedMailbox {
            pool_letters: vec![own_letter.id.clone()],
            released_letters: vec![claimed.id.clone()],
        }
    );
    assert!(seen.lock().unwrap().is_empty(), "nothing needed a copy");

    // No text of theirs is left anywhere, and no report reason about it.
    assert_eq!(tables_with(&s, MARK).await, tables(&[]));
    assert_eq!(tables_with(&s, "신고-사유-글").await, tables(&[]));
    assert_eq!(
        tables_with(&s, &leaving.anonymous_handle).await,
        tables(&[])
    );
    // The id stays only in the records with periods of their own.
    assert_eq!(
        tables_with(&s, &leaving.id).await,
        tables(&["moderation_events", "origin_records"])
    );
    assert_eq!(count(&s, origins).await, origins_before);
    assert_eq!(
        count(&s, "SELECT COUNT(*) AS n FROM content_translations").await,
        0
    );
    let code_hash = leaving.migration_code_hash.as_deref().unwrap();
    assert!(
        s.find_user_by_migration_hash(code_hash)
            .await
            .unwrap()
            .is_none(),
        "the transfer code opens nothing"
    );
    assert!(s.list_sessions(&leaving.id).await.unwrap().is_empty());

    // The letter they answered is still there, with the other reply, and the
    // one they held is free for the next person.
    assert!(s.get_letter(&others_letter.id).await.unwrap().is_some());
    assert!(s.get_reply(&kept_reply.id).await.unwrap().is_some());
    assert!(s.get_reply(&reply.id).await.unwrap().is_none());
    assert!(s.get_reply(&answer.id).await.unwrap().is_none());
    s.claim_letter_for_reply(&claimed.id, &other.id, mins(5), LEASE)
        .await
        .unwrap();

    // Audited: the mailbox, each sent letter and the reply. Never the draft.
    assert_event(
        &last_event(&s, ModerationTargetType::User, &leaving.id).await,
        action::MAILBOX_DELETED,
        Some(reason::MAILBOX_DELETED_BY_OWNER),
        Some("ACTIVE"),
        Some("DELETED"),
        ActorRole::System,
    );
    for (kind, id, status) in [
        (ModerationTargetType::Letter, &own_letter.id, "APPROVED"),
        (ModerationTargetType::Letter, &sent.id, sent.status.as_str()),
        (ModerationTargetType::Reply, &reply.id, "APPROVED"),
    ] {
        assert_event(
            &last_event(&s, kind, id).await,
            action::DELETED_WITH_MAILBOX,
            Some(reason::DELETED_WITH_MAILBOX),
            Some(status),
            Some("DELETED"),
            ActorRole::System,
        );
    }
    assert!(
        events_for(&s, ModerationTargetType::Letter, &draft.id)
            .await
            .is_empty()
    );

    // Gone means gone: a second deletion finds nobody.
    assert!(matches!(
        s.delete_mailbox(&leaving.id, MailboxDeletion::Owner, mins(6), None)
            .await,
        Err(StorageError::NotFound)
    ));
    assert!(s.get_user(&other.id).await.unwrap().is_some());
    assert!(s.get_user(&third.id).await.unwrap().is_some());
}

async fn a_troubling_letter_keeps_its_sealed_copy(s: SqlStorage) {
    let leaving = user(&s).await;
    let ordinary = approved(&s, &leaving.id).await;
    let troubling = approved(&s, &leaving.id).await;
    flag(&s, &troubling.id).await;

    // The deletion screen says so beforehand, with the date of the letter's
    // own page.
    let info = s.letter_retention_info(&troubling.id, 12).await.unwrap();
    assert!(info.retained_on_delete && info.retained_until.is_some());
    let contents = s.mailbox_contents(&leaving.id, 12).await.unwrap();
    assert_eq!((contents.letters, contents.retained_letters), (2, 1));
    assert_eq!(contents.retained_until, info.retained_until);

    let seen = Seen::default();
    s.delete_mailbox(
        &leaving.id,
        MailboxDeletion::Owner,
        mins(6),
        Some(sealing(&seen)),
    )
    .await
    .unwrap();
    let copies = std::mem::take(&mut *seen.lock().unwrap());
    assert_eq!(copies.len(), 1, "one copy, of the troubling letter only");
    assert_eq!(copies[0].letter_id, troubling.id);
    assert_eq!(copies[0].raw_text, troubling.raw_text);
    assert_eq!(copies[0].user_id, leaving.id);
    let kept = s.list_sealed_items(0).await.unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].letter_id, troubling.id);
    for id in [&ordinary.id, &troubling.id] {
        assert!(s.get_letter(id).await.unwrap().is_none());
    }
    // The copy goes when its period ends, although nobody owns it any more.
    assert_eq!(s.purge_sealed_items(mins(5)).await.unwrap(), 0);
    assert_eq!(s.purge_sealed_items(mins(6)).await.unwrap(), 1);
}

async fn held_writings_keep_a_silent_copy(s: SqlStorage) {
    let account = staff(&s, "representative", StaffRole::Admin).await;
    let rep = s
        .set_staff_representative(&account.id, true, t0())
        .await
        .unwrap()
        .register_actor();
    let author = user(&s).await;
    let named = user(&s).await; // everything they wrote is covered
    let partly = user(&s).await; // one reply is covered, their comment is not
    let commenter = user(&s).await; // one comment is covered, their reply is not
    let letter = approved(&s, &author.id).await;
    let own = approved(&s, &named.id).await;
    let named_reply = reply_as(&s, &letter.id, &named.id, mins(1)).await;
    let named_comment = s
        .add_comment(comment_input(&letter.id, &named.id, "보전할 댓글"), mins(2))
        .await
        .unwrap();
    let partly_reply = reply_as(&s, &letter.id, &partly.id, mins(3)).await;
    s.add_comment(
        comment_input(&letter.id, &partly.id, "남지 않는 댓글"),
        mins(3),
    )
    .await
    .unwrap();
    reply_as(&s, &letter.id, &commenter.id, mins(3)).await;
    let held_comment = s
        .add_comment(
            comment_input(&letter.id, &commenter.id, "보전할 다른 댓글"),
            mins(3),
        )
        .await
        .unwrap();
    let held = hold(
        &s,
        &rep,
        vec![
            HoldItem::new(HoldTargetType::User, named.id.clone()),
            HoldItem::new(HoldTargetType::Reply, partly_reply.id.clone()),
            HoldItem::new(HoldTargetType::Comment, held_comment.id.clone()),
        ],
    )
    .await;
    // Nothing the person sees tells that a request exists.
    assert_eq!(
        s.mailbox_contents(&named.id, 12)
            .await
            .unwrap()
            .retained_letters,
        0
    );

    let seen = Seen::default();
    let done = s
        .delete_mailbox(
            &named.id,
            MailboxDeletion::Owner,
            mins(6),
            Some(sealing(&seen)),
        )
        .await
        .unwrap();
    assert_eq!(done.pool_letters, vec![own.id.clone()]);
    let copies = std::mem::take(&mut *seen.lock().unwrap());
    assert_eq!(copies.len(), 3, "their letter, their reply, their comment");
    assert!(copies.iter().all(|c| c.user_id == named.id));
    assert_eq!(
        copies
            .iter()
            .map(|c| c.troubling_reason.as_str())
            .collect::<Vec<_>>(),
        [
            troubling_reason::PRESERVATION_HOLD,
            troubling_reason::PRESERVATION_HOLD_REPLY,
            troubling_reason::PRESERVATION_HOLD_COMMENT,
        ]
    );
    assert_eq!(copies[0].letter_id, own.id);
    assert_eq!(copies[0].raw_text, own.raw_text);
    // Each writing under somebody else's letter has a copy of its own, found
    // by its own id, with nothing of the letter or of anyone else in it.
    for (copy, id) in [
        (&copies[1], &named_reply.id),
        (&copies[2], &named_comment.id),
    ] {
        assert_eq!(&copy.item_id, id);
        assert_eq!(copy.letter_id, letter.id);
        assert_eq!(copy.raw_text, "", "somebody else's letter is not kept");
        assert_eq!(copy.replies.len() + copy.comments.len(), 1);
    }
    assert_eq!(copies[1].replies[0].raw_text, named_reply.raw_text);
    assert_eq!(copies[2].comments[0].content, named_comment.content);

    for (person, kept) in [(&partly, &partly_reply.id), (&commenter, &held_comment.id)] {
        s.delete_mailbox(
            &person.id,
            MailboxDeletion::Owner,
            mins(7),
            Some(sealing(&seen)),
        )
        .await
        .unwrap();
        let copies = std::mem::take(&mut *seen.lock().unwrap());
        assert_eq!(copies.len(), 1, "only what a request names");
        assert_eq!(&copies[0].item_id, kept);
    }

    // Kept for the request only: in no staff list, and attached to it.
    assert!(s.list_sealed_items(0).await.unwrap().is_empty());
    assert_eq!(
        count(
            &s,
            "SELECT COUNT(*) AS n FROM sealed_items si WHERE si.hold_only = TRUE AND EXISTS \
             (SELECT 1 FROM hold_items hi WHERE hi.target_type = 'SEALED_COPY' AND hi.target_id = si.id)",
        )
        .await,
        5
    );
    assert_eq!(s.purge_sealed_items(mins(10_000_000)).await.unwrap(), 0);

    // When the request ends, nothing of theirs is left.
    s.release_preservation_hold(&held.id, &rep, mins(8))
        .await
        .unwrap();
    assert_eq!(count(&s, "SELECT COUNT(*) AS n FROM sealed_items").await, 0);
}

/// Everything another request may do to the same rows at the same moment: the
/// mailbox goes, nothing is left behind, and nobody gets a database error.
async fn nothing_slips_in_while_the_mailbox_goes(s: SqlStorage) {
    let other = user(&s).await;
    s.create_session(
        &other.id,
        &hash_session_token(&generate_session_token()),
        SessionClient::Web,
        t0(),
    )
    .await
    .unwrap();
    for round in 0..12 {
        let leaving = user(&s).await;
        // Nobody but `other` has a session: the daemon counts this mailbox as
        // one to empty.
        s.mark_sessionless_mailboxes(t0()).await.unwrap();
        let first = approved(&s, &leaving.id).await;
        let second = approved(&s, &leaving.id).await;
        let theirs = approved(&s, &other.id).await;
        let reply = reply_as(&s, &theirs.id, &leaving.id, mins(1)).await;
        moderate_reply(&s, &reply.id, ReplyStatus::Approved, mins(2), 0).await;
        // Somebody else's reply and comments, under a letter of theirs.
        let answer = reply_as(&s, &second.id, &other.id, mins(1)).await;
        moderate_reply(&s, &answer.id, ReplyStatus::Approved, mins(2), 0).await;
        let mut comments = Vec::new();
        for (letter, author) in [
            (&second.id, &other.id),
            (&second.id, &other.id),
            (&theirs.id, &leaving.id),
        ] {
            comments.push(
                s.add_comment(comment_input(letter, author, "댓글"), mins(2))
                    .await
                    .unwrap(),
            );
        }
        let feedback = |reply_id: &str, from: &str| SubmitFeedback {
            reply_id: reply_id.to_owned(),
            from_user_id: from.to_owned(),
            felt_understood: true,
            helpful: true,
            too_judgmental: false,
            too_much_advice: false,
            report_reason: Some("reported meanwhile".into()),
        };

        let token_hash = hash_session_token(&generate_session_token());
        let (gone, letter, draft, session, received, given, risk, late, comment, expiry, unsent) = tokio::join!(
            s.delete_mailbox(&leaving.id, MailboxDeletion::Owner, mins(3), None),
            s.delete_letter(&leaving.id, &first.id, mins(3)),
            s.create_draft(
                testing::draft_input(&leaving.id, RiskLevel::Normal),
                mins(3)
            ),
            s.create_session(&leaving.id, &token_hash, SessionClient::Web, mins(3),),
            s.submit_feedback(feedback(&reply.id, &other.id), mins(3)),
            s.submit_feedback(feedback(&answer.id, &leaving.id), mins(3)),
            s.override_letter_risk(
                OverrideLetterRisk {
                    letter_id: second.id.clone(),
                    risk_level: RiskLevel::High,
                    reason: None,
                    actor: testing::test_actor(StaffRole::Admin),
                },
                mins(3),
            ),
            s.upsert_translation(
                translation(TranslationTargetType::Reply, &reply.id),
                mins(3)
            ),
            s.delete_comment(&comments[2].id, &other.id),
            // The daemon's runs: this mailbox has had no session for long.
            s.delete_expired_mailbox_letters(mins(3), mins(3), None, 100),
            s.purge_unsent_drafts(mins(4)),
        );
        gone.unwrap_or_else(|error| panic!("round {round}: {error:?}"));
        for outcome in [
            letter.map(|_| ()),
            received.map(|_| ()),
            given.map(|_| ()),
            risk.map(|_| ()),
            late.map(|_| ()),
            comment,
            expiry.map(|_| ()),
            unsent.map(|_| ()),
        ] {
            assert!(
                matches!(outcome, Ok(()) | Err(StorageError::NotFound)),
                "round {round}: {outcome:?}"
            );
        }
        // These two only ever fail because the person is gone.
        drop((draft, session));

        assert!(s.get_user(&leaving.id).await.unwrap().is_none());
        for sql in [
            "SELECT COUNT(*) AS n FROM letters WHERE author_id = '{}'",
            "SELECT COUNT(*) AS n FROM replies WHERE responder_id = '{}'",
            "SELECT COUNT(*) AS n FROM user_sessions WHERE user_id = '{}'",
        ] {
            assert_eq!(
                count(&s, &sql.replace("{}", &leaving.id)).await,
                0,
                "round {round}: {sql}"
            );
        }
        assert_eq!(
            count(&s, "SELECT COUNT(*) AS n FROM content_translations").await,
            0,
            "round {round}: a translation outlived its reply"
        );
    }
}

async fn without_a_seal_the_mailbox_still_goes(s: SqlStorage) {
    let leaving = user(&s).await;
    let letter = approved(&s, &leaving.id).await;
    flag(&s, &letter.id).await;
    s.delete_mailbox(&leaving.id, MailboxDeletion::Owner, mins(6), None)
        .await
        .unwrap();
    assert!(s.get_user(&leaving.id).await.unwrap().is_none());
    assert!(s.get_letter(&letter.id).await.unwrap().is_none());
    assert_eq!(count(&s, "SELECT COUNT(*) AS n FROM sealed_items").await, 0);
}

async fn staff_delete_a_mailbox_under_their_own_account(s: SqlStorage) {
    let leaving = user(&s).await;
    let letter = approved(&s, &leaving.id).await;
    let admin = testing::test_actor(StaffRole::Admin);
    s.suspend_user(&leaving.id, None, &admin, mins(1))
        .await
        .unwrap();
    s.delete_mailbox(
        &leaving.id,
        MailboxDeletion::Staff {
            actor: &admin,
            reason: "본인이 이메일로 요청",
        },
        mins(2),
        None,
    )
    .await
    .unwrap();
    assert!(s.get_user(&leaving.id).await.unwrap().is_none());
    assert_event(
        &last_event(&s, ModerationTargetType::User, &leaving.id).await,
        action::MAILBOX_DELETED,
        Some("본인이 이메일로 요청"),
        Some("SUSPENDED"),
        Some("DELETED"),
        ActorRole::Admin,
    );
    // The letter only says that it went with the mailbox.
    assert_event(
        &last_event(&s, ModerationTargetType::Letter, &letter.id).await,
        action::DELETED_WITH_MAILBOX,
        Some(reason::DELETED_WITH_MAILBOX),
        Some(LetterStatus::Approved.as_str()),
        Some("DELETED"),
        ActorRole::System,
    );
}

async fn only_a_persons_mailbox_can_be_deleted(s: SqlStorage) {
    let counselor = staff(&s, "counselor", StaffRole::Moderator).await;
    let minor = s
        .create_user(
            NewUser {
                age_range: hz_core::AgeRange::Under18,
                ..testing::new_user_input()
            },
            t0(),
        )
        .await
        .unwrap();
    let letter = testing::create_submitted_letter(&s, &minor.id, RiskLevel::Normal, t0()).await;
    let row = hz_core::new_id();
    let reply = s
        .submit_counselor_reply(
            SubmitCounselorReply {
                reply_id: hz_core::new_id(),
                letter_id: letter.id.clone(),
                counselor_user_id: row.clone(),
                text: "편지를 보내줘서 고마워요. 천천히 이야기해 줘도 괜찮아요.".into(),
                actor: counselor.actor(),
                origin: testing::origin_input(&row, mins(1)),
                raw_seal: hz_storage::RawSealData::default(),
            },
            mins(1),
            0,
        )
        .await
        .unwrap()
        .reply;
    for id in [row.as_str(), "nobody"] {
        assert!(matches!(
            s.delete_mailbox(id, MailboxDeletion::Owner, mins(2), None)
                .await,
            Err(StorageError::NotFound)
        ));
        assert!(matches!(
            s.mailbox_contents(id, 12).await,
            Err(StorageError::NotFound)
        ));
    }
    assert!(s.get_reply(&reply.id).await.unwrap().is_some());
    // The 14 to 17 year old's own mailbox goes with the counselor's reply; a
    // counselor-pool letter was in no peer's pool.
    let done = s
        .delete_mailbox(&minor.id, MailboxDeletion::Owner, mins(3), None)
        .await
        .unwrap();
    assert_eq!(done, DeletedMailbox::default());
    assert!(s.get_reply(&reply.id).await.unwrap().is_none());
    assert_eq!(
        s.counselor_user_id(&counselor.id).await.unwrap(),
        Some(row),
        "the counselor's row stays"
    );
}

async fn people_are_found_by_their_handle(s: SqlStorage) {
    let first = user(&s).await;
    let second = user(&s).await;
    let ids = async |text: &str| {
        s.find_users_by_handle(text, 0)
            .await
            .unwrap()
            .into_iter()
            .map(|row| row.id)
            .collect::<Vec<_>>()
    };
    let code = first.anonymous_handle.split(' ').next_back().unwrap();
    assert_eq!(ids(&first.anonymous_handle).await, vec![first.id.clone()]);
    assert!(
        ids(&format!(" {} ", code.to_lowercase()))
            .await
            .contains(&first.id)
    );
    assert_eq!(ids("letter").await.len(), 2);
    assert!(ids("letter").await.contains(&second.id));
    for nobody in ["", "  ", "%", "_", "!", "Letter_"] {
        assert!(ids(nobody).await.is_empty(), "{nobody:?}");
    }
}
