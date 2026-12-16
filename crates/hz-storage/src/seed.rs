//! Seed data.
//!
//! - [`seed_support_resources_if_empty`]: the mandated crisis lines (Republic
//!   of Korea and Mainland China only), safe for production first start.
//! - [`seed_demo_data`]: the v0.2.2 demo data set for development. It WIPES
//!   every domain table first and returns the demo users' plaintext migration
//!   codes so a launcher can print them; only their hashes are stored.

use chrono::{DateTime, Duration, Utc};
use hz_core::crypto::{MigrationCodeHasher, generate_migration_code, normalize_migration_code};
use hz_core::{
    ActorRole, AgeRange, LetterPool, LetterStatus, ModerationTargetType, ReplyStatus, ReplyType,
    RiskLevel, new_id,
};

use crate::engine::SupportResourceInput;
use crate::error::StorageResult;
use crate::sql::{
    Audit, AuditActor, Conn, Dialect, RowExt, SqlStorage, insert_event, insert_resource, ms,
    tags_json, trunc,
};

/// One built-in support resource row (data, not locale copy).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeedResource {
    pub title: &'static str,
    pub description: &'static str,
    pub region: &'static str,
    pub language: &'static str,
    pub phone: &'static str,
    pub url: Option<&'static str>,
}

/// v0.2.2 `prisma/seed.ts` rows verbatim, plus 한국생명의전화 (LifeLine Korea)
/// 1588-9191 required by the blueprint. KR and CN only — never any other country.
pub const SUPPORT_RESOURCE_SEED: &[SeedResource] = &[
    SeedResource {
        title: "24시 자살예방 상담전화 (109)",
        description: "보건복지부 주관 24시간 365일 긴급 위기 상담 및 마음 안심 지원 (국번없이 109, 통화료 무료)",
        region: "KR",
        language: "ko",
        phone: "109",
        url: None,
    },
    SeedResource {
        title: "보건복지상담센터 (1393)",
        description: "자살예방 및 심리적 위기 긴급 상담 전문 핫라인 (국번없이 1393, 24시간 연중무휴)",
        region: "KR",
        language: "ko",
        phone: "1393",
        url: None,
    },
    SeedResource {
        title: "정신건강 위기상담전화 (1577-0199)",
        description: "전국 광역 및 기초 정신건강복지센터 연계 24시간 전문 위기 개입 상담",
        region: "KR",
        language: "ko",
        phone: "1577-0199",
        url: None,
    },
    SeedResource {
        title: "청소년 상담전화 (1388)",
        description: "청소년과 보호자를 위한 24시간 고민 및 심리 상담 핫라인",
        region: "KR",
        language: "ko",
        phone: "1388",
        url: None,
    },
    SeedResource {
        title: "한국생명의전화 (1588-9191)",
        description: "한국생명의전화(LifeLine Korea) 24시간 자살예방 및 위기 상담 핫라인 (1588-9191, 연중무휴)",
        region: "KR",
        language: "ko",
        phone: "1588-9191",
        url: None,
    },
    SeedResource {
        title: "bbb Korea Interpretation Helpline (1588-5644)",
        description: "24/7 free volunteer interpretation hotline in Korea assisting foreign residents with language barriers during emergencies, medical, and daily crisis situations (English).",
        region: "KR",
        language: "en",
        phone: "1588-5644",
        url: Some("https://www.bbbkorea.org"),
    },
    SeedResource {
        title: "bbb Korea 外语口译互助热线 (1588-5644)",
        description: "韩国24小时多语言志愿口译免费服务热线，协助在韩外籍人士应对紧急求助、就医沟通及日常危机沟通 (中文)。",
        region: "KR",
        language: "zh",
        phone: "1588-5644",
        url: Some("https://www.bbbkorea.org"),
    },
    SeedResource {
        title: "全国心理危机干预热线 (400-161-9995)",
        description: "全国免费心理危机干预及自杀预防生命热线，提供24小时专业心理疏导与危机干预。",
        region: "CN",
        language: "zh",
        phone: "400-161-9995",
        url: None,
    },
    SeedResource {
        title: "共青团青少年心理援助热线 (12355)",
        description: "面向全国青少年的专业心理咨询与危机救助专线 (统一拨打 12355)。",
        region: "CN",
        language: "zh",
        phone: "12355",
        url: None,
    },
    SeedResource {
        title: "北京心理危机研究与干预中心",
        description: "国家级自杀危机干预与心理救援热线 (北京回龙观医院)。",
        region: "CN",
        language: "zh",
        phone: "010-82951332",
        url: None,
    },
];

