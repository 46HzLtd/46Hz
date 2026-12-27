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

/// Of the guesses that arrive together no more are looked at than the address
/// may make: the right ones among the rest sign nobody in.
#[tokio::test]
async fn guesses_that_arrive_together_are_judged_one_after_the_other() {
    let app = TestApp::new().await;
    let mut secrets = Vec::new();
    for n in 0..6 {
        let secret = TotpSecret::generate();
        with_app(&app, &format!("holder.{n}"), &secret).await;
        secrets.push(secret);
    }
    let bad = wrong(&app, &secrets.iter().collect::<Vec<_>>());
    let codes = std::iter::repeat_n(bad, 8).chain(secrets.iter().map(|s| app.code_now(s)));
    let tries = codes.map(|code| {
        let request = app
            .post(CODE)
            .ip("203.0.113.5")
            .json(&json!({ "code": code }));
        async move { request.send().await.status }
    });
    let answers = futures::future::join_all(tries).await;
    assert!(answers.iter().all(|status| *status == 401), "{answers:?}");
    app.close().await;
}

/// ... and people who sign in at the same moment do not run into each other's
/// tries, which count until they are judged.
#[tokio::test]
async fn right_codes_that_arrive_together_all_sign_in() {
    for app in TestApp::engines().await {
        let mut codes = Vec::new();
        for n in 0..12 {
            let secret = TotpSecret::generate();
            with_app(&app, &format!("holder.{n}"), &secret).await;
            codes.push(app.code_now(&secret));
        }
        // Two of the same digits would rightly refuse both.
        codes.sort();
        codes.dedup();
        let tries = codes.iter().map(|code| {
            let request = app
                .post(CODE)
                .ip("203.0.113.5")
                .json(&json!({ "code": code }));
            async move { request.send().await.status }
        });
        let answers = futures::future::join_all(tries).await;
        assert!(answers.iter().all(|status| *status == 200), "{answers:?}");
        app.close().await;
    }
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

/// What a browser keeps is new after every sign-in: a copy is a stranger's,
/// once the time is over in which the answer with the new id may have got lost.
#[tokio::test]
async fn a_copied_browser_id_is_worth_nothing_after_the_next_sign_in() {
    let app = TestApp::new().await;
    let secret = TotpSecret::generate();
    with_app(&app, "first.one", &secret).await;
    app.set_settings(|s| s.staff_code_ban_total = 2);
    let mut desk = Browser::at("192.0.2.1");
    signed_in_as(&desk.code(&app, &app.code_now(&secret)).await, "first.one");
    let mut copy = Browser {
        ip: "203.0.113.1".into(),
        device: desk.device.clone(),
    };
    // Strangers use up what everybody unknown has.
    for (ip, expected) in [
        ("203.0.113.2", "STAFF_CODE_INVALID"),
        ("203.0.113.3", "STAFF_WORDS_REQUIRED"),
    ] {
        Browser::at(ip)
            .code(&app, &wrong(&app, &[&secret]))
            .await
            .assert_error(401, expected);
    }
    assert_eq!(copy.offered(&app).await, "OPEN", "still the same");
    app.advance(Duration::seconds(30));
    signed_in_as(&desk.code(&app, &app.code_now(&secret)).await, "first.one");
    assert_ne!(copy.device, desk.device);
    // As if that answer had never arrived: the browser goes on with the old id,
    // and a refusal does not take away what it has.
    assert_eq!(copy.offered(&app).await, "OPEN");
    let kept = copy.device.clone();
    let refused = copy.code(&app, &wrong(&app, &[&secret])).await;
    refused.assert_status(401);
    assert!(refused.set_cookie(DEVICE).is_none());
    assert_eq!(copy.device, kept);
    app.advance(Duration::minutes(10));
    assert_eq!(copy.offered(&app).await, "WORDS_FIRST");
    assert_eq!(desk.offered(&app).await, "OPEN");
    app.close().await;
}

/// Whoever floods the sign-in from the same network uses up the network's
/// requests, not those of the browsers staff use there: with the code alone,
/// and with the words, which are the only way in when that is switched off.
#[tokio::test]
async fn a_flood_on_the_network_does_not_reach_known_browsers() {
    for code_alone in [true, false] {
        let app = TestApp::builder()
            .settings(|s| s.admin_login_max_requests = 1)
            .build()
            .await;
        app.set_settings(|s| s.staff_code_alone = code_alone);
        let secret = TotpSecret::generate();
        with_app(&app, "first.one", &secret).await;
        let mut desk = Browser::at("192.0.2.1");
        signed_in_as(
            &desk
                .words(&app, "firstone river stone", &app.code_now(&secret))
                .await,
            "first.one",
        );
        let mut guest = Browser::at("192.0.2.1");
        for _ in 0..60 {
            guest.code(&app, "12").await.assert_status(401);
        }
        let refused = guest.code(&app, "12").await;
        refused.assert_error(429, "RATE_LIMITED");
        assert!(refused.header("retry-after").is_some());
        let words = json!({"passphrase": "amber falcon winter"});
        for expected in [401, 429] {
            guest
                .send(&app, "/api/v1/admin/login", words.clone())
                .await
                .assert_status(expected);
        }
        // The desk still gets in: both limits of its network are used up.
        let first = desk
            .send(
                &app,
                "/api/v1/admin/login",
                json!({"passphrase": "amber falcon winter"}),
            )
            .await;
        first.assert_error(401, "INVALID_CREDENTIALS");
        if code_alone {
            app.advance(Duration::seconds(30));
            signed_in_as(&desk.code(&app, &app.code_now(&secret)).await, "first.one");
        }
        app.close().await;
    }
}

/// A whole centre signs in one after the other behind one address: right words
/// use nothing up there, wrong ones still do.
#[tokio::test]
async fn right_words_do_not_use_up_the_limit_of_an_address() {
    for ip in ["192.0.2.1", "2001:db8:46:1::1"] {
        let app = TestApp::builder()
            .settings(|s| s.admin_login_max_requests = 2)
            .build()
            .await;
        let secret = TotpSecret::generate();
        // More than an IPv6 /48 may have, too (sixteen times two).
        // (Sign-in words are letters.)
        let name = |n: u8| {
            let (a, b) = (char::from(b'a' + n / 26), char::from(b'a' + n % 26));
            format!("holder{a}{b}")
        };
        for n in 0..34 {
            with_app(&app, &name(n), &secret).await;
        }
        let login = |words: String| {
            let request = app
                .post("/api/v1/admin/login")
                .ip(ip)
                .json(&json!({ "passphrase": words }));
            async move { request.send().await.status }
        };
        let holder = |n: u8| login(format!("{} river stone", name(n)));
        for n in 0..33 {
            assert_eq!(holder(n).await, 202, "{ip} {n}");
        }
        assert_eq!(login("amber falcon winter".into()).await, 401);
        assert_eq!(holder(33).await, 202);
        assert_eq!(login("amber falcon winter".into()).await, 401);
        assert_eq!(holder(33).await, 429, "two wrong ones: that is the limit");
        app.close().await;
    }
}

/// Whoever knows somebody's words but has no code cannot go on for ever, and
/// uses up the limit of the address once that person's is.
#[tokio::test]
async fn the_words_of_one_person_have_a_limit_of_their_own() {
    let app = TestApp::builder()
        .settings(|s| s.admin_login_max_requests = 2)
        .build()
        .await;
    let secret = TotpSecret::generate();
    with_app(&app, "first.one", &secret).await;
    with_app(&app, "second.one", &secret).await;
    let login = |ip: &'static str, words: &'static str| {
        let request = app
            .post("/api/v1/admin/login")
            .ip(ip)
            .json(&json!({ "passphrase": words }));
        async move { request.send().await.status }
    };
    let first = "firstone river stone";
    for expected in [202, 202, 429, 429] {
        assert_eq!(login("192.0.2.1", first).await, expected);
    }
    assert_eq!(login("192.0.2.1", "secondone river stone").await, 429);
    // Wherever they come from; nobody else is concerned.
    assert_eq!(login("192.0.2.2", first).await, 429);
    assert_eq!(login("192.0.2.3", "secondone river stone").await, 202);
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
        (json!({"kind": "ADDRESS"}), "id", "type"),
        (json!({"id": "x"}), "kind", "type"),
        (json!({"kind": "COUNTRY", "id": "x"}), "kind", "enum"),
    ] {
        assert_eq!(
            lift(body).await.assert_status(422).error_fields(),
            [(field.to_owned(), code.to_owned())]
        );
    }
    // The address and the browser are one person's: either frees both.
    assert_eq!(desk.offered(&app).await, "WORDS_FIRST");
    let (kind, id) = (&bans["items"][1]["kind"], &bans["items"][1]["id"]);
    let left = lift(json!({"kind": kind, "id": id})).await;
    left.assert_status(200);
    assert_eq!(left.json()["items"], json!([]));
    assert_eq!(left.json()["wrong"], 3, "nobody gets more guesses by it");
    assert_eq!(desk.offered(&app).await, "OPEN");
    desk.code(&app, &bad)
        .await
        .assert_error(401, "STAFF_CODE_INVALID");
    assert_eq!(list("192.0.2.1").await["wrong"], 4);
    // There is no way to have all of them forgotten.
    lift(json!({})).await.assert_status(422);

    // What one person has collected gives new guesses when it is lifted: not
    // by themselves.
    let own = app.get("/api/v1/admin/session").admin().send().await.json()["account"]["id"].clone();
    lift(json!({"kind": "ACCOUNT", "id": own}))
        .await
        .assert_error(409, "SELF_CHANGE_REFUSED");
    lift(json!({"kind": "ACCOUNT", "id": "somebody-else"}))
        .await
        .assert_status(200);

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
