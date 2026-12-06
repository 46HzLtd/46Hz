//! Raw text sealing (schema 18, `46hz-raw-v1`), bundle/copy propagation,
//! `seal-existing` upgrade methods, and `vacuum_raw_tables` on both engines.

#[macro_use]
mod common;

use common::*;
use hz_core::compliance::DisclosureBundle;
use hz_core::crypto::sha256_hex;
use hz_core::{
    AgeRange, DisclosureGround, LetterStatus, MaskState, OriginTargetType, RawSealState,
    ReplyStatus, RiskLevel, StaffRole, new_id,
};
use hz_storage::{
    ApplySealedRawComment, ApplySealedRawLetter, ApplySealedRawReply, BuildBundleFn, ConfirmDraft,
    DisclosureTarget, NewComment, NewDisclosure, NewDraft, NewStaffAccount, NewUser, RawSealData,
    SealedCopyInput, SealedCopyPayload, SealedTextValue, SqlStorage, StaffPassphrase,
    StorageEngine, SubmitCounselorReply, UnsealedRawCounts, testing,
};

dual!(
    raw_seals_persist_propagate_to_copies_and_bundles,
    seal_existing_methods_and_vacuum_work_on_both_engines,
);

const SIGNER: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const RECIPIENT: &str = "2222222222222222222222222222222222222222222222222222222222222222";
const SIGNATURE: &str =
    "-----BEGIN 46HZ SERVER SIGNATURE V4-----\nsig\n-----END 46HZ SERVER SIGNATURE V4-----\n";

fn armored(tag: &str) -> String {
    format!("-----BEGIN 46HZ SEALED RECORD V4-----\n{tag}\n-----END 46HZ SEALED RECORD V4-----\n")
}

fn sealed_raw(tag: &str) -> RawSealData {
    RawSealData {
        state: RawSealState::Sealed,
        sealed: Some(armored(tag)),
        signer: Some(SIGNER.to_owned()),
        recipients: vec![RECIPIENT.to_owned()],
    }
}

fn bundle_builder() -> BuildBundleFn {
    Box::new(|draft| {
        let sealed = draft
            .texts
            .iter()
            .map(|text| SealedTextValue {
                item_id: text.item_id.clone(),
                sealed: armored(&format!("text:{}", text.item_id)),
            })
            .collect();
        draft.into_bundle(sealed, Some(SIGNER), &[RECIPIENT.to_owned()], |_| {
            Ok(Some(SIGNATURE.to_owned()))
        })
    })
}

async fn representative(s: &SqlStorage) -> hz_storage::RegisterActor {
    let account = s
        .create_staff_account(
            NewStaffAccount {
                login_id: format!("rep-{}", new_id()),
                display_name: "Rep".into(),
                role: StaffRole::Admin,
                passphrase: StaffPassphrase {
                    digest: sha256_hex(new_id()),
                    iterations: 1_000,
                },
                enrollment_expires_at: Some(mins(60)),
                dev_seeded: false,
            },
            None,
            t0(),
        )
        .await
        .unwrap();
    let marked = s
        .set_staff_representative(&account.id, true, t0())
        .await
        .unwrap();
    marked.register_actor()
}

