//! What the ways to sign in refuse, across them (src/api/sign_in.rs,
//! src/api/provider.rs, src/api/tailscale.rs): an `Origin` that only looks
//! like a public address, another site's page using the browser's session,
//! apps' tokens, an answer used for another sign-in or another ceremony,
//! malformed passkeys, what was waiting on a way that is turned off, and
//! codes guessed through one way and then another. Each way's own rules
//! are in its file (passkeys.rs, sign_in_provider.rs, sign_in_tailscale.rs).

use crate::common;

use std::collections::HashMap;

use axum::http::{Method, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};

use common::oidc::{self, Change, Provider};
use common::passkey::{Passkey, UP, UV};
use common::{Reply, TestApp};
use pley::sign_in::cbor::{Value as Cbor, encode};

const ORIGIN: &str = "https://pley.example.com";

/// A server at `ORIGIN` with passkeys and the test provider on: the
/// admin's token.
async fn with_every_way(app: &TestApp, provider: &Provider) -> String {
    let admin = app.setup_admin().await;
    let saved = app.put("/api/settings", &admin, json!({"public_addresses": [ORIGIN], "passkey_sign_in": true})).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());
    let body = json!({"name": "Home ID", "issuer": provider.issuer, "client_id": oidc::CLIENT_ID,
                      "client_secret": oidc::CLIENT_SECRET});
    let saved = app.put("/api/sign-in-provider", &admin, body).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());
    let saved = app.put("/api/settings", &admin, json!({"provider_sign_in": true})).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());
    admin
}

/// A call from Pley's page at `ORIGIN`.
async fn page(app: &TestApp, method: Method, uri: &str, token: Option<&str>, body: Option<Value>) -> Reply {
    app.call(method, uri, token, body, &[("origin", ORIGIN)]).await
}

async fn confirm(app: &TestApp, token: &str, password: &str) {
    let confirmed = page(app, Method::POST, "/api/me/confirm", Some(token), Some(json!({"password": password}))).await;
    assert_eq!(confirmed.status, StatusCode::OK, "{}", confirmed.text());
}

/// The cookies a reply sets: name → value.
fn cookies(reply: &Reply) -> HashMap<String, String> {
    reply
        .headers
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok()?.split(';').next()?.split_once('='))
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

/// A sign-in started at the provider: its address, and the browser's
/// cookie that goes with it (`name=value`).
struct Started {
    url: String,
    cookie: String,
}

fn started(reply: &Reply) -> Started {
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let cookie = cookies(reply).get("__Host-pley_provider").cloned().expect("the binding cookie");
    Started { url: reply.body["url"].as_str().unwrap().to_owned(), cookie: format!("__Host-pley_provider={cookie}") }
}

async fn start(app: &TestApp) -> Started {
    started(&page(app, Method::POST, "/api/auth/provider/start", None, Some(json!({"purpose": "sign_in"}))).await)
}

/// The provider's answer `query` arriving in a browser with `cookie`.
async fn callback(app: &TestApp, query: &str, cookie: &str) -> Reply {
    let uri = format!("/api/auth/provider/callback?{query}");
    app.call(Method::GET, &uri, None, None, &[("cookie", cookie)]).await
}

fn location(reply: &Reply) -> &str {
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.text());
    reply.headers.get("location").unwrap().to_str().unwrap()
}

/// `subject` signs in at the provider: the callback's reply.
async fn sign_in(app: &TestApp, provider: &Provider, subject: &str) -> Reply {
    let started = start(app).await;
    callback(app, &provider.sign_in(&started.url, subject), &started.cookie).await
}

/// Links the account of `token`, confirmed already, to `subject`.
async fn link(app: &TestApp, provider: &Provider, token: &str, subject: &str) {
    let linking = started(&page(app, Method::POST, "/api/me/provider/link", Some(token), None).await);
    let answer = callback(app, &provider.sign_in(&linking.url, subject), &linking.cookie).await;
    assert_eq!(location(&answer), "/account/security?provider=linked");
}

/// Adds `passkey` to the account of `token`, confirmed already.
async fn add(app: &TestApp, token: &str, passkey: &mut Passkey) {
    let options = page(app, Method::POST, "/api/me/passkeys/options", Some(token), None).await;
    assert_eq!(options.status, StatusCode::OK, "{}", options.text());
    let answer = passkey.register(&options.body, ORIGIN);
    let added = page(app, Method::POST, "/api/me/passkeys", Some(token), Some(answer)).await;
    assert_eq!(added.status, StatusCode::CREATED, "{}", added.text());
}

/// A challenge to sign in with a passkey.
async fn challenge(app: &TestApp) -> Value {
    let options = page(app, Method::POST, "/api/auth/passkey/options", None, None).await;
    assert_eq!(options.status, StatusCode::OK, "{}", options.text());
    options.body
}

/// Signs in with `passkey`, which clears the failures counted for this
/// address (5 refused answers a window lock it out).
async fn works(app: &TestApp, passkey: &mut Passkey) {
    let answer = passkey.assert(&challenge(app).await, ORIGIN);
    let signed_in = page(app, Method::POST, "/api/auth/passkey", None, Some(answer)).await;
    assert_eq!(signed_in.status, StatusCode::OK, "{}", signed_in.text());
}

/// `answer` with `change` made to one of its response's base64url fields.
fn with_field(answer: &Value, field: &str, change: impl FnOnce(Vec<u8>) -> Vec<u8>) -> Value {
    let mut changed = answer.clone();
    let bytes = URL_SAFE_NO_PAD.decode(answer["credential"]["response"][field].as_str().unwrap()).unwrap();
    changed["credential"]["response"][field] = json!(URL_SAFE_NO_PAD.encode(change(bytes)));
    changed
}

/// `answer` with `from` replaced by `to` in what the browser says of the
/// ceremony (`clientDataJSON`).
fn with_client_data(answer: &Value, from: &str, to: &str) -> Value {
    with_field(answer, "clientDataJSON", |bytes| {
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.contains(from), "{text}");
        text.replace(from, to).into_bytes()
    })
}

