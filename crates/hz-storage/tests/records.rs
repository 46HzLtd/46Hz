//! "My records" (P11, `StorageEngine::user_records`): a person sees their own
//! origin records and the sealed copies of troubling letters they deleted,
//! nothing of anyone else, and never a sealed value, a digest or the reason a
//! record became troubling. Records outlive the letter, reply or comment they
//! were written for.

#[macro_use]
mod common;

use chrono::Months;
use common::*;
use hz_core::{OriginTargetType, OriginTier, OsFamily, RiskLevel, SealState};
use hz_storage::{
    ConfirmDraft, DeleteLetterOutcome, NewComment, NewOriginRecord, SealedCopyInput,
    SealedCopyPayload, SessionClient, SqlStorage, StorageEngine, UserOriginRecord, testing,
};

dual!(
    records_list_only_the_callers_own,
    records_outlive_their_letter_and_show_sealed_copies,
    records_limit_reports_truncation,
    records_never_carry_sealed_values,
);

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

/// `(kind, target id)` of each record, in the order they were returned.
fn targets(records: &[UserOriginRecord]) -> Vec<(OriginTargetType, String)> {
    records
        .iter()
        .map(|r| (r.target_type, r.target_id.clone()))
        .collect()
}

async fn records_list_only_the_callers_own(s: SqlStorage) {
    let author = user(&s).await;
    let responder = user(&s).await;
    let stranger = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let reply = reply_as(&s, &letter.id, &responder.id, mins(1)).await;
    let authors_comment = s
        .add_comment(comment_input(&letter.id, &author.id, 2), mins(2))
        .await
        .unwrap();
    let responders_comment = s
        .add_comment(comment_input(&letter.id, &responder.id, 3), mins(3))
        .await
        .unwrap();

    // Newest first, and only what the caller wrote.
    let mine = s.user_records(&author.id, 0).await.unwrap();
    assert_eq!(
        targets(&mine.origins),
        [
            (OriginTargetType::Comment, authors_comment.id.clone()),
            (OriginTargetType::Letter, letter.id.clone()),
        ]
    );
    assert!(!mine.origins_truncated);
    assert!(mine.sealed_copies.is_empty());
    let theirs = s.user_records(&responder.id, 0).await.unwrap();
    assert_eq!(
        targets(&theirs.origins),
        [
            (OriginTargetType::Comment, responders_comment.id.clone()),
            (OriginTargetType::Reply, reply.id.clone()),
        ]
    );

    // Every record names the letter it belongs to and shows the coarse,
    // clear columns as they were collected.
    for record in mine.origins.iter().chain(&theirs.origins) {
        assert_eq!(record.letter_id.as_deref(), Some(letter.id.as_str()));
        assert!(record.target_exists());
        assert_eq!(record.client, SessionClient::Web);
        assert_eq!(record.os_family, Some(OsFamily::Windows));
        assert_eq!(record.seal_state, SealState::NoKey);
        assert_eq!(record.tier, OriginTier::Ordinary);
        assert_eq!(record.troubling_since, None);
    }
    assert_eq!(mine.origins[1].collected_at, t0());
    assert_eq!(mine.origins[0].collected_at, mins(2));
    assert_eq!(theirs.origins[1].collected_at, mins(1));
    assert_eq!(
        mine.origins[1].retained_until(3, 12),
        t0().checked_add_months(Months::new(3))
    );

    // The record ids are the stored ones, each listed once.
    let stored = s
        .list_origin_records(OriginTargetType::Letter, &letter.id)
        .await
        .unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(mine.origins[1].id, stored[0].id);

    // Someone who wrote nothing, and an id nobody has, get empty lists.
    for nobody in [stranger.id.as_str(), "no-such-user"] {
        let none = s.user_records(nobody, 0).await.unwrap();
        assert!(none.origins.is_empty() && none.sealed_copies.is_empty());
        assert!(!none.origins_truncated);
    }
}