fn seed_input(seed: &SeedResource) -> SupportResourceInput {
    SupportResourceInput {
        id: None,
        title: seed.title.to_owned(),
        description: seed.description.to_owned(),
        region: seed.region.to_owned(),
        language: seed.language.to_owned(),
        url: seed.url.map(str::to_owned),
        phone: Some(seed.phone.to_owned()),
        active: true,
    }
}

async fn insert_seed_resources(conn: &mut Conn, now: DateTime<Utc>) -> StorageResult<usize> {
    for seed in SUPPORT_RESOURCE_SEED {
        insert_resource(conn, &new_id(), &seed_input(seed), now).await?;
    }
    Ok(SUPPORT_RESOURCE_SEED.len())
}

/// Arbitrary constant for `pg_advisory_xact_lock`: serializes the
/// check-then-insert seed across processes (e.g. replicas starting together).
const PG_SEED_LOCK_KEY: i64 = 46_046_047;

/// Inserts [`SUPPORT_RESOURCE_SEED`] when the table is empty; returns the
/// number of rows inserted (0 when resources already exist). Safe to call
/// from several processes at once: exactly one of them seeds.
pub async fn seed_support_resources_if_empty(
    storage: &SqlStorage,
    now: DateTime<Utc>,
) -> StorageResult<usize> {
    let now = trunc(now);
    let mut w = storage.begin_write("seed_support_resources").await?;
    let result = seed_resources_tx(w.conn(), storage.dialect(), now).await;
    w.finish(result).await
}

async fn seed_resources_tx(
    conn: &mut Conn,
    d: Dialect,
    now: DateTime<Utc>,
) -> StorageResult<usize> {
    // SQLite writers are already serialized (`BEGIN IMMEDIATE`); Postgres takes
    // a transaction-scoped advisory lock, so the COUNT below (a fresh READ
    // COMMITTED snapshot taken after the lock) sees a concurrent seeder's rows.
    if d == Dialect::Postgres {
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(PG_SEED_LOCK_KEY)
            .execute(&mut *conn)
            .await?;
    }
    let existing = sqlx::query("SELECT COUNT(*) AS n FROM support_resources")
        .fetch_one(&mut *conn)
        .await?
        .int("n")?;
    if existing > 0 {
        return Ok(0);
    }
    insert_seed_resources(conn, now).await
}

/// A demo account and the plaintext migration code issued for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DemoUser {
    /// `writer`, `responder`, `second_responder` or `young_writer` (aged 14
    /// to 17: their letter is in the counselor pool and they answer no peer
    /// letter).
    pub role: &'static str,
    pub user_id: String,
    pub anonymous_handle: String,
    /// Shown once by the launcher; the database stores only its SHA-256.
    pub migration_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DemoSeed {
    pub users: Vec<DemoUser>,
    pub approved_letter_id: String,
    pub pending_letter_id: String,
    pub high_risk_letter_id: String,
    pub approved_reply_id: String,
    pub pending_reply_id: String,
    pub support_resources: usize,
}

const WIPE_ORDER: &[&str] = &[
    "sealed_items",
    "origin_records",
    "satisfaction_receipts",
    "anonymous_satisfaction_buckets",
    "feedback",
    "matches",
    "replies",
    "letter_comments",
    "moderation_events",
    "letters",
    "support_resources",
    "users",
];

/// Development only: wipes the domain tables and loads the v0.2.2 demo set.
/// Demo migration codes are digested with the server's `code_hasher` so the
/// printed codes work for recovery against the same server.
pub async fn seed_demo_data(
    storage: &SqlStorage,
    migration_code_prefix: &str,
    code_hasher: &MigrationCodeHasher,
    now: DateTime<Utc>,
) -> StorageResult<DemoSeed> {
    let now = trunc(now);
    let mut w = storage.begin_write("seed_demo_data").await?;
    let result = demo_tx(w.conn(), migration_code_prefix, code_hasher, now).await;
    w.finish(result).await
}

struct DemoProfile {
    role: &'static str,
    handle: &'static str,
    age_range: AgeRange,
    reply_type: ReplyType,
    trust: i64,
}

