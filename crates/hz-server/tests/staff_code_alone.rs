//! Signing in with the six digits of an authenticator app alone
//! (`POST /api/v1/admin/login/code` without a ticket): whose code it is says
//! who signs in, from any browser; a connection that sent too many wrong ones
//! has to give the three words first; what admins see of it and lift; the
//! switch that asks everybody for both.

use chrono::Duration;
use hz_core::StaffRole;
use hz_core::totp::{TotpSecret, code_at, step_at};
use hz_server::testing::{TestApp, TestResponse};
use hz_storage::{StaffAccount, StaffAccountUpdate, StaffCodeUse, StaffLoginSuccess};
use serde_json::{Value, json};

const CODE: &str = "/api/v1/admin/login/code";
const DEVICE: &str = "46hz_staff_device";

/// A browser: its address and the cookie it keeps.
struct Browser {
    ip: String,
    device: Option<String>,
}

impl Browser {
    fn at(ip: &str) -> Self {
        Self {
            ip: ip.to_owned(),
            device: None,
        }
    }

    async fn send(&mut self, app: &TestApp, path: &str, body: Value) -> TestResponse {
        let mut request = app
            .post(path)
            .ip(&self.ip)
            .header("x-hz-client", "web")
            .json(&body);
        if let Some(device) = &self.device {
            request = request.cookie(&format!("{DEVICE}={device}"));
        }
        let res = request.send().await;
        if let Some(device) = res.cookie_value(DEVICE) {
            self.device = Some(device);
        }
        res
    }

    /// The six digits alone.
    async fn code(&mut self, app: &TestApp, code: &str) -> TestResponse {
        self.send(app, CODE, json!({ "code": code })).await
    }

    /// The three words, then the six digits.
    async fn words(&mut self, app: &TestApp, words: &str, code: &str) -> TestResponse {
        let first = self
            .send(app, "/api/v1/admin/login", json!({ "passphrase": words }))
            .await;
        first.assert_status(202);
        let ticket = first.json()["ticket"].clone();
        self.send(app, CODE, json!({ "ticket": ticket, "code": code }))
            .await
    }

    /// What the sign-in page offers here.
    async fn offered(&self, app: &TestApp) -> Value {
        let mut request = app.get("/api/v1/admin/session").ip(&self.ip);
        if let Some(device) = &self.device {
            request = request.cookie(&format!("{DEVICE}={device}"));
        }
        request.send().await.json()["codeAlone"].clone()
    }
}

/// An account with an app, as after its first sign-in.
async fn with_app(app: &TestApp, login_id: &str, secret: &TotpSecret) -> StaffAccount {
    let words = format!("{} river stone", login_id.replace('.', ""));
    let account = app
        .create_staff(login_id, StaffRole::Moderator, &words)
        .await;
    let sealed = app
        .state
        .staff_crypto
        .seal_authenticator(&account.id, secret);
    let registered = StaffLoginSuccess {
        credential_version: account.credential_version,
        upgraded_passphrase: None,
        code: StaffCodeUse::NewApp {
            secret: sealed,
            step: step_at(app.now()) - 10,
        },
    };
    assert!(
        app.storage()
            .record_staff_login_success(&account.id, registered, app.now())
            .await
            .unwrap()
    );
    account
}

/// Six digits nobody's app shows around now.
fn wrong(app: &TestApp, secrets: &[&TotpSecret]) -> String {
    let near: Vec<String> = secrets
        .iter()
        .flat_map(|s| (-2..=2).map(|by| code_at(s, step_at(app.now()) + by)))
        .collect();
    (0..)
        .map(|n| format!("{n:06}"))
        .find(|code| !near.contains(code))
        .unwrap()
}

fn signed_in_as(res: &TestResponse, login_id: &str) {
    res.assert_status(200);
    assert_eq!(res.json()["account"]["loginId"], login_id);
    assert!(res.set_cookie("46hz_admin").is_some(), "the staff cookie");
    assert!(
        res.json().get("staffToken").is_none(),
        "no token for a page"
    );
}

