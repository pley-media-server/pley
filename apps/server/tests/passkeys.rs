//! Passkeys (src/sign_in/passkeys.rs): adding one takes a confirmed
//! session at a sign-in address; signing in with one needs nothing else;
//! after a password, one is a second step; removing one signs out, but never
//! the last way in. What the browser hands over is checked in
//! src/sign_in/webauthn.rs's tests (origins, RP IDs, flags, keys, data).

use crate::common;

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use common::passkey::{Passkey, UP, UV};
use common::{Reply, TestApp};

const ORIGIN: &str = "https://pley.example.com";

async fn at_address(app: &TestApp, admin: &str) {
    let saved = app.put("/api/settings", admin, json!({"sign_in_addresses": [ORIGIN]})).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());
}

/// A call from Pley's page at `ORIGIN`, signed in with `token`.
async fn page(app: &TestApp, method: Method, uri: &str, token: Option<&str>, body: Option<Value>) -> Reply {
    app.call(method, uri, token, body, &[("origin", ORIGIN)]).await
}

async fn confirm(app: &TestApp, token: &str, password: &str) {
    let confirmed = page(app, Method::POST, "/api/me/confirm", Some(token), Some(json!({"password": password}))).await;
    assert_eq!(confirmed.status, StatusCode::OK, "{}", confirmed.text());
}

async fn try_add(app: &TestApp, token: &str, passkey: &mut Passkey) -> Reply {
    let options = page(app, Method::POST, "/api/me/passkeys/options", Some(token), None).await;
    if options.status != StatusCode::OK {
        return options;
    }
    let mut answer = passkey.register(&options.body, ORIGIN);
    answer["name"] = json!("Laptop");
    page(app, Method::POST, "/api/me/passkeys", Some(token), Some(answer)).await
}

/// Adds `passkey` to the account signed in with `token` (password
/// `password`): its id.
async fn add(app: &TestApp, token: &str, password: &str, passkey: &mut Passkey) -> i64 {
    confirm(app, token, password).await;
    let added = try_add(app, token, passkey).await;
    assert_eq!(added.status, StatusCode::CREATED, "{}", added.text());
    added.body["id"].as_i64().unwrap()
}

async fn options(app: &TestApp) -> Value {
    let options = page(app, Method::POST, "/api/auth/passkey/options", None, None).await;
    assert_eq!(options.status, StatusCode::OK, "{}", options.text());
    options.body
}

async fn sign_in_with(app: &TestApp, answer: Value) -> Reply {
    page(app, Method::POST, "/api/auth/passkey", None, Some(answer)).await
}

async fn sign_in(app: &TestApp, passkey: &mut Passkey) -> Reply {
    let options = options(app).await;
    sign_in_with(app, passkey.assert(&options, ORIGIN)).await
}

/// The session a sign-in answered with, from its cookie.
fn session(reply: &Reply) -> String {
    let cookie = reply.headers.get("set-cookie").unwrap().to_str().unwrap();
    cookie.strip_prefix("pley_token=").unwrap().split(';').next().unwrap().to_owned()
}