#[tokio::test]
async fn an_origin_that_only_looks_like_the_address_reaches_nothing() {
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_every_way(&app, &provider).await;
    let (bob, _) = app.user(&admin, "bob", json!({})).await;
    confirm(&app, &bob, "test-pass-1").await;
    let mut passkey = Passkey::new();
    add(&app, &bob, &mut passkey).await;
    let answer = passkey.assert(&challenge(&app).await, ORIGIN);

    let lookalikes: Vec<Vec<(&str, &str)>> = vec![
        // Another case, a trailing slash or dot, the default port, a path.
        vec![("origin", "https://PLEY.example.com")],
        vec![("origin", "HTTPS://pley.example.com")],
        vec![("origin", "https://pley.example.com/")],
        vec![("origin", "https://pley.example.com.")],
        vec![("origin", "https://pley.example.com:443")],
        vec![("origin", "https://pley.example.com/login")],
        vec![("origin", " https://pley.example.com")],
        // Plain HTTP, a user name, a name that reads the same, a subdomain,
        // a parent, and an origin no address has.
        vec![("origin", "http://pley.example.com")],
        vec![("origin", "https://pley.example.com@evil.example")],
        vec![("origin", "https://xn--ply-9la.example.com")],
        vec![("origin", "https://www.pley.example.com")],
        vec![("origin", "https://example.com")],
        vec![("origin", "null")],
        vec![("origin", "")],
        // Two origins, the address second.
        vec![("origin", "https://evil.example, https://pley.example.com")],
        // What isn't the page's to say, with no `Origin` or another's.
        vec![("host", "pley.example.com"), ("x-forwarded-host", "pley.example.com"), ("x-forwarded-proto", "https")],
        vec![("referer", "https://pley.example.com/login"), ("x-forwarded-for", "127.0.0.1")],
        vec![("origin", "https://evil.example"), ("host", "pley.example.com"), ("forwarded", "host=pley.example.com")],
        // The address, from a page the browser says isn't Pley's.
        vec![("origin", ORIGIN), ("sec-fetch-site", "same-site")],
        vec![("origin", ORIGIN), ("sec-fetch-site", "cross-site")],
        vec![("origin", ORIGIN), ("sec-fetch-site", "none")],
        vec![("origin", ORIGIN), ("sec-fetch-site", "SAME-ORIGIN")],
    ];
    for headers in lookalikes {
        let offered = app.call(Method::POST, "/api/auth/options", None, None, &headers).await;
        assert_eq!(offered.body["methods"], json!([{"kind": "password"}]), "{headers:?}");
        let anyone: [(&str, Option<Value>); 4] = [
            ("/api/auth/passkey/options", None),
            ("/api/auth/passkey", Some(answer.clone())),
            ("/api/auth/provider/start", Some(json!({"purpose": "sign_in"}))),
            ("/api/auth/continue", Some(json!({}))),
        ];
        for (uri, body) in anyone {
            let refused = app.call(Method::POST, uri, None, body, &headers).await;
            assert_eq!(refused.status, StatusCode::FORBIDDEN, "{uri} {headers:?}: {}", refused.text());
            assert_eq!(refused.body["code"], "not_a_public_address", "{uri} {headers:?}");
            assert!(refused.headers.get("set-cookie").is_none(), "{uri} {headers:?}");
        }
        for uri in ["/api/me/passkeys/options", "/api/me/provider/link"] {
            let refused = app.call(Method::POST, uri, Some(&bob), None, &headers).await;
            assert_eq!(refused.body["code"], "not_a_public_address", "{uri} {headers:?}: {}", refused.text());
        }
    }
    // None of it spent the answer.
    let signed_in = page(&app, Method::POST, "/api/auth/passkey", None, Some(answer)).await;
    assert_eq!(signed_in.status, StatusCode::OK, "{}", signed_in.text());

    // What answers by the connection rather than a token is never opened
    // to a frame without an origin, which is what a TV app's page looks
    // like (CORS); and nothing is opened with the browser's cookies.
    for origin in ["null", "file://", "app://pley"] {
        for uri in ["/api/auth/options", "/api/auth/tailscale"] {
            let asked = app.call(Method::POST, uri, None, Some(json!({})), &[("origin", origin)]).await;
            assert!(asked.headers.get("access-control-allow-origin").is_none(), "{uri} {origin}");
            let preflight = [("origin", origin), ("access-control-request-method", "POST")];
            let preflight = app.call(Method::OPTIONS, uri, None, None, &preflight).await;
            assert!(preflight.headers.get("access-control-allow-origin").is_none(), "{uri} {origin}");
        }
        for uri in ["/api/auth/passkey/options", "/api/auth/provider/start", "/api/auth/continue"] {
            let asked =
                app.call(Method::POST, uri, None, Some(json!({"purpose": "sign_in"})), &[("origin", origin)]).await;
            assert_eq!(asked.body["code"], "not_a_public_address", "{uri} {origin}");
            assert!(asked.headers.get("access-control-allow-credentials").is_none(), "{uri} {origin}");
        }
    }
}

#[tokio::test]
async fn another_sites_page_changes_nothing_with_the_browsers_session() {
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_every_way(&app, &provider).await;
    let admin_id = app.get("/api/auth/me", &admin).await.body["id"].as_i64().unwrap();
    let (bob, bob_id) = app.user(&admin, "bob", json!({})).await;
    confirm(&app, &bob, "test-pass-1").await;
    link(&app, &provider, &bob, "bob-sub").await;
    let mut passkey = Passkey::new();
    add(&app, &bob, &mut passkey).await;
    sqlx::query("UPDATE sessions SET confirmed_at = NULL").execute(&app.state.db.write).await.unwrap();
    let before = app.get("/api/me/sign-in", &bob).await.body;
    let passkey_id = before["methods"][1]["passkeys"][0]["id"].as_i64().expect("Bob's passkey");

    let provider_body =
        json!({"name": "Theirs", "issuer": provider.issuer, "client_id": "theirs", "client_secret": "theirs"});
    let bobs: Vec<(Method, String, Option<Value>)> = vec![
        (Method::POST, "/api/me/confirm".into(), Some(json!({"password": "test-pass-1"}))),
        (Method::POST, "/api/me/passkeys/options".into(), None),
        (Method::DELETE, format!("/api/me/passkeys/{passkey_id}"), None),
        (Method::POST, "/api/me/provider/link".into(), None),
        (Method::POST, "/api/me/provider/confirm".into(), None),
        (Method::DELETE, "/api/me/provider".into(), None),
        (Method::POST, "/api/me/tailscale".into(), None),
        (Method::DELETE, "/api/me/tailscale".into(), None),
        (Method::POST, "/api/auth/switch".into(), Some(json!({"user_id": admin_id}))),
    ];
    let admins: Vec<(Method, String, Option<Value>)> = vec![
        (Method::PUT, "/api/settings".into(), Some(json!({"passkey_sign_in": false, "tailscale_sign_in": true}))),
        (Method::PUT, "/api/settings".into(), Some(json!({"public_addresses": ["https://evil.example"]}))),
        (Method::PUT, "/api/sign-in-provider".into(), Some(provider_body)),
        (Method::DELETE, "/api/sign-in-provider".into(), None),
        (Method::DELETE, format!("/api/users/{bob_id}/sign-in-links/provider"), None),
        (Method::DELETE, format!("/api/users/{bob_id}/two-step"), None),
        (Method::PATCH, format!("/api/users/{bob_id}"), Some(json!({"is_admin": true}))),
    ];
    // Another site's page, as a browser of today says it and as one that
    // sends no Sec-Fetch-Site does; a frame without an origin; a sibling
    // site. Each with the browser's session cookie.
    let elsewhere: [&[(&str, &str)]; 5] = [
        &[("origin", "https://evil.example"), ("sec-fetch-site", "cross-site")],
        &[("origin", "https://evil.example"), ("sec-fetch-site", "")],
        &[("origin", "null"), ("sec-fetch-site", "")],
        &[("origin", "null"), ("sec-fetch-site", "cross-site")],
        &[("origin", "http://evil.pley.local:7539"), ("sec-fetch-site", "same-site")],
    ];
    for headers in elsewhere {
        for (session, calls) in [(&bob, &bobs), (&admin, &admins)] {
            for (method, uri, body) in calls {
                let refused = app.browser_call(method.clone(), uri, session, body.clone(), headers).await;
                assert_eq!(refused.status, StatusCode::FORBIDDEN, "{method} {uri} {headers:?}: {}", refused.text());
                assert!(refused.text().contains("didn't come from Pley's page"), "{method} {uri}: {}", refused.text());
            }
        }
        // Nor does one sign the browser in as whoever its device is.
        let tailscale = app.call(Method::POST, "/api/auth/tailscale", None, Some(json!({})), headers).await;
        assert_eq!(tailscale.status, StatusCode::FORBIDDEN, "{headers:?}");
        assert!(tailscale.headers.get("set-cookie").is_none());
    }

    // Nothing changed.
    assert_eq!(app.get("/api/me/sign-in", &bob).await.body, before);
    assert_eq!(app.get("/api/auth/me", &bob).await.body["is_admin"], false);
    let settings = app.get("/api/settings", &admin).await.body;
    assert_eq!(settings["public_addresses"], json!([ORIGIN]));
    assert_eq!((&settings["passkey_sign_in"], &settings["tailscale_sign_in"]), (&json!(true), &json!(false)));
    let status = app.get("/api/sign-in", &admin).await;
    assert!(status.mentions("Home ID") && !status.mentions("Theirs"), "{}", status.text());
    let unconfirmed = page(&app, Method::POST, "/api/me/passkeys/options", Some(&bob), None).await;
    assert_eq!(unconfirmed.body["code"], "confirm", "{}", unconfirmed.text());
}