#[tokio::test]
async fn whoever_shows_the_code_signs_in_from_any_browser() {
    for app in TestApp::engines().await {
        let nobody = Browser::at("192.0.2.1");
        // Development accounts have no app: the page asks for words.
        assert_eq!(nobody.offered(&app).await, "OFF");
        let (first, second) = (TotpSecret::generate(), TotpSecret::generate());
        with_app(&app, "first.one", &first).await;
        let two = with_app(&app, "second.one", &second).await;
        assert_eq!(nobody.offered(&app).await, "OPEN");

        let mut desk = Browser::at("192.0.2.1");
        let code = app.code_now(&first);
        let res = desk
            .code(&app, &format!("{} {}", &code[..3], &code[3..]))
            .await;
        signed_in_as(&res, "first.one");
        let cookie = res.set_cookie(DEVICE).expect("the browser is remembered");
        assert!(
            cookie.contains("; HttpOnly") && cookie.contains("; SameSite=Strict"),
            "{cookie}"
        );
        // Each code once, also in another browser; it is no guess either.
        let mut phone = Browser::at("198.51.100.7");
        for _ in 0..4 {
            phone
                .code(&app, &code)
                .await
                .assert_error(401, "STAFF_CODE_INVALID");
        }
        signed_in_as(
            &phone.code(&app, &app.code_now(&second)).await,
            "second.one",
        );
        // The next code of the same person, and a colleague at the same desk.
        app.advance(Duration::seconds(30));
        signed_in_as(&desk.code(&app, &app.code_now(&second)).await, "second.one");
        signed_in_as(&desk.code(&app, &app.code_now(&first)).await, "first.one");

        // Not six digits: a slip of the hand, never counted.
        for typed in ["", "12345", "1234567", "abcdef"] {
            Browser::at("203.0.113.9")
                .code(&app, typed)
                .await
                .assert_error(401, "STAFF_CODE_INVALID");
        }
        let mut stranger = Browser::at("203.0.113.9");
        stranger
            .code(&app, &wrong(&app, &[&first, &second]))
            .await
            .assert_error(401, "STAFF_CODE_INVALID");
        // Whoever may no longer sign in is not found by their code.
        let off = StaffAccountUpdate {
            status: Some(hz_core::StaffAccountStatus::Disabled),
            ..StaffAccountUpdate::default()
        };
        app.storage()
            .update_staff_account(&two.id, off, None, app.now())
            .await
            .unwrap();
        app.advance(Duration::seconds(60));
        phone
            .code(&app, &app.code_now(&second))
            .await
            .assert_error(401, "STAFF_CODE_INVALID");
        app.close().await;
    }
}

#[tokio::test]
async fn too_many_wrong_codes_ask_for_the_three_words_first() {
    for app in TestApp::engines().await {
        let secret = TotpSecret::generate();
        with_app(&app, "first.one", &secret).await;
        let bad = wrong(&app, &[&secret]);
        let mut desk = Browser::at("192.0.2.1");
        desk.code(&app, &bad)
            .await
            .assert_error(401, "STAFF_CODE_INVALID");
        desk.code(&app, &bad)
            .await
            .assert_error(401, "STAFF_CODE_INVALID");
        // The third is the last: the page goes over to the words at once.
        desk.code(&app, &bad)
            .await
            .assert_error(401, "STAFF_WORDS_REQUIRED");
        assert_eq!(desk.offered(&app).await, "WORDS_FIRST");
        // Refused unseen, a right code too, and a new browser at the address.
        let right = app.code_now(&secret);
        desk.code(&app, &right)
            .await
            .assert_error(401, "STAFF_WORDS_REQUIRED");
        Browser::at("192.0.2.1")
            .code(&app, &right)
            .await
            .assert_error(401, "STAFF_WORDS_REQUIRED");
        // The words and that same code sign in, and the code alone goes on here.
        signed_in_as(
            &desk.words(&app, "firstone river stone", &right).await,
            "first.one",
        );
        assert_eq!(desk.offered(&app).await, "OPEN");
        app.advance(Duration::seconds(30));
        signed_in_as(&desk.code(&app, &app.code_now(&secret)).await, "first.one");
        // Elsewhere nobody noticed.
        app.advance(Duration::seconds(30));
        signed_in_as(
            &Browser::at("198.51.100.7")
                .code(&app, &app.code_now(&secret))
                .await,
            "first.one",
        );
        app.close().await;
    }
}

