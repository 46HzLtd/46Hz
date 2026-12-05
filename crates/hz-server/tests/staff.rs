//! Personal staff accounts end to end: sign-in with a passkey alone (one
//! answer for every refusal; origin, relying party, challenge, user
//! verification, signature and counter checked), the first passkey enrolled
//! once with the enrollment words an admin or the console issued (unknown
//! words count against nobody, expired words say so), the holder's own
//! passkeys (added after a fresh check, renamed, removed but never the last
//! one), admins listing and removing other accounts' passkeys and resetting
//! accounts, account management with its last-admin and self-change guards,
//! dead tokens the moment an account changes (REST, event streams, MCP),
//! re-issued tokens keeping their expiry, the acting account in every audit
//! row, development accounts in production, the login limiter, and the
//! `hz-server staff` command line.

mod flow;

use std::num::NonZeroU32;
use std::time::Duration as StdDuration;

use chrono::Duration;
use flow::*;
use hz_core::StaffRole;
use hz_core::passkey::testing::{SoftAuthenticator, client_data_json};
use hz_core::passkey::{CEREMONY_CREATE, CEREMONY_GET, base64url};
use hz_core::staff::{normalize_passphrase, passphrase_words};
use hz_server::config::{HzEnv, ServerConfig};
use hz_server::serve::{AiSource, StateOptions, build_state};
use hz_server::staff::StaffCrypto;
use hz_server::testing::{TEST_ORIGIN, TestApp, TestResponse, challenge_of};
use hz_storage::{
    NewStaffAccount, StaffAccount, StaffAccountUpdate, StaffPassphrase, StorageEngine,
};
use serde_json::{Value, json};

const WAIT: StdDuration = StdDuration::from_secs(5);
/// Enrollment words of the test accounts (normalized form).
const WORDS: &str = "amber falcon window";
const MCP: &str = "/api/v1/mcp";

async fn account(app: &TestApp, id: &str) -> StaffAccount {
    app.storage()
        .get_staff_account(id)
        .await
        .unwrap()
        .expect("the account exists")
}

fn token_of(res: &TestResponse) -> String {
    res.json()["staffToken"]
        .as_str()
        .unwrap_or_else(|| panic!("a staffToken for a native client: {}", res.text()))
        .to_owned()
}

async fn role_of(app: &TestApp, token: &str) -> Value {
    app.get("/api/v1/admin/session")
        .staff(token)
        .send()
        .await
        .json()["role"]
        .clone()
}

/// The account's events, oldest first.
async fn events(app: &TestApp, id: &str) -> Vec<String> {
    app.storage()
        .list_staff_account_events(id, 0)
        .await
        .unwrap()
        .into_iter()
        .rev()
        .map(|e| e.action.as_str().to_owned())
        .collect()
}

/// The words a response issued: three list words in their normalized form.
fn issued_words(body: &Value) -> String {
    let words = body["passphrase"]
        .as_str()
        .unwrap_or_else(|| panic!("issued words: {body}"))
        .to_owned();
    assert_eq!(
        normalize_passphrase(&words).as_deref(),
        Some(words.as_str())
    );
    let list = passphrase_words();
    let parts: Vec<&str> = words.split(' ').collect();
    assert_eq!(parts.len(), 3, "three words");
    for part in parts {
        assert!(list.binary_search(&part).is_ok(), "a list word");
        assert!((3..=8).contains(&part.len()));
    }
    words
}

async fn disable(app: &TestApp, account_id: &str) -> StaffAccount {
    app.storage()
        .update_staff_account(
            account_id,
            StaffAccountUpdate {
                status: Some(hz_core::StaffAccountStatus::Disabled),
                ..StaffAccountUpdate::default()
            },
            None,
            app.now(),
        )
        .await
        .unwrap()
}

/// An assertion of `key` over `challenge` at `origin`, as JSON.
fn assertion(key: &mut SoftAuthenticator, challenge: &[u8], origin: &str) -> Value {
    key.assert(challenge, origin).to_json()
}

/// SHA-256 of `text` (a relying party id hash).
fn sha256(text: &str) -> Vec<u8> {
    ring::digest::digest(&ring::digest::SHA256, text.as_bytes())
        .as_ref()
        .to_vec()
}

#[tokio::test]
async fn staff_sign_in_with_a_passkey_alone() {
    for app in TestApp::engines().await {
        let staff = app
            .create_staff("active.one", StaffRole::Moderator, WORDS)
            .await;
        let (enrolled, mut key) = app.enroll(WORDS).await;
        enrolled.assert_status(200);
        let (gone, mut gone_key) = app
            .staff_with_passkey("gone.one", StaffRole::Moderator)
            .await;
        disable(&app, &gone.id).await;

        // The options: a challenge, user verification, no account named.
        let options = app.post("/api/v1/admin/login/options").send().await;
        options.assert_status(200);
        assert_eq!(options.header("cache-control"), Some("no-store"));
        let body = options.json();
        assert_eq!(body["rpId"], "localhost");
        assert_eq!(body["userVerification"], "required");
        assert_eq!(body["allowCredentials"], json!([]));
        assert_eq!(body["timeout"], 300_000);
        assert_eq!(app.state.passkeys.used_count(), 1, "the enrollment's");

        // The passkey alone says who signs in.
        app.advance(Duration::minutes(1));
        let ok = app.passkey_login(&mut key).await;
        ok.assert_status(200);
        let body = ok.json();
        assert_eq!(body["role"], "MODERATOR");
        assert_eq!(body["account"]["id"], staff.id.as_str());
        assert_eq!(body["account"]["loginId"], "active.one");
        assert!(body["account"].get("totpEnabled").is_none());
        assert_eq!(role_of(&app, &token_of(&ok)).await, "MODERATOR");
        assert_eq!(
            account(&app, &staff.id).await.last_login_at,
            Some(app.now())
        );
        let stored = app.storage().list_staff_passkeys(&staff.id).await.unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].last_used_at, Some(app.now()));
        assert_eq!(stored[0].sign_count, key.sign_count);
        // Again (the counter moves on).
        app.passkey_login(&mut key).await.assert_status(200);

        // One answer for every refusal.
        let mut stranger = app.authenticator();
        stranger.register(&[1; 32], TEST_ORIGIN, b"nobody");
        for (res, why) in [
            (app.passkey_login(&mut stranger).await, "an unknown passkey"),
            (app.passkey_login(&mut gone_key).await, "a disabled account"),
        ] {
            res.assert_error(401, "INVALID_CREDENTIALS");
            assert!(res.set_cookie("46hz_admin").is_none(), "{why}");
        }

        // An outdated app or page still sends the words body, or the
        // passcode body of an even older one.
        let outdated = app
            .login_with(&json!({"passphrase": "local dev admin", "code": "123456"}))
            .await;
        outdated.assert_error(422, "CLIENT_UPDATE_REQUIRED");
        assert!(
            outdated.json()["error"]["message"]
                .as_str()
                .is_some_and(|m| !m.is_empty() && !m.starts_with("error.")),
            "{}",
            outdated.text()
        );
        app.login_with(&json!({"passphrase": WORDS}))
            .await
            .assert_error(422, "CLIENT_UPDATE_REQUIRED");
        app.login_with(&json!({"passcode": "local-admin"}))
            .await
            .assert_error(401, "INVALID_PASSCODE");
        for (body, expected) in [
            (json!({}), field("credential", "type")),
            (json!({"credential": 7}), field("credential", "type")),
            (json!({"credential": {}}), field("credential", "invalid")),
            (
                json!({"credential": {"rawId": "AAAA", "response": {"clientDataJSON": "e30"}}}),
                field("credential", "invalid"),
            ),
        ] {
            let res = app.login_with(&body).await;
            res.assert_error(422, "VALIDATION_FAILED");
            assert_eq!(fields(&res), vec![expected], "{body}");
        }
        app.close().await;
    }
}