#[tokio::test]
async fn apps_and_other_accounts_reach_no_ones_ways_to_sign_in() {
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_every_way(&app, &provider).await;
    let admin_id = app.get("/api/auth/me", &admin).await.body["id"].as_i64().unwrap();
    let (bob, bob_id) = app.user(&admin, "bob", json!({})).await;
    let (carol, carol_id) = app.user(&admin, "carol", json!({})).await;
    confirm(&app, &carol, "test-pass-1").await;
    link(&app, &provider, &carol, "carol-sub").await;
    let every_scope = "library play playlists profiles requests approvals activity server";
    let (admins_app, _) = app.app_token(admin_id, every_scope).await;
    let (bobs_app, _) = app.app_token(bob_id, "library play playlists profiles requests").await;

    let provider_body =
        json!({"name": "Theirs", "issuer": provider.issuer, "client_id": "theirs", "client_secret": "theirs"});
    // An account's own ways to sign in: no app's token, even one of Pley's
    // own apps that an administrator allowed everything.
    let own: Vec<(Method, &str, Option<Value>)> = vec![
        (Method::GET, "/api/me/sign-in", None),
        (Method::POST, "/api/me/confirm", Some(json!({"password": "secret-one"}))),
        (Method::POST, "/api/me/passkeys/options", None),
        (Method::POST, "/api/me/passkeys", Some(json!({"challenge": "x", "credential": {}}))),
        (Method::DELETE, "/api/me/passkeys/1", None),
        (Method::POST, "/api/me/provider/link", None),
        (Method::POST, "/api/me/provider/confirm", None),
        (Method::DELETE, "/api/me/provider", None),
        (Method::POST, "/api/me/tailscale", None),
        (Method::DELETE, "/api/me/tailscale", None),
    ];
    // The server's: administrators only, and never an app.
    let carols_link = format!("/api/users/{carol_id}/sign-in-links/provider");
    let servers: Vec<(Method, &str, Option<Value>)> = vec![
        (Method::GET, "/api/sign-in", None),
        (Method::GET, "/api/sign-in-provider", None),
        (Method::PUT, "/api/sign-in-provider", Some(provider_body)),
        (Method::DELETE, "/api/sign-in-provider", None),
        (Method::DELETE, &carols_link, None),
        (Method::GET, "/api/settings", None),
        (Method::PUT, "/api/settings", Some(json!({"provider_sign_in": false, "tailscale_sign_in": true}))),
    ];
    for token in [&admins_app, &bobs_app] {
        for (method, uri, body) in own.iter().chain(&servers) {
            let refused = app.call(method.clone(), uri, Some(token), body.clone(), &[("origin", ORIGIN)]).await;
            let status = refused.status;
            assert!(
                matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED),
                "{method} {uri}: {status} {}",
                refused.text()
            );
            assert!(!refused.mentions(oidc::CLIENT_SECRET) && !refused.mentions("carol-sub"), "{method} {uri}");
        }
    }
    for (method, uri, body) in &servers {
        let refused = app.call(method.clone(), uri, Some(&bob), body.clone(), &[("origin", ORIGIN)]).await;
        let status = refused.status;
        assert!(
            matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED),
            "{method} {uri}: {status} {}",
            refused.text()
        );
    }
    // Nor without signing in.
    for (method, uri, body) in own.iter().chain(&servers) {
        let refused = app.call(method.clone(), uri, None, body.clone(), &[("origin", ORIGIN)]).await;
        let status = refused.status;
        assert!(
            matches!(status, StatusCode::UNAUTHORIZED | StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED),
            "{method} {uri}: {status}"
        );
    }

    // Nothing an administrator, the account or anyone is answered carries
    // the client secret, or whom an account is linked to at the provider.
    let asked: [(&str, Option<&str>); 7] = [
        ("/api/sign-in", Some(&admin)),
        ("/api/settings", Some(&admin)),
        ("/api/users", Some(&admin)),
        ("/api/server", None),
        ("/api/server", Some(&bob)),
        ("/api/auth/me", Some(&carol)),
        ("/api/me/sign-in", Some(&bob)),
    ];
    for (uri, token) in asked {
        let answer = app.call(Method::GET, uri, token, None, &[("origin", ORIGIN)]).await;
        assert_eq!(answer.status, StatusCode::OK, "{uri}: {}", answer.text());
        assert!(!answer.mentions(oidc::CLIENT_SECRET), "{uri}");
        assert!(!answer.mentions("carol-sub"), "{uri}");
    }
    // Kept sealed, not as it was typed.
    let kept: Vec<String> =
        sqlx::query_scalar("SELECT client_secret FROM sign_in_provider").fetch_all(&app.state.db.read).await.unwrap();
    assert!(kept.iter().all(|sealed| !sealed.is_empty() && !sealed.contains(oidc::CLIENT_SECRET)), "{kept:?}");
    // Still Carol's link, and still on.
    assert_eq!(app.get("/api/auth/me", &carol).await.body["links"], json!([{"kind": "provider", "name": "Home ID"}]));
}

