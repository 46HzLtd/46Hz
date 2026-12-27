//! Requests from authorities (plan P9, migration 0011): the hash-chained
//! register that refuses direct changes, preservation requests that stop the
//! purges and never show, provisions that carry exactly what a paper names
//! (an emergency one the text too, when the rescue needs it), and the
//! representative-only rule.

#[macro_use]
mod common;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Duration, Months, Utc};
use common::*;
use hz_core::compliance::{DisclosureBundle, REGISTER_GENESIS_HASH};
use hz_core::crypto::sha256_hex;
use hz_core::moderation::troubling_reason;
use hz_core::{
    DisclosureGround, DisclosureItemKind, HoldEnd, HoldTargetType, OriginTargetType,
    RegisterEntryKind, RiskLevel, StaffAccountStatus, StaffEventAction, StaffRole,
};
use hz_storage::{
    BuildBundleFn, BundleDraft, DeleteLetterOutcome, Dialect, DisclosureNotice, DisclosureTarget,
    HoldItem, MailboxDeletion, NewComment, NewDisclosure, NewPreservationHold, NewStaffAccount,
    OverrideLetterRisk, OwnRecordsRequest, PreservationHold, RegisterActor, SealCopyFactory,
    SealCopyFn, SealedCopyInput, SealedCopyPayload, SealedTextValue, SqlStorage, StaffAccount,
    StaffAccountUpdate, StaffPassphrase, StorageEngine, StorageError, testing,
};

dual!(
    register_chain_verifies_and_refuses_direct_changes,
    only_the_representative_may_use_requests,
    preservation_blocks_the_purges_until_it_ends,
    a_letter_deleted_under_a_hold_keeps_a_silent_copy,
    a_comment_deleted_under_a_hold_keeps_a_silent_copy,
    a_kept_reply_or_comment_can_still_be_provided,
    a_deleted_letter_keeps_one_copy_for_each_covered_writing,
    a_request_about_the_letter_does_not_keep_the_comment,
    a_kept_copy_stays_until_every_request_about_it_ends,
    deleting_a_comment_twice_never_shows_a_request,
    export_carries_only_the_named_items,
    an_emergency_provision_may_carry_the_text,
    provisions_show_in_my_records_only_when_marked_visible,
    the_report_counts_without_naming,
    a_person_gets_their_own_records_by_number,
    an_own_records_answer_never_shows_a_preservation_request,
    a_record_past_its_period_is_gone_for_everybody_but_the_representative,
    a_record_without_a_seal_still_brings_the_text,
);

const SIGNER: &str = "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF";
const RECIPIENT: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const SIGNATURE: &str =
    "-----BEGIN 46HZ SERVER SIGNATURE V4-----\ntest\n-----END 46HZ SERVER SIGNATURE V4-----\n";

fn armored(marker: &str) -> String {
    format!(
        "-----BEGIN 46HZ SEALED RECORD V4-----\n{marker}\n-----END 46HZ SEALED RECORD V4-----\n"
    )
}

fn far_future() -> DateTime<Utc> {
    t0().checked_add_months(Months::new(240)).unwrap()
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
            enrollment_expires_at: Some(t0() + chrono::Duration::days(7)),
            dev_seeded: false,
        },
        None,
        t0(),
    )
    .await
    .unwrap()
}

/// An ADMIN account marked as the representative's, as the server console
/// does it.
async fn representative(s: &SqlStorage) -> RegisterActor {
    let account = staff(s, "representative", StaffRole::Admin).await;
    let marked = s
        .set_staff_representative(&account.id, true, t0())
        .await
        .unwrap();
    assert!(marked.is_representative && marked.may_receive_requests());
    marked.register_actor()
}

/// Turns the origin record of a target into a sealed one (the test engine
/// writes `NO_KEY` records): `marker` stands for the ciphertext.
async fn seal_origin(s: &SqlStorage, target_type: OriginTargetType, target_id: &str, marker: &str) {
    let done = sqlx::query(
        "UPDATE origin_records SET seal_state = 'SEALED', sealed = $1, seal_signer = $2 \
         WHERE target_type = $3 AND target_id = $4",
    )
    .bind(armored(marker))
    .bind(SIGNER)
    .bind(target_type.as_str())
    .bind(target_id)
    .execute(s.pool())
    .await
    .unwrap();
    assert_eq!(done.rows_affected(), 1);
}

fn hold_input(actor: &RegisterActor, targets: Vec<HoldItem>) -> NewPreservationHold {
    NewPreservationHold {
        agency: "서울중앙지방검찰청".into(),
        document_number: "2026-보존-17".into(),
        request_sha256: Some(sha256_hex("scan of the request")),
        note: None,
        received_at: t0(),
        hold_days: 60,
        targets,
        actor: actor.clone(),
    }
}

async fn hold(s: &SqlStorage, actor: &RegisterActor, targets: Vec<HoldItem>) -> PreservationHold {
    s.create_preservation_hold(hold_input(actor, targets), mins(1))
        .await
        .unwrap()
}

fn target(target_type: OriginTargetType, id: &str, origin: bool, text: bool) -> DisclosureTarget {
    DisclosureTarget {
        target_type,
        target_id: id.to_owned(),
        origin,
        text,
    }
}

fn disclosure(
    actor: &RegisterActor,
    ground: DisclosureGround,
    targets: Vec<DisclosureTarget>,
) -> NewDisclosure {
    NewDisclosure {
        ground,
        agency: "서울중앙지방법원".into(),
        document_number: "2026-영장-204".into(),
        request_sha256: Some(sha256_hex("scan of the warrant")),
        period_from: None,
        period_to: None,
        note: None,
        targets,
        notice: DisclosureNotice::default(),
        actor: actor.clone(),
    }
}

/// Visible from `from`, without secrecy or a reason.
fn notice(from: Option<DateTime<Utc>>) -> DisclosureNotice {
    DisclosureNotice {
        from,
        ..DisclosureNotice::default()
    }
}

/// What the server's builder does, without real keys: "seals" each text
/// (the marker never contains the text) and builds the signed bundle.
fn builder() -> BuildBundleFn {
    Box::new(|draft: BundleDraft| {
        let sealed = draft
            .texts
            .iter()
            .map(|text| SealedTextValue {
                item_id: text.item_id.clone(),
                sealed: armored(&format!("sealed text of {}", text.item_id)),
            })
            .collect();
        draft.into_bundle(sealed, Some(SIGNER), &[RECIPIENT.to_owned()], |_| {
            Ok(Some(SIGNATURE.to_owned()))
        })
    })
}

/// A seal callback for deletions that remembers what it was given.
fn capturing_seal(seen: &Arc<Mutex<Vec<SealedCopyInput>>>) -> SealCopyFn {
    let seen = Arc::clone(seen);
    Box::new(move |input: SealedCopyInput| {
        let payload = SealedCopyPayload {
            sealed: armored(&format!("copy {}", input.item_id)),
            seal_signer: Some(SIGNER.to_owned()),
            seal_recipients: vec![RECIPIENT.to_owned()],
            content_sha256: sha256_hex(input.raw_text.as_bytes()),
            raw_sealed: input.raw_sealed.clone(),
        };
        seen.lock().unwrap().push(input);
        Ok(Some(payload))
    })
}

fn comment_input(letter_id: &str, author_id: &str, minute: i64) -> NewComment {
    NewComment {
        comment_id: hz_core::new_id(),
        letter_id: letter_id.to_owned(),
        author_id: author_id.to_owned(),
        selected_text: "마음".into(),
        content: "이 문장이 오래 남아요.".into(),
        max_per_user: 10,
        origin: testing::origin_input(author_id, mins(minute)),
        raw_seal: hz_storage::RawSealData::default(),
        mask_state: hz_core::MaskState::Full,
        pending_text: None,
    }
}

fn is_validation(error: &StorageError, field: &str, code: &str) -> bool {
    matches!(error, StorageError::Validation { field: f, code: c } if f == field && c == code)
}

async fn register_len(s: &SqlStorage) -> i64 {
    count(s, "SELECT COUNT(*) AS n FROM disclosure_register").await
}

async fn register_chain_verifies_and_refuses_direct_changes(s: SqlStorage) {
    // An empty register is a valid chain.
    let empty = s.verify_disclosure_register().await.unwrap();
    assert!(empty.ok());
    assert_eq!((empty.verified, empty.head.seq), (0, 0));
    assert_eq!(empty.head.entry_hash, REGISTER_GENESIS_HASH);

    let rep = representative(&s).await;
    let author = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let held = hold(
        &s,
        &rep,
        vec![HoldItem::new(HoldTargetType::Letter, letter.id.clone())],
    )
    .await;
    s.extend_preservation_hold(&held.id, 30, &rep, mins(2))
        .await
        .unwrap();
    s.release_preservation_hold(&held.id, &rep, mins(3))
        .await
        .unwrap();
    // A second preservation request is entry 4.
    let second = s
        .create_preservation_hold(
            hold_input(
                &rep,
                vec![HoldItem::new(HoldTargetType::User, author.id.clone())],
            ),
            mins(4),
        )
        .await
        .unwrap();
    let entries = s.list_register_entries(0, 0).await.unwrap();
    assert_eq!(
        entries.iter().map(|e| e.kind).collect::<Vec<_>>(),
        [
            RegisterEntryKind::Preservation,
            RegisterEntryKind::PreservationExtended,
            RegisterEntryKind::PreservationReleased,
            RegisterEntryKind::Preservation,
        ]
    );
    assert_eq!(entries[3].seq, 4);
    assert_eq!(entries[3].hold_id.as_deref(), Some(second.id.as_str()));
    assert_eq!(entries[0].prev_hash, REGISTER_GENESIS_HASH);
    for pair in entries.windows(2) {
        assert_eq!(pair[1].seq, pair[0].seq + 1);
        assert_eq!(pair[1].prev_hash, pair[0].entry_hash);
    }
    for entry in &entries[..3] {
        assert_eq!(entry.hold_id.as_deref(), Some(held.id.as_str()));
        assert_eq!(entry.staff_id.as_deref(), Some(rep.account_id.as_str()));
        assert_eq!(entry.staff_login.as_deref(), Some("representative"));
    }
    let first = entries[0].parsed_payload().unwrap();
    assert_eq!(first.ground, Some(DisclosureGround::Preservation));
    assert_eq!(first.items.len(), 1);
    assert_eq!(first.items[0].target_id, letter.id);
    assert_eq!(s.list_register_entries(2, 1).await.unwrap()[0].seq, 3);

    let verified = s.verify_disclosure_register().await.unwrap();
    assert!(verified.ok(), "{verified:?}");
    assert_eq!((verified.verified, verified.head.seq), (4, 4));
    assert_eq!(verified.head.entry_hash, entries[3].entry_hash);

    // Direct SQL: nothing in the register can be changed, removed, replaced
    // or put anywhere but at the end.
    let mut refused = vec![
        "UPDATE disclosure_register SET payload = '{}' WHERE seq = 1",
        "UPDATE disclosure_register SET seq = 9 WHERE seq = 4",
        "DELETE FROM disclosure_register WHERE seq = 4",
        "DELETE FROM disclosure_register",
        "INSERT INTO disclosure_register (seq, id, kind, created_at, payload, prev_hash, entry_hash) \
         VALUES (2, 'forged', 'RECEIPT', 0, '{}', 'x', 'y')",
        "INSERT INTO disclosure_register (seq, id, kind, created_at, payload, prev_hash, entry_hash) \
         VALUES (9, 'forged', 'RECEIPT', 0, '{}', 'x', 'y')",
    ];
    match s.dialect() {
        Dialect::Sqlite => refused.push(
            "INSERT OR REPLACE INTO disclosure_register (seq, id, kind, created_at, payload, prev_hash, entry_hash) \
             VALUES (1, 'forged', 'RECEIPT', 0, '{}', 'x', 'y')",
        ),
        Dialect::Postgres => refused.push("TRUNCATE disclosure_register"),
    }
    for sql in refused {
        let outcome = sqlx::query(sql).execute(s.pool()).await;
        assert!(outcome.is_err(), "accepted: {sql}");
    }
    assert_eq!(register_len(&s).await, 4);
    assert!(s.verify_disclosure_register().await.unwrap().ok());
    // The storage error names the rule, not a row.
    let error = sqlx::query("DELETE FROM disclosure_register WHERE seq = 1")
        .execute(s.pool())
        .await
        .map_err(StorageError::from)
        .unwrap_err();
    assert!(
        matches!(&error, StorageError::Database(message) if message.contains("append-only")),
        "{error:?}"
    );

    // Someone who can also drop the trigger still cannot hide a change: the
    // chain breaks at the entry that was touched.
    let drop_trigger = match s.dialect() {
        Dialect::Sqlite => "DROP TRIGGER disclosure_register_no_update",
        Dialect::Postgres => "DROP TRIGGER disclosure_register_no_update ON disclosure_register",
    };
    sqlx::query(drop_trigger).execute(s.pool()).await.unwrap();
    sqlx::query(
        "UPDATE disclosure_register SET payload = '{\"agency\":\"changed\"}' WHERE seq = 2",
    )
    .execute(s.pool())
    .await
    .unwrap();
    let broken = s.verify_disclosure_register().await.unwrap();
    assert!(!broken.ok());
    assert_eq!(broken.fault_seq, Some(2));
    assert_eq!((broken.verified, broken.head.seq), (1, 1));
    assert_eq!(broken.head.entry_hash, entries[0].entry_hash);
    assert!(broken.fault.unwrap().contains("entry 2"));
}