async fn raw_seals_persist_propagate_to_copies_and_bundles(s: SqlStorage) {
    let rep = representative(&s).await;
    let author = user(&s).await;
    let responder = user(&s).await;

    // 1. Draft with pre-assigned letter_id + raw_sealed, then confirm with edit_sealed.
    let letter_id = new_id();
    let letter_raw_armor = armored("letter-raw-v1");
    let letter_edit_armor = armored("letter-edit-v1");
    let draft = s
        .create_draft(
            NewDraft {
                letter_id: Some(letter_id.clone()),
                raw_seal: RawSealData {
                    state: RawSealState::Sealed,
                    sealed: Some(letter_raw_armor.clone()),
                    signer: Some(SIGNER.to_owned()),
                    recipients: vec![RECIPIENT.to_owned()],
                },
                ..testing::draft_input(&author.id, RiskLevel::Normal)
            },
            t0(),
        )
        .await
        .unwrap();
    assert_eq!(draft.id, letter_id);

    let confirmed = s
        .confirm_draft(
            ConfirmDraft {
                author_id: author.id.clone(),
                letter_id: letter_id.clone(),
                raw_text: None,
                processed_text: "가려진 편집 글이에요.".into(),
                risk_level: RiskLevel::Normal,
                origin: testing::origin_input(&author.id, mins(1)),
                edit_sealed: Some(letter_edit_armor.clone()),
                mask_state: Some(MaskState::Full),
                pending_text: None,
            },
            mins(1),
        )
        .await
        .unwrap();
    s.moderate_letter(
        hz_storage::ModerateLetter {
            letter_id: confirmed.id.clone(),
            status: LetterStatus::Approved,
            risk_level: RiskLevel::Normal,
            reason: None,
            actor: testing::test_actor(StaffRole::Admin),
        },
        mins(2),
        0,
    )
    .await
    .unwrap();

    // 2. Reply and comment with raw_sealed.
    s.claim_letter_for_reply(&letter_id, &responder.id, mins(3), LEASE)
        .await
        .unwrap();
    let reply_raw_armor = armored("reply-raw-v1");
    let mut r_in = reply_input(&letter_id, &responder.id);
    r_in.raw_seal = RawSealData {
        state: RawSealState::Sealed,
        sealed: Some(reply_raw_armor.clone()),
        signer: Some(SIGNER.to_owned()),
        recipients: vec![RECIPIENT.to_owned()],
    };
    r_in.origin.collected_at = mins(3);
    let reply = s.submit_reply(r_in, mins(3), LEASE).await.unwrap();
    moderate_reply(&s, &reply.id, ReplyStatus::Approved, mins(4), 0).await;

    let comment_raw_armor = armored("comment-raw-v1");
    let comment = s
        .add_comment(
            NewComment {
                comment_id: new_id(),
                letter_id: letter_id.clone(),
                author_id: author.id.clone(),
                selected_text: "가려진 구절".into(),
                content: "가려진 댓글".into(),
                max_per_user: 10,
                origin: testing::origin_input(&author.id, mins(5)),
                raw_seal: RawSealData {
                    state: RawSealState::Sealed,
                    sealed: Some(comment_raw_armor.clone()),
                    signer: Some(SIGNER.to_owned()),
                    recipients: vec![RECIPIENT.to_owned()],
                },
                mask_state: MaskState::Full,
                pending_text: None,
            },
            mins(5),
        )
        .await
        .unwrap();

    // 3. Export live texts into a 46hz-bundle-v2: raw_sealed and edit_sealed arrive byte-for-byte.
    let export = s
        .export_disclosure(
            NewDisclosure {
                ground: DisclosureGround::Warrant,
                agency: "법원".into(),
                document_number: "2026-영장-1".into(),
                request_sha256: None,
                period_from: None,
                period_to: None,
                note: None,
                targets: vec![
                    DisclosureTarget {
                        target_type: OriginTargetType::Letter,
                        target_id: letter_id.clone(),
                        origin: false,
                        text: true,
                    },
                    DisclosureTarget {
                        target_type: OriginTargetType::Reply,
                        target_id: reply.id.clone(),
                        origin: false,
                        text: true,
                    },
                    DisclosureTarget {
                        target_type: OriginTargetType::Comment,
                        target_id: comment.id.clone(),
                        origin: false,
                        text: true,
                    },
                ],
                notice_from: None,
                secrecy: false,
                actor: rep.clone(),
            },
            bundle_builder(),
            mins(6),
        )
        .await
        .unwrap();
    let bundle = DisclosureBundle::from_bytes(&export.bundle).unwrap();
    let manifest = bundle.check().unwrap();
    assert_eq!(manifest.format, hz_core::compliance::BUNDLE_FORMAT);
    assert_eq!(manifest.items.len(), 3);
    assert_eq!(
        bundle.raw_sealed(&manifest.items[0].item_id),
        Some(letter_raw_armor.as_str())
    );
    assert_eq!(
        bundle.edit_sealed(&manifest.items[0].item_id),
        Some(letter_edit_armor.as_str())
    );
    assert_eq!(
        bundle.raw_sealed(&manifest.items[1].item_id),
        Some(reply_raw_armor.as_str())
    );
    assert_eq!(bundle.edit_sealed(&manifest.items[1].item_id), None);
    assert_eq!(
        bundle.raw_sealed(&manifest.items[2].item_id),
        Some(comment_raw_armor.as_str())
    );

    // Tampering with raw_sealed inside the builder is refused before commit.
    let tampered = s
        .export_disclosure(
            NewDisclosure {
                ground: DisclosureGround::Warrant,
                agency: "법원".into(),
                document_number: "2026-영장-2".into(),
                request_sha256: None,
                period_from: None,
                period_to: None,
                note: None,
                targets: vec![DisclosureTarget {
                    target_type: OriginTargetType::Letter,
                    target_id: letter_id.clone(),
                    origin: false,
                    text: true,
                }],
                notice_from: None,
                secrecy: false,
                actor: rep.clone(),
            },
            Box::new(|mut draft| {
                draft.texts[0].raw_sealed = None;
                bundle_builder()(draft)
            }),
            mins(7),
        )
        .await;
    assert!(tampered.is_err(), "dropping raw_sealed must be refused");

    // 4. Escalate & delete the letter: raw_sealed moves to sealed_items.raw_sealed,
    //    and exporting the deleted letter's SEALED_COPY carries raw_sealed verbatim.
    s.override_letter_risk(
        hz_storage::OverrideLetterRisk {
            letter_id: letter_id.clone(),
            risk_level: RiskLevel::High,
            reason: None,
            actor: testing::test_actor(StaffRole::Admin),
        },
        mins(8),
    )
    .await
    .unwrap();
    s.delete_letter_with_seal(
        &author.id,
        &letter_id,
        mins(9),
        Some(Box::new(move |input: SealedCopyInput| {
            assert_eq!(input.raw_sealed.as_deref(), Some(letter_raw_armor.as_str()));
            assert_eq!(
                input.edit_sealed.as_deref(),
                Some(letter_edit_armor.as_str())
            );
            Ok(Some(SealedCopyPayload {
                sealed: armored("copy-v4"),
                seal_signer: Some(SIGNER.to_owned()),
                seal_recipients: vec![RECIPIENT.to_owned()],
                content_sha256: sha256_hex(input.raw_text.as_bytes()),
                raw_sealed: input.raw_sealed,
            }))
        })),
    )
    .await
    .unwrap();

    let stored_copies = s.list_sealed_items_for_letter(&letter_id).await.unwrap();
    assert_eq!(stored_copies.len(), 1);
    assert_eq!(
        stored_copies[0].raw_sealed.as_deref(),
        Some(armored("letter-raw-v1").as_str())
    );

    let copy_export = s
        .export_disclosure(
            NewDisclosure {
                ground: DisclosureGround::Warrant,
                agency: "법원".into(),
                document_number: "2026-영장-3".into(),
                request_sha256: None,
                period_from: None,
                period_to: None,
                note: None,
                targets: vec![DisclosureTarget {
                    target_type: OriginTargetType::Letter,
                    target_id: letter_id.clone(),
                    origin: false,
                    text: true,
                }],
                notice_from: None,
                secrecy: false,
                actor: rep,
            },
            bundle_builder(),
            mins(10),
        )
        .await
        .unwrap();
    let copy_bundle = DisclosureBundle::from_bytes(&copy_export.bundle).unwrap();
    let copy_manifest = copy_bundle.check().unwrap();
    assert_eq!(copy_manifest.items.len(), 1);
    assert_eq!(
        copy_bundle.raw_sealed(&copy_manifest.items[0].item_id),
        Some(armored("letter-raw-v1").as_str())
    );
}