const DEMO_PROFILES: [DemoProfile; 4] = [
    DemoProfile {
        role: "writer",
        handle: "Letter MIRA",
        age_range: AgeRange::Adult,
        reply_type: ReplyType::Comfort,
        trust: 54,
    },
    DemoProfile {
        role: "responder",
        handle: "Letter SOL",
        age_range: AgeRange::Adult,
        reply_type: ReplyType::JustBeingHeard,
        trust: 68,
    },
    DemoProfile {
        role: "second_responder",
        handle: "Letter HAN",
        age_range: AgeRange::Adult,
        reply_type: ReplyType::SimilarExperiences,
        trust: 47,
    },
    DemoProfile {
        role: "young_writer",
        handle: "Letter NAMI",
        age_range: AgeRange::Under18,
        reply_type: ReplyType::Comfort,
        trust: 50,
    },
];

struct DemoLetter<'a> {
    author_id: &'a str,
    text: &'a str,
    emotion: &'a [&'a str],
    situation: &'a [&'a str],
    reply_type: ReplyType,
    risk: RiskLevel,
    status: LetterStatus,
    pool: LetterPool,
    created_at: DateTime<Utc>,
    dispatched: bool,
}

async fn insert_demo_letter(conn: &mut Conn, letter: DemoLetter<'_>) -> StorageResult<String> {
    let id = new_id();
    let emotion: Vec<String> = letter.emotion.iter().map(|t| (*t).to_owned()).collect();
    let situation: Vec<String> = letter.situation.iter().map(|t| (*t).to_owned()).collect();
    let created = ms(letter.created_at);
    sqlx::query(
        "INSERT INTO letters (id, author_id, raw_text, processed_text, emotion_tags, situation_tags, \
         desired_reply_type, risk_level, language, status, max_replies, pool, available_at, dispatched_at, \
         created_at, updated_at) VALUES ($1, $2, $3, $3, $4, $5, $6, $7, 'ko_KR', $8, 7, $11, $9, $10, $9, $9)",
    )
    .bind(id.as_str())
    .bind(letter.author_id)
    .bind(letter.text)
    .bind(tags_json(&emotion))
    .bind(tags_json(&situation))
    .bind(letter.reply_type.as_str())
    .bind(letter.risk.as_str())
    .bind(letter.status.as_str())
    .bind(created)
    .bind(letter.dispatched.then_some(created))
    .bind(letter.pool.as_str())
    .execute(&mut *conn)
    .await?;
    Ok(id)
}

struct DemoReply<'a> {
    letter_id: &'a str,
    responder_id: &'a str,
    raw: &'a str,
    coached: &'a str,
    status: ReplyStatus,
    created_at: DateTime<Utc>,
    delivered_at: Option<DateTime<Utc>>,
}

async fn insert_demo_reply(conn: &mut Conn, reply: DemoReply<'_>) -> StorageResult<String> {
    let id = new_id();
    let delivered = reply.delivered_at.map(ms);
    sqlx::query(
        // Demo replies are kind and were screened NORMAL (schema 15).
        "INSERT INTO replies (id, letter_id, responder_id, raw_text, coached_text, status, risk_level, \
         delivered_at, dispatched_at, created_at, updated_at) VALUES ($1, $2, $3, $4, $5, $6, 'NORMAL', $7, $7, $8, $8)",
    )
    .bind(id.as_str())
    .bind(reply.letter_id)
    .bind(reply.responder_id)
    .bind(reply.raw)
    .bind(reply.coached)
    .bind(reply.status.as_str())
    .bind(delivered)
    .bind(ms(reply.created_at))
    .execute(&mut *conn)
    .await?;
    Ok(id)
}