#[tokio::test]
async fn a_passkey_signs_in_by_itself() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    at_address(&app, &admin).await;
    let (bob, bob_id) = app.user(&admin, "bob", json!({})).await;
    let mut passkey = Passkey::new();
    add(&app, &bob, "test-pass-1", &mut passkey).await;

    let listed = page(&app, Method::GET, "/api/me/passkeys", Some(&bob), None).await;
    assert_eq!(listed.body["passkeys"][0]["name"], "Laptop");
    assert_eq!(listed.body["passkeys"][0]["rp_id"], "pley.example.com");
    let me = app.get("/api/auth/me", &bob).await;
    assert_eq!(me.body["passkeys"], true);

    // A new session each time, as Bob.
    let first = sign_in(&app, &mut passkey).await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.text());
    assert_eq!(first.body["user"]["id"].as_i64(), Some(bob_id));
    assert!(first.body.get("token").is_none(), "a page gets the cookie only");
    let second = sign_in(&app, &mut passkey).await;
    assert_ne!(session(&first), session(&second));
    assert_eq!(app.get("/api/auth/me", &session(&first)).await.status, StatusCode::OK);

    // With an authenticator app too, the passkey is enough: it verified
    // the person.
    app.turn_on_two_step(&bob, "test-pass-1").await;
    assert_eq!(sign_in(&app, &mut passkey).await.status, StatusCode::OK);

    // Not for a disabled account.
    app.patch(&format!("/api/users/{bob_id}"), &admin, json!({"disabled": true})).await;
    assert_eq!(sign_in(&app, &mut passkey).await.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn passkeys_work_only_at_a_sign_in_address() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let (bob, _) = app.user(&admin, "bob", json!({})).await;
    confirm(&app, &bob, "test-pass-1").await;
    // None listed yet.
    let refused = page(&app, Method::POST, "/api/auth/passkey/options", None, None).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(refused.body["code"], "not_a_sign_in_address");
    let refused = page(&app, Method::POST, "/api/me/passkeys/options", Some(&bob), None).await;
    assert_eq!(refused.body["code"], "not_a_sign_in_address");

    at_address(&app, &admin).await;
    // Another origin, a forwarded one, or none: refused.
    for headers in [
        vec![("origin", "https://evil.example.com")],
        vec![("origin", "https://pley.example.com.evil.example")],
        vec![("host", "pley.example.com"), ("x-forwarded-proto", "https")],
        vec![],
    ] {
        let refused = app.call(Method::POST, "/api/auth/passkey/options", None, None, &headers).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{headers:?}");
    }

    // A passkey made at the address, answered from another page: refused.
    let mut passkey = Passkey::new();
    add(&app, &bob, "test-pass-1", &mut passkey).await;
    let options = options(&app).await;
    let elsewhere = passkey.assert(&options, "https://evil.example.com");
    assert_eq!(sign_in_with(&app, elsewhere).await.body["code"], "passkey_refused");
    let options = options_again(&app).await;
    let other_rp = passkey.assert_for(&options, ORIGIN, "example.com");
    assert_eq!(sign_in_with(&app, other_rp).await.body["code"], "passkey_refused");
}

async fn options_again(app: &TestApp) -> Value {
    options(app).await
}

#[tokio::test]
async fn adding_a_passkey_takes_a_confirmed_browser_session() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    at_address(&app, &admin).await;
    let (bob, bob_id) = app.user(&admin, "bob", json!({})).await;
    let mut passkey = Passkey::new();

    let unconfirmed = try_add(&app, &bob, &mut passkey).await;
    assert_eq!(unconfirmed.status, StatusCode::FORBIDDEN);
    assert_eq!(unconfirmed.body["code"], "confirm");

    // Confirmed, but the confirmation ran out before the answer came.
    confirm(&app, &bob, "test-pass-1").await;
    let options = page(&app, Method::POST, "/api/me/passkeys/options", Some(&bob), None).await;
    sqlx::query("UPDATE sessions SET confirmed_at = confirmed_at - 3600").execute(&app.state.db.write).await.unwrap();
    let mut answer = passkey.register(&options.body, ORIGIN);
    answer["name"] = json!("Laptop");
    let late = page(&app, Method::POST, "/api/me/passkeys", Some(&bob), Some(answer.clone())).await;
    assert_eq!(late.body["code"], "confirm");

    // Another session's challenge, even the same account's.
    let other = app.login("bob", "test-pass-1").await;
    confirm(&app, &other, "test-pass-1").await;
    let theirs = page(&app, Method::POST, "/api/me/passkeys", Some(&other), Some(answer)).await;
    assert_eq!(theirs.body["code"], "passkey_refused");

    // Apps and managed profiles add none.
    let (access, _) = app.app_token(bob_id, "library play").await;
    let by_app = app.call(Method::POST, "/api/me/passkeys/options", Some(&access), None, &[("origin", ORIGIN)]).await;
    assert_eq!(by_app.status, StatusCode::FORBIDDEN);

    // A credential already added, to this account or another, is refused.
    add(&app, &other, "test-pass-1", &mut passkey).await;
    let (carol, _) = app.user(&admin, "carol", json!({})).await;
    confirm(&app, &carol, "test-pass-1").await;
    let again = try_add(&app, &carol, &mut passkey).await;
    assert_eq!(again.status, StatusCode::CONFLICT, "{}", again.text());
    let mine = page(&app, Method::GET, "/api/me/passkeys", Some(&carol), None).await;
    assert_eq!(mine.body["passkeys"], json!([]));
}

