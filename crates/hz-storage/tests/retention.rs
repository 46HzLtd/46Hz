//! Retention tiers (P7) and sealed backup copy on deleted troubling letters (P8):
//! every escalation path, non-escalation of `SENSITIVE` and low-risk `ROUTED_TO_SUPPORT`,
//! no demotion & earliest-timestamp retention, silent skip on purged records, `sealed_items`
//! capture without plaintext leakage, fail-open deletion, and separate tier purges.

#[macro_use]
mod common;

use chrono::{DateTime, Duration, Utc};
use common::*;
use hz_core::crypto::sha256_hex;
use hz_core::moderation::troubling_reason;
use hz_core::{
    LetterStatus, OriginTargetType, OriginTier, ReplyStatus, ReplyType, RiskLevel,
    SealedCopyTargetType, StaffRole,
};
use hz_storage::{
    ConfirmDraft, DeleteLetterOutcome, ModerateLetter, NewComment, NewDraft, OverrideLetterRisk,
    SealedCopyInput, SealedCopyPayload, SqlStorage, StorageEngine, SubmitFeedback, testing,
};
use std::sync::{Arc, Mutex};

dual!(
    draft_confirmation_escalation_rules,
    moderation_and_override_escalation_without_demotion,
    reply_rejected_and_reported_escalation,
    suspension_escalates_all_remaining_origins_without_demotion,
    escalation_ignores_already_purged_origin_record,
    letter_retention_info_checks_letter_replies_and_comments,
    delete_troubling_letter_seals_copy_and_leaves_no_plaintext,
    delete_letter_triggered_by_troubling_reply_or_comment,
    delete_ordinary_letter_does_not_seal_and_fail_open_never_blocks,
    tiered_purges_respect_tier_and_strict_boundaries
);

async fn draft(
    s: &SqlStorage,
    author_id: &str,
    raw_text: &str,
    now: DateTime<Utc>,
) -> hz_core::Letter {
    s.create_draft(
        NewDraft {
            letter_id: None,
            author_id: author_id.to_owned(),
            raw_text: raw_text.to_owned(),
            processed_text: format!("processed: {raw_text}"),
            emotion_tags: vec!["anxious".into()],
            situation_tags: vec!["night".into()],
            desired_reply_type: ReplyType::Comfort,
            risk_level: RiskLevel::Normal,
            language: "ko_KR".into(),
            max_replies: 7,
            raw_seal: hz_storage::RawSealData::default(),
            mask_state: hz_core::MaskState::Full,
            pending_text: None,
        },
        now,
    )
    .await
    .unwrap()
}

async fn single_origin(
    s: &SqlStorage,
    target_type: OriginTargetType,
    target_id: &str,
) -> hz_storage::OriginRecord {
    let mut rows = s.list_origin_records(target_type, target_id).await.unwrap();
    assert_eq!(rows.len(), 1, "expected 1 origin record for {target_id}");
    rows.remove(0)
}

async fn draft_confirmation_escalation_rules(s: SqlStorage) {
    let author = user(&s).await;

    for (risk, expected_tier, expected_reason) in [
        (RiskLevel::Normal, OriginTier::Ordinary, None),
        (RiskLevel::Sensitive, OriginTier::Ordinary, None),
        (
            RiskLevel::High,
            OriginTier::Troubling,
            Some(troubling_reason::LETTER_CONFIRMED_HIGH_RISK),
        ),
        (
            // Held like HIGH: only a person rejects a letter.
            RiskLevel::Blocked,
            OriginTier::Troubling,
            Some(troubling_reason::LETTER_CONFIRMED_HIGH_RISK),
        ),
    ] {
        let d = draft(&s, &author.id, &format!("letter-{risk:?}"), t0()).await;
        let ts = mins(5);
        s.confirm_draft(
            ConfirmDraft {
                author_id: author.id.clone(),
                letter_id: d.id.clone(),
                raw_text: None,
                processed_text: format!("confirmed-{risk:?}"),
                risk_level: risk,
                origin: testing::origin_input(&author.id, ts),
                edit_sealed: None,
                mask_state: None,
                pending_text: None,
            },
            ts,
        )
        .await
        .unwrap();

        let origin = single_origin(&s, OriginTargetType::Letter, &d.id).await;
        assert_eq!(origin.tier, expected_tier, "risk={risk:?}");
        assert_eq!(origin.troubling_reason.as_deref(), expected_reason);
        assert_eq!(
            origin.troubling_since,
            expected_reason.map(|_| ts),
            "risk={risk:?}"
        );
    }
}

