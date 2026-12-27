//! Alerts to staff whose console is closed. A browser in which a staff member
//! switched them on gets a message through its push service
//! ([`crate::web_push`]) for everything an open console hears as
//! `moderation.alert` or `counsel.letter`.
//!
//! The message says what the notification of an open page says: the kind of
//! text and its risk level, never a word of it and nothing about its writer.
//! Both carry the same tag, so whoever has a console open sees one, not two.
//!
//! A subscription belongs to the account, not to a session: a session ends
//! after hours, and a crisis at night is what the alerts are for. It goes when
//! the holder switches the alerts off or signs out in that browser, when the
//! account is reset or disabled, and when its push service says that the
//! browser is gone. Its address and keys are sealed at rest and never in a
//! log, an answer or an error.

use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use futures::StreamExt;
use hz_core::StaffRole;
use hz_core::crypto::sha256_hex;
use hz_core::events::HzEvent;
use hz_core::i18n::{t, translate};
use hz_storage::{NewStaffPushSubscription, StaffPushRecipient, StorageResult};
use serde::Serialize;
use tokio::sync::broadcast::{self, error::RecvError};
use tokio::sync::{OnceCell, watch};

use super::StaffCrypto;
use crate::error::{ApiError, ApiResult};
use crate::secrets::{SettingsCipher, open_blob, seal_blob};
use crate::state::AppState;
use crate::web_push::{Delivery, PushSender, ServerKey, Subscription};

/// Browsers one account may have alerted; the ones added longest ago go.
const MAX_BROWSERS: u32 = 10;
/// Messages on their way at the same time.
const PARALLEL: usize = 8;

const KEY_AAD: &[u8] = b"46hz:staff:push-key:v1";

fn subscription_aad(id: &str) -> Vec<u8> {
    format!("46hz:staff:push:v1:{id}").into_bytes()
}

impl StaffCrypto {
    fn seal_push(&self, aad: &[u8], plain: &[u8]) -> String {
        let blob = seal_blob(&self.push_key, aad, plain);
        format!("{}{}", SettingsCipher::PREFIX, STANDARD.encode(blob))
    }

    /// `None`: not sealed with this session secret.
    fn open_push(&self, aad: &[u8], sealed: &str) -> Option<zeroize::Zeroizing<Vec<u8>>> {
        let blob = STANDARD
            .decode(sealed.strip_prefix(SettingsCipher::PREFIX)?)
            .ok()?;
        open_blob(&self.push_key, aad, &blob).ok()
    }
}

/// What sends the alerts: the client of the push services and the key pair
/// the server names itself with (read, or made, at first use).
#[derive(Debug)]
pub struct StaffPush {
    sender: PushSender,
    key: OnceCell<Arc<ServerKey>>,
}

impl StaffPush {
    pub fn new(sender: PushSender) -> Self {
        Self {
            sender,
            key: OnceCell::new(),
        }
    }
}

/// The server's key pair. One that this session secret does not open is
/// replaced, and the subscriptions, which belong to it, go with it: every
/// staff account needs a reset then anyway.
pub async fn server_key(state: &AppState) -> ApiResult<Arc<ServerKey>> {
    let load = || async {
        let mut stored = state.storage.staff_push_key().await?;
        for _ in 0..2 {
            let opened = stored
                .as_deref()
                .and_then(|sealed| state.staff_crypto.open_push(KEY_AAD, sealed))
                .and_then(|pkcs8| ServerKey::read(&pkcs8));
            if let Some(key) = opened {
                return Ok(Arc::new(key));
            }
            if stored.is_some() {
                tracing::warn!(
                    "the key of the staff alerts was sealed with another HZ_SESSION_SECRET: a new one takes its place, and staff switch the alerts on again"
                );
            }
            let made = state
                .staff_crypto
                .seal_push(KEY_AAD, &ServerKey::generate());
            stored = Some(
                state
                    .storage
                    .put_staff_push_key(&made, stored.as_deref(), state.now())
                    .await?,
            );
        }
        // Another instance with another session secret keeps replacing it.
        Err(ApiError::internal())
    };
    state.staff_push.key.get_or_try_init(load).await.cloned()
}

/// Remembers the browser of `subscription` for an account; returns how many
/// browsers it has.
pub async fn remember(
    state: &AppState,
    account_id: &str,
    subscription: &Subscription,
    locale: &str,
) -> ApiResult<i64> {
    // Made before the first subscription, which belongs to it.
    server_key(state).await?;
    let id = sha256_hex(subscription.endpoint());
    let plain = serde_json::to_vec(subscription).expect("a subscription serializes to JSON");
    let new = NewStaffPushSubscription {
        sealed: state.staff_crypto.seal_push(&subscription_aad(&id), &plain),
        id,
        account_id: account_id.to_owned(),
        locale: locale.to_owned(),
    };
    let browsers = state
        .storage
        .put_staff_push_subscription(new, MAX_BROWSERS, state.now())
        .await?;
    Ok(browsers)
}