#[tokio::test]
async fn an_answer_is_checked_against_its_challenge_its_owner_and_its_counter() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    at_address(&app, &admin).await;
    let (bob, _) = app.user(&admin, "bob", json!({})).await;
    let (carol, _) = app.user(&admin, "carol", json!({})).await;
    let mut passkey = Passkey::new();
    passkey.count = 1;
    add(&app, &bob, "test-pass-1", &mut passkey).await;
    let mut hers = Passkey::new();
    add(&app, &carol, "test-pass-1", &mut hers).await;
    // Each refusal is checked, then a sign-in that works clears the
    // failures counted for the address.
    let refused = async |answer: Value, hers: &mut Passkey| {
        let reply = sign_in_with(&app, answer).await;
        assert_eq!(reply.body["code"], "passkey_refused", "{}", reply.text());
        assert_eq!(sign_in(&app, hers).await.status, StatusCode::OK);
    };

    // A challenge answers once.
    let options = options(&app).await;
    let answer = passkey.assert(&options, ORIGIN);
    assert_eq!(sign_in_with(&app, answer.clone()).await.status, StatusCode::OK);
    refused(answer, &mut hers).await;
    // An unknown challenge.
    let mut made_up = options.clone();
    made_up["challenge"] = json!("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");
    refused(passkey.assert(&made_up, ORIGIN), &mut hers).await;

    // A counter that doesn't go up: a copy. Bob's is at 2.
    passkey.count = 1;
    refused(passkey.assert(&self::options(&app).await, ORIGIN), &mut hers).await;
    passkey.count = 9;
    assert_eq!(sign_in(&app, &mut passkey).await.status, StatusCode::OK);
    passkey.count = 9;
    refused(passkey.assert(&self::options(&app).await, ORIGIN), &mut hers).await;
    passkey.count = 20;

    // Another account's user handle, or none.
    let mut answer = passkey.assert(&self::options(&app).await, ORIGIN);
    answer["credential"]["response"]["userHandle"] =
        json!(base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, &hers.handle));
    refused(answer, &mut hers).await;
    let mut answer = passkey.assert(&self::options(&app).await, ORIGIN);
    answer["credential"]["response"]["userHandle"] = Value::Null;
    refused(answer, &mut hers).await;
    // Without user verification.
    passkey.flags = UP;
    refused(passkey.assert(&self::options(&app).await, ORIGIN), &mut hers).await;
    // Of another type.
    passkey.flags = UP | UV;
    let mut answer = passkey.assert(&self::options(&app).await, ORIGIN);
    answer["credential"]["type"] = json!("password");
    refused(answer, &mut hers).await;
    assert_eq!(sign_in(&app, &mut passkey).await.status, StatusCode::OK, "and Bob's still works");
}

#[tokio::test]
async fn failed_passkeys_are_limited_and_challenges_capped() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    at_address(&app, &admin).await;
    let mut stranger = Passkey::new();
    for _ in 0..5 {
        assert_eq!(sign_in(&app, &mut stranger).await.body["code"], "passkey_refused");
    }
    let options = options(&app).await;
    let limited = sign_in_with(&app, stranger.assert(&options, ORIGIN)).await;
    assert_eq!(limited.status, StatusCode::TOO_MANY_REQUESTS);

    let mut asked = 0;
    loop {
        let reply = page(&app, Method::POST, "/api/auth/passkey/options", None, None).await;
        if reply.status == StatusCode::TOO_MANY_REQUESTS {
            break;
        }
        asked += 1;
        assert!(asked <= pley::sign_in::passkeys::MAX_PER_ADDRESS, "challenges from one address are capped");
    }
}

