//! The authenticator app of staff accounts end to end: the second step of a
//! sign-in (registering an app with its first code, every code once, tickets
//! that end with time and with any change of the account, the budgets of
//! wrong codes), the idle lock of a console (only a person's own activity
//! moves it, a code opens it, crisis alerts go on behind it) and moving to
//! another app on `/api/v1/admin/account/authenticator`.

mod flow;

use std::time::Duration as StdDuration;

use chrono::Duration;
use flow::*;
use hz_core::StaffRole;
use hz_core::totp::{SECRET_LEN, TotpSecret, code_at, step_at};
use hz_server::api::rfc3339;
use hz_server::rate_limit::keys;
use hz_server::testing::{TestApp, TestResponse};
use hz_storage::{StaffAccessLogQuery, StaffAccount};
use serde_json::{Value, json};

const WAIT: StdDuration = StdDuration::from_secs(5);
const WORDS: &str = "amber falcon window";

/// The secret as an authenticator app reads it from the key on the page.
fn typed_key(base32: &str) -> TotpSecret {
    const ALPHABET: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    assert_eq!(base32.len(), 32, "{base32}");
    let (mut bytes, mut buffer, mut bits) = (Vec::with_capacity(SECRET_LEN), 0u32, 0u32);
    for c in base32.chars() {
        let value = ALPHABET.find(c).expect("base32");
        buffer = (buffer << 5) | u32::try_from(value).unwrap();
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            bytes.push(u8::try_from((buffer >> bits) & 0xff).unwrap());
        }
    }
    TotpSecret::from_bytes(&bytes).expect("20 bytes")
}

async fn account(app: &TestApp, id: &str) -> StaffAccount {
    app.storage()
        .get_staff_account(id)
        .await
        .unwrap()
        .expect("the account exists")
}

async fn words(app: &TestApp, words: &str) -> TestResponse {
    app.login_with(&json!({"passphrase": words})).await
}

async fn send(app: &TestApp, path: &str, token: Option<&str>, body: Value) -> TestResponse {
    let request = app
        .post(path)
        .ip(&app.next_ip())
        .header("x-hz-client", "maui")
        .json(&body);
    match token {
        Some(token) => request.staff(token).send().await,
        None => request.send().await,
    }
}

async fn second_step(app: &TestApp, ticket: &Value, code: &str) -> TestResponse {
    let body = json!({"ticket": ticket, "code": code});
    send(app, "/api/v1/admin/login/code", None, body).await
}

async fn session(app: &TestApp, token: &str) -> Value {
    let res = app.get("/api/v1/admin/session").staff(token).send().await;
    res.assert_status(200);
    res.json()
}

fn token_of(res: &TestResponse) -> String {
    res.assert_status(200);
    res.json()["staffToken"]
        .as_str()
        .expect("a staffToken for a native client")
        .to_owned()
}

/// Six digits that are not a code of `secret` around now.
fn wrong_code(app: &TestApp, secret: &TotpSecret) -> String {
    let near: Vec<String> = (-2..=2)
        .map(|by| code_at(secret, step_at(app.now()) + by))
        .collect();
    (0..)
        .map(|n| format!("{n:06}"))
        .find(|code| !near.contains(code))
        .unwrap()
}

