//! Onboarding, recovery, code rotation, `me`, logout, preferences, the user
//! and staff extractors, device sessions, rate limits and client-IP modes.
//! Every scenario runs on the embedded engine and, with
//! `HZ_TEST_DATABASE_URL`, on Postgres.

use chrono::Duration;
use hz_core::{ModerationTargetType, StaffRole};
use hz_server::config::ClientIpMode;
use hz_server::testing::{TestApp, TestRequest, TestStream, TestUser, onboard_body};
use hz_storage::{ModerationLogQuery, SessionClient};
use serde_json::json;

const BROWSER_UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/130.0 Safari/537.36";

async fn me(app: &TestApp, user: &TestUser) -> serde_json::Value {
    let res = app.get("/api/v1/session/me").user(user).send().await;
    res.assert_status(200);
    res.json()
}

#[tokio::test]
async fn onboarding_issues_a_device_session_and_a_one_time_code() {
    for app in TestApp::engines().await {
        let res = app
            .post("/api/v1/session/onboard")
            .header("user-agent", BROWSER_UA)
            .ip("203.0.113.7")
            .json(&onboard_body(json!({"language":"en_US","ageRange":"ADULT","preferredReplyType":"JUST_BEING_HEARD"})))
            .send()
            .await;
        res.assert_status(201);
        let body = res.json();
        let user = &body["user"];
        assert_eq!(user["language"], "en_US");
        assert_eq!(user["ageRange"], "ADULT");
        assert_eq!(user["preferredReplyType"], "JUST_BEING_HEARD");
        assert!(user.get("trustScore").is_none(), "only staff see the score");
        assert_eq!(user["suspended"], false);
        assert_eq!(user["themePreference"], "system");
        assert_eq!(user["hasMigrationCode"], true);
        assert!(
            user["anonymousHandle"]
                .as_str()
                .unwrap()
                .starts_with("Letter ")
        );
        assert!(user.get("migrationCodeHash").is_none() && user.get("recentIps").is_none());
        let code = body["migrationCode"].as_str().unwrap();
        assert!(code.starts_with("46HZ-") && code.len() == 14, "{code}");
        // A browser gets the HttpOnly cookie only: no token in the body.
        assert!(body.get("sessionToken").is_none(), "{body}");
        assert!(body["sessionExpiresAt"].as_str().unwrap().ends_with('Z'));

        let session = res.set_cookie("46hz_session").unwrap();
        let token = res.cookie_value("46hz_session").unwrap();
        assert_eq!(token.len(), 43);
        assert_eq!(
            session,
            format!("46hz_session={token}; Path=/; Max-Age=15552000; SameSite=Lax; HttpOnly")
        );
        let locale = res.set_cookie("46hz_locale").unwrap();
        assert!(locale.starts_with("46hz_locale=en_US;") && !locale.contains("HttpOnly"));

        // Only digests at rest; the code resolves through the peppered hasher.
        let id = user["id"].as_str().unwrap();
        let stored = app
            .storage()
            .find_user_by_migration_hash(&app.state.code_hasher.hash(code))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored.id, id);
        let sessions = app.storage().list_sessions(id).await.unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].client, SessionClient::Web);
        assert_ne!(sessions[0].token_hash, token);
        let users = app.storage().list_users(0).await.unwrap();
        assert!(
            users
                .iter()
                .find(|u| u.id == id)
                .unwrap()
                .latest_origin
                .is_none(),
            "onboarding records no network origin"
        );

        // Cookie (web) and Bearer (MAUI) both authenticate.
        let cookie = app
            .get("/api/v1/session/me")
            .cookie(&format!("46hz_session={token}"))
            .send()
            .await;
        assert_eq!(cookie.json()["user"]["id"], id);
        let bearer = app.get("/api/v1/session/me").bearer(&token).send().await;
        assert_eq!(bearer.json()["user"]["id"], id);

        // Bearer clients (MAUI, WinUI, other) get the token in the body as well.
        for hint in ["maui", "winui", "other"] {
            let res = app
                .post("/api/v1/session/onboard")
                .header("user-agent", BROWSER_UA)
                .header("x-hz-client", hint)
                .ip(&app.next_ip())
                .json(&onboard_body(
                    json!({"ageRange":"ADULT","preferredReplyType":"COMFORT"}),
                ))
                .send()
                .await;
            res.assert_status(201);
            assert_eq!(
                res.json()["sessionToken"].as_str(),
                res.cookie_value("46hz_session").as_deref(),
                "{hint}"
            );
        }
        app.close().await;
    }
}