#[tokio::test]
async fn a_passkey_is_a_second_step_after_the_password() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    at_address(&app, &admin).await;
    let (bob, _) = app.user(&admin, "bob", json!({})).await;
    let mut passkey = Passkey::new();
    add(&app, &bob, "test-pass-1", &mut passkey).await;
    let login = |body: Value| page(&app, Method::POST, "/api/auth/login", None, Some(body));

    // Not asked for while two-step sign-in is off.
    let plain = login(json!({"username": "bob", "password": "test-pass-1"})).await;
    assert_eq!(plain.status, StatusCode::OK);

    // With an authenticator app, a code or the passkey.
    app.turn_on_two_step(&bob, "test-pass-1").await;
    let asked = login(json!({"username": "bob", "password": "test-pass-1"})).await;
    assert_eq!(asked.body["code"], "two_step");
    let answer = passkey.assert(&options(&app).await, ORIGIN);
    let with = login(json!({"username": "bob", "password": "test-pass-1", "passkey": answer})).await;
    assert_eq!(with.status, StatusCode::OK, "{}", with.text());

    // Another account's passkey isn't Bob's second step.
    let (carol, _) = app.user(&admin, "carol", json!({})).await;
    let mut hers = Passkey::new();
    add(&app, &carol, "test-pass-1", &mut hers).await;
    let answer = hers.assert(&options(&app).await, ORIGIN);
    let refused = login(json!({"username": "bob", "password": "test-pass-1", "passkey": answer})).await;
    assert_eq!(refused.body["code"], "passkey_refused");
    // Nor with a wrong password.
    let answer = passkey.assert(&options(&app).await, ORIGIN);
    let wrong = login(json!({"username": "bob", "password": "nope-nope-1", "passkey": answer})).await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_passkey_meets_a_required_second_step() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    at_address(&app, &admin).await;
    let (bob, bob_id) = app.user(&admin, "bob", json!({})).await;
    let (carol, _) = app.user(&admin, "carol", json!({})).await;
    let mut passkey = Passkey::new();
    add(&app, &bob, "test-pass-1", &mut passkey).await;
    let (bob_app, _) = app.app_token(bob_id, "library play").await;

    app.turn_on_two_step(&admin, "secret-one").await;
    let on = app.put("/api/settings", &admin, json!({"require_two_step": true})).await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.text());
    // Bob has a second step: still signed in, his apps too; Carol isn't.
    assert_eq!(app.get("/api/auth/me", &bob).await.status, StatusCode::OK);
    assert_eq!(app.app_call(Method::GET, "/api/auth/me", &bob_app, None).await.status, StatusCode::OK);
    assert_eq!(app.get("/api/auth/me", &carol).await.status, StatusCode::UNAUTHORIZED);

    // His password asks for his passkey, not for an app to set up.
    let login = |body: Value| page(&app, Method::POST, "/api/auth/login", None, Some(body));
    let asked = login(json!({"username": "bob", "password": "test-pass-1"})).await;
    assert_eq!(asked.status, StatusCode::UNAUTHORIZED);
    assert_eq!(asked.body["code"], "two_step_passkey");
    let answer = passkey.assert(&options(&app).await, ORIGIN);
    let with = login(json!({"username": "bob", "password": "test-pass-1", "passkey": answer})).await;
    assert_eq!(with.status, StatusCode::OK, "{}", with.text());
    // The Jellyfin-compatible sign-in, which can't ask for it, refuses.
    let findroid = r#"MediaBrowser Client="Findroid", Device="Phone", DeviceId="phone-1", Version="0.16.1""#;
    let jf = app
        .jf_raw(
            Method::POST,
            "/Users/AuthenticateByName",
            &[("authorization", findroid)],
            Some(json!({"Username": "bob", "Pw": "test-pass-1"})),
        )
        .await;
    assert_eq!(jf.status, StatusCode::UNAUTHORIZED, "{}", jf.text());

    // Confirming who he is takes what signing in does: his password alone
    // doesn't, nor does it set up an authenticator app.
    let session = session(&with);
    let alone =
        page(&app, Method::POST, "/api/me/confirm", Some(&session), Some(json!({"password": "test-pass-1"}))).await;
    assert_eq!(alone.status, StatusCode::FORBIDDEN, "{}", alone.text());
    assert_eq!(alone.body["code"], "passkey");
    let setup =
        page(&app, Method::POST, "/api/me/two-step/setup", Some(&session), Some(json!({"password": "test-pass-1"})))
            .await;
    assert_eq!(setup.body["code"], "confirm", "{}", setup.text());
    let answer = passkey.assert(&options(&app).await, ORIGIN);
    let confirmed = page(&app, Method::POST, "/api/me/confirm", Some(&session), Some(json!({"passkey": answer}))).await;
    assert_eq!(confirmed.status, StatusCode::OK, "{}", confirmed.text());
    let setup =
        page(&app, Method::POST, "/api/me/two-step/setup", Some(&session), Some(json!({"password": "test-pass-1"})))
            .await;
    assert_eq!(setup.status, StatusCode::OK, "{}", setup.text());

    // His last passkey stays while it is his only second step.
    let id = page(&app, Method::GET, "/api/me/passkeys", Some(&session), None).await.body["passkeys"][0]["id"]
        .as_i64()
        .unwrap();
    let kept = page(&app, Method::DELETE, &format!("/api/me/passkeys/{id}"), Some(&session), None).await;
    assert_eq!(kept.status, StatusCode::CONFLICT, "{}", kept.text());
}