#[tokio::test]
async fn the_options_say_nothing_of_who_has_an_account() {
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_every_way(&app, &provider).await;
    let options = async || page(&app, Method::POST, "/api/auth/options", None, Some(json!({"username": "bob"}))).await;
    let nobody_yet = options().await;
    let empty_challenge = challenge(&app).await;

    let (bob, _) = app.user(&admin, "bob", json!({})).await;
    confirm(&app, &bob, "test-pass-1").await;
    link(&app, &provider, &bob, "bob-sub").await;
    let mut passkey = Passkey::new();
    add(&app, &bob, &mut passkey).await;
    app.turn_on_two_step(&bob, "test-pass-1").await;

    // The same answer once Bob has every way to sign in, whatever is asked.
    let with_bob = options().await;
    assert_eq!(with_bob.status, StatusCode::OK, "{}", with_bob.text());
    assert_eq!(with_bob.body, nobody_yet.body);
    assert_eq!(
        with_bob.body["methods"],
        json!([{"kind": "password"}, {"kind": "passkey"}, {"kind": "provider", "name": "Home ID"}])
    );
    assert!(!with_bob.mentions("bob"));
    let asked = app.call(Method::POST, "/api/auth/options?username=bob&user=bob", None, None, &[("origin", ORIGIN)]);
    assert_eq!(asked.await.body, nobody_yet.body);
    // A challenge names no credential and no account: the passkey says
    // whose it is.
    let now = challenge(&app).await;
    let shape = |options: &Value| {
        let mut options = options.clone();
        options["challenge"] = Value::Null;
        options
    };
    assert_eq!(shape(&now), shape(&empty_challenge));
    assert!(now.get("allowCredentials").is_none_or(|list| list == &json!([])), "{now}");

    // A password is refused the same for no account, a wrong password, an
    // account with a second step, a disabled one, and one with no password.
    let (_, dave_id) = app.user(&admin, "dave", json!({})).await;
    let disabled = app.patch(&format!("/api/users/{dave_id}"), &admin, json!({"disabled": true})).await;
    assert_eq!(disabled.status, StatusCode::OK, "{}", disabled.text());
    app.user(&admin, "carol", json!({})).await;
    sqlx::query("UPDATE users SET password_hash = '!provider' WHERE username = 'carol'")
        .execute(&app.state.db.write)
        .await
        .unwrap();
    let nobody = app.try_login("nobody", "nope-nope-1").await;
    assert_eq!(nobody.status, StatusCode::UNAUTHORIZED);
    for (username, password) in [
        ("bob", "nope-nope-1"),
        ("dave", "nope-nope-1"),
        ("carol", "nope-nope-1"),
        ("carol", ""),
        ("carol", "!provider"),
    ] {
        let refused = app.try_login(username, password).await;
        assert_eq!((refused.status, &refused.body), (nobody.status, &nobody.body), "{username}");
        assert!(refused.headers.get("set-cookie").is_none());
    }
}

#[tokio::test]
async fn a_providers_answer_signs_in_only_whom_its_subject_is_linked_to() {
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_every_way(&app, &provider).await;
    let (bob, _) = app.user(&admin, "bob", json!({})).await;
    confirm(&app, &bob, "test-pass-1").await;
    link(&app, &provider, &bob, "bob-sub").await;
    let refused = |reply: &Reply, code: &str| {
        assert!(location(reply).contains(&format!("provider_error={code}")), "{}", location(reply));
        assert!(!cookies(reply).contains_key("pley_token"));
        assert!(!cookies(reply).contains_key("__Host-pley_pending"));
    };
    let works = async || assert_eq!(location(&sign_in(&app, &provider, "bob-sub").await), "/");

    // Someone at the provider who says they are Bob or the administrator
    // by every name it has, verified or not: only the subject counts.
    let names: Change = Box::new(|c| {
        for name in ["email", "preferred_username", "name", "nickname", "upn", "username"] {
            c[name] = json!("admin");
        }
        c["email"] = json!("bob");
        c["email_verified"] = json!(true);
        c["amr"] = json!(["mfa", "hwk"]);
        c["acr"] = json!("urn:mace:incommon:iap:gold");
    });
    provider.behave(|b| b.claims = Some(names));
    for subject in ["mallory-sub", "bob", "admin", "1", "BOB-SUB", "bob-sub ", "bob-sub\u{0}"] {
        refused(&sign_in(&app, &provider, subject).await, "not_linked");
    }
    works().await;
    provider.behave(|b| b.claims = None);

    // A code the provider gave for one sign-in, sent as another's answer:
    // the provider holds it to the first one's verifier (PKCE), and the ID
    // token to its nonce.
    let (theirs, mine) = (start(&app).await, start(&app).await);
    let answer: HashMap<String, String> =
        url::form_urlencoded::parse(provider.sign_in(&theirs.url, "bob-sub").as_bytes()).into_owned().collect();
    let state = url::Url::parse(&mine.url).unwrap().query_pairs().find(|(k, _)| k == "state").unwrap().1.into_owned();
    let injected = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("state", &state)
        .append_pair("code", &answer["code"])
        .append_pair("iss", &provider.issuer)
        .finish();
    let injected = callback(&app, &injected, &mine.cookie).await;
    assert!(location(&injected).contains("provider_error="), "{}", location(&injected));
    assert!(!cookies(&injected).contains_key("pley_token"));
    works().await;

    // ID tokens, beyond what sign_in_provider.rs sends: not valid yet,
    // authorized for another client, a subject that isn't text, none.
    let claims: Vec<(&str, Change)> = vec![
        ("not valid yet", Box::new(|c| c["nbf"] = json!(pley::util::now() + 600))),
        ("for another party", Box::new(|c| c["azp"] = json!("someone-else"))),
        (
            "another party's, with ours",
            Box::new(|c| {
                c["aud"] = json!(["someone-else", oidc::CLIENT_ID]);
                c["azp"] = json!("someone-else");
            }),
        ),
        ("a subject that is a number", Box::new(|c| c["sub"] = json!(1))),
        ("a subject that is a list", Box::new(|c| c["sub"] = json!(["bob-sub"]))),
        ("no subject", Box::new(|c| drop(c.as_object_mut().unwrap().remove("sub")))),
        ("no expiry", Box::new(|c| drop(c.as_object_mut().unwrap().remove("exp")))),
        ("an expiry that is text", Box::new(|c| c["exp"] = json!("9999999999"))),
        ("an expiry before any clock", Box::new(|c| c["exp"] = json!(-1e300))),
        ("issued after any clock", Box::new(|c| c["iat"] = json!(1e300))),
        ("no nonce", Box::new(|c| drop(c.as_object_mut().unwrap().remove("nonce")))),
        ("a nonce that is a list", Box::new(|c| c["nonce"] = json!([c["nonce"].clone()]))),
    ];
    for (why, change) in claims {
        provider.behave(|b| b.claims = Some(change));
        refused(&sign_in(&app, &provider, "bob-sub").await, "refused");
        provider.behave(|b| b.claims = None);
        works().await;
        let _ = why;
    }
    // A header without a key id while the provider lists two keys, and one
    // naming a key by an address or a certificate of its own.
    let second = std::sync::Arc::new(oidc::Key::new("k2"));
    provider.behave(|b| b.listed.push(second));
    app.state.providers.age_kept(std::time::Duration::from_secs(3700));
    for header in [
        json!({"alg": "ES256"}),
        json!({"alg": "ES256", "kid": "k1", "x5u": "https://evil.example/cert"}),
        json!({"alg": "ES256", "kid": "k1", "x5c": ["MIIB"]}),
        json!({"alg": "ES256", "kid": ["k1"]}),
        json!({"alg": "ES384", "kid": "k1"}),
        json!({"alg": "es256", "kid": "k1"}),
    ] {
        provider.behave(|b| b.header = Some(header.clone()));
        refused(&sign_in(&app, &provider, "bob-sub").await, "refused");
        provider.behave(|b| b.header = None);
        works().await;
    }
}