async fn records_outlive_their_letter_and_show_sealed_copies(s: SqlStorage) {
    let author = user(&s).await;
    let responder = user(&s).await;
    // HIGH at confirmation: troubling from t0.
    let troubling = testing::create_submitted_letter(&s, &author.id, RiskLevel::High, t0()).await;
    let ordinary = testing::create_approved_letter(&s, &author.id, mins(1)).await;
    let reply = reply_as(&s, &ordinary.id, &responder.id, mins(2)).await;

    let before = s.user_records(&author.id, 0).await.unwrap();
    assert_eq!(
        targets(&before.origins),
        [
            (OriginTargetType::Letter, ordinary.id.clone()),
            (OriginTargetType::Letter, troubling.id.clone()),
        ]
    );
    let kept = &before.origins[1];
    assert_eq!(kept.tier, OriginTier::Troubling);
    assert_eq!(kept.troubling_since, Some(t0()));
    assert_eq!(
        kept.retained_until(3, 12),
        t0().checked_add_months(Months::new(12)),
        "a troubling record is kept from the day it became troubling"
    );
    assert_eq!(before.origins[0].tier, OriginTier::Ordinary);
    assert_eq!(
        before.origins[0].retained_until(3, 12),
        mins(1).checked_add_months(Months::new(3))
    );
    assert!(before.sealed_copies.is_empty());

    // Deleting the troubling letter leaves a sealed copy and the record.
    let outcome = s
        .delete_letter_with_seal(
            &author.id,
            &troubling.id,
            mins(5),
            Some(Box::new(|input: SealedCopyInput| {
                Ok(Some(SealedCopyPayload {
                    sealed: format!("sealed-copy-of:{}", input.item_id),
                    seal_signer: Some("SIGNER".into()),
                    seal_recipients: vec!["RECIPIENT".into()],
                    content_sha256: hz_core::crypto::sha256_hex(input.raw_text.as_bytes()),
                    raw_sealed: input.raw_sealed,
                }))
            })),
        )
        .await
        .unwrap();
    let DeleteLetterOutcome::TroublingSealed { item_id } = outcome else {
        panic!("expected a sealed copy, got {outcome:?}");
    };
    let after = s.user_records(&author.id, 0).await.unwrap();
    assert_eq!(
        targets(&after.origins),
        targets(&before.origins),
        "the record outlives its letter"
    );
    assert_eq!(after.origins[1].letter_id, None);
    assert!(!after.origins[1].target_exists());
    assert!(after.origins[0].target_exists());
    assert_eq!(after.sealed_copies.len(), 1);
    let copy = &after.sealed_copies[0];
    assert_eq!(copy.id, item_id);
    assert_eq!(copy.letter_id, troubling.id);
    assert_eq!(copy.troubling_since, t0());
    assert_eq!(copy.created_at, mins(5));
    assert_eq!(
        copy.retained_until(12),
        t0().checked_add_months(Months::new(12))
    );

    // The copy is the author's alone.
    let responders = s.user_records(&responder.id, 0).await.unwrap();
    assert!(responders.sealed_copies.is_empty());
    assert_eq!(
        targets(&responders.origins),
        [(OriginTargetType::Reply, reply.id.clone())]
    );
    assert_eq!(
        responders.origins[0].letter_id.as_deref(),
        Some(ordinary.id.as_str())
    );

    // An ordinary letter leaves no copy; its reply goes with it, and both
    // records stay until their own retention ends.
    s.delete_letter(&author.id, &ordinary.id, mins(6))
        .await
        .unwrap();
    let responders = s.user_records(&responder.id, 0).await.unwrap();
    assert_eq!(
        targets(&responders.origins),
        [(OriginTargetType::Reply, reply.id.clone())]
    );
    assert_eq!(responders.origins[0].letter_id, None);
    let authors = s.user_records(&author.id, 0).await.unwrap();
    assert_eq!(authors.origins.len(), 2);
    assert!(authors.origins.iter().all(|r| !r.target_exists()));
    assert_eq!(authors.sealed_copies.len(), 1);

    // The purge is what ends a record: afterwards it is no longer listed.
    let removed = s
        .purge_origin_records(mins(1).checked_add_months(Months::new(3)).unwrap() + minutes(1))
        .await
        .unwrap();
    assert_eq!(removed, 2, "the ordinary letter's record and its reply's");
    let authors = s.user_records(&author.id, 0).await.unwrap();
    assert_eq!(
        targets(&authors.origins),
        [(OriginTargetType::Letter, troubling.id.clone())]
    );
    assert!(
        s.user_records(&responder.id, 0)
            .await
            .unwrap()
            .origins
            .is_empty()
    );
}

fn minutes(n: i64) -> chrono::Duration {
    chrono::Duration::minutes(n)
}