/// What a notification shows and where a click on it leads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Notice {
    pub title: String,
    pub body: String,
    pub tag: String,
    pub url: String,
}

/// What staff are told of `event`, in the words, with the tag and to the page
/// of `apps/web/lib/crisis-alerts.ts`. `None`: nothing.
fn notice_of(event: &HzEvent, locale: &str) -> Option<Notice> {
    let risk = |level: hz_core::RiskLevel| t(locale, &format!("status.{}", level.as_str()));
    let body = |key: &str, level| translate(locale, key, &[("riskLevel", &risk(level))]);
    match event {
        HzEvent::ModerationAlert(alert) => {
            let masking = alert.masking_pending == Some(true);
            let (key, url) = match alert.target_type.as_str() {
                // Its review page does not exist yet; the dashboard says what waits.
                _ if masking => ("admin.alertNotifyBodyMasking", "/admin".to_owned()),
                "LETTER" => (
                    "admin.alertNotifyBody.LETTER",
                    format!("/admin/letters/{}", alert.target_id),
                ),
                "REPLY" => (
                    "admin.alertNotifyBody.REPLY",
                    format!("/admin/replies/{}", alert.target_id),
                ),
                _ => ("admin.alertNotifyBodyOther", "/admin".to_owned()),
            };
            Some(Notice {
                title: t(locale, "admin.alertNotifyTitle"),
                body: body(key, alert.risk_level),
                tag: format!(
                    "hz-alert-{}-{}{}",
                    alert.target_type,
                    alert.target_id,
                    if masking { "-masking" } else { "" }
                ),
                url,
            })
        }
        HzEvent::CounselLetter(letter) => Some(Notice {
            title: t(locale, "admin.alertNotifyCounselTitle"),
            body: body("admin.alertNotifyBodyOther", letter.risk_level),
            tag: format!("hz-alert-LETTER-{}", letter.letter_id),
            url: format!("/admin/counsel?letter={}", letter.letter_id),
        }),
        HzEvent::LeaseUpdated(_) | HzEvent::LetterAvailable(_) | HzEvent::ReplyDelivered(_) => None,
    }
}

fn may_hear(event: &HzEvent, role: StaffRole) -> bool {
    match event {
        HzEvent::ModerationAlert(_) => role.can_moderate(),
        HzEvent::CounselLetter(_) => role.can_counsel(),
        HzEvent::LeaseUpdated(_) | HzEvent::LetterAvailable(_) | HzEvent::ReplyDelivered(_) => {
            false
        }
    }
}

/// Sends `notice` to one browser, and forgets it when it is gone.
async fn deliver(
    state: &AppState,
    key: &ServerKey,
    to: &StaffPushRecipient,
    notice: &Notice,
) -> StorageResult<Delivery> {
    let subscription = state
        .staff_crypto
        .open_push(&subscription_aad(&to.id), &to.sealed)
        .and_then(|plain| serde_json::from_slice::<Subscription>(&plain).ok());
    let Some(subscription) = subscription else {
        state.storage.delete_staff_push_subscription(&to.id).await?;
        return Ok(Delivery::Gone);
    };
    let message = serde_json::to_vec(notice).expect("a notice serializes to JSON");
    let push = &state.staff_push;
    let delivery = push
        .sender
        .send(key, &subscription, &message, state.now())
        .await;
    match &delivery {
        Delivery::Taken => {
            state
                .storage
                .mark_staff_push_sent(&to.id, state.now())
                .await?;
        }
        Delivery::Gone => state.storage.delete_staff_push_subscription(&to.id).await?,
        Delivery::Failed(code) => tracing::warn!(
            account_id = %to.account_id,
            service = %subscription.service(),
            code,
            "an alert did not reach the push service of a staff member's browser"
        ),
    }
    Ok(delivery)
}

/// Sends the notice `say` makes in each browser's language. What became of
/// each message comes back; a browser it has nothing for gets none.
async fn deliver_all(
    state: &AppState,
    recipients: Vec<StaffPushRecipient>,
    say: impl Fn(&str) -> Option<Notice>,
) -> ApiResult<Vec<Delivery>> {
    let messages: Vec<_> = recipients
        .into_iter()
        .filter_map(|to| say(&to.locale).map(|notice| (to, notice)))
        .collect();
    if messages.is_empty() {
        return Ok(Vec::new());
    }
    let key = server_key(state).await?;
    let mut sending = Vec::with_capacity(messages.len());
    for (to, notice) in &messages {
        sending.push(deliver(state, &key, to, notice));
    }
    let sent = futures::stream::iter(sending)
        .buffer_unordered(PARALLEL)
        .collect::<Vec<_>>()
        .await;
    Ok(sent.into_iter().collect::<StorageResult<Vec<_>>>()?)
}