#[tokio::test]
async fn the_first_sign_in_registers_an_app_with_its_first_code() {
    for app in TestApp::engines().await {
        let staff = app
            .create_staff("first.one", StaffRole::Moderator, WORDS)
            .await;
        let first = words(&app, WORDS).await;
        first.assert_status(202);
        assert_eq!(first.header("cache-control"), Some("no-store"));
        assert!(first.set_cookie("46hz_admin").is_none(), "not signed in");
        let step = first.json();
        assert!(step.get("staffToken").is_none() && step.get("role").is_none());
        assert_eq!(
            step["expiresAt"],
            rfc3339(app.now() + Duration::minutes(15))
        );
        let app_to_add = &step["enrollment"];
        assert_eq!(app_to_add["issuer"], "46Hz");
        assert_eq!(app_to_add["accountName"], "first.one");
        let key = app_to_add["secret"].as_str().unwrap();
        let uri = app_to_add["otpauthUri"].as_str().unwrap();
        assert!(
            uri.starts_with("otpauth://totp/46Hz:first.one?") && uri.contains(key),
            "{uri}"
        );
        let rows = app_to_add["qrRows"].as_array().unwrap();
        assert!(rows.len() >= 21);
        assert!(
            rows.iter()
                .all(|r| r.as_str().is_some_and(|r| r.len() == rows.len()))
        );
        // Nothing is stored for a sign-in nobody finished.
        assert_eq!(account(&app, &staff.id).await, staff);

        // A wrong code changes nothing, and the ticket keeps working.
        let secret = typed_key(key);
        let refused = second_step(&app, &step["ticket"], &wrong_code(&app, &secret)).await;
        refused.assert_error(401, "STAFF_CODE_INVALID");
        assert!(refused.set_cookie("46hz_admin").is_none());
        assert_eq!(account(&app, &staff.id).await, staff);
        app.advance(Duration::minutes(14));
        let code = app.code_now(&secret);
        let spaced = format!("{} {}", &code[..3], &code[3..]);
        let done = second_step(&app, &step["ticket"], &spaced).await;
        done.assert_status(200);
        assert!(done.set_cookie("46hz_admin").is_some());
        assert_eq!(done.json()["account"]["id"], staff.id.as_str());
        assert_eq!(
            done.json()["expiresAt"],
            rfc3339(app.now() + Duration::hours(12))
        );
        assert_eq!(session(&app, &token_of(&done)).await["role"], "MODERATOR");
        let after = account(&app, &staff.id).await;
        let stored = after.authenticator.clone().unwrap();
        assert!(stored.secret.starts_with("enc:v1:") && !stored.secret.contains(key));
        assert_eq!(stored.enabled_at, app.now());
        assert_eq!(after.enrollment_expires_at, None);
        assert_eq!(app.authenticator_of(&staff.id).await, Some(secret.clone()));
        let events = app
            .storage()
            .list_staff_account_events(&staff.id, 0)
            .await
            .unwrap();
        assert_eq!(events[0].action.as_str(), "TOTP_ENABLED");
        assert_eq!(events[0].actor_id.as_deref(), Some(staff.id.as_str()));
        // The app is registered: its ticket registers nothing again.
        second_step(&app, &step["ticket"], &code)
            .await
            .assert_error(401, "STAFF_SIGN_IN_EXPIRED");

        // From now on the code of that app is asked for, each one once.
        let next = words(&app, WORDS).await;
        next.assert_status(202);
        let next = next.json();
        assert!(next.get("enrollment").is_none());
        assert_eq!(next["expiresAt"], rfc3339(app.now() + Duration::minutes(5)));
        second_step(&app, &next["ticket"], &code)
            .await
            .assert_error(401, "STAFF_CODE_INVALID");
        app.advance(Duration::seconds(30));
        second_step(&app, &next["ticket"], &app.code_now(&secret))
            .await
            .assert_status(200);
        app.close().await;
    }
}