#[tokio::test]
async fn a_passkeys_answer_is_held_to_its_own_ceremony() {
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_every_way(&app, &provider).await;
    let (bob, _) = app.user(&admin, "bob", json!({})).await;
    let (carol, _) = app.user(&admin, "carol", json!({})).await;
    confirm(&app, &bob, "test-pass-1").await;
    confirm(&app, &carol, "test-pass-1").await;
    let mut bobs = Passkey::new();
    add(&app, &bob, &mut bobs).await;
    let sign_in_with = |answer: Value| page(&app, Method::POST, "/api/auth/passkey", None, Some(answer));
    let add_with = async |token: &str, answer: Value| {
        page(&app, Method::POST, "/api/me/passkeys", Some(token), Some(answer)).await
    };

    // A challenge to add a passkey doesn't sign in, nor one to sign in add
    // a passkey; nor does Carol's challenge add one for Bob.
    let adding = page(&app, Method::POST, "/api/me/passkeys/options", Some(&carol), None).await.body;
    let mut as_sign_in = adding.clone();
    as_sign_in["rpId"] = adding["rp"]["id"].clone();
    let crossed = sign_in_with(bobs.assert(&as_sign_in, ORIGIN)).await;
    assert_eq!(crossed.body["code"], "passkey_refused", "{}", crossed.text());
    works(&app, &mut bobs).await;
    let mut carols = Passkey::new();
    let theirs = add_with(&bob, carols.register(&adding, ORIGIN)).await;
    assert_eq!(theirs.body["code"], "passkey_refused", "{}", theirs.text());
    let adding = page(&app, Method::POST, "/api/me/passkeys/options", Some(&carol), None).await.body;
    let mut signing_in = challenge(&app).await;
    signing_in["rp"] = adding["rp"].clone();
    signing_in["user"] = adding["user"].clone();
    let crossed = add_with(&carol, carols.register(&signing_in, ORIGIN)).await;
    assert_eq!(crossed.body["code"], "passkey_refused", "{}", crossed.text());

    // What the browser says of the ceremony: its kind, its page, a page
    // framed by another site, another challenge.
    let adding = page(&app, Method::POST, "/api/me/passkeys/options", Some(&carol), None).await.body;
    let good = carols.register(&adding, ORIGIN);
    for (from, to) in [
        ("webauthn.create", "webauthn.get"),
        (ORIGIN, "https://evil.example"),
        (ORIGIN, "https://pley.example.com:443"),
        (ORIGIN, "https://PLEY.example.com"),
        (ORIGIN, "http://pley.example.com"),
        (r#""crossOrigin":false"#, r#""crossOrigin":true"#),
    ] {
        let refused = add_with(&carol, with_client_data(&good, from, to)).await;
        assert_eq!(refused.body["code"], "passkey_refused", "{to}: {}", refused.text());
        assert_ne!(refused.status, StatusCode::CREATED);
    }
    // A challenge answers once, refused or not: each of those spent it.
    let spent = add_with(&carol, good).await;
    assert_eq!(spent.body["code"], "passkey_refused", "{}", spent.text());

    // Attestation objects that aren't what CBOR and WebAuthn allow.
    let deep = [vec![0x81; 64], vec![0x00]].concat();
    let object = |fields: Vec<(&str, Cbor)>| {
        encode(&Cbor::Map(fields.into_iter().map(|(name, value)| (Cbor::Text(name.into()), value)).collect()))
    };
    let malformed: Vec<(&str, Vec<u8>)> = vec![
        ("nothing", vec![]),
        ("not CBOR", b"<html>".to_vec()),
        ("lists 64 deep", deep),
        ("a byte string of 2^64 bytes", vec![0x5b, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]),
        ("a map of 2^32 pairs", vec![0xba, 0xff, 0xff, 0xff, 0xff]),
        ("an indefinite map", vec![0xbf, 0xff]),
        ("a tag", vec![0xc0, 0xa0]),
        ("an empty map", vec![0xa0]),
        ("no authenticator data", object(vec![("fmt", Cbor::Text("none".into())), ("attStmt", Cbor::Map(vec![]))])),
        (
            "authenticator data cut short",
            object(vec![
                ("fmt", Cbor::Text("none".into())),
                ("attStmt", Cbor::Map(vec![])),
                ("authData", Cbor::Bytes(vec![0; 36])),
            ]),
        ),
    ];
    for (why, bytes) in malformed {
        let adding = page(&app, Method::POST, "/api/me/passkeys/options", Some(&carol), None).await.body;
        let answer = with_field(&carols.register(&adding, ORIGIN), "attestationObject", |_| bytes);
        let refused = add_with(&carol, answer).await;
        assert!(refused.status.is_client_error(), "{why}: {} {}", refused.status, refused.text());
    }
    // A good object with a byte after it, or cut short; and flags without
    // the person verified, or there.
    for cut in [false, true] {
        let adding = page(&app, Method::POST, "/api/me/passkeys/options", Some(&carol), None).await.body;
        let answer = with_field(&carols.register(&adding, ORIGIN), "attestationObject", |bytes| {
            if cut { bytes[..bytes.len() - 20].to_vec() } else { [bytes, vec![0x00]].concat() }
        });
        let refused = add_with(&carol, answer).await;
        assert!(refused.status.is_client_error(), "cut {cut}: {} {}", refused.status, refused.text());
    }
    for flags in [UP, UV, 0] {
        carols.flags = flags;
        let adding = page(&app, Method::POST, "/api/me/passkeys/options", Some(&carol), None).await.body;
        let refused = add_with(&carol, carols.register(&adding, ORIGIN)).await;
        assert_eq!(refused.body["code"], "passkey_refused", "flags {flags}: {}", refused.text());
    }
    carols.flags = UP | UV;
    let listed = app.get("/api/me/sign-in", &carol).await;
    assert_eq!(listed.body["methods"][1], json!({"kind": "passkey", "passkeys": []}), "{}", listed.text());

    // Bob's credential id and user handle with someone else's key.
    let mut forged = Passkey::new();
    forged.id = bobs.id.clone();
    forged.handle = bobs.handle.clone();
    let refused = sign_in_with(forged.assert(&challenge(&app).await, ORIGIN)).await;
    assert_eq!(refused.body["code"], "passkey_refused", "{}", refused.text());
    works(&app, &mut bobs).await;
    // His own answer with its signature or what it signed changed.
    let good = bobs.assert(&challenge(&app).await, ORIGIN);
    let flipped = with_field(&good, "signature", |mut bytes| {
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        bytes
    });
    assert_eq!(sign_in_with(flipped).await.body["code"], "passkey_refused");
    let good = bobs.assert(&challenge(&app).await, ORIGIN);
    assert_eq!(sign_in_with(with_field(&good, "signature", |_| vec![])).await.body["code"], "passkey_refused");
    let good = bobs.assert(&challenge(&app).await, ORIGIN);
    let longer = with_field(&good, "authenticatorData", |bytes| [bytes, vec![0; 4]].concat());
    assert_eq!(sign_in_with(longer).await.body["code"], "passkey_refused");
    works(&app, &mut bobs).await;
}

#[tokio::test]
async fn a_passkey_answers_only_for_its_own_account_while_it_is_enabled() {
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_every_way(&app, &provider).await;
    let (bob, bob_id) = app.user(&admin, "bob", json!({})).await;
    let (carol, _) = app.user(&admin, "carol", json!({})).await;
    confirm(&app, &bob, "test-pass-1").await;
    confirm(&app, &carol, "test-pass-1").await;
    let (mut bobs, mut carols) = (Passkey::new(), Passkey::new());
    add(&app, &bob, &mut bobs).await;
    add(&app, &carol, &mut carols).await;
    sqlx::query("UPDATE sessions SET confirmed_at = NULL").execute(&app.state.db.write).await.unwrap();

    // Carol's passkey doesn't confirm who is using Bob's session, as
    // herself or under his user handle.
    let hers = carols.assert(&challenge(&app).await, ORIGIN);
    let refused = page(&app, Method::POST, "/api/me/confirm", Some(&bob), Some(json!({"passkey": hers}))).await;
    assert_eq!(refused.body["code"], "passkey_refused", "{}", refused.text());
    let mut as_bob = carols.assert(&challenge(&app).await, ORIGIN);
    as_bob["credential"]["response"]["userHandle"] = json!(URL_SAFE_NO_PAD.encode(&bobs.handle));
    let refused = page(&app, Method::POST, "/api/me/confirm", Some(&bob), Some(json!({"passkey": as_bob}))).await;
    assert_eq!(refused.body["code"], "passkey_refused", "{}", refused.text());
    let unconfirmed = page(&app, Method::POST, "/api/me/passkeys/options", Some(&bob), None).await;
    assert_eq!(unconfirmed.body["code"], "confirm", "{}", unconfirmed.text());
    // His own does, from Pley's page only.
    let his = bobs.assert(&challenge(&app).await, ORIGIN);
    let elsewhere = bobs.assert(&challenge(&app).await, "https://evil.example");
    let refused = page(&app, Method::POST, "/api/me/confirm", Some(&bob), Some(json!({"passkey": elsewhere}))).await;
    assert_eq!(refused.body["code"], "passkey_refused", "{}", refused.text());
    let confirmed = page(&app, Method::POST, "/api/me/confirm", Some(&bob), Some(json!({"passkey": his}))).await;
    assert_eq!(confirmed.status, StatusCode::OK, "{}", confirmed.text());

    // A disabled account's passkey signs nobody in.
    let disabled = app.patch(&format!("/api/users/{bob_id}"), &admin, json!({"disabled": true})).await;
    assert_eq!(disabled.status, StatusCode::OK, "{}", disabled.text());
    let answer = bobs.assert(&challenge(&app).await, ORIGIN);
    let refused = page(&app, Method::POST, "/api/auth/passkey", None, Some(answer)).await;
    assert!(refused.status.is_client_error(), "{}", refused.text());
    assert!(refused.headers.get("set-cookie").is_none() && refused.body.get("token").is_none());
    works(&app, &mut carols).await;
}

#[tokio::test]
async fn turning_a_way_off_ends_what_was_waiting_on_it() {
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_every_way(&app, &provider).await;
    let (bob, _) = app.user(&admin, "bob", json!({})).await;
    let (_, recovery) = app.turn_on_two_step(&bob, "test-pass-1").await;
    let confirmed = page(
        &app,
        Method::POST,
        "/api/me/confirm",
        Some(&bob),
        Some(json!({"password": "test-pass-1", "code": recovery[0]})),
    )
    .await;
    assert_eq!(confirmed.status, StatusCode::OK, "{}", confirmed.text());
    link(&app, &provider, &bob, "bob-sub").await;
    let mut passkey = Passkey::new();
    add(&app, &bob, &mut passkey).await;
    let turn = async |switch: &str, on: bool| {
        let saved = app.put("/api/settings", &admin, json!({switch: on})).await;
        assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());
    };

    // The provider: a sign-in at its page, one waiting for its second
    // step, and a confirmation half done.
    let waiting = start(&app).await;
    let answer = sign_in(&app, &provider, "bob-sub").await;
    let ticket = format!("__Host-pley_pending={}", cookies(&answer)["__Host-pley_pending"]);
    let confirming = started(&page(&app, Method::POST, "/api/me/provider/confirm", Some(&bob), None).await);
    sqlx::query("UPDATE sessions SET confirmed_at = NULL").execute(&app.state.db.write).await.unwrap();
    let half = callback(&app, &provider.sign_in(&confirming.url, "bob-sub"), &confirming.cookie).await;
    assert_eq!(location(&half), "/account/security?provider=second_step");
    turn("provider_sign_in", false).await;
    let late = callback(&app, &provider.sign_in(&waiting.url, "bob-sub"), &waiting.cookie).await;
    assert!(location(&late).contains("provider_error="), "{}", location(&late));
    assert!(!cookies(&late).contains_key("pley_token"));
    let headers = [("cookie", ticket.as_str()), ("origin", ORIGIN)];
    let go_on =
        async || app.call(Method::POST, "/api/auth/continue", None, Some(json!({"code": recovery[1]})), &headers).await;
    let gone = go_on().await;
    assert_eq!(gone.status, StatusCode::FORBIDDEN, "{}", gone.text());
    assert!(!cookies(&gone).contains_key("pley_token"));
    // On again, they stay ended.
    turn("provider_sign_in", true).await;
    assert_eq!(go_on().await.body["code"], "expired");
    let late = callback(&app, &provider.sign_in(&waiting.url, "bob-sub"), &waiting.cookie).await;
    assert!(location(&late).contains("provider_error=expired"), "{}", location(&late));
    let code = json!({"code": recovery[2]});
    let unfinished = page(&app, Method::POST, "/api/me/confirm", Some(&bob), Some(code)).await;
    assert_ne!(unfinished.status, StatusCode::OK, "{}", unfinished.text());
    let unconfirmed = page(&app, Method::POST, "/api/me/passkeys/options", Some(&bob), None).await;
    assert_eq!(unconfirmed.body["code"], "confirm", "{}", unconfirmed.text());

    // Passkeys: a challenge given before doesn't sign in while they are
    // off, and nothing offers them.
    let given = passkey.assert(&challenge(&app).await, ORIGIN);
    turn("passkey_sign_in", false).await;
    let refused = page(&app, Method::POST, "/api/auth/passkey", None, Some(given)).await;
    assert!(refused.status.is_client_error(), "{}", refused.text());
    assert!(refused.headers.get("set-cookie").is_none());
    let offered = page(&app, Method::POST, "/api/auth/options", None, None).await;
    assert_eq!(offered.body["methods"], json!([{"kind": "password"}, {"kind": "provider", "name": "Home ID"}]));
    // Nor does his passkey confirm who he is, or count as his second step.
    assert_eq!(app.get("/api/me/sign-in", &bob).await.body["confirm_with"], json!(["password", "provider"]));
}