#[tokio::test]
async fn a_great_many_addresses_close_it_for_strangers_only() {
    let app = TestApp::new().await;
    let secret = TotpSecret::generate();
    with_app(&app, "first.one", &secret).await;
    let mut desk = Browser::at("192.0.2.1");
    signed_in_as(&desk.code(&app, &app.code_now(&secret)).await, "first.one");
    let bad = wrong(&app, &[&secret]);
    // One /48 is one address, whatever /64 a guess comes from.
    for (n, expected) in [
        "STAFF_CODE_INVALID",
        "STAFF_CODE_INVALID",
        "STAFF_WORDS_REQUIRED",
    ]
    .into_iter()
    .enumerate()
    {
        Browser::at(&format!("2001:db8:1:{n}::1"))
            .code(&app, &bad)
            .await
            .assert_error(401, expected);
    }
    for n in 0..7 {
        let expected = if n < 6 {
            "STAFF_CODE_INVALID"
        } else {
            "STAFF_WORDS_REQUIRED"
        };
        Browser::at(&format!("203.0.113.{n}"))
            .code(&app, &bad)
            .await
            .assert_error(401, expected);
    }
    let fresh = Browser::at("198.51.100.7");
    assert_eq!(fresh.offered(&app).await, "WORDS_FIRST");
    // The browser staff signed in on goes on, wherever it is.
    app.advance(Duration::seconds(30));
    desk.ip = "198.51.100.8".into();
    signed_in_as(&desk.code(&app, &app.code_now(&secret)).await, "first.one");
    // A month later it is open to everybody again.
    app.advance(Duration::days(31));
    assert_eq!(fresh.offered(&app).await, "OPEN");
    app.close().await;
}

#[tokio::test]
async fn guesses_that_arrive_together_are_counted_one_after_the_other() {
    let app = TestApp::new().await;
    let secret = TotpSecret::generate();
    with_app(&app, "first.one", &secret).await;
    let bad = wrong(&app, &[&secret]);
    let body = json!({ "code": bad });
    let tries = (0..25).map(|_| app.post(CODE).ip("203.0.113.5").json(&body).send());
    let answers = futures::future::join_all(tries).await;
    let looked_at = app
        .storage()
        .list_staff_code_bans(hz_storage::StaffCodeLimits {
            device: 1,
            address: 1,
            total: 100,
            since: app.now() - Duration::days(1),
        })
        .await
        .unwrap()
        .wrong;
    assert_eq!(looked_at, 3, "no more than the address may");
    assert!(answers.iter().all(|a| a.status == 401));
    app.close().await;
}

/// Somebody whose own code is refused although it is right knows that a
/// colleague's app shows the same digits. It must be worth nothing.
#[tokio::test]
async fn the_same_digits_in_two_apps_open_neither() {
    let app = TestApp::new().await;
    let secret = TotpSecret::generate();
    with_app(&app, "first.one", &secret).await;
    with_app(&app, "second.one", &secret).await;
    let code = app.code_now(&secret);
    let elsewhere = |n: i32| Browser::at(&format!("192.0.2.{n}"));
    for n in 0..5 {
        elsewhere(n)
            .code(&app, &code)
            .await
            .assert_error(401, "STAFF_CODE_INVALID");
    }
    // It is used up for both: neither the words nor waiting revive it.
    let mut own = elsewhere(10);
    own.words(&app, "firstone river stone", &code)
        .await
        .assert_error(401, "STAFF_CODE_INVALID");
    app.advance(Duration::seconds(30));
    elsewhere(11)
        .code(&app, &code)
        .await
        .assert_error(401, "STAFF_CODE_INVALID");
    assert_eq!(elsewhere(12).offered(&app).await, "OPEN", "nobody guessed");

    // Nor does using the own one first leave the colleague's alone.
    let code = app.code_now(&secret);
    signed_in_as(
        &own.words(&app, "firstone river stone", &code).await,
        "first.one",
    );
    for n in 20..23 {
        elsewhere(n)
            .code(&app, &code)
            .await
            .assert_error(401, "STAFF_CODE_INVALID");
    }
    app.close().await;
}