async fn moderation_and_override_escalation_without_demotion(s: SqlStorage) {
    let author = user(&s).await;
    let actor = testing::test_actor(StaffRole::Admin);

    // ROUTED_TO_SUPPORT with risk < HIGH (SENSITIVE) stays ORDINARY.
    let routed_low =
        testing::create_submitted_letter(&s, &author.id, RiskLevel::Normal, t0()).await;
    s.moderate_letter(
        ModerateLetter {
            letter_id: routed_low.id.clone(),
            status: LetterStatus::RoutedToSupport,
            risk_level: RiskLevel::Sensitive,
            reason: Some("needs care info".into()),
            actor: actor.clone(),
        },
        mins(2),
        0,
    )
    .await
    .unwrap();
    let routed_origin = single_origin(&s, OriginTargetType::Letter, &routed_low.id).await;
    assert_eq!(routed_origin.tier, OriginTier::Ordinary);
    assert_eq!(routed_origin.troubling_since, None);
    assert_eq!(routed_origin.troubling_reason, None);

    // Moderating REJECTED escalates with LETTER_REJECTED; further risk edit keeps first reason & timestamp.
    let rej = testing::create_submitted_letter(&s, &author.id, RiskLevel::Normal, t0()).await;
    let t_rej = mins(3);
    s.moderate_letter(
        ModerateLetter {
            letter_id: rej.id.clone(),
            status: LetterStatus::Rejected,
            risk_level: RiskLevel::Blocked,
            reason: Some("policy violation".into()),
            actor: actor.clone(),
        },
        t_rej,
        0,
    )
    .await
    .unwrap();
    let rej_origin = single_origin(&s, OriginTargetType::Letter, &rej.id).await;
    assert_eq!(rej_origin.tier, OriginTier::Troubling);
    assert_eq!(rej_origin.troubling_since, Some(t_rej));
    assert_eq!(
        rej_origin.troubling_reason.as_deref(),
        Some(troubling_reason::LETTER_REJECTED)
    );

    // Overriding a letter's risk DOWN never demotes TROUBLING -> ORDINARY.
    s.override_letter_risk(
        OverrideLetterRisk {
            letter_id: rej.id.clone(),
            risk_level: RiskLevel::Normal,
            reason: Some("lower risk note".into()),
            actor: actor.clone(),
        },
        mins(6),
    )
    .await
    .unwrap();
    let after_down = single_origin(&s, OriginTargetType::Letter, &rej.id).await;
    assert_eq!(after_down.tier, OriginTier::Troubling);
    assert_eq!(after_down.troubling_since, Some(t_rej));
    assert_eq!(
        after_down.troubling_reason.as_deref(),
        Some(troubling_reason::LETTER_REJECTED)
    );

    // Moderating a PENDING letter to HIGH risk escalates with LETTER_HIGH_RISK.
    let mod_high = testing::create_submitted_letter(&s, &author.id, RiskLevel::Normal, t0()).await;
    let t_high = mins(4);
    s.moderate_letter(
        ModerateLetter {
            letter_id: mod_high.id.clone(),
            status: LetterStatus::RoutedToSupport,
            risk_level: RiskLevel::High,
            reason: None,
            actor: actor.clone(),
        },
        t_high,
        0,
    )
    .await
    .unwrap();
    let high_origin = single_origin(&s, OriginTargetType::Letter, &mod_high.id).await;
    assert_eq!(high_origin.tier, OriginTier::Troubling);
    assert_eq!(high_origin.troubling_since, Some(t_high));
    assert_eq!(
        high_origin.troubling_reason.as_deref(),
        Some(troubling_reason::LETTER_HIGH_RISK)
    );

    // Override risk to HIGH/BLOCKED escalates with LETTER_RISK_OVERRIDDEN; subsequent escalation keeps first ts.
    let ovr = approved(&s, &author.id).await;
    let t_ovr = mins(5);
    s.override_letter_risk(
        OverrideLetterRisk {
            letter_id: ovr.id.clone(),
            risk_level: RiskLevel::High,
            reason: Some("manual flag".into()),
            actor: actor.clone(),
        },
        t_ovr,
    )
    .await
    .unwrap();
    let ovr_origin = single_origin(&s, OriginTargetType::Letter, &ovr.id).await;
    assert_eq!(ovr_origin.tier, OriginTier::Troubling);
    assert_eq!(ovr_origin.troubling_since, Some(t_ovr));
    assert_eq!(
        ovr_origin.troubling_reason.as_deref(),
        Some(troubling_reason::LETTER_RISK_OVERRIDDEN)
    );

    // Re-rejecting later keeps t_ovr & LETTER_RISK_OVERRIDDEN.
    s.moderate_letter(
        ModerateLetter {
            letter_id: ovr.id.clone(),
            status: LetterStatus::Rejected,
            risk_level: RiskLevel::High,
            reason: Some("later rejected".into()),
            actor,
        },
        mins(10),
        0,
    )
    .await
    .unwrap();
    let after_re = single_origin(&s, OriginTargetType::Letter, &ovr.id).await;
    assert_eq!(after_re.troubling_since, Some(t_ovr));
    assert_eq!(
        after_re.troubling_reason.as_deref(),
        Some(troubling_reason::LETTER_RISK_OVERRIDDEN)
    );
}

