//! Passkeys (src/sign_in/passkeys.rs): off until turned on; adding one
//! takes a confirmed session at a public address; signing in with one needs
//! nothing else; one is never the second step after a password; removing
//! one signs out, but never the last way in. What the browser hands over is
//! checked in src/sign_in/webauthn.rs's tests (origins, RP IDs, flags,
//! keys, data).

use crate::common;

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use common::passkey::{Passkey, UP, UV};
use common::{Reply, TestApp};

const ORIGIN: &str = "https://pley.example.com";
const FIREFOX: &str = "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0";

/// Turns passkeys on, at `ORIGIN`.
async fn at_address(app: &TestApp, admin: &str) {
    let saved = app.put("/api/settings", admin, json!({"public_addresses": [ORIGIN], "passkey_sign_in": true})).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());
}

/// The passkeys of the account signed in with `token`, as Account lists
/// them.
async fn passkeys_of(app: &TestApp, token: &str) -> Value {
    let mine = app.get("/api/me/sign-in", token).await;
    assert_eq!(mine.status, StatusCode::OK, "{}", mine.text());
    let methods = mine.body["methods"].as_array().unwrap();
    methods.iter().find(|method| method["kind"] == "passkey").map_or(Value::Null, |method| method["passkeys"].clone())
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
    let answer = passkey.register(&options.body, ORIGIN);
    let from = [("origin", ORIGIN), ("user-agent", FIREFOX)];
    app.call(Method::POST, "/api/me/passkeys", Some(token), Some(answer), &from).await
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

    // Named after the browser that made it, as a signed-in device is.
    let listed = passkeys_of(&app, &bob).await;
    assert_eq!(listed[0]["name"], "Firefox on Linux");
    assert_eq!(listed[0]["rp_id"], "pley.example.com");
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
async fn passkeys_are_off_until_turned_on() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let listed = app.put("/api/settings", &admin, json!({"public_addresses": [ORIGIN]})).await;
    assert_eq!(listed.body["passkey_sign_in"], false, "{}", listed.text());
    let (bob, bob_id) = app.user(&admin, "bob", json!({})).await;
    confirm(&app, &bob, "test-pass-1").await;

    // Off: no challenge, to sign in or to add one, and Account lists none.
    let refused = page(&app, Method::POST, "/api/auth/passkey/options", None, None).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(refused.body["code"], "off");
    let refused = page(&app, Method::POST, "/api/me/passkeys/options", Some(&bob), None).await;
    assert_eq!(refused.body["code"], "off");
    assert_eq!(passkeys_of(&app, &bob).await, Value::Null);

    at_address(&app, &admin).await;
    let mut passkey = Passkey::new();
    add(&app, &bob, "test-pass-1", &mut passkey).await;
    assert_eq!(sign_in(&app, &mut passkey).await.status, StatusCode::OK);
    assert_eq!(app.get("/api/auth/me", &bob).await.body["passkeys"], true);

    // Turned off again: a challenge made before answers nothing, and the
    // passkey no longer counts as the account's.
    let before = options(&app).await;
    let off = app.put("/api/settings", &admin, json!({"passkey_sign_in": false})).await;
    assert_eq!(off.status, StatusCode::OK, "{}", off.text());
    let late = sign_in_with(&app, passkey.assert(&before, ORIGIN)).await;
    assert_eq!(late.status, StatusCode::FORBIDDEN);
    assert_eq!(late.body["code"], "off");
    assert_eq!(app.get("/api/auth/me", &bob).await.body["passkeys"], false);
    let answer = passkey.assert(&before, ORIGIN);
    let with_one = page(&app, Method::POST, "/api/me/confirm", Some(&bob), Some(json!({"passkey": answer}))).await;
    assert_eq!(with_one.body["code"], "off", "nor does one confirm");

    // On again, it works as before: nothing was deleted.
    at_address(&app, &admin).await;
    assert_eq!(sign_in(&app, &mut passkey).await.status, StatusCode::OK);

    // While an account signs in with nothing else, passkeys stay on.
    sqlx::query("UPDATE users SET password_hash = '!provider' WHERE id = ?")
        .bind(bob_id)
        .execute(&app.state.db.write)
        .await
        .unwrap();
    let kept = app.put("/api/settings", &admin, json!({"passkey_sign_in": false})).await;
    assert_eq!(kept.status, StatusCode::CONFLICT, "{}", kept.text());
    assert_eq!(app.get("/api/settings", &admin).await.body["passkey_sign_in"], true);
    assert_eq!(sign_in(&app, &mut passkey).await.status, StatusCode::OK);
}

