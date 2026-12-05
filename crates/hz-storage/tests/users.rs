//! User activity counts (`StorageEngine::user_activity_counts`) on both
//! engines: counts each person's own letters, replies, and passage comments.

#[macro_use]
mod common;

use common::*;
use hz_core::RiskLevel;
use hz_storage::{NewComment, SqlStorage, StorageEngine, UserActivityCounts, testing};

dual!(user_activity_counts_track_letters_replies_and_comments);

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

async fn user_activity_counts_track_letters_replies_and_comments(s: SqlStorage) {
    let author = user(&s).await;
    let responder = user(&s).await;
    let stranger = user(&s).await;

    assert_eq!(
        s.user_activity_counts(&author.id).await.unwrap(),
        UserActivityCounts {
            letters: 0,
            replies: 0,
            comments: 0,
        }
    );
    assert_eq!(
        s.user_activity_counts("missing-user").await.unwrap(),
        UserActivityCounts {
            letters: 0,
            replies: 0,
            comments: 0,
        }
    );

    let first_letter = approved(&s, &author.id).await;
    let _draft = s
        .create_draft(testing::draft_input(&author.id, RiskLevel::Normal), mins(1))
        .await
        .unwrap();
    let _reply = reply_as(&s, &first_letter.id, &responder.id, mins(2)).await;
    let author_comment = s
        .add_comment(comment_input(&first_letter.id, &author.id, 3), mins(3))
        .await
        .unwrap();
    let _author_comment_2 = s
        .add_comment(comment_input(&first_letter.id, &author.id, 4), mins(4))
        .await
        .unwrap();
    let _responder_comment = s
        .add_comment(comment_input(&first_letter.id, &responder.id, 5), mins(5))
        .await
        .unwrap();

    assert_eq!(
        s.user_activity_counts(&author.id).await.unwrap(),
        UserActivityCounts {
            letters: 2,
            replies: 0,
            comments: 2,
        }
    );
    assert_eq!(
        s.user_activity_counts(&responder.id).await.unwrap(),
        UserActivityCounts {
            letters: 0,
            replies: 1,
            comments: 1,
        }
    );
    assert_eq!(
        s.user_activity_counts(&stranger.id).await.unwrap(),
        UserActivityCounts {
            letters: 0,
            replies: 0,
            comments: 0,
        }
    );

    s.delete_comment(&author_comment.id, &author.id)
        .await
        .unwrap();
    assert_eq!(
        s.user_activity_counts(&author.id).await.unwrap(),
        UserActivityCounts {
            letters: 2,
            replies: 0,
            comments: 1,
        }
    );
}