async fn reply_rejected_and_reported_escalation(s: SqlStorage) {
    let author = user(&s).await;
    let responder = user(&s).await;
    let letter = approved(&s, &author.id).await;

    // Feedback WITHOUT report_reason keeps reply ORDINARY.
    let r1 = reply_as(&s, &letter.id, &responder.id, t0()).await;
    moderate_reply(&s, &r1.id, ReplyStatus::Approved, mins(1), 0).await;
    s.submit_feedback(
        SubmitFeedback {
            reply_id: r1.id.clone(),
            from_user_id: author.id.clone(),
            felt_understood: true,
            helpful: true,
            too_judgmental: false,
            too_much_advice: false,
            report_reason: None,
        },
        mins(2),
    )
    .await
    .unwrap();
    let o1 = single_origin(&s, OriginTargetType::Reply, &r1.id).await;
    assert_eq!(o1.tier, OriginTier::Ordinary);

    // Feedback WITH report_reason escalates reply with REPLY_REPORTED; later REJECT keeps first timestamp/reason.
    let t_report = mins(3);
    // One reply per responder and letter: each case gets its own responder.
    let responder2 = user(&s).await;
    let r2 = reply_as(&s, &letter.id, &responder2.id, t0()).await;
    moderate_reply(&s, &r2.id, ReplyStatus::Approved, mins(1), 0).await;
    s.submit_feedback(
        SubmitFeedback {
            reply_id: r2.id.clone(),
            from_user_id: author.id.clone(),
            felt_understood: false,
            helpful: false,
            too_judgmental: true,
            too_much_advice: false,
            report_reason: Some("harmful message".into()),
        },
        t_report,
    )
    .await
    .unwrap();
    let o2 = single_origin(&s, OriginTargetType::Reply, &r2.id).await;
    assert_eq!(o2.tier, OriginTier::Troubling);
    assert_eq!(o2.troubling_since, Some(t_report));
    assert_eq!(
        o2.troubling_reason.as_deref(),
        Some(troubling_reason::REPLY_REPORTED)
    );

    moderate_reply(&s, &r2.id, ReplyStatus::Rejected, mins(4), 0).await;
    let o2_after = single_origin(&s, OriginTargetType::Reply, &r2.id).await;
    assert_eq!(o2_after.troubling_since, Some(t_report));
    assert_eq!(
        o2_after.troubling_reason.as_deref(),
        Some(troubling_reason::REPLY_REPORTED)
    );

    // Reply REJECTED directly escalates with REPLY_REJECTED.
    let responder3 = user(&s).await;
    let r3 = reply_as(&s, &letter.id, &responder3.id, t0()).await;
    let t_rej = mins(5);
    moderate_reply(&s, &r3.id, ReplyStatus::Rejected, t_rej, 0).await;
    let o3 = single_origin(&s, OriginTargetType::Reply, &r3.id).await;
    assert_eq!(o3.tier, OriginTier::Troubling);
    assert_eq!(o3.troubling_since, Some(t_rej));
    assert_eq!(
        o3.troubling_reason.as_deref(),
        Some(troubling_reason::REPLY_REJECTED)
    );
}