async fn only_the_representative_may_use_requests(s: SqlStorage) {
    let admin = staff(&s, "other-admin", StaffRole::Admin).await;
    let moderator = staff(&s, "moderator", StaffRole::Moderator).await;
    assert!(!admin.is_representative && !admin.may_receive_requests());
    let author = user(&s).await;
    let letter = approved(&s, &author.id).await;
    seal_origin(&s, OriginTargetType::Letter, &letter.id, "ORIGIN").await;
    let targets = || vec![HoldItem::new(HoldTargetType::Letter, letter.id.clone())];
    let named = || vec![target(OriginTargetType::Letter, &letter.id, true, false)];

    // Only an ADMIN can be marked, and unknown accounts are not found.
    let refused = s
        .set_staff_representative(&moderator.id, true, t0())
        .await
        .unwrap_err();
    assert!(is_validation(&refused, "role", "not_admin"), "{refused:?}");
    assert!(matches!(
        s.set_staff_representative("no-such-account", true, t0())
            .await,
        Err(StorageError::NotFound)
    ));

    let rep = representative(&s).await;
    let held = hold(&s, &rep, targets()).await;
    let export = s
        .export_disclosure(
            disclosure(&rep, DisclosureGround::Warrant, named()),
            builder(),
            mins(2),
        )
        .await
        .unwrap();
    let before = register_len(&s).await;

    // Another admin, a moderator and an unknown account get `Forbidden` from
    // every request operation, and nothing is written.
    let unknown = RegisterActor {
        account_id: "no-such-account".into(),
        login_id: "ghost".into(),
    };
    for other in [admin.register_actor(), moderator.register_actor(), unknown] {
        let forbidden = |result: Result<(), StorageError>| {
            assert!(
                matches!(result, Err(StorageError::Forbidden)),
                "{} was not refused: {result:?}",
                other.login_id
            );
        };
        forbidden(
            s.create_preservation_hold(hold_input(&other, targets()), mins(3))
                .await
                .map(|_| ()),
        );
        forbidden(
            s.extend_preservation_hold(&held.id, 30, &other, mins(3))
                .await
                .map(|_| ()),
        );
        forbidden(
            s.release_preservation_hold(&held.id, &other, mins(3))
                .await
                .map(|_| ()),
        );
        forbidden(
            s.export_disclosure(
                disclosure(&other, DisclosureGround::Warrant, named()),
                builder(),
                mins(3),
            )
            .await
            .map(|_| ()),
        );
        forbidden(
            s.record_disclosure_receipt(&export.case.id, &sha256_hex("receipt"), &other, mins(3))
                .await
                .map(|_| ()),
        );
        forbidden(
            s.update_disclosure_notice(&export.case.id, notice(Some(mins(3))), &other, mins(3))
                .await
                .map(|_| ()),
        );
    }

    assert_eq!(register_len(&s).await, before);
    assert_eq!(
        count(&s, "SELECT COUNT(*) AS n FROM preservation_holds").await,
        1
    );
    assert_eq!(
        count(&s, "SELECT COUNT(*) AS n FROM disclosure_cases").await,
        1
    );

    // Marking another admin moves the mark; both changes are on the trail.
    let moved = s
        .set_staff_representative(&admin.id, true, mins(4))
        .await
        .unwrap();
    assert!(moved.is_representative);
    let old = s.get_staff_account(&rep.account_id).await.unwrap().unwrap();
    assert!(!old.is_representative);
    assert!(matches!(
        s.release_preservation_hold(&held.id, &rep, mins(5)).await,
        Err(StorageError::Forbidden)
    ));
    let actions = |events: Vec<hz_storage::StaffAccountEvent>| {
        events.into_iter().map(|e| e.action).collect::<Vec<_>>()
    };
    assert_eq!(
        actions(
            s.list_staff_account_events(&rep.account_id, 0)
                .await
                .unwrap()
        )[..2],
        [
            StaffEventAction::RepresentativeCleared,
            StaffEventAction::RepresentativeSet
        ]
    );
    assert_eq!(
        actions(s.list_staff_account_events(&admin.id, 0).await.unwrap())[0],
        StaffEventAction::RepresentativeSet
    );

    // A representative who is disabled or demoted is no longer one.
    let new_rep = admin.register_actor();
    s.update_staff_account(
        &admin.id,
        StaffAccountUpdate {
            status: Some(StaffAccountStatus::Disabled),
            ..StaffAccountUpdate::default()
        },
        Some(&old.actor()),
        mins(6),
    )
    .await
    .unwrap();
    assert!(matches!(
        s.release_preservation_hold(&held.id, &new_rep, mins(7))
            .await,
        Err(StorageError::Forbidden)
    ));
    s.update_staff_account(
        &admin.id,
        StaffAccountUpdate {
            status: Some(StaffAccountStatus::Active),
            role: Some(StaffRole::Moderator),
            ..StaffAccountUpdate::default()
        },
        Some(&old.actor()),
        mins(8),
    )
    .await
    .unwrap();
    let demoted = s.get_staff_account(&admin.id).await.unwrap().unwrap();
    assert!(!demoted.is_representative, "the mark goes with the role");
    assert!(
        actions(s.list_staff_account_events(&admin.id, 0).await.unwrap())
            .contains(&StaffEventAction::RepresentativeCleared)
    );
    // Clearing a mark that is not set changes nothing.
    let events_before = s
        .list_staff_account_events(&admin.id, 0)
        .await
        .unwrap()
        .len();
    s.set_staff_representative(&admin.id, false, mins(9))
        .await
        .unwrap();
    assert_eq!(
        s.list_staff_account_events(&admin.id, 0)
            .await
            .unwrap()
            .len(),
        events_before
    );
}

async fn preservation_blocks_the_purges_until_it_ends(s: SqlStorage) {
    let rep = representative(&s).await;
    let author = user(&s).await;
    let responder = user(&s).await;
    let held_letter = approved(&s, &author.id).await;
    let free_letter = approved(&s, &author.id).await;
    let reply = reply_as(&s, &free_letter.id, &responder.id, mins(1)).await;
    // Troubling from its confirmation.
    let troubling = testing::create_submitted_letter(&s, &author.id, RiskLevel::High, t0()).await;

    // A target that does not exist is refused, and nothing is recorded.
    let missing = s
        .create_preservation_hold(
            hold_input(
                &rep,
                vec![
                    HoldItem::new(HoldTargetType::Letter, held_letter.id.clone()),
                    HoldItem::new(HoldTargetType::Reply, "no-such-reply"),
                ],
            ),
            mins(2),
        )
        .await
        .unwrap_err();
    assert!(
        is_validation(&missing, "targets[1]", "not_found"),
        "{missing:?}"
    );
    assert_eq!(register_len(&s).await, 0);

    let held = hold(
        &s,
        &rep,
        vec![
            HoldItem::new(HoldTargetType::Letter, held_letter.id.clone()),
            HoldItem::new(HoldTargetType::Letter, troubling.id.clone()),
            HoldItem::new(HoldTargetType::User, responder.id.clone()),
        ],
    )
    .await;
    assert!(held.is_active());
    assert_eq!(held.expires_at, t0() + Duration::days(60));
    assert_eq!(held.items.len(), 3);
    assert_eq!(held.staff_login, "representative");

    // Every purge skips what the request names: only the unnamed ordinary
    // record goes, however old the cutoff makes everything look.
    assert_eq!(s.purge_origin_records(far_future()).await.unwrap(), 1);
    assert_eq!(
        s.purge_troubling_origin_records(far_future())
            .await
            .unwrap(),
        0
    );
    for (kind, id) in [
        (OriginTargetType::Letter, &held_letter.id),
        (OriginTargetType::Letter, &troubling.id),
        (OriginTargetType::Reply, &reply.id),
    ] {
        assert_eq!(
            s.list_origin_records(kind, id).await.unwrap().len(),
            1,
            "{kind} {id} was purged under a request"
        );
    }
    assert!(
        s.list_origin_records(OriginTargetType::Letter, &free_letter.id)
            .await
            .unwrap()
            .is_empty()
    );

    // One extension, 30 days; a second one is refused.
    let extended = s
        .extend_preservation_hold(&held.id, 30, &rep, mins(3))
        .await
        .unwrap();
    assert_eq!(extended.expires_at, t0() + Duration::days(90));
    assert_eq!(extended.extended_at, Some(mins(3)));
    assert!(matches!(
        s.extend_preservation_hold(&held.id, 30, &rep, mins(4))
            .await,
        Err(StorageError::Conflict(_))
    ));

    // The request stays active until the sweep ends it at its expiry.
    let day = |n: i64| t0() + Duration::days(n);
    assert!(
        s.expire_preservation_holds(day(90) - Duration::seconds(1))
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(s.purge_origin_records(far_future()).await.unwrap(), 0);
    let ended = s.expire_preservation_holds(day(90)).await.unwrap();
    assert_eq!(ended.len(), 1);
    assert_eq!(ended[0].id, held.id);
    assert_eq!(ended[0].end, Some(HoldEnd::Expired));
    assert_eq!(ended[0].released_at, Some(day(90)));
    assert!(!ended[0].is_active());
    assert!(
        s.expire_preservation_holds(day(91))
            .await
            .unwrap()
            .is_empty()
    );
    let last = s.list_register_entries(0, 0).await.unwrap().pop().unwrap();
    assert_eq!(last.kind, RegisterEntryKind::PreservationExpired);
    assert_eq!((last.staff_id, last.staff_login), (None, None));
    assert_eq!(last.hold_id.as_deref(), Some(held.id.as_str()));

    // Released: the ordinary rules apply again.
    assert_eq!(s.purge_origin_records(far_future()).await.unwrap(), 2);
    assert_eq!(
        s.purge_troubling_origin_records(far_future())
            .await
            .unwrap(),
        1
    );
    // An ended request can be neither released nor extended.
    assert!(matches!(
        s.release_preservation_hold(&held.id, &rep, day(92)).await,
        Err(StorageError::Conflict(_))
    ));
    assert!(matches!(
        s.extend_preservation_hold(&held.id, 30, &rep, day(92))
            .await,
        Err(StorageError::Conflict(_))
    ));
    assert_eq!(
        s.get_preservation_hold(&held.id).await.unwrap().unwrap(),
        ended[0]
    );
    assert_eq!(s.list_preservation_holds(0).await.unwrap().len(), 1);
    assert!(s.verify_disclosure_register().await.unwrap().ok());
}

async fn a_letter_deleted_under_a_hold_keeps_a_silent_copy(s: SqlStorage) {
    let rep = representative(&s).await;
    let author = user(&s).await;
    let responder = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let reply = reply_as(&s, &letter.id, &responder.id, mins(1)).await;
    s.add_comment(comment_input(&letter.id, &responder.id, 2), mins(2))
        .await
        .unwrap();
    // The request names the reply only.
    let held = hold(
        &s,
        &rep,
        vec![HoldItem::new(HoldTargetType::Reply, reply.id.clone())],
    )
    .await;

    let seen = Arc::new(Mutex::new(Vec::new()));
    let outcome = s
        .delete_letter_with_seal(&author.id, &letter.id, mins(5), Some(capturing_seal(&seen)))
        .await
        .unwrap();
    assert_eq!(
        outcome,
        DeleteLetterOutcome::Ordinary,
        "the author must not be able to tell"
    );
    let input = seen.lock().unwrap().pop().expect("the callback was called");
    assert!(seen.lock().unwrap().is_empty(), "one copy, of the reply");
    assert_eq!(
        input.troubling_reason,
        troubling_reason::PRESERVATION_HOLD_REPLY
    );
    assert_eq!(input.troubling_since, mins(1), "when the reply was written");
    assert_eq!(input.letter_id, letter.id);
    assert_eq!(
        (&input.item_id, &input.user_id),
        (&reply.id, &responder.id),
        "the copy is the responder's"
    );
    assert_eq!(input.raw_text, "", "the letter itself was not named");
    assert_eq!(input.processed_text, None);
    assert_eq!(input.replies.len(), 1);
    assert_eq!(input.replies[0].reply_id, reply.id);
    assert_eq!(input.replies[0].raw_text, reply.raw_text);
    assert!(input.comments.is_empty(), "the comment was not named");
    assert!(input.report_reasons.is_empty());

    // The copy exists, is marked, and shows nowhere.
    assert_eq!(
        count(
            &s,
            "SELECT COUNT(*) AS n FROM sealed_items WHERE hold_only = TRUE"
        )
        .await,
        1
    );
    assert!(s.list_sealed_items(0).await.unwrap().is_empty());
    assert!(
        s.list_sealed_items_for_letter(&letter.id)
            .await
            .unwrap()
            .is_empty()
    );
    for person in [&author.id, &responder.id] {
        assert!(
            s.user_records(person, 0)
                .await
                .unwrap()
                .sealed_copies
                .is_empty()
        );
        assert!(
            s.user_disclosures(person, far_future())
                .await
                .unwrap()
                .is_empty()
        );
    }
    // The request now names the copy, and no purge takes it by age.
    let named = s.get_preservation_hold(&held.id).await.unwrap().unwrap();
    assert!(
        named
            .items
            .iter()
            .any(|item| item.target_type == HoldTargetType::SealedCopy
                && item.target_id == input.item_id)
    );
    assert_eq!(s.purge_sealed_items(far_future()).await.unwrap(), 0);
    // It goes with the request.
    s.release_preservation_hold(&held.id, &rep, mins(6))
        .await
        .unwrap();
    assert_eq!(count(&s, "SELECT COUNT(*) AS n FROM sealed_items").await, 0);

    // Everything a person wrote: the letter's own text is kept. Without a
    // seal callback the deletion still succeeds, with the same outcome.
    let covered = approved(&s, &author.id).await;
    let unsealed = approved(&s, &author.id).await;
    let person = hold(
        &s,
        &rep,
        vec![HoldItem::new(HoldTargetType::User, author.id.clone())],
    )
    .await;
    let outcome = s
        .delete_letter_with_seal(
            &author.id,
            &covered.id,
            mins(7),
            Some(capturing_seal(&seen)),
        )
        .await
        .unwrap();
    assert_eq!(outcome, DeleteLetterOutcome::Ordinary);
    let input = seen.lock().unwrap().pop().unwrap();
    assert_eq!(input.raw_text, covered.raw_text);
    assert!(input.replies.is_empty() && input.comments.is_empty());
    assert_eq!(
        s.delete_letter_with_seal(&author.id, &unsealed.id, mins(8), None)
            .await
            .unwrap(),
        DeleteLetterOutcome::Ordinary
    );
    s.delete_letter(&author.id, &approved(&s, &author.id).await.id, mins(8))
        .await
        .unwrap();
    assert_eq!(count(&s, "SELECT COUNT(*) AS n FROM sealed_items").await, 1);

    // A troubling letter under a request: the ordinary troubling copy (the
    // author is told as before), which the purge leaves alone meanwhile.
    let troubling =
        testing::create_submitted_letter(&s, &author.id, RiskLevel::High, mins(9)).await;
    let outcome = s
        .delete_letter_with_seal(
            &author.id,
            &troubling.id,
            mins(10),
            Some(capturing_seal(&seen)),
        )
        .await
        .unwrap();
    let DeleteLetterOutcome::TroublingSealed { item_id } = outcome else {
        panic!("expected a troubling copy, got {outcome:?}");
    };
    let listed = s.list_sealed_items(0).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, item_id);
    assert_eq!(
        s.user_records(&author.id, 0)
            .await
            .unwrap()
            .sealed_copies
            .len(),
        1
    );
    // Within its period the purge changes nothing about it.
    assert_eq!(s.purge_sealed_items(t0()).await.unwrap(), 0);
    s.release_preservation_hold(&person.id, &rep, mins(11))
        .await
        .unwrap();
    // The hold-only copy went with the request; the troubling one follows
    // its own retention again.
    assert_eq!(count(&s, "SELECT COUNT(*) AS n FROM sealed_items").await, 1);
    assert_eq!(s.purge_sealed_items(far_future()).await.unwrap(), 1);
}

