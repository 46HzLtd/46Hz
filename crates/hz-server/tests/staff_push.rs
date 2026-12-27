//! Alerts to staff whose console is closed, end to end: a browser subscribes,
//! a crisis letter comes, and the message that arrives at a stand-in for the
//! push service is one only that browser can read. Then every way a
//! subscription ends. On the embedded engine and, with
//! `HZ_TEST_DATABASE_URL`, on Postgres.

mod flow;

use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use flow::*;
use hz_core::StaffRole;
use hz_core::events::{HzEvent, ModerationAlert};
use hz_core::{RiskLevel, i18n};
use hz_server::staff::alerts::watch_alerts;
use hz_server::testing::{TestApp, TestResponse};
use hz_storage::{StaffAccount, StaffAccountUpdate};
use ring::aead::{AES_128_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::agreement::{ECDH_P256, EphemeralPrivateKey, UnparsedPublicKey, agree_ephemeral};
use ring::hkdf::{HKDF_SHA256, Salt};
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const PUSH: &str = "/api/v1/admin/account/push";
const CRISIS: &str =
    "[HIGH] I do not want to live any longer and I do not know whom to tell tonight.";

/// A browser that has asked for alerts, with the keys only it knows. It reads
/// one message: ring lets nobody use such a private key twice.
struct Browser {
    name: &'static str,
    endpoint: String,
    private: EphemeralPrivateKey,
    public: Vec<u8>,
    auth: [u8; 16],
}

struct Bytes(usize);
impl ring::hkdf::KeyType for Bytes {
    fn len(&self) -> usize {
        self.0
    }
}

fn expand<const N: usize>(salt: &[u8], input: &[u8], info: &[&[u8]]) -> [u8; N] {
    let mut out = [0u8; N];
    let key = Salt::new(HKDF_SHA256, salt).extract(input);
    key.expand(info, Bytes(N)).unwrap().fill(&mut out).unwrap();
    out
}

impl Browser {
    fn new(name: &'static str, service: &MockServer) -> Self {
        let random = SystemRandom::new();
        let private = EphemeralPrivateKey::generate(&ECDH_P256, &random).unwrap();
        let public = private.compute_public_key().unwrap().as_ref().to_vec();
        let mut auth = [0u8; 16];
        random.fill(&mut auth).unwrap();
        let endpoint = format!("{}/send/{name}", service.uri());
        Self {
            name,
            endpoint,
            private,
            public,
            auth,
        }
    }

    fn subscription(&self, locale: &str) -> Value {
        json!({
            "endpoint": self.endpoint,
            "p256dh": URL_SAFE_NO_PAD.encode(&self.public),
            "auth": URL_SAFE_NO_PAD.encode(self.auth),
            "locale": locale,
        })
    }

    async fn subscribe(&self, app: &TestApp, token: &str) -> TestResponse {
        let body = self.subscription("ko_KR");
        app.post(PUSH).staff(token).json(&body).send().await
    }

    /// What arrived for this browser so far.
    async fn received(&self, service: &MockServer) -> Vec<Request> {
        let mine = format!("/send/{}", self.name);
        let all = service.received_requests().await.expect("recording");
        all.into_iter().filter(|r| r.url.path() == mine).collect()
    }

    /// Waits for one message and reads it as a browser does (RFC 8291).
    async fn read(self, service: &MockServer) -> (Request, Value) {
        let mut waited = Duration::ZERO;
        let message = loop {
            if let Some(first) = self.received(service).await.into_iter().next() {
                break first;
            }
            assert!(
                waited < Duration::from_secs(5),
                "nothing came for {}",
                self.name
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
            waited += Duration::from_millis(20);
        };
        let (salt, rest) = message.body.split_at(16);
        assert_eq!(rest[..5], [0, 0, 16, 0, 65], "one record of at most 4 KiB");
        let (server, sealed) = rest[5..].split_at(65);
        let peer = UnparsedPublicKey::new(&ECDH_P256, server);
        let input: [u8; 32] = agree_ephemeral(self.private, &peer, |shared| {
            expand(
                &self.auth,
                shared,
                &[b"WebPush: info\0", &self.public, server],
            )
        })
        .unwrap();
        let key: [u8; 16] = expand(salt, &input, &[b"Content-Encoding: aes128gcm\0"]);
        let nonce: [u8; 12] = expand(salt, &input, &[b"Content-Encoding: nonce\0"]);
        let mut plain = sealed.to_vec();
        let key = LessSafeKey::new(UnboundKey::new(&AES_128_GCM, &key).unwrap());
        let plain = key
            .open_in_place(
                Nonce::assume_unique_for_key(nonce),
                Aad::empty(),
                &mut plain,
            )
            .expect("encrypted for this browser");
        let end = plain.iter().rposition(|byte| *byte != 0).unwrap();
        assert_eq!(plain[end], 2, "the mark of the last record");
        let read = serde_json::from_slice(&plain[..end]).unwrap();
        (message, read)
    }
}

async fn service_answering(status: u16) -> MockServer {
    let service = MockServer::start().await;
    answer(&service, "", status).await;
    service
}

async fn answer(service: &MockServer, browser: &str, status: u16) {
    let mock = Mock::given(method("POST"));
    let mock = if browser.is_empty() {
        mock
    } else {
        mock.and(path(format!("/send/{browser}")))
    };
    mock.respond_with(ResponseTemplate::new(status))
        .mount(service)
        .await;
}

/// The alerts of a running server (`serve::run` starts this task).
fn start_watching(app: &TestApp) {
    tokio::spawn(watch_alerts(
        app.state.clone(),
        app.state.bus.subscribe(),
        app.state.shutdown.clone(),
    ));
}

async fn staff_member(app: &TestApp, login_id: &str) -> (StaffAccount, String) {
    let account = app
        .create_staff(
            login_id,
            StaffRole::Moderator,
            &format!("words of {login_id}"),
        )
        .await;
    let token = app.token_for(&account).await;
    (account, token)
}

async fn browsers(app: &TestApp, token: &str) -> Value {
    let state = app.get(PUSH).staff(token).send().await;
    state.assert_status(200);
    state.json()["browsers"].clone()
}

async fn test_message(app: &TestApp, token: &str) -> Value {
    let sent = app.post(&format!("{PUSH}/test")).staff(token).send().await;
    sent.assert_status(200);
    sent.json()
}

fn crisis_alert() -> HzEvent {
    HzEvent::ModerationAlert(ModerationAlert {
        target_type: "LETTER".into(),
        target_id: "l1".into(),
        risk_level: RiskLevel::High,
        action: "SAFETY_ROUTED".into(),
        at: chrono::Utc::now(),
        masking_pending: None,
    })
}

#[tokio::test]
async fn a_crisis_reaches_a_closed_console_and_only_its_browser_can_read_it() {
    let service = service_answering(201).await;
    for app in TestApp::engines().await {
        start_watching(&app);
        let (_, token) = staff_member(&app, "mina").await;
        let phone = Browser::new(
            if app.state.storage.kind().as_str() == "postgres" {
                "p"
            } else {
                "e"
            },
            &service,
        );
        let subscribed = phone.subscribe(&app, &token).await;
        subscribed.assert_status(200);
        assert_eq!(subscribed.json()["browsers"], 1);
        assert!(
            !subscribed.text().contains("/send/"),
            "the address is not repeated"
        );
        let public_key = subscribed.json()["publicKey"].clone();

        // Hours later the session is over; the alerts are not.
        app.advance(chrono::Duration::hours(13));
        let writer = app.onboard().await;
        let letter = submitted_letter(&app, &writer, CRISIS).await;
        let (message, notice) = phone.read(&service).await;
        assert_eq!(notice["title"], i18n::t("ko_KR", "admin.alertNotifyTitle"));
        assert_eq!(notice["url"], format!("/admin/letters/{letter}"));
        assert_eq!(notice["tag"], format!("hz-alert-LETTER-{letter}"));
        let shown = notice.to_string();
        assert!(!shown.contains("live any longer") && !shown.contains(&writer.id));

        // What the push service in between gets to see.
        let header = |name: &str| message.headers.get(name).unwrap().to_str().unwrap();
        assert_eq!(header("content-encoding"), "aes128gcm");
        assert_eq!((header("ttl"), header("urgency")), ("43200", "high"));
        let authorization = header("authorization");
        assert!(authorization.starts_with("vapid t=ey"), "{authorization}");
        assert!(authorization.ends_with(&format!(", k={}", public_key.as_str().unwrap())));
        assert!(!String::from_utf8_lossy(&message.body).contains("admin"));

        // At rest the address is sealed, and it counts as delivered.
        let stored = app.storage().list_staff_push_recipients().await.unwrap();
        assert!(
            stored
                .iter()
                .all(|r| !r.sealed.contains("/send/") && r.sealed.starts_with("enc:v1:"))
        );
        app.close().await;
    }
}

#[tokio::test]
async fn a_subscription_ends_with_its_browser_and_with_the_sign_in_of_its_account() {
    for app in TestApp::engines().await {
        let service = service_answering(201).await;
        let (account, token) = staff_member(&app, "mina").await;
        let (first, second) = (
            Browser::new("first", &service),
            Browser::new("second", &service),
        );
        for browser in [&first, &first, &second] {
            browser.subscribe(&app, &token).await.assert_status(200);
        }
        assert_eq!(
            browsers(&app, &token).await,
            2,
            "the same browser counts once"
        );
        assert_eq!(
            test_message(&app, &token).await,
            json!({"sent": 2, "failures": []})
        );

        // Switched off in one of them.
        let remove = |body: Value| {
            app.post(&format!("{PUSH}/remove"))
                .staff(&token)
                .json(&body)
                .send()
        };
        let left = remove(json!({"endpoint": second.endpoint})).await;
        assert_eq!(left.json()["browsers"], 1);

        // The push service says that the other one is gone for good.
        service.reset().await;
        answer(&service, "", 410).await;
        assert_eq!(
            test_message(&app, &token).await,
            json!({"sent": 0, "failures": ["GONE"]})
        );
        assert_eq!(browsers(&app, &token).await, 0);

        // Trouble at the push service: three tries, and the browser stays.
        service.reset().await;
        answer(&service, "", 503).await;
        first.subscribe(&app, &token).await.assert_status(200);
        assert_eq!(
            test_message(&app, &token).await,
            json!({"sent": 0, "failures": ["HTTP_503"]})
        );
        assert_eq!(first.received(&service).await.len(), 3);
        // Refused for good: once is enough.
        service.reset().await;
        answer(&service, "", 403).await;
        assert_eq!(
            test_message(&app, &token).await,
            json!({"sent": 0, "failures": ["HTTP_403"]})
        );
        assert_eq!(first.received(&service).await.len(), 1);
        assert_eq!(browsers(&app, &token).await, 1);

        // Every browser of the account at once.
        second.subscribe(&app, &token).await.assert_status(200);
        assert_eq!(remove(json!({})).await.json()["browsers"], 0);

        // An account that is disabled hears nothing, whatever it had.
        service.reset().await;
        answer(&service, "", 201).await;
        start_watching(&app);
        let (_, other_token) = staff_member(&app, "jun").await;
        first.subscribe(&app, &token).await.assert_status(200);
        second
            .subscribe(&app, &other_token)
            .await
            .assert_status(200);
        let disabled = StaffAccountUpdate {
            status: Some(hz_core::StaffAccountStatus::Disabled),
            ..StaffAccountUpdate::default()
        };
        app.storage()
            .update_staff_account(&account.id, disabled, None, app.now())
            .await
            .unwrap();
        app.state.bus.publish(crisis_alert());
        let (_, notice) = second.read(&service).await;
        assert_eq!(notice["url"], "/admin/letters/l1");
        assert_eq!(first.received(&service).await.len(), 0);
        app.close().await;
    }
}

#[tokio::test]
async fn only_real_push_services_and_keys_are_taken() {
    let service = service_answering(201).await;
    let app = TestApp::builder()
        .config(|c| c.env = hz_server::config::HzEnv::Production)
        .build()
        .await;
    let (_, token) = staff_member(&app, "mina").await;
    let browser = Browser::new("b", &service);
    let subscribe = |change: Value| {
        let mut body = browser.subscription("ko_KR");
        for (key, value) in change.as_object().unwrap() {
            body[key] = value.clone();
        }
        app.post(PUSH).staff(&token).json(&body).send()
    };
    let refused = |field: &str, code: &str| vec![(field.to_owned(), code.to_owned())];
    let google = json!({"endpoint": "https://fcm.googleapis.com/fcm/send/x"});
    // In production not even this computer: nobody makes the server call an
    // address of their choice.
    let local = subscribe(json!({})).await;
    local.assert_status(422);
    assert_eq!(local.error_fields(), refused("endpoint", "push_service"));
    for (change, field, code) in [
        (json!({"p256dh": "AAAA"}), "p256dh", "key"),
        (json!({"auth": "AAAA"}), "auth", "key"),
        (json!({"locale": "fr_FR"}), "locale", "enum"),
    ] {
        let mut all = google.clone();
        all.as_object_mut()
            .unwrap()
            .extend(change.as_object().unwrap().clone());
        let answer = subscribe(all).await;
        answer.assert_status(422);
        assert_eq!(answer.error_fields(), refused(field, code));
    }
    subscribe(google).await.assert_status(200);
    app.get(PUSH).send().await.assert_status(401);
    app.close().await;
}

#[tokio::test]
async fn another_session_secret_means_another_key_and_no_browser() {
    let app = TestApp::new().await;
    let (_, token) = staff_member(&app, "mina").await;
    // What a server with another HZ_SESSION_SECRET left behind.
    app.storage()
        .put_staff_push_key("enc:v1:AAAA", None, app.now())
        .await
        .unwrap();
    let old = hz_storage::NewStaffPushSubscription {
        id: "a".repeat(64),
        account_id: app.dev_staff(StaffRole::Admin).id.clone(),
        sealed: "enc:v1:AAAA".into(),
        locale: "ko_KR".into(),
    };
    app.storage()
        .put_staff_push_subscription(old, 10, app.now())
        .await
        .unwrap();
    let state = app.get(PUSH).staff(&token).send().await;
    state.assert_status(200);
    let key = URL_SAFE_NO_PAD
        .decode(state.json()["publicKey"].as_str().unwrap())
        .unwrap();
    assert_eq!((key.len(), key[0]), (65, 4), "an uncompressed P-256 point");
    assert!(
        app.storage()
            .list_staff_push_recipients()
            .await
            .unwrap()
            .is_empty()
    );
    let again = app.get(PUSH).staff(&token).send().await.json();
    assert_eq!(
        again["publicKey"],
        state.json()["publicKey"],
        "and it stands"
    );
    app.close().await;
}
