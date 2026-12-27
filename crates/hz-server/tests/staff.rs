//! Personal staff accounts end to end: sign-in with three generated words
//! (no login id; the code of the second step has tests of its own,
//! `staff_code.rs`; one answer for every refusal; case/separator normalization;
//! first sign-in clears `enrollment_expires_at`, unused words expire after
//! `staffEnrollmentDays`, PBKDF2 cost upgrades on sign-in), self-rotation on
//! `/api/v1/admin/account/passphrase` (verifying current words, ending other
//! sessions, reissuing the caller's token with the same expiry, stale-version
//! concurrency guard), admin creation/reset/disable/enable with last-admin and
//! self-change guards, dead tokens the moment an account changes (REST, event
//! streams, MCP), the acting account in every audit row, development accounts
//! in production, the login limiter, and the `hz-server staff` command line.

mod flow;

use std::num::NonZeroU32;
use std::time::Duration as StdDuration;

use chrono::Duration;
use flow::*;
use hz_core::StaffRole;
use hz_core::staff::{normalize_passphrase, passphrase_words};
use hz_server::config::{HzEnv, ServerConfig};
use hz_server::serve::{AiSource, StateOptions, build_state};
use hz_server::staff::StaffCrypto;
use hz_server::testing::{TestApp, TestResponse};
use hz_storage::{
    NewStaffAccount, StaffAccount, StaffAccountUpdate, StaffPassphrase, StorageEngine,
};
use serde_json::{Value, json};

const WAIT: StdDuration = StdDuration::from_secs(5);
/// Sign-in words of the test accounts (normalized form).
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

#[tokio::test]
async fn staff_sign_in_with_three_words_alone() {
    for app in TestApp::engines().await {
        let staff = app
            .create_staff("active.one", StaffRole::Moderator, WORDS)
            .await;
        assert!(staff.enrollment_pending() && !staff.words_expired(app.now()));
        let gone = app
            .create_staff("gone.one", StaffRole::Moderator, "gone falcon window")
            .await;
        disable(&app, &gone.id).await;

        // First sign-in accepts case/separator variations and clears the first-use expiry.
        app.advance(Duration::minutes(1));
        let ok = app.passphrase_login("  Amber   FALCON-window. ").await;
        ok.assert_status(200);
        let body = ok.json();
        assert_eq!(body["role"], "MODERATOR");
        assert_eq!(body["account"]["id"], staff.id.as_str());
        assert_eq!(body["account"]["loginId"], "active.one");
        assert!(body["account"].get("totpEnabled").is_none());
        assert_eq!(role_of(&app, &token_of(&ok)).await, "MODERATOR");
        let after = account(&app, &staff.id).await;
        assert_eq!(after.last_login_at, Some(app.now()));
        assert_eq!(after.enrollment_expires_at, None);
        assert!(!after.enrollment_pending());

        // Once used, the words keep working well past `staffEnrollmentDays`.
        app.advance(Duration::days(30));
        for typed in [WORDS, "AMBER, falcon, window", "amber\tfalcon\nwindow"] {
            app.passphrase_login(typed).await.assert_status(200);
        }

        // One answer for every refusal; no cookie, no event recorded.
        for (typed, why) in [
            ("amber falcon winter", "unknown words"),
            ("amber falcon", "two words"),
            ("amber falcon window pane", "four words"),
            ("amber falcon w1ndow", "not letters"),
            ("active.one", "a login id is not a credential"),
            ("", "nothing"),
            ("gone falcon window", "a disabled account"),
        ] {
            let res = app.passphrase_login(typed).await;
            res.assert_error(401, "INVALID_CREDENTIALS");
            assert!(res.set_cookie("46hz_admin").is_none(), "{why}");
        }
        assert_eq!(events(&app, &staff.id).await, ["CREATED", "TOTP_ENABLED"]);

        // An outdated app or page still sends the retired passkey or passcode body.
        let outdated = app
            .login_with(&json!({"credential": {"id": "old-passkey"}}))
            .await;
        outdated.assert_error(422, "CLIENT_UPDATE_REQUIRED");
        assert!(
            outdated.json()["error"]["message"]
                .as_str()
                .is_some_and(|m| !m.is_empty() && !m.starts_with("error.")),
            "{}",
            outdated.text()
        );
        app.login_with(&json!({"passcode": "local-admin"}))
            .await
            .assert_error(401, "INVALID_PASSCODE");
        for (body, expected) in [
            (json!({}), field("passphrase", "type")),
            (json!({"passphrase": 7}), field("passphrase", "type")),
        ] {
            let res = app.login_with(&body).await;
            res.assert_error(422, "VALIDATION_FAILED");
            assert_eq!(fields(&res), vec![expected], "{body}");
        }
        app.close().await;
    }
}