async fn a_comment_deleted_under_a_hold_keeps_a_silent_copy(s: SqlStorage) {
    let rep = representative(&s).await;
    let author = user(&s).await;
    let responder = user(&s).await;
    let letter = approved(&s, &author.id).await;
    reply_as(&s, &letter.id, &responder.id, mins(1)).await;
    let held_comment = s
        .add_comment(comment_input(&letter.id, &responder.id, 2), mins(2))
        .await
        .unwrap();
    let free_comment = s
        .add_comment(comment_input(&letter.id, &author.id, 3), mins(3))
        .await
        .unwrap();
    let second_held = s
        .add_comment(comment_input(&letter.id, &responder.id, 4), mins(4))
        .await
        .unwrap();
    hold(
        &s,
        &rep,
        vec![
            HoldItem::new(HoldTargetType::Comment, held_comment.id.clone()),
            HoldItem::new(HoldTargetType::Comment, second_held.id.clone()),
        ],
    )
    .await;

    let seen = Arc::new(Mutex::new(Vec::new()));
    s.delete_comment_with_seal(
        &held_comment.id,
        &responder.id,
        mins(5),
        Some(capturing_seal(&seen)),
    )
    .await
    .unwrap();
    let input = seen.lock().unwrap().pop().expect("the callback was called");
    assert_eq!(
        input.troubling_reason,
        troubling_reason::PRESERVATION_HOLD_COMMENT
    );
    assert_eq!(
        input.troubling_since,
        mins(2),
        "when the comment was written"
    );
    assert_eq!(input.user_id, responder.id, "the copy is the commenter's");
    assert_eq!(input.letter_id, letter.id);
    assert_eq!(input.raw_text, "");
    assert_eq!(input.comments.len(), 1);
    assert_eq!(input.comments[0].comment_id, held_comment.id);
    assert_eq!(input.comments[0].content, held_comment.content);
    assert_eq!(
        count(
            &s,
            "SELECT COUNT(*) AS n FROM sealed_items WHERE hold_only = TRUE"
        )
        .await,
        1
    );

    // A comment nobody named: no callback call, no copy.
    s.delete_comment_with_seal(
        &free_comment.id,
        &author.id,
        mins(6),
        Some(capturing_seal(&seen)),
    )
    .await
    .unwrap();
    assert!(seen.lock().unwrap().is_empty());
    // The plain deletion has no callback: the comment goes without a copy.
    s.delete_comment(&second_held.id, &responder.id)
        .await
        .unwrap();
    assert_eq!(count(&s, "SELECT COUNT(*) AS n FROM sealed_items").await, 1);
    assert_eq!(
        count(&s, "SELECT COUNT(*) AS n FROM letter_comments").await,
        0
    );
    assert!(s.list_sealed_items(0).await.unwrap().is_empty());
    assert!(
        s.user_records(&responder.id, 0)
            .await
            .unwrap()
            .sealed_copies
            .is_empty()
    );
    // The letter is still there: only the comment was kept.
    assert!(s.get_letter(&letter.id).await.unwrap().is_some());
}

/// A reply and a comment go with their writer's mailbox while the letter they
/// stand under stays: the copies the request kept can still be provided, by
/// the name the paper gives, and never along with the letter.
async fn a_kept_reply_or_comment_can_still_be_provided(s: SqlStorage) {
    let rep = representative(&s).await;
    let author = user(&s).await;
    let leaving = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let reply = reply_as(&s, &letter.id, &leaving.id, mins(1)).await;
    let comment = s
        .add_comment(comment_input(&letter.id, &leaving.id, 2), mins(2))
        .await
        .unwrap();
    hold(
        &s,
        &rep,
        vec![
            HoldItem::new(HoldTargetType::Reply, reply.id.clone()),
            HoldItem::new(HoldTargetType::Comment, comment.id.clone()),
            HoldItem::new(HoldTargetType::Letter, letter.id.clone()),
        ],
    )
    .await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    let factory: SealCopyFactory = {
        let seen = Arc::clone(&seen);
        Arc::new(move || Some(capturing_seal(&seen)))
    };
    s.delete_mailbox(
        &leaving.id,
        MailboxDeletion::Owner,
        mins(3),
        Some(factory.clone()),
    )
    .await
    .unwrap();
    assert_eq!(seen.lock().unwrap().len(), 2);
    // The copies are told apart by what they say themselves: the origin
    // records go when their own period ends.
    sqlx::query("DELETE FROM origin_records")
        .execute(s.pool())
        .await
        .unwrap();

    let provide = async |kind: OriginTargetType, id: &str, minute: i64| {
        let export = s
            .export_disclosure(
                disclosure(
                    &rep,
                    DisclosureGround::Warrant,
                    vec![target(kind, id, false, true)],
                ),
                builder(),
                mins(minute),
            )
            .await
            .unwrap();
        let manifest = DisclosureBundle::from_bytes(&export.bundle)
            .unwrap()
            .check()
            .unwrap();
        (export, manifest)
    };
    for (kind, id, minute) in [
        (OriginTargetType::Reply, &reply.id, 4),
        (OriginTargetType::Comment, &comment.id, 5),
    ] {
        let (export, manifest) = provide(kind, id, minute).await;
        assert_eq!(manifest.items.len(), 1);
        let entry = &manifest.items[0];
        assert_eq!(entry.kind, DisclosureItemKind::SealedCopy);
        // A copy is bound to the letter it was written under; its own id is
        // the writing's.
        assert_eq!(
            (entry.target_type, &entry.target_id, &entry.record_id),
            (OriginTargetType::Letter, &letter.id, id)
        );
        // The case and the register say what the paper named.
        assert_eq!(
            (export.items[0].target_type, &export.items[0].target_id),
            (kind, id)
        );
        assert_eq!(export.items[0].user_id, leaving.id);
        let payload = export.entry.parsed_payload().unwrap();
        assert_eq!(
            (payload.items[0].target_type, &payload.items[0].target_id),
            (HoldTargetType::from(kind), id)
        );
    }

    // The letter is still there: naming it provides its text, nothing else.
    let (_, manifest) = provide(OriginTargetType::Letter, &letter.id, 6).await;
    assert_eq!(
        manifest.items.iter().map(|i| i.kind).collect::<Vec<_>>(),
        [DisclosureItemKind::Text]
    );
    // Deleted by its author: its own copy, and still not the other person's.
    s.delete_letter_with_seal(&author.id, &letter.id, mins(7), factory())
        .await
        .unwrap();
    let (_, manifest) = provide(OriginTargetType::Letter, &letter.id, 8).await;
    assert_eq!(manifest.items.len(), 1);
    assert_ne!(manifest.items[0].record_id, reply.id);
    assert_ne!(manifest.items[0].record_id, comment.id);
    assert_eq!(count(&s, "SELECT COUNT(*) AS n FROM sealed_items").await, 3);

    // The period of the paper covers these copies too: both were written in
    // the first two minutes.
    for (kind, id) in [
        (OriginTargetType::Reply, &reply.id),
        (OriginTargetType::Comment, &comment.id),
    ] {
        let mut late = disclosure(
            &rep,
            DisclosureGround::Warrant,
            vec![target(kind, id, false, true)],
        );
        late.period_from = Some(mins(3));
        let refused = s
            .export_disclosure(late, builder(), mins(9))
            .await
            .unwrap_err();
        assert!(
            matches!(&refused, StorageError::Validation { code, .. } if *code == "outside_period"),
            "{refused:?}"
        );
        // Neither is the other kind of writing.
        let other = if kind == OriginTargetType::Reply {
            OriginTargetType::Comment
        } else {
            OriginTargetType::Reply
        };
        assert!(
            s.export_disclosure(
                disclosure(
                    &rep,
                    DisclosureGround::Warrant,
                    vec![target(other, id, false, true)],
                ),
                builder(),
                mins(9),
            )
            .await
            .is_err()
        );
    }
}

