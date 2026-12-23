//! Every `moderation_events` row the engine writes, with the exact
//! action / reason / previous / new / actor / target strings (spec §18 plus
//! the orchestrator fixes: USER target for code rotation, SYSTEM_SETTINGS for
//! settings, real resource states, UNSUSPENDED).

#[macro_use]
mod common;

use common::*;
use hz_core::moderation::{reason, status_risk_label};
use hz_core::{
    ActorRole, LetterStatus, ModerationTargetType as T, ReplyStatus, ReplyType, RiskLevel,
    StaffRole,
};
use hz_storage::testing;
use hz_storage::{
    ModerateLetter, ModerationLogQuery, OverrideLetterRisk, SettingsAudit, SqlStorage,
    StorageEngine, SubmitFeedback, SupportResourceInput,
};

dual!(
    letter_events,
    reply_and_feedback_events,
    user_events,
    resource_and_settings_events,
    log_filters_and_order
);

async fn letter_events(s: SqlStorage) {
    let author = user(&s).await;

    let normal = testing::create_submitted_letter(&s, &author.id, RiskLevel::Normal, t0()).await;
    let ev = last_event(&s, T::Letter, &normal.id).await;
    assert_event(
        &ev,
        "SUBMITTED",
        Some(reason::LETTER_SUBMITTED),
        Some("DRAFT"),
        Some("PENDING"),
        ActorRole::System,
    );
    assert_eq!(
        ev.reason.as_deref(),
        Some("Writer confirmed the AI-processed letter.")
    );
    assert_eq!(
        (ev.target_type, ev.target_id.as_str()),
        (T::Letter, normal.id.as_str())
    );

    let high = testing::create_submitted_letter(&s, &author.id, RiskLevel::High, t0()).await;
    assert_event(
        &last_event(&s, T::Letter, &high.id).await,
        "SAFETY_ROUTED",
        Some("Risk routing kept the letter out of peer matching."),
        Some("DRAFT"),
        Some("ROUTED_TO_SUPPORT"),
        ActorRole::System,
    );
    // Only a person rejects a letter: BLOCKED is held like HIGH.
    let blocked = testing::create_submitted_letter(&s, &author.id, RiskLevel::Blocked, t0()).await;
    assert_event(
        &last_event(&s, T::Letter, &blocked.id).await,
        "SAFETY_ROUTED",
        Some(reason::LETTER_SAFETY_ROUTED),
        Some("DRAFT"),
        Some("ROUTED_TO_SUPPORT"),
        ActorRole::System,
    );

    let moderate = |status, risk, actor, reason: Option<&str>| ModerateLetter {
        letter_id: normal.id.clone(),
        status,
        risk_level: risk,
        reason: reason.map(str::to_owned),
        actor: testing::test_actor(actor),
    };
    s.moderate_letter(
        moderate(
            LetterStatus::Approved,
            RiskLevel::Normal,
            StaffRole::Admin,
            Some(" 승인 "),
        ),
        mins(1),
        0,
    )
    .await
    .unwrap();
    assert_event(
        &last_event(&s, T::Letter, &normal.id).await,
        "ADMIN_MODERATED",
        Some("승인"),
        Some("PENDING/NORMAL"),
        Some("APPROVED/NORMAL"),
        ActorRole::Admin,
    );
    s.moderate_letter(
        moderate(
            LetterStatus::Approved,
            RiskLevel::Sensitive,
            StaffRole::Moderator,
            None,
        ),
        mins(2),
        0,
    )
    .await
    .unwrap();
    assert_event(
        &last_event(&s, T::Letter, &normal.id).await,
        "MODERATOR_MODERATED",
        None,
        Some(&status_risk_label(
            LetterStatus::Approved,
            RiskLevel::Normal,
        )),
        Some("APPROVED/SENSITIVE"),
        ActorRole::Moderator,
    );
    let invalid = s
        .moderate_letter(
            moderate(
                LetterStatus::Pending,
                RiskLevel::Normal,
                StaffRole::Admin,
                None,
            ),
            mins(3),
            0,
        )
        .await;
    match invalid {
        Err(hz_storage::StorageError::InvalidTransition { from, to }) => {
            assert_eq!((from.as_str(), to.as_str()), ("APPROVED", "PENDING"))
        }
        other => panic!("expected InvalidTransition, got {other:?}"),
    }
    assert_eq!(
        events_for(&s, T::Letter, &normal.id).await.len(),
        3,
        "a refused transition writes nothing"
    );

    let override_risk = |actor, reason: Option<&str>| OverrideLetterRisk {
        letter_id: high.id.clone(),
        risk_level: RiskLevel::Sensitive,
        reason: reason.map(str::to_owned),
        actor: testing::test_actor(actor),
    };
    s.override_letter_risk(override_risk(StaffRole::Admin, None), mins(4))
        .await
        .unwrap();
    assert_event(
        &last_event(&s, T::Letter, &high.id).await,
        "RISK_OVERRIDDEN",
        Some("Risk override"),
        Some("HIGH"),
        Some("SENSITIVE"),
        ActorRole::Admin,
    );
    s.override_letter_risk(
        override_risk(StaffRole::Moderator, Some("double-checked")),
        mins(5),
    )
    .await
    .unwrap();
    assert_event(
        &last_event(&s, T::Letter, &high.id).await,
        "MODERATOR_RISK_OVERRIDDEN",
        Some("double-checked"),
        Some("SENSITIVE"),
        Some("SENSITIVE"),
        ActorRole::Moderator,
    );

    // `normal` is APPROVED/SENSITIVE now: masked, so expansion is refused
    // and writes nothing.
    let before = events_for(&s, T::Letter, &normal.id).await.len();
    let masked = s
        .expand_resonance(&author.id, &normal.id, 15, mins(6))
        .await;
    assert!(
        matches!(masked, Err(hz_storage::StorageError::LetterMasked)),
        "{masked:?}"
    );
    assert_eq!(events_for(&s, T::Letter, &normal.id).await.len(), before);

    let open = testing::create_approved_letter(&s, &author.id, t0()).await;
    s.expand_resonance(&author.id, &open.id, 15, mins(6))
        .await
        .unwrap();
    assert_event(
        &last_event(&s, T::Letter, &open.id).await,
        "RESONANCE_EXPANDED",
        Some("Author explicitly consented to expand resonance capacity to 15 replies."),
        Some("APPROVED"),
        Some("APPROVED"),
        ActorRole::System,
    );
    let before = events_for(&s, T::Letter, &open.id).await.len();
    s.expand_resonance(&author.id, &open.id, 15, mins(7))
        .await
        .unwrap();
    assert_eq!(
        events_for(&s, T::Letter, &open.id).await.len(),
        before,
        "no-op expansion is not audited"
    );

    s.update_desired_reply_type(&author.id, &normal.id, ReplyType::Advice, mins(8))
        .await
        .unwrap();
    assert_event(
        &last_event(&s, T::Letter, &normal.id).await,
        "DESIRED_REPLY_TYPE_UPDATED",
        Some("Author updated desired reply type from JUST_BEING_HEARD to ADVICE."),
        Some("APPROVED"),
        Some("APPROVED"),
        ActorRole::System,
    );

    s.delete_letter(&author.id, &normal.id, mins(9))
        .await
        .unwrap();
    assert_event(
        &last_event(&s, T::Letter, &normal.id).await,
        "DELETED_BY_AUTHOR",
        Some("Author chose to permanently delete their letter."),
        Some("APPROVED"),
        Some("DELETED"),
        ActorRole::System,
    );
}