async fn suspension_escalates_all_remaining_origins_without_demotion(s: SqlStorage) {
    let target = user(&s).await;
    let peer = user(&s).await;

    let ord_letter = approved(&s, &target.id).await;
    let peer_letter = approved(&s, &peer.id).await;
    let target_reply = reply_as(&s, &peer_letter.id, &target.id, mins(1)).await;
    let target_comment = s
        .add_comment(
            NewComment {
                comment_id: hz_core::new_id(),
                letter_id: peer_letter.id.clone(),
                author_id: target.id.clone(),
                selected_text: "hello".into(),
                content: "comment body".into(),
                max_per_user: 10,
                origin: testing::origin_input(&target.id, mins(2)),
                raw_seal: hz_storage::RawSealData::default(),
                mask_state: hz_core::MaskState::Full,
                pending_text: None,
            },
            mins(2),
        )
        .await
        .unwrap();

    // One letter was already troubling before suspension.
    let pre_troubling = approved(&s, &target.id).await;
    let t_pre = mins(3);
    s.override_letter_risk(
        OverrideLetterRisk {
            letter_id: pre_troubling.id.clone(),
            risk_level: RiskLevel::High,
            reason: None,
            actor: testing::test_actor(StaffRole::Admin),
        },
        t_pre,
    )
    .await
    .unwrap();

    let t_susp = mins(10);
    s.suspend_user(
        &target.id,
        Some("repeated abuse".into()),
        &testing::test_actor(StaffRole::Admin),
        t_susp,
    )
    .await
    .unwrap();

    for (tt, tid) in [
        (OriginTargetType::Letter, ord_letter.id.as_str()),
        (OriginTargetType::Reply, target_reply.id.as_str()),
        (OriginTargetType::Comment, target_comment.id.as_str()),
    ] {
        let o = single_origin(&s, tt, tid).await;
        assert_eq!(o.tier, OriginTier::Troubling, "{tid}");
        assert_eq!(o.troubling_since, Some(t_susp), "{tid}");
        assert_eq!(
            o.troubling_reason.as_deref(),
            Some(troubling_reason::AUTHOR_SUSPENDED),
            "{tid}"
        );
    }

    // Already troubling record kept its earlier timestamp & reason.
    let kept = single_origin(&s, OriginTargetType::Letter, &pre_troubling.id).await;
    assert_eq!(kept.troubling_since, Some(t_pre));
    assert_eq!(
        kept.troubling_reason.as_deref(),
        Some(troubling_reason::LETTER_RISK_OVERRIDDEN)
    );

    // Peer's record stays ORDINARY.
    let peer_origin = single_origin(&s, OriginTargetType::Letter, &peer_letter.id).await;
    assert_eq!(peer_origin.tier, OriginTier::Ordinary);

    // Unsuspending never demotes.
    s.unsuspend_user(
        &target.id,
        Some("reinstated".into()),
        &testing::test_actor(StaffRole::Admin),
        mins(12),
    )
    .await
    .unwrap();
    let after_unsuspend = single_origin(&s, OriginTargetType::Letter, &ord_letter.id).await;
    assert_eq!(after_unsuspend.tier, OriginTier::Troubling);
    assert_eq!(after_unsuspend.troubling_since, Some(t_susp));
}

async fn escalation_ignores_already_purged_origin_record(s: SqlStorage) {
    let author = user(&s).await;
    let responder = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let reply = reply_as(&s, &letter.id, &responder.id, t0()).await;
    moderate_reply(&s, &reply.id, ReplyStatus::Approved, mins(1), 0).await;

    // Purge ordinary origin records before reporting the reply / suspending the author.
    let purged = s.purge_origin_records(mins(5)).await.unwrap();
    assert!(purged >= 2);
    assert!(
        s.list_origin_records(OriginTargetType::Reply, &reply.id)
            .await
            .unwrap()
            .is_empty()
    );

    // Reporting reply with no remaining origin record must silently succeed.
    s.submit_feedback(
        SubmitFeedback {
            reply_id: reply.id.clone(),
            from_user_id: author.id.clone(),
            felt_understood: false,
            helpful: false,
            too_judgmental: true,
            too_much_advice: false,
            report_reason: Some("late report after purge".into()),
        },
        mins(10),
    )
    .await
    .unwrap();

    // Moderating letter / suspending author after origin purge must also silently succeed.
    s.moderate_letter(
        ModerateLetter {
            letter_id: letter.id.clone(),
            status: LetterStatus::Rejected,
            risk_level: RiskLevel::High,
            reason: None,
            actor: testing::test_actor(StaffRole::Admin),
        },
        mins(11),
        0,
    )
    .await
    .unwrap();
    s.suspend_user(
        &author.id,
        None,
        &testing::test_actor(StaffRole::Admin),
        mins(12),
    )
    .await
    .unwrap();
    assert!(
        s.list_troubling_origin_records(20)
            .await
            .unwrap()
            .is_empty()
    );
}

