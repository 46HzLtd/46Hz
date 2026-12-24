//! Dual-engine tests for `content_translations` (schema 21): upsert, batch lookup,
//! cascade deletion with draft cancellation and letter deletion, and v20 -> v21 upgrade.

#[macro_use]
mod common;

use common::{mins, moderate_reply, reply_as, t0};
use hz_core::crypto::sha256_hex;
use hz_core::{ReplyStatus, RiskLevel, TranslationTargetType};
use hz_storage::{NewContentTranslation, SqlStorage, StorageEngine, StorageError, testing};

async fn translation_crud_and_cascade(s: SqlStorage) {
    let author = testing::create_user(&s, t0()).await;
    let responder = testing::create_user(&s, mins(1)).await;

    // 1. Draft translation is removed when the draft is cancelled.
    let draft = s
        .create_draft(testing::draft_input(&author.id, RiskLevel::Normal), mins(2))
        .await
        .unwrap();
    let draft_hash = sha256_hex(&draft.processed_text);
    let stored = s
        .upsert_translation(
            NewContentTranslation {
                target_type: TranslationTargetType::Letter,
                target_id: draft.id.clone(),
                target_locale: "ko_KR".into(),
                source_locale: Some("en_US".into()),
                source_hash: draft_hash.clone(),
                translated_text: "초안 번역문이에요.".into(),
                model: "test-translator".into(),
            },
            mins(3),
        )
        .await
        .unwrap();
    assert_eq!(stored.target_type, TranslationTargetType::Letter);
    assert_eq!(stored.target_id, draft.id);
    assert_eq!(stored.target_locale, "ko_KR");
    assert_eq!(stored.source_locale.as_deref(), Some("en_US"));
    assert_eq!(stored.source_hash, draft_hash);
    assert_eq!(stored.translated_text, "초안 번역문이에요.");
    assert!(!format!("{stored:?}").contains("초안 번역문이에요."));

    // Upsert updates existing row in place (keeps id, replaces text/hash).
    let updated = s
        .upsert_translation(
            NewContentTranslation {
                target_type: TranslationTargetType::Letter,
                target_id: draft.id.clone(),
                target_locale: "ko_KR".into(),
                source_locale: Some("en_US".into()),
                source_hash: sha256_hex("edited text"),
                translated_text: "수정된 초안 번역문이에요.".into(),
                model: "test-translator-v2".into(),
            },
            mins(4),
        )
        .await
        .unwrap();
    assert_eq!(updated.id, stored.id);
    assert_eq!(updated.translated_text, "수정된 초안 번역문이에요.");
    assert_eq!(updated.model, "test-translator-v2");

    // Unsupported target locale is rejected.
    let err = s
        .upsert_translation(
            NewContentTranslation {
                target_type: TranslationTargetType::Letter,
                target_id: draft.id.clone(),
                target_locale: "fr_FR".into(),
                source_locale: None,
                source_hash: draft_hash.clone(),
                translated_text: "Bonjour".into(),
                model: "test-translator".into(),
            },
            mins(4),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, StorageError::Validation { .. }));

    // Wrong author cannot cancel the draft or delete its translation.
    assert!(!s.cancel_draft(&responder.id, &draft.id).await.unwrap());
    assert!(
        s.get_translation(TranslationTargetType::Letter, &draft.id, "ko_KR")
            .await
            .unwrap()
            .is_some()
    );

    // Author cancels draft -> translation is deleted atomically.
    assert!(s.cancel_draft(&author.id, &draft.id).await.unwrap());
    assert!(
        s.get_translation(TranslationTargetType::Letter, &draft.id, "ko_KR")
            .await
            .unwrap()
            .is_none()
    );

    // 2. Confirmed letter + reply translations: batch lookup & deletion cascade.
    let letter = testing::create_approved_letter(&s, &author.id, mins(5)).await;
    let reply = reply_as(&s, &letter.id, &responder.id, mins(6)).await;

    s.upsert_translation(
        NewContentTranslation {
            target_type: TranslationTargetType::Letter,
            target_id: letter.id.clone(),
            target_locale: "ko_KR".into(),
            source_locale: Some("en_US".into()),
            source_hash: sha256_hex(&letter.processed_text),
            translated_text: "편지 한국어 번역".into(),
            model: "m1".into(),
        },
        mins(8),
    )
    .await
    .unwrap();
    s.upsert_translation(
        NewContentTranslation {
            target_type: TranslationTargetType::Letter,
            target_id: letter.id.clone(),
            target_locale: "zh_CN".into(),
            source_locale: Some("en_US".into()),
            source_hash: sha256_hex(&letter.processed_text),
            translated_text: "信件中文翻译".into(),
            model: "m1".into(),
        },
        mins(8),
    )
    .await
    .unwrap();
    s.upsert_translation(
        NewContentTranslation {
            target_type: TranslationTargetType::Reply,
            target_id: reply.id.clone(),
            target_locale: "en_US".into(),
            source_locale: Some("ko_KR".into()),
            source_hash: sha256_hex(&reply.coached_text),
            translated_text: "Translated reply body".into(),
            model: "m1".into(),
        },
        mins(9),
    )
    .await
    .unwrap();

    let all_letter_tr = s
        .list_translations(
            TranslationTargetType::Letter,
            std::slice::from_ref(&letter.id),
            None,
        )
        .await
        .unwrap();
    assert_eq!(all_letter_tr.len(), 2);

    let ko_only = s
        .list_translations(
            TranslationTargetType::Letter,
            std::slice::from_ref(&letter.id),
            Some("ko_KR"),
        )
        .await
        .unwrap();
    assert_eq!(ko_only.len(), 1);
    assert_eq!(ko_only[0].translated_text, "편지 한국어 번역");

    let empty = s
        .list_translations(TranslationTargetType::Letter, &[], Some("ko_KR"))
        .await
        .unwrap();
    assert!(empty.is_empty());

    // Deleting the letter removes BOTH letter and reply translations in the same transaction.
    s.delete_letter(&author.id, &letter.id, mins(10))
        .await
        .unwrap();
    assert!(
        s.list_translations(
            TranslationTargetType::Letter,
            std::slice::from_ref(&letter.id),
            None
        )
        .await
        .unwrap()
        .is_empty()
    );
    assert!(
        s.get_translation(TranslationTargetType::Reply, &reply.id, "en_US")
            .await
            .unwrap()
            .is_none()
    );

    // The AI answered after the letter was deleted: nothing is stored, for
    // the letter or for the reply that went with it.
    for (target_type, id) in [
        (TranslationTargetType::Letter, &letter.id),
        (TranslationTargetType::Reply, &reply.id),
    ] {
        let late = s
            .upsert_translation(
                NewContentTranslation {
                    target_type,
                    target_id: id.clone(),
                    target_locale: "en_US".into(),
                    source_locale: Some("ko_KR".into()),
                    source_hash: sha256_hex("late"),
                    translated_text: "Too late".into(),
                    model: "m1".into(),
                },
                mins(11),
            )
            .await;
        assert!(matches!(late, Err(StorageError::NotFound)), "{late:?}");
        assert!(
            s.get_translation(target_type, id, "en_US")
                .await
                .unwrap()
                .is_none()
        );
    }
}