/// Newly issued words expire after `staffEnrollmentDays` if never used to sign
/// in; words that were already signed in with stay valid.
#[tokio::test]
async fn unused_words_expire_and_say_so() {
    for app in TestApp::engines().await {
        let unused = app
            .create_staff("quiet.one", StaffRole::Moderator, WORDS)
            .await;
        let used = app
            .create_staff("active.two", StaffRole::Moderator, "cedar harbor lantern")
            .await;
        app.passphrase_login("cedar harbor lantern")
            .await
            .assert_status(200);

        let expires = unused.enrollment_expires_at.unwrap();
        assert_eq!(expires, app.now() + Duration::days(7));
        app.advance(Duration::days(7));

        app.passphrase_login(WORDS)
            .await
            .assert_error(401, "ENROLLMENT_EXPIRED");
        app.passphrase_login("cedar harbor lantern")
            .await
            .assert_status(200);

        let items = app.get("/api/v1/admin/staff").admin().send().await.json()["items"]
            .as_array()
            .unwrap()
            .clone();
        let unused_row = items.iter().find(|i| i["loginId"] == "quiet.one").unwrap();
        assert_eq!(unused_row["needsReset"], true);
        assert_eq!(unused_row["enrollmentPending"], true);
        assert!(unused_row.get("passkeys").is_none());

        let used_row = items.iter().find(|i| i["loginId"] == "active.two").unwrap();
        assert_eq!(used_row["needsReset"], false);
        assert_eq!(used_row["enrollmentPending"], false);
        assert_eq!(used_row["enrollmentExpiresAt"], Value::Null);
        assert_eq!(account(&app, &used.id).await.enrollment_expires_at, None);
        app.close().await;
    }
}

/// An account whose digest was stored at another iteration count (the cost
/// was raised since) still signs in and is upgraded in place.
#[tokio::test]
async fn words_stored_at_another_cost_still_sign_in_and_upgrade() {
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
                    enrollment_expires_at: Some(app.now() + Duration::days(7)),
                    dev_seeded: false,
                },
                None,
                app.now(),
            )
            .await
            .unwrap();
        app.passphrase_login("amber falcon winter")
            .await
            .assert_error(401, "INVALID_CREDENTIALS");
        let ok = app.passphrase_login(WORDS).await;
        ok.assert_status(200);
        assert_eq!(ok.json()["account"]["loginId"], "old.cost");
        let upgraded = account(&app, &staff.id).await;
        assert_eq!(
            upgraded.passphrase_iterations,
            Some(i64::from(configured.get()))
        );
        assert_eq!(
            upgraded.passphrase_digest.as_deref(),
            Some(crypto.stored(WORDS).digest.as_str())
        );
        assert_eq!(upgraded.enrollment_expires_at, None);
        app.passphrase_login(WORDS).await.assert_status(200);
        app.close().await;
    }
}