#[tokio::test]
async fn turning_passkeys_off_signs_out_who_relied_on_one_for_a_required_second_step() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    at_address(&app, &admin).await;
    let (bob, bob_id) = app.user(&admin, "bob", json!({})).await;
    let mut passkey = Passkey::new();
    add(&app, &bob, "test-pass-1", &mut passkey).await;
    let (bob_app, _) = app.app_token(bob_id, "library play").await;
    app.turn_on_two_step(&admin, "secret-one").await;
    let on = app.put("/api/settings", &admin, json!({"require_two_step": true})).await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.text());
    assert_eq!(app.get("/api/auth/me", &bob).await.status, StatusCode::OK, "his passkey counts");

    let off = app.put("/api/settings", &admin, json!({"passkey_sign_in": false})).await;
    assert_eq!(off.status, StatusCode::OK, "{}", off.text());
    assert_eq!(app.get("/api/auth/me", &bob).await.status, StatusCode::UNAUTHORIZED, "signed out");
    assert_ne!(app.app_call(Method::GET, "/api/auth/me", &bob_app, None).await.status, StatusCode::OK, "apps too");
    assert_eq!(app.get("/api/auth/me", &admin).await.status, StatusCode::OK, "not who has an authenticator app");
    // His password now sets up an authenticator app, as for anyone without
    // a second step.
    let asked = app.try_login("bob", "test-pass-1").await;
    assert_eq!(asked.status, StatusCode::UNAUTHORIZED);
    assert_eq!(asked.body["code"], "two_step_setup");
}

#[tokio::test]
async fn passkeys_work_only_at_a_public_address() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let (bob, _) = app.user(&admin, "bob", json!({})).await;
    confirm(&app, &bob, "test-pass-1").await;
    // On, with no address listed yet.
    let on = app.put("/api/settings", &admin, json!({"passkey_sign_in": true})).await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.text());
    let refused = page(&app, Method::POST, "/api/auth/passkey/options", None, None).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(refused.body["code"], "not_a_public_address");
    let refused = page(&app, Method::POST, "/api/me/passkeys/options", Some(&bob), None).await;
    assert_eq!(refused.body["code"], "not_a_public_address");

    at_address(&app, &admin).await;
    // Another origin, a forwarded one, another site's page, or none:
    // refused, to sign in and to add one.
    for headers in [
        vec![("origin", "https://evil.example.com")],
        vec![("origin", "https://pley.example.com.evil.example")],
        vec![("host", "pley.example.com"), ("x-forwarded-proto", "https")],
        vec![("host", "pley.example.com"), ("x-forwarded-host", "pley.example.com")],
        vec![("origin", ORIGIN), ("sec-fetch-site", "cross-site")],
        vec![],
    ] {
        let refused = app.call(Method::POST, "/api/auth/passkey/options", None, None, &headers).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{headers:?}");
        assert_eq!(refused.body["code"], "not_a_public_address", "{headers:?}");
        let refused = app.call(Method::POST, "/api/me/passkeys/options", Some(&bob), None, &headers).await;
        assert_eq!(refused.body["code"], "not_a_public_address", "{headers:?}");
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
    let answer = passkey.register(&options.body, ORIGIN);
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
    assert_eq!(passkeys_of(&app, &carol).await, json!([]));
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
async fn a_passkey_is_never_the_second_step_after_a_password() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    at_address(&app, &admin).await;
    let (bob, _) = app.user(&admin, "bob", json!({})).await;
    let mut passkey = Passkey::new();
    add(&app, &bob, "test-pass-1", &mut passkey).await;
    let login = |body: Value| page(&app, Method::POST, "/api/auth/login", None, Some(body));

    // Nothing more is asked while two-step sign-in is off.
    let plain = login(json!({"username": "bob", "password": "test-pass-1"})).await;
    assert_eq!(plain.status, StatusCode::OK);

    // With an authenticator app, its code: a passkey sent along answers
    // nothing, and isn't spent.
    let (secret, _) = app.turn_on_two_step(&bob, "test-pass-1").await;
    let answer = passkey.assert(&options(&app).await, ORIGIN);
    let with =
        login(json!({"username": "bob", "password": "test-pass-1", "passkey": answer.clone(), "code": null})).await;
    assert_eq!(with.status, StatusCode::UNAUTHORIZED, "{}", with.text());
    assert_eq!(with.body["code"], "two_step");
    let code = pley::two_step::code_at(&secret, pley::util::now() + 30);
    let coded = login(json!({"username": "bob", "password": "test-pass-1", "code": code})).await;
    assert_eq!(coded.status, StatusCode::OK, "{}", coded.text());
    assert_eq!(sign_in_with(&app, answer).await.status, StatusCode::OK, "by itself, it signs in");
}