#[tokio::test]
async fn onboarding_validates_input() {
    let app = TestApp::new().await;
    let send = |body: serde_json::Value| {
        let ip = app.next_ip();
        let req = app.post("/api/v1/session/onboard").ip(&ip).json(&body);
        async move { req.send().await }
    };
    let missing = send(json!({})).await;
    missing.assert_error(422, "VALIDATION_FAILED");
    assert_eq!(
        missing.error_fields(),
        vec![
            ("ageRange".to_owned(), "type".to_owned()),
            ("preferredReplyType".to_owned(), "type".to_owned()),
            ("sensitiveConsent".to_owned(), "required".to_owned()),
            ("consentVersion".to_owned(), "type".to_owned())
        ]
    );
    let bad = send(onboard_body(
        json!({"language":"fr_FR","ageRange":5,"preferredReplyType":"HUGS"}),
    ))
    .await;
    assert_eq!(
        bad.error_fields(),
        vec![
            ("ageRange".to_owned(), "type".to_owned()),
            ("language".to_owned(), "enum".to_owned()),
            ("preferredReplyType".to_owned(), "enum".to_owned())
        ]
    );
    let debug = send(onboard_body(
        json!({"language":"debug","ageRange":"ADULT","preferredReplyType":"ADVICE"}),
    ))
    .await;
    assert_eq!(
        debug.error_fields(),
        vec![("language".to_owned(), "debug_requires_admin".to_owned())]
    );

    // ADMIN may onboard in debug: stored as the default locale, cookie = debug.
    let admin = app
        .post("/api/v1/session/onboard")
        .ip(&app.next_ip())
        .admin()
        .json(&onboard_body(
            json!({"language":"debug","ageRange":"UNDER_18","preferredReplyType":"ADVICE"}),
        ))
        .send()
        .await;
    admin.assert_status(201);
    assert_eq!(admin.json()["user"]["language"], "ko_KR");
    assert_eq!(admin.cookie_value("46hz_locale").as_deref(), Some("debug"));

    // Theme cookie seeds the stored theme; empty language → default.
    let themed = app
        .post("/api/v1/session/onboard")
        .ip(&app.next_ip())
        .cookie("46hz_theme=dark")
        .json(&onboard_body(
            json!({"language":"","ageRange":"ADULT","preferredReplyType":"COMFORT"}),
        ))
        .send()
        .await;
    themed.assert_status(201);
    assert_eq!(themed.json()["user"]["themePreference"], "dark");
    assert_eq!(themed.json()["user"]["language"], "ko_KR");

    // Transport errors are 400.
    let plain = app
        .post("/api/v1/session/onboard")
        .raw_body("text/plain", r#"{"ageRange":"ADULT"}"#)
        .send()
        .await;
    plain.assert_error(400, "BAD_REQUEST");
    let malformed = app
        .post("/api/v1/session/onboard")
        .raw_body("application/json", "{oops")
        .send()
        .await;
    malformed.assert_error(400, "BAD_REQUEST");
    let huge = app
        .post("/api/v1/session/onboard")
        .raw_body(
            "application/json",
            format!("{{\"x\":\"{}\"}}", "a".repeat(70 * 1024)),
        )
        .send()
        .await;
    huge.assert_error(400, "BAD_REQUEST");
    app.close().await;
}

/// P10: an account exists only with the separate consent to the processing
/// of sensitive information, and the consent is stored with it.
#[tokio::test]
async fn onboarding_needs_the_sensitive_information_consent() {
    for app in TestApp::engines().await {
        let users_before = app.storage().list_users(0).await.unwrap().len();
        let send = |body: serde_json::Value| {
            let ip = app.next_ip();
            let req = app
                .post("/api/v1/session/onboard")
                .ip(&ip)
                .header("x-hz-client", "maui")
                .json(&body);
            async move { req.send().await }
        };
        let base = json!({"ageRange":"ADULT","preferredReplyType":"COMFORT"});
        let with = |extra: serde_json::Value| {
            let mut body = base.clone();
            for (key, value) in extra.as_object().unwrap() {
                body[key.as_str()] = value.clone();
            }
            body
        };
        let version = hz_core::SENSITIVE_CONSENT_VERSION;

        // No consent, a refused consent and a consent that is not a boolean.
        for (body, expected) in [
            (with(json!({"consentVersion": version})), "required"),
            (
                with(json!({"sensitiveConsent": false, "consentVersion": version})),
                "required",
            ),
            (
                with(json!({"sensitiveConsent": null, "consentVersion": version})),
                "required",
            ),
            (
                with(json!({"sensitiveConsent": "true", "consentVersion": version})),
                "type",
            ),
            (
                with(json!({"sensitiveConsent": 1, "consentVersion": version})),
                "type",
            ),
        ] {
            let res = send(body.clone()).await;
            res.assert_error(422, "VALIDATION_FAILED");
            assert_eq!(
                res.error_fields(),
                vec![("sensitiveConsent".to_owned(), expected.to_owned())],
                "{body}"
            );
            assert!(res.set_cookies().is_empty(), "no cookie: {body}");
            assert!(res.json().get("sessionToken").is_none());
        }

        // The version of the wording must be there and be shaped like one.
        let no_version = send(with(json!({"sensitiveConsent": true}))).await;
        assert_eq!(
            no_version.error_fields(),
            vec![("consentVersion".to_owned(), "type".to_owned())]
        );
        for bad in [
            json!(""),
            json!("   "),
            json!("2026 11"),
            json!("버전"),
            json!("a".repeat(33)),
        ] {
            let res = send(with(
                json!({"sensitiveConsent": true, "consentVersion": bad}),
            ))
            .await;
            res.assert_error(422, "VALIDATION_FAILED");
            assert_eq!(
                res.error_fields(),
                vec![("consentVersion".to_owned(), "invalid".to_owned())],
                "{bad}"
            );
        }
        let not_text = send(with(json!({"sensitiveConsent": true, "consentVersion": 7}))).await;
        assert_eq!(
            not_text.error_fields(),
            vec![("consentVersion".to_owned(), "type".to_owned())]
        );
        assert_eq!(
            app.storage().list_users(0).await.unwrap().len(),
            users_before,
            "a refused onboarding creates no user"
        );

        // With the consent: the account, and the consent stored with it.
        let ok = send(with(
            json!({"sensitiveConsent": true, "consentVersion": version}),
        ))
        .await;
        ok.assert_status(201);
        let body = ok.json();
        let id = body["user"]["id"].as_str().unwrap();
        let stored = app.storage().get_user(id).await.unwrap().unwrap();
        assert_eq!(stored.sensitive_consent_at, Some(app.now()));
        assert_eq!(stored.consent_version.as_deref(), Some(version));
        // The profile is unchanged (compat baseline): no consent field in it.
        assert!(body["user"].get("sensitiveConsentAt").is_none());
        assert!(body["user"].get("consentVersion").is_none());

        // A client built with another wording says its own version, trimmed.
        let other = send(with(
            json!({"sensitiveConsent": true, "consentVersion": " 2027-01_v2.1 "}),
        ))
        .await;
        other.assert_status(201);
        let id = other.json()["user"]["id"].as_str().unwrap().to_owned();
        let stored = app.storage().get_user(&id).await.unwrap().unwrap();
        assert_eq!(stored.consent_version.as_deref(), Some("2027-01_v2.1"));
        assert_eq!(
            app.storage().list_users(0).await.unwrap().len(),
            users_before + 2
        );
        app.close().await;
    }
}

/// An app built before the consent (API schema 10) posts neither consent
/// field and can never send them. Instead of a validation error it cannot
/// fix, it is told to update, in words in the person's language, since such
/// a build does not know the code; nothing is created. A body with one of the
/// two fields (or either set to `null`) is a current client's and gets the
/// validation error as before, and so does a body with other mistakes.
#[tokio::test]
async fn apps_built_before_the_consent_are_told_to_update() {
    for app in TestApp::engines().await {
        let users_before = app.storage().list_users(0).await.unwrap().len();
        let send = |body: serde_json::Value, accept_language: &str| {
            let ip = app.next_ip();
            let req = app
                .post("/api/v1/session/onboard")
                .ip(&ip)
                .header("x-hz-client", "maui")
                .header("accept-language", accept_language)
                .json(&body);
            async move { req.send().await }
        };
        // What a MAUI or WinUI build from before the consent sends.
        let old = json!({"ageRange":"ADULT","preferredReplyType":"COMFORT"});
        let with = |extra: serde_json::Value| {
            let mut body = old.clone();
            for (key, value) in extra.as_object().unwrap() {
                body[key.as_str()] = value.clone();
            }
            body
        };
        let key = "error.CLIENT_UPDATE_REQUIRED";
        let mut messages = Vec::new();
        for (body, accept_language, locale) in [
            (old.clone(), "ko-KR,ko;q=0.9,en;q=0.8", "ko_KR"),
            (old.clone(), "en-US,en;q=0.9", "en_US"),
            (old.clone(), "zh-CN,zh;q=0.9", "zh_CN"),
            // The app's language in the body comes before the header.
            (with(json!({"language": "en_US"})), "ko-KR", "en_US"),
        ] {
            let res = send(body.clone(), accept_language).await;
            res.assert_error(422, "CLIENT_UPDATE_REQUIRED");
            let json = res.json();
            let message = json["error"]["message"].as_str().unwrap().to_owned();
            assert_eq!(
                message,
                hz_core::i18n::t(locale, key),
                "{body} {accept_language}"
            );
            assert_ne!(message, key, "a translated text, not the key");
            assert!(res.error_fields().is_empty(), "{json}");
            assert!(res.set_cookies().is_empty(), "no session or locale cookie");
            assert!(json.get("sessionToken").is_none() && json.get("migrationCode").is_none());
            messages.push((locale, message));
        }
        assert!(messages[0].1.contains("업데이트"), "{}", messages[0].1);
        assert!(messages[1].1.contains("update"), "{}", messages[1].1);
        assert_ne!(messages[0].1, messages[1].1);
        assert_eq!(messages[3], messages[1]);

        // A current client that sends the consent wrong, or only half of it,
        // still gets the validation error, without words.
        let version = hz_core::SENSITIVE_CONSENT_VERSION;
        for (body, expected) in [
            (
                with(json!({"sensitiveConsent": true})),
                vec![("consentVersion", "type")],
            ),
            (
                with(json!({"consentVersion": version})),
                vec![("sensitiveConsent", "required")],
            ),
            (
                with(json!({"sensitiveConsent": false})),
                vec![("sensitiveConsent", "required"), ("consentVersion", "type")],
            ),
            (
                with(json!({"sensitiveConsent": null, "consentVersion": null})),
                vec![("sensitiveConsent", "required"), ("consentVersion", "type")],
            ),
            // Other mistakes keep the full list, the missing consent included.
            (
                json!({"ageRange": "ADULT"}),
                vec![
                    ("preferredReplyType", "type"),
                    ("sensitiveConsent", "required"),
                    ("consentVersion", "type"),
                ],
            ),
            (
                with(json!({"language": "fr_FR"})),
                vec![
                    ("language", "enum"),
                    ("sensitiveConsent", "required"),
                    ("consentVersion", "type"),
                ],
            ),
        ] {
            let res = send(body.clone(), "en-US").await;
            res.assert_error(422, "VALIDATION_FAILED");
            let expected: Vec<(String, String)> = expected
                .into_iter()
                .map(|(f, c)| (f.to_owned(), c.to_owned()))
                .collect();
            assert_eq!(res.error_fields(), expected, "{body}");
            assert!(res.json()["error"].get("message").is_none(), "{body}");
            assert!(res.set_cookies().is_empty(), "{body}");
        }
        // Under 14 is still answered first, consent or not.
        send(
            json!({"ageRange":"UNDER_14","preferredReplyType":"COMFORT"}),
            "en-US",
        )
        .await
        .assert_error(403, "UNDER_14");
        assert_eq!(
            app.storage().list_users(0).await.unwrap().len(),
            users_before,
            "a refused onboarding creates no user"
        );
        app.close().await;
    }
}

/// P10: choosing "under 14" creates no account and stores nothing, whatever
/// else the request says. The support directory answers without a session.
#[tokio::test]
async fn under_14_is_refused_and_nothing_is_stored() {
    for app in TestApp::engines().await {
        let users_before = app.storage().list_users(0).await.unwrap().len();
        let origins_before = app.storage().origin_stats(app.now()).await.unwrap();
        for body in [
            // A complete request with the consent.
            onboard_body(json!({"ageRange":"UNDER_14","preferredReplyType":"COMFORT"})),
            // Without the consent, with invalid fields, with nothing else.
            json!({"ageRange":"UNDER_14","preferredReplyType":"COMFORT"}),
            json!({"ageRange":"UNDER_14","language":"fr_FR","preferredReplyType":"HUGS","sensitiveConsent":"yes"}),
            json!({"ageRange":" UNDER_14 "}),
        ] {
            for client in ["web", "maui", "winui"] {
                let res = app
                    .post("/api/v1/session/onboard")
                    .ip(&app.next_ip())
                    .header("x-hz-client", client)
                    .json(&body)
                    .send()
                    .await;
                res.assert_error(403, "UNDER_14");
                assert!(res.error_fields().is_empty(), "{body}");
                assert!(
                    res.set_cookies().is_empty(),
                    "no session or locale cookie: {:?}",
                    res.set_cookies()
                );
                let json = res.json();
                assert!(json.get("user").is_none() && json.get("sessionToken").is_none());
                assert!(json.get("migrationCode").is_none());
            }
        }
        // Not a stored or a response value.
        assert_eq!(hz_core::AgeRange::parse("UNDER_14"), None);
        assert_eq!(
            app.storage().list_users(0).await.unwrap().len(),
            users_before,
            "no user row"
        );
        assert_eq!(
            app.storage().origin_stats(app.now()).await.unwrap(),
            origins_before,
            "no origin record"
        );

        // The support screen needs no session: the directory answers anyone.
        let support = app.get("/api/v1/support-resources").send().await;
        support.assert_status(200);
        let config = app.get("/api/v1/config/public").send().await;
        config.assert_status(200);

        // An older person still onboards from the same address afterwards.
        app.onboard().await;
        app.close().await;
    }
}

#[tokio::test]
async fn onboarding_and_recovery_are_rate_limited_per_ip() {
    let app = TestApp::builder()
        .settings(|s| s.admin_login_max_requests = 2)
        .build()
        .await;
    let body = onboard_body(json!({"ageRange":"ADULT","preferredReplyType":"COMFORT"}));
    for _ in 0..2 {
        app.post("/api/v1/session/onboard")
            .ip("192.0.2.1")
            .json(&body)
            .send()
            .await
            .assert_status(201);
    }
    let limited = app
        .post("/api/v1/session/onboard")
        .ip("192.0.2.1")
        .json(&body)
        .send()
        .await;
    limited.assert_error(429, "RATE_LIMITED");
    let retry: u64 = limited.header("retry-after").unwrap().parse().unwrap();
    assert!((1..=300).contains(&retry), "{retry}");
    app.post("/api/v1/session/onboard")
        .ip("192.0.2.2")
        .json(&body)
        .send()
        .await
        .assert_status(201);

    app.close().await;
}

/// One IPv6 /48 is 65,536 /64s: rotating through them must not multiply the
/// guessing budget of recovery, staff login and onboarding. Each /64 keeps
/// its own limit and the /48 as a whole gets 16 times that.
#[tokio::test]
async fn ipv6_allocations_share_an_aggregate_budget() {
    let app = TestApp::builder()
        .settings(|s| s.admin_login_max_requests = 2)
        .build()
        .await;
    let recover = |ip: String| {
        let request = app
            .post("/api/v1/session/recover")
            .ip(&ip)
            .json(&json!({"migrationCode": "46HZ-AAAA-AAAA"}));
        async move { request.send().await }
    };
    // Staff sign-in words that find no account.
    let staff = |ip: String| {
        let request = app
            .post("/api/v1/admin/login")
            .ip(&ip)
            .json(&json!({"passphrase": "nobody knows these"}));
        async move { request.send().await }
    };
    let onboard = |ip: String| {
        let request = app
            .post("/api/v1/session/onboard")
            .ip(&ip)
            .json(&onboard_body(
                json!({"ageRange":"ADULT","preferredReplyType":"COMFORT"}),
            ));
        async move { request.send().await }
    };
    // 16 /64s x 2 guesses each: all inside their own and the /48's budget.
    for n in 0..16 {
        for i in 0..2 {
            let ip = format!("2001:db8:4848:{n:x}::{:x}", i + 1);
            recover(ip.clone()).await.assert_error(401, "INVALID_CODE");
            staff(ip.clone())
                .await
                .assert_error(401, "INVALID_CREDENTIALS");
            onboard(ip).await.assert_status(201);
        }
    }
    // A fresh /64 of the same /48 meets the spent aggregate (any address).
    let next = "2001:db8:4848:10::1".to_owned();
    recover(next.clone())
        .await
        .assert_error(429, "RATE_LIMITED");
    staff(next.clone()).await.assert_error(429, "RATE_LIMITED");
    onboard(next).await.assert_error(429, "RATE_LIMITED");
    // Another /48, IPv4 and IPv4-mapped clients are unaffected.
    recover("2001:db8:4849::1".to_owned())
        .await
        .assert_error(401, "INVALID_CODE");
    recover("198.51.100.7".to_owned())
        .await
        .assert_error(401, "INVALID_CODE");
    staff("::ffff:198.51.100.8".to_owned())
        .await
        .assert_error(401, "INVALID_CREDENTIALS");
    app.close().await;
}

/// A non-ASCII byte in a client-sent `X-Forwarded-For` entry must not hide
/// the entry the proxy appended: the request keeps its own rate-limit key
/// (and, see `tests/origin.rs`, its own sealed origin).
#[tokio::test]
async fn non_ascii_forwarded_entries_keep_the_proxy_appended_client() {
    let app = TestApp::builder()
        .settings(|s| s.admin_login_max_requests = 2)
        .build()
        .await;
    let onboard = |forwarded: Option<&str>| {
        let mut request = app.post("/api/v1/session/onboard").json(&onboard_body(
            json!({"ageRange":"ADULT","preferredReplyType":"COMFORT"}),
        ));
        if let Some(forwarded) = forwarded {
            request = request.ip(forwarded);
        }
        async move { request.send().await }
    };
    // Two onboardings from 203.0.113.60 behind the junk entries spend its
    // budget; the same client without junk is then limited too...
    onboard(Some("é, 203.0.113.60")).await.assert_status(201);
    onboard(Some("\u{e9}\u{e9}, 203.0.113.60"))
        .await
        .assert_status(201);
    onboard(Some("203.0.113.60"))
        .await
        .assert_error(429, "RATE_LIMITED");
    onboard(Some("é, 203.0.113.60"))
        .await
        .assert_error(429, "RATE_LIMITED");
    // Another client behind the same kind of junk is unaffected.
    onboard(Some("é, 203.0.113.61")).await.assert_status(201);

    // Without a parsable proxy entry the socket peer is the key (never "no
    // key"): two of these share the peer's budget, the third is limited.
    onboard(Some("é")).await.assert_status(201);
    onboard(None).await.assert_status(201);
    onboard(Some("203.0.113.9, é"))
        .await
        .assert_error(429, "RATE_LIMITED");

    // Staff sign-in (the login limiter) and recovery use the same keys.
    for ip in ["é, 203.0.113.62", "203.0.113.62"] {
        app.post("/api/v1/admin/login")
            .ip(ip)
            .json(&json!({"passphrase": "nobody knows these"}))
            .send()
            .await
            .assert_error(401, "INVALID_CREDENTIALS");
    }
    app.post("/api/v1/admin/login")
        .ip("é, 203.0.113.62")
        .json(&json!({"passphrase": "local dev admin"}))
        .send()
        .await
        .assert_error(429, "RATE_LIMITED");
    app.post("/api/v1/admin/login")
        .ip("203.0.113.62")
        .json(&json!({}))
        .send()
        .await
        .assert_error(429, "RATE_LIMITED");
    for ip in ["é, 203.0.113.63", "203.0.113.63"] {
        app.post("/api/v1/session/recover")
            .ip(ip)
            .json(&json!({"migrationCode": "46HZ-AAAA-AAAA"}))
            .send()
            .await
            .assert_error(401, "INVALID_CODE");
    }
    app.post("/api/v1/session/recover")
        .ip("é, 203.0.113.63")
        .json(&json!({"migrationCode": "46HZ-AAAA-AAAA"}))
        .send()
        .await
        .assert_error(429, "RATE_LIMITED");
    app.close().await;
}

/// Recovery with the factory limits (5 per 5 minutes): failures and
/// successes count alike, so a known code cannot reset a guessing budget,
/// and the limit is checked before the code (even a correct code is refused
/// while limited).
#[tokio::test]
async fn recovery_successes_never_reset_the_limit() {
    for app in TestApp::engines().await {
        assert_eq!(app.state.settings().admin_login_max_requests, 5);
        let user = app.onboard().await;
        let recover = |code: &str| {
            let req = app
                .post("/api/v1/session/recover")
                .ip("192.0.2.9")
                .json(&json!({"migrationCode": code}));
            async move { req.send().await }
        };
        for _ in 0..4 {
            recover("46HZ-AAAA-AAAA")
                .await
                .assert_error(401, "INVALID_CODE");
        }
        recover(&user.migration_code).await.assert_status(200);
        let sixth = recover(&user.migration_code).await;
        sixth.assert_error(429, "RATE_LIMITED");
        assert!(sixth.header("retry-after").is_some());
        recover("46HZ-AAAA-AAAA")
            .await
            .assert_error(429, "RATE_LIMITED");
        // Another client is unaffected.
        app.post("/api/v1/session/recover")
            .ip("192.0.2.10")
            .json(&json!({"migrationCode": user.migration_code}))
            .send()
            .await
            .assert_status(200);
        app.close().await;
    }
}

#[tokio::test]
async fn rotating_the_code_is_rate_limited_per_user() {
    let app = TestApp::new().await;
    let user = app.onboard().await;
    let other = app.onboard().await;
    for _ in 0..5 {
        app.post("/api/v1/session/rotate-code")
            .user(&user)
            .send()
            .await
            .assert_status(200);
    }
    let limited = app
        .post("/api/v1/session/rotate-code")
        .user(&user)
        .send()
        .await;
    limited.assert_error(429, "RATE_LIMITED");
    assert!(limited.header("retry-after").is_some());
    app.post("/api/v1/session/rotate-code")
        .user(&other)
        .send()
        .await
        .assert_status(200);
    app.close().await;
}

#[tokio::test]
async fn recovery_adds_a_device_and_keeps_the_others() {
    for app in TestApp::engines().await {
        let web = app.onboard().await;
        let body_variants = [
            web.migration_code.to_lowercase(),
            web.migration_code[5..].to_owned(),
            web.migration_code[5..].replace('-', ""),
        ];
        let mut tokens = vec![web.token.clone()];
        for (i, code) in body_variants.iter().enumerate() {
            let res = app
                .post("/api/v1/session/recover")
                .ip(&app.next_ip())
                .header("x-hz-client", "maui")
                .json(&json!({"migrationCode": format!("  {code} ")}))
                .send()
                .await;
            res.assert_status(200);
            let body = res.json();
            assert_eq!(body["user"]["id"], web.id.as_str(), "variant {i}");
            let token = body["sessionToken"].as_str().unwrap().to_owned();
            assert!(!tokens.contains(&token));
            assert_eq!(
                res.cookie_value("46hz_session").as_deref(),
                Some(token.as_str())
            );
            assert_eq!(res.cookie_value("46hz_locale").as_deref(), Some("ko_KR"));
            tokens.push(token);
        }
        // Every device stays signed in (contract §9: recovery no longer logs out others).
        for token in &tokens {
            let res = app.get("/api/v1/session/me").bearer(token).send().await;
            assert_eq!(res.json()["user"]["id"], web.id.as_str());
        }
        let sessions = app.storage().list_sessions(&web.id).await.unwrap();
        assert_eq!(sessions.len(), 4);
        assert_eq!(
            sessions
                .iter()
                .filter(|s| s.client == SessionClient::Maui)
                .count(),
            4,
            "the harness onboards as MAUI; three recoveries as MAUI"
        );

        // A browser recovering gets the cookie only.
        let browser = app
            .post("/api/v1/session/recover")
            .ip(&app.next_ip())
            .header("user-agent", BROWSER_UA)
            .json(&json!({"migrationCode": web.migration_code}))
            .send()
            .await;
        browser.assert_status(200);
        assert!(browser.json().get("sessionToken").is_none());
        let cookie = browser.cookie_value("46hz_session").unwrap();
        assert_eq!(cookie.len(), 43);
        assert_eq!(
            app.get("/api/v1/session/me")
                .cookie(&format!("46hz_session={cookie}"))
                .send()
                .await
                .json()["user"]["id"],
            web.id.as_str()
        );
        let sessions = app.storage().list_sessions(&web.id).await.unwrap();
        assert!(sessions.iter().any(|s| s.client == SessionClient::Web));

        let empty = app
            .post("/api/v1/session/recover")
            .json(&json!({"migrationCode":"   "}))
            .send()
            .await;
        empty.assert_error(400, "EMPTY_CODE");
        app.post("/api/v1/session/recover")
            .json(&json!({}))
            .send()
            .await
            .assert_error(400, "EMPTY_CODE");
        app.post("/api/v1/session/recover")
            .json(&json!({"migrationCode": 46}))
            .send()
            .await
            .assert_error(400, "EMPTY_CODE");

        // A suspended user's code is indistinguishable from an unknown one.
        app.storage()
            .suspend_user(
                &web.id,
                None,
                &hz_storage::testing::test_actor(StaffRole::Admin),
                app.now(),
            )
            .await
            .unwrap();
        app.post("/api/v1/session/recover")
            .ip(&app.next_ip())
            .json(&json!({"migrationCode": web.migration_code}))
            .send()
            .await
            .assert_error(401, "INVALID_CODE");
        app.close().await;
    }
}

#[tokio::test]
async fn rotating_the_code_invalidates_the_old_one() {
    for app in TestApp::engines().await {
        let user = app.onboard().await;
        let res = app
            .post("/api/v1/session/rotate-code")
            .user(&user)
            .send()
            .await;
        res.assert_status(200);
        let fresh = res.json()["migrationCode"].as_str().unwrap().to_owned();
        assert_ne!(fresh, user.migration_code);
        assert!(res.json()["rotatedAt"].as_str().unwrap().ends_with('Z'));
        let recover = |code: &str| {
            let req = app
                .post("/api/v1/session/recover")
                .ip(&app.next_ip())
                .json(&json!({"migrationCode": code}));
            async move { req.send().await }
        };
        recover(&user.migration_code)
            .await
            .assert_error(401, "INVALID_CODE");
        recover(&fresh).await.assert_status(200);
        let events = app
            .storage()
            .list_moderation_events(ModerationLogQuery {
                target_type: Some(ModerationTargetType::User),
                target_id: Some(user.id.clone()),
                limit: 0,
            })
            .await
            .unwrap();
        assert_eq!(events[0].action, "MIGRATION_CODE_REGENERATED");
        assert!(
            events[0]
                .reason
                .as_deref()
                .is_some_and(|r| !r.contains(&fresh))
        );

        app.post("/api/v1/session/rotate-code")
            .send()
            .await
            .assert_error(401, "UNAUTHENTICATED");
        app.storage()
            .suspend_user(
                &user.id,
                None,
                &hz_storage::testing::test_actor(StaffRole::Admin),
                app.now(),
            )
            .await
            .unwrap();
        app.post("/api/v1/session/rotate-code")
            .user(&user)
            .send()
            .await
            .assert_error(403, "SUSPENDED");
        app.close().await;
    }
}

#[tokio::test]
async fn logout_revokes_this_device_or_all_of_them() {
    for app in TestApp::engines().await {
        let user = app.onboard().await;
        let second = app
            .post("/api/v1/session/recover")
            .ip(&app.next_ip())
            .json(&json!({"migrationCode": user.migration_code}))
            .send()
            .await
            .json()["sessionToken"]
            .as_str()
            .unwrap()
            .to_owned();
        let third = app
            .post("/api/v1/session/recover")
            .ip(&app.next_ip())
            .json(&json!({"migrationCode": user.migration_code}))
            .send()
            .await
            .json()["sessionToken"]
            .as_str()
            .unwrap()
            .to_owned();

        let out = app
            .post("/api/v1/session/logout")
            .user_cookie(&user)
            .send()
            .await;
        out.assert_status(204);
        assert_eq!(
            out.header("clear-site-data"),
            Some("\"cookies\", \"storage\", \"cache\"")
        );
        assert_eq!(out.cookie_value("46hz_session").as_deref(), Some(""));
        assert!(
            out.set_cookie("46hz_session")
                .unwrap()
                .contains("Max-Age=0")
        );
        let gone = app
            .get("/api/v1/session/me")
            .user_cookie(&user)
            .send()
            .await;
        assert!(gone.json()["user"].is_null(), "revoked session");
        assert_eq!(
            gone.cookie_value("46hz_session").as_deref(),
            Some(""),
            "stale cookie cleared"
        );
        assert!(
            !app.get("/api/v1/session/me")
                .bearer(&second)
                .send()
                .await
                .json()["user"]
                .is_null()
        );

        // `?all=true` ends every device, including other ones.
        app.post("/api/v1/session/logout?all=true")
            .bearer(&second)
            .send()
            .await
            .assert_status(204);
        for token in [&second, &third] {
            app.post("/api/v1/session/rotate-code")
                .bearer(token)
                .send()
                .await
                .assert_error(401, "UNAUTHENTICATED");
        }
        assert!(
            app.storage()
                .list_sessions(&user.id)
                .await
                .unwrap()
                .is_empty()
        );

        // Body form and anonymous logout.
        let other = app.onboard().await;
        app.post("/api/v1/session/logout")
            .user(&other)
            .json(&json!({"all": true}))
            .send()
            .await
            .assert_status(204);
        assert!(
            app.storage()
                .list_sessions(&other.id)
                .await
                .unwrap()
                .is_empty()
        );
        let anonymous = app.post("/api/v1/session/logout").send().await;
        anonymous.assert_status(204);
        assert_eq!(
            anonymous.header("clear-site-data"),
            Some("\"cookies\", \"storage\", \"cache\"")
        );
        assert_eq!(anonymous.cookie_value("46hz_session").as_deref(), Some(""));
        app.close().await;
    }
}

/// Open event streams end with the credential that opened them: logout of
/// that device, "log out everywhere", suspension, and revocations the
/// stream only learns about from the database (another server instance).
#[tokio::test]
async fn event_streams_end_when_their_session_ends() {
    const WAIT: std::time::Duration = std::time::Duration::from_secs(5);
    const QUIET: std::time::Duration = std::time::Duration::from_millis(600);
    for app in TestApp::engines_with(|b| {
        b.config(|c| c.sse_heartbeat = std::time::Duration::from_millis(150))
    })
    .await
    {
        let user = app.onboard().await;
        let recover = || async {
            app.post("/api/v1/session/recover")
                .ip(&app.next_ip())
                .json(&json!({"migrationCode": user.migration_code}))
                .send()
                .await
                .json()["sessionToken"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let (second, third) = (recover().await, recover().await);
        let open = |token: String| {
            let request = app.get("/api/v1/events/stream").bearer(&token);
            async move {
                let mut stream = request.stream().await;
                assert_eq!(stream.status, 200);
                assert_eq!(
                    stream.next_frame(WAIT).await.as_deref(),
                    Some(": connected\n\n")
                );
                stream
            }
        };
        let mut first_stream = open(user.token.clone()).await;
        let mut second_stream = open(second.clone()).await;
        let mut third_stream = open(third.clone()).await;

        // Logout of one device ends only that device's stream.
        app.post("/api/v1/session/logout")
            .bearer(&user.token)
            .send()
            .await
            .assert_status(204);
        assert!(
            first_stream.ends_within(WAIT).await,
            "this device signed out"
        );
        assert!(
            !second_stream.ends_within(QUIET).await,
            "other devices stay"
        );
        assert!(second_stream.next_event("heartbeat", WAIT).await.is_some());

        // "Log out everywhere" ends every remaining stream of the user.
        app.post("/api/v1/session/logout?all=true")
            .bearer(&second)
            .send()
            .await
            .assert_status(204);
        assert!(second_stream.ends_within(WAIT).await);
        assert!(third_stream.ends_within(WAIT).await);

        // Suspension ends the user's streams; other users keep theirs.
        let member = app.onboard().await;
        let bystander = app.onboard().await;
        let mut member_stream = open(member.token.clone()).await;
        let mut bystander_stream = open(bystander.token.clone()).await;
        app.post(&format!("/api/v1/admin/users/{}/suspend", member.id))
            .admin()
            .send()
            .await
            .assert_status(200);
        assert!(member_stream.ends_within(WAIT).await, "suspended");
        assert!(!bystander_stream.ends_within(QUIET).await);

        // A revocation made elsewhere (no local broadcast) is caught on the
        // next heartbeat's session check.
        let remote = app.onboard().await;
        let mut remote_stream = open(remote.token.clone()).await;
        app.storage().revoke_all_sessions(&remote.id).await.unwrap();
        assert!(
            remote_stream.ends_within(WAIT).await,
            "re-checked on heartbeat"
        );
        assert!(!bystander_stream.ends_within(QUIET).await);
        app.close().await;
    }
}

/// At most 4 open streams per device session or staff token and, for user
/// sessions, `sseMaxStreamsPerIp` per client IP key (IPv6 by /64; 16 here);
/// beyond → 429 before the stream starts, and a slot frees as soon as a
/// stream goes away.
#[tokio::test]
async fn event_streams_are_capped_per_credential_and_per_ip() {
    const STREAM: &str = "/api/v1/events/stream";
    async fn open(request: TestRequest<'_>, ip: &str) -> TestStream {
        request.ip(ip).stream().await
    }
    for app in TestApp::engines_with(|b| b.settings(|s| s.sse_max_streams_per_ip = 16)).await {
        let user = app.onboard().await;
        let mut held = Vec::new();
        for i in 0..4 {
            let stream = open(
                app.get(STREAM).user(&user),
                &format!("203.0.113.{}", 80 + i),
            )
            .await;
            assert_eq!(stream.status, 200);
            held.push(stream);
        }
        // A fifth stream of the same session (any path, any IP) is refused.
        for path in [STREAM, "/api/v1/events/letters/some-letter"] {
            let refused = open(app.get(path).user(&user), "203.0.113.99").await;
            assert_eq!(refused.status, 429, "{path}");
            assert!(refused.headers.get("retry-after").is_some());
        }
        // Closing one frees its slot.
        drop(held.pop());
        let again = open(app.get(STREAM).user(&user), "203.0.113.99").await;
        assert_eq!(again.status, 200);
        held.push(again);
        let digest = &app.storage().list_sessions(&user.id).await.unwrap()[0].token_hash;
        assert_eq!(
            app.state.stream_slots.count(&format!("session:{digest}")),
            4
        );
        drop(held);

        // Staff tokens: four each.
        let token = app.admin_token();
        let mut staff_streams = Vec::new();
        for _ in 0..4 {
            let stream = open(app.get(STREAM).staff(&token), "198.51.100.30").await;
            assert_eq!(stream.status, 200);
            staff_streams.push(stream);
        }
        assert_eq!(
            open(app.get(STREAM).staff(&token), "198.51.100.31")
                .await
                .status,
            429
        );
        let other_token = app.admin_token();
        let other = open(app.get(STREAM).staff(&other_token), "198.51.100.31").await;
        assert_eq!(other.status, 200);
        drop((staff_streams, other));

        // Sixteen per client IP key: five users behind one IPv6 /64.
        let mut users = Vec::new();
        for _ in 0..5 {
            users.push(app.onboard().await);
        }
        let mut per_ip = Vec::new();
        for (n, member) in users.iter().take(4).enumerate() {
            for i in 0..4 {
                let ip = format!("2001:db8:46:7::{:x}", n * 16 + i + 1);
                let stream = open(app.get(STREAM).user(member), &ip).await;
                assert_eq!(stream.status, 200);
                per_ip.push(stream);
            }
        }
        let refused = open(app.get(STREAM).user(&users[4]), "2001:db8:46:7:ffff::1").await;
        assert_eq!(refused.status, 429, "the /64 is full");
        let elsewhere = open(app.get(STREAM).user(&users[4]), "2001:db8:46:8::1").await;
        assert_eq!(elsewhere.status, 200, "another /64");
        // Authentication still comes first.
        assert_eq!(open(app.get(STREAM), "2001:db8:46:7::1").await.status, 401);
        drop((per_ip, refused, elsewhere));
        assert!(app.state.stream_slots.is_empty(), "every slot was released");
        app.close().await;
    }
}

/// The address cap is tunable live (a shared egress needs more), defaults to
/// a generous 128, and throwaway user sessions filling it never lock staff
/// out of their live updates.
#[tokio::test]
async fn event_stream_address_cap_is_live_and_never_locks_staff_out() {
    const STREAM: &str = "/api/v1/events/stream";
    const SHARED: &str = "203.0.113.200";
    for app in TestApp::engines_with(|b| b.settings(|s| s.sse_max_streams_per_ip = 4)).await {
        assert_eq!(
            hz_core::EditableSystemSettings::factory().sse_max_streams_per_ip,
            128
        );
        // One account fills the four address slots (4 per session is its own cap).
        let attacker = app.onboard().await;
        let mut held = Vec::new();
        for _ in 0..4 {
            let stream = app.get(STREAM).user(&attacker).ip(SHARED).stream().await;
            assert_eq!(stream.status, 200);
            held.push(stream);
        }
        let slot = format!("ip:{SHARED}");
        assert_eq!(app.state.stream_slots.count(&slot), 4);

        // Anyone else behind the address is refused ...
        let victim = app.onboard().await;
        let refused = app.get(STREAM).user(&victim).ip(SHARED).stream().await;
        assert_eq!(refused.status, 429);
        // ... but staff behind it are not, and take no address slot.
        let mut staff = Vec::new();
        for token in [app.admin_token(), app.moderator_token()] {
            for path in [STREAM, "/api/v1/events/letters/some-letter"] {
                let stream = app.get(path).staff(&token).ip(SHARED).stream().await;
                assert_eq!(stream.status, 200, "{path}");
                staff.push(stream);
            }
        }
        assert_eq!(
            app.state.stream_slots.count(&slot),
            4,
            "staff are not counted"
        );

        // The cap is live: raising it lets the refused user in.
        app.set_settings(|s| s.sse_max_streams_per_ip = 5);
        let admitted = app.get(STREAM).user(&victim).ip(SHARED).stream().await;
        assert_eq!(admitted.status, 200);
        let full_again = app
            .get(STREAM)
            .user(&attacker)
            .ip("203.0.113.201")
            .stream()
            .await;
        assert_eq!(
            full_again.status, 429,
            "the attacker's own session cap still holds"
        );
        drop((held, refused, staff, admitted, full_again));
        assert!(app.state.stream_slots.is_empty());
        app.close().await;
    }
}

#[tokio::test]
async fn user_and_staff_extractors() {
    let app = TestApp::new().await;
    let a = app.onboard().await;
    let b = app.onboard().await;

    // Unknown tokens: cookie → cleared; Bearer → 401 without cookie noise.
    let stale = app
        .post("/api/v1/session/rotate-code")
        .cookie("46hz_session=not-a-real-token")
        .send()
        .await;
    stale.assert_error(401, "UNAUTHENTICATED");
    assert_eq!(stale.cookie_value("46hz_session").as_deref(), Some(""));
    let bad_bearer = app
        .post("/api/v1/session/rotate-code")
        .bearer("nope")
        .send()
        .await;
    bad_bearer.assert_error(401, "UNAUTHENTICATED");
    assert!(bad_bearer.set_cookie("46hz_session").is_none());

    // Bearer wins over the cookie; a dotted Bearer is a staff token.
    let both = app
        .get("/api/v1/session/me")
        .user_cookie(&a)
        .user(&b)
        .send()
        .await;
    assert_eq!(both.json()["user"]["id"], b.id.as_str());
    let staff_bearer = app
        .get("/api/v1/session/me")
        .user_cookie(&a)
        .bearer(&app.admin_token())
        .send()
        .await
        .json();
    assert!(staff_bearer["user"].is_null());
    assert_eq!(staff_bearer["staffRole"], "ADMIN");

    // Staff carriers, roles, debug locale option, expiry.
    let me_admin = app.get("/api/v1/session/me").admin().send().await.json();
    assert_eq!(me_admin["staffRole"], "ADMIN");
    assert_eq!(me_admin["availableLocales"].as_array().unwrap().len(), 4);
    let me_mod = app
        .get("/api/v1/session/me")
        .moderator()
        .send()
        .await
        .json();
    assert_eq!(me_mod["staffRole"], "MODERATOR");
    assert_eq!(me_mod["availableLocales"].as_array().unwrap().len(), 3);
    let cookie_staff = app
        .get("/api/v1/session/me")
        .cookie(&format!("46hz_admin={}", app.moderator_token()))
        .send()
        .await;
    assert_eq!(cookie_staff.json()["staffRole"], "MODERATOR");
    let token = app.admin_token();
    app.advance(Duration::hours(12));
    let expired = app
        .get("/api/v1/session/me")
        .staff(&token)
        .send()
        .await
        .json();
    assert!(expired["staffRole"].is_null(), "12 h staff sessions");

    // Legacy v0.2.2 cookies never authenticate and are cleared.
    let legacy = app
        .get("/api/v1/session/me")
        .cookie(&format!("46hz_user_id={}", a.id))
        .cookie("46hz_admin_role=ADMIN")
        .cookie("46hz_admin=1")
        .send()
        .await;
    let body = legacy.json();
    assert!(body["user"].is_null() && body["staffRole"].is_null());
    assert_eq!(legacy.cookie_value("46hz_user_id").as_deref(), Some(""));
    assert_eq!(legacy.cookie_value("46hz_admin_role").as_deref(), Some(""));

    // Suspended users: visible in `me`, refused elsewhere.
    app.storage()
        .suspend_user(
            &a.id,
            None,
            &hz_storage::testing::test_actor(StaffRole::Admin),
            app.now(),
        )
        .await
        .unwrap();
    let suspended = me(&app, &a).await;
    assert_eq!(suspended["user"]["suspended"], true);
    assert!(suspended["user"]["suspendedAt"].as_str().is_some());
    app.post("/api/v1/session/rotate-code")
        .user(&a)
        .send()
        .await
        .assert_error(403, "SUSPENDED");
    app.close().await;
}

#[tokio::test]
async fn preferences_work_with_and_without_a_session() {
    for app in TestApp::engines().await {
        // Anonymous: cookies only (not HttpOnly so the web boot script reads them).
        let anon = app
            .patch("/api/v1/session/preferences")
            .json(&json!({"locale":"en_US","theme":"dark"}))
            .send()
            .await;
        anon.assert_status(200);
        assert_eq!(
            anon.json(),
            json!({"locale":"en_US","theme":"dark","user":null})
        );
        let locale = anon.set_cookie("46hz_locale").unwrap();
        assert!(locale.contains("Max-Age=31536000") && !locale.contains("HttpOnly"));
        assert_eq!(anon.cookie_value("46hz_theme").as_deref(), Some("dark"));
        let alias = app
            .patch("/api/v1/session/preferences")
            .json(&json!({"language":"zh_CN","themePreference":"light"}))
            .send()
            .await
            .json();
        assert_eq!(
            (alias["locale"].as_str(), alias["theme"].as_str()),
            (Some("zh_CN"), Some("light"))
        );

        let fields = |body: serde_json::Value| {
            let req = app.patch("/api/v1/session/preferences").json(&body);
            async move { req.send().await.error_fields() }
        };
        assert_eq!(
            fields(json!({})).await,
            vec![("*".to_owned(), "type".to_owned())]
        );
        assert_eq!(
            fields(json!({"locale":"fr_FR"})).await,
            vec![("locale".to_owned(), "enum".to_owned())]
        );
        assert_eq!(
            fields(json!({"theme":"dim"})).await,
            vec![("theme".to_owned(), "enum".to_owned())]
        );
        assert_eq!(
            fields(json!({"theme":1})).await,
            vec![("theme".to_owned(), "type".to_owned())]
        );
        assert_eq!(
            fields(json!({"locale":"debug"})).await,
            vec![("locale".to_owned(), "debug_requires_admin".to_owned())]
        );
        assert_eq!(
            fields(json!({"preferredReplyType":"HUGS"})).await,
            vec![("preferredReplyType".to_owned(), "enum".to_owned())]
        );
        app.patch("/api/v1/session/preferences")
            .json(&json!({"preferredReplyType":"ADVICE"}))
            .send()
            .await
            .assert_error(401, "UNAUTHENTICATED");

        // With a session the row is updated too.
        let user = app.onboard().await;
        let res = app
            .patch("/api/v1/session/preferences")
            .user(&user)
            .json(&json!({"locale":"en_US","theme":"dark","preferredReplyType":"ADVICE"}))
            .send()
            .await;
        res.assert_status(200);
        let updated = &res.json()["user"];
        assert_eq!(updated["language"], "en_US");
        assert_eq!(updated["themePreference"], "dark");
        assert_eq!(updated["preferredReplyType"], "ADVICE");
        assert_eq!(me(&app, &user).await["theme"], "dark");

        // `debug` (ADMIN) is cookie-only, never stored.
        let debug = app
            .patch("/api/v1/session/preferences")
            .user(&user)
            .admin()
            .json(&json!({"locale":"debug"}))
            .send()
            .await;
        debug.assert_status(200);
        assert_eq!(debug.json()["locale"], "debug");
        assert_eq!(debug.cookie_value("46hz_locale").as_deref(), Some("debug"));
        assert_eq!(debug.json()["user"]["language"], "en_US");

        // Suspended users may still change display preferences, not the reply type.
        app.storage()
            .suspend_user(
                &user.id,
                None,
                &hz_storage::testing::test_actor(StaffRole::Admin),
                app.now(),
            )
            .await
            .unwrap();
        app.patch("/api/v1/session/preferences")
            .user(&user)
            .json(&json!({"theme":"light"}))
            .send()
            .await
            .assert_status(200);
        app.patch("/api/v1/session/preferences")
            .user(&user)
            .json(&json!({"preferredReplyType":"COMFORT"}))
            .send()
            .await
            .assert_error(403, "SUSPENDED");
        app.close().await;
    }
}

#[tokio::test]
async fn me_resolves_locale_and_theme() {
    let app = TestApp::new().await;
    let anon = app.get("/api/v1/session/me").send().await.json();
    assert_eq!(anon["user"], serde_json::Value::Null);
    assert_eq!(anon["staffRole"], serde_json::Value::Null);
    assert_eq!(anon["locale"], "ko_KR");
    assert_eq!(anon["theme"], "system");
    let header = app
        .get("/api/v1/session/me")
        .header("accept-language", "en-GB,en;q=0.9")
        .cookie("46hz_theme=dark")
        .send()
        .await
        .json();
    assert_eq!(
        (header["locale"].as_str(), header["theme"].as_str()),
        (Some("en_US"), Some("dark"))
    );
    let maui = app
        .get("/api/v1/session/me")
        .header("x-hz-locale", "zh_CN")
        .cookie("46hz_locale=en_US")
        .send()
        .await
        .json();
    assert_eq!(maui["locale"], "zh_CN", "X-Hz-Locale beats the cookie");
    app.close().await;
}

/// Which address a header mode trusts is checked on the sealed origin in
/// `tests/origin.rs`; here, that `none` keys rate limits on the peer only.
#[tokio::test]
async fn client_ip_header_mode_none_keys_on_the_peer() {
    // none: socket peer only, so spoofed headers share one rate-limit key.
    let none = TestApp::builder()
        .config(|c| c.client_ip.mode = ClientIpMode::None)
        .settings(|s| s.admin_login_max_requests = 1)
        .build()
        .await;
    // A trusted (loopback) peer, so only mode none explains the ignored header.
    let peer = "127.0.0.2:5000".parse().unwrap();
    none.post("/api/v1/session/onboard")
        .peer(peer)
        .ip("203.0.113.1")
        .json(&onboard_body(
            json!({"ageRange":"ADULT","preferredReplyType":"COMFORT"}),
        ))
        .send()
        .await
        .assert_status(201);
    none.post("/api/v1/session/onboard")
        .peer(peer)
        .ip("203.0.113.2")
        .json(&onboard_body(
            json!({"ageRange":"ADULT","preferredReplyType":"COMFORT"}),
        ))
        .send()
        .await
        .assert_error(429, "RATE_LIMITED");
    none.close().await;
}

#[tokio::test]
async fn idle_device_sessions_expire_with_the_cookie_lifetime() {
    for app in TestApp::engines().await {
        app.set_settings(|s| s.cookie_max_age_days = 1);
        let user = app.onboard().await;
        app.advance(Duration::hours(23));
        me(&app, &user).await;
        // Use refreshed `last_seen_at`; a full idle day later it is gone.
        app.advance(Duration::days(1) + Duration::seconds(1));
        let res = app.get("/api/v1/session/me").user(&user).send().await;
        res.assert_status(200);
        assert!(res.json()["user"].is_null(), "signed out");
        app.get("/api/v1/letters/inbox")
            .user(&user)
            .send()
            .await
            .assert_error(401, "UNAUTHENTICATED");
        // Refused, but deleted by the purge daemon (by the time it keeps),
        // not by the request: a request's clock may have jumped ahead.
        let sessions = app.storage().list_sessions(&user.id).await.unwrap();
        assert_eq!(sessions.len(), 1, "kept for the purge daemon");
        let idle_before = app.now() - Duration::days(1);
        assert_eq!(
            app.storage()
                .purge_idle_sessions(idle_before)
                .await
                .unwrap(),
            1
        );
        assert!(
            app.storage()
                .list_sessions(&user.id)
                .await
                .unwrap()
                .is_empty()
        );
        app.close().await;
    }
}

#[tokio::test]
async fn cookie_lifetime_follows_live_settings() {
    let app = TestApp::new().await;
    app.set_settings(|s| s.cookie_max_age_days = 1);
    let user = app.onboard().await;
    assert_eq!(
        user.body["sessionExpiresAt"],
        hz_server::api::rfc3339(app.now() + Duration::days(1))
    );
    let res = app
        .post("/api/v1/session/onboard")
        .ip(&app.next_ip())
        .header("x-forwarded-proto", "https")
        .json(&onboard_body(
            json!({"ageRange":"ADULT","preferredReplyType":"COMFORT"}),
        ))
        .send()
        .await;
    // https: the `__Host-` name (Secure, Path=/, no Domain), never the plain one.
    let cookie = res.set_cookie("__Host-46hz_session").unwrap();
    assert!(cookie.contains("Max-Age=86400"), "{cookie}");
    assert!(
        cookie.ends_with("; Secure") && cookie.contains("; Path=/;") && !cookie.contains("Domain"),
        "https requests get Secure __Host- cookies: {cookie}"
    );
    assert!(res.set_cookie("46hz_session").is_none());
    app.close().await;
}

/// A letterbox opened again and again stays open: the browser's cookie is
/// issued again at each page load, so it lasts from the last use, like the
/// session it stands for.
#[tokio::test]
async fn the_session_cookie_lasts_from_its_last_use() {
    let app = TestApp::new().await;
    let user = app.onboard().await;
    let host = format!("__Host-46hz_session={}", user.token);
    // Well past 180 days after sign-up, never 180 days without use.
    for _ in 0..4 {
        app.advance(Duration::days(100));
        let https = app
            .get("/api/v1/session/me")
            .cookie(&host)
            .header("x-forwarded-proto", "https")
            .send()
            .await;
        assert_eq!(https.json()["user"]["id"], user.id.as_str());
        assert_eq!(
            https.set_cookies(),
            [format!(
                "{host}; Path=/; Max-Age=15552000; SameSite=Lax; HttpOnly; Secure"
            )]
        );
    }
    // Over plain http (development) under the plain name, with the live lifetime.
    app.set_settings(|s| s.cookie_max_age_days = 30);
    let http = app
        .get("/api/v1/session/me")
        .user_cookie(&user)
        .send()
        .await;
    assert_eq!(
        http.set_cookies(),
        [format!(
            "46hz_session={}; Path=/; Max-Age=2592000; SameSite=Lax; HttpOnly",
            user.token
        )]
    );

    // A bearer client keeps its token itself, a visitor has none, and no
    // other route sets the cookie again.
    let bearer = app.get("/api/v1/session/me").user(&user).send().await;
    assert_eq!(bearer.json()["user"]["id"], user.id.as_str());
    assert!(bearer.set_cookies().is_empty());
    let visitor = app.get("/api/v1/session/me").send().await;
    assert!(visitor.set_cookies().is_empty());
    let inbox = app
        .get("/api/v1/letters/inbox")
        .user_cookie(&user)
        .send()
        .await;
    inbox.assert_status(200);
    assert!(inbox.set_cookies().is_empty());

    // An ended session is not brought back: its cookie is cleared.
    app.advance(Duration::days(31));
    let idle = app
        .get("/api/v1/session/me")
        .user_cookie(&user)
        .send()
        .await;
    assert!(idle.json()["user"].is_null());
    assert_eq!(idle.cookie_value("46hz_session").as_deref(), Some(""));
    let other = app.onboard().await;
    app.post("/api/v1/session/logout")
        .user_cookie(&other)
        .send()
        .await
        .assert_status(204);
    let after = app
        .get("/api/v1/session/me")
        .user_cookie(&other)
        .send()
        .await;
    assert!(after.json()["user"].is_null());
    assert_eq!(after.cookie_value("46hz_session").as_deref(), Some(""));
    app.close().await;
}

/// Signing out over https clears the session under both names (a browser may
/// still hold its pre-upgrade plain cookie); over http only the plain name.
#[tokio::test]
async fn logout_clears_every_session_cookie_name() {
    let app = TestApp::new().await;
    let user = app.onboard().await;
    let out = app
        .post("/api/v1/session/logout")
        .cookie(&format!("__Host-46hz_session={}", user.token))
        .header("x-forwarded-proto", "https")
        .send()
        .await;
    out.assert_status(204);
    for name in ["__Host-46hz_session", "46hz_session"] {
        let cleared = out.set_cookie(name).unwrap();
        assert!(
            cleared.contains("Max-Age=0") && cleared.ends_with("; Secure"),
            "{cleared}"
        );
    }
    // The session itself ended.
    let gone = app.get("/api/v1/session/me").user(&user).send().await;
    assert!(gone.json()["user"].is_null());

    let other = app.onboard().await;
    let http = app
        .post("/api/v1/session/logout")
        .user_cookie(&other)
        .send()
        .await;
    http.assert_status(204);
    assert_eq!(http.cookie_value("46hz_session").as_deref(), Some(""));
    assert!(http.set_cookie("__Host-46hz_session").is_none());
    app.close().await;
}

/// The internal trust score is for staff: a browser never receives it, on no
/// route that answers with the caller's profile. App sessions still do, because
/// the apps released until version 1.3 cannot read a profile without it.
#[tokio::test]
async fn a_browser_never_receives_the_trust_score() {
    for app in TestApp::engines().await {
        for (client, sent) in [("web", false), ("maui", true), ("winui", true)] {
            let res = app
                .post("/api/v1/session/onboard")
                .header("x-hz-client", client)
                .json(&onboard_body(
                    json!({"language":"ko_KR","ageRange":"ADULT","preferredReplyType":"COMFORT"}),
                ))
                .send()
                .await;
            res.assert_status(201);
            let onboarded = res.json();
            let cookie = format!("46hz_session={}", res.cookie_value("46hz_session").unwrap());
            let recovered = app
                .post("/api/v1/session/recover")
                .header("x-hz-client", client)
                .json(&json!({"migrationCode": onboarded["migrationCode"]}))
                .send()
                .await;
            recovered.assert_status(200);
            let me = app.get("/api/v1/session/me").cookie(&cookie).send().await;
            let preferences = app
                .patch("/api/v1/session/preferences")
                .cookie(&cookie)
                .json(&json!({"preferredReplyType": "ADVICE"}))
                .send()
                .await;
            preferences.assert_status(200);
            let consent = app
                .post("/api/v1/session/consent")
                .cookie(&cookie)
                .json(&json!({"sensitiveConsent": true, "consentVersion": hz_core::SENSITIVE_CONSENT_VERSION}))
                .send()
                .await;
            consent.assert_status(200);
            for (route, user) in [
                ("onboard", &onboarded["user"]),
                ("recover", &recovered.json()["user"]),
                ("me", &me.json()["user"]),
                ("preferences", &preferences.json()["user"]),
                ("consent", &consent.json()),
            ] {
                assert_eq!(user["ageRange"], "ADULT", "{client} {route}");
                assert_eq!(
                    user.get("trustScore").cloned(),
                    sent.then(|| json!(50)),
                    "{client} {route}"
                );
            }
        }
    }
}