#[tokio::test]
async fn removing_a_passkey_signs_out_but_never_the_last_way_in() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    at_address(&app, &admin).await;
    let (bob, bob_id) = app.user(&admin, "bob", json!({})).await;
    let mut laptop = Passkey::new();
    let mut phone = Passkey::new();
    let laptop_id = add(&app, &bob, "test-pass-1", &mut laptop).await;
    let phone_id = add(&app, &bob, "test-pass-1", &mut phone).await;
    let elsewhere = session(&sign_in(&app, &mut phone).await);
    let (bob_app, _) = app.app_token(bob_id, "library play").await;

    // Without a confirmation, nothing.
    sqlx::query("UPDATE sessions SET confirmed_at = NULL").execute(&app.state.db.write).await.unwrap();
    let unconfirmed = page(&app, Method::DELETE, &format!("/api/me/passkeys/{laptop_id}"), Some(&bob), None).await;
    assert_eq!(unconfirmed.body["code"], "confirm");
    // Confirmed with a passkey.
    let answer = laptop.assert(&options(&app).await, ORIGIN);
    let confirmed = page(&app, Method::POST, "/api/me/confirm", Some(&bob), Some(json!({"passkey": answer}))).await;
    assert_eq!(confirmed.status, StatusCode::OK, "{}", confirmed.text());
    // Not someone else's.
    let (carol, _) = app.user(&admin, "carol", json!({})).await;
    confirm(&app, &carol, "test-pass-1").await;
    let theirs = page(&app, Method::DELETE, &format!("/api/me/passkeys/{laptop_id}"), Some(&carol), None).await;
    assert_eq!(theirs.status, StatusCode::NOT_FOUND);

    let removed = page(&app, Method::DELETE, &format!("/api/me/passkeys/{laptop_id}"), Some(&bob), None).await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT, "{}", removed.text());
    assert_eq!(app.get("/api/auth/me", &bob).await.status, StatusCode::OK, "this session stays");
    assert_eq!(app.get("/api/auth/me", &elsewhere).await.status, StatusCode::UNAUTHORIZED, "others end");
    assert_ne!(app.app_call(Method::GET, "/api/auth/me", &bob_app, None).await.status, StatusCode::OK, "apps too");
    assert_eq!(sign_in(&app, &mut laptop).await.body["code"], "passkey_refused");

    // An account without a password keeps its last passkey.
    sqlx::query("UPDATE users SET password_hash = '!provider' WHERE id = ?")
        .bind(bob_id)
        .execute(&app.state.db.write)
        .await
        .unwrap();
    let answer = phone.assert(&options(&app).await, ORIGIN);
    page(&app, Method::POST, "/api/me/confirm", Some(&bob), Some(json!({"passkey": answer}))).await;
    let last = page(&app, Method::DELETE, &format!("/api/me/passkeys/{phone_id}"), Some(&bob), None).await;
    assert_eq!(last.status, StatusCode::CONFLICT, "{}", last.text());

    // `pley reset-password` takes them away with two-step sign-in.
    pley::reset_password(app.state.config.clone(), "bob", "another-pass-2", false).await.unwrap();
    assert_eq!(sign_in(&app, &mut phone).await.body["code"], "passkey_refused");
}