/// A letter goes with a reply and a comment somebody else wrote under it: each
/// covered writing keeps a copy of its own, held and provided on its own.
async fn a_deleted_letter_keeps_one_copy_for_each_covered_writing(s: SqlStorage) {
    let rep = representative(&s).await;
    let author = user(&s).await;
    let writer = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let reply = reply_as(&s, &letter.id, &writer.id, mins(1)).await;
    let comment = s
        .add_comment(comment_input(&letter.id, &writer.id, 2), mins(2))
        .await
        .unwrap();
    let one = |kind: HoldTargetType, id: &str| vec![HoldItem::new(kind, id.to_owned())];
    let about_letter = hold(&s, &rep, one(HoldTargetType::Letter, &letter.id)).await;
    let about_reply = hold(&s, &rep, one(HoldTargetType::Reply, &reply.id)).await;
    let about_comment = hold(&s, &rep, one(HoldTargetType::Comment, &comment.id)).await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    s.delete_letter_with_seal(&author.id, &letter.id, mins(3), Some(capturing_seal(&seen)))
        .await
        .unwrap();
    let copies = std::mem::take(&mut *seen.lock().unwrap());
    assert_eq!(
        copies
            .iter()
            .map(|c| (
                c.troubling_reason.as_str(),
                c.user_id.as_str(),
                c.raw_text.is_empty(),
                c.replies.len(),
                c.comments.len()
            ))
            .collect::<Vec<_>>(),
        [
            (
                troubling_reason::PRESERVATION_HOLD,
                author.id.as_str(),
                false,
                0,
                0
            ),
            (
                troubling_reason::PRESERVATION_HOLD_REPLY,
                writer.id.as_str(),
                true,
                1,
                0
            ),
            (
                troubling_reason::PRESERVATION_HOLD_COMMENT,
                writer.id.as_str(),
                true,
                0,
                1
            ),
        ]
    );

    // What a paper names is what it gets.
    for (kind, id, user_id) in [
        (OriginTargetType::Letter, &letter.id, &author.id),
        (OriginTargetType::Reply, &reply.id, &writer.id),
        (OriginTargetType::Comment, &comment.id, &writer.id),
    ] {
        let export = s
            .export_disclosure(
                disclosure(
                    &rep,
                    DisclosureGround::Warrant,
                    vec![target(kind, id, false, true)],
                ),
                builder(),
                mins(4),
            )
            .await
            .unwrap();
        assert_eq!(export.items.len(), 1);
        assert_eq!(
            (&export.items[0].target_id, &export.items[0].user_id),
            (id, user_id)
        );
    }

    // A later request about everything the writer wrote covers their two
    // copies, not the letter's.
    let about_writer = hold(&s, &rep, one(HoldTargetType::User, &writer.id)).await;
    let left = async || {
        let rows = sqlx::query("SELECT user_id FROM sealed_items ORDER BY user_id")
            .fetch_all(s.pool())
            .await
            .unwrap();
        rows.iter()
            .map(|row| sqlx::Row::get::<String, _>(row, "user_id") == author.id)
            .collect::<Vec<_>>()
    };
    for ended in [&about_reply, &about_comment] {
        s.release_preservation_hold(&ended.id, &rep, mins(5))
            .await
            .unwrap();
        assert_eq!(left().await.len(), 3);
    }
    s.release_preservation_hold(&about_letter.id, &rep, mins(6))
        .await
        .unwrap();
    assert_eq!(left().await, [false, false]);
    s.release_preservation_hold(&about_writer.id, &rep, mins(7))
        .await
        .unwrap();
    assert!(left().await.is_empty());
}

/// The letter a comment stood under is somebody else's: a request about the
/// letter does not keep the comment once the request about it has ended.
async fn a_request_about_the_letter_does_not_keep_the_comment(s: SqlStorage) {
    let rep = representative(&s).await;
    let author = user(&s).await;
    let writer = user(&s).await;
    let letter = approved(&s, &author.id).await;
    reply_as(&s, &letter.id, &writer.id, mins(1)).await;
    let comment = s
        .add_comment(comment_input(&letter.id, &writer.id, 2), mins(2))
        .await
        .unwrap();
    let about_comment = hold(
        &s,
        &rep,
        vec![HoldItem::new(HoldTargetType::Comment, comment.id.clone())],
    )
    .await;
    hold(
        &s,
        &rep,
        vec![HoldItem::new(HoldTargetType::Letter, letter.id.clone())],
    )
    .await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    s.delete_comment_with_seal(
        &comment.id,
        &writer.id,
        mins(3),
        Some(capturing_seal(&seen)),
    )
    .await
    .unwrap();
    let copies = "SELECT COUNT(*) AS n FROM sealed_items";
    assert_eq!(count(&s, copies).await, 1);
    s.release_preservation_hold(&about_comment.id, &rep, mins(4))
        .await
        .unwrap();
    assert_eq!(count(&s, copies).await, 0);
}

/// A second request may name a reply or comment that is already gone but kept:
/// its copy then stays until both requests have ended.
async fn a_kept_copy_stays_until_every_request_about_it_ends(s: SqlStorage) {
    let rep = representative(&s).await;
    let author = user(&s).await;
    let leaving = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let reply = reply_as(&s, &letter.id, &leaving.id, mins(1)).await;
    let comment = s
        .add_comment(comment_input(&letter.id, &leaving.id, 2), mins(2))
        .await
        .unwrap();
    let named = || {
        vec![
            HoldItem::new(HoldTargetType::Reply, reply.id.clone()),
            HoldItem::new(HoldTargetType::Comment, comment.id.clone()),
        ]
    };
    let first = hold(&s, &rep, named()).await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    let factory: SealCopyFactory = {
        let seen = Arc::clone(&seen);
        Arc::new(move || Some(capturing_seal(&seen)))
    };
    s.delete_mailbox(&leaving.id, MailboxDeletion::Owner, mins(3), Some(factory))
        .await
        .unwrap();
    sqlx::query("DELETE FROM origin_records")
        .execute(s.pool())
        .await
        .unwrap();

    // So may one that names everything the person wrote.
    let second = hold(&s, &rep, named()).await;
    let third = hold(
        &s,
        &rep,
        vec![HoldItem::new(HoldTargetType::User, leaving.id.clone())],
    )
    .await;
    // Once the letter is gone too, without a copy of its own, a request about
    // it would preserve nothing: it is refused, not registered.
    s.delete_letter(&author.id, &letter.id, mins(4))
        .await
        .unwrap();
    let refused = s
        .create_preservation_hold(
            hold_input(
                &rep,
                vec![HoldItem::new(HoldTargetType::Letter, letter.id.clone())],
            ),
            mins(4),
        )
        .await
        .unwrap_err();
    assert!(
        is_validation(&refused, "targets[0]", "not_found"),
        "{refused:?}"
    );
    let copies = "SELECT COUNT(*) AS n FROM sealed_items";
    for (ended, left) in [(&first, 2), (&second, 2), (&third, 0)] {
        s.release_preservation_hold(&ended.id, &rep, mins(5))
            .await
            .unwrap();
        assert_eq!(count(&s, copies).await, left);
    }
}

/// Two taps on "delete" at once: the second finds the comment gone, and the
/// answers are the same whether or not a request made the first keep a copy.
async fn deleting_a_comment_twice_never_shows_a_request(s: SqlStorage) {
    let rep = representative(&s).await;
    let author = user(&s).await;
    let writer = user(&s).await;
    let letter = approved(&s, &author.id).await;
    reply_as(&s, &letter.id, &writer.id, mins(1)).await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    for round in 0..8 {
        let mut kept = 0;
        for held in [false, true] {
            let comment = s
                .add_comment(comment_input(&letter.id, &writer.id, 2), mins(2))
                .await
                .unwrap();
            if held {
                hold(
                    &s,
                    &rep,
                    vec![HoldItem::new(HoldTargetType::Comment, comment.id.clone())],
                )
                .await;
                kept = 1;
            }
            let delete = async |by: &str| {
                s.delete_comment_with_seal(&comment.id, by, mins(5), Some(capturing_seal(&seen)))
                    .await
            };
            let (one, two) = tokio::join!(delete(&writer.id), delete(&author.id));
            let gone = [&one, &two]
                .iter()
                .filter(|outcome| matches!(outcome, Err(StorageError::NotFound)))
                .count();
            assert!(
                gone == 1 && (one.is_ok() || two.is_ok()),
                "round {round}, held {held}: {one:?} {two:?}"
            );
        }
        assert_eq!(seen.lock().unwrap().drain(..).count(), kept);
    }
}

async fn export_carries_only_the_named_items(s: SqlStorage) {
    let rep = representative(&s).await;
    let author = user(&s).await;
    let responder = user(&s).await;
    let named_letter = approved(&s, &author.id).await;
    let other_letter = approved(&s, &author.id).await;
    let unsealed_letter = approved(&s, &author.id).await;
    let reply = reply_as(&s, &named_letter.id, &responder.id, mins(1)).await;
    seal_origin(
        &s,
        OriginTargetType::Letter,
        &named_letter.id,
        "ORIGIN-OF-NAMED-LETTER",
    )
    .await;
    seal_origin(
        &s,
        OriginTargetType::Letter,
        &other_letter.id,
        "ORIGIN-OF-OTHER-LETTER",
    )
    .await;
    seal_origin(&s, OriginTargetType::Reply, &reply.id, "ORIGIN-OF-REPLY").await;

    let request = || {
        disclosure(
            &rep,
            DisclosureGround::Warrant,
            vec![
                target(OriginTargetType::Letter, &named_letter.id, true, true),
                target(OriginTargetType::Reply, &reply.id, true, false),
            ],
        )
    };
    let export = s
        .export_disclosure(request(), builder(), mins(5))
        .await
        .unwrap();

    // The bundle: exactly the three named items, in order.
    let bundle = DisclosureBundle::from_bytes(&export.bundle).unwrap();
    let manifest = bundle.check().unwrap();
    assert_eq!(manifest.case_id, export.case.id);
    assert_eq!(manifest.ground, DisclosureGround::Warrant);
    assert_eq!(manifest.staff_login, "representative");
    assert_eq!(manifest.signer.as_deref(), Some(SIGNER));
    assert_eq!(bundle.manifest_signature.as_deref(), Some(SIGNATURE));
    assert_eq!(
        manifest
            .items
            .iter()
            .map(|item| (item.kind, item.target_type, item.target_id.as_str()))
            .collect::<Vec<_>>(),
        [
            (
                DisclosureItemKind::Origin,
                OriginTargetType::Letter,
                named_letter.id.as_str()
            ),
            (
                DisclosureItemKind::Text,
                OriginTargetType::Letter,
                named_letter.id.as_str()
            ),
            (
                DisclosureItemKind::Origin,
                OriginTargetType::Reply,
                reply.id.as_str()
            ),
        ]
    );
    let file = String::from_utf8(export.bundle.clone()).unwrap();
    assert!(file.contains("ORIGIN-OF-NAMED-LETTER") && file.contains("ORIGIN-OF-REPLY"));
    assert!(
        !file.contains("ORIGIN-OF-OTHER-LETTER"),
        "a record nobody named left the server"
    );
    for clear in [
        named_letter.raw_text.as_str(),
        named_letter.processed_text.as_str(),
        reply.raw_text.as_str(),
        author.id.as_str(),
        responder.id.as_str(),
    ] {
        assert!(!file.contains(clear), "the bundle holds {clear:?} in clear");
    }
    // The stored sealed value left byte for byte, and the text item names
    // the text it was sealed from.
    let stored = s
        .list_origin_records(OriginTargetType::Letter, &named_letter.id)
        .await
        .unwrap();
    assert_eq!(
        bundle.sealed(&manifest.items[0].item_id),
        stored[0].sealed.as_deref()
    );
    assert_eq!(manifest.items[0].record_id, stored[0].id);
    assert_eq!(manifest.items[0].content_sha256, stored[0].content_sha256);
    assert_eq!(
        manifest.items[1].content_sha256,
        sha256_hex(named_letter.raw_text.as_bytes())
    );
    assert_eq!(manifest.items[1].record_id, manifest.items[1].item_id);

    // What was recorded, in the same transaction.
    assert_eq!(export.case.bundle_sha256, sha256_hex(&export.bundle));
    assert_eq!(export.case.bundle_bytes, export.bundle.len() as i64);
    assert_eq!(export.case.item_count, 3);
    assert_eq!(export.case.recipients, [RECIPIENT]);
    assert_eq!(export.case.created_at, mins(5));
    assert_eq!(
        export
            .items
            .iter()
            .map(|item| item.user_id.as_str())
            .collect::<Vec<_>>(),
        [
            author.id.as_str(),
            author.id.as_str(),
            responder.id.as_str()
        ]
    );
    assert_eq!(export.entry.kind, RegisterEntryKind::Provision);
    assert_eq!(
        export.entry.case_id.as_deref(),
        Some(export.case.id.as_str())
    );
    let payload = export.entry.parsed_payload().unwrap();
    assert_eq!(
        payload.bundle_sha256.as_deref(),
        Some(export.case.bundle_sha256.as_str())
    );
    assert_eq!(payload.items.len(), 3);
    assert_eq!(payload.agency.as_deref(), Some("서울중앙지방법원"));
    assert!(
        !export.entry.payload.contains(&author.id),
        "no person in the register"
    );
    let detail = s
        .get_disclosure_case(&export.case.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (detail.case, detail.items),
        (export.case.clone(), export.items.clone())
    );
    assert_eq!(
        s.list_disclosure_cases(0).await.unwrap(),
        std::slice::from_ref(&export.case)
    );
    assert!(s.verify_disclosure_register().await.unwrap().ok());
    let debug = format!("{export:?}");
    assert!(!debug.contains("ORIGIN-OF-NAMED-LETTER"));

    // The receipt is the second entry of the case; a second one is refused.
    let receipt = sha256_hex("scan of the signed receipt");
    let filed = s
        .record_disclosure_receipt(&export.case.id, &receipt.to_uppercase(), &rep, mins(6))
        .await
        .unwrap();
    assert_eq!(filed.receipt_sha256.as_deref(), Some(receipt.as_str()));
    assert_eq!(filed.receipt_at, Some(mins(6)));
    let case_entries: Vec<_> = s
        .list_register_entries(0, 0)
        .await
        .unwrap()
        .into_iter()
        .filter(|e| e.case_id.as_deref() == Some(export.case.id.as_str()))
        .map(|e| e.kind)
        .collect();
    assert_eq!(
        case_entries,
        [RegisterEntryKind::Provision, RegisterEntryKind::Receipt]
    );
    assert!(matches!(
        s.record_disclosure_receipt(&export.case.id, &receipt, &rep, mins(7))
            .await,
        Err(StorageError::Conflict(_))
    ));
    let bad_receipt = s
        .record_disclosure_receipt(&export.case.id, "not a digest", &rep, mins(7))
        .await
        .unwrap_err();
    assert!(is_validation(&bad_receipt, "receiptSha256", "sha256"));

    // A bundle that is not exactly what was named is refused, and nothing
    // is recorded: a dropped item, a swapped sealed value, a text in clear,
    // a builder that fails.
    let cases_before = count(&s, "SELECT COUNT(*) AS n FROM disclosure_cases").await;
    let entries_before = register_len(&s).await;
    let finish = |draft: BundleDraft, sealed: Vec<SealedTextValue>| {
        draft.into_bundle(sealed, Some(SIGNER), &[], |_| Ok(None))
    };
    let seal_all = |draft: &BundleDraft| -> Vec<SealedTextValue> {
        draft
            .texts
            .iter()
            .map(|text| SealedTextValue {
                item_id: text.item_id.clone(),
                sealed: armored("sealed"),
            })
            .collect()
    };
    let bad_builders: Vec<(&str, BuildBundleFn, &str)> = vec![
        (
            "dropped item",
            Box::new(move |mut draft: BundleDraft| {
                draft.stored.pop();
                let sealed = seal_all(&draft);
                finish(draft, sealed)
            }) as BuildBundleFn,
            "invalid",
        ),
        (
            "swapped sealed value",
            Box::new(move |mut draft: BundleDraft| {
                draft.stored[0].sealed = armored("FORGED");
                let sealed = seal_all(&draft);
                finish(draft, sealed)
            }) as BuildBundleFn,
            "invalid",
        ),
        (
            "text in clear",
            Box::new(move |draft: BundleDraft| {
                let sealed = draft
                    .texts
                    .iter()
                    .map(|text| SealedTextValue {
                        item_id: text.item_id.clone(),
                        sealed: text.text.clone(),
                    })
                    .collect();
                finish(draft, sealed)
            }) as BuildBundleFn,
            "invalid",
        ),
        (
            "not a bundle",
            Box::new(|_draft: BundleDraft| Ok(b"{}".to_vec())) as BuildBundleFn,
            "invalid",
        ),
        (
            "no keys",
            Box::new(|_draft: BundleDraft| Err("no seal keys are configured".to_owned()))
                as BuildBundleFn,
            "build_failed",
        ),
    ];
    for (name, bad, code) in bad_builders {
        let error = s
            .export_disclosure(request(), bad, mins(8))
            .await
            .unwrap_err();
        assert!(is_validation(&error, "bundle", code), "{name}: {error:?}");
    }
    assert_eq!(
        count(&s, "SELECT COUNT(*) AS n FROM disclosure_cases").await,
        cases_before
    );
    assert_eq!(register_len(&s).await, entries_before);

    // What cannot be provided is refused before anything is built.
    let refuse = |targets: Vec<DisclosureTarget>, period_to: Option<DateTime<Utc>>| {
        let s = s.clone();
        let mut new = disclosure(&rep, DisclosureGround::CourtOrder, targets);
        new.period_from = period_to.map(|to| to - Duration::days(1));
        new.period_to = period_to;
        async move {
            s.export_disclosure(new, builder(), mins(9))
                .await
                .unwrap_err()
        }
    };
    let letter = |origin, text| target(OriginTargetType::Letter, &named_letter.id, origin, text);
    for (targets, period_to, field, code) in [
        (
            vec![letter(false, false)],
            None,
            "targets[0]",
            "nothing_selected",
        ),
        (
            vec![letter(true, false), letter(false, true)],
            None,
            "targets[1]",
            "duplicate",
        ),
        (
            vec![target(
                OriginTargetType::Letter,
                &unsealed_letter.id,
                true,
                false,
            )],
            None,
            "targets[0]",
            "origin_unavailable",
        ),
        (
            vec![target(
                OriginTargetType::Reply,
                "no-such-reply",
                false,
                true,
            )],
            None,
            "targets[0]",
            "text_unavailable",
        ),
        (
            vec![target(
                OriginTargetType::Letter,
                "no-such-letter",
                false,
                true,
            )],
            None,
            "targets[0]",
            "text_unavailable",
        ),
        // The paper names a period that ended before the letter was sent.
        (
            vec![letter(true, false)],
            Some(t0() - Duration::days(1)),
            "targets[0]",
            "outside_period",
        ),
        (Vec::new(), None, "targets", "required"),
    ] {
        let error = refuse(targets, period_to).await;
        assert!(
            is_validation(&error, field, code),
            "{field} {code}: {error:?}"
        );
    }
    assert_eq!(register_len(&s).await, entries_before);

    // A deleted troubling letter: its sealed copy leaves as it is stored.
    let troubling =
        testing::create_submitted_letter(&s, &author.id, RiskLevel::High, mins(10)).await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    s.delete_letter_with_seal(
        &author.id,
        &troubling.id,
        mins(11),
        Some(capturing_seal(&seen)),
    )
    .await
    .unwrap();
    let copy = s.list_sealed_items(0).await.unwrap().remove(0);
    let export = s
        .export_disclosure(
            disclosure(
                &rep,
                DisclosureGround::CourtApprovedRequest,
                vec![target(OriginTargetType::Letter, &troubling.id, false, true)],
            ),
            builder(),
            mins(12),
        )
        .await
        .unwrap();
    let bundle = DisclosureBundle::from_bytes(&export.bundle).unwrap();
    let manifest = bundle.check().unwrap();
    assert_eq!(manifest.items.len(), 1);
    assert_eq!(manifest.items[0].kind, DisclosureItemKind::SealedCopy);
    assert_eq!(manifest.items[0].record_id, copy.id);
    assert_eq!(
        manifest.items[0].reason.as_deref(),
        Some(copy.troubling_reason.as_str())
    );
    assert_eq!(
        bundle.sealed(&manifest.items[0].item_id),
        Some(copy.sealed.as_str())
    );
    assert!(manifest.recipients.is_empty() || manifest.recipients == [RECIPIENT]);
}