async fn reply_and_feedback_events(s: SqlStorage) {
    let author = user(&s).await;
    let responder = user(&s).await;
    let letter = approved(&s, &author.id).await;
    let reply = reply_as(&s, &letter.id, &responder.id, t0()).await;
    let ev = last_event(&s, T::Reply, &reply.id).await;
    assert_event(
        &ev,
        "SUBMITTED",
        Some("Responder confirmed AI-coached reply."),
        None,
        Some("PENDING"),
        ActorRole::System,
    );

    moderate_reply(&s, &reply.id, ReplyStatus::Approved, mins(1), 0).await;
    assert_event(
        &last_event(&s, T::Reply, &reply.id).await,
        "ADMIN_MODERATED",
        None,
        Some("PENDING"),
        Some("APPROVED"),
        ActorRole::Admin,
    );

    s.submit_feedback(
        SubmitFeedback {
            reply_id: reply.id.clone(),
            from_user_id: author.id.clone(),
            felt_understood: false,
            helpful: false,
            too_judgmental: false,
            too_much_advice: true,
            report_reason: Some("unsolicited advice".into()),
        },
        mins(2),
    )
    .await
    .unwrap();
    assert_event(
        &last_event(&s, T::Reply, &reply.id).await,
        "REPORTED",
        Some("unsolicited advice"),
        Some("APPROVED"),
        Some("APPROVED"),
        ActorRole::System,
    );

    let moderator = s
        .moderate_reply(
            hz_storage::ModerateReply {
                reply_id: reply.id.clone(),
                status: ReplyStatus::Rejected,
                risk_level: None,
                reason: Some("reported".into()),
                actor: hz_storage::testing::test_actor(StaffRole::Moderator),
            },
            mins(3),
            0,
        )
        .await
        .unwrap();
    assert_eq!(moderator.status, ReplyStatus::Rejected);
    assert_event(
        &last_event(&s, T::Reply, &reply.id).await,
        "MODERATOR_MODERATED",
        Some("reported"),
        Some("APPROVED"),
        Some("REJECTED"),
        ActorRole::Moderator,
    );
    assert_eq!(events_for(&s, T::Reply, &reply.id).await.len(), 4);

    // Feedback without a report and claims/releases are never audited.
    let quiet = user(&s).await;
    let other_letter = approved(&s, &author.id).await;
    s.claim_letter_for_reply(&other_letter.id, &quiet.id, mins(4), LEASE)
        .await
        .unwrap();
    s.release_letter_claim(&other_letter.id, &quiet.id)
        .await
        .unwrap();
    assert_eq!(
        events_for(&s, T::Letter, &other_letter.id).await.len(),
        2,
        "SUBMITTED + ADMIN_MODERATED only"
    );
}