async fn records_limit_reports_truncation(s: SqlStorage) {
    let author = user(&s).await;
    let mut letters = Vec::new();
    for minute in 0..3 {
        letters.push(
            testing::create_submitted_letter(&s, &author.id, RiskLevel::Normal, mins(minute)).await,
        );
    }
    let newest_two = s.user_records(&author.id, 2).await.unwrap();
    assert_eq!(
        targets(&newest_two.origins),
        [
            (OriginTargetType::Letter, letters[2].id.clone()),
            (OriginTargetType::Letter, letters[1].id.clone()),
        ]
    );
    assert!(newest_two.origins_truncated);
    for limit in [3, 4, 0] {
        let all = s.user_records(&author.id, limit).await.unwrap();
        assert_eq!(all.origins.len(), 3, "limit {limit}");
        assert!(!all.origins_truncated, "limit {limit}");
    }
}

async fn records_never_carry_sealed_values(s: SqlStorage) {
    const SEALED_MARKER: &str = "my-records-sealed-origin-marker";
    const SIGNER_MARKER: &str = "SIGNERFINGERPRINTMARKER";
    const RECIPIENT_MARKER: &str = "RECIPIENTFINGERPRINTMARKER";
    const COPY_MARKER: &str = "my-records-sealed-copy-marker";
    const COPY_DIGEST_MARKER: &str = "copy-digest-marker";
    let author = user(&s).await;
    let draft = s
        .create_draft(testing::draft_input(&author.id, RiskLevel::High), t0())
        .await
        .unwrap();
    let content_sha256 = "ab".repeat(32);
    let letter = s
        .confirm_draft(
            ConfirmDraft {
                author_id: author.id.clone(),
                letter_id: draft.id.clone(),
                raw_text: None,
                processed_text: draft.processed_text.clone(),
                risk_level: RiskLevel::High,
                origin: NewOriginRecord {
                    seal_state: SealState::Sealed,
                    sealed: Some(format!(
                        "-----BEGIN 46HZ SEALED RECORD V4-----\n{SEALED_MARKER}\n-----END 46HZ SEALED RECORD V4-----\n"
                    )),
                    seal_signer: Some(SIGNER_MARKER.into()),
                    seal_recipients: vec![RECIPIENT_MARKER.into()],
                    content_sha256: content_sha256.clone(),
                    ..testing::origin_input(&author.id, t0())
                },
                edit_sealed: None,
                mask_state: None,
                pending_text: None,
            },
            t0(),
        )
        .await
        .unwrap();
    s.delete_letter_with_seal(
        &author.id,
        &letter.id,
        mins(1),
        Some(Box::new(|_input: SealedCopyInput| {
            Ok(Some(SealedCopyPayload {
                sealed: COPY_MARKER.into(),
                seal_signer: Some(SIGNER_MARKER.into()),
                seal_recipients: vec![RECIPIENT_MARKER.into()],
                content_sha256: COPY_DIGEST_MARKER.into(),
                raw_sealed: None,
            }))
        })),
    )
    .await
    .unwrap();

    let records = s.user_records(&author.id, 0).await.unwrap();
    assert_eq!(records.origins.len(), 1);
    let record = &records.origins[0];
    assert_eq!(record.seal_state, SealState::Sealed);
    assert_eq!(record.tier, OriginTier::Troubling);
    assert_eq!(records.sealed_copies.len(), 1);

    // Whatever a caller does with the answer, the sealed values, their key
    // fingerprints, the digests, the troubling reason and the owner id are
    // not in it.
    let wire = serde_json::to_string(&records).unwrap();
    let debug = format!("{records:?}");
    let reason = hz_core::moderation::troubling_reason::LETTER_CONFIRMED_HIGH_RISK;
    for hidden in [
        SEALED_MARKER,
        "BEGIN 46HZ SEALED RECORD V4",
        SIGNER_MARKER,
        RECIPIENT_MARKER,
        COPY_MARKER,
        COPY_DIGEST_MARKER,
        content_sha256.as_str(),
        reason,
        author.id.as_str(),
    ] {
        assert!(!wire.contains(hidden), "{hidden} is in the answer: {wire}");
        assert!(
            !debug.contains(hidden),
            "{hidden} is in the answer: {debug}"
        );
    }
    for absent in [
        "sealed\"",
        "sealSigner",
        "sealRecipients",
        "contentSha256",
        "userId",
        // No network (ASN) is recorded in clear any more (schema 15).
        "\"asn",
    ] {
        assert!(!wire.contains(absent), "{absent} is a field of the answer");
    }
    // The stored rows do hold them: the read leaves them out, it did not
    // lose them.
    let stored = s
        .list_origin_records(OriginTargetType::Letter, &letter.id)
        .await
        .unwrap();
    assert!(stored[0].sealed.as_deref().unwrap().contains(SEALED_MARKER));
    assert_eq!(
        s.list_sealed_items(10).await.unwrap()[0].sealed,
        COPY_MARKER
    );
}