/// Signed-in staff can rotate (re-issue) their own three words on
/// `/api/v1/admin/account/passphrase`: requires current words, ends other
/// sessions, re-issues the caller's token with its original expiry, and
/// rejects stale sessions if the account changed concurrently.
#[tokio::test]
async fn holders_rotate_their_own_passphrase() {
    for app in TestApp::engines().await {
        let staff = app
            .create_staff("self.serve", StaffRole::Moderator, WORDS)
            .await;
        let _someone_else = app
            .create_staff("someone.else", StaffRole::Moderator, "coral river stone")
            .await;
        let signed_in = app.passphrase_login(WORDS).await;
        signed_in.assert_status(200);
        let expires_at = signed_in.json()["expiresAt"].clone();
        let token = token_of(&signed_in);
        let other = token_of(&app.passphrase_login(WORDS).await);

        let me = app.get("/api/v1/admin/account").staff(&token).send().await;
        me.assert_status(200);
        assert_eq!(me.json()["account"]["loginId"], "self.serve");
        assert!(me.json().get("passkeys").is_none());
        assert!(me.json().get("totpPending").is_none());
        assert_eq!(me.json()["sessionExpiresAt"], expires_at);

        let rotate = |tok: &str, body: Value| {
            let request = app
                .post("/api/v1/admin/account/passphrase")
                .ip(&app.next_ip())
                .header("x-hz-client", "maui")
                .staff(tok)
                .json(&body);
            async move { request.send().await }
        };

        // Validation errors.
        for body in [json!({}), json!({"currentPassphrase": 7})] {
            let res = rotate(&token, body).await;
            res.assert_error(422, "VALIDATION_FAILED");
            assert_eq!(fields(&res), vec![field("currentPassphrase", "type")]);
        }

        // Wrong words (including another staff account's words) change nothing.
        for bad in ["amber falcon winter", "coral river stone", "", "two words"] {
            let res = rotate(&token, json!({"currentPassphrase": bad})).await;
            res.assert_error(401, "INVALID_CREDENTIALS");
            assert!(res.set_cookie("46hz_admin").is_none());
            assert!(res.json().get("passphrase").is_none());
        }
        assert_eq!(role_of(&app, &token).await, "MODERATOR");
        assert_eq!(role_of(&app, &other).await, "MODERATOR");

        // Rotating succeeds with normalized current words, ends other sessions,
        // and re-issues the caller's token keeping its original expiry.
        app.advance(Duration::minutes(20));
        let rotated = rotate(
            &token,
            json!({"currentPassphrase": " AMBER-falcon  window "}),
        )
        .await;
        rotated.assert_status(200);
        assert_eq!(rotated.header("cache-control"), Some("no-store"));
        assert!(rotated.set_cookie("46hz_admin").is_some());
        let body = rotated.json();
        let fresh = issued_words(&body);
        assert_ne!(fresh, WORDS);
        assert_eq!(body["session"]["expiresAt"], expires_at);
        assert_eq!(body["session"]["role"], "MODERATOR");
        let renewed = body["session"]["staffToken"].as_str().unwrap().to_owned();
        assert_ne!(renewed, token);

        // Previous sessions died; the reissued session and the new words work.
        assert_eq!(role_of(&app, &token).await, Value::Null);
        assert_eq!(role_of(&app, &other).await, Value::Null);
        assert_eq!(role_of(&app, &renewed).await, "MODERATOR");
        app.passphrase_login(WORDS)
            .await
            .assert_error(401, "INVALID_CREDENTIALS");
        app.passphrase_login(&fresh).await.assert_status(200);
        let after = account(&app, &staff.id).await;
        assert_eq!(after.enrollment_expires_at, None);
        assert!(!after.dev_seeded);
        assert_eq!(
            events(&app, &staff.id).await,
            ["CREATED", "TOTP_ENABLED", "PASSPHRASE_CHANGED"]
        );

        // Stale session after an admin reset gets 401 UNAUTHENTICATED without
        // rotating again or issuing a token.
        let version_before_reset = after.credential_version;
        let reset = app
            .post(&format!("/api/v1/admin/staff/{}/reset", staff.id))
            .admin()
            .send()
            .await;
        reset.assert_status(200);
        let reset_words = issued_words(&reset.json());
        assert_eq!(
            account(&app, &staff.id).await.credential_version,
            version_before_reset + 1
        );
        let stale = rotate(&renewed, json!({"currentPassphrase": reset_words})).await;
        stale.assert_error(401, "UNAUTHENTICATED");
        assert!(stale.set_cookie("46hz_admin").is_none());
        assert!(stale.json().get("passphrase").is_none());
        assert_eq!(
            account(&app, &staff.id).await.credential_version,
            version_before_reset + 1
        );
        app.close().await;
    }
}