async fn seal_existing_methods_and_vacuum_work_on_both_engines(s: SqlStorage) {
    let author = user(&s).await;
    let responder = user(&s).await;
    let young = s
        .create_user(
            NewUser {
                age_range: AgeRange::Under18,
                ..testing::new_user_input()
            },
            t0(),
        )
        .await
        .unwrap();
    let counselor_acct = s
        .create_staff_account(
            NewStaffAccount {
                login_id: format!("counselor-{}", new_id()),
                display_name: "Counselor".into(),
                role: StaffRole::Moderator,
                passphrase: StaffPassphrase {
                    digest: sha256_hex(new_id()),
                    iterations: 1_000,
                },
                enrollment_expires_at: Some(mins(60)),
                dev_seeded: false,
            },
            None,
            t0(),
        )
        .await
        .unwrap();

    // Unsealed peer letter + peer reply + comment, plus a counselor letter + counselor reply.
    let letter = approved(&s, &author.id).await;
    let reply = reply_as(&s, &letter.id, &responder.id, mins(1)).await;
    let comment = s
        .add_comment(
            NewComment {
                comment_id: new_id(),
                letter_id: letter.id.clone(),
                author_id: author.id.clone(),
                selected_text: "원래 구절".into(),
                content: "원래 댓글".into(),
                max_per_user: 10,
                origin: testing::origin_input(&author.id, mins(2)),
                raw_seal: RawSealData::default(),
                mask_state: MaskState::Full,
                pending_text: None,
            },
            mins(2),
        )
        .await
        .unwrap();
    let young_letter =
        testing::create_submitted_letter(&s, &young.id, RiskLevel::Normal, mins(3)).await;
    let counselor_uid = new_id();
    let counselor_reply = s
        .submit_counselor_reply(
            SubmitCounselorReply {
                reply_id: new_id(),
                letter_id: young_letter.id.clone(),
                counselor_user_id: counselor_uid.clone(),
                text: "상담가 답장 원문 그대로".into(),
                actor: counselor_acct.actor(),
                origin: testing::origin_input(&counselor_uid, mins(4)),
                raw_seal: RawSealData::default(),
            },
            mins(4),
            0,
        )
        .await
        .unwrap()
        .reply;

    assert_eq!(
        s.count_unsealed_raw().await.unwrap(),
        UnsealedRawCounts {
            letters: 2,
            replies: 2,
            comments: 1,
        }
    );

    let letters = s.list_unsealed_raw_letters(10).await.unwrap();
    assert_eq!(letters.len(), 2);
    for l in &letters {
        assert!(
            s.apply_sealed_raw_letter(ApplySealedRawLetter {
                id: l.id.clone(),
                raw_text: "가린 원문".into(),
                processed_text: "가린 다듬은 글".into(),
                raw_seal: sealed_raw(&format!("upgrade-letter-{}", l.id)),
                mask_state: MaskState::Full,
                pending_text: None,
            })
            .await
            .unwrap()
        );
    }
    // Idempotent: applying a second time returns false.
    assert!(
        !s.apply_sealed_raw_letter(ApplySealedRawLetter {
            id: letter.id.clone(),
            raw_text: "덮어쓰기".into(),
            processed_text: "덮어쓰기".into(),
            raw_seal: sealed_raw("again"),
            mask_state: MaskState::Full,
            pending_text: None,
        })
        .await
        .unwrap()
    );

    let replies = s.list_unsealed_raw_replies(10).await.unwrap();
    assert_eq!(replies.len(), 2);
    let peer_row = replies.iter().find(|r| r.id == reply.id).unwrap();
    assert!(!peer_row.from_counselor);
    let counsel_row = replies.iter().find(|r| r.id == counselor_reply.id).unwrap();
    assert!(counsel_row.from_counselor);
    for r in &replies {
        let (new_raw, new_coached) = if r.from_counselor {
            (r.raw_text.clone(), r.coached_text.clone())
        } else {
            ("가린 답장 원문".into(), "가린 코칭 답장".into())
        };
        assert!(
            s.apply_sealed_raw_reply(ApplySealedRawReply {
                id: r.id.clone(),
                raw_text: new_raw,
                coached_text: new_coached,
                raw_seal: sealed_raw(&format!("upgrade-reply-{}", r.id)),
                mask_state: MaskState::Full,
                pending_text: None,
            })
            .await
            .unwrap()
        );
    }

    let comments = s.list_unsealed_raw_comments(10).await.unwrap();
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0].id, comment.id);
    assert!(
        s.apply_sealed_raw_comment(ApplySealedRawComment {
            id: comment.id.clone(),
            selected_text: "가린 구절".into(),
            content: "가린 댓글".into(),
            raw_seal: sealed_raw("upgrade-comment"),
            mask_state: MaskState::Full,
            pending_text: None,
        })
        .await
        .unwrap()
    );

    assert_eq!(
        s.count_unsealed_raw().await.unwrap(),
        UnsealedRawCounts::default()
    );
    assert_eq!(
        s.get_reply(&counselor_reply.id)
            .await
            .unwrap()
            .unwrap()
            .coached_text,
        "상담가 답장 원문 그대로"
    );
    // VACUUM (SQLite) and VACUUM FULL letters/replies/letter_comments (Postgres).
    s.vacuum_raw_tables().await.unwrap();
}