async fn an_emergency_provision_may_carry_the_text(s: SqlStorage) {
    let rep = representative(&s).await;
    let author = user(&s).await;
    let letter = approved(&s, &author.id).await;
    seal_origin(&s, OriginTargetType::Letter, &letter.id, "ORIGIN").await;

    // A preservation request exports nothing at all.
    let error = s
        .export_disclosure(
            disclosure(
                &rep,
                DisclosureGround::Preservation,
                vec![target(OriginTargetType::Letter, &letter.id, true, false)],
            ),
            builder(),
            mins(1),
        )
        .await
        .unwrap_err();
    assert!(is_validation(&error, "ground", "no_export"), "{error:?}");
    assert_eq!(register_len(&s).await, 0);
    assert_eq!(
        count(&s, "SELECT COUNT(*) AS n FROM disclosure_cases").await,
        0
    );

    // The text leaves on an emergency request too, sealed like on any other
    // ground: the storage never refuses what a rescue may need.
    let kinds = |bundle: &[u8]| -> Vec<DisclosureItemKind> {
        DisclosureBundle::from_bytes(bundle)
            .unwrap()
            .check()
            .unwrap()
            .items
            .iter()
            .map(|item| item.kind)
            .collect()
    };
    let mut new = disclosure(
        &rep,
        DisclosureGround::Emergency,
        vec![target(OriginTargetType::Letter, &letter.id, true, true)],
    );
    // Hiding it from the person needs a reason: nothing leaves without one.
    let hidden = [
        notice(Some(mins(2) + Duration::days(3))),
        DisclosureNotice {
            secrecy: true,
            ..DisclosureNotice::default()
        },
    ];
    for wanted in hidden {
        new.notice = wanted;
        let error = s
            .export_disclosure(new.clone(), builder(), mins(2))
            .await
            .unwrap_err();
        assert!(
            is_validation(&error, "noticeReason", "required"),
            "{error:?}"
        );
    }
    assert_eq!(register_len(&s).await, 0);
    new.notice = DisclosureNotice {
        from: Some(mins(2) + Duration::days(3)),
        secrecy: false,
        reason: Some(" the person lives with the one who threatens them ".into()),
    };
    let export = s.export_disclosure(new, builder(), mins(2)).await.unwrap();
    assert_eq!(
        kinds(&export.bundle),
        [DisclosureItemKind::Origin, DisclosureItemKind::Text]
    );
    assert!(
        !String::from_utf8(export.bundle.clone())
            .unwrap()
            .contains(&letter.raw_text)
    );
    assert!(!export.case.visible_to_person(mins(3)));
    assert!(export.case.visible_to_person(mins(2) + Duration::days(3)));
    let reason = async || {
        s.get_disclosure_case(&export.case.id)
            .await
            .unwrap()
            .unwrap()
            .notice_reason
    };
    assert_eq!(
        reason().await.as_deref(),
        Some("the person lives with the one who threatens them")
    );
    // Lifted without a reason, from that moment on; hidden again only with one.
    let lifted = s
        .update_disclosure_notice(&export.case.id, notice(None), &rep, mins(3))
        .await
        .unwrap();
    assert!(lifted.visible_to_person(mins(3)) && !lifted.visible_to_person(mins(2)));
    assert_eq!(reason().await, None);
    let error = s
        .update_disclosure_notice(&export.case.id, notice(Some(mins(9))), &rep, mins(3))
        .await
        .unwrap_err();
    assert!(
        is_validation(&error, "noticeReason", "required"),
        "{error:?}"
    );

    // The origin items alone, and the text alone, remain possible.
    for (origin, text, expected) in [
        (true, false, vec![DisclosureItemKind::Origin]),
        (false, true, vec![DisclosureItemKind::Text]),
    ] {
        let export = s
            .export_disclosure(
                disclosure(
                    &rep,
                    DisclosureGround::Emergency,
                    vec![target(OriginTargetType::Letter, &letter.id, origin, text)],
                ),
                builder(),
                mins(3),
            )
            .await
            .unwrap();
        assert_eq!(kinds(&export.bundle), expected);
        assert_eq!(export.case.notice_from, Some(mins(3)));
        assert!(
            export.case.visible_to_person(mins(3)),
            "the person learns of it at once"
        );
    }
    assert_eq!(register_len(&s).await, 4);
    assert!(s.verify_disclosure_register().await.unwrap().ok());
}

async fn provisions_show_in_my_records_only_when_marked_visible(s: SqlStorage) {
    let rep = representative(&s).await;
    let author = user(&s).await;
    let responder = user(&s).await;
    let stranger = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let reply = reply_as(&s, &letter.id, &responder.id, mins(1)).await;
    seal_origin(&s, OriginTargetType::Letter, &letter.id, "ORIGIN-L").await;
    seal_origin(&s, OriginTargetType::Reply, &reply.id, "ORIGIN-R").await;
    let now = mins(30);

    // What the person sees before anything happened, byte for byte.
    let snapshot = |s: SqlStorage, user_id: String| async move {
        (
            serde_json::to_vec(&s.user_records(&user_id, 0).await.unwrap()).unwrap(),
            serde_json::to_vec(&s.user_disclosures(&user_id, now).await.unwrap()).unwrap(),
        )
    };
    let before = snapshot(s.clone(), author.id.clone()).await;
    assert_eq!(before.1, b"[]");

    // A preservation request and a provision under secrecy leave no trace.
    hold(
        &s,
        &rep,
        vec![
            HoldItem::new(HoldTargetType::User, author.id.clone()),
            HoldItem::new(HoldTargetType::Letter, letter.id.clone()),
        ],
    )
    .await;
    let mut secret = disclosure(
        &rep,
        DisclosureGround::Warrant,
        vec![
            target(OriginTargetType::Letter, &letter.id, true, true),
            target(OriginTargetType::Reply, &reply.id, true, false),
        ],
    );
    secret.notice = DisclosureNotice {
        secrecy: true,
        ..notice(Some(mins(3)))
    };
    let case = s
        .export_disclosure(secret, builder(), mins(2))
        .await
        .unwrap()
        .case;
    assert!(!case.visible_to_person(now));
    assert_eq!(snapshot(s.clone(), author.id.clone()).await, before);

    // No notice date: still nothing, with or without the secrecy flag.
    let hidden = s
        .update_disclosure_notice(&case.id, notice(None), &rep, mins(4))
        .await
        .unwrap();
    assert_eq!((hidden.notice_from, hidden.secrecy), (None, false));
    assert_eq!(snapshot(s.clone(), author.id.clone()).await, before);
    // A date that has not come yet.
    s.update_disclosure_notice(
        &case.id,
        notice(Some(now + Duration::seconds(1))),
        &rep,
        mins(5),
    )
    .await
    .unwrap();
    assert_eq!(snapshot(s.clone(), author.id.clone()).await, before);

    // Visible: each person sees their own items of it, nobody else's.
    let visible = s
        .update_disclosure_notice(&case.id, notice(Some(now)), &rep, mins(6))
        .await
        .unwrap();
    assert!(visible.visible_to_person(now));
    let mine = s.user_disclosures(&author.id, now).await.unwrap();
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].case_id, case.id);
    assert_eq!(mine[0].ground, DisclosureGround::Warrant);
    assert_eq!(mine[0].agency, "서울중앙지방법원");
    assert_eq!(mine[0].provided_at, mins(2));
    assert_eq!(
        mine[0]
            .items
            .iter()
            .map(|item| (item.kind, item.target_id.as_str()))
            .collect::<Vec<_>>(),
        [
            (DisclosureItemKind::Origin, letter.id.as_str()),
            (DisclosureItemKind::Text, letter.id.as_str()),
        ]
    );
    let theirs = s.user_disclosures(&responder.id, now).await.unwrap();
    assert_eq!(theirs.len(), 1);
    assert_eq!(theirs[0].items.len(), 1);
    assert_eq!(theirs[0].items[0].target_id, reply.id);
    assert!(
        s.user_disclosures(&stranger.id, now)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        s.user_disclosures(&author.id, now - Duration::seconds(1))
            .await
            .unwrap()
            .is_empty()
    );
    // The answer names no staff account, no document number and no digest.
    let json = serde_json::to_string(&mine).unwrap();
    for hidden in [
        "staff",
        "documentNumber",
        "sha256",
        "Sha256",
        "representative",
    ] {
        assert!(!json.contains(hidden), "{hidden} in {json}");
    }
    // The preservation request never showed in "my records" itself.
    assert_eq!(snapshot(s.clone(), author.id.clone()).await.0, before.0);

    // Secrecy set again hides it at once; every change is in the register.
    s.update_disclosure_notice(
        &case.id,
        DisclosureNotice {
            secrecy: true,
            ..notice(Some(now))
        },
        &rep,
        mins(7),
    )
    .await
    .unwrap();
    assert_eq!(snapshot(s.clone(), author.id.clone()).await, before);
    let notices = s
        .list_register_entries(0, 0)
        .await
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == RegisterEntryKind::NoticeUpdated)
        .count();
    assert_eq!(notices, 4);
    assert!(s.verify_disclosure_register().await.unwrap().ok());
}