async fn letter_retention_info_checks_letter_replies_and_comments(s: SqlStorage) {
    let author = user(&s).await;
    let responder = user(&s).await;

    let missing = s.letter_retention_info("no-such-letter", 12).await.unwrap();
    assert!(!missing.retained_on_delete);
    assert_eq!(missing.troubling_since, None);
    assert_eq!(missing.retained_until, None);

    // Letter is ordinary, comment author gets suspended -> letter becomes retained via comment's TROUBLING origin.
    let letter = approved(&s, &author.id).await;
    assert!(
        !s.letter_retention_info(&letter.id, 12)
            .await
            .unwrap()
            .retained_on_delete
    );

    let r1 = reply_as(&s, &letter.id, &responder.id, mins(1)).await;
    moderate_reply(&s, &r1.id, ReplyStatus::Approved, mins(2), 0).await;
    let _c = s
        .add_comment(
            NewComment {
                comment_id: hz_core::new_id(),
                letter_id: letter.id.clone(),
                author_id: responder.id.clone(),
                selected_text: "part".into(),
                content: "comment".into(),
                max_per_user: 5,
                origin: testing::origin_input(&responder.id, mins(3)),
                raw_seal: hz_storage::RawSealData::default(),
                mask_state: hz_core::MaskState::Full,
                pending_text: None,
            },
            mins(3),
        )
        .await
        .unwrap();

    // Reject reply r1 at mins(8), then suspend responder earlier? Wait: reject reply first at mins(8), then suspend responder at mins(12).
    // Earliest troubling_since for this letter's graph should stay mins(8) (REPLY_REJECTED), NOT mins(12)!
    moderate_reply(&s, &r1.id, ReplyStatus::Rejected, mins(8), 0).await;
    s.suspend_user(
        &responder.id,
        Some("abusive responder".into()),
        &testing::test_actor(StaffRole::Admin),
        mins(12),
    )
    .await
    .unwrap();

    let info = s.letter_retention_info(&letter.id, 18).await.unwrap();
    assert!(info.retained_on_delete);
    assert_eq!(info.troubling_since, Some(mins(8)));
    assert_eq!(
        info.troubling_reason.as_deref(),
        Some(troubling_reason::REPLY_REJECTED)
    );
    assert!(info.retained_until.unwrap() > mins(8));
}