/// Every check of an assertion, through the route: each refusal is the same
/// `INVALID_CREDENTIALS` and changes nothing stored.
#[tokio::test]
async fn passkey_assertions_are_checked_end_to_end() {
    for app in TestApp::engines().await {
        let (staff, mut key) = app
            .staff_with_passkey("checked.one", StaffRole::Moderator)
            .await;
        app.passkey_login(&mut key).await.assert_status(200);
        let before = app.storage().list_staff_passkeys(&staff.id).await.unwrap();
        let login = |credential: Value| {
            let app = &app;
            async move { app.login_with(&json!({ "credential": credential })).await }
        };

        // Another origin, another relying party, a cross-origin frame.
        let challenge = app.login_challenge().await;
        login(assertion(&mut key, &challenge, "https://evil.example"))
            .await
            .assert_error(401, "INVALID_CREDENTIALS");
        let challenge = app.login_challenge().await;
        let mut foreign_rp = key.authenticator_data(false);
        foreign_rp[..32].copy_from_slice(&sha256("evil.example"));
        let cdj = client_data_json(CEREMONY_GET, &challenge, TEST_ORIGIN);
        login(key.signed_assertion(cdj, foreign_rp).to_json())
            .await
            .assert_error(401, "INVALID_CREDENTIALS");
        let challenge = app.login_challenge().await;
        let framed = serde_json::to_vec(&json!({
            "type": CEREMONY_GET,
            "challenge": base64url(&challenge),
            "origin": TEST_ORIGIN,
            "crossOrigin": true,
        }))
        .unwrap();
        login(
            key.signed_assertion(framed, key.authenticator_data(false))
                .to_json(),
        )
        .await
        .assert_error(401, "INVALID_CREDENTIALS");

        // A registration's client data, an enrollment's challenge, a
        // challenge this server never signed.
        let challenge = app.login_challenge().await;
        let created = client_data_json(CEREMONY_CREATE, &challenge, TEST_ORIGIN);
        login(
            key.signed_assertion(created, key.authenticator_data(false))
                .to_json(),
        )
        .await
        .assert_error(401, "INVALID_CREDENTIALS");
        let words = app
            .create_staff("enrolling", StaffRole::Moderator, WORDS)
            .await;
        let enroll_challenge = challenge_of(&app.enroll_options(WORDS).await.json());
        login(assertion(&mut key, &enroll_challenge, TEST_ORIGIN))
            .await
            .assert_error(401, "INVALID_CREDENTIALS");
        assert!(account(&app, &words.id).await.has_passphrase());
        login(assertion(&mut key, &[9u8; 57], TEST_ORIGIN))
            .await
            .assert_error(401, "INVALID_CREDENTIALS");

        // A challenge answers once, and only for five minutes.
        let challenge = app.login_challenge().await;
        login(assertion(&mut key, &challenge, TEST_ORIGIN))
            .await
            .assert_status(200);
        login(assertion(&mut key, &challenge, TEST_ORIGIN))
            .await
            .assert_error(401, "INVALID_CREDENTIALS");
        // A refused ceremony does not consume its challenge.
        let used_before = app.state.passkeys.used_count();
        let challenge = app.login_challenge().await;
        login(assertion(&mut key, &challenge, "https://evil.example"))
            .await
            .assert_error(401, "INVALID_CREDENTIALS");
        assert_eq!(app.state.passkeys.used_count(), used_before);
        login(assertion(&mut key, &challenge, TEST_ORIGIN))
            .await
            .assert_status(200);
        assert_eq!(app.state.passkeys.used_count(), used_before + 1);
        let challenge = app.login_challenge().await;
        app.advance(Duration::minutes(5));
        login(assertion(&mut key, &challenge, TEST_ORIGIN))
            .await
            .assert_error(401, "INVALID_CREDENTIALS");

        // User presence and verification are required.
        for (present, verified) in [(true, false), (false, true)] {
            key.user_present = present;
            key.user_verified = verified;
            let challenge = app.login_challenge().await;
            login(assertion(&mut key, &challenge, TEST_ORIGIN))
                .await
                .assert_error(401, "INVALID_CREDENTIALS");
        }
        key.user_present = true;
        key.user_verified = true;

        // A broken signature, another account's user handle.
        let challenge = app.login_challenge().await;
        let mut broken = key.assert(&challenge, TEST_ORIGIN);
        let last = broken.signature.len() - 1;
        broken.signature[last] ^= 0x01;
        login(broken.to_json())
            .await
            .assert_error(401, "INVALID_CREDENTIALS");
        let challenge = app.login_challenge().await;
        let mut handle = key.assert(&challenge, TEST_ORIGIN);
        handle.user_handle = Some(b"someone-else".to_vec());
        login(handle.to_json())
            .await
            .assert_error(401, "INVALID_CREDENTIALS");

        // A counter that went backwards (a cloned authenticator?) is
        // refused; nothing is written back.
        let stored = app.storage().list_staff_passkeys(&staff.id).await.unwrap();
        assert!(stored[0].sign_count >= 2, "{:?}", stored[0]);
        key.sign_count = 1;
        key.counter_step = 0;
        let challenge = app.login_challenge().await;
        login(assertion(&mut key, &challenge, TEST_ORIGIN))
            .await
            .assert_error(401, "INVALID_CREDENTIALS");
        let after = app.storage().list_staff_passkeys(&staff.id).await.unwrap();
        assert_eq!(after[0].sign_count, stored[0].sign_count);
        assert_eq!(after[0].last_used_at, stored[0].last_used_at);
        assert!(stored[0].sign_count > before[0].sign_count);
        app.close().await;
    }
}

/// Synced passkeys (iCloud, Google, 1Password) never count: 0 is accepted
/// every time, and EdDSA keys work like ES256 ones.
#[tokio::test]
async fn synced_and_eddsa_passkeys_sign_in() {
    for app in TestApp::engines().await {
        let staff = app
            .create_staff("synced.one", StaffRole::Admin, WORDS)
            .await;
        let mut synced = SoftAuthenticator::ed25519("localhost").synced();
        app.enroll_with(WORDS, &mut synced).await.assert_status(200);
        for _ in 0..3 {
            app.passkey_login(&mut synced).await.assert_status(200);
        }
        let stored = app.storage().list_staff_passkeys(&staff.id).await.unwrap();
        assert_eq!(stored[0].sign_count, 0);
        assert_eq!(stored[0].alg, -8);
        assert!(stored[0].backup_eligible && stored[0].backup_state);
        let token = token_of(&app.passkey_login(&mut synced).await);
        let listed = app
            .get("/api/v1/admin/account/passkeys")
            .staff(&token)
            .send()
            .await
            .json();
        assert_eq!(listed["items"][0]["backedUp"], true);
        // A synced passkey that stops claiming backup eligibility is refused.
        synced.backup_eligible = false;
        synced.backup_state = false;
        app.passkey_login(&mut synced)
            .await
            .assert_error(401, "INVALID_CREDENTIALS");
        app.close().await;
    }
}

#[tokio::test]
async fn forged_assertions_user_handle_counters_and_restart_rules() {
    for mut app in TestApp::engines().await {
        let (staff, mut key) = app
            .staff_with_passkey("strict.one", StaffRole::Moderator)
            .await;
        let (disabled, mut disabled_key) = app
            .staff_with_passkey("disabled.one", StaffRole::Moderator)
            .await;
        disable(&app, &disabled.id).await;
        let mut stranger = app.authenticator();
        stranger.register(&[1; 32], TEST_ORIGIN, b"nobody");

        // (a) Forged login assertions never consume nonces or grow used_count().
        assert_eq!(app.state.passkeys.used_count(), 0);
        let challenge = app.login_challenge().await;
        let mut tampered = key.assert(&challenge, TEST_ORIGIN);
        let last = tampered.signature.len() - 1;
        tampered.signature[last] ^= 0x01;
        for forged in [
            assertion(&mut stranger, &challenge, TEST_ORIGIN),
            tampered.to_json(),
            assertion(&mut key, &challenge, "https://evil.example"),
            assertion(&mut disabled_key, &challenge, TEST_ORIGIN),
        ] {
            app.login_with(&json!({ "credential": forged }))
                .await
                .assert_error(401, "INVALID_CREDENTIALS");
            assert_eq!(app.state.passkeys.used_count(), 0);
        }
        // None of the refused attempts consumed the challenge, so one valid
        // assertion with it still succeeds, while a replay is refused.
        app.login_with(&json!({ "credential": assertion(&mut key, &challenge, TEST_ORIGIN) }))
            .await
            .assert_status(200);
        assert_eq!(app.state.passkeys.used_count(), 1);
        app.login_with(&json!({ "credential": assertion(&mut key, &challenge, TEST_ORIGIN) }))
            .await
            .assert_error(401, "INVALID_CREDENTIALS");

        // (c) Stored counter is now non-zero: equal non-zero and 0 after
        // non-zero are both refused without touching stored state or used_count().
        let stored_before = app.storage().list_staff_passkeys(&staff.id).await.unwrap();
        let current = stored_before[0].sign_count;
        assert!(current >= 2, "{:?}", stored_before[0]);
        let used_before = app.state.passkeys.used_count();
        for rejected_count in [current, 0] {
            key.sign_count = rejected_count;
            key.counter_step = 0;
            app.passkey_login(&mut key)
                .await
                .assert_error(401, "INVALID_CREDENTIALS");
            assert_eq!(app.state.passkeys.used_count(), used_before);
            let stored_after = app.storage().list_staff_passkeys(&staff.id).await.unwrap();
            assert_eq!(stored_after[0].sign_count, current);
            assert_eq!(stored_after[0].last_used_at, stored_before[0].last_used_at);
        }
        // Strictly advancing succeeds.
        key.sign_count = current;
        key.counter_step = 1;
        let ok = app.passkey_login(&mut key).await;
        ok.assert_status(200);
        let token = token_of(&ok);
        assert_eq!(
            app.storage().list_staff_passkeys(&staff.id).await.unwrap()[0].sign_count,
            current + 1
        );

        // (b) Login requires userHandle; add-passkey step-up allows omitting it.
        let used_before = app.state.passkeys.used_count();
        let login_challenge = app.login_challenge().await;
        let mut no_handle = key.assert(&login_challenge, TEST_ORIGIN);
        no_handle.user_handle = None;
        app.login_with(&json!({ "credential": no_handle.to_json() }))
            .await
            .assert_error(401, "INVALID_CREDENTIALS");
        assert_eq!(app.state.passkeys.used_count(), used_before);

        let options = app
            .post("/api/v1/admin/account/passkeys/options")
            .staff(&token)
            .send()
            .await
            .json();
        let add_challenge = challenge_of(&options["creation"]);
        let mut step_up = key.assert(&add_challenge, TEST_ORIGIN);
        step_up.user_handle = None;
        let mut second = app.authenticator();
        let handle = staff.webauthn_user_handle.as_bytes().to_vec();
        app.post("/api/v1/admin/account/passkeys")
            .ip(&app.next_ip())
            .header("x-hz-client", "maui")
            .staff(&token)
            .json(&json!({
                "stepUp": step_up.to_json(),
                "credential": second.register(&add_challenge, TEST_ORIGIN, &handle).to_json(),
                "nickname": "No handle step-up",
            }))
            .send()
            .await
            .assert_status(201);
        assert_eq!(account(&app, &staff.id).await.passkeys, 2);

        // Challenges do not survive a process restart even with the same secret.
        let pre_restart = app.login_challenge().await;
        app.restart().await;
        assert_eq!(app.state.passkeys.used_count(), 0);
        app.login_with(&json!({ "credential": assertion(&mut key, &pre_restart, TEST_ORIGIN) }))
            .await
            .assert_error(401, "INVALID_CREDENTIALS");
        app.passkey_login(&mut key).await.assert_status(200);
        app.close().await;
    }
}