#[tokio::test]
async fn an_account_whose_second_step_is_a_passkey_signs_in_with_it() {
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
    // Bob has a passkey: still signed in, his apps too; Carol isn't.
    assert_eq!(app.get("/api/auth/me", &bob).await.status, StatusCode::OK);
    assert_eq!(app.app_call(Method::GET, "/api/auth/me", &bob_app, None).await.status, StatusCode::OK);
    assert_eq!(app.get("/api/auth/me", &carol).await.status, StatusCode::UNAUTHORIZED);

    // His password is refused, and never sets up an authenticator app:
    // whoever has the password alone would add their own.
    let login = |body: Value| page(&app, Method::POST, "/api/auth/login", None, Some(body));
    let asked = login(json!({"username": "bob", "password": "test-pass-1"})).await;
    assert_eq!(asked.status, StatusCode::FORBIDDEN, "{}", asked.text());
    assert_eq!(asked.body["code"], "use_passkey");
    assert!(asked.headers.get("set-cookie").is_none());
    let setup = login(json!({"username": "bob", "password": "test-pass-1", "setup_id": "made-up", "code": "000000"}));
    assert_eq!(setup.await.body["code"], "use_passkey");
    // Nor with the passkey sent along.
    let answer = passkey.assert(&options(&app).await, ORIGIN);
    let along = login(json!({"username": "bob", "password": "test-pass-1", "passkey": answer})).await;
    assert_eq!(along.body["code"], "use_passkey");
    // A wrong password is told nothing of it.
    let wrong = login(json!({"username": "bob", "password": "nope-nope-1"})).await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    assert_eq!(wrong.body["code"], "unauthorized");
    // The Jellyfin-compatible sign-in refuses too.
    let findroid = r#"MediaBrowser Client="Findroid", Device="Phone", DeviceId="phone-1", Version="0.16.1""#;
    let jf = app
        .jf_raw(
            Method::POST,
            "/Users/AuthenticateByName",
            &[("authorization", findroid)],
            Some(json!({"Username": "bob", "Pw": "test-pass-1"})),
        )
        .await;
    assert!(!jf.status.is_success(), "{}", jf.text());
    assert!(jf.body.get("AccessToken").is_none());

    // The passkey signs him in.
    let with = sign_in(&app, &mut passkey).await;
    assert_eq!(with.status, StatusCode::OK, "{}", with.text());

    // Confirming who he is takes what signing in does: his password alone
    // doesn't, nor does it set up an authenticator app.
    let session = session(&with);
    let mine = app.get("/api/me/sign-in", &session).await;
    assert_eq!(mine.body["confirm_with"], json!(["passkey"]), "{}", mine.text());
    let alone =
        page(&app, Method::POST, "/api/me/confirm", Some(&session), Some(json!({"password": "test-pass-1"}))).await;
    assert_eq!(alone.status, StatusCode::FORBIDDEN, "{}", alone.text());
    assert_eq!(alone.body["code"], "use_passkey");
    let setup =
        page(&app, Method::POST, "/api/me/two-step/setup", Some(&session), Some(json!({"password": "test-pass-1"})))
            .await;
    assert_eq!(setup.body["code"], "confirm", "{}", setup.text());
    let answer = passkey.assert(&options(&app).await, ORIGIN);
    let confirmed = page(&app, Method::POST, "/api/me/confirm", Some(&session), Some(json!({"passkey": answer}))).await;
    assert_eq!(confirmed.status, StatusCode::OK, "{}", confirmed.text());

    // His last passkey stays while he has no authenticator app.
    let id = passkeys_of(&app, &session).await[0]["id"].as_i64().unwrap();
    let kept = page(&app, Method::DELETE, &format!("/api/me/passkeys/{id}"), Some(&session), None).await;
    assert_eq!(kept.status, StatusCode::CONFLICT, "{}", kept.text());

    // With an authenticator app set up, his password and its code work.
    let setup =
        page(&app, Method::POST, "/api/me/two-step/setup", Some(&session), Some(json!({"password": "test-pass-1"})))
            .await;
    assert_eq!(setup.status, StatusCode::OK, "{}", setup.text());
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
async fn the_last_passkey_stays_while_a_provider_account_has_no_authenticator_app() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    at_address(&app, &admin).await;
    let (bob, bob_id) = app.user(&admin, "bob", json!({})).await;
    let mut phone = Passkey::new();
    add(&app, &bob, "test-pass-1", &mut phone).await;
    // Bob has no password: on a server that requires two-step sign-in, he
    // signs in with his passkey.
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
    let id = passkeys_of(&app, &bob).await[0]["id"].as_i64().unwrap();
    let kept = page(&app, Method::DELETE, &format!("/api/me/passkeys/{id}"), Some(&bob), None).await;
    assert_eq!(kept.status, StatusCode::CONFLICT, "{}", kept.text());
    assert_eq!(app.get("/api/auth/me", &bob).await.status, StatusCode::OK);
}