async fn upgrade_to_v18_keeps_existing_rows_and_adds_raw_sealing(s: SqlStorage) {
    assert_eq!(s.schema_version().await.unwrap(), 17);
    testing::add_v18_columns(&s).await;
    let author = user(&s).await;
    let responder = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let reply = reply_as(&s, &letter.id, &responder.id, mins(1)).await;
    let comment = s
        .add_comment(
            NewComment {
                comment_id: new_id(),
                letter_id: letter.id.clone(),
                author_id: author.id.clone(),
                selected_text: "마음".into(),
                content: "함께 있어요.".into(),
                max_per_user: 10,
                origin: testing::origin_input(&author.id, mins(2)),
                raw_seal: RawSealData::default(),
                mask_state: MaskState::Full,
                pending_text: None,
            },
            mins(2),
        )
        .await
        .unwrap();
    testing::drop_v18_columns(&s).await;

    assert_eq!(s.run_migrations().await.unwrap(), 19);
    let report = s.verify_data_contract().await.unwrap();
    assert!(report.ok, "{:?}", report.errors);

    assert_eq!(
        s.count_unsealed_raw().await.unwrap(),
        UnsealedRawCounts {
            letters: 1,
            replies: 1,
            comments: 1,
        }
    );
    assert_eq!(
        s.get_letter(&letter.id).await.unwrap().unwrap().id,
        letter.id
    );
    assert_eq!(s.get_reply(&reply.id).await.unwrap().unwrap().id, reply.id);
    assert_eq!(
        s.letter_detail(&letter.id, &author.id, mins(3))
            .await
            .unwrap()
            .unwrap()
            .comments[0]
            .id,
        comment.id
    );

    // CHECK constraints refuse invalid raw_seal_state / mask_state on all three tables.
    for bad in [
        format!(
            "UPDATE letters SET raw_seal_state = 'BOGUS' WHERE id = '{}'",
            letter.id
        ),
        format!(
            "UPDATE letters SET mask_state = 'BOGUS' WHERE id = '{}'",
            letter.id
        ),
        format!(
            "UPDATE replies SET raw_seal_state = 'BOGUS' WHERE id = '{}'",
            reply.id
        ),
        format!(
            "UPDATE replies SET mask_state = 'BOGUS' WHERE id = '{}'",
            reply.id
        ),
        format!(
            "UPDATE letter_comments SET raw_seal_state = 'BOGUS' WHERE id = '{}'",
            comment.id
        ),
        format!(
            "UPDATE letter_comments SET mask_state = 'BOGUS' WHERE id = '{}'",
            comment.id
        ),
    ] {
        assert!(
            sqlx::query(&bad).execute(s.pool()).await.is_err(),
            "CHECK failed to reject: {bad}"
        );
    }
}

mod upgrade_to_v18 {
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn embedded() {
        let (storage, _dir) = hz_storage::testing::temp_storage_at(17).await;
        super::upgrade_to_v18_keeps_existing_rows_and_adds_raw_sealing(storage.clone()).await;
        storage.close().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn postgres() {
        match hz_storage::testing::postgres_storage_at(17).await {
            Some(storage) => {
                super::upgrade_to_v18_keeps_existing_rows_and_adds_raw_sealing(storage.clone())
                    .await;
                storage.close().await;
            }
            None => eprintln!("skipped upgrade_to_v18::postgres: HZ_TEST_DATABASE_URL is not set"),
        }
    }
}