#[tokio::test]
async fn enrollment_words_enroll_one_passkey_once() {
    for app in TestApp::engines().await {
        let staff = app
            .create_staff("new.one", StaffRole::Moderator, WORDS)
            .await;
        assert!(staff.enrollment_pending() && staff.enrollment_open(app.now()));

        // The options name the account the words belong to.
        let options = app.enroll_options(WORDS).await;
        options.assert_status(200);
        assert_eq!(options.header("cache-control"), Some("no-store"));
        let body = options.json();
        assert_eq!(body["rp"], json!({"id": "localhost", "name": "46Hz"}));
        assert_eq!(
            body["user"],
            json!({
                "id": base64url(staff.webauthn_user_handle.as_bytes()),
                "name": "new.one",
                "displayName": "new.one (test)",
            })
        );
        assert_eq!(
            body["pubKeyCredParams"],
            json!([
                {"type": "public-key", "alg": -7},
                {"type": "public-key", "alg": -8},
                {"type": "public-key", "alg": -257},
            ])
        );
        assert_eq!(body["excludeCredentials"], json!([]));
        assert_eq!(
            body["authenticatorSelection"],
            json!({"residentKey": "required", "requireResidentKey": true, "userVerification": "required"})
        );
        assert_eq!(body["attestation"], "none");
        // Case and separators do not matter.
        for typed in [
            "  Amber   FALCON\twindow ",
            "amber-falcon-window",
            "Amber, falcon, window.",
        ] {
            app.enroll_options(typed).await.assert_status(200);
        }

        // Refusals before anything is stored.
        let words_of =
            |words: &str, credential: Value| json!({"passphrase": words, "credential": credential});
        let enroll = |body: Value| {
            let app = &app;
            async move {
                app.post("/api/v1/admin/enroll")
                    .ip(&app.next_ip())
                    .header("x-hz-client", "maui")
                    .json(&body)
                    .send()
                    .await
            }
        };
        let challenge = challenge_of(&app.enroll_options(WORDS).await.json());
        let handle = staff.webauthn_user_handle.as_bytes().to_vec();
        let mut key = app.authenticator();
        for (credential, why) in [
            (
                key.register(&challenge, "https://evil.example", &handle)
                    .to_json(),
                "another origin",
            ),
            (
                key.register(&app.login_challenge().await, TEST_ORIGIN, &handle)
                    .to_json(),
                "a sign-in challenge",
            ),
            (
                key.register(&[3u8; 57], TEST_ORIGIN, &handle).to_json(),
                "a challenge this server never signed",
            ),
        ] {
            enroll(words_of(WORDS, credential))
                .await
                .assert_error(400, "PASSKEY_REFUSED");
            assert!(
                app.storage()
                    .list_staff_passkeys(&staff.id)
                    .await
                    .unwrap()
                    .is_empty(),
                "{why}"
            );
        }
        let mut unverified = app.authenticator();
        unverified.user_verified = false;
        let challenge = challenge_of(&app.enroll_options(WORDS).await.json());
        enroll(words_of(
            WORDS,
            unverified
                .register(&challenge, TEST_ORIGIN, &handle)
                .to_json(),
        ))
        .await
        .assert_error(400, "PASSKEY_REFUSED");
        // Another account's challenge.
        app.create_staff("other.one", StaffRole::Moderator, "other falcon window")
            .await;
        let theirs = challenge_of(&app.enroll_options("other falcon window").await.json());
        enroll(words_of(
            WORDS,
            key.register(&theirs, TEST_ORIGIN, &handle).to_json(),
        ))
        .await
        .assert_error(400, "PASSKEY_REFUSED");
        // Bad input.
        for (body, expected) in [
            (
                json!({}),
                vec![field("passphrase", "type"), field("credential", "type")],
            ),
            (
                json!({"passphrase": WORDS, "credential": {"id": 1}}),
                vec![field("credential", "invalid")],
            ),
            (
                json!({"passphrase": WORDS, "credential": key.register(&theirs, TEST_ORIGIN, &handle).to_json(), "nickname": "x".repeat(41)}),
                vec![field("nickname", "length_1_40")],
            ),
        ] {
            let res = enroll(body).await;
            res.assert_error(422, "VALIDATION_FAILED");
            assert_eq!(fields(&res), expected);
        }
        let bad_options = app
            .post("/api/v1/admin/enroll/options")
            .ip(&app.next_ip())
            .json(&json!({"passphrase": 7}))
            .send()
            .await;
        bad_options.assert_error(422, "VALIDATION_FAILED");
        assert_eq!(fields(&bad_options), vec![field("passphrase", "type")]);
        assert_eq!(events(&app, &staff.id).await, ["CREATED"]);

        // The enrollment: the passkey, the words used up, a sign-in.
        app.advance(Duration::minutes(1));
        let challenge = challenge_of(&app.enroll_options(WORDS).await.json());
        let registered = key.register(&challenge, TEST_ORIGIN, &handle).to_json();
        let ok = enroll(json!({"passphrase": " AMBER falcon-window ", "credential": registered, "nickname": " Laptop "})).await;
        ok.assert_status(200);
        assert_eq!(ok.json()["role"], "MODERATOR");
        assert_eq!(ok.json()["account"]["loginId"], "new.one");
        assert!(ok.set_cookie("46hz_admin").is_some());
        let token = token_of(&ok);
        assert_eq!(role_of(&app, &token).await, "MODERATOR");
        let after = account(&app, &staff.id).await;
        assert!(!after.has_passphrase(), "the words are used up");
        assert_eq!(after.passkeys, 1);
        assert_eq!(after.last_login_at, Some(app.now()));
        assert_eq!(after.credential_version, staff.credential_version);
        let stored = app.storage().list_staff_passkeys(&staff.id).await.unwrap();
        assert_eq!(stored[0].nickname, "Laptop");
        assert_eq!(stored[0].credential_id, key.credential_id());
        assert_eq!(events(&app, &staff.id).await, ["CREATED", "ENROLLED"]);
        // The same words never enroll again, also not with the challenge of
        // options asked for before.
        app.enroll_options(WORDS)
            .await
            .assert_error(401, "INVALID_CREDENTIALS");
        let (again, _) = app.enroll("other falcon window").await;
        again.assert_status(200);
        let reused = enroll(words_of(
            WORDS,
            app.authenticator()
                .register(&challenge, TEST_ORIGIN, &handle)
                .to_json(),
        ))
        .await;
        reused.assert_error(401, "INVALID_CREDENTIALS");
        // The passkey signs in.
        app.passkey_login(&mut key).await.assert_status(200);
        app.close().await;
    }
}