#[tokio::test]
async fn codes_guessed_after_one_way_in_count_after_every_other() {
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_every_way(&app, &provider).await;
    let (bob, _) = app.user(&admin, "bob", json!({})).await;
    let (secret, recovery) = app.turn_on_two_step(&bob, "test-pass-1").await;
    let confirmed = page(
        &app,
        Method::POST,
        "/api/me/confirm",
        Some(&bob),
        Some(json!({"password": "test-pass-1", "code": recovery[0]})),
    )
    .await;
    assert_eq!(confirmed.status, StatusCode::OK, "{}", confirmed.text());
    link(&app, &provider, &bob, "bob-sub").await;

    // Whoever has Bob at the provider guesses his code until refused.
    let answer = sign_in(&app, &provider, "bob-sub").await;
    let ticket = format!("__Host-pley_pending={}", cookies(&answer)["__Host-pley_pending"]);
    let headers = [("cookie", ticket.as_str()), ("origin", ORIGIN)];
    let mut guesses = 0;
    loop {
        let guess = app.call(Method::POST, "/api/auth/continue", None, Some(json!({"code": "000000"})), &headers).await;
        if guess.status == StatusCode::TOO_MANY_REQUESTS {
            break;
        }
        assert_eq!(guess.status, StatusCode::UNAUTHORIZED, "{}", guess.text());
        guesses += 1;
        assert!(guesses <= 10, "guesses after the provider are limited");
    }
    // A new sign-in at the provider, his password, or a session of his
    // that confirms who he is gets no more guesses: the right code waits.
    let code = pley::two_step::code_at(&secret, pley::util::now());
    let again = sign_in(&app, &provider, "bob-sub").await;
    let ticket = format!("__Host-pley_pending={}", cookies(&again)["__Host-pley_pending"]);
    let headers = [("cookie", ticket.as_str()), ("origin", ORIGIN)];
    let by_provider = app.call(Method::POST, "/api/auth/continue", None, Some(json!({"code": code})), &headers).await;
    assert_eq!(by_provider.status, StatusCode::TOO_MANY_REQUESTS, "{}", by_provider.text());
    let login = json!({"username": "bob", "password": "test-pass-1", "code": code});
    let by_password = app.call(Method::POST, "/api/auth/login", None, Some(login), &[]).await;
    assert_eq!(by_password.status, StatusCode::TOO_MANY_REQUESTS, "{}", by_password.text());
    assert!(by_password.headers.get("set-cookie").is_none());
    sqlx::query("UPDATE sessions SET confirmed_at = NULL").execute(&app.state.db.write).await.unwrap();
    let confirming = json!({"password": "test-pass-1", "code": code});
    let by_session = page(&app, Method::POST, "/api/me/confirm", Some(&bob), Some(confirming)).await;
    assert_eq!(by_session.status, StatusCode::TOO_MANY_REQUESTS, "{}", by_session.text());
}