#[tokio::test]
async fn admins_create_and_reset_other_accounts() {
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
        assert_eq!(body["account"]["enrollmentPending"], true);
        assert_eq!(
            body["account"]["enrollmentExpiresAt"],
            hz_server::api::rfc3339(app.now() + Duration::days(7)).as_str()
        );
        for retired in ["passkeys", "totpEnabled", "locked"] {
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

        // First sign-in clears enrollmentPending and enrollmentExpiresAt.
        let signed = app.passphrase_login(&words).await;
        signed.assert_status(200);
        let holder = token_of(&signed);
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
        assert_eq!(row["enrollmentPending"], false);
        assert_eq!(row["enrollmentExpiresAt"], Value::Null);
        assert_eq!(row["needsReset"], false);

        // A reset replaces the words and ends every live session.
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
        assert_eq!(role_of(&app, &holder).await, Value::Null);
        app.passphrase_login(&words)
            .await
            .assert_error(401, "INVALID_CREDENTIALS");
        app.passphrase_login(&fresh).await.assert_status(200);

        // A reset of a DISABLED account leaves it DISABLED: its new words
        // sign in only once an admin enables it.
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
        app.passphrase_login(&parked)
            .await
            .assert_error(401, "INVALID_CREDENTIALS");
        patch(json!({"status": "ACTIVE"})).await.assert_status(200);
        app.passphrase_login(&parked).await.assert_status(200);
        assert_eq!(
            events(&app, &id).await,
            [
                "CREATED",
                "TOTP_ENABLED",
                "RESET",
                "TOTP_DISABLED",
                "TOTP_ENABLED",
                "DISABLED",
                "RESET",
                "TOTP_DISABLED",
                "ENABLED",
                "TOTP_ENABLED"
            ]
        );
        app.close().await;
    }
}