/// What a browser keeps is new after every sign-in: a copy is a stranger's.
#[tokio::test]
async fn a_copied_browser_id_is_worth_nothing_after_the_next_sign_in() {
    let app = TestApp::new().await;
    let secret = TotpSecret::generate();
    with_app(&app, "first.one", &secret).await;
    app.set_settings(|s| s.staff_code_ban_total = 1);
    let mut desk = Browser::at("192.0.2.1");
    signed_in_as(&desk.code(&app, &app.code_now(&secret)).await, "first.one");
    let copy = Browser {
        ip: "203.0.113.1".into(),
        device: desk.device.clone(),
    };
    Browser::at("203.0.113.2")
        .code(&app, &wrong(&app, &[&secret]))
        .await
        .assert_error(401, "STAFF_WORDS_REQUIRED");
    assert_eq!(copy.offered(&app).await, "OPEN", "still the same");
    app.advance(Duration::seconds(30));
    signed_in_as(&desk.code(&app, &app.code_now(&secret)).await, "first.one");
    assert_ne!(copy.device, desk.device);
    assert_eq!(copy.offered(&app).await, "WORDS_FIRST");
    assert_eq!(desk.offered(&app).await, "OPEN");
    app.close().await;
}

/// Whoever floods the sign-in from the same network uses up the network's
/// requests, not those of the browsers staff use there.
#[tokio::test]
async fn a_flood_on_the_network_does_not_reach_known_browsers() {
    let app = TestApp::new().await;
    let secret = TotpSecret::generate();
    with_app(&app, "first.one", &secret).await;
    let mut desk = Browser::at("192.0.2.1");
    signed_in_as(&desk.code(&app, &app.code_now(&secret)).await, "first.one");
    // The first sign-in on the desk's browser was still one of a stranger.
    let mut guest = Browser::at("192.0.2.1");
    for _ in 0..59 {
        guest
            .code(&app, "12")
            .await
            .assert_error(401, "STAFF_CODE_INVALID");
    }
    let refused = guest.code(&app, "12").await;
    refused.assert_error(429, "RATE_LIMITED");
    assert!(refused.header("retry-after").is_some());
    let words = json!({"passphrase": "amber falcon winter"});
    for expected in [401, 401, 401, 401, 401, 429] {
        guest
            .send(&app, "/api/v1/admin/login", words.clone())
            .await
            .assert_status(expected);
    }
    app.advance(Duration::seconds(30));
    signed_in_as(&desk.code(&app, &app.code_now(&secret)).await, "first.one");
    app.advance(Duration::seconds(30));
    signed_in_as(
        &desk
            .words(&app, "firstone river stone", &app.code_now(&secret))
            .await,
        "first.one",
    );
    app.close().await;
}

/// A whole centre signs in one after the other behind one address: right words
/// use nothing up, wrong ones still do.
#[tokio::test]
async fn right_words_do_not_use_up_the_limit_of_an_address() {
    let app = TestApp::new().await;
    let secret = TotpSecret::generate();
    with_app(&app, "first.one", &secret).await;
    let login = |words: &'static str| {
        let request = app
            .post("/api/v1/admin/login")
            .ip("192.0.2.1")
            .json(&json!({ "passphrase": words }));
        async move { request.send().await.status }
    };
    for _ in 0..12 {
        assert_eq!(login("firstone river stone").await, 202);
    }
    for _ in 0..4 {
        assert_eq!(login("amber falcon winter").await, 401);
        assert_eq!(login("firstone river stone").await, 202);
    }
    assert_eq!(login("amber falcon winter").await, 401);
    assert_eq!(login("firstone river stone").await, 429);
    app.close().await;
}