async fn demo_tx(
    conn: &mut Conn,
    prefix: &str,
    code_hasher: &MigrationCodeHasher,
    now: DateTime<Utc>,
) -> StorageResult<DemoSeed> {
    for table in WIPE_ORDER {
        sqlx::raw_sql(&format!("DELETE FROM {table}"))
            .execute(&mut *conn)
            .await?;
    }
    let support_resources = insert_seed_resources(conn, now - Duration::hours(4)).await?;

    let mut users = Vec::with_capacity(DEMO_PROFILES.len());
    for (offset, profile) in (0i64..).zip(DEMO_PROFILES.iter()) {
        let id = new_id();
        let code = generate_migration_code(prefix);
        let canonical = normalize_migration_code(&code, prefix).unwrap_or_else(|| code.clone());
        // A demo user consented when it "onboarded", like a real one.
        sqlx::query(
            "INSERT INTO users (id, anonymous_handle, migration_code_hash, session_token_hash, language, \
             theme_preference, age_range, preferred_reply_type, trust_score, suspended_at, created_at, \
             sensitive_consent_at, consent_version) \
             VALUES ($1, $2, $3, NULL, 'ko_KR', 'system', $4, $5, $6, NULL, $7, $7, $8)",
        )
        .bind(id.as_str())
        .bind(profile.handle)
        .bind(code_hasher.hash(&canonical))
        .bind(profile.age_range.as_str())
        .bind(profile.reply_type.as_str())
        .bind(profile.trust)
        .bind(ms(now - Duration::hours(5) + Duration::minutes(offset)))
        .bind(hz_core::SENSITIVE_CONSENT_VERSION)
        .execute(&mut *conn)
        .await?;
        users.push(DemoUser {
            role: profile.role,
            user_id: id,
            anonymous_handle: profile.handle.to_owned(),
            migration_code: code,
        });
    }
    let (mira, sol, han, nami) = (
        users[0].user_id.clone(),
        users[1].user_id.clone(),
        users[2].user_id.clone(),
        users[3].user_id.clone(),
    );

    let approved_letter_id = insert_demo_letter(
        conn,
        DemoLetter {
            author_id: &mira,
            text: "직장 때문에 낯선 도시로 이사 온 뒤로 밤마다 마음이 유독 공허하고 외롭습니다. 당장 거창한 해결책보다는 누군가 제 이야기를 따뜻하게 들어주었으면 좋겠어요.",
            emotion: &["lonely"],
            situation: &["work"],
            reply_type: ReplyType::JustBeingHeard,
            risk: RiskLevel::Normal,
            status: LetterStatus::Approved,
            pool: LetterPool::Peer,
            created_at: now - Duration::hours(3),
            dispatched: true,
        },
    )
    .await?;
    let pending_letter_id = insert_demo_letter(
        conn,
        DemoLetter {
            author_id: &sol,
            text: "가깝게 지내던 친구들과의 관계가 빠르게 변하면서 저만 홀로 남겨진 기분이 듭니다. 긴 조언보다는 따뜻한 위로의 한마디가 간절해요.",
            emotion: &["sad", "lonely"],
            situation: &["friendship"],
            reply_type: ReplyType::Comfort,
            risk: RiskLevel::Normal,
            status: LetterStatus::Pending,
            pool: LetterPool::Peer,
            created_at: now - Duration::hours(2),
            dispatched: false,
        },
    )
    .await?;
    let high_risk_letter_id = insert_demo_letter(
        conn,
        DemoLetter {
            author_id: &nami,
            text: "오늘 밤 혼자 버티기가 너무 두렵고 제 자신이 안전하지 않은 것 같아 누군가에게 도움을 청하고 싶습니다.",
            emotion: &["overwhelmed"],
            situation: &["life"],
            reply_type: ReplyType::Comfort,
            risk: RiskLevel::High,
            status: LetterStatus::RoutedToSupport,
            // A 14-to-17-year-old's letter: counselors answer it, never peers.
            pool: LetterPool::Counselor,
            created_at: now - Duration::hours(1),
            dispatched: false,
        },
    )
    .await?;

    let approved_raw = "낯선 곳에서 혼자 밤을 보내는 마음이 얼마나 쓸쓸했을지 전해져요. 이곳에 마음을 적어주셔서 고맙고, 오늘 밤은 조금이나마 덜 외로우셨으면 좋겠습니다.";
    let approved_coached =
        format!("{approved_raw} 모든 것을 당장 해결하지 않아도 당신의 마음은 그 자체로 소중해요.");
    let approved_reply_id = insert_demo_reply(
        conn,
        DemoReply {
            letter_id: &approved_letter_id,
            responder_id: &sol,
            raw: approved_raw,
            coached: &approved_coached,
            status: ReplyStatus::Approved,
            created_at: now - Duration::minutes(150),
            delivered_at: Some(now - Duration::minutes(140)),
        },
    )
    .await?;
    let pending_reply_id = insert_demo_reply(
        conn,
        DemoReply {
            letter_id: &approved_letter_id,
            responder_id: &han,
            raw: "동호회에 가입하고 규칙적인 일정을 만들면 금방 해결될 거예요.",
            coached: "일 때문에 새로운 곳으로 옮겨오며 외로움을 느끼시는 게 당연해요. 낯선 환경이 조금씩 익숙해질 때까지 스스로에게 너그러운 시간을 선물하셨으면 좋겠습니다.",
            status: ReplyStatus::Pending,
            created_at: now - Duration::minutes(120),
            delivered_at: None,
        },
    )
    .await?;

    sqlx::query(
        "INSERT INTO matches (id, letter_id, responder_id, status, match_reason, created_at) \
         VALUES ($1, $2, $3, 'RESPONDED', $4, $5)",
    )
    .bind(new_id())
    .bind(approved_letter_id.as_str())
    .bind(sol.as_str())
    .bind("선호하시는 답장 방식과 깊이 공명하는 편지입니다.")
    .bind(ms(now - Duration::minutes(155)))
    .execute(&mut *conn)
    .await?;

    sqlx::query(
        "INSERT INTO feedback (id, reply_id, from_user_id, felt_understood, helpful, too_judgmental, too_much_advice, \
         report_reason, created_at) VALUES ($1, $2, $3, $4, $5, $6, $7, NULL, $8)",
    )
    .bind(new_id())
    .bind(approved_reply_id.as_str())
    .bind(mira.as_str())
    .bind(true)
    .bind(true)
    .bind(false)
    .bind(false)
    .bind(ms(now - Duration::minutes(100)))
    .execute(&mut *conn)
    .await?;

    let demo_event = |target_type, target_id, actor, action, reason, previous, next| Audit {
        target_type,
        target_id,
        actor: AuditActor::Demo(actor),
        action,
        reason: Some(reason),
        previous_status: Some(previous),
        new_status: Some(next),
    };
    let events = [
        (
            demo_event(
                ModerationTargetType::Letter,
                approved_letter_id.as_str(),
                ActorRole::Admin,
                "ADMIN_MODERATED",
                "일반 위험도 편지 승인 완료",
                "PENDING/NORMAL",
                "APPROVED/NORMAL",
            ),
            now - Duration::minutes(170),
        ),
        (
            demo_event(
                ModerationTargetType::Letter,
                pending_letter_id.as_str(),
                ActorRole::System,
                "SUBMITTED",
                "작성자 편지 제출 및 검토 대기",
                "DRAFT",
                "PENDING",
            ),
            now - Duration::minutes(119),
        ),
        (
            demo_event(
                ModerationTargetType::Letter,
                high_risk_letter_id.as_str(),
                ActorRole::System,
                "SAFETY_ROUTED",
                "고위험 위기 감지 — EXIT 전문 지원 정보로 즉시 안내",
                "DRAFT",
                "ROUTED_TO_SUPPORT",
            ),
            now - Duration::minutes(59),
        ),
        (
            demo_event(
                ModerationTargetType::Reply,
                approved_reply_id.as_str(),
                ActorRole::Admin,
                "ADMIN_MODERATED",
                "또래 공감 답장 승인 완료",
                "PENDING",
                "APPROVED",
            ),
            now - Duration::minutes(140),
        ),
    ];
    for (audit, at) in events {
        insert_event(conn, audit, at).await?;
    }

    Ok(DemoSeed {
        users,
        approved_letter_id,
        pending_letter_id,
        high_risk_letter_id,
        approved_reply_id,
        pending_reply_id,
        support_resources,
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration as StdDuration;

    use super::*;
    use crate::testing::{base_time, postgres_storage};

    /// Another process is mid-way through the same seed (rows inserted, not
    /// yet committed). A second seeder must wait for it and insert nothing,
    /// instead of reading `COUNT = 0` and duplicating every hotline.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn postgres_seed_waits_for_a_concurrent_seeder() {
        let Some(storage) = postgres_storage().await else {
            eprintln!("skipped: HZ_TEST_DATABASE_URL is not set");
            return;
        };
        let mut other = storage.pool().acquire().await.unwrap();
        sqlx::raw_sql("BEGIN").execute(&mut *other).await.unwrap();
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(PG_SEED_LOCK_KEY)
            .execute(&mut *other)
            .await
            .unwrap();
        insert_seed_resources(&mut other, base_time())
            .await
            .unwrap();

        let seeding = tokio::spawn({
            let storage = storage.clone();
            async move { seed_support_resources_if_empty(&storage, base_time()).await }
        });
        tokio::time::sleep(StdDuration::from_millis(400)).await;
        sqlx::raw_sql("COMMIT").execute(&mut *other).await.unwrap();
        drop(other);

        assert_eq!(
            seeding.await.unwrap().unwrap(),
            0,
            "the first seeder's rows are seen"
        );
        let total = sqlx::query("SELECT COUNT(*) AS n FROM support_resources")
            .fetch_one(storage.pool())
            .await
            .unwrap()
            .int("n")
            .unwrap();
        assert_eq!(total, 10, "no duplicated hotlines");
        storage.close().await;
    }
}