async fn the_report_counts_without_naming(s: SqlStorage) {
    let rep = representative(&s).await;
    let author = user(&s).await;
    let responder = user(&s).await;
    let troubling = testing::create_submitted_letter(&s, &author.id, RiskLevel::High, t0()).await;
    let ordinary = approved(&s, &author.id).await;
    let reply = reply_as(&s, &ordinary.id, &responder.id, mins(1)).await;
    seal_origin(
        &s,
        OriginTargetType::Letter,
        &troubling.id,
        "TROUBLING-ORIGIN",
    )
    .await;
    seal_origin(
        &s,
        OriginTargetType::Letter,
        &ordinary.id,
        "ORDINARY-ORIGIN",
    )
    .await;
    seal_origin(&s, OriginTargetType::Reply, &reply.id, "REPLY-ORIGIN").await;

    hold(
        &s,
        &rep,
        vec![HoldItem::new(HoldTargetType::Reply, reply.id.clone())],
    )
    .await;
    s.export_disclosure(
        disclosure(
            &rep,
            DisclosureGround::Warrant,
            vec![
                target(OriginTargetType::Letter, &ordinary.id, true, true),
                target(OriginTargetType::Reply, &reply.id, true, false),
            ],
        ),
        builder(),
        mins(2),
    )
    .await
    .unwrap();
    s.export_disclosure(
        disclosure(
            &rep,
            DisclosureGround::Emergency,
            vec![target(OriginTargetType::Letter, &troubling.id, true, false)],
        ),
        builder(),
        mins(3),
    )
    .await
    .unwrap();

    let report = s
        .disclosure_report(t0(), t0() + Duration::days(1))
        .await
        .unwrap();
    assert_eq!(report.provisions_by_ground["WARRANT"], 1);
    assert_eq!(report.provisions_by_ground["EMERGENCY"], 1);
    assert_eq!(report.provisions_by_ground["COURT_ORDER"], 0);
    assert!(!report.provisions_by_ground.contains_key("PRESERVATION"));
    assert_eq!(report.items_by_kind["ORIGIN"], 3);
    assert_eq!(report.items_by_kind["TEXT"], 1);
    assert_eq!(report.items_by_kind["SEALED_COPY"], 0);
    assert_eq!(report.people, 2);
    assert_eq!(report.preservation_requests, 1);
    assert_eq!(report.entries_by_kind["PROVISION"], 2);
    assert_eq!(report.entries_by_kind["PRESERVATION"], 1);
    assert_eq!(report.entries_by_kind["RECEIPT"], 0);
    assert_eq!(report.entries_by_kind.len(), RegisterEntryKind::ALL.len());
    // Another half-year: zeros.
    let later = s
        .disclosure_report(t0() + Duration::days(1), t0() + Duration::days(2))
        .await
        .unwrap();
    assert!(later.provisions_by_ground.values().all(|n| *n == 0));
    assert_eq!((later.people, later.preservation_requests), (0, 0));
}

fn own_records(
    actor: &RegisterActor,
    record_ids: &[&str],
    include_text: bool,
) -> OwnRecordsRequest {
    OwnRecordsRequest {
        record_ids: record_ids.iter().map(|id| (*id).to_owned()).collect(),
        include_text,
        document_number: "열람-1".into(),
        request_sha256: sha256_hex("the saved mail"),
        note: None,
        actor: actor.clone(),
    }
}

/// The number "my records" shows for the origin record of a target.
async fn record_id(s: &SqlStorage, target_type: OriginTargetType, target_id: &str) -> String {
    s.list_origin_records(target_type, target_id)
        .await
        .unwrap()
        .remove(0)
        .id
}

async fn a_person_gets_their_own_records_by_number(s: SqlStorage) {
    let rep = representative(&s).await;
    let person = user(&s).await;
    let other = user(&s).await;
    let letter = approved(&s, &person.id).await;
    let theirs = approved(&s, &other.id).await;
    let reply = reply_as(&s, &theirs.id, &person.id, mins(1)).await;
    seal_origin(&s, OriginTargetType::Letter, &letter.id, "letter origin").await;
    seal_origin(&s, OriginTargetType::Letter, &theirs.id, "other origin").await;
    seal_origin(&s, OriginTargetType::Reply, &reply.id, "reply origin").await;
    let of_letter = record_id(&s, OriginTargetType::Letter, &letter.id).await;
    let of_reply = record_id(&s, OriginTargetType::Reply, &reply.id).await;
    let of_other = record_id(&s, OriginTargetType::Letter, &theirs.id).await;

    // Refused as a whole: a mix of two people, a number of nobody, a writing's
    // id in place of a number, none, and a caller who is not the
    // representative. Nothing is recorded.
    let entries = register_len(&s).await;
    for (ids, field, code) in [
        (
            vec![of_letter.as_str(), &of_other],
            "records[1]",
            "other_person",
        ),
        (
            vec![of_letter.as_str(), "nobody"],
            "records[1]",
            "not_found",
        ),
        (vec![letter.id.as_str()], "records[0]", "not_found"),
        (vec!["../x"], "records[0]", "invalid_id"),
        (vec![], "records", "required"),
    ] {
        let error = s
            .export_own_records(own_records(&rep, &ids, true), builder(), mins(5))
            .await
            .unwrap_err();
        assert!(is_validation(&error, field, code), "{ids:?}: {error:?}");
    }
    let moderator = staff(&s, "another", StaffRole::Admin)
        .await
        .register_actor();
    assert!(matches!(
        s.export_own_records(
            own_records(&moderator, &[&of_letter], true),
            builder(),
            mins(5)
        )
        .await,
        Err(StorageError::Forbidden)
    ));
    // The ground is not one an authority's paper can name.
    let error = s
        .export_disclosure(
            disclosure(
                &rep,
                DisclosureGround::SubjectRequest,
                vec![target(OriginTargetType::Letter, &letter.id, true, false)],
            ),
            builder(),
            mins(5),
        )
        .await
        .unwrap_err();
    assert!(is_validation(&error, "ground", "no_export"), "{error:?}");
    assert_eq!(register_len(&s).await, entries);

    // The connection records alone, then with the text; a number twice counts
    // once.
    let plain = s
        .export_own_records(
            own_records(&rep, &[&of_letter, &of_reply, &of_letter], false),
            builder(),
            mins(5),
        )
        .await
        .unwrap();
    assert_eq!(plain.case.ground, DisclosureGround::SubjectRequest);
    assert_eq!(plain.case.agency, "SELF");
    let kinds: Vec<_> = plain.items.iter().map(|i| (i.kind, &i.target_id)).collect();
    assert_eq!(
        kinds,
        vec![
            (DisclosureItemKind::Origin, &letter.id),
            (DisclosureItemKind::Origin, &reply.id)
        ]
    );
    assert!(plain.items.iter().all(|item| item.user_id == person.id));
    let bundle = DisclosureBundle::from_bytes(&plain.bundle).unwrap();
    assert_eq!(
        bundle.check().unwrap().ground,
        DisclosureGround::SubjectRequest
    );
    let full = s
        .export_own_records(own_records(&rep, &[&of_reply], true), builder(), mins(6))
        .await
        .unwrap();
    assert_eq!(full.items.len(), 2);
    assert_eq!(full.items[1].kind, DisclosureItemKind::Text);
    assert!(s.verify_disclosure_register().await.unwrap().ok());

    // The person sees both at once, whoever asked in their name; nobody else.
    let seen = s.user_disclosures(&person.id, mins(6)).await.unwrap();
    assert_eq!(seen.len(), 2);
    assert!(
        s.user_disclosures(&other.id, mins(6))
            .await
            .unwrap()
            .is_empty()
    );
    // It can be neither hidden afterwards nor signed for.
    for hidden in [
        DisclosureNotice {
            secrecy: true,
            ..DisclosureNotice::default()
        },
        notice(Some(mins(900))),
    ] {
        let error = s
            .update_disclosure_notice(&plain.case.id, hidden, &rep, mins(7))
            .await
            .unwrap_err();
        assert!(is_validation(&error, "noticeFrom", "not_applicable"));
    }
    let error = s
        .record_disclosure_receipt(&plain.case.id, &sha256_hex("receipt"), &rep, mins(7))
        .await
        .unwrap_err();
    assert!(is_validation(&error, "receiptSha256", "not_applicable"));

    // The report is about authorities: the ground is counted, the person and
    // the items are not.
    let report = s.disclosure_report(t0(), mins(60)).await.unwrap();
    assert_eq!(report.provisions_by_ground["SUBJECT_REQUEST"], 2);
    assert_eq!(report.people, 0);
    assert!(report.items_by_kind.values().all(|n| *n == 0));

    // Of a reply that was deleted the record is left, and goes without a text.
    s.delete_reply_with_seal(&reply.id, &person.id, mins(8), None)
        .await
        .unwrap();
    let left = s
        .export_own_records(own_records(&rep, &[&of_reply], true), builder(), mins(9))
        .await
        .unwrap();
    assert_eq!(left.items.len(), 1);
    assert_eq!(left.items[0].kind, DisclosureItemKind::Origin);
}

/// A copy that is kept only because an authority asked for its preservation
/// is in no answer to the person, and its number is as unknown as any other.
async fn an_own_records_answer_never_shows_a_preservation_request(s: SqlStorage) {
    let rep = representative(&s).await;
    let person = user(&s).await;
    let letter = approved(&s, &person.id).await;
    seal_origin(&s, OriginTargetType::Letter, &letter.id, "letter origin").await;
    let of_letter = record_id(&s, OriginTargetType::Letter, &letter.id).await;
    hold(
        &s,
        &rep,
        vec![HoldItem::new(HoldTargetType::Letter, letter.id.clone())],
    )
    .await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    s.delete_letter_with_seal(&person.id, &letter.id, mins(3), Some(capturing_seal(&seen)))
        .await
        .unwrap();
    let hidden: String = sqlx::query_scalar("SELECT id FROM sealed_items WHERE letter_id = $1")
        .bind(letter.id.as_str())
        .fetch_one(s.pool())
        .await
        .unwrap();

    let error = s
        .export_own_records(own_records(&rep, &[&hidden], true), builder(), mins(5))
        .await
        .unwrap_err();
    assert!(
        is_validation(&error, "records[0]", "not_found"),
        "{error:?}"
    );
    let answer = s
        .export_own_records(own_records(&rep, &[&of_letter], true), builder(), mins(5))
        .await
        .unwrap();
    assert_eq!(
        answer.items.iter().map(|i| i.kind).collect::<Vec<_>>(),
        vec![DisclosureItemKind::Origin],
        "the silent copy stays silent"
    );
    // An authority's paper still reaches it.
    let paper = s
        .export_disclosure(
            disclosure(
                &rep,
                DisclosureGround::Warrant,
                vec![target(OriginTargetType::Letter, &letter.id, false, true)],
            ),
            builder(),
            mins(6),
        )
        .await
        .unwrap();
    assert_eq!(paper.items[0].kind, DisclosureItemKind::SealedCopy);
}