async fn user_events(s: SqlStorage) {
    let member = user(&s).await;
    s.rotate_migration_code(&member.id, "new-code-hash", mins(1))
        .await
        .unwrap();
    let ev = last_event(&s, T::User, &member.id).await;
    assert_event(
        &ev,
        "MIGRATION_CODE_REGENERATED",
        Some(
            "User regenerated migration code to prevent credential leakage or unauthorized account transfer.",
        ),
        Some("ROTATED"),
        Some("ACTIVE"),
        ActorRole::System,
    );
    assert_eq!(
        ev.target_type,
        T::User,
        "rotation is audited against the USER, not a letter"
    );
    assert!(events_for(&s, T::Letter, &member.id).await.is_empty());

    s.suspend_user(
        &member.id,
        None,
        &hz_storage::testing::test_actor(StaffRole::Admin),
        mins(2),
    )
    .await
    .unwrap();
    assert_event(
        &last_event(&s, T::User, &member.id).await,
        "SUSPENDED",
        Some("Admin suspension"),
        Some("ACTIVE"),
        Some("SUSPENDED"),
        ActorRole::Admin,
    );
    s.suspend_user(
        &member.id,
        Some("Suspended from admin user list".into()),
        &hz_storage::testing::test_actor(StaffRole::Admin),
        mins(3),
    )
    .await
    .unwrap();
    assert_event(
        &last_event(&s, T::User, &member.id).await,
        "SUSPENDED",
        Some("Suspended from admin user list"),
        Some("SUSPENDED"),
        Some("SUSPENDED"),
        ActorRole::Admin,
    );
    s.unsuspend_user(
        &member.id,
        Some("appeal accepted".into()),
        &hz_storage::testing::test_actor(StaffRole::Admin),
        mins(4),
    )
    .await
    .unwrap();
    assert_event(
        &last_event(&s, T::User, &member.id).await,
        "UNSUSPENDED",
        Some("appeal accepted"),
        Some("SUSPENDED"),
        Some("ACTIVE"),
        ActorRole::Admin,
    );

    let missing = s
        .suspend_user(
            "no-such-user",
            None,
            &hz_storage::testing::test_actor(StaffRole::Admin),
            mins(5),
        )
        .await;
    assert!(
        matches!(missing, Err(hz_storage::StorageError::NotFound)),
        "{missing:?}"
    );
    assert!(
        events_for(&s, T::User, "no-such-user").await.is_empty(),
        "unknown users are not audited"
    );
}