#[tokio::test]
async fn a_ticket_ends_with_time_and_with_any_change_of_the_account() {
    for app in TestApp::engines().await {
        let staff = app
            .create_staff("ticket.one", StaffRole::Moderator, WORDS)
            .await;
        for (body, missing) in [
            // (Without one the code is taken alone: tests/staff_code_alone.rs.)
            (json!({"ticket": 7, "code": "123456"}), "ticket"),
            (json!({"ticket": "x", "code": 123_456}), "code"),
        ] {
            let res = send(&app, "/api/v1/admin/login/code", None, body).await;
            res.assert_error(422, "VALIDATION_FAILED");
            assert_eq!(fields(&res), vec![field(missing, "type")]);
        }
        second_step(&app, &json!("not-a-ticket"), "123456")
            .await
            .assert_error(401, "STAFF_SIGN_IN_EXPIRED");

        // Two browsers offer an app each: the first one registered wins.
        let (one, other) = (
            words(&app, WORDS).await.json(),
            words(&app, WORDS).await.json(),
        );
        assert_ne!(one["enrollment"]["secret"], other["enrollment"]["secret"]);
        let key = |step: &Value| typed_key(step["enrollment"]["secret"].as_str().unwrap());
        second_step(&app, &one["ticket"], &app.code_now(&key(&one)))
            .await
            .assert_status(200);
        second_step(&app, &other["ticket"], &app.code_now(&key(&other)))
            .await
            .assert_error(401, "STAFF_SIGN_IN_EXPIRED");

        let secret = key(&one);
        app.advance(Duration::minutes(1));
        let late = words(&app, WORDS).await.json();
        app.advance(Duration::minutes(5));
        second_step(&app, &late["ticket"], &app.code_now(&secret))
            .await
            .assert_error(401, "STAFF_SIGN_IN_EXPIRED");

        // A reset between the two steps: new words, and the app is gone.
        let before = words(&app, WORDS).await.json();
        let reset = app
            .post(&format!("/api/v1/admin/staff/{}/reset", staff.id))
            .admin()
            .send()
            .await;
        reset.assert_status(200);
        assert_eq!(reset.json()["account"]["authenticatorSince"], Value::Null);
        second_step(&app, &before["ticket"], &app.code_now(&secret))
            .await
            .assert_error(401, "STAFF_SIGN_IN_EXPIRED");
        let fresh = reset.json()["passphrase"].as_str().unwrap().to_owned();
        assert!(words(&app, &fresh).await.json().get("enrollment").is_some());
        app.passphrase_login(&fresh).await.assert_status(200);
        assert_ne!(app.authenticator_of(&staff.id).await, Some(secret));
        app.close().await;
    }
}

#[tokio::test]
async fn wrong_codes_run_out_for_a_while_and_then_for_a_day() {
    let app = TestApp::new().await;
    let staff = app
        .create_staff("guess.one", StaffRole::Moderator, WORDS)
        .await;
    app.passphrase_login(WORDS).await.assert_status(200);
    let secret = app.authenticator_of(&staff.id).await.unwrap();
    app.forget_used_codes(&staff.id).await;
    app.advance(Duration::minutes(1));
    let ticket = words(&app, WORDS).await.json()["ticket"].clone();
    let wrong = wrong_code(&app, &secret);
    // Whatever the address: the tries are the account's.
    for _ in 0..5 {
        second_step(&app, &ticket, &wrong)
            .await
            .assert_error(401, "STAFF_CODE_INVALID");
    }
    let refused = second_step(&app, &ticket, &app.code_now(&secret)).await;
    refused.assert_error(429, "RATE_LIMITED");
    let wait: u64 = refused.header("retry-after").unwrap().parse().unwrap();
    assert!((1..=300).contains(&wait), "{wait}");

    // The next windows go on counting the wrong ones, up to twenty a day.
    let tries = keys::staff_code(&staff.id, staff.credential_version);
    for n in 5..20 {
        if n % 5 == 0 {
            app.state.rate_limiter.forget(&tries);
        }
        second_step(&app, &ticket, &wrong)
            .await
            .assert_error(401, "STAFF_CODE_INVALID");
    }
    app.state.rate_limiter.forget(&tries);
    let refused = second_step(&app, &ticket, &app.code_now(&secret)).await;
    refused.assert_error(429, "RATE_LIMITED");
    let wait: u64 = refused.header("retry-after").unwrap().parse().unwrap();
    assert!(wait > 23 * 3600, "{wait}");
    // A reset gives the holder a fresh start at once.
    let reset = app
        .post(&format!("/api/v1/admin/staff/{}/reset", staff.id))
        .admin()
        .send()
        .await;
    let fresh = reset.json()["passphrase"].as_str().unwrap().to_owned();
    app.passphrase_login(&fresh).await.assert_status(200);
    app.close().await;
}