/// What outlives its period does so for a preservation request alone. From
/// the purge on, the person is told what they would be told without it, on
/// every screen, whatever staff decide about them later.
async fn a_record_past_its_period_is_gone_for_everybody_but_the_representative(s: SqlStorage) {
    let rep = representative(&s).await;
    let person = user(&s).await;
    let plain = approved(&s, &person.id).await;
    let flagged = approved(&s, &person.id).await;
    let deleted = approved(&s, &person.id).await;
    for letter in [&plain, &flagged, &deleted] {
        seal_origin(&s, OriginTargetType::Letter, &letter.id, &letter.id).await;
    }
    let flag = async |letter_id: &str, at| {
        s.override_letter_risk(
            OverrideLetterRisk {
                letter_id: letter_id.to_owned(),
                risk_level: RiskLevel::High,
                reason: None,
                actor: testing::test_actor(StaffRole::Admin),
            },
            at,
        )
        .await
        .unwrap();
    };
    flag(&flagged.id, mins(2)).await;
    flag(&deleted.id, mins(2)).await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    s.delete_letter_with_seal(
        &person.id,
        &deleted.id,
        mins(3),
        Some(capturing_seal(&seen)),
    )
    .await
    .unwrap();
    let held = hold(
        &s,
        &rep,
        vec![HoldItem::new(HoldTargetType::User, person.id.clone())],
    )
    .await;

    // Within their periods the request changes nothing.
    let mine = s.user_records(&person.id, 0).await.unwrap();
    assert_eq!((mine.origins.len(), mine.sealed_copies.len()), (3, 1));
    let copy = mine.sealed_copies[0].id.clone();
    let of_plain = record_id(&s, OriginTargetType::Letter, &plain.id).await;
    let retained = async |id: &str| {
        s.letter_retention_info(id, 12)
            .await
            .unwrap()
            .retained_on_delete
    };
    assert!(retained(&flagged.id).await);
    assert_eq!(
        s.mailbox_contents(&person.id, 12)
            .await
            .unwrap()
            .retained_letters,
        1
    );
    let both = s
        .export_own_records(
            own_records(&rep, &[&copy, &of_plain], true),
            builder(),
            mins(4),
        )
        .await
        .unwrap();
    assert_eq!(
        both.items.iter().map(|i| i.kind).collect::<Vec<_>>(),
        vec![
            DisclosureItemKind::SealedCopy,
            DisclosureItemKind::Origin,
            DisclosureItemKind::Text
        ]
    );

    // Past them the purge leaves them to the request alone.
    assert_eq!(s.purge_origin_records(far_future()).await.unwrap(), 0);
    assert_eq!(
        s.purge_troubling_origin_records(far_future())
            .await
            .unwrap(),
        0
    );
    assert_eq!(s.purge_sealed_items(far_future()).await.unwrap(), 0);
    // Not even a suspension or a rejection afterwards brings one back.
    let staff = testing::test_actor(StaffRole::Admin);
    s.suspend_user(&person.id, None, &staff, mins(5))
        .await
        .unwrap();
    s.unsuspend_user(&person.id, None, &staff, mins(5))
        .await
        .unwrap();
    flag(&plain.id, mins(6)).await;
    let mine = s.user_records(&person.id, 0).await.unwrap();
    assert!(mine.origins.is_empty() && mine.sealed_copies.is_empty());
    for id in [&plain.id, &flagged.id] {
        assert!(!retained(id).await);
    }
    assert_eq!(
        s.mailbox_contents(&person.id, 12)
            .await
            .unwrap()
            .retained_letters,
        0
    );
    for id in [&copy, &of_plain] {
        let error = s
            .export_own_records(own_records(&rep, &[id], true), builder(), mins(7))
            .await
            .unwrap_err();
        assert!(
            is_validation(&error, "records[0]", "not_found"),
            "{error:?}"
        );
    }
    assert!(s.list_troubling_origin_records(0).await.unwrap().is_empty());
    assert!(s.list_sealed_items(0).await.unwrap().is_empty());
    // Deleting the letter now is an ordinary deletion to its writer.
    assert_eq!(
        s.delete_letter_with_seal(
            &person.id,
            &flagged.id,
            mins(8),
            Some(capturing_seal(&seen))
        )
        .await
        .unwrap(),
        DeleteLetterOutcome::Ordinary
    );

    // An authority's paper still reaches everything.
    let paper = s
        .export_disclosure(
            disclosure(
                &rep,
                DisclosureGround::Warrant,
                vec![
                    target(OriginTargetType::Letter, &plain.id, true, false),
                    target(OriginTargetType::Letter, &deleted.id, true, true),
                ],
            ),
            builder(),
            mins(9),
        )
        .await
        .unwrap();
    assert_eq!(paper.items.len(), 3);

    // And with the request it all goes, whatever the periods are by then.
    s.release_preservation_hold(&held.id, &rep, mins(10))
        .await
        .unwrap();
    s.purge_origin_records(t0()).await.unwrap();
    s.purge_troubling_origin_records(t0()).await.unwrap();
    s.purge_sealed_items(t0()).await.unwrap();
    for table in ["origin_records", "sealed_items"] {
        let sql = format!(
            "SELECT COUNT(*) AS n FROM {table} WHERE user_id = '{}'",
            person.id
        );
        assert_eq!(count(&s, &sql).await, 0, "{table}");
    }
}

/// A record whose address was never sealed has nothing to open, but the
/// letter it was made for does.
async fn a_record_without_a_seal_still_brings_the_text(s: SqlStorage) {
    let rep = representative(&s).await;
    let person = user(&s).await;
    let letter = approved(&s, &person.id).await;
    let record = record_id(&s, OriginTargetType::Letter, &letter.id).await;
    let answer = s
        .export_own_records(own_records(&rep, &[&record], true), builder(), mins(5))
        .await
        .unwrap();
    assert_eq!(
        answer.items.iter().map(|i| i.kind).collect::<Vec<_>>(),
        vec![DisclosureItemKind::Text]
    );
    let refused = async |include_text| {
        s.export_own_records(
            own_records(&rep, &[&record], include_text),
            builder(),
            mins(6),
        )
        .await
        .unwrap_err()
    };
    let error = refused(false).await;
    assert!(is_validation(&error, "records[0]", "origin_unavailable"));
    s.delete_letter_with_seal(&person.id, &letter.id, mins(7), None)
        .await
        .unwrap();
    let error = refused(true).await;
    assert!(is_validation(&error, "records[0]", "origin_unavailable"));
}
/// Migration 0023 lets a provision name the person's own request, and keeps
/// every provision with its items.
async fn upgrade_to_v23_takes_a_persons_own_request(s: SqlStorage) {
    assert_eq!(s.schema_version().await.unwrap(), 22);
    let add = async |id: &str, ground: &str| {
        sqlx::query(
            "INSERT INTO disclosure_cases (id, ground, agency, document_number, bundle_sha256, \
             bundle_bytes, item_count, staff_id, staff_login, created_at, notice_from, note) \
             VALUES ($1, $2, 'a court', '2026-1', 'digest', 10, 1, 'staff-1', 'rep', $3, $3, 'note')",
        )
        .bind(id)
        .bind(ground)
        .bind(t0().timestamp_millis())
        .execute(s.pool())
        .await
    };
    add("case-1", "WARRANT").await.unwrap();
    add("case-2", "EMERGENCY").await.unwrap();
    assert!(add("case-3", "SUBJECT_REQUEST").await.is_err());
    sqlx::query(
        "INSERT INTO disclosure_items (id, case_id, ordinal, kind, target_type, target_id, \
         user_id, record_id, sealed_sha256) \
         VALUES ('item-1', 'case-1', 0, 'ORIGIN', 'LETTER', 'letter-1', 'user-1', 'record-1', 'x')",
    )
    .execute(s.pool())
    .await
    .unwrap();

    assert_eq!(s.run_migrations().await.unwrap(), 27);
    assert!(s.verify_data_contract().await.unwrap().ok);
    let cases = s.list_disclosure_cases(0).await.unwrap();
    assert_eq!(cases.len(), 2);
    let kept = s.get_disclosure_case("case-1").await.unwrap().unwrap();
    assert_eq!(kept.items.len(), 1);
    assert_eq!(kept.case.note.as_deref(), Some("note"));
    assert_eq!(kept.case.notice_from, Some(t0()));
    add("case-3", "SUBJECT_REQUEST").await.unwrap();
    assert!(add("case-4", "CURIOSITY").await.is_err());
    // The items still belong to their provision.
    let orphan = sqlx::query("DELETE FROM disclosure_cases WHERE id = 'case-1'")
        .execute(s.pool())
        .await;
    assert!(orphan.is_err(), "the foreign key is in force");
}

#[tokio::test]
async fn upgrade_to_v23_takes_a_persons_own_request_embedded() {
    let (s, _dir) = testing::temp_storage_at(22).await;
    upgrade_to_v23_takes_a_persons_own_request(s).await;
}

#[tokio::test]
async fn upgrade_to_v23_takes_a_persons_own_request_postgres() {
    if let Some(s) = testing::postgres_storage_at(22).await {
        upgrade_to_v23_takes_a_persons_own_request(s).await;
    }
}

/// Migration 0011 keeps every v10 staff account (none marked), every staff
/// event in its order, and every sealed copy (none hold-only); the register
/// starts empty and verifies.
async fn upgrade_to_v11_keeps_staff_events_and_sealed_copies(s: SqlStorage) {
    assert_eq!(s.schema_version().await.unwrap(), 10);
    let at = t0().timestamp_millis();
    sqlx::query(
        "INSERT INTO staff_accounts (id, login_id, display_name, role, status, credential_version, \
         failed_logins, dev_seeded, created_at, updated_at) \
         VALUES ('staff-1', 'owner', 'Owner', 'ADMIN', 'ACTIVE', 1, 0, FALSE, $1, $1)",
    )
    .bind(at)
    .execute(s.pool())
    .await
    .unwrap();
    for (id, action) in [("e1", "CREATED"), ("e2", "RENAMED"), ("e3", "ROLE_CHANGED")] {
        sqlx::query(
            "INSERT INTO staff_account_events (id, account_id, action, created_at) \
             VALUES ($1, 'staff-1', $2, $3)",
        )
        .bind(id)
        .bind(action)
        .bind(at)
        .execute(s.pool())
        .await
        .unwrap();
    }
    // v10 knows neither the mark nor its events.
    assert!(
        sqlx::query(
            "INSERT INTO staff_account_events (id, account_id, action, created_at) \
             VALUES ('e4', 'staff-1', 'REPRESENTATIVE_SET', 0)"
        )
        .execute(s.pool())
        .await
        .is_err()
    );
    sqlx::query(
        "INSERT INTO sealed_items (id, target_type, letter_id, user_id, troubling_since, \
         troubling_reason, sealed, content_sha256, created_at) \
         VALUES ('item-1', 'LETTER', 'letter-1', 'user-1', $1, 'LETTER_REJECTED', 'sealed', $2, $1)",
    )
    .bind(at)
    .bind("ab".repeat(32))
    .execute(s.pool())
    .await
    .unwrap();

    // Up to 16 only: 0017 (the seal reset) deletes every sealed copy that no
    // preservation request covers.
    assert_eq!(testing::migrate_until(&s, 16).await.unwrap(), 16);
    testing::add_v18_columns(&s).await;

    let account = s.get_staff_account("staff-1").await.unwrap().unwrap();
    assert!(!account.is_representative);
    assert_eq!(account.login_id, "owner");
    let events = s.list_staff_account_events("staff-1", 0).await.unwrap();
    assert_eq!(
        events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        ["e3", "e2", "e1"],
        "the rebuild kept the order of events written in the same millisecond"
    );
    let copies = s.list_sealed_items(0).await.unwrap();
    assert_eq!(copies.len(), 1);
    assert_eq!(copies[0].id, "item-1");
    assert_eq!(
        count(
            &s,
            "SELECT COUNT(*) AS n FROM sealed_items WHERE hold_only = TRUE"
        )
        .await,
        0
    );

    let verified = s.verify_disclosure_register().await.unwrap();
    assert!(verified.ok());
    assert_eq!(verified.head.entry_hash, REGISTER_GENESIS_HASH);
    let marked = s
        .set_staff_representative("staff-1", true, mins(1))
        .await
        .unwrap();
    assert!(marked.may_receive_requests());
    assert_eq!(
        s.list_staff_account_events("staff-1", 0).await.unwrap()[0].action,
        StaffEventAction::RepresentativeSet
    );
    // The v10 copy can be named by a preservation request and is then kept,
    // by the purge and by 0017.
    let held = hold(
        &s,
        &marked.register_actor(),
        vec![HoldItem::new(HoldTargetType::SealedCopy, "item-1")],
    )
    .await;
    testing::drop_v18_columns(&s).await;
    assert_eq!(s.run_migrations().await.unwrap(), 27);
    assert!(s.verify_data_contract().await.unwrap().ok);
    assert_eq!(s.list_sealed_items(0).await.unwrap().len(), 1);
    assert_eq!(s.purge_sealed_items(far_future()).await.unwrap(), 0);
    // Past its period it was kept for the request alone, and goes with it.
    s.release_preservation_hold(&held.id, &marked.register_actor(), mins(2))
        .await
        .unwrap();
    assert_eq!(count(&s, "SELECT COUNT(*) AS n FROM sealed_items").await, 0);
}