async fn delete_troubling_letter_seals_copy_and_leaves_no_plaintext(s: SqlStorage) {
    let author = user(&s).await;
    let responder = user(&s).await;
    let raw_secret = "UNIQUE-RAW-TROUBLING-BODY-9182";
    let d = draft(&s, &author.id, raw_secret, t0()).await;
    let processed_secret = "UNIQUE-PROCESSED-TROUBLING-BODY-9182";
    let t_confirm = mins(1);
    s.confirm_draft(
        ConfirmDraft {
            author_id: author.id.clone(),
            letter_id: d.id.clone(),
            raw_text: None,
            processed_text: processed_secret.into(),
            risk_level: RiskLevel::Normal,
            origin: testing::origin_input(&author.id, t_confirm),
            edit_sealed: None,
            mask_state: None,
            pending_text: None,
        },
        t_confirm,
    )
    .await
    .unwrap();
    s.moderate_letter(
        ModerateLetter {
            letter_id: d.id.clone(),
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

    // Add a delivered reply with a report reason, then escalate the letter itself with sub-second timestamp.
    let reply = reply_as(&s, &d.id, &responder.id, mins(3)).await;
    moderate_reply(&s, &reply.id, ReplyStatus::Approved, mins(4), 0).await;
    let report_secret = "UNIQUE-REPORT-REASON-9182";
    s.submit_feedback(
        SubmitFeedback {
            reply_id: reply.id.clone(),
            from_user_id: author.id.clone(),
            felt_understood: false,
            helpful: false,
            too_judgmental: true,
            too_much_advice: false,
            report_reason: Some(report_secret.into()),
        },
        mins(5),
    )
    .await
    .unwrap();

    let subsec_ts = mins(6) + Duration::milliseconds(750);
    s.override_letter_risk(
        OverrideLetterRisk {
            letter_id: d.id.clone(),
            risk_level: RiskLevel::High,
            reason: Some("flag letter".into()),
            actor: testing::test_actor(StaffRole::Admin),
        },
        subsec_ts,
    )
    .await
    .unwrap();

    // Notice reply's own origin became troubling earlier at mins(5) (REPLY_REPORTED), BEFORE letter's mins(6)!
    // Earliest troubling origin for the letter + reply graph is mins(5) / REPLY_REPORTED.
    let captured: Arc<Mutex<Option<SealedCopyInput>>> = Arc::new(Mutex::new(None));
    let captured_cb = Arc::clone(&captured);
    let t_delete = mins(10);
    let outcome = s
        .delete_letter_with_seal(
            &author.id,
            &d.id,
            t_delete,
            Some(Box::new(move |input| {
                *captured_cb.lock().unwrap() = Some(input.clone());
                let sha = sha256_hex(input.raw_text.as_bytes());
                Ok(Some(SealedCopyPayload {
                    sealed: format!(
                        "-----BEGIN 46HZ SEALED RECORD V4-----sealed-{}",
                        input.item_id
                    ),
                    seal_signer: Some("SIGNER-FP".into()),
                    seal_recipients: vec!["RECIP-FP-1".into()],
                    content_sha256: sha,
                    raw_sealed: input.raw_sealed,
                }))
            })),
        )
        .await
        .unwrap();

    let item_id = match outcome {
        DeleteLetterOutcome::TroublingSealed { item_id } => item_id,
        other => panic!("expected TroublingSealed, got {other:?}"),
    };
    let input = captured.lock().unwrap().take().expect("callback invoked");
    assert_eq!(input.item_id, item_id);
    assert_eq!(input.target_type, SealedCopyTargetType::Letter);
    assert_eq!(input.letter_id, d.id);
    assert_eq!(input.user_id, author.id);
    assert_eq!(input.troubling_since, mins(5));
    assert_eq!(input.troubling_reason, troubling_reason::REPLY_REPORTED);
    assert_eq!(input.raw_text, raw_secret);
    assert_eq!(input.processed_text.as_deref(), Some(processed_secret));
    assert_eq!(input.report_reasons.len(), 1);
    assert_eq!(input.report_reasons[0].reply_id, reply.id);
    assert_eq!(input.report_reasons[0].reason, report_secret);

    assert!(s.get_letter(&d.id).await.unwrap().is_none());
    let stored = s.list_sealed_items_for_letter(&d.id).await.unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].id, item_id);
    assert_eq!(stored[0].troubling_since, mins(5));
    assert_eq!(stored[0].troubling_since.timestamp_subsec_millis(), 0);
    assert_eq!(stored[0].content_sha256, sha256_hex(raw_secret.as_bytes()));
    assert!(
        stored[0]
            .sealed
            .starts_with("-----BEGIN 46HZ SEALED RECORD V4-----")
    );

    // No plaintext letter body, processed body, or report reason survives anywhere in DB text columns.
    for (table, column) in testing::text_columns(&s).await.unwrap() {
        for value in testing::text_values(&s, &table, &column).await.unwrap() {
            for needle in [raw_secret, processed_secret, report_secret] {
                assert!(
                    !value.contains(needle),
                    "plaintext leaked into {table}.{column}: {needle}"
                );
            }
        }
    }
}