dual!(translation_crud_and_cascade);

async fn upgrade_to_v21_adds_content_translations(s: SqlStorage) {
    assert_eq!(s.schema_version().await.unwrap(), 20);
    let version = s.run_migrations().await.unwrap();
    assert_eq!(version, 22);
    let report = s.verify_data_contract().await.unwrap();
    assert!(report.ok, "{:?}", report.errors);

    let author = testing::create_user(&s, t0()).await;
    let letter = testing::create_approved_letter(&s, &author.id, t0()).await;
    let row = s
        .upsert_translation(
            NewContentTranslation {
                target_type: TranslationTargetType::Letter,
                target_id: letter.id,
                target_locale: "ko_KR".into(),
                source_locale: Some("en_US".into()),
                source_hash: sha256_hex("hello"),
                translated_text: "안녕하세요".into(),
                model: "m1".into(),
            },
            t0(),
        )
        .await
        .unwrap();
    assert_eq!(row.translated_text, "안녕하세요");
}

mod upgrade_to_v21_adds_content_translations {
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn embedded() {
        let (storage, _dir) = hz_storage::testing::temp_storage_at(20).await;
        super::upgrade_to_v21_adds_content_translations(storage.clone()).await;
        storage.close().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn postgres() {
        match hz_storage::testing::postgres_storage_at(20).await {
            Some(storage) => {
                super::upgrade_to_v21_adds_content_translations(storage.clone()).await;
                storage.close().await;
            }
            None => eprintln!(
                "skipped upgrade_to_v21_adds_content_translations::postgres: HZ_TEST_DATABASE_URL is not set"
            ),
        }
    }
}

async fn upgrade_to_v22_adds_anonymous_satisfaction(s: SqlStorage) {
    assert_eq!(s.schema_version().await.unwrap(), 21);
    let version = s.run_migrations().await.unwrap();
    assert_eq!(version, 22);
    let report = s.verify_data_contract().await.unwrap();
    assert!(report.ok, "{:?}", report.errors);

    let author = testing::create_user(&s, t0()).await;
    let responder = testing::create_user(&s, mins(1)).await;
    let letter = testing::create_approved_letter(&s, &author.id, mins(2)).await;
    let reply = reply_as(&s, &letter.id, &responder.id, mins(3)).await;
    moderate_reply(&s, &reply.id, ReplyStatus::Approved, mins(4), 0).await;

    // Non-author cannot submit satisfaction.
    let wrong_user = s
        .submit_satisfaction(&reply.id, &responder.id, 5, mins(6))
        .await;
    assert!(matches!(wrong_user, Err(StorageError::Forbidden)));

    // Author submits once; duplicate is rejected.
    s.submit_satisfaction(&reply.id, &author.id, 5, mins(6))
        .await
        .unwrap();
    let dup = s
        .submit_satisfaction(&reply.id, &author.id, 4, mins(7))
        .await;
    assert!(matches!(dup, Err(StorageError::FeedbackExists)));

    // Deleting the letter cascades the receipt away while the decoupled bucket stays.
    s.delete_letter(&author.id, &letter.id, mins(8))
        .await
        .unwrap();
    let bucket_day = mins(6).format("%Y-%m-%d").to_string();
    let counts = s
        .operations_report(
            t0() - chrono::Duration::days(1),
            mins(60),
            &bucket_day,
            &bucket_day,
            mins(9),
        )
        .await
        .unwrap();
    assert_eq!(counts.satisfaction_score_counts, [0, 0, 0, 0, 1]);
}

mod upgrade_to_v22_adds_anonymous_satisfaction {
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn embedded() {
        let (storage, _dir) = hz_storage::testing::temp_storage_at(21).await;
        super::upgrade_to_v22_adds_anonymous_satisfaction(storage.clone()).await;
        storage.close().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn postgres() {
        match hz_storage::testing::postgres_storage_at(21).await {
            Some(storage) => {
                super::upgrade_to_v22_adds_anonymous_satisfaction(storage.clone()).await;
                storage.close().await;
            }
            None => eprintln!(
                "skipped upgrade_to_v22_adds_anonymous_satisfaction::postgres: HZ_TEST_DATABASE_URL is not set"
            ),
        }
    }
}