#[tokio::test]
async fn a_session_tailscale_began_stays_out_of_administrators_profiles() {
    // What `sessions.by_tailscale` holds a session to, whichever computer
    // runs the tests: sign_in_tailscale.rs signs in through a `tailscaled`
    // of its own, on Unix only.
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let admin_id = app.get("/api/auth/me", &admin).await.body["id"].as_i64().unwrap();
    let pin = app.put("/api/me/pin", &admin, json!({"pin": "4321", "password": "secret-one"})).await;
    assert_eq!(pin.status, StatusCode::NO_CONTENT, "{}", pin.text());
    let (_, sam_id) = app.user(&admin, "sam", json!({})).await;
    let by_password = app.login("sam", "test-pass-1").await;
    let by_tailscale = app.login("sam", "test-pass-1").await;
    sqlx::query("UPDATE sessions SET by_tailscale = 1 WHERE token_hash = ?")
        .bind(pley::auth::hash_token(&by_tailscale))
        .execute(&app.state.db.write)
        .await
        .unwrap();
    app.state.auth.forget_user(sam_id);

    let switch = json!({"user_id": admin_id, "pin": "4321"});
    let refused = app.post("/api/auth/switch", &by_tailscale, switch.clone()).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text());
    assert_eq!(refused.body["code"], "not_from_tailscale");
    let switching = app.login("sam", "test-pass-1").await;
    assert_eq!(app.post("/api/auth/switch", &switching, switch).await.status, StatusCode::OK);

    // Tailscale sign-in is off, and no `tailscaled` answers here: nobody
    // is offered it or signed in by it, whatever a request says of itself.
    let over = ("100.101.0.2:51000", "100.101.0.1:7539");
    let claims = [("host", "media.tail1234.ts.net:7539"), ("tailscale-user-login", "sam@example.com")];
    let offered = app.call_over(over, Method::POST, "/api/auth/options", None, None, &claims).await;
    assert_eq!(offered.body["methods"], json!([{"kind": "password"}]), "{}", offered.text());
    let signed_in = app.call_over(over, Method::POST, "/api/auth/tailscale", None, Some(json!({})), &claims).await;
    assert!(signed_in.status.is_client_error() || signed_in.status.is_server_error(), "{}", signed_in.text());
    assert!(signed_in.headers.get("set-cookie").is_none() && signed_in.body.get("token").is_none());

    // Made an administrator, Sam keeps the session his password began.
    let made = app.patch(&format!("/api/users/{sam_id}"), &admin, json!({"is_admin": true})).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.text());
    assert_eq!(app.get("/api/auth/me", &by_tailscale).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(app.get("/api/auth/me", &by_password).await.body["is_admin"], true);
}