/// Entries of `staff_id` in the staff access log as `task outcome`, newest
/// first.
async fn entries(app: &TestApp, staff_id: &str) -> Vec<String> {
    let query = StaffAccessLogQuery {
        staff_id: Some(staff_id.to_owned()),
        page: 0,
        page_size: 100,
        ..StaffAccessLogQuery::default()
    };
    let page = app.storage().list_staff_access_logs(query).await.unwrap();
    page.rows
        .iter()
        .map(|r| format!("{} {}", r.task, r.outcome.as_str()))
        .collect()
}

#[tokio::test]
async fn a_console_left_alone_locks_and_opens_again_with_a_code() {
    for app in
        TestApp::engines_with(|b| b.config(|c| c.sse_heartbeat = StdDuration::from_millis(150)))
            .await
    {
        let staff = app.create_staff("idle.one", StaffRole::Admin, WORDS).await;
        let signed_in = app.passphrase_login(WORDS).await;
        let token = token_of(&signed_in);
        let secret = app.authenticator_of(&staff.id).await.unwrap();
        let dashboard = || async {
            app.get("/api/v1/admin/dashboard")
                .staff(&token)
                .send()
                .await
        };
        let open = session(&app, &token).await;
        assert_eq!(open["locked"], false);
        assert_eq!(open["lockInSeconds"], 30 * 60);
        // The page keeps its stream open the whole time.
        let mut stream = app
            .get("/api/v1/events/stream")
            .staff(&token)
            .stream()
            .await;
        assert_eq!(stream.status, 200);

        // The console's own refetches are no activity; a person's is.
        app.advance(Duration::minutes(29));
        dashboard().await.assert_status(200);
        assert_eq!(session(&app, &token).await["lockInSeconds"], 60);
        let touched = send(
            &app,
            "/api/v1/admin/session/activity",
            Some(&token),
            json!({}),
        )
        .await;
        touched.assert_status(200);
        assert_eq!(
            touched.json(),
            json!({"locked": false, "lockInSeconds": 1800})
        );
        app.advance(Duration::minutes(29));
        dashboard().await.assert_status(200);

        // A minute later nobody was there: everything but the way back in is
        // refused, MCP included.
        app.advance(Duration::minutes(1));
        dashboard().await.assert_error(423, "STAFF_LOCKED");
        app.get("/api/v1/admin/account")
            .staff(&token)
            .send()
            .await
            .assert_error(423, "STAFF_LOCKED");
        send(
            &app,
            "/api/v1/admin/session/activity",
            Some(&token),
            json!({}),
        )
        .await
        .assert_error(423, "STAFF_LOCKED");
        app.post("/api/v1/mcp")
            .peer("203.0.113.80:5000".parse().unwrap())
            .staff(&token)
            .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}))
            .send()
            .await
            .assert_status(401);
        let locked = session(&app, &token).await;
        assert_eq!(locked["locked"], true);
        assert_eq!(locked["lockInSeconds"], Value::Null);
        assert_eq!(locked["role"], "ADMIN");
        assert_eq!(locked["account"]["loginId"], "idle.one");
        let me = app
            .get("/api/v1/session/me")
            .staff(&token)
            .send()
            .await
            .json();
        assert_eq!(me["staffRole"], "ADMIN", "the page can offer to open it");
        assert!(
            !me["availableLocales"].to_string().contains("debug"),
            "but it has none of the role's powers"
        );

        // A crisis still reaches the moderator who stepped away, on the open
        // stream and on one the browser opened again: that something came in,
        // not what it says.
        let mut reopened = app
            .get("/api/v1/events/stream")
            .staff(&token)
            .stream()
            .await;
        assert_eq!(reopened.status, 200);
        let writer = app.onboard().await;
        let letter = submitted_letter(&app, &writer, &format!("{LETTER} [HIGH]")).await;
        for stream in [&mut stream, &mut reopened] {
            let alert = stream.next_event("moderation.alert", WAIT).await.unwrap();
            assert!(alert.contains(&letter), "{alert}");
            assert!(!alert.contains("lonely"), "{alert}");
        }
        app.get(&format!("/api/v1/admin/letters/{letter}"))
            .staff(&token)
            .send()
            .await
            .assert_error(423, "STAFF_LOCKED");

        // The code opens it with the same token and the same end.
        app.forget_used_codes(&staff.id).await;
        let unlock = |code: String| {
            let (app, token) = (&app, token.as_str());
            async move {
                let body = json!({"code": code});
                send(app, "/api/v1/admin/session/unlock", Some(token), body).await
            }
        };
        unlock(wrong_code(&app, &secret))
            .await
            .assert_error(401, "STAFF_CODE_INVALID");
        dashboard().await.assert_error(423, "STAFF_LOCKED");
        let code = app.code_now(&secret);
        let opened = unlock(code.clone()).await;
        opened.assert_status(200);
        assert_eq!(
            opened.json(),
            json!({"locked": false, "lockInSeconds": 1800})
        );
        dashboard().await.assert_status(200);
        assert_eq!(
            session(&app, &token).await["expiresAt"],
            signed_in.json()["expiresAt"]
        );
        // Another tab that was slower finds it open.
        unlock(code.clone()).await.assert_status(200);

        // Locked by hand: at once, and the used code does not open it.
        let by_hand = send(&app, "/api/v1/admin/session/lock", Some(&token), json!({})).await;
        by_hand.assert_status(200);
        assert_eq!(
            by_hand.json(),
            json!({"locked": true, "lockInSeconds": null})
        );
        dashboard().await.assert_error(423, "STAFF_LOCKED");
        unlock(code).await.assert_error(401, "STAFF_CODE_INVALID");
        app.advance(Duration::seconds(30));
        unlock(app.code_now(&secret)).await.assert_status(200);

        // The setting counts at once, for consoles that are open too.
        app.set_settings(|s| s.staff_idle_lock_minutes = 5);
        assert_eq!(session(&app, &token).await["lockInSeconds"], 5 * 60);
        app.advance(Duration::minutes(5));
        dashboard().await.assert_error(423, "STAFF_LOCKED");

        // The log tells the lock's story, without the pings.
        let log = entries(&app, &staff.id).await;
        assert!(
            !log.iter().any(|e| e.contains("/session/activity")),
            "{log:?}"
        );
        for expected in [
            "GET /api/v1/admin/dashboard DENIED",
            "POST /api/v1/admin/session/unlock DENIED",
            "POST /api/v1/admin/session/unlock ALLOWED",
            "POST /api/v1/admin/session/lock ALLOWED",
            "POST /api/v1/admin/login ALLOWED",
            "POST /api/v1/admin/login/code ALLOWED",
        ] {
            assert!(log.iter().any(|e| e == expected), "{expected}: {log:?}");
        }

        // A locked console can still be signed out, and is gone then, stream
        // and all.
        app.post("/api/v1/admin/logout")
            .staff(&token)
            .send()
            .await
            .assert_status(204);
        assert!(stream.ends_within(WAIT).await, "signed out");
        assert_eq!(session(&app, &token).await["role"], Value::Null);
        for (path, body) in [
            ("/api/v1/admin/session/unlock", json!({"code": "123456"})),
            ("/api/v1/admin/session/lock", json!({})),
            ("/api/v1/admin/session/activity", json!({})),
        ] {
            send(&app, path, Some(&token), body)
                .await
                .assert_error(401, "UNAUTHENTICATED");
        }
        app.close().await;
    }
}