/// There is no login id, so a stranger cannot aim at an account: words that
/// find nobody count against nobody. Expired words say so; a disabled
/// account answers like unknown words.
#[tokio::test]
async fn enrollment_refusals_reveal_nothing_and_expired_words_say_so() {
    for app in TestApp::engines().await {
        let staff = app
            .create_staff("quiet.one", StaffRole::Moderator, WORDS)
            .await;
        for (typed, why) in [
            ("amber falcon winter", "unknown words"),
            ("amber falcon", "two words"),
            ("amber falcon window pane", "four words"),
            ("amber falcon w1ndow", "not letters"),
            ("quiet.one", "a login id is not a credential"),
            ("", "nothing"),
        ] {
            let res = app.enroll_options(typed).await;
            assert_eq!(res.status, 401, "{why}");
            assert_eq!(
                res.error_code().as_deref(),
                Some("INVALID_CREDENTIALS"),
                "{why}"
            );
        }
        assert_eq!(events(&app, &staff.id).await, ["CREATED"]);
        app.enroll_options(WORDS).await.assert_status(200);

        // Disabled: like unknown words.
        let gone = app
            .create_staff("gone.one", StaffRole::Moderator, "gone falcon window")
            .await;
        disable(&app, &gone.id).await;
        app.enroll_options("gone falcon window")
            .await
            .assert_error(401, "INVALID_CREDENTIALS");

        // Expired after staffEnrollmentDays (7 by default).
        let expires = staff.enrollment_expires_at.unwrap();
        assert_eq!(expires, app.now() + Duration::days(7));
        app.advance(Duration::days(7));
        app.enroll_options(WORDS)
            .await
            .assert_error(401, "ENROLLMENT_EXPIRED");
        let summary = app.get("/api/v1/admin/staff").admin().send().await.json()["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["loginId"] == "quiet.one")
            .unwrap()
            .clone();
        assert_eq!(summary["needsReset"], true);
        assert_eq!(summary["enrollmentPending"], true);
        assert_eq!(summary["passkeys"], 0);
        app.close().await;
    }
}

/// An account whose digest was stored at another iteration count (the cost
/// was raised since) still enrolls.
#[tokio::test]
async fn words_stored_at_another_cost_still_enroll() {
    for app in TestApp::engines().await {
        let crypto = &app.state.staff_crypto;
        let configured = app.state.config.staff_passphrase_iterations;
        let older = NonZeroU32::new(500).unwrap();
        assert_ne!(older, configured);
        let staff = app
            .storage()
            .create_staff_account(
                NewStaffAccount {
                    login_id: "old.cost".into(),
                    display_name: "Old cost".into(),
                    role: StaffRole::Moderator,
                    passphrase: StaffPassphrase {
                        digest: crypto.digest_at(WORDS, older),
                        iterations: older.get(),
                    },
                    enrollment_expires_at: app.now() + Duration::days(7),
                    dev_seeded: false,
                },
                None,
                app.now(),
            )
            .await
            .unwrap();
        app.enroll_options("amber falcon winter")
            .await
            .assert_error(401, "INVALID_CREDENTIALS");
        let (ok, mut key) = app.enroll(WORDS).await;
        ok.assert_status(200);
        assert_eq!(ok.json()["account"]["loginId"], "old.cost");
        assert!(!account(&app, &staff.id).await.has_passphrase());
        app.passkey_login(&mut key).await.assert_status(200);
        app.close().await;
    }
}

#[tokio::test]
async fn holders_add_rename_and_remove_their_passkeys() {
    for app in TestApp::engines_with(|b| b.settings(|s| s.staff_passkeys_max = 3)).await {
        let staff = app
            .create_staff("self.serve", StaffRole::Moderator, WORDS)
            .await;
        let (enrolled, mut first) = app.enroll(WORDS).await;
        enrolled.assert_status(200);
        let signed_in = app.passkey_login(&mut first).await;
        let expires_at = signed_in.json()["expiresAt"].clone();
        let token = token_of(&signed_in);
        let other = token_of(&app.passkey_login(&mut first).await);
        let me = app.get("/api/v1/admin/account").staff(&token).send().await;
        me.assert_status(200);
        assert_eq!(me.json()["account"]["loginId"], "self.serve");
        assert_eq!(me.json()["passkeys"], 1);
        assert!(me.json().get("totpPending").is_none());
        assert_eq!(me.json()["sessionExpiresAt"], expires_at);

        let listed = app
            .get("/api/v1/admin/account/passkeys")
            .staff(&token)
            .send()
            .await;
        listed.assert_status(200);
        let listed = listed.json();
        assert_eq!(listed["items"].as_array().unwrap().len(), 1);
        assert_eq!(
            listed["limits"],
            json!({"nickname": {"min": 1, "max": 40}, "max": 3})
        );
        let first_id = listed["items"][0]["id"].as_str().unwrap().to_owned();
        assert!(
            !listed
                .to_string()
                .contains(&base64url(first.credential_id()))
        );

        // Adding takes the options, a fresh check and the new passkey.
        let add_options = || {
            let app = &app;
            let token = token.clone();
            async move {
                app.post("/api/v1/admin/account/passkeys/options")
                    .staff(&token)
                    .send()
                    .await
            }
        };
        let add = |body: Value| {
            let app = &app;
            let token = token.clone();
            async move {
                app.post("/api/v1/admin/account/passkeys")
                    .ip(&app.next_ip())
                    .header("x-hz-client", "maui")
                    .staff(&token)
                    .json(&body)
                    .send()
                    .await
            }
        };
        let options = add_options().await;
        options.assert_status(200);
        assert_eq!(options.header("cache-control"), Some("no-store"));
        let options = options.json();
        let listed_id = json!([{"type": "public-key", "id": base64url(first.credential_id())}]);
        assert_eq!(options["stepUp"]["allowCredentials"], listed_id);
        assert_eq!(options["creation"]["excludeCredentials"], listed_id);
        assert_eq!(
            options["stepUp"]["challenge"],
            options["creation"]["challenge"]
        );
        let challenge = challenge_of(&options["creation"]);
        let handle = staff.webauthn_user_handle.as_bytes().to_vec();
        let mut second = app.authenticator();
        // Without a fresh check, with another account's passkey, with an
        // assertion of another challenge: refused.
        let registration = second.register(&challenge, TEST_ORIGIN, &handle).to_json();
        let missing = add(json!({"credential": registration})).await;
        missing.assert_error(422, "VALIDATION_FAILED");
        assert_eq!(fields(&missing), vec![field("stepUp", "type")]);
        let (_, mut theirs) = app
            .staff_with_passkey("someone.else", StaffRole::Moderator)
            .await;
        add(json!({
            "stepUp": assertion(&mut theirs, &challenge, TEST_ORIGIN),
            "credential": registration,
        }))
        .await
        .assert_error(400, "PASSKEY_REFUSED");
        let challenge = challenge_of(&add_options().await.json()["creation"]);
        let registration = second.register(&challenge, TEST_ORIGIN, &handle).to_json();
        add(json!({
            "stepUp": assertion(&mut first, &app.login_challenge().await, TEST_ORIGIN),
            "credential": registration,
        }))
        .await
        .assert_error(400, "PASSKEY_REFUSED");
        assert_eq!(account(&app, &staff.id).await.passkeys, 1);

        let challenge = challenge_of(&add_options().await.json()["creation"]);
        let added = add(json!({
            "stepUp": assertion(&mut first, &challenge, TEST_ORIGIN),
            "credential": second.register(&challenge, TEST_ORIGIN, &handle).to_json(),
        }))
        .await;
        added.assert_status(201);
        let second_id = added.json()["id"].as_str().unwrap().to_owned();
        assert!(!added.json()["nickname"].as_str().unwrap().is_empty());
        assert_eq!(added.json()["lastUsedAt"], Value::Null);
        assert_eq!(
            role_of(&app, &token).await,
            "MODERATOR",
            "adding ends nothing"
        );
        assert_eq!(role_of(&app, &other).await, "MODERATOR");
        app.passkey_login(&mut second).await.assert_status(200);
        // The same passkey twice, a credential id that is not the one
        // registered, or past the limit.
        let challenge = challenge_of(&add_options().await.json()["creation"]);
        add(json!({
            "stepUp": assertion(&mut first, &challenge, TEST_ORIGIN),
            "credential": second.register(&challenge, TEST_ORIGIN, &handle).to_json(),
        }))
        .await
        .assert_error(409, "CONFLICT");
        let challenge = challenge_of(&add_options().await.json()["creation"]);
        let mut swapped = app
            .authenticator()
            .register(&challenge, TEST_ORIGIN, &handle)
            .to_json();
        let existing = base64url(second.credential_id());
        swapped["id"] = json!(existing);
        swapped["rawId"] = json!(existing);
        add(json!({
            "stepUp": assertion(&mut first, &challenge, TEST_ORIGIN),
            "credential": swapped,
        }))
        .await
        .assert_error(400, "PASSKEY_REFUSED");
        assert_eq!(account(&app, &staff.id).await.passkeys, 2);
        let challenge = challenge_of(&add_options().await.json()["creation"]);
        let mut third = app.authenticator();
        add(json!({
            "stepUp": assertion(&mut second, &challenge, TEST_ORIGIN),
            "credential": third.register(&challenge, TEST_ORIGIN, &handle).to_json(),
            "nickname": "Phone",
        }))
        .await
        .assert_status(201);
        add_options()
            .await
            .assert_error(409, "PASSKEY_LIMIT_REACHED");

        // Renaming.
        let rename = |id: &str, body: Value| {
            let request = app
                .patch(&format!("/api/v1/admin/account/passkeys/{id}"))
                .staff(&token)
                .json(&body);
            async move { request.send().await }
        };
        let renamed = rename(&second_id, json!({"nickname": "  Work laptop "})).await;
        renamed.assert_status(200);
        assert_eq!(renamed.json()["nickname"], "Work laptop");
        for (body, code) in [
            (json!({}), "type"),
            (json!({"nickname": " "}), "length_1_40"),
            (json!({"nickname": "bad\u{7}name"}), "control_chars"),
        ] {
            let res = rename(&second_id, body).await;
            res.assert_error(422, "VALIDATION_FAILED");
            assert_eq!(fields(&res), vec![field("nickname", code)]);
        }
        let theirs_id = app
            .storage()
            .find_staff_passkey(theirs.credential_id())
            .await
            .unwrap()
            .unwrap()
            .0
            .id;
        rename(&theirs_id, json!({"nickname": "Mine now"}))
            .await
            .assert_error(404, "NOT_FOUND");

        // Removing one ends every other session; the caller continues with
        // a fresh token that keeps its expiry.
        app.advance(Duration::hours(1));
        let remove = |token: &str, id: &str| {
            let request = app
                .delete(&format!("/api/v1/admin/account/passkeys/{id}"))
                .header("x-hz-client", "maui")
                .staff(token);
            async move { request.send().await }
        };
        remove(&token, &theirs_id)
            .await
            .assert_error(404, "NOT_FOUND");
        let removed = remove(&token, &first_id).await;
        removed.assert_status(200);
        assert_eq!(removed.json()["expiresAt"], expires_at);
        assert!(removed.set_cookie("46hz_admin").is_some());
        let renewed = token_of(&removed);
        assert_eq!(role_of(&app, &token).await, Value::Null);
        assert_eq!(role_of(&app, &other).await, Value::Null);
        assert_eq!(role_of(&app, &renewed).await, "MODERATOR");
        app.passkey_login(&mut first)
            .await
            .assert_error(401, "INVALID_CREDENTIALS");
        // Never the last one.
        let rest: Vec<String> = app
            .storage()
            .list_staff_passkeys(&staff.id)
            .await
            .unwrap()
            .into_iter()
            .map(|p| p.id)
            .collect();
        assert_eq!(rest.len(), 2);
        let renewed = token_of(&remove(&renewed, &rest[0]).await);
        remove(&renewed, &rest[1])
            .await
            .assert_error(409, "LAST_PASSKEY");
        assert_eq!(role_of(&app, &renewed).await, "MODERATOR");
        assert_eq!(
            events(&app, &staff.id).await,
            [
                "CREATED",
                "ENROLLED",
                "PASSKEY_ADDED",
                "PASSKEY_ADDED",
                "PASSKEY_RENAMED",
                "PASSKEY_REMOVED",
                "PASSKEY_REMOVED"
            ]
        );
        app.close().await;
    }
}

#[tokio::test]
async fn stale_version_on_own_passkey_delete_returns_unauthenticated() {
    async fn add_key(
        app: &TestApp,
        token: &str,
        handle: &[u8],
        first: &mut SoftAuthenticator,
        nickname: &str,
    ) -> String {
        let options = app
            .post("/api/v1/admin/account/passkeys/options")
            .staff(token)
            .send()
            .await
            .json();
        let challenge = challenge_of(&options["creation"]);
        let mut key = app.authenticator();
        let res = app
            .post("/api/v1/admin/account/passkeys")
            .ip(&app.next_ip())
            .header("x-hz-client", "maui")
            .staff(token)
            .json(&json!({
                "stepUp": assertion(first, &challenge, TEST_ORIGIN),
                "credential": key.register(&challenge, TEST_ORIGIN, handle).to_json(),
                "nickname": nickname,
            }))
            .send()
            .await;
        res.assert_status(201);
        res.json()["id"].as_str().unwrap().to_owned()
    }

    for app in TestApp::engines().await {
        let (staff, mut first) = app
            .staff_with_passkey("stale.del", StaffRole::Moderator)
            .await;
        let stale_token = token_of(&app.passkey_login(&mut first).await);
        let handle = staff.webauthn_user_handle.as_bytes();
        let second_id = add_key(&app, &stale_token, handle, &mut first, "Second").await;
        let third_id = add_key(&app, &stale_token, handle, &mut first, "Third").await;
        let initial_version = account(&app, &staff.id).await.credential_version;

        // An admin deletes the third passkey, bumping credential_version.
        app.delete(&format!(
            "/api/v1/admin/staff/{}/passkeys/{third_id}",
            staff.id
        ))
        .admin()
        .send()
        .await
        .assert_status(200);
        assert_eq!(
            account(&app, &staff.id).await.credential_version,
            initial_version + 1
        );

        // The holder's stale session gets 401 UNAUTHENTICATED without deleting
        // the passkey, bumping credential_version again, or reissuing a token.
        let refused = app
            .delete(&format!("/api/v1/admin/account/passkeys/{second_id}"))
            .header("x-hz-client", "maui")
            .staff(&stale_token)
            .send()
            .await;
        refused.assert_error(401, "UNAUTHENTICATED");
        assert!(refused.set_cookie("46hz_admin").is_none());
        assert!(refused.json().get("staffToken").is_none());
        let remaining = app.storage().list_staff_passkeys(&staff.id).await.unwrap();
        assert_eq!(remaining.len(), 2);
        assert!(remaining.iter().any(|p| p.id == second_id));
        assert_eq!(
            account(&app, &staff.id).await.credential_version,
            initial_version + 1
        );
        app.close().await;
    }
}

#[tokio::test]
async fn admins_create_reset_and_remove_passkeys_of_other_accounts() {
    for app in TestApp::engines().await {
        let created = app
            .post("/api/v1/admin/staff")
            .admin()
            .json(&json!({"loginId": " Sol.Park ", "displayName": "  Sol Park ", "role": "MODERATOR"}))
            .send()
            .await;
        created.assert_status(201);
        assert_eq!(created.header("cache-control"), Some("no-store"));
        let body = created.json();
        assert_eq!(body["account"]["loginId"], "sol.park");
        assert_eq!(body["account"]["displayName"], "Sol Park");
        assert_eq!(body["account"]["status"], "ACTIVE", "usable at once");
        assert_eq!(body["account"]["needsReset"], false);
        assert_eq!(body["account"]["passkeys"], 0);
        assert_eq!(body["account"]["enrollmentPending"], true);
        assert_eq!(
            body["account"]["enrollmentExpiresAt"],
            hz_server::api::rfc3339(app.now() + Duration::days(7)).as_str()
        );
        for retired in ["totpEnabled", "locked"] {
            assert!(body["account"].get(retired).is_none(), "{retired}");
        }
        let id = body["account"]["id"].as_str().unwrap().to_owned();
        let words = issued_words(&body);
        let stored = account(&app, &id).await;
        assert_eq!(
            stored.passphrase_digest.as_deref(),
            Some(app.state.staff_crypto.stored(&words).digest.as_str())
        );
        let list = app.get("/api/v1/admin/staff").admin().send().await;
        assert!(!list.text().contains(&words));
        assert_eq!(list.json()["limits"]["loginId"]["min"], 3);
        let events_res = app
            .get(&format!("/api/v1/admin/staff/{id}/events"))
            .admin()
            .send()
            .await;
        assert!(!events_res.text().contains(&words));
        assert_eq!(events_res.json()["items"][0]["action"], "CREATED");
        assert_eq!(
            events_res.json()["items"][0]["actorId"],
            app.dev_staff(StaffRole::Admin).id.as_str()
        );
        app.post("/api/v1/admin/staff")
            .admin()
            .json(&json!({"loginId": "sol.park", "displayName": "Again", "role": "ADMIN"}))
            .send()
            .await
            .assert_error(409, "LOGIN_ID_TAKEN");

        // The holder enrolls two passkeys.
        let (enrolled, mut key) = app.enroll(&words).await;
        enrolled.assert_status(200);
        let holder = token_of(&enrolled);
        let summary = |id: &str| {
            let request = app.get("/api/v1/admin/staff").admin();
            let id = id.to_owned();
            async move {
                request.send().await.json()["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|i| i["id"] == id.as_str())
                    .unwrap()
                    .clone()
            }
        };
        let row = summary(&id).await;
        assert_eq!(row["passkeys"], 1);
        assert_eq!(row["enrollmentPending"], false);
        assert_eq!(row["enrollmentExpiresAt"], Value::Null);
        assert_eq!(row["needsReset"], false);
        // A minute later (the list is oldest first).
        app.advance(Duration::minutes(1));
        let enrolled_account = account(&app, &id).await;
        let mut spare = app.authenticator();
        let handle = enrolled_account.webauthn_user_handle.clone();
        let options = app
            .post("/api/v1/admin/account/passkeys/options")
            .staff(&holder)
            .send()
            .await
            .json();
        let challenge = challenge_of(&options["creation"]);
        app.post("/api/v1/admin/account/passkeys")
            .ip(&app.next_ip())
            .staff(&holder)
            .json(&json!({
                "stepUp": assertion(&mut key, &challenge, TEST_ORIGIN),
                "credential": spare.register(&challenge, TEST_ORIGIN, handle.as_bytes()).to_json(),
                "nickname": "Spare key",
            }))
            .send()
            .await
            .assert_status(201);

        // Admins see names and dates only, and remove one.
        let listed = app
            .get(&format!("/api/v1/admin/staff/{id}/passkeys"))
            .admin()
            .send()
            .await;
        listed.assert_status(200);
        let items = listed.json()["items"].as_array().unwrap().clone();
        assert_eq!(items.len(), 2);
        assert_eq!(items[1]["nickname"], "Spare key");
        for item in &items {
            let keys: Vec<&String> = item.as_object().unwrap().keys().collect();
            assert_eq!(
                keys,
                ["backedUp", "createdAt", "id", "lastUsedAt", "nickname"],
                "{item}"
            );
        }
        app.get(&format!("/api/v1/admin/staff/{id}/passkeys"))
            .moderator()
            .send()
            .await
            .assert_error(403, "FORBIDDEN");
        app.get("/api/v1/admin/staff/missing-id/passkeys")
            .admin()
            .send()
            .await
            .assert_error(404, "NOT_FOUND");
        let spare_id = items[1]["id"].as_str().unwrap().to_owned();
        let removed = app
            .delete(&format!("/api/v1/admin/staff/{id}/passkeys/{spare_id}"))
            .admin()
            .send()
            .await;
        removed.assert_status(200);
        assert_eq!(removed.json()["passkeys"], 1);
        assert_eq!(
            role_of(&app, &holder).await,
            Value::Null,
            "its sessions end"
        );
        app.passkey_login(&mut spare)
            .await
            .assert_error(401, "INVALID_CREDENTIALS");
        app.delete(&format!("/api/v1/admin/staff/{id}/passkeys/{spare_id}"))
            .admin()
            .send()
            .await
            .assert_error(404, "NOT_FOUND");
        // An admin manages their own passkeys in My account.
        let admin_id = app.dev_staff(StaffRole::Admin).id.clone();
        app.delete(&format!("/api/v1/admin/staff/{admin_id}/passkeys/any"))
            .admin()
            .send()
            .await
            .assert_error(409, "SELF_CHANGE_REFUSED");
        // The last one too: the account then waits for a reset.
        let last_id = items[0]["id"].as_str().unwrap().to_owned();
        let emptied = app
            .delete(&format!("/api/v1/admin/staff/{id}/passkeys/{last_id}"))
            .admin()
            .send()
            .await;
        emptied.assert_status(200);
        assert_eq!(emptied.json()["passkeys"], 0);
        assert_eq!(emptied.json()["needsReset"], true);

        // A reset issues new words (and would delete every passkey); the
        // user handle stays, so the next passkey replaces the stale one.
        let mut back = app.authenticator();
        let reset = app
            .post(&format!("/api/v1/admin/staff/{id}/reset"))
            .admin()
            .send()
            .await;
        reset.assert_status(200);
        assert_eq!(reset.header("cache-control"), Some("no-store"));
        assert_eq!(reset.json()["account"]["status"], "ACTIVE");
        assert_eq!(reset.json()["account"]["needsReset"], false);
        assert_eq!(reset.json()["account"]["enrollmentPending"], true);
        let fresh = issued_words(&reset.json());
        assert_ne!(fresh, words);
        app.enroll_options(&words)
            .await
            .assert_error(401, "INVALID_CREDENTIALS");
        let options = app.enroll_options(&fresh).await.json();
        assert_eq!(options["user"]["id"], base64url(handle.as_bytes()));
        app.enroll_with(&fresh, &mut back).await.assert_status(200);
        let with_key = account(&app, &id).await;
        assert_eq!(with_key.passkeys, 1);
        // A reset deletes every passkey and ends every session.
        let live = token_of(&app.passkey_login(&mut back).await);
        let reset = app
            .post(&format!("/api/v1/admin/staff/{id}/reset"))
            .admin()
            .send()
            .await;
        reset.assert_status(200);
        assert_eq!(reset.json()["account"]["passkeys"], 0);
        assert_eq!(role_of(&app, &live).await, Value::Null);
        app.passkey_login(&mut back)
            .await
            .assert_error(401, "INVALID_CREDENTIALS");
        let tail = events(&app, &id).await;
        assert_eq!(
            tail,
            [
                "CREATED",
                "ENROLLED",
                "PASSKEY_ADDED",
                "PASSKEY_REMOVED",
                "PASSKEY_REMOVED",
                "RESET",
                "ENROLLED",
                "RESET"
            ]
        );

        // A reset of a DISABLED account leaves it DISABLED: its new words
        // enroll only once an admin enables it.
        let patch = |body: Value| {
            let request = app
                .patch(&format!("/api/v1/admin/staff/{id}"))
                .admin()
                .json(&body);
            async move { request.send().await }
        };
        patch(json!({"status": "DISABLED"}))
            .await
            .assert_status(200);
        let reset = app
            .post(&format!("/api/v1/admin/staff/{id}/reset"))
            .admin()
            .send()
            .await;
        reset.assert_status(200);
        assert_eq!(reset.json()["account"]["status"], "DISABLED");
        let parked = issued_words(&reset.json());
        app.enroll_options(&parked)
            .await
            .assert_error(401, "INVALID_CREDENTIALS");
        patch(json!({"status": "ACTIVE"})).await.assert_status(200);
        app.enroll(&parked).await.0.assert_status(200);
        app.close().await;
    }
}

/// The options are free; the sign-in, the enrollment (options and finish:
/// both check the words) and adding a passkey count against
/// `admin_login:<ip>`.
#[tokio::test]
async fn ceremonies_that_check_a_credential_count_against_the_login_limit() {
    for app in TestApp::engines_with(|b| {
        b.settings(|s| {
            s.admin_login_max_requests = 3;
            s.admin_login_window_seconds = 300;
        })
    })
    .await
    {
        let ip = "203.0.113.70";
        for _ in 0..10 {
            app.post("/api/v1/admin/login/options")
                .ip(ip)
                .send()
                .await
                .assert_status(200);
        }
        assert_eq!(app.state.passkeys.used_count(), 0, "unanswered");
        for _ in 0..3 {
            app.post("/api/v1/admin/enroll/options")
                .ip(ip)
                .json(&json!({"passphrase": "amber falcon winter"}))
                .send()
                .await
                .assert_error(401, "INVALID_CREDENTIALS");
        }
        for path in [
            "/api/v1/admin/enroll/options",
            "/api/v1/admin/enroll",
            "/api/v1/admin/login",
        ] {
            app.post(path)
                .ip(ip)
                .json(&json!({}))
                .send()
                .await
                .assert_error(429, "RATE_LIMITED");
        }
        app.post("/api/v1/admin/login/options")
            .ip(ip)
            .send()
            .await
            .assert_status(200);
        // Adding a passkey counts too (a fresh check of a passkey).
        let (_, mut key) = app
            .staff_with_passkey("limited.one", StaffRole::Moderator)
            .await;
        let token = token_of(&app.passkey_login(&mut key).await);
        app.post("/api/v1/admin/account/passkeys/options")
            .ip(ip)
            .staff(&token)
            .send()
            .await
            .assert_status(200);
        app.post("/api/v1/admin/account/passkeys")
            .ip(ip)
            .staff(&token)
            .json(&json!({}))
            .send()
            .await
            .assert_error(429, "RATE_LIMITED");
        app.close().await;
    }
}

/// A disable, a role change or a reset ends the account's tokens at once:
/// REST, event streams and MCP alike, also when the change comes from
/// another server instance (only the database knows).
#[tokio::test]
async fn account_changes_end_its_tokens_at_once() {
    for app in
        TestApp::engines_with(|b| b.config(|c| c.sse_heartbeat = StdDuration::from_millis(150)))
            .await
    {
        let (victim, mut key) = app.staff_with_passkey("victim", StaffRole::Moderator).await;
        let token = token_of(&app.passkey_login(&mut key).await);
        let mut stream = app
            .get("/api/v1/events/stream")
            .staff(&token)
            .stream()
            .await;
        assert_eq!(stream.status, 200);
        assert_eq!(
            stream.next_frame(WAIT).await.as_deref(),
            Some(": connected\n\n")
        );
        let patch = |id: &str, body: Value| {
            let request = app
                .patch(&format!("/api/v1/admin/staff/{id}"))
                .admin()
                .json(&body);
            async move { request.send().await }
        };
        let disabled = patch(&victim.id, json!({"status": "DISABLED"})).await;
        disabled.assert_status(200);
        assert_eq!(disabled.json()["status"], "DISABLED");
        assert_eq!(role_of(&app, &token).await, Value::Null);
        app.get("/api/v1/admin/dashboard")
            .staff(&token)
            .send()
            .await
            .assert_error(401, "UNAUTHENTICATED");
        assert!(stream.ends_within(WAIT).await, "the stream ended");
        app.passkey_login(&mut key)
            .await
            .assert_error(401, "INVALID_CREDENTIALS");

        // Enabled again; a role change kills the new token too.
        patch(&victim.id, json!({"status": "ACTIVE"}))
            .await
            .assert_status(200);
        let moderator = token_of(&app.passkey_login(&mut key).await);
        let promoted = patch(&victim.id, json!({"role": "ADMIN"})).await;
        assert_eq!(promoted.json()["role"], "ADMIN");
        assert_eq!(role_of(&app, &moderator).await, Value::Null);
        let admin = token_of(&app.passkey_login(&mut key).await);
        assert_eq!(role_of(&app, &admin).await, "ADMIN");
        // MCP takes the ADMIN account's token, until a reset.
        let ping = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"});
        let mcp = |token: &str| {
            let request = app
                .post(MCP)
                .peer("203.0.113.80:5000".parse().unwrap())
                .staff(token)
                .json(&ping);
            async move { request.send().await }
        };
        mcp(&admin).await.assert_status(200);
        let mut idle = app
            .get(MCP)
            .peer("203.0.113.81:5000".parse().unwrap())
            .header("accept", "text/event-stream")
            .staff(&admin)
            .stream()
            .await;
        assert_eq!(idle.status, 200);
        app.post(&format!("/api/v1/admin/staff/{}/reset", victim.id))
            .admin()
            .send()
            .await
            .assert_status(200);
        mcp(&admin).await.assert_status(401);
        assert!(idle.ends_within(WAIT).await, "the MCP idle stream ended");
        app.passkey_login(&mut key)
            .await
            .assert_error(401, "INVALID_CREDENTIALS");

        // Another instance disables an account: no broadcast here, but the
        // next request and the next heartbeat ask the database.
        let (other, mut other_key) = app.staff_with_passkey("elsewhere", StaffRole::Admin).await;
        let other_token = token_of(&app.passkey_login(&mut other_key).await);
        let mut quiet = app
            .get("/api/v1/events/stream")
            .staff(&other_token)
            .stream()
            .await;
        assert_eq!(
            quiet.next_frame(WAIT).await.as_deref(),
            Some(": connected\n\n")
        );
        let mut quiet_mcp = app
            .get(MCP)
            .peer("203.0.113.82:5000".parse().unwrap())
            .header("accept", "text/event-stream")
            .staff(&other_token)
            .stream()
            .await;
        assert_eq!(quiet_mcp.status, 200);
        disable(&app, &other.id).await;
        assert_eq!(role_of(&app, &other_token).await, Value::Null);
        assert!(
            quiet.ends_within(WAIT).await,
            "the heartbeat re-check ended it"
        );
        assert!(
            quiet_mcp.ends_within(WAIT).await,
            "the ping re-check ended it"
        );
        mcp(&other_token).await.assert_status(401);
        app.close().await;
    }
}

#[tokio::test]
async fn admins_cannot_change_themselves_or_leave_no_admin() {
    for app in TestApp::engines().await {
        let me = app.dev_staff(StaffRole::Admin).clone();
        let patch = |token: &str, id: &str, body: Value| {
            let request = app
                .patch(&format!("/api/v1/admin/staff/{id}"))
                .staff(token)
                .json(&body);
            async move { request.send().await }
        };
        let mine = app.admin_token();
        for body in [json!({"role": "MODERATOR"}), json!({"status": "DISABLED"})] {
            patch(&mine, &me.id, body)
                .await
                .assert_error(409, "SELF_CHANGE_REFUSED");
        }
        app.post(&format!("/api/v1/admin/staff/{}/reset", me.id))
            .staff(&mine)
            .send()
            .await
            .assert_error(409, "SELF_CHANGE_REFUSED");
        // Renaming oneself is fine (no session ends).
        let renamed = patch(&mine, &me.id, json!({"displayName": "Lead admin"})).await;
        renamed.assert_status(200);
        assert_eq!(renamed.json()["displayName"], "Lead admin");
        assert_eq!(role_of(&app, &mine).await, "ADMIN");
        // The retired SETUP status is not a status.
        let retired = patch(&mine, &me.id, json!({"status": "SETUP"})).await;
        retired.assert_error(422, "VALIDATION_FAILED");
        assert_eq!(fields(&retired), vec![field("status", "enum")]);
        patch(&mine, "missing-id", json!({"displayName": "x"}))
            .await
            .assert_error(404, "NOT_FOUND");
        app.post("/api/v1/admin/staff/missing-id/reset")
            .staff(&mine)
            .send()
            .await
            .assert_error(404, "NOT_FOUND");
        app.get("/api/v1/admin/staff/missing-id/events")
            .staff(&mine)
            .send()
            .await
            .assert_error(404, "NOT_FOUND");

        // Two admins disabling each other at once: the guard runs inside the
        // write transaction, so exactly one wins and an ACTIVE ADMIN remains.
        let second = app
            .create_staff("second.admin", StaffRole::Admin, WORDS)
            .await;
        let theirs = app.token_for(&second);
        let (a, b) = tokio::join!(
            patch(&mine, &second.id, json!({"status": "DISABLED"})),
            patch(&theirs, &me.id, json!({"status": "DISABLED"})),
        );
        let outcomes = [a.status.as_u16(), b.status.as_u16()];
        assert_eq!(
            outcomes.iter().filter(|s| **s == 200).count(),
            1,
            "{} / {}",
            a.text(),
            b.text()
        );
        for loser in [&a, &b].into_iter().filter(|r| r.status != 200) {
            let code = loser.error_code().unwrap();
            assert!(
                code == "LAST_ADMIN" || code == "UNAUTHENTICATED",
                "{}",
                loser.text()
            );
        }
        let active_admins = app
            .storage()
            .list_staff_accounts()
            .await
            .unwrap()
            .into_iter()
            .filter(|a| a.is_active() && a.role == StaffRole::Admin)
            .count();
        assert_eq!(active_admins, 1);
        app.close().await;
    }
}

/// Every audit path names the acting account; system actions name none.
#[tokio::test]
async fn the_moderation_log_names_the_acting_account() {
    for app in TestApp::engines().await {
        let admin = app.dev_staff(StaffRole::Admin).clone();
        let moderator = app.dev_staff(StaffRole::Moderator).clone();
        let author = app.onboard().await;
        let letter = submitted_letter(&app, &author, LETTER).await;
        let log = |target: &str| {
            let request = app
                .get(&format!("/api/v1/admin/moderation-log?targetId={target}"))
                .admin();
            async move { request.send().await.json()["items"].clone() }
        };
        // SUBMITTED by the system.
        let submitted = log(&letter).await;
        assert_eq!(submitted[0]["action"], "SUBMITTED");
        assert_eq!(submitted[0]["actorRole"], "SYSTEM");
        assert_eq!(submitted[0]["actorId"], Value::Null);
        assert_eq!(submitted[0]["actorName"], Value::Null);

        let expect = |item: &Value, action: &str, who: &StaffAccount| {
            assert_eq!(item["action"], action, "{item}");
            assert_eq!(item["actorId"], who.id.as_str(), "{item}");
            assert_eq!(item["actorName"], who.display_name.as_str(), "{item}");
            assert_eq!(item["actorRole"], who.role.as_str(), "{item}");
        };
        app.post("/api/v1/admin/moderate")
            .moderator()
            .json(&json!({"targetType": "LETTER", "targetId": letter, "status": "APPROVED"}))
            .send()
            .await
            .assert_status(200);
        expect(&log(&letter).await[0], "MODERATOR_MODERATED", &moderator);
        app.post(&format!("/api/v1/admin/letters/{letter}/risk"))
            .admin()
            .json(&json!({"riskLevel": "SENSITIVE"}))
            .send()
            .await
            .assert_status(200);
        expect(&log(&letter).await[0], "RISK_OVERRIDDEN", &admin);

        let responder = app.onboard().await;
        app.post("/api/v1/admin/moderate")
            .admin()
            .json(&json!({"targetType": "LETTER", "targetId": letter, "action": "RISK_OVERRIDE", "riskLevel": "NORMAL"}))
            .send()
            .await
            .assert_status(200);
        let reply = replied(&app, &responder, &letter).await;
        app.post("/api/v1/admin/moderate")
            .moderator()
            .json(&json!({"targetType": "REPLY", "targetId": reply, "status": "APPROVED"}))
            .send()
            .await
            .assert_status(200);
        expect(&log(&reply).await[0], "MODERATOR_MODERATED", &moderator);

        app.post(&format!("/api/v1/admin/users/{}/suspend", author.id))
            .admin()
            .json(&json!({}))
            .send()
            .await
            .assert_status(200);
        expect(&log(&author.id).await[0], "SUSPENDED", &admin);
        app.post(&format!("/api/v1/admin/users/{}/unsuspend", author.id))
            .admin()
            .json(&json!({"reason": "appeal"}))
            .send()
            .await
            .assert_status(200);
        expect(&log(&author.id).await[0], "UNSUSPENDED", &admin);

        let saved = app
            .post("/api/v1/admin/support-resources")
            .admin()
            .json(&json!({"title": "청소년 상담전화 (1388)", "description": "24시간 청소년 상담", "region": "KR", "language": "ko", "phone": "1388", "active": true}))
            .send()
            .await;
        saved.assert_status(201);
        let resource = saved.json()["id"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| panic!("a resource id: {}", saved.text()));
        expect(&log(&resource).await[0], "RESOURCE_SAVED", &admin);
        app.delete(&format!("/api/v1/admin/support-resources/{resource}"))
            .admin()
            .send()
            .await;
        expect(&log(&resource).await[0], "RESOURCE_DELETED", &admin);

        app.put("/api/v1/admin/settings")
            .admin()
            .json(&json!({"brandName": "46Hz"}))
            .send()
            .await
            .assert_status(200);
        expect(
            &log("singleton").await[0],
            "SYSTEM_SETTINGS_UPDATED",
            &admin,
        );
        app.post("/api/v1/admin/settings/reset")
            .admin()
            .send()
            .await
            .assert_status(200);
        expect(&log("singleton").await[0], "SYSTEM_SETTINGS_RESET", &admin);
        // The name is the account's current one.
        app.patch(&format!("/api/v1/admin/staff/{}", moderator.id))
            .admin()
            .json(&json!({"displayName": "Mod Kim"}))
            .send()
            .await
            .assert_status(200);
        assert_eq!(log(&reply).await[0]["actorName"], "Mod Kim");
        app.close().await;
    }
}

#[tokio::test]
async fn production_disables_and_empties_the_development_accounts() {
    let app = TestApp::new().await;
    let dev_admin = app.dev_staff(StaffRole::Admin).clone();
    assert!(dev_admin.dev_seeded && dev_admin.has_passphrase());
    let old_token = app.admin_token();
    // A development server enrolls passkeys with their public words, again
    // and again: the words are never used up there.
    let (first, mut admin_key) = app.enroll("local dev admin").await;
    first.assert_status(200);
    assert_eq!(first.json()["account"]["loginId"], "admin");
    assert_eq!(first.json()["role"], "ADMIN");
    let (second, mut other_admin_key) = app.enroll("local dev admin").await;
    second.assert_status(200);
    assert!(account(&app, &dev_admin.id).await.has_passphrase());
    assert_eq!(account(&app, &dev_admin.id).await.passkeys, 2);
    let (moderator, mut moderator_key) = app.enroll("local dev moderator").await;
    assert_eq!(moderator.json()["account"]["loginId"], "moderator");
    app.passkey_login(&mut admin_key).await.assert_status(200);
    // The words alone never sign anyone in.
    app.login_with(&json!({"passphrase": "local dev admin"}))
        .await
        .assert_error(422, "CLIENT_UPDATE_REQUIRED");
    // A real admin next to them.
    let (real, _) = app.staff_with_passkey("real.admin", StaffRole::Admin).await;
    let real_token = app.token_for(&real);

    // The same database started as production.
    let mut config = app.state.config.as_ref().clone();
    config.env = HzEnv::Production;
    let production = build_state(
        config,
        app.state.storage.clone(),
        AiSource::Ready(app.fake_ai.clone()),
        app.state.shutdown.clone(),
        StateOptions {
            clock: app.clock.clone(),
            web: None,
            seal: None,
            local_pii: None,
            pending_cipher: None,
        },
    )
    .await
    .expect("a production start over the development database");
    let mut emptied = Vec::new();
    for login_id in ["admin", "moderator"] {
        let account = production
            .storage
            .find_staff_account_by_login(login_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            account.status,
            hz_core::StaffAccountStatus::Disabled,
            "{login_id}"
        );
        assert!(
            !account.has_passphrase() && account.passphrase_iterations.is_none(),
            "the public words are erased: {login_id}"
        );
        assert_eq!(account.passkeys, 0, "and every passkey: {login_id}");
        assert!(
            production
                .storage
                .list_staff_passkeys(&account.id)
                .await
                .unwrap()
                .is_empty()
        );
        let events = production
            .storage
            .list_staff_account_events(&account.id, 0)
            .await
            .unwrap();
        assert_eq!(
            events[0].action,
            hz_core::StaffEventAction::DevAccountDisabled
        );
        emptied.push(account);
    }
    assert_eq!(
        emptied[0].credential_version,
        dev_admin.credential_version + 1,
        "its tokens died"
    );
    assert_eq!(role_of(&app, &old_token).await, Value::Null);
    for key in [&mut admin_key, &mut other_admin_key, &mut moderator_key] {
        app.passkey_login(key)
            .await
            .assert_error(401, "INVALID_CREDENTIALS");
    }
    app.enroll_options("local dev admin")
        .await
        .assert_error(401, "INVALID_CREDENTIALS");
    assert!(
        production
            .storage
            .get_staff_account(&real.id)
            .await
            .unwrap()
            .unwrap()
            .is_active(),
        "a real account is left alone"
    );

    // Enabling an emptied account is refused: it can neither sign in nor
    // enroll. A reset issues words (the account stays DISABLED), then it can
    // be enabled and enroll.
    let target = emptied[1].id.clone();
    let listed = app
        .get("/api/v1/admin/staff")
        .staff(&real_token)
        .send()
        .await
        .json();
    let row = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["loginId"] == "moderator")
        .unwrap()
        .clone();
    assert_eq!(row["needsReset"], true);
    assert_eq!(row["status"], "DISABLED");
    assert_eq!(row["passkeys"], 0);
    let enable = || {
        let request = app
            .patch(&format!("/api/v1/admin/staff/{target}"))
            .staff(&real_token)
            .json(&json!({"status": "ACTIVE"}));
        async move { request.send().await }
    };
    let refused = enable().await;
    refused.assert_error(422, "VALIDATION_FAILED");
    assert_eq!(fields(&refused), vec![field("status", "needs_reset")]);
    let reset = app
        .post(&format!("/api/v1/admin/staff/{target}/reset"))
        .staff(&real_token)
        .send()
        .await;
    reset.assert_status(200);
    assert_eq!(reset.json()["account"]["status"], "DISABLED");
    assert_eq!(reset.json()["account"]["needsReset"], false);
    let words = issued_words(&reset.json());
    assert_ne!(words, "local dev moderator");
    app.enroll_options(&words)
        .await
        .assert_error(401, "INVALID_CREDENTIALS");
    enable().await.assert_status(200);
    let (ordinary, mut ordinary_key) = app.enroll(&words).await;
    ordinary.assert_status(200);
    assert_eq!(ordinary.json()["account"]["loginId"], "moderator");
    assert!(!account(&app, &target).await.dev_seeded);
    assert!(!account(&app, &target).await.has_passphrase(), "used up");

    // A development restart does not revive the disabled one (the account
    // exists), and leaves the reset one its own passkey.
    let mut app = app;
    app.restart().await;
    app.enroll_options("local dev admin")
        .await
        .assert_error(401, "INVALID_CREDENTIALS");
    app.enroll_options("local dev moderator")
        .await
        .assert_error(401, "INVALID_CREDENTIALS");
    app.passkey_login(&mut ordinary_key)
        .await
        .assert_status(200);
    app.close().await;
}

/// A production server never accepts a development account, whoever
/// created the row (a development process pointed at the production
/// database, say): not at sign-in, not at enrollment and not at any request
/// with its token.
#[tokio::test]
async fn production_refuses_a_development_account_at_every_request() {
    let app = TestApp::builder()
        .config(|c| c.env = HzEnv::Production)
        .build()
        .await;
    // A database that starts as production never gets them.
    for login_id in ["admin", "moderator"] {
        assert!(
            app.storage()
                .find_staff_account_by_login(login_id)
                .await
                .unwrap()
                .is_none()
        );
    }
    app.enroll_options("local dev admin")
        .await
        .assert_error(401, "INVALID_CREDENTIALS");

    // The row appears while production runs, with a passkey.
    let planted = app
        .storage()
        .create_staff_account(
            NewStaffAccount {
                login_id: "admin".into(),
                display_name: "Dev admin".into(),
                role: StaffRole::Admin,
                passphrase: app.state.staff_crypto.stored("local dev admin"),
                enrollment_expires_at: app.now() + Duration::days(7),
                dev_seeded: true,
            },
            None,
            app.now(),
        )
        .await
        .unwrap();
    assert!(planted.is_active());
    let mut planted_key = app.authenticator();
    let planted = app.give_passkey(&planted, &mut planted_key).await;
    assert_eq!(planted.passkeys, 1);
    app.passkey_login(&mut planted_key)
        .await
        .assert_error(401, "INVALID_CREDENTIALS");
    app.enroll_options("local dev admin")
        .await
        .assert_error(401, "INVALID_CREDENTIALS");
    let token = app.token_for(&planted);
    assert_eq!(role_of(&app, &token).await, Value::Null);
    for path in [
        "/api/v1/admin/dashboard",
        "/api/v1/admin/staff",
        "/api/v1/admin/account",
        "/api/v1/admin/account/passkeys",
    ] {
        app.get(path)
            .staff(&token)
            .send()
            .await
            .assert_error(401, "UNAUTHENTICATED");
    }
    app.post("/api/v1/admin/account/passkeys/options")
        .staff(&token)
        .send()
        .await
        .assert_error(401, "UNAUTHENTICATED");
    let stream = app
        .get("/api/v1/events/stream")
        .staff(&token)
        .stream()
        .await;
    assert_eq!(stream.status, 401, "no event stream");
    app.post(MCP)
        .peer("203.0.113.90:5000".parse().unwrap())
        .staff(&token)
        .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}))
        .send()
        .await
        .assert_status(401);

    // An ordinary account works, and may reset the planted one into one.
    let (real, mut real_key) = app.staff_with_passkey("real.admin", StaffRole::Admin).await;
    let real_token = token_of(&app.passkey_login(&mut real_key).await);
    assert_eq!(role_of(&app, &real_token).await, "ADMIN");
    assert_eq!(real.created_by, None);
    let reset = app
        .post(&format!("/api/v1/admin/staff/{}/reset", planted.id))
        .staff(&real_token)
        .send()
        .await;
    reset.assert_status(200);
    assert_eq!(reset.json()["account"]["passkeys"], 0);
    let words = issued_words(&reset.json());
    let (enrolled, mut fresh) = app.enroll(&words).await;
    enrolled.assert_status(200);
    app.passkey_login(&mut fresh).await.assert_status(200);
    app.passkey_login(&mut planted_key)
        .await
        .assert_error(401, "INVALID_CREDENTIALS");
    app.close().await;
}