mod upgrade_to_v11_keeps_staff_events_and_sealed_copies {
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn embedded() {
        let (storage, _dir) = hz_storage::testing::temp_storage_at(10).await;
        super::upgrade_to_v11_keeps_staff_events_and_sealed_copies(storage.clone()).await;
        storage.close().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn postgres() {
        match hz_storage::testing::postgres_storage_at(10).await {
            Some(storage) => {
                super::upgrade_to_v11_keeps_staff_events_and_sealed_copies(storage.clone()).await;
                storage.close().await;
            }
            None => eprintln!(
                "skipped upgrade_to_v11_keeps_staff_events_and_sealed_copies::postgres: HZ_TEST_DATABASE_URL is not set"
            ),
        }
    }
}

/// Migration 0017 (the seal reset): a dry run counts what it will do, then
/// it deletes every sealed origin record and sealed copy no active
/// preservation request covers, keeps held ones and unsealed records, and
/// narrows the register's kinds with every entry, index and trigger kept.
async fn upgrade_to_v17_resets_the_seals(s: SqlStorage) {
    assert_eq!(s.schema_version().await.unwrap(), 16);
    testing::add_v18_columns(&s).await;
    let rep = representative(&s).await;
    let author = user(&s).await;
    let held_letter = approved(&s, &author.id).await;
    let free_letter = approved(&s, &author.id).await;
    let unsealed_letter = approved(&s, &author.id).await;
    seal_origin(&s, OriginTargetType::Letter, &held_letter.id, "HELD-ORIGIN").await;
    seal_origin(&s, OriginTargetType::Letter, &free_letter.id, "FREE-ORIGIN").await;
    for (id, letter_id) in [
        ("copy-held", "gone-letter-1"),
        ("copy-free", "gone-letter-2"),
    ] {
        sqlx::query(
            "INSERT INTO sealed_items (id, target_type, letter_id, user_id, troubling_since, \
             troubling_reason, sealed, content_sha256, created_at) \
             VALUES ($1, 'LETTER', $2, 'gone-user', $3, 'LETTER_REJECTED', $4, $5, $3)",
        )
        .bind(id)
        .bind(letter_id)
        .bind(t0().timestamp_millis())
        .bind(armored(id))
        .bind("ab".repeat(32))
        .execute(s.pool())
        .await
        .unwrap();
    }
    // One active request holds a letter and a copy; a released one held the
    // others, which no longer keeps them.
    let held = hold(
        &s,
        &rep,
        vec![
            HoldItem::new(HoldTargetType::Letter, held_letter.id.clone()),
            HoldItem::new(HoldTargetType::SealedCopy, "copy-held"),
        ],
    )
    .await;
    let released = s
        .create_preservation_hold(
            hold_input(
                &rep,
                vec![
                    HoldItem::new(HoldTargetType::Letter, free_letter.id.clone()),
                    HoldItem::new(HoldTargetType::SealedCopy, "copy-free"),
                ],
            ),
            mins(2),
        )
        .await
        .unwrap();
    s.release_preservation_hold(&released.id, &rep, mins(3))
        .await
        .unwrap();
    let entry = |e: &hz_storage::RegisterEntry| {
        (
            e.seq,
            e.id.clone(),
            e.kind,
            e.payload.clone(),
            e.prev_hash.clone(),
            e.entry_hash.clone(),
        )
    };
    let before: Vec<_> = s
        .list_register_entries(0, 0)
        .await
        .unwrap()
        .iter()
        .map(entry)
        .collect();
    assert_eq!(before.len(), 3);
    let sealed = "SELECT COUNT(*) AS n FROM origin_records WHERE seal_state = 'SEALED'";
    assert_eq!(count(&s, sealed).await, 2);

    // The dry run counts with the migration's own predicates and writes
    // nothing.
    let plan = s.migration_plan().await.unwrap();
    assert_eq!((plan.schema_version, plan.latest_version), (16, 27));
    assert_eq!(
        plan.pending,
        [
            hz_storage::migrate::PendingMigration {
                version: 17,
                name: "seal_reset".into()
            },
            hz_storage::migrate::PendingMigration {
                version: 18,
                name: "raw_text_sealing".into()
            },
            hz_storage::migrate::PendingMigration {
                version: 19,
                name: "staff_passphrases".into()
            },
            hz_storage::migrate::PendingMigration {
                version: 20,
                name: "unify_counselor_moderator".into()
            },
            hz_storage::migrate::PendingMigration {
                version: 21,
                name: "content_translations".into()
            },
            hz_storage::migrate::PendingMigration {
                version: 22,
                name: "anonymous_satisfaction".into()
            },
            hz_storage::migrate::PendingMigration {
                version: 23,
                name: "own_records".into()
            },
            hz_storage::migrate::PendingMigration {
                version: 24,
                name: "staff_authenticator".into()
            },
            hz_storage::migrate::PendingMigration {
                version: 25,
                name: "ai_usage".into()
            },
            hz_storage::migrate::PendingMigration {
                version: 26,
                name: "staff_push".into()
            },
            hz_storage::migrate::PendingMigration {
                version: 27,
                name: "staff_wrong_codes".into()
            },
        ]
    );
    assert!(plan.refusal.is_none() && plan.would_succeed(), "{plan:?}");
    let reset = plan.seal_reset.clone().expect("0017 is pending");
    assert_eq!(
        (
            reset.sealed_origins_deleted,
            reset.sealed_origins_held,
            reset.sealed_copies_deleted,
            reset.sealed_copies_held
        ),
        (1, 1, 1, 1)
    );
    assert_eq!(
        reset.retired_register_entries,
        BTreeMap::from([("DISC_SHREDDED".to_owned(), 0), ("MANIFEST".to_owned(), 0)])
    );
    let json = serde_json::to_value(&plan).unwrap();
    assert_eq!(json["sealReset"]["sealedOriginsDeleted"], 1);
    assert_eq!(json["pending"][0]["name"], "seal_reset");
    assert_eq!(s.schema_version().await.unwrap(), 16);
    assert_eq!(count(&s, sealed).await, 2);
    assert_eq!(s.list_sealed_items(0).await.unwrap().len(), 2);

    testing::drop_v18_columns(&s).await;
    assert_eq!(s.run_migrations().await.unwrap(), 27);
    assert!(s.verify_data_contract().await.unwrap().ok);

    // Unheld seals are gone; the held ones and the unsealed record stay.
    let origins = |id: String| {
        let s = s.clone();
        async move {
            s.list_origin_records(OriginTargetType::Letter, &id)
                .await
                .unwrap()
                .into_iter()
                .map(|r| r.seal_state)
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(
        origins(held_letter.id.clone()).await,
        [hz_core::SealState::Sealed]
    );
    assert!(origins(free_letter.id.clone()).await.is_empty());
    assert_eq!(
        origins(unsealed_letter.id.clone()).await,
        [hz_core::SealState::NoKey]
    );
    let copies = s.list_sealed_items(0).await.unwrap();
    assert_eq!(
        copies.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
        ["copy-held"]
    );

    // The register is the same chain, entry for entry.
    let after: Vec<_> = s
        .list_register_entries(0, 0)
        .await
        .unwrap()
        .iter()
        .map(entry)
        .collect();
    assert_eq!(after, before);
    let verified = s.verify_disclosure_register().await.unwrap();
    assert!(verified.ok(), "{verified:?}");
    assert_eq!(verified.head.seq, 3);

    // Its indexes and append-only triggers are back.
    let index_sql = match s.dialect() {
        Dialect::Sqlite => {
            "SELECT name FROM sqlite_master WHERE type = 'index' AND tbl_name = 'disclosure_register'"
        }
        Dialect::Postgres => {
            "SELECT indexname::text AS name FROM pg_indexes \
             WHERE schemaname = current_schema() AND tablename = 'disclosure_register'"
        }
    };
    let indexes: Vec<String> = sqlx::query(index_sql)
        .fetch_all(s.pool())
        .await
        .unwrap()
        .iter()
        .map(|row| {
            use sqlx::Row;
            row.try_get::<String, _>("name").unwrap()
        })
        .collect();
    for name in [
        "disclosure_register_case_id_idx",
        "disclosure_register_hold_id_idx",
    ] {
        assert!(indexes.iter().any(|i| i == name), "{name}: {indexes:?}");
    }
    for refused in [
        "UPDATE disclosure_register SET payload = '{}' WHERE seq = 1",
        "DELETE FROM disclosure_register WHERE seq = 3",
        "INSERT INTO disclosure_register (seq, id, kind, created_at, payload, prev_hash, entry_hash) \
         VALUES (9, 'forged', 'RECEIPT', 0, '{}', 'x', 'y')",
        // The retired kinds are refused even at the end.
        "INSERT INTO disclosure_register (seq, id, kind, created_at, payload, prev_hash, entry_hash) \
         VALUES (4, 'forged', 'MANIFEST', 0, '{}', 'x', 'y')",
    ] {
        let outcome = sqlx::query(refused).execute(s.pool()).await;
        assert!(outcome.is_err(), "accepted: {refused}");
    }
    assert_eq!(register_len(&s).await, 3);

    // The register takes its next entry, and nothing is left to migrate.
    s.extend_preservation_hold(&held.id, 30, &rep, mins(4))
        .await
        .unwrap();
    let verified = s.verify_disclosure_register().await.unwrap();
    assert!(verified.ok() && verified.head.seq == 4, "{verified:?}");
    let plan = s.migration_plan().await.unwrap();
    assert!(plan.pending.is_empty() && plan.seal_reset.is_none());
}

/// A v16 register holding an entry of a retired kind: the dry run reports
/// it, the migration refuses and rolls back, and the database stays at 16.
async fn upgrade_to_v17_refuses_a_retired_register_kind(s: SqlStorage) {
    assert_eq!(s.schema_version().await.unwrap(), 16);
    testing::add_v18_columns(&s).await;
    let author = user(&s).await;
    let letter = approved(&s, &author.id).await;
    seal_origin(&s, OriginTargetType::Letter, &letter.id, "ORIGIN").await;
    testing::drop_v18_columns(&s).await;
    sqlx::query(
        "INSERT INTO disclosure_register (seq, id, kind, created_at, payload, prev_hash, entry_hash) \
         VALUES (1, 'manifest-1', 'MANIFEST', 0, '{\"month\":\"2026-11\"}', $1, $2)",
    )
    .bind(REGISTER_GENESIS_HASH)
    .bind("cd".repeat(32))
    .execute(s.pool())
    .await
    .unwrap();

    let plan = s.migration_plan().await.unwrap();
    let reset = plan.seal_reset.clone().expect("0017 is pending");
    assert_eq!(reset.retired_register_entries["MANIFEST"], 1);
    assert_eq!(reset.retired_register_entries["DISC_SHREDDED"], 0);
    assert_eq!(reset.sealed_origins_deleted, 1);
    assert!(reset.would_fail() && !plan.would_succeed());

    assert!(s.run_migrations().await.is_err());
    assert_eq!(s.schema_version().await.unwrap(), 16);
    // Rolled back as a whole: the seal it would have deleted is still there.
    assert_eq!(
        count(
            &s,
            "SELECT COUNT(*) AS n FROM origin_records WHERE seal_state = 'SEALED'"
        )
        .await,
        1
    );
    assert_eq!(register_len(&s).await, 1);
}

mod upgrade_to_v17 {
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn resets_the_seals_embedded() {
        let (storage, _dir) = hz_storage::testing::temp_storage_at(16).await;
        super::upgrade_to_v17_resets_the_seals(storage.clone()).await;
        storage.close().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn resets_the_seals_postgres() {
        match hz_storage::testing::postgres_storage_at(16).await {
            Some(storage) => {
                super::upgrade_to_v17_resets_the_seals(storage.clone()).await;
                storage.close().await;
            }
            None => eprintln!(
                "skipped upgrade_to_v17::resets_the_seals_postgres: HZ_TEST_DATABASE_URL is not set"
            ),
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn refuses_a_retired_register_kind_embedded() {
        let (storage, _dir) = hz_storage::testing::temp_storage_at(16).await;
        super::upgrade_to_v17_refuses_a_retired_register_kind(storage.clone()).await;
        storage.close().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn refuses_a_retired_register_kind_postgres() {
        match hz_storage::testing::postgres_storage_at(16).await {
            Some(storage) => {
                super::upgrade_to_v17_refuses_a_retired_register_kind(storage.clone()).await;
                storage.close().await;
            }
            None => eprintln!(
                "skipped upgrade_to_v17::refuses_a_retired_register_kind_postgres: HZ_TEST_DATABASE_URL is not set"
            ),
        }
    }
}