/// Development accounts (public words, never in production) have no app:
/// they sign in with the words alone and never lock.
#[tokio::test]
async fn development_accounts_need_no_code_and_never_lock() {
    let app = TestApp::new().await;
    let signed_in = words(&app, "local dev admin").await;
    let token = token_of(&signed_in);
    let locked = send(&app, "/api/v1/admin/session/lock", Some(&token), json!({})).await;
    assert_eq!(
        locked.json(),
        json!({"locked": false, "lockInSeconds": null})
    );
    app.advance(Duration::hours(11));
    let state = session(&app, &token).await;
    assert_eq!(
        (&state["locked"], &state["lockInSeconds"]),
        (&json!(false), &Value::Null)
    );
    app.get("/api/v1/admin/dashboard")
        .staff(&token)
        .send()
        .await
        .assert_status(200);
    let body = json!({"code": "123456"});
    send(
        &app,
        "/api/v1/admin/account/authenticator",
        Some(&token),
        body,
    )
    .await
    .assert_error(401, "STAFF_SIGN_IN_EXPIRED");
    app.close().await;
}

#[tokio::test]
async fn holders_move_to_another_app() {
    const START: &str = "/api/v1/admin/account/authenticator";
    const CONFIRM: &str = "/api/v1/admin/account/authenticator/confirm";
    for app in TestApp::engines().await {
        let staff = app
            .create_staff("new.phone", StaffRole::Moderator, WORDS)
            .await;
        let registered = app.now();
        let signed_in = app.passphrase_login(WORDS).await;
        let (token, other) = (
            token_of(&signed_in),
            token_of(&app.passphrase_login(WORDS).await),
        );
        let old = app.authenticator_of(&staff.id).await.unwrap();
        let me = app.get("/api/v1/admin/account").staff(&token).send().await;
        assert_eq!(me.json()["authenticatorSince"], rfc3339(registered));

        app.advance(Duration::minutes(10));
        let body = json!({"code": wrong_code(&app, &old)});
        send(&app, START, Some(&token), body)
            .await
            .assert_error(401, "STAFF_CODE_INVALID");
        let code = app.code_now(&old);
        let started = send(&app, START, Some(&token), json!({"code": code})).await;
        started.assert_status(200);
        assert_eq!(started.header("cache-control"), Some("no-store"));
        // That code is used up, and nothing else changed yet.
        send(&app, START, Some(&token), json!({"code": code}))
            .await
            .assert_error(401, "STAFF_CODE_INVALID");
        assert_eq!(app.authenticator_of(&staff.id).await, Some(old.clone()));
        let step = started.json();
        let new = typed_key(step["enrollment"]["secret"].as_str().unwrap());
        assert_ne!(new, old);

        // Neither the old app's code nor the ticket of a sign-in confirms it.
        let confirm = |ticket: &Value, code: String| {
            let (app, token) = (&app, token.as_str());
            let body = json!({"ticket": ticket, "code": code});
            async move { send(app, CONFIRM, Some(token), body).await }
        };
        confirm(&step["ticket"], app.code_now(&old))
            .await
            .assert_error(401, "STAFF_CODE_INVALID");
        let sign_in = words(&app, WORDS).await.json();
        confirm(&sign_in["ticket"], app.code_now(&new))
            .await
            .assert_error(401, "STAFF_SIGN_IN_EXPIRED");
        app.forget_used_codes(&staff.id).await;
        let changed = confirm(&step["ticket"], app.code_now(&new)).await;
        changed.assert_status(200);
        assert!(changed.set_cookie("46hz_admin").is_some());
        assert_eq!(
            changed.json()["expiresAt"],
            signed_in.json()["expiresAt"],
            "no call extends a session"
        );
        let renewed = token_of(&changed);
        for dead in [&token, &other] {
            assert_eq!(session(&app, dead).await["role"], Value::Null);
        }
        let open = session(&app, &renewed).await;
        assert_eq!(
            (&open["role"], &open["locked"]),
            (&json!("MODERATOR"), &json!(false))
        );
        assert_eq!(app.authenticator_of(&staff.id).await, Some(new.clone()));
        let list = app.get("/api/v1/admin/staff").admin().send().await.json();
        let row = list["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["loginId"] == "new.phone")
            .unwrap()
            .clone();
        assert_eq!(row["authenticatorSince"], rfc3339(app.now()));

        // The next sign-in takes the new app's code only.
        app.advance(Duration::minutes(1));
        let ticket = words(&app, WORDS).await.json()["ticket"].clone();
        second_step(&app, &ticket, &app.code_now(&old))
            .await
            .assert_error(401, "STAFF_CODE_INVALID");
        second_step(&app, &ticket, &app.code_now(&new))
            .await
            .assert_status(200);
        app.close().await;
    }
}