// ───────────────────────────── hz-server staff ─────────────────────────────

const CLI_SECRET: &str = "46hz-test-only-session-secret-for-the-cli-0001";

fn cli(
    dir: &std::path::Path,
    args: &[&str],
    database: &str,
    secret: Option<&str>,
) -> std::process::Output {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_hz-server"));
    command
        .args(args)
        .current_dir(dir)
        .env("HZ_ENV", "development")
        .env("HZ_DB_ENGINE", "embedded")
        .env("HZ_DATABASE_PATH", database)
        .env("HZ_SETTINGS_PATH", "missing-settings.toml")
        .env("HZ_SETTINGS_OVERRIDE_PATH", "missing-override.json")
        .env_remove("HZ_SESSION_SECRET")
        .env_remove("ADMIN_PASSCODE")
        .env_remove("MODERATOR_PASSCODE")
        .env_remove("RUST_LOG");
    if let Some(secret) = secret {
        command.env("HZ_SESSION_SECRET", secret);
    }
    command.output().expect("run hz-server")
}

/// The words a `staff add` / `staff reset` printed for `login_id`.
fn printed_words(stdout: &str, login_id: &str) -> String {
    let line = stdout
        .lines()
        .find(|line| line.starts_with(&format!("enrollment words for {login_id} (")))
        .unwrap_or_else(|| panic!("the words are printed once: {stdout}"));
    let words = line.split_once("): ").unwrap().1.to_owned();
    assert_eq!(
        normalize_passphrase(&words).as_deref(),
        Some(words.as_str())
    );
    assert_eq!(
        stdout.matches(&words).count(),
        1,
        "printed exactly once: {stdout}"
    );
    words
}