async fn delete_letter_triggered_by_troubling_reply_or_comment(s: SqlStorage) {
    // Sub-second timestamp on the letter itself should truncate to whole seconds in sealed_items.
    let author = user(&s).await;
    let d = draft(&s, &author.id, "subsec-troubling-raw", t0()).await;
    let subsec = mins(7) + Duration::milliseconds(625);
    s.confirm_draft(
        ConfirmDraft {
            author_id: author.id.clone(),
            letter_id: d.id.clone(),
            raw_text: None,
            processed_text: "subsec-troubling-proc".into(),
            risk_level: RiskLevel::High,
            origin: testing::origin_input(&author.id, subsec),
            edit_sealed: None,
            mask_state: None,
            pending_text: None,
        },
        subsec,
    )
    .await
    .unwrap();

    let outcome = s
        .delete_letter_with_seal(
            &author.id,
            &d.id,
            mins(8),
            Some(Box::new(|input| {
                assert_eq!(input.troubling_since, mins(7));
                assert_eq!(input.troubling_since.timestamp_subsec_millis(), 0);
                Ok(Some(SealedCopyPayload {
                    sealed: "sealed-subsec".into(),
                    seal_signer: None,
                    seal_recipients: vec![],
                    content_sha256: sha256_hex(input.raw_text.as_bytes()),
                    raw_sealed: input.raw_sealed,
                }))
            })),
        )
        .await
        .unwrap();
    assert!(matches!(
        outcome,
        DeleteLetterOutcome::TroublingSealed { .. }
    ));
    let items = s.list_sealed_items_for_letter(&d.id).await.unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].troubling_since, mins(7));

    // Ordinary letter with an ordinary comment whose author was suspended -> letter delete triggers sealed copy.
    let author2 = user(&s).await;
    let commenter = user(&s).await;
    let letter2 = approved(&s, &author2.id).await;
    let _r = reply_as(&s, &letter2.id, &commenter.id, mins(1)).await;
    s.add_comment(
        NewComment {
            comment_id: hz_core::new_id(),
            letter_id: letter2.id.clone(),
            author_id: commenter.id.clone(),
            selected_text: "sel".into(),
            content: "comment".into(),
            max_per_user: 5,
            origin: testing::origin_input(&commenter.id, mins(2)),
            raw_seal: hz_storage::RawSealData::default(),
            mask_state: hz_core::MaskState::Full,
            pending_text: None,
        },
        mins(2),
    )
    .await
    .unwrap();
    s.suspend_user(
        &commenter.id,
        None,
        &testing::test_actor(StaffRole::Admin),
        mins(3),
    )
    .await
    .unwrap();

    let outcome2 = s
        .delete_letter_with_seal(
            &author2.id,
            &letter2.id,
            mins(4),
            Some(Box::new(|input| {
                assert_eq!(input.troubling_since, mins(3));
                assert_eq!(input.troubling_reason, troubling_reason::AUTHOR_SUSPENDED);
                Ok(Some(SealedCopyPayload {
                    sealed: "sealed-via-comment".into(),
                    seal_signer: None,
                    seal_recipients: vec![],
                    content_sha256: sha256_hex(input.raw_text.as_bytes()),
                    raw_sealed: input.raw_sealed,
                }))
            })),
        )
        .await
        .unwrap();
    assert!(matches!(
        outcome2,
        DeleteLetterOutcome::TroublingSealed { .. }
    ));
    assert_eq!(
        s.list_sealed_items_for_letter(&letter2.id)
            .await
            .unwrap()
            .len(),
        1
    );
}

async fn delete_ordinary_letter_does_not_seal_and_fail_open_never_blocks(s: SqlStorage) {
    let author = user(&s).await;

    // 1. Ordinary (including SENSITIVE) letter delete NEVER calls seal_copy and writes 0 sealed_items.
    let sensitive =
        testing::create_submitted_letter(&s, &author.id, RiskLevel::Sensitive, t0()).await;
    let called = Arc::new(Mutex::new(false));
    let called_cb = Arc::clone(&called);
    let outcome = s
        .delete_letter_with_seal(
            &author.id,
            &sensitive.id,
            mins(2),
            Some(Box::new(move |_| {
                *called_cb.lock().unwrap() = true;
                panic!("seal_copy must never run on an ordinary/sensitive letter")
            })),
        )
        .await
        .unwrap();
    assert_eq!(outcome, DeleteLetterOutcome::Ordinary);
    assert!(!*called.lock().unwrap());
    assert!(s.get_letter(&sensitive.id).await.unwrap().is_none());
    assert_eq!(count(&s, "SELECT COUNT(*) AS n FROM sealed_items").await, 0);

    // 2. Troubling letter when seal_copy is None -> TroublingNotSealed, letter deleted, 0 rows stored.
    let t1 = testing::create_submitted_letter(&s, &author.id, RiskLevel::High, t0()).await;
    let out_none = s
        .delete_letter_with_seal(&author.id, &t1.id, mins(3), None)
        .await
        .unwrap();
    assert_eq!(out_none, DeleteLetterOutcome::TroublingNotSealed);
    assert!(s.get_letter(&t1.id).await.unwrap().is_none());

    // 3. Troubling letter when seal_copy returns Ok(None) (no recipient keys) -> fail-open delete.
    let t2 = testing::create_submitted_letter(&s, &author.id, RiskLevel::High, t0()).await;
    let out_no_key = s
        .delete_letter_with_seal(&author.id, &t2.id, mins(4), Some(Box::new(|_| Ok(None))))
        .await
        .unwrap();
    assert_eq!(out_no_key, DeleteLetterOutcome::TroublingNotSealed);
    assert!(s.get_letter(&t2.id).await.unwrap().is_none());

    // 4. Troubling letter when seal_copy returns Err(...) -> fail-open delete, zero plaintext rows.
    let t3_body = "FAIL-OPEN-PLAINTEXT-BODY-7744";
    let d3 = draft(&s, &author.id, t3_body, t0()).await;
    s.confirm_draft(
        ConfirmDraft {
            author_id: author.id.clone(),
            letter_id: d3.id.clone(),
            raw_text: None,
            processed_text: "FAIL-OPEN-PROCESSED-7744".into(),
            risk_level: RiskLevel::Blocked,
            origin: testing::origin_input(&author.id, t0()),
            edit_sealed: None,
            mask_state: None,
            pending_text: None,
        },
        t0(),
    )
    .await
    .unwrap();
    let out_err = s
        .delete_letter_with_seal(
            &author.id,
            &d3.id,
            mins(5),
            Some(Box::new(|_| Err("gpg failed".into()))),
        )
        .await
        .unwrap();
    assert_eq!(out_err, DeleteLetterOutcome::TroublingNotSealed);
    assert!(s.get_letter(&d3.id).await.unwrap().is_none());
    assert_eq!(count(&s, "SELECT COUNT(*) AS n FROM sealed_items").await, 0);

    for (table, column) in testing::text_columns(&s).await.unwrap() {
        for value in testing::text_values(&s, &table, &column).await.unwrap() {
            assert!(
                !value.contains(t3_body),
                "fail-open leaked plaintext into {table}.{column}"
            );
        }
    }
}