#[tokio::test]
async fn an_ip_address_has_no_passkeys() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let here = "http://127.0.0.1:7539";
    let saved = app.put("/api/settings", &admin, json!({"public_addresses": [here], "passkey_sign_in": true})).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());
    let refused = app.call(Method::POST, "/api/auth/passkey/options", None, None, &[("origin", here)]).await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{}", refused.text());
    assert!(refused.text().contains("IP address"));
    let offered = app.call(Method::POST, "/api/auth/options", None, None, &[("origin", here)]).await;
    assert_eq!(offered.body["methods"], json!([{"kind": "password"}]), "nor is one offered");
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

#[tokio::test]
async fn a_session_begun_at_an_https_public_address_has_a_secure_cookie() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let here = "http://localhost:7539";
    let listed = json!({"public_addresses": [ORIGIN, here], "passkey_sign_in": true});
    assert_eq!(app.put("/api/settings", &admin, listed).await.status, StatusCode::OK);
    let (bob, _) = app.user(&admin, "bob", json!({})).await;
    let mut passkey = Passkey::new();
    add(&app, &bob, "test-pass-1", &mut passkey).await;
    let cookie = |reply: &Reply| {
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
        reply.headers.get("set-cookie").unwrap().to_str().unwrap().to_owned()
    };
    let login = async |headers: &[(&str, &str)]| {
        let body = json!({"username": "bob", "password": "test-pass-1"});
        cookie(&app.call(Method::POST, "/api/auth/login", None, Some(body), headers).await)
    };

    // A page at the https address is reached over HTTPS, whether or not the
    // proxy in front says so: the session's cookie never goes over plain
    // HTTP, from a passkey or a password.
    assert!(cookie(&sign_in(&app, &mut passkey).await).contains("; Secure"));
    assert!(login(&[("origin", ORIGIN)]).await.contains("; Secure"));
    assert!(login(&[("origin", ORIGIN), ("x-forwarded-proto", "http")]).await.contains("; Secure"));
    // Anywhere else it is as the proxy says, so plain HTTP at home and on
    // this computer still signs in.
    assert!(login(&[("x-forwarded-proto", "https")]).await.contains("; Secure"));
    let home = [("origin", "http://192.168.1.20:7539"), ("host", "192.168.1.20:7539")];
    for headers in [&[][..], &[("origin", here)], &home, &[("origin", "https://evil.example")]] {
        assert!(!login(headers).await.contains("Secure"), "{headers:?}");
    }
}