/// The staff key and cost a development server with [`CLI_SECRET`] uses.
fn cli_crypto() -> StaffCrypto {
    let config = ServerConfig::from_lookup(|key| match key {
        "HZ_ENV" => Some("development".to_owned()),
        "HZ_SESSION_SECRET" => Some(CLI_SECRET.to_owned()),
        _ => None,
    })
    .unwrap();
    StaffCrypto::new(
        config.session_secret.as_ref().unwrap().expose(),
        config.staff_passphrase_iterations,
    )
}

#[tokio::test]
async fn the_staff_command_line_manages_accounts_and_never_creates_a_database() {
    let dir = tempfile::TempDir::new().unwrap();
    let database = "data/46hz.db";
    // A missing database is refused, not created.
    let missing = cli(dir.path(), &["staff", "list"], database, Some(CLI_SECRET));
    assert!(!missing.status.success());
    let stderr = String::from_utf8_lossy(&missing.stderr);
    assert!(stderr.contains("no database at"), "{stderr}");
    assert!(stderr.contains("--env-file"), "{stderr}");
    assert!(!dir.path().join("data").join("46hz.db").exists());

    // The server's database (created by a server start).
    std::fs::create_dir_all(dir.path().join("data")).unwrap();
    let path = dir.path().join("data").join("46hz.db");
    hz_storage::connect(&hz_storage::StorageConfig::embedded(&path))
        .await
        .unwrap()
        .close()
        .await;
    let empty = cli(dir.path(), &["staff", "list"], database, None);
    assert!(
        empty.status.success(),
        "{}",
        String::from_utf8_lossy(&empty.stderr)
    );
    assert!(String::from_utf8_lossy(&empty.stdout).contains("no staff accounts yet"));

    // Without the server's secret no words are issued: their digest is
    // keyed with it, so the server could never recognize them.
    let add = [
        "staff",
        "add",
        "Lead",
        "--role",
        "admin",
        "--name",
        "Lead Admin",
    ];
    let keyless = cli(dir.path(), &add, database, None);
    assert!(!keyless.status.success());
    assert!(
        String::from_utf8_lossy(&keyless.stderr).contains("HZ_SESSION_SECRET"),
        "{}",
        String::from_utf8_lossy(&keyless.stderr)
    );
    assert!(String::from_utf8_lossy(&keyless.stdout).is_empty());

    let added = cli(dir.path(), &add, database, Some(CLI_SECRET));
    assert!(
        added.status.success(),
        "{}",
        String::from_utf8_lossy(&added.stderr)
    );
    let stdout = String::from_utf8_lossy(&added.stdout).into_owned();
    assert!(
        stdout.contains("created staff account lead (ADMIN)"),
        "{stdout}"
    );
    let words = printed_words(&stdout, "lead");
    let stderr = String::from_utf8_lossy(&added.stderr).into_owned();
    assert!(!stderr.contains(&words), "never on stderr: {stderr}");
    let again = cli(
        dir.path(),
        &["staff", "add", "lead", "--role", "moderator"],
        database,
        Some(CLI_SECRET),
    );
    assert!(!again.status.success());
    assert!(String::from_utf8_lossy(&again.stderr).contains("taken"));

    // The words are the ones the server (same secret, same database) finds
    // the account by; only their digest is stored.
    let crypto = cli_crypto();
    let storage = hz_storage::connect(&hz_storage::StorageConfig::embedded(&path))
        .await
        .unwrap();
    let lead = storage
        .find_staff_account_by_passphrase(&crypto.stored(&words).digest)
        .await
        .unwrap()
        .expect("the printed words sign the account in");
    assert_eq!(lead.login_id, "lead");
    assert_eq!(lead.display_name, "Lead Admin");
    assert_eq!(lead.created_by, None, "the server console");
    assert!(lead.is_active() && !lead.dev_seeded);
    storage.close().await;

    // The last ACTIVE ADMIN cannot be disabled from the console either.
    let refused = cli(dir.path(), &["staff", "disable", "lead"], database, None);
    assert!(!refused.status.success());
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("last ACTIVE ADMIN"),
        "{}",
        String::from_utf8_lossy(&refused.stderr)
    );
    let listed = cli(dir.path(), &["staff", "list"], database, None);
    let table = String::from_utf8_lossy(&listed.stdout).into_owned();
    assert!(
        table.contains("lead") && table.contains("ADMIN") && table.contains("ACTIVE"),
        "{table}"
    );
    let expected_until = format!(
        "until {}",
        hz_server::api::rfc3339(lead.enrollment_expires_at.unwrap())
    );
    assert!(table.contains(&expected_until), "{table}");
    let lines: Vec<&str> = table.lines().collect();
    let rep_col = lines[0].find("representative").unwrap();
    assert_eq!(
        lines[1][rep_col..].split_whitespace().next(),
        Some("-"),
        "{table}"
    );
    assert!(!table.contains(&words), "the words are never listed");

    // The console may reset the last ACTIVE ADMIN (the recovery path).
    let reset = cli(
        dir.path(),
        &["staff", "reset", "lead"],
        database,
        Some(CLI_SECRET),
    );
    assert!(
        reset.status.success(),
        "{}",
        String::from_utf8_lossy(&reset.stderr)
    );
    let recovered = printed_words(&String::from_utf8_lossy(&reset.stdout), "lead");
    assert_ne!(recovered, words);
    let storage = hz_storage::connect(&hz_storage::StorageConfig::embedded(&path))
        .await
        .unwrap();
    assert!(
        storage
            .find_staff_account_by_passphrase(&crypto.stored(&words).digest)
            .await
            .unwrap()
            .is_none(),
        "the old words stop working"
    );
    assert_eq!(
        storage
            .find_staff_account_by_passphrase(&crypto.stored(&recovered).digest)
            .await
            .unwrap()
            .map(|a| a.login_id),
        Some("lead".to_owned())
    );
    storage.close().await;

    // --env-file: relative paths (and the secret) mean what they mean to
    // the service.
    let env_file = dir.path().join("hz-server.env");
    std::fs::write(
        &env_file,
        format!(
            "HZ_ENV=development\nHZ_DB_ENGINE=embedded\nHZ_DATABASE_PATH=data/46hz.db\nHZ_SETTINGS_PATH=settings.toml\nHZ_SESSION_SECRET={CLI_SECRET}\n"
        ),
    )
    .unwrap();
    let elsewhere = tempfile::TempDir::new().unwrap();
    let with_env = |action: &str| {
        cli(
            elsewhere.path(),
            &[
                "staff",
                action,
                "mod.one",
                "--env-file",
                env_file.to_str().unwrap(),
            ],
            "nowhere/else.db",
            None,
        )
    };
    let moderator = cli(
        elsewhere.path(),
        &[
            "staff",
            "add",
            "mod.one",
            "--role",
            "moderator",
            "--env-file",
            env_file.to_str().unwrap(),
        ],
        "nowhere/else.db",
        None,
    );
    assert!(
        moderator.status.success(),
        "{}",
        String::from_utf8_lossy(&moderator.stderr)
    );
    printed_words(&String::from_utf8_lossy(&moderator.stdout), "mod.one");
    let disabled = with_env("disable");
    assert!(
        disabled.status.success(),
        "{}",
        String::from_utf8_lossy(&disabled.stderr)
    );
    assert!(String::from_utf8_lossy(&disabled.stdout).contains("DISABLED"));
    // A reset keeps the status and says so.
    let reset = with_env("reset");
    assert!(
        reset.status.success(),
        "{}",
        String::from_utf8_lossy(&reset.stderr)
    );
    let reset_out = String::from_utf8_lossy(&reset.stdout).into_owned();
    printed_words(&reset_out, "mod.one");
    assert!(reset_out.contains("still DISABLED"), "{reset_out}");
    let enabled = with_env("enable");
    assert!(
        String::from_utf8_lossy(&enabled.stdout).contains("mod.one is now ACTIVE"),
        "{}",
        String::from_utf8_lossy(&enabled.stdout)
    );
    assert!(!elsewhere.path().join("nowhere").exists());
    let unknown = cli(
        dir.path(),
        &["staff", "reset", "nobody"],
        database,
        Some(CLI_SECRET),
    );
    assert!(!unknown.status.success());
    let usage = cli(dir.path(), &["staff", "add", "x"], database, None);
    assert_eq!(usage.status.code(), Some(2));
}

#[tokio::test]
async fn the_staff_command_line_never_migrates_a_running_servers_database() {
    // An older release's database, as the running service keeps it while a
    // newer hz-server (a new release's folder, the manager) is used beside it.
    let latest = hz_storage::migrate::latest_version(hz_storage::Dialect::Sqlite);
    let (older, dir) = hz_storage::testing::temp_storage_at(latest - 1).await;
    older.close().await;
    let database = "46hz-test.db";

    for args in [
        &["staff", "list"][..],
        &["staff", "add", "lead", "--role", "admin"][..],
    ] {
        let refused = cli(dir.path(), args, database, Some(CLI_SECRET));
        assert!(!refused.status.success(), "{args:?}");
        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert!(
            stderr.contains("start the server of this version"),
            "{args:?}: {stderr}"
        );
        assert!(String::from_utf8_lossy(&refused.stdout).is_empty());
    }

    let after = hz_storage::connect_existing(&hz_storage::StorageConfig::embedded(
        dir.path().join(database),
    ))
    .await;
    let Err(error) = after else {
        panic!("the database must still be at the older version");
    };
    let message = error.to_string();
    assert!(
        message.contains(&format!("schema version {}", latest - 1)),
        "{message}"
    );
}