async fn tiered_purges_respect_tier_and_strict_boundaries(s: SqlStorage) {
    let author = user(&s).await;

    // Ordinary record collected at mins(2).
    let ord = testing::create_submitted_letter(&s, &author.id, RiskLevel::Normal, mins(2)).await;
    // Troubling record collected at mins(1), escalated at mins(10).
    let tr = testing::create_submitted_letter(&s, &author.id, RiskLevel::Normal, mins(1)).await;
    s.override_letter_risk(
        OverrideLetterRisk {
            letter_id: tr.id.clone(),
            risk_level: RiskLevel::High,
            reason: None,
            actor: testing::test_actor(StaffRole::Admin),
        },
        mins(10),
    )
    .await
    .unwrap();

    // Sealed copy deleted from troubling letter escalated at mins(5) (and another at mins(20)).
    let d_old = testing::create_submitted_letter(&s, &author.id, RiskLevel::High, mins(5)).await;
    let d_new = testing::create_submitted_letter(&s, &author.id, RiskLevel::High, mins(20)).await;
    for lid in [&d_old.id, &d_new.id] {
        s.delete_letter_with_seal(
            &author.id,
            lid,
            mins(25),
            Some(Box::new(|input| {
                Ok(Some(SealedCopyPayload {
                    sealed: format!("sealed-{}", input.item_id),
                    seal_signer: None,
                    seal_recipients: vec![],
                    content_sha256: sha256_hex(input.raw_text.as_bytes()),
                    raw_sealed: input.raw_sealed,
                }))
            })),
        )
        .await
        .unwrap();
    }

    // Ordinary purge with cutoff mins(15) deletes ord, but NEVER touches troubling records (tr or deleted origins).
    let ord_deleted = s.purge_origin_records(mins(15)).await.unwrap();
    assert_eq!(ord_deleted, 1);
    assert!(
        s.list_origin_records(OriginTargetType::Letter, &ord.id)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        s.list_origin_records(OriginTargetType::Letter, &tr.id)
            .await
            .unwrap()
            .len(),
        1
    );

    // list_troubling_origin_records returns troubling origins newest troubling first (d_new @20, tr @10, d_old @5).
    let troubling = s.list_troubling_origin_records(10).await.unwrap();
    let troubling_ids: Vec<&str> = troubling.iter().map(|r| r.target_id.as_str()).collect();
    assert_eq!(
        troubling_ids,
        vec![d_new.id.as_str(), tr.id.as_str(), d_old.id.as_str()]
    );

    // Strict `<` boundary on troubling origin purge: mins(5) is NOT deleted when cutoff == mins(5), IS deleted at secs(... + 1) / mins(6).
    assert_eq!(s.purge_troubling_origin_records(mins(5)).await.unwrap(), 0);
    assert_eq!(s.purge_troubling_origin_records(mins(11)).await.unwrap(), 2);
    let left_origins = s.list_troubling_origin_records(10).await.unwrap();
    assert_eq!(left_origins.len(), 1);
    assert_eq!(left_origins[0].target_id, d_new.id);

    // Strict `<` boundary on sealed_items purge: cutoff == mins(5) deletes 0, cutoff == mins(6) deletes d_old's copy only.
    assert_eq!(s.purge_sealed_items(mins(5)).await.unwrap(), 0);
    assert_eq!(s.purge_sealed_items(mins(6)).await.unwrap(), 1);
    let remaining_items = s.list_sealed_items(10).await.unwrap();
    assert_eq!(remaining_items.len(), 1);
    assert_eq!(remaining_items[0].letter_id, d_new.id);
}