async fn resource_and_settings_events(s: SqlStorage) {
    let input = |id: Option<String>, active: bool| SupportResourceInput {
        id,
        title: "测试热线".into(),
        description: "24小时心理援助".into(),
        region: "CN".into(),
        language: "zh".into(),
        url: None,
        phone: Some("12355".into()),
        active,
    };
    let created = s
        .save_support_resource(
            input(None, true),
            &hz_storage::testing::test_actor(StaffRole::Admin),
            t0(),
        )
        .await
        .unwrap();
    assert_event(
        &last_event(&s, T::SupportResource, &created.id).await,
        "RESOURCE_SAVED",
        None,
        None,
        Some("ACTIVE"),
        ActorRole::Admin,
    );
    s.save_support_resource(
        input(Some(created.id.clone()), false),
        &hz_storage::testing::test_actor(StaffRole::Admin),
        mins(1),
    )
    .await
    .unwrap();
    assert_event(
        &last_event(&s, T::SupportResource, &created.id).await,
        "RESOURCE_SAVED",
        None,
        Some("ACTIVE"),
        Some("INACTIVE"),
        ActorRole::Admin,
    );
    assert!(
        s.delete_support_resource(
            &created.id,
            &hz_storage::testing::test_actor(StaffRole::Admin),
            mins(2)
        )
        .await
        .unwrap()
    );
    assert_event(
        &last_event(&s, T::SupportResource, &created.id).await,
        "RESOURCE_DELETED",
        None,
        Some("INACTIVE"),
        Some("DELETED"),
        ActorRole::Admin,
    );
    assert!(
        !s.delete_support_resource(
            &created.id,
            &hz_storage::testing::test_actor(StaffRole::Admin),
            mins(3)
        )
        .await
        .unwrap()
    );
    assert_eq!(
        events_for(&s, T::SupportResource, &created.id).await.len(),
        3,
        "deleting nothing is not audited"
    );

    let settings = hz_core::EditableSystemSettings::factory();
    let audit = SettingsAudit {
        action: hz_core::moderation::action::SYSTEM_SETTINGS_UPDATED.into(),
        reason: reason::settings_updated(
            settings.default_max_replies,
            settings.expanded_max_replies,
            settings.lease_duration_minutes,
            &settings.ai_default_provider,
            &settings.ai_model,
            settings.enable_china_support_info,
            settings.origin_retention_months,
            settings.troubling_retention_months,
            None,
        ),
        previous_status: "LIVE".into(),
        new_status: "PERSISTED".into(),
        actor: hz_storage::testing::test_actor(StaffRole::Admin),
    };
    let json = serde_json::to_value(&settings).unwrap();
    s.save_settings_json(&json, audit.clone(), mins(4))
        .await
        .unwrap();
    let ev = last_event(&s, T::SystemSettings, "singleton").await;
    assert_event(
        &ev,
        "SYSTEM_SETTINGS_UPDATED",
        Some(&audit.reason),
        Some("LIVE"),
        Some("PERSISTED"),
        ActorRole::Admin,
    );
    assert!(
        ev.reason
            .as_deref()
            .unwrap()
            .starts_with("Updated system settings (Replies: 7->15, Lease: 15m")
    );
    assert!(
        events_for(&s, T::SupportResource, "settings.ts")
            .await
            .is_empty()
    );
}

async fn log_filters_and_order(s: SqlStorage) {
    let author = user(&s).await;
    let first = testing::create_submitted_letter(&s, &author.id, RiskLevel::Normal, t0()).await;
    let second = testing::create_submitted_letter(&s, &author.id, RiskLevel::High, mins(1)).await;
    s.rotate_migration_code(&author.id, "rotated-hash", mins(2))
        .await
        .unwrap();

    let all = s
        .list_moderation_events(ModerationLogQuery::default())
        .await
        .unwrap();
    assert_eq!(all.len(), 3);
    assert_eq!(all[0].target_type, T::User, "newest first");
    assert_eq!(all[2].target_id, first.id);
    let letters_only = s
        .list_moderation_events(ModerationLogQuery {
            target_type: Some(T::Letter),
            target_id: None,
            limit: 0,
        })
        .await
        .unwrap();
    assert_eq!(letters_only.len(), 2);
    let limited = s
        .list_moderation_events(ModerationLogQuery {
            target_type: Some(T::Letter),
            target_id: None,
            limit: 1,
        })
        .await
        .unwrap();
    assert_eq!(limited.len(), 1);
    assert_eq!(limited[0].target_id, second.id);

    // Same-millisecond events keep insertion order.
    let same = approved(&s, &author.id).await;
    let trail = events_for(&s, T::Letter, &same.id).await;
    assert_eq!(
        trail.iter().map(|e| e.action.as_str()).collect::<Vec<_>>(),
        vec!["SUBMITTED", "ADMIN_MODERATED"]
    );
}