/// The browsers of accounts that may sign in here.
async fn recipients(state: &AppState) -> StorageResult<Vec<StaffPushRecipient>> {
    let production = state.config.env.is_production();
    let mut all = state.storage.list_staff_push_recipients().await?;
    all.retain(|to| !(production && to.dev_seeded));
    Ok(all)
}

/// Tells every browser whose account may hear of `event`.
async fn tell(state: AppState, event: HzEvent) {
    let result = async {
        let mut to = recipients(&state).await?;
        to.retain(|to| may_hear(&event, to.role));
        deliver_all(&state, to, |locale| notice_of(&event, locale)).await
    };
    if let Err(error) = result.await {
        tracing::error!(
            code = error.code.as_str(),
            "staff could not be alerted outside the console"
        );
    }
}

/// Sends a message that says the alerts work to every browser of an account.
pub async fn send_test(state: &AppState, account_id: &str) -> ApiResult<Vec<Delivery>> {
    let mut to = recipients(state).await?;
    to.retain(|to| to.account_id == account_id);
    deliver_all(state, to, |locale| {
        Some(Notice {
            title: t(locale, "admin.alertNotifyTestTitle"),
            body: t(locale, "admin.alertNotifyTestBody"),
            tag: "hz-alert-test".into(),
            url: "/admin/account".into(),
        })
    })
    .await
}

/// Alerts staff outside the console until the server stops. `events` is
/// subscribed before the first request is served, so none is missed.
pub async fn watch_alerts(
    state: AppState,
    mut events: broadcast::Receiver<HzEvent>,
    mut stop: watch::Receiver<bool>,
) {
    loop {
        let event = tokio::select! {
            _ = stop.wait_for(|stopped| *stopped) => return,
            event = events.recv() => event,
        };
        match event {
            Ok(event @ (HzEvent::ModerationAlert(_) | HzEvent::CounselLetter(_))) => {
                // The next alert does not wait for a slow push service.
                tokio::spawn(tell(state.clone(), event));
            }
            Ok(_) => {}
            Err(RecvError::Lagged(missed)) => {
                tracing::error!(
                    missed,
                    "events came faster than staff could be alerted: the console shows what waits"
                );
            }
            Err(RecvError::Closed) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use hz_core::RiskLevel;
    use hz_core::events::{CounselLetter, LetterAvailable, ModerationAlert};
    use hz_core::i18n::has_key;

    use super::*;

    fn alert(target_type: &str, masking_pending: Option<bool>) -> HzEvent {
        HzEvent::ModerationAlert(ModerationAlert {
            target_type: target_type.into(),
            target_id: "abc".into(),
            risk_level: RiskLevel::High,
            action: "SAFETY_ROUTED".into(),
            at: chrono::Utc::now(),
            masking_pending,
        })
    }

    #[test]
    fn a_notice_says_the_kind_and_the_risk_level_in_the_language_of_the_browser() {
        let letter = notice_of(&alert("LETTER", None), "ko_KR").unwrap();
        assert_eq!(letter.title, "살펴봐야 할 글이 들어왔어요");
        assert_eq!(
            letter.body,
            format!("편지 · 위험 등급 {}", t("ko_KR", "status.HIGH"))
        );
        assert_eq!(
            (letter.tag.as_str(), letter.url.as_str()),
            ("hz-alert-LETTER-abc", "/admin/letters/abc")
        );
        let reply = notice_of(&alert("REPLY", None), "en_US").unwrap();
        assert_eq!(reply.url, "/admin/replies/abc");
        assert!(!reply.body.contains('{') && reply.body.is_ascii() || reply.body.contains('·'));
        // Nobody can open it yet: a notice of its own, which leads to the dashboard.
        let masking = notice_of(&alert("LETTER", Some(true)), "ko_KR").unwrap();
        assert_eq!(
            (masking.tag.as_str(), masking.url.as_str()),
            ("hz-alert-LETTER-abc-masking", "/admin")
        );
        let young = HzEvent::CounselLetter(CounselLetter {
            letter_id: "abc".into(),
            risk_level: RiskLevel::Sensitive,
            at: chrono::Utc::now(),
        });
        let counsel = notice_of(&young, "zh_CN").unwrap();
        // The tag of the crisis alert for the same letter: one notification.
        assert_eq!(counsel.tag, letter.tag);
        assert_eq!(counsel.url, "/admin/counsel?letter=abc");
        for key in ["admin.alertNotifyTestTitle", "admin.alertNotifyTestBody"] {
            assert!(has_key(key), "{key}");
        }
    }

    #[test]
    fn nothing_else_is_an_alert() {
        let arrived = HzEvent::LetterAvailable(LetterAvailable {
            letter_id: "abc".into(),
            available_at: chrono::Utc::now(),
            author_id: "someone".into(),
        });
        assert_eq!(notice_of(&arrived, "ko_KR"), None);
        assert!(!may_hear(&arrived, StaffRole::Admin));
    }
}