#[tokio::test]
async fn an_administrator_resetting_two_step_takes_the_passkeys_of_an_account_with_a_password() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    at_address(&app, &admin).await;
    let (bob, bob_id) = app.user(&admin, "bob", json!({})).await;
    let mut passkey = Passkey::new();
    add(&app, &bob, "test-pass-1", &mut passkey).await;
    let reset = app.delete(&format!("/api/users/{bob_id}/two-step"), &admin).await;
    assert_eq!(reset.status, StatusCode::NO_CONTENT, "{}", reset.text());
    assert_eq!(app.get("/api/auth/me", &bob).await.status, StatusCode::UNAUTHORIZED, "signed out");
    assert_eq!(sign_in(&app, &mut passkey).await.body["code"], "passkey_refused");
}

#[tokio::test]
async fn the_last_passkey_stays_as_a_providers_second_step() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    at_address(&app, &admin).await;
    let (bob, bob_id) = app.user(&admin, "bob", json!({})).await;
    let mut phone = Passkey::new();
    add(&app, &bob, "test-pass-1", &mut phone).await;
    // Bob signs in with the provider, not a password, and his passkey is
    // his second step on a server that requires one.
    sqlx::query("UPDATE users SET password_hash = '!provider' WHERE id = ?")
        .bind(bob_id)
        .execute(&app.state.db.write)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO provider_links (user_id, issuer, subject, created_at) VALUES (?, 'https://id.example.com', 'bob', 0)",
    )
    .bind(bob_id)
    .execute(&app.state.db.write)
    .await
    .unwrap();
    app.turn_on_two_step(&admin, "secret-one").await;
    let on = app.put("/api/settings", &admin, json!({"require_two_step": true})).await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.text());

    let answer = phone.assert(&options(&app).await, ORIGIN);
    let confirmed = page(&app, Method::POST, "/api/me/confirm", Some(&bob), Some(json!({"passkey": answer}))).await;
    assert_eq!(confirmed.status, StatusCode::OK, "{}", confirmed.text());
    let id =
        page(&app, Method::GET, "/api/me/passkeys", Some(&bob), None).await.body["passkeys"][0]["id"].as_i64().unwrap();
    let kept = page(&app, Method::DELETE, &format!("/api/me/passkeys/{id}"), Some(&bob), None).await;
    assert_eq!(kept.status, StatusCode::CONFLICT, "{}", kept.text());
    assert_eq!(app.get("/api/auth/me", &bob).await.status, StatusCode::OK);
}

#[tokio::test]
async fn an_ip_address_has_no_passkeys() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let here = "http://127.0.0.1:7539";
    let saved = app.put("/api/settings", &admin, json!({"sign_in_addresses": [here]})).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());
    let refused = app.call(Method::POST, "/api/auth/passkey/options", None, None, &[("origin", here)]).await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{}", refused.text());
    assert!(refused.text().contains("IP address"));
}

#[tokio::test]
async fn another_sites_page_gets_no_session_from_a_passkey() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    at_address(&app, &admin).await;
    let (bob, _) = app.user(&admin, "bob", json!({})).await;
    let mut phone = Passkey::new();
    add(&app, &bob, "test-pass-1", &mut phone).await;
    let answer = phone.assert(&options(&app).await, ORIGIN);
    let posted = app
        .call(
            Method::POST,
            "/api/auth/passkey",
            None,
            Some(answer.clone()),
            &[("origin", ORIGIN), ("sec-fetch-site", "cross-site")],
        )
        .await;
    assert_eq!(posted.status, StatusCode::FORBIDDEN, "{}", posted.text());
    let signed_in = page(&app, Method::POST, "/api/auth/passkey", None, Some(answer)).await;
    assert_eq!(signed_in.status, StatusCode::OK, "the answer wasn't spent: {}", signed_in.text());
}