/// A development account has no app: its words sign it in, and free its browser
/// like anybody's.
#[tokio::test]
async fn the_words_of_a_development_account_free_its_browser_too() {
    let app = TestApp::new().await;
    let secret = TotpSecret::generate();
    with_app(&app, "first.one", &secret).await;
    let mut desk = Browser::at("192.0.2.1");
    for _ in 0..3 {
        desk.code(&app, &wrong(&app, &[&secret])).await;
    }
    assert_eq!(desk.offered(&app).await, "WORDS_FIRST");
    let words = json!({"passphrase": "local dev moderator"});
    desk.send(&app, "/api/v1/admin/login", words)
        .await
        .assert_status(200);
    assert_eq!(desk.offered(&app).await, "OPEN");
    app.close().await;
}

#[tokio::test]
async fn admins_see_and_lift_bans_and_turn_it_off() {
    let app = TestApp::new().await;
    let secret = TotpSecret::generate();
    with_app(&app, "first.one", &secret).await;
    let bad = wrong(&app, &[&secret]);
    let mut desk = Browser::at("192.0.2.1");
    for _ in 0..3 {
        desk.code(&app, &bad).await;
    }
    let list = |ip: &'static str| {
        let app = &app;
        async move {
            let res = app
                .get("/api/v1/admin/code-bans")
                .admin()
                .ip(ip)
                .send()
                .await;
            res.assert_status(200);
            res.json()
        }
    };
    app.get("/api/v1/admin/code-bans")
        .moderator()
        .send()
        .await
        .assert_error(403, "FORBIDDEN");
    let bans = list("192.0.2.1").await;
    assert_eq!(
        (
            &bans["enabled"],
            &bans["wrong"],
            &bans["limit"],
            &bans["closed"],
            &bans["days"],
            &bans["accounts"]
        ),
        (
            &json!(true),
            &json!(3),
            &json!(10),
            &json!(false),
            &json!(30),
            &json!(1)
        )
    );
    // Ten guesses a month, a little over two codes in a million each.
    let chance = bans["yearlyChance"].as_f64().unwrap();
    assert!((chance - 0.000_264).abs() < 0.000_002, "{chance}");
    let kinds: Vec<_> = bans["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["kind"].clone(), b["wrong"].clone(), b["mine"].clone()))
        .collect();
    assert_eq!(
        kinds,
        [
            (json!("ADDRESS"), json!(3), json!(true)),
            (json!("DEVICE"), json!(3), json!(false)),
        ]
    );
    assert!(
        !bans.to_string().contains("192.0.2.1"),
        "no address: {bans}"
    );
    assert_eq!(list("192.0.2.2").await["items"][0]["mine"], false);

    let lift = |body: Value| {
        let app = &app;
        async move {
            app.post("/api/v1/admin/code-bans/lift")
                .admin()
                .json(&body)
                .send()
                .await
        }
    };
    for (body, field, code) in [
        (json!({"kind": "ADDRESS"}), "id", "required"),
        (json!({"id": "x"}), "kind", "required"),
        (json!({"kind": "COUNTRY", "id": "x"}), "kind", "enum"),
    ] {
        assert_eq!(
            lift(body).await.assert_status(422).error_fields(),
            [(field.to_owned(), code.to_owned())]
        );
    }
    for n in [1, 0] {
        assert_eq!(desk.offered(&app).await, "WORDS_FIRST");
        let (kind, id) = (&bans["items"][n]["kind"], &bans["items"][n]["id"]);
        let left = lift(json!({"kind": kind, "id": id})).await;
        left.assert_status(200);
        assert_eq!(left.json()["wrong"], 3, "nobody gets more guesses by it");
    }
    assert_eq!(desk.offered(&app).await, "OPEN");
    desk.code(&app, &bad)
        .await
        .assert_error(401, "STAFF_CODE_INVALID");
    lift(json!({})).await.assert_status(200);
    assert_eq!(list("192.0.2.1").await["wrong"], 0);

    // Off: both for everybody, and nothing is looked at.
    app.set_settings(|s| s.staff_code_alone = false);
    assert_eq!(desk.offered(&app).await, "OFF");
    let right = app.code_now(&secret);
    desk.code(&app, &right)
        .await
        .assert_error(401, "STAFF_WORDS_REQUIRED");
    signed_in_as(
        &desk.words(&app, "firstone river stone", &right).await,
        "first.one",
    );
    app.close().await;
}