/// Both three-word sign-in (`POST /admin/login`) and self-rotation
/// (`POST /admin/account/passphrase`) share `admin_login:<ip>`.
#[tokio::test]
async fn login_and_rotation_share_the_admin_login_limit() {
    for app in TestApp::engines_with(|b| {
        b.settings(|s| {
            s.admin_login_max_requests = 3;
            s.admin_login_window_seconds = 300;
        })
    })
    .await
    {
        let ip = "203.0.113.70";
        for _ in 0..3 {
            app.post("/api/v1/admin/login")
                .ip(ip)
                .json(&json!({"passphrase": "amber falcon winter"}))
                .send()
                .await
                .assert_error(401, "INVALID_CREDENTIALS");
        }
        app.post("/api/v1/admin/login")
            .ip(ip)
            .json(&json!({"passphrase": "local dev admin"}))
            .send()
            .await
            .assert_error(429, "RATE_LIMITED");

        let staff = app
            .create_staff("limited.one", StaffRole::Moderator, WORDS)
            .await;
        let token = app.token_for(&staff).await;
        app.post("/api/v1/admin/account/passphrase")
            .ip(ip)
            .staff(&token)
            .json(&json!({"currentPassphrase": WORDS}))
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
        let victim = app
            .create_staff("victim", StaffRole::Moderator, WORDS)
            .await;
        let token = token_of(&app.passphrase_login(WORDS).await);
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
        app.passphrase_login(WORDS)
            .await
            .assert_error(401, "INVALID_CREDENTIALS");

        // Enabled again; a role change kills the new token too.
        patch(&victim.id, json!({"status": "ACTIVE"}))
            .await
            .assert_status(200);
        let moderator = token_of(&app.passphrase_login(WORDS).await);
        let promoted = patch(&victim.id, json!({"role": "ADMIN"})).await;
        assert_eq!(promoted.json()["role"], "ADMIN");
        assert_eq!(role_of(&app, &moderator).await, Value::Null);
        let admin = token_of(&app.passphrase_login(WORDS).await);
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
        app.passphrase_login(WORDS)
            .await
            .assert_error(401, "INVALID_CREDENTIALS");

        // Another instance disables an account: no broadcast here, but the
        // next request and the next heartbeat ask the database.
        let other_words = "elsewhere river pine";
        let other = app
            .create_staff("elsewhere", StaffRole::Admin, other_words)
            .await;
        let other_token = token_of(&app.passphrase_login(other_words).await);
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
        let theirs = app.token_for(&second).await;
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
    assert_eq!(dev_admin.enrollment_expires_at, None);
    let old_token = app.admin_token();

    // Development accounts sign in directly with their public words.
    let first = app.passphrase_login("local dev admin").await;
    first.assert_status(200);
    assert_eq!(first.json()["account"]["loginId"], "admin");
    assert_eq!(first.json()["role"], "ADMIN");
    let moderator = app.passphrase_login("local dev moderator").await;
    moderator.assert_status(200);
    assert_eq!(moderator.json()["account"]["loginId"], "moderator");

    // A real admin next to them.
    let real_words = "real admin lantern";
    let real = app
        .create_staff("real.admin", StaffRole::Admin, real_words)
        .await;
    let real_token = app.token_for(&real).await;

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
            push: None,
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
    for words in ["local dev admin", "local dev moderator"] {
        app.passphrase_login(words)
            .await
            .assert_error(401, "INVALID_CREDENTIALS");
    }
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

    // Enabling an emptied account is refused: it has no working words. A reset
    // issues words (the account stays DISABLED), then it can be enabled and
    // sign in.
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
    app.passphrase_login(&words)
        .await
        .assert_error(401, "INVALID_CREDENTIALS");
    enable().await.assert_status(200);
    let ordinary = app.passphrase_login(&words).await;
    ordinary.assert_status(200);
    assert_eq!(ordinary.json()["account"]["loginId"], "moderator");
    let after = account(&app, &target).await;
    assert!(!after.dev_seeded);
    assert!(after.has_passphrase() && after.enrollment_expires_at.is_none());

    // A development restart does not revive the disabled one (the account
    // exists), and leaves the reset one with its own words.
    let mut app = app;
    app.restart().await;
    app.passphrase_login("local dev admin")
        .await
        .assert_error(401, "INVALID_CREDENTIALS");
    app.passphrase_login("local dev moderator")
        .await
        .assert_error(401, "INVALID_CREDENTIALS");
    app.passphrase_login(&words).await.assert_status(200);
    app.close().await;
}

/// A production server never accepts a development account, whoever created
/// the row (a development process pointed at the production database, say):
/// not at sign-in and not at any request with its token.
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
    app.passphrase_login("local dev admin")
        .await
        .assert_error(401, "INVALID_CREDENTIALS");

    // The row appears while production runs.
    let planted = app
        .storage()
        .create_staff_account(
            NewStaffAccount {
                login_id: "admin".into(),
                display_name: "Dev admin".into(),
                role: StaffRole::Admin,
                passphrase: app.state.staff_crypto.stored("local dev admin"),
                enrollment_expires_at: None,
                dev_seeded: true,
            },
            None,
            app.now(),
        )
        .await
        .unwrap();
    assert!(planted.is_active());
    app.passphrase_login("local dev admin")
        .await
        .assert_error(401, "INVALID_CREDENTIALS");
    let token = app.token_for(&planted).await;
    assert_eq!(role_of(&app, &token).await, Value::Null);
    for path in [
        "/api/v1/admin/dashboard",
        "/api/v1/admin/staff",
        "/api/v1/admin/account",
    ] {
        app.get(path)
            .staff(&token)
            .send()
            .await
            .assert_error(401, "UNAUTHENTICATED");
    }
    app.post("/api/v1/admin/account/passphrase")
        .staff(&token)
        .json(&json!({"currentPassphrase": "local dev admin"}))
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

    // An ordinary account works, and may reset the planted one into an ordinary account.
    let real = app
        .create_staff("real.admin", StaffRole::Admin, WORDS)
        .await;
    let real_token = token_of(&app.passphrase_login(WORDS).await);
    assert_eq!(role_of(&app, &real_token).await, "ADMIN");
    assert_eq!(real.created_by, None);
    let reset = app
        .post(&format!("/api/v1/admin/staff/{}/reset", planted.id))
        .staff(&real_token)
        .send()
        .await;
    reset.assert_status(200);
    let words = issued_words(&reset.json());
    app.passphrase_login(&words).await.assert_status(200);
    app.passphrase_login("local dev admin")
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
        .find(|line| line.starts_with(&format!("sign-in words for {login_id} (")))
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