#[tokio::test]
async fn an_app_allowed_from_a_session_tailscale_began_stays_out_of_administrators_profiles() {
    // Whoever reached Sam's linked device has his session, allows a TV from
    // it, and knows the administrator's PIN.
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let admin_id = app.get("/api/auth/me", &admin).await.body["id"].as_i64().unwrap();
    let pin = app.put("/api/me/pin", &admin, json!({"pin": "4321", "password": "secret-one"})).await;
    assert_eq!(pin.status, StatusCode::NO_CONTENT, "{}", pin.text());
    let (by_password, sam_id) = app.user(&admin, "sam", json!({})).await;
    let (_, kim_id) = app.user(&admin, "kim", json!({})).await;
    let by_tailscale = app.login("sam", "test-pass-1").await;
    sqlx::query("UPDATE sessions SET by_tailscale = 1 WHERE token_hash = ?")
        .bind(pley::auth::hash_token(&by_tailscale))
        .execute(&app.state.db.write)
        .await
        .unwrap();
    app.state.auth.forget_user(sam_id);
    let (_, refresh) = app.tv_allowed_by(&by_tailscale).await;
    let (own_access, own_refresh) = app.tv_allowed_by(&by_password).await;
    let begun: Vec<(bool, bool)> = sqlx::query_as("SELECT by_tailscale, by_plain_provider FROM app_grants ORDER BY id")
        .fetch_all(&app.state.db.read)
        .await
        .unwrap();
    assert_eq!(begun, [(true, false), (false, false)]);

    let refused = async |refresh: &str, pin: Option<&str>| {
        let switch = app.app_switch(refresh, admin_id, pin).await;
        assert_eq!(switch.status, StatusCode::BAD_REQUEST, "{}", switch.text());
        // The same answer with a wrong PIN or none: nothing to guess it by.
        assert_eq!((&switch.body["error"], &switch.body["reason"]), (&json!("invalid_grant"), &json!("not_allowed")));
        assert!(switch.body["error_description"].as_str().unwrap().contains("Tailscale"), "{}", switch.text());
        assert!(switch.body.get("access_token").is_none());
    };
    refused(&refresh, Some("4321")).await;
    refused(&refresh, Some("0000")).await;
    refused(&refresh, None).await;
    let failures: i64 = sqlx::query_scalar("SELECT pin_failures FROM users WHERE id = ?")
        .bind(admin_id)
        .fetch_one(&app.state.db.read)
        .await
        .unwrap();
    assert_eq!(failures, 0, "no PIN was checked");
    // Its refreshed tokens are the same grant's.
    let refreshed = app.app_refresh(&refresh).await;
    assert_eq!(refreshed.status, StatusCode::OK, "{}", refreshed.text());
    let refresh = refreshed.body["refresh_token"].as_str().unwrap().to_owned();
    refused(&refresh, Some("4321")).await;
    // So is the grant on another profile it switched to.
    let switched = app.app_switch(&refresh, kim_id, None).await;
    assert_eq!(switched.status, StatusCode::OK, "{}", switched.text());
    let (as_kim, refresh) =
        (switched.body["access_token"].as_str().unwrap(), switched.body["refresh_token"].as_str().unwrap());
    assert_eq!(app.get("/api/auth/me", as_kim).await.body["username"], "kim");
    refused(refresh, Some("4321")).await;

    // A grant can't be moved to an administrator's profile whatever was
    // checked before: Kim may have been made one in between.
    let grant_id: i64 =
        sqlx::query_scalar("SELECT id FROM app_grants WHERE by_tailscale").fetch_one(&app.state.db.read).await.unwrap();
    let moving = pley::auth::grants::SwitchInput {
        token: refresh.to_owned(),
        grant_id,
        user_id: admin_id,
        by_cast: false,
        user_agent: None,
        ip: None,
    };
    assert!(pley::auth::grants::switch_profile(&app.state.db, moving).await.is_err());
    assert_eq!(app.get("/api/auth/me", as_kim).await.body["username"], "kim");

    // Kim is made an administrator: the app on her profile, which Sam's
    // Tailscale session allowed, ends. The TV Sam's password allowed
    // switches to the administrator with the PIN, as ever.
    let made = app.patch(&format!("/api/users/{kim_id}"), &admin, json!({"is_admin": true})).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.text());
    assert_eq!(app.get("/api/auth/me", as_kim).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(app.app_refresh(refresh).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(app.get("/api/auth/me", &own_access).await.body["username"], "sam");
    let switched = app.app_switch(&own_refresh, admin_id, Some("4321")).await;
    assert_eq!(switched.status, StatusCode::OK, "{}", switched.text());

    // Sam is made one: an app his Tailscale session allowed ends, on his
    // profile or another's.
    let (mine, _) = app.tv_allowed_by(&by_tailscale).await;
    let (_, moved) = app.tv_allowed_by(&by_tailscale).await;
    let (_, bo_id) = app.user(&admin, "bo", json!({})).await;
    let moved = app.app_switch(&moved, bo_id, None).await;
    assert_eq!(moved.status, StatusCode::OK, "{}", moved.text());
    let as_bo = moved.body["access_token"].as_str().unwrap();
    assert_eq!(app.get("/api/auth/me", as_bo).await.body["username"], "bo");
    let made = app.patch(&format!("/api/users/{sam_id}"), &admin, json!({"is_admin": true})).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.text());
    for token in [mine.as_str(), as_bo, by_tailscale.as_str()] {
        assert_eq!(app.get("/api/auth/me", token).await.status, StatusCode::UNAUTHORIZED);
    }
    assert_eq!(app.get("/api/auth/me", &by_password).await.body["is_admin"], true);
}

#[tokio::test]
async fn a_token_for_other_apps_ends_with_the_session_that_made_it_when_its_account_is_made_an_administrator() {
    // Whoever reached Sam's linked device, or answers for a provider over
    // plain HTTP, has his session and makes a token for other apps in it.
    // It would act for an administrator once Sam is made one.
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let (by_password, sam_id) = app.user(&admin, "sam", json!({})).await;
    let (_, kim_id) = app.user(&admin, "kim", json!({})).await;
    let begun = async |set: &'static str| {
        let session = app.login("sam", "test-pass-1").await;
        sqlx::query(set).bind(pley::auth::hash_token(&session)).execute(&app.state.db.write).await.unwrap();
        session
    };
    let by_tailscale = begun("UPDATE sessions SET by_tailscale = 1 WHERE token_hash = ?").await;
    let by_provider = begun("UPDATE sessions SET by_plain_provider = 1 WHERE token_hash = ?").await;
    app.state.auth.forget_user(sam_id);
    let works = async |token: &str| {
        app.jf_raw(Method::GET, "/UserViews", &[("x-emby-token", token)], None).await.status == StatusCode::OK
    };
    let own = app.compatibility_token(&by_password, "play").await;
    let theirs =
        [app.compatibility_token(&by_tailscale, "play").await, app.compatibility_token(&by_provider, "play").await];
    // One made on Kim's profile, in a session switched to it from Sam's.
    let switched = app.post("/api/auth/switch", &by_provider, json!({"user_id": kim_id})).await;
    assert_eq!(switched.status, StatusCode::OK, "{}", switched.text());
    let on_kims = app.compatibility_token(switched.body["token"].as_str().unwrap(), "play").await;
    for token in [&own, &theirs[0], &theirs[1], &on_kims] {
        assert!(works(token).await);
    }

    for id in [sam_id, kim_id] {
        let made = app.patch(&format!("/api/users/{id}"), &admin, json!({"is_admin": true})).await;
        assert_eq!(made.status, StatusCode::OK, "{}", made.text());
    }
    for token in [&theirs[0], &theirs[1], &on_kims] {
        assert!(!works(token).await);
    }
    // The one a session Sam's password began made is his.
    assert!(works(&own).await);
}