/// The code of a moment ago counts, and the next one only seconds before its
/// time: nothing else vouches for it here.
#[tokio::test]
async fn about_two_codes_sign_in_alone_at_a_time() {
    let app = TestApp::new().await;
    let secret = TotpSecret::generate();
    with_app(&app, "first.one", &secret).await;
    let step = step_at(app.now());
    for (by, taken) in [(-2, false), (1, false), (-1, true), (0, true)] {
        let res = Browser::at(&format!("192.0.2.{}", by + 10))
            .code(&app, &code_at(&secret, step + by))
            .await;
        if taken {
            signed_in_as(&res, "first.one");
        } else {
            res.assert_error(401, "STAFF_CODE_INVALID");
        }
    }
    let to_next = 30 - app.now().timestamp().rem_euclid(30);
    app.advance(Duration::seconds(to_next - 5));
    let early = code_at(&secret, step + 1);
    signed_in_as(
        &Browser::at("192.0.2.20").code(&app, &early).await,
        "first.one",
    );
    app.close().await;
}

#[tokio::test]
async fn a_shared_code_is_the_one_of_whoever_uses_the_browser() {
    let app = TestApp::new().await;
    let secret = TotpSecret::generate();
    with_app(&app, "first.one", &secret).await;
    let mut desk = Browser::at("192.0.2.1");
    signed_in_as(&desk.code(&app, &app.code_now(&secret)).await, "first.one");
    // By an odd chance a colleague's app shows the same digits.
    with_app(&app, "second.one", &secret).await;
    app.advance(Duration::seconds(30));
    signed_in_as(&desk.code(&app, &app.code_now(&secret)).await, "first.one");
    app.advance(Duration::seconds(30));
    Browser::at("192.0.2.2")
        .code(&app, &app.code_now(&secret))
        .await
        .assert_error(401, "STAFF_CODE_INVALID");
    app.close().await;
}

/// Whoever signed in on a browser no longer opens it for guesses once their
/// account was reset (a lost device) or disabled.
#[tokio::test]
async fn a_reset_forgets_the_browsers_of_an_account() {
    let app = TestApp::new().await;
    let secret = TotpSecret::generate();
    let one = with_app(&app, "first.one", &secret).await;
    with_app(&app, "second.one", &TotpSecret::generate()).await;
    let mut desk = Browser::at("192.0.2.1");
    signed_in_as(&desk.code(&app, &app.code_now(&secret)).await, "first.one");
    app.set_settings(|s| s.staff_code_ban_total = 1);
    Browser::at("203.0.113.1")
        .code(&app, &wrong(&app, &[&secret]))
        .await
        .assert_error(401, "STAFF_WORDS_REQUIRED");
    assert_eq!(desk.offered(&app).await, "OPEN", "known: not concerned");
    app.post(&format!("/api/v1/admin/staff/{}/reset", one.id))
        .admin()
        .send()
        .await
        .assert_status(200);
    assert_eq!(desk.offered(&app).await, "WORDS_FIRST");
    app.close().await;
}
