//! Signing in with an OpenID Connect provider (src/sign_in/provider.rs,
//! src/api/provider.rs), against a provider on this computer
//! (tests/common/oidc.rs): setting it up, linking an account by the
//! provider's subject only, signing in, the second step after it,
//! invitations, and everything the provider's answer and its ID token are
//! held to. The ID token's own rules are in src/sign_in/jws.rs's tests.

use crate::common;

use std::collections::HashMap;
use std::sync::Arc;

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use common::oidc::{self, Change, Key, Provider};
use common::passkey::Passkey;
use common::{Reply, TestApp};

const ORIGIN: &str = "https://pley.example.com";

/// A server at `ORIGIN` with the test provider set up and turned on: the
/// admin's token.
async fn with_provider(app: &TestApp, provider: &Provider) -> String {
    let admin = app.setup_admin().await;
    let saved = app.put("/api/settings", &admin, json!({"public_addresses": [ORIGIN]})).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());
    let saved = set_up(app, &admin, provider, json!({"client_secret": oidc::CLIENT_SECRET})).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());
    turn(app, &admin, true).await;
    admin
}

/// Turns signing in with the provider on or off.
async fn turn(app: &TestApp, admin: &str, on: bool) {
    let saved = app.put("/api/settings", admin, json!({"provider_sign_in": on})).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());
}

/// The ways to sign in Pley's page at `ORIGIN` is offered.
async fn offered(app: &TestApp) -> Value {
    page(app, Method::POST, "/api/auth/options", None, None).await.body["methods"].clone()
}

/// What Account shows of the provider for the account of `token`.
async fn mine(app: &TestApp, token: &str) -> Value {
    let mine = app.get("/api/me/sign-in", token).await;
    assert_eq!(mine.status, StatusCode::OK, "{}", mine.text());
    let methods = mine.body["methods"].as_array().unwrap();
    methods.iter().find(|method| method["kind"] == "provider").cloned().unwrap_or(Value::Null)
}

/// The provider as Settings → Sign-in shows it.
fn provider_of(status: &Value) -> Value {
    let methods = status["methods"].as_array().unwrap();
    methods.iter().find(|method| method["kind"] == "provider").cloned().unwrap()
}

async fn set_up(app: &TestApp, admin: &str, provider: &Provider, more: Value) -> Reply {
    let mut body = json!({"name": "Home ID", "issuer": provider.issuer, "client_id": oidc::CLIENT_ID});
    body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    app.put("/api/sign-in-provider", admin, body).await
}

/// A call from Pley's page at `ORIGIN`.
async fn page(app: &TestApp, method: Method, uri: &str, token: Option<&str>, body: Option<Value>) -> Reply {
    app.call(method, uri, token, body, &[("origin", ORIGIN), ("host", "evil.example")]).await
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

async fn try_start(app: &TestApp, body: Value) -> Reply {
    page(app, Method::POST, "/api/auth/provider/start", None, Some(body)).await
}

fn started(reply: &Reply) -> Started {
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    let cookie = cookies(reply).get("__Host-pley_provider").cloned().expect("the binding cookie");
    let set = reply.headers.get("set-cookie").unwrap().to_str().unwrap();
    assert!(set.contains("Secure") && set.contains("HttpOnly") && set.contains("SameSite=Lax"), "{set}");
    Started { url: reply.body["url"].as_str().unwrap().to_owned(), cookie: format!("__Host-pley_provider={cookie}") }
}

async fn start(app: &TestApp, return_to: &str) -> Started {
    started(&try_start(app, json!({"purpose": "sign_in", "return_to": return_to})).await)
}

/// The provider's answer `query` arriving in a browser with `cookie`.
async fn callback(app: &TestApp, query: &str, cookie: Option<&str>) -> Reply {
    let uri = format!("/api/auth/provider/callback?{query}");
    let headers: Vec<(&str, &str)> = cookie.map(|c| vec![("cookie", c)]).unwrap_or_default();
    app.call(Method::GET, &uri, None, None, &headers).await
}

fn location(reply: &Reply) -> &str {
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.text());
    reply.headers.get("location").unwrap().to_str().unwrap()
}

/// `subject` signs in at the provider: the callback's reply.
async fn sign_in(app: &TestApp, provider: &Provider, subject: &str) -> Reply {
    let started = start(app, "/library/2").await;
    // Signing in goes on as whoever the browser is at the provider.
    assert!(!started.url.contains("prompt="), "{}", started.url);
    callback(app, &provider.sign_in(&started.url, subject), Some(&started.cookie)).await
}

/// A sign-in that works, which clears the failures counted for this
/// address (5 refused answers a window lock it out).
async fn works(app: &TestApp, provider: &Provider) {
    assert_eq!(location(&sign_in(app, provider, "bob-sub").await), "/library/2");
}

/// The session a callback signed in with.
fn session(reply: &Reply) -> String {
    cookies(reply).get("pley_token").cloned().expect("a session")
}

/// The second step after the provider, in a browser with `cookie`.
async fn go_on(app: &TestApp, cookie: &str, body: Value) -> Reply {
    app.call(Method::POST, "/api/auth/continue", None, Some(body), &[("cookie", cookie), ("origin", ORIGIN)]).await
}

async fn confirm(app: &TestApp, token: &str, password: &str) {
    let confirmed = page(app, Method::POST, "/api/me/confirm", Some(token), Some(json!({"password": password}))).await;
    assert_eq!(confirmed.status, StatusCode::OK, "{}", confirmed.text());
}

/// Links the account of `token` to `subject` at the provider: where the
/// provider's answer leads.
async fn link(app: &TestApp, provider: &Provider, token: &str, subject: &str) -> String {
    let linking = page(app, Method::POST, "/api/me/provider/link", Some(token), None).await;
    let linking = started(&linking);
    // Linking, the provider asks which of its accounts.
    assert!(linking.url.contains("prompt=select_account"), "{}", linking.url);
    let answer = callback(app, &provider.sign_in(&linking.url, subject), Some(&linking.cookie)).await;
    location(&answer).to_owned()
}

#[tokio::test]
async fn an_account_linked_to_the_provider_signs_in_with_it() {
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_provider(&app, &provider).await;
    // Saved, before anyone signs in, the desktop app knows its sign-in page.
    let server = app.call(Method::GET, "/api/server", None, None, &[]).await;
    assert_eq!(server.body["sign_in_provider_origin"].as_str(), Some(provider.issuer.trim_end_matches('/')));
    let (bob, _) = app.user(&admin, "bob", json!({})).await;

    // The button's name, for Pley's page at a public address.
    assert_eq!(offered(&app).await, json!([{"kind": "password"}, {"kind": "provider", "name": "Home ID"}]));
    let server = app.call(Method::GET, "/api/server", None, None, &[]).await;
    assert!(server.body.get("sign_in_provider").is_none(), "{}", server.text());

    // Linking takes a confirmed session.
    let refused = page(&app, Method::POST, "/api/me/provider/link", Some(&bob), None).await;
    assert_eq!((refused.status, refused.body["code"].as_str()), (StatusCode::FORBIDDEN, Some("confirm")));
    confirm(&app, &bob, "test-pass-1").await;
    assert_eq!(mine(&app, &bob).await, json!({"kind": "provider", "name": "Home ID", "link": null}));
    assert_eq!(link(&app, &provider, &bob, "bob-sub").await, "/account/security?provider=linked");
    assert_eq!(mine(&app, &bob).await["link"]["shown_as"], "bob-sub@id");
    // An administrator sees that Bob is linked, never to whom.
    let users = app.get("/api/users", &admin).await;
    let listed = users.body.as_array().unwrap().iter().find(|user| user["username"] == "bob").unwrap();
    assert_eq!(listed["links"], json!([{"kind": "provider", "name": "Home ID"}]));
    assert!(!users.mentions("bob-sub"));

    // The return address is the listed one, whatever Host says.
    let started = start(&app, "/library/2").await;
    let url = url::Url::parse(&started.url).unwrap();
    let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
    assert_eq!(query["redirect_uri"], format!("{ORIGIN}/api/auth/provider/callback"));
    assert!(url.as_str().starts_with(&format!("{}/authorize?", provider.issuer)));
    // Where its sign-in page is, for the desktop app's window.
    let server = app.call(Method::GET, "/api/server", None, None, &[]).await;
    assert_eq!(server.body["sign_in_provider_origin"].as_str(), Some(provider.issuer.trim_end_matches('/')));

    let answer = callback(&app, &provider.sign_in(&started.url, "bob-sub"), Some(&started.cookie)).await;
    assert_eq!(location(&answer), "/library/2");
    assert!(cookies(&answer).get("__Host-pley_provider").is_some_and(String::is_empty), "the binding is cleared");
    let me = app.get("/api/auth/me", &session(&answer)).await;
    assert_eq!(me.body["username"], "bob");
    assert!(mine(&app, &bob).await["link"]["last_used_at"].is_i64());

    // Someone at the provider no account is linked to.
    let stranger = sign_in(&app, &provider, "stranger").await;
    assert_eq!(location(&stranger), "/login?provider_error=not_linked&next=%2Flibrary%2F2");
    assert!(!cookies(&stranger).contains_key("pley_token"));
}

#[tokio::test]
async fn the_providers_answer_is_held_to_its_sign_in() {
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_provider(&app, &provider).await;
    let (bob, _) = app.user(&admin, "bob", json!({})).await;
    confirm(&app, &bob, "test-pass-1").await;
    link(&app, &provider, &bob, "bob-sub").await;
    let error =
        |reply: &Reply| location(reply).split("provider_error=").nth(1).unwrap().split('&').next().unwrap().to_owned();

    // A state that was never given, and one used already.
    let unknown = callback(&app, "state=made-up&code=x", None).await;
    assert_eq!(error(&unknown), "expired");
    let started = start(&app, "/").await;
    let answer = provider.sign_in(&started.url, "bob-sub");
    assert_eq!(location(&callback(&app, &answer, Some(&started.cookie)).await), "/");
    assert_eq!(error(&callback(&app, &answer, Some(&started.cookie)).await), "expired");
    works(&app, &provider).await;

    // Another browser's answer (login CSRF): no cookie, or another one, and
    // the state is spent either way.
    let started = start(&app, "/").await;
    let answer = provider.sign_in(&started.url, "bob-sub");
    assert_eq!(error(&callback(&app, &answer, None).await), "refused");
    assert_eq!(error(&callback(&app, &answer, Some(&started.cookie)).await), "expired");
    works(&app, &provider).await;
    let started = start(&app, "/").await;
    let other = start(&app, "/").await;
    let answer = provider.sign_in(&started.url, "bob-sub");
    assert_eq!(error(&callback(&app, &answer, Some(&other.cookie)).await), "refused");
    works(&app, &provider).await;
    // The plain cookie name isn't the `__Host-` one an https address sets.
    let started = start(&app, "/").await;
    let plain = started.cookie.replace("__Host-", "");
    assert_eq!(error(&callback(&app, &provider.sign_in(&started.url, "bob-sub"), Some(&plain)).await), "refused");
    works(&app, &provider).await;

    // RFC 9207: an answer from another issuer, or without one when the
    // provider says it names itself.
    for change in [("iss", "http://127.0.0.1:1"), ("iss", "")] {
        let started = start(&app, "/").await;
        let answer = provider.sign_in(&started.url, "bob-sub");
        let mut pairs: Vec<(String, String)> = url::form_urlencoded::parse(answer.as_bytes()).into_owned().collect();
        pairs.retain(|(name, _)| name != change.0);
        if !change.1.is_empty() {
            pairs.push((change.0.into(), change.1.into()));
        }
        let query = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(pairs).finish();
        let requests = provider.token_requests();
        assert_eq!(error(&callback(&app, &query, Some(&started.cookie)).await), "refused", "{change:?}");
        // Refused before the code goes to the token endpoint.
        assert_eq!(provider.token_requests(), requests);
        works(&app, &provider).await;
    }

    // The person said no.
    let started = start(&app, "/").await;
    let state =
        url::Url::parse(&started.url).unwrap().query_pairs().find(|(k, _)| k == "state").unwrap().1.into_owned();
    let denied = callback(&app, &format!("state={state}&error=access_denied"), Some(&started.cookie)).await;
    assert_eq!(error(&denied), "denied");
}

#[tokio::test]
async fn id_tokens_are_checked() {
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_provider(&app, &provider).await;
    let (bob, _) = app.user(&admin, "bob", json!({})).await;
    confirm(&app, &bob, "test-pass-1").await;
    link(&app, &provider, &bob, "bob-sub").await;

    let claims: Vec<(&str, Change)> = vec![
        ("another nonce", Box::new(|c| c["nonce"] = json!("replayed"))),
        ("another audience", Box::new(|c| c["aud"] = json!("someone-else"))),
        ("another issuer", Box::new(|c| c["iss"] = json!("https://evil.example"))),
        ("expired", Box::new(|c| c["exp"] = json!(pley::util::now() - 120))),
        ("issued later", Box::new(|c| c["iat"] = json!(pley::util::now() + 600))),
        ("several audiences", Box::new(|c| c["aud"] = json!([oidc::CLIENT_ID, "other"]))),
    ];
    for (why, change) in claims {
        provider.behave(|b| b.claims = Some(change));
        let answer = sign_in(&app, &provider, "bob-sub").await;
        assert!(location(&answer).contains("provider_error=refused"), "{why}");
        assert!(!cookies(&answer).contains_key("pley_token"), "{why}");
        provider.behave(|b| b.claims = None);
        works(&app, &provider).await;
    }
    for header in [
        json!({"alg": "none", "kid": "k1"}),
        json!({"alg": "HS256", "kid": "k1"}),
        json!({"alg": "RS256", "kid": "k1"}),
        json!({"alg": "ES256", "kid": "k1", "jwk": {"kty": "EC"}}),
        json!({"alg": "ES256", "kid": "k1", "jku": "https://evil.example/keys"}),
        json!({"alg": "ES256", "kid": "k1", "crit": ["exp"]}),
    ] {
        provider.behave(|b| b.header = Some(header.clone()));
        let answer = sign_in(&app, &provider, "bob-sub").await;
        assert!(location(&answer).contains("provider_error=refused"), "{header}");
        provider.behave(|b| b.header = None);
        works(&app, &provider).await;
    }
    // Signed by a key the provider doesn't list, under a listed key's id.
    provider.behave(|b| {
        b.header = None;
        b.signing = Arc::new(Key::new("k1"));
    });
    assert!(location(&sign_in(&app, &provider, "bob-sub").await).contains("provider_error=refused"));
}

#[tokio::test]
async fn keys_are_fetched_again_for_an_unknown_key_at_most_once_a_minute() {
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_provider(&app, &provider).await;
    let (bob, _) = app.user(&admin, "bob", json!({})).await;
    confirm(&app, &bob, "test-pass-1").await;
    link(&app, &provider, &bob, "bob-sub").await;
    assert_eq!(provider.jwks_fetches(), 1);
    assert_eq!(location(&sign_in(&app, &provider, "bob-sub").await), "/library/2");
    assert_eq!(provider.jwks_fetches(), 1, "kept");

    // The provider rotates to a new key a while later: fetched again, once.
    app.state.providers.age_kept(std::time::Duration::from_secs(61));
    let k2 = Arc::new(Key::new("k2"));
    provider.behave(|b| {
        b.listed.push(k2.clone());
        b.signing = k2;
    });
    assert_eq!(location(&sign_in(&app, &provider, "bob-sub").await), "/library/2");
    assert_eq!(provider.jwks_fetches(), 2);
    // A key id it still doesn't list, within the minute: not fetched again.
    provider.behave(|b| b.signing = Arc::new(Key::new("k3")));
    assert!(location(&sign_in(&app, &provider, "bob-sub").await).contains("provider_error=refused"));
    assert_eq!(provider.jwks_fetches(), 2);
}

#[tokio::test]
async fn the_providers_documents_are_bounded_and_checked() {
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_provider(&app, &provider).await;
    let (bob, _) = app.user(&admin, "bob", json!({})).await;

    // A JWK set over 256 KiB.
    provider.behave(|b| b.jwks_override = Some(format!(r#"{{"keys": [], "padding": "{}"}}"#, "a".repeat(300 * 1024))));
    confirm(&app, &bob, "test-pass-1").await;
    assert_eq!(link(&app, &provider, &bob, "bob-sub").await, "/account/security?provider_error=unavailable");
    provider.behave(|b| b.jwks_override = None);

    // Discovery must name the issuer exactly, and its endpoints must be
    // where Pley may fetch from.
    let changes: Vec<Change> = vec![
        Box::new(|d| d["issuer"] = json!(format!("{}/", d["issuer"].as_str().unwrap()))),
        Box::new(|d| d["token_endpoint"] = json!("http://192.168.1.1/token")),
        Box::new(|d| d["jwks_uri"] = json!("http://169.254.169.254/latest")),
        Box::new(|d| d["code_challenge_methods_supported"] = json!(["plain"])),
    ];
    for change in changes {
        provider.behave(|b| b.discovery = Some(change));
        let saved = set_up(&app, &admin, &provider, json!({})).await;
        assert_eq!(saved.status, StatusCode::BAD_REQUEST, "{}", saved.text());
    }
    provider.behave(|b| b.discovery = None);

    // An issuer on the internet over plain HTTP, or that isn't an address.
    for issuer in ["http://id.example.com", "https://id.example.com/?x=1", "javascript:alert(1)"] {
        let body = json!({"name": "Home ID", "issuer": issuer, "client_id": "pley"});
        assert_eq!(app.put("/api/sign-in-provider", &admin, body).await.status, StatusCode::BAD_REQUEST, "{issuer}");
    }
}

#[tokio::test]
async fn signing_in_starts_only_at_a_public_address() {
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    with_provider(&app, &provider).await;
    let body = json!({"purpose": "sign_in"});
    for origin in ["https://evil.example", "http://pley.example.com"] {
        let elsewhere =
            app.call(Method::POST, "/api/auth/provider/start", None, Some(body.clone()), &[("origin", origin)]).await;
        assert_eq!(elsewhere.body["code"], "not_a_public_address", "{origin}");
        let offered = app.call(Method::POST, "/api/auth/options", None, None, &[("origin", origin)]).await;
        assert_eq!(offered.body["methods"], json!([{"kind": "password"}]), "{origin}");
    }
    // Nor without an `Origin`, whatever `Host` and the forwarded headers
    // say, nor from another site's page.
    for headers in [
        vec![],
        vec![("host", "pley.example.com"), ("x-forwarded-host", "pley.example.com"), ("x-forwarded-proto", "https")],
        vec![("origin", ORIGIN), ("sec-fetch-site", "cross-site")],
        vec![("origin", ORIGIN), ("sec-fetch-site", "same-site")],
    ] {
        let refused = app.call(Method::POST, "/api/auth/provider/start", None, Some(body.clone()), &headers).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{headers:?}");
        assert_eq!(refused.body["code"], "not_a_public_address", "{headers:?}");
        let offered = app.call(Method::POST, "/api/auth/options", None, None, &headers).await;
        assert_eq!(offered.body["methods"], json!([{"kind": "password"}]), "{headers:?}");
    }

    // Sign-ins waiting from one address are capped.
    let mut last = StatusCode::OK;
    for _ in 0..25 {
        last = try_start(&app, body.clone()).await.status;
    }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn a_return_path_elsewhere_goes_home() {
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_provider(&app, &provider).await;
    let (bob, _) = app.user(&admin, "bob", json!({})).await;
    confirm(&app, &bob, "test-pass-1").await;
    link(&app, &provider, &bob, "bob-sub").await;
    for evil in ["//evil.example/", "https://evil.example/", "/\\evil.example", "/%2F%2Fevil.example"] {
        let begun = started(&try_start(&app, json!({"purpose": "sign_in", "return_to": evil})).await);
        let answer = callback(&app, &provider.sign_in(&begun.url, "bob-sub"), Some(&begun.cookie)).await;
        assert_eq!(location(&answer), "/", "{evil}");
    }
}

#[tokio::test]
async fn an_account_with_two_step_sign_in_finishes_with_its_second_step() {
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_provider(&app, &provider).await;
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

    let answer = sign_in(&app, &provider, "bob-sub").await;
    assert_eq!(location(&answer), "/login?continue=provider&next=%2Flibrary%2F2");
    let set = cookies(&answer);
    assert!(!set.contains_key("pley_token"), "no session before the second step");
    let ticket = set.get("__Host-pley_pending").expect("a ticket").clone();
    // Without the ticket, or under the plain name an https address doesn't set.
    let none = go_on(&app, "", json!({})).await;
    assert_eq!(none.body["code"], "expired");
    let plain = go_on(&app, &format!("pley_pending={ticket}"), json!({})).await;
    assert_eq!(plain.body["code"], "expired");

    let cookie = format!("__Host-pley_pending={ticket}");
    let asked = go_on(&app, &cookie, json!({})).await;
    let wrong = go_on(&app, &cookie, json!({"code": "000000"})).await;
    assert_eq!((asked.status, asked.body["code"].as_str()), (StatusCode::UNAUTHORIZED, Some("two_step")));
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    // The second step is given at a public address too, by Pley's page.
    for headers in [
        vec![("cookie", cookie.as_str())],
        vec![("cookie", cookie.as_str()), ("origin", "https://evil.example")],
        vec![("cookie", cookie.as_str()), ("origin", ORIGIN), ("sec-fetch-site", "cross-site")],
    ] {
        let body = Some(json!({"code": recovery[1]}));
        let refused = app.call(Method::POST, "/api/auth/continue", None, body, &headers).await;
        assert_eq!(refused.body["code"], "not_a_public_address", "{headers:?}");
    }
    let headers = [("cookie", cookie.as_str()), ("origin", ORIGIN)];
    let done = app.call(Method::POST, "/api/auth/continue", None, Some(json!({"code": recovery[1]})), &headers).await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.text());
    assert_eq!(done.body["user"]["username"], "bob");
    assert!(cookies(&done).contains_key("pley_token"));
    // Once.
    let again = app.call(Method::POST, "/api/auth/continue", None, Some(json!({"code": recovery[2]})), &headers).await;
    assert_eq!(again.body["code"], "expired");
}

#[tokio::test]
async fn the_provider_alone_doesnt_satisfy_required_two_step_sign_in() {
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_provider(&app, &provider).await;
    let (bob, _) = app.user(&admin, "bob", json!({})).await;
    confirm(&app, &bob, "test-pass-1").await;
    link(&app, &provider, &bob, "bob-sub").await;
    app.turn_on_two_step(&admin, "secret-one").await;
    let on = app.put("/api/settings", &admin, json!({"require_two_step": true})).await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.text());

    let answer = sign_in(&app, &provider, "bob-sub").await;
    assert!(location(&answer).starts_with("/login?continue=provider"));
    let ticket = cookies(&answer)["__Host-pley_pending"].clone();
    let cookie = format!("__Host-pley_pending={ticket}");
    let asked = app
        .call(Method::POST, "/api/auth/continue", None, Some(json!({})), &[("cookie", &cookie), ("origin", ORIGIN)])
        .await;
    assert_eq!(asked.body["code"], "two_step_setup", "{}", asked.text());
}

#[tokio::test]
async fn the_provider_never_sets_up_an_authenticator_app_for_an_account_with_a_passkey() {
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_provider(&app, &provider).await;
    let on = app.put("/api/settings", &admin, json!({"passkey_sign_in": true})).await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.text());
    let (bob, _) = app.user(&admin, "bob", json!({})).await;
    confirm(&app, &bob, "test-pass-1").await;
    link(&app, &provider, &bob, "bob-sub").await;
    let mut passkey = Passkey::new();
    let options = page(&app, Method::POST, "/api/me/passkeys/options", Some(&bob), None).await;
    let answer = passkey.register(&options.body, ORIGIN);
    let added = page(&app, Method::POST, "/api/me/passkeys", Some(&bob), Some(answer)).await;
    assert_eq!(added.status, StatusCode::CREATED, "{}", added.text());
    app.turn_on_two_step(&admin, "secret-one").await;
    let on = app.put("/api/settings", &admin, json!({"require_two_step": true})).await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.text());

    // The provider is one factor: Bob is sent on to a second step, which
    // is his passkey, so he is told to sign in with it. Whoever has his
    // account at the provider alone gets no authenticator app of their own.
    let answer = sign_in(&app, &provider, "bob-sub").await;
    assert!(location(&answer).starts_with("/login?continue=provider"));
    assert!(!cookies(&answer).contains_key("pley_token"));
    let cookie = format!("__Host-pley_pending={}", cookies(&answer)["__Host-pley_pending"]);
    for body in [json!({}), json!({"setup_id": "made-up", "code": "000000"})] {
        let refused = go_on(&app, &cookie, body).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text());
        assert_eq!(refused.body["code"], "use_passkey");
        assert!(!cookies(&refused).contains_key("pley_token"));
    }

    // Nor does the provider confirm who he is: his passkey does.
    assert_eq!(app.get("/api/me/sign-in", &bob).await.body["confirm_with"], json!(["passkey"]));
    sqlx::query("UPDATE sessions SET confirmed_at = NULL").execute(&app.state.db.write).await.unwrap();
    let confirming = page(&app, Method::POST, "/api/me/provider/confirm", Some(&bob), None).await;
    assert_eq!(confirming.status, StatusCode::FORBIDDEN, "{}", confirming.text());
    assert_eq!(confirming.body["code"], "use_passkey");
}

#[tokio::test]
async fn an_invitation_makes_an_account_linked_to_the_provider() {
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_provider(&app, &provider).await;
    let invite = app.post("/api/invites", &admin, json!({})).await;
    assert_eq!(invite.status, StatusCode::CREATED, "{}", invite.text());
    let code = invite.body["code"].as_str().unwrap().to_owned();

    // A username that's taken is said before going to the provider.
    let taken = try_start(&app, json!({"purpose": "invite", "invite": code, "username": "admin"})).await;
    assert_eq!(taken.status, StatusCode::CONFLICT);
    let bad = try_start(&app, json!({"purpose": "invite", "invite": "nope", "username": "carol"})).await;
    assert_eq!(bad.status, StatusCode::NOT_FOUND);
    // What is kept until the provider answers is bounded: a display name
    // is no longer than a username.
    for (name, status) in [("c".repeat(65), StatusCode::BAD_REQUEST), ("é".repeat(64), StatusCode::OK)] {
        let body = json!({"purpose": "invite", "invite": code, "username": "carol", "display_name": name});
        assert_eq!(try_start(&app, body).await.status, status);
    }
    let huge = json!({"purpose": "invite", "invite": code, "username": "carol", "display_name": "c".repeat(1 << 20)});
    assert_eq!(try_start(&app, huge).await.status, StatusCode::BAD_REQUEST);

    let begun = started(
        &try_start(&app, json!({"purpose": "invite", "invite": code, "username": "carol", "display_name": "Carol"}))
            .await,
    );
    let answer = callback(&app, &provider.sign_in(&begun.url, "carol-sub"), Some(&begun.cookie)).await;
    assert_eq!(location(&answer), "/");
    let carol = session(&answer);
    assert_eq!(app.get("/api/auth/me", &carol).await.body["username"], "carol");
    // No password to sign in with.
    assert_eq!(app.try_login("carol", "").await.status, StatusCode::UNAUTHORIZED);
    // Its only way in can't be removed.
    let confirmed = page(&app, Method::POST, "/api/me/confirm", Some(&carol), Some(json!({"password": "x"}))).await;
    assert_eq!(confirmed.status, StatusCode::FORBIDDEN, "no password to confirm with");
    assert_eq!(app.get("/api/auth/me", &carol).await.body["links"], json!([{"kind": "provider", "name": "Home ID"}]));
    // The provider confirms who she is.
    assert_eq!(app.get("/api/me/sign-in", &carol).await.body["confirm_with"], json!(["provider"]));

    // The same person at the provider can't take a second invitation.
    let invite = app.post("/api/invites", &admin, json!({})).await;
    let code = invite.body["code"].as_str().unwrap().to_owned();
    let begun = started(&try_start(&app, json!({"purpose": "invite", "invite": code, "username": "carol2"})).await);
    let answer = callback(&app, &provider.sign_in(&begun.url, "carol-sub"), Some(&begun.cookie)).await;
    assert_eq!(location(&answer), format!("/invite/{code}?provider_error=linked_elsewhere"));
    let made = app.get("/api/users", &admin).await;
    assert!(!made.mentions("carol2"));

    // She confirms who she is at the provider, as the person linked.
    let confirming = started(&page(&app, Method::POST, "/api/me/provider/confirm", Some(&carol), None).await);
    let wrong = callback(&app, &provider.sign_in(&confirming.url, "someone-else"), Some(&confirming.cookie)).await;
    assert_eq!(location(&wrong), "/account/security?provider_error=not_linked");
    let unlinked = page(&app, Method::DELETE, "/api/me/provider", Some(&carol), None).await;
    assert_eq!(unlinked.body["code"], "confirm");
    let confirming = started(&page(&app, Method::POST, "/api/me/provider/confirm", Some(&carol), None).await);
    let right = callback(&app, &provider.sign_in(&confirming.url, "carol-sub"), Some(&confirming.cookie)).await;
    assert_eq!(location(&right), "/account/security?provider=confirmed");
    // Confirmed, the provider is still her only way in; with a passkey, it isn't.
    let unlinked = page(&app, Method::DELETE, "/api/me/provider", Some(&carol), None).await;
    assert_eq!(unlinked.status, StatusCode::CONFLICT, "{}", unlinked.text());
    let on = app.put("/api/settings", &admin, json!({"passkey_sign_in": true})).await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.text());
    // The test provider is plain HTTP, whose word adds no passkey
    // (a_plain_http_providers_word_adds_no_passkey), and she has no other
    // way to confirm. From here on the session stands for one a provider
    // over HTTPS confirmed.
    let options = page(&app, Method::POST, "/api/me/passkeys/options", Some(&carol), None).await;
    assert_eq!(options.body["code"], "confirm_another_way", "{}", options.text());
    sqlx::query("UPDATE sessions SET confirmed_by_plain_provider = 0").execute(&app.state.db.write).await.unwrap();
    let options = page(&app, Method::POST, "/api/me/passkeys/options", Some(&carol), None).await;
    assert_eq!(options.status, StatusCode::OK, "{}", options.text());
    let mut passkey = Passkey::new();
    let answer = passkey.register(&options.body, ORIGIN);
    let added = page(&app, Method::POST, "/api/me/passkeys", Some(&carol), Some(answer)).await;
    assert_eq!(added.status, StatusCode::CREATED, "{}", added.text());
    let unlinked = page(&app, Method::DELETE, "/api/me/provider", Some(&carol), None).await;
    assert_eq!(unlinked.status, StatusCode::NO_CONTENT, "{}", unlinked.text());
}

#[tokio::test]
async fn links_are_one_to_one_and_unlinking_signs_out_elsewhere() {
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_provider(&app, &provider).await;
    let (bob, _) = app.user(&admin, "bob", json!({})).await;
    let (ann, _) = app.user(&admin, "ann", json!({})).await;
    confirm(&app, &bob, "test-pass-1").await;
    confirm(&app, &ann, "test-pass-1").await;
    assert_eq!(link(&app, &provider, &bob, "bob-sub").await, "/account/security?provider=linked");
    // Someone linked to another account, and an account linked to someone.
    assert_eq!(link(&app, &provider, &ann, "bob-sub").await, "/account/security?provider_error=linked_elsewhere");
    assert_eq!(link(&app, &provider, &bob, "other-sub").await, "/account/security?provider_error=already_linked");

    // Unlinking takes a confirmed session, and signs out everywhere else.
    let elsewhere = app.login("bob", "test-pass-1").await;
    let fresh = app.login("bob", "test-pass-1").await;
    let refused = page(&app, Method::DELETE, "/api/me/provider", Some(&fresh), None).await;
    assert_eq!(refused.body["code"], "confirm");
    confirm(&app, &fresh, "test-pass-1").await;
    let unlinked = page(&app, Method::DELETE, "/api/me/provider", Some(&fresh), None).await;
    assert_eq!(unlinked.status, StatusCode::NO_CONTENT, "{}", unlinked.text());
    assert_eq!(app.get("/api/auth/me", &elsewhere).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(app.get("/api/auth/me", &fresh).await.status, StatusCode::OK);
    assert!(mine(&app, &fresh).await["link"].is_null());
    assert!(location(&sign_in(&app, &provider, "bob-sub").await).contains("provider_error=not_linked"));
}

#[tokio::test]
async fn disabled_accounts_dont_sign_in_with_the_provider() {
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_provider(&app, &provider).await;
    let (bob, bob_id) = app.user(&admin, "bob", json!({})).await;
    confirm(&app, &bob, "test-pass-1").await;
    link(&app, &provider, &bob, "bob-sub").await;
    app.patch(&format!("/api/users/{bob_id}"), &admin, json!({"disabled": true})).await;
    assert!(location(&sign_in(&app, &provider, "bob-sub").await).contains("provider_error=disabled"));
}

#[tokio::test]
async fn only_administrators_set_the_provider_up_and_its_secret_never_comes_back() {
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_provider(&app, &provider).await;
    let (bob, _) = app.user(&admin, "bob", json!({})).await;
    assert_eq!(app.get("/api/sign-in", &bob).await.status, StatusCode::FORBIDDEN);
    assert_eq!(set_up(&app, &bob, &provider, json!({})).await.status, StatusCode::FORBIDDEN);
    assert_eq!(app.delete("/api/sign-in-provider", &bob).await.status, StatusCode::FORBIDDEN);
    let (access, _) = app.app_token(1, "library play").await;
    assert_eq!(app.app_call(Method::GET, "/api/sign-in", &access, None).await.status, StatusCode::FORBIDDEN);

    let status = app.get("/api/sign-in", &admin).await;
    assert_eq!(status.body["public_addresses"], json!([ORIGIN]));
    let kinds: Vec<&str> =
        status.body["methods"].as_array().unwrap().iter().map(|method| method["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["password", "passkey", "provider", "tailscale"]);
    let shown = provider_of(&status.body);
    assert_eq!(shown["on"], true);
    assert_eq!(shown["provider"]["client_secret_set"], true);
    assert_eq!(shown["linked"], 0);
    assert_eq!(shown["redirect_uris"], json!([format!("{ORIGIN}/api/auth/provider/callback")]));
    assert!(!status.mentions(oidc::CLIENT_SECRET));
    // Saved without one, the secret kept stays (the token endpoint checks it).
    let renamed = set_up(&app, &admin, &provider, json!({"name": "Family ID"})).await;
    assert_eq!(renamed.status, StatusCode::OK, "{}", renamed.text());
    assert!(!renamed.mentions(oidc::CLIENT_SECRET));
    let stored: String =
        sqlx::query_scalar("SELECT client_secret FROM sign_in_provider").fetch_one(&app.state.db.read).await.unwrap();
    assert!(!stored.contains(oidc::CLIENT_SECRET));
    confirm(&app, &bob, "test-pass-1").await;
    assert_eq!(link(&app, &provider, &bob, "bob-sub").await, "/account/security?provider=linked");

    // Its issuer stays while accounts are linked there; and the secret kept
    // never goes to another issuer: a new one takes it again.
    let elsewhere = Provider::start().await;
    let unsaid = set_up(&app, &admin, &elsewhere, json!({})).await;
    assert_eq!(unsaid.status, StatusCode::BAD_REQUEST, "{}", unsaid.text());
    assert_eq!(elsewhere.token_requests(), 0);
    let moved = set_up(&app, &admin, &elsewhere, json!({"client_secret": "another"})).await;
    assert_eq!(moved.status, StatusCode::CONFLICT, "{}", moved.text());

    // Turned off: no button, no sign-in, nothing of it in Account; the
    // links stay. A provider that stopped answering can still be turned off.
    provider.behave(|b| b.discovery = Some(Box::new(|d| d["issuer"] = json!("https://someone.else"))));
    let broken = set_up(&app, &admin, &provider, json!({"name": "Renamed"})).await;
    assert_eq!(broken.status, StatusCode::BAD_REQUEST, "{}", broken.text());
    turn(&app, &admin, false).await;
    provider.behave(|b| b.discovery = None);
    assert_eq!(offered(&app).await, json!([{"kind": "password"}]));
    assert_eq!(try_start(&app, json!({"purpose": "sign_in"})).await.status, StatusCode::NOT_FOUND);
    assert_eq!(mine(&app, &bob).await, Value::Null);
    assert_eq!(provider_of(&app.get("/api/sign-in", &admin).await.body)["linked"], 1);
    turn(&app, &admin, true).await;
    assert_eq!(location(&sign_in(&app, &provider, "bob-sub").await), "/library/2");

    // Removed: links go, and linked accounts are signed out.
    let removed = app.delete("/api/sign-in-provider", &admin).await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT, "{}", removed.text());
    assert_eq!(app.get("/api/auth/me", &bob).await.status, StatusCode::UNAUTHORIZED);
    let status = app.get("/api/sign-in", &admin).await;
    let gone = provider_of(&status.body);
    assert!(gone["provider"].is_null());
    assert_eq!((gone["on"].as_bool(), gone["linked"].as_i64()), (Some(false), Some(0)), "and it is off");
}

#[tokio::test]
async fn the_provider_turns_on_only_once_set_up_at_a_public_address() {
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let turn_on = || app.put("/api/settings", &admin, json!({"provider_sign_in": true}));

    // None set up, and no public address.
    assert_eq!(app.get("/api/settings", &admin).await.body["provider_sign_in"], false, "off until turned on");
    assert_eq!(turn_on().await.status, StatusCode::BAD_REQUEST);
    let listed = app.put("/api/settings", &admin, json!({"public_addresses": [ORIGIN]})).await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.text());
    assert_eq!(turn_on().await.status, StatusCode::BAD_REQUEST, "none set up");

    // Set up, it is still off until turned on.
    let saved = set_up(&app, &admin, &provider, json!({"client_secret": oidc::CLIENT_SECRET})).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());
    assert_eq!(provider_of(&saved.body)["on"], false);
    assert_eq!(offered(&app).await, json!([{"kind": "password"}]));
    assert_eq!(try_start(&app, json!({"purpose": "sign_in"})).await.status, StatusCode::NOT_FOUND);

    // Not on with the addresses taken away, in one save or two.
    let both = app.put("/api/settings", &admin, json!({"provider_sign_in": true, "public_addresses": []})).await;
    assert_eq!(both.status, StatusCode::BAD_REQUEST, "{}", both.text());
    assert_eq!(turn_on().await.status, StatusCode::OK);
    let emptied = app.put("/api/settings", &admin, json!({"public_addresses": []})).await;
    assert_eq!(emptied.status, StatusCode::BAD_REQUEST, "{}", emptied.text());
    assert_eq!(offered(&app).await, json!([{"kind": "password"}, {"kind": "provider", "name": "Home ID"}]));
}

#[tokio::test]
async fn the_provider_isnt_removed_while_an_account_signs_in_with_it_alone() {
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_provider(&app, &provider).await;
    let invite = app.post("/api/invites", &admin, json!({})).await;
    let code = invite.body["code"].as_str().unwrap().to_owned();
    let begun = started(&try_start(&app, json!({"purpose": "invite", "invite": code, "username": "carol"})).await);
    location(&callback(&app, &provider.sign_in(&begun.url, "carol-sub"), Some(&begun.cookie)).await);
    let removed = app.delete("/api/sign-in-provider", &admin).await;
    assert_eq!(removed.status, StatusCode::CONFLICT, "{}", removed.text());
}

#[tokio::test]
async fn refused_answers_are_throttled() {
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    with_provider(&app, &provider).await;
    for _ in 0..5 {
        assert!(location(&callback(&app, "state=guess&code=x", None).await).contains("provider_error=expired"));
    }
    assert!(location(&callback(&app, "state=guess&code=x", None).await).contains("provider_error=busy"));
}

#[tokio::test]
async fn confirming_at_the_provider_still_takes_the_second_step() {
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_provider(&app, &provider).await;
    let on = app.put("/api/settings", &admin, json!({"passkey_sign_in": true})).await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.text());
    let (bob, bob_id) = app.user(&admin, "bob", json!({})).await;
    confirm(&app, &bob, "test-pass-1").await;
    assert_eq!(link(&app, &provider, &bob, "bob-sub").await, "/account/security?provider=linked");
    let other = app.login("bob", "test-pass-1").await;
    let (secret, _) = app.turn_on_two_step(&bob, "test-pass-1").await;
    let fresh = bob;
    sqlx::query("UPDATE sessions SET confirmed_at = NULL").execute(&app.state.db.write).await.unwrap();

    // A code alone confirms nothing.
    let alone = page(&app, Method::POST, "/api/me/confirm", Some(&fresh), Some(json!({"code": "123456"}))).await;
    assert_eq!(alone.status, StatusCode::FORBIDDEN, "{}", alone.text());

    // Signed in again at the provider, the session is half confirmed: it
    // can't add a passkey yet.
    let confirming = started(&page(&app, Method::POST, "/api/me/provider/confirm", Some(&fresh), None).await);
    let back = callback(&app, &provider.sign_in(&confirming.url, "bob-sub"), Some(&confirming.cookie)).await;
    assert_eq!(location(&back), "/account/security?provider=second_step");
    let early = page(&app, Method::POST, "/api/me/passkeys/options", Some(&fresh), None).await;
    assert_eq!(early.body["code"], "confirm", "{}", early.text());
    // Another session's code doesn't finish it.
    let code = pley::two_step::code_at(&secret, pley::util::now() + 30);
    let elsewhere = page(&app, Method::POST, "/api/me/confirm", Some(&other), Some(json!({"code": code}))).await;
    assert_eq!(elsewhere.status, StatusCode::FORBIDDEN, "{}", elsewhere.text());
    // The code finishes it.
    let wrong = page(&app, Method::POST, "/api/me/confirm", Some(&fresh), Some(json!({"code": "000000"}))).await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED, "{}", wrong.text());
    let done = page(&app, Method::POST, "/api/me/confirm", Some(&fresh), Some(json!({"code": code}))).await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.text());
    // The session is confirmed. The test provider is plain HTTP, whose
    // word adds no passkey: his password is asked for, with why.
    let options = page(&app, Method::POST, "/api/me/passkeys/options", Some(&fresh), None).await;
    assert_eq!(options.body["code"], "confirm", "{}", options.text());
    assert!(options.body["message"].as_str().unwrap().contains("plain HTTP"), "{}", options.text());
    let confirmed: bool = sqlx::query_scalar("SELECT confirmed_at IS NOT NULL FROM sessions WHERE token_hash = ?")
        .bind(pley::auth::hash_token(&fresh))
        .fetch_one(&app.state.db.read)
        .await
        .unwrap();
    assert!(confirmed);

    // Without a password, new recovery codes take a code too.
    sqlx::query("UPDATE users SET password_hash = '!provider' WHERE id = ?")
        .bind(bob_id)
        .execute(&app.state.db.write)
        .await
        .unwrap();
    let codes = page(&app, Method::POST, "/api/me/two-step/recovery-codes", Some(&fresh), Some(json!({}))).await;
    assert_eq!(codes.body["code"], "two_step", "{}", codes.text());
}

#[tokio::test]
async fn administrators_dont_use_a_plain_http_provider() {
    // The test provider is plain HTTP, on this computer.
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_provider(&app, &provider).await;
    confirm(&app, &admin, "secret-one").await;
    let refused = page(&app, Method::POST, "/api/me/provider/link", Some(&admin), None).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text());
    assert_eq!(refused.body["code"], "not_for_administrators");

    // Someone linked before becoming one signs in with it no more.
    let (bob, bob_id) = app.user(&admin, "bob", json!({})).await;
    confirm(&app, &bob, "test-pass-1").await;
    assert_eq!(link(&app, &provider, &bob, "bob-sub").await, "/account/security?provider=linked");
    let made = app.patch(&format!("/api/users/{bob_id}"), &admin, json!({"is_admin": true})).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.text());
    assert!(location(&sign_in(&app, &provider, "bob-sub").await).contains("provider_error=not_for_administrators"));
    // Becoming one signed him out: his sessions may have come from it.
    assert_eq!(app.get("/api/auth/me", &bob).await.status, StatusCode::UNAUTHORIZED);
    let bob = app.login("bob", "test-pass-1").await;
    let confirming = page(&app, Method::POST, "/api/me/provider/confirm", Some(&bob), None).await;
    assert_eq!(confirming.body["code"], "not_for_administrators");
    assert_eq!(mine(&app, &bob).await, Value::Null, "nor does Account show it");

    // One that signs in only with it isn't made one.
    let invite = app.post("/api/invites", &admin, json!({})).await;
    let code = invite.body["code"].as_str().unwrap().to_owned();
    let begun = started(&try_start(&app, json!({"purpose": "invite", "invite": code, "username": "carol"})).await);
    let answer = callback(&app, &provider.sign_in(&begun.url, "carol-sub"), Some(&begun.cookie)).await;
    let carol = session(&answer);
    let carol_id = app.get("/api/auth/me", &carol).await.body["id"].as_i64().unwrap();
    let refused = app.patch(&format!("/api/users/{carol_id}"), &admin, json!({"is_admin": true})).await;
    assert_eq!(refused.status, StatusCode::CONFLICT, "{}", refused.text());
    assert_eq!(app.get("/api/auth/me", &carol).await.body["is_admin"], false);
}

#[tokio::test]
async fn becoming_an_administrator_ends_what_a_plain_http_provider_signed_in() {
    // The test provider is plain HTTP: whoever is on its network answers
    // for it, and signed in as Bob and Carol before they were administrators.
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_provider(&app, &provider).await;
    let (bob, bob_id) = app.user(&admin, "bob", json!({})).await;
    confirm(&app, &bob, "test-pass-1").await;
    link(&app, &provider, &bob, "bob-sub").await;
    let theirs = session(&sign_in(&app, &provider, "bob-sub").await);
    assert_eq!(app.get("/api/auth/me", &theirs).await.body["username"], "bob");
    let (their_app, their_refresh) = app.app_token(bob_id, "library play").await;

    let made = app.patch(&format!("/api/users/{bob_id}"), &admin, json!({"is_admin": true})).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.text());
    // Which sessions the provider began isn't kept: they all end, with the
    // apps they allowed.
    for token in [&theirs, &bob, &their_app] {
        assert_eq!(app.get("/api/auth/me", token).await.status, StatusCode::UNAUTHORIZED);
    }
    let refresh = format!(
        "grant_type=refresh_token&refresh_token={}&client_id={}",
        common::encode(&their_refresh),
        common::encode(common::ANDROID_APP)
    );
    assert_eq!(app.form_post("/api/oauth/token", &refresh, &[]).await.status, StatusCode::BAD_REQUEST);
    let again = app.login("bob", "test-pass-1").await;
    assert_eq!(app.get("/api/auth/me", &again).await.body["is_admin"], true);

    // A sign-in waiting for its second step isn't finished as an
    // administrator's.
    let (carol, carol_id) = app.user(&admin, "carol", json!({})).await;
    let (_, recovery) = app.turn_on_two_step(&carol, "test-pass-1").await;
    let code = json!({"password": "test-pass-1", "code": recovery[0]});
    let confirmed = page(&app, Method::POST, "/api/me/confirm", Some(&carol), Some(code)).await;
    assert_eq!(confirmed.status, StatusCode::OK, "{}", confirmed.text());
    link(&app, &provider, &carol, "carol-sub").await;
    let waiting = sign_in(&app, &provider, "carol-sub").await;
    let ticket = format!("__Host-pley_pending={}", cookies(&waiting)["__Host-pley_pending"]);
    let made = app.patch(&format!("/api/users/{carol_id}"), &admin, json!({"is_admin": true})).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.text());
    let late = go_on(&app, &ticket, json!({"code": recovery[1]})).await;
    assert_eq!((late.status, late.body["code"].as_str()), (StatusCode::FORBIDDEN, Some("expired")), "{}", late.text());
    assert!(!cookies(&late).contains_key("pley_token"));

    // An account that isn't linked keeps its sessions when it becomes one.
    let (dave, dave_id) = app.user(&admin, "dave", json!({})).await;
    let made = app.patch(&format!("/api/users/{dave_id}"), &admin, json!({"is_admin": true})).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.text());
    assert_eq!(app.get("/api/auth/me", &dave).await.body["is_admin"], true);
}

#[tokio::test]
async fn a_session_a_plain_http_provider_began_stays_out_of_administrators_profiles() {
    // The test provider is plain HTTP: whoever is on its network answers
    // for it, as Bob and Dave here, and knows the administrator's PIN.
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_provider(&app, &provider).await;
    let admin_id = app.get("/api/auth/me", &admin).await.body["id"].as_i64().unwrap();
    let pin = app.put("/api/me/pin", &admin, json!({"pin": "4321", "password": "secret-one"})).await;
    assert_eq!(pin.status, StatusCode::NO_CONTENT, "{}", pin.text());
    let (bob, _) = app.user(&admin, "bob", json!({})).await;
    let (_, carol_id) = app.user(&admin, "carol", json!({})).await;
    confirm(&app, &bob, "test-pass-1").await;
    link(&app, &provider, &bob, "bob-sub").await;
    let theirs = session(&sign_in(&app, &provider, "bob-sub").await);

    let refused = async |token: &str, pin: &str| {
        let switch = app.post("/api/auth/switch", token, json!({"user_id": admin_id, "pin": pin})).await;
        assert_eq!(switch.status, StatusCode::FORBIDDEN, "{}", switch.text());
        // The same answer to a wrong PIN: nothing to guess it by.
        assert_eq!(switch.body["code"], "not_from_provider", "{}", switch.text());
        assert!(switch.headers.get("set-cookie").is_none() && switch.body.get("token").is_none());
    };
    refused(&theirs, "4321").await;
    refused(&theirs, "0000").await;
    // Nor from a profile it switched to: the session is still the one the
    // provider began.
    let switched = app.post("/api/auth/switch", &theirs, json!({"user_id": carol_id})).await;
    assert_eq!(switched.status, StatusCode::OK, "{}", switched.text());
    let as_carol = switched.body["token"].as_str().unwrap().to_owned();
    assert_eq!(app.get("/api/auth/me", &as_carol).await.body["username"], "carol");
    refused(&as_carol, "4321").await;

    // The second step after the provider doesn't change how it began.
    let (dave, _) = app.user(&admin, "dave", json!({})).await;
    let (_, recovery) = app.turn_on_two_step(&dave, "test-pass-1").await;
    let code = json!({"password": "test-pass-1", "code": recovery[0]});
    let confirmed = page(&app, Method::POST, "/api/me/confirm", Some(&dave), Some(code)).await;
    assert_eq!(confirmed.status, StatusCode::OK, "{}", confirmed.text());
    link(&app, &provider, &dave, "dave-sub").await;
    let waiting = sign_in(&app, &provider, "dave-sub").await;
    let ticket = format!("__Host-pley_pending={}", cookies(&waiting)["__Host-pley_pending"]);
    let done = go_on(&app, &ticket, json!({"code": recovery[1]})).await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.text());
    refused(&session(&done), "4321").await;

    // Carol, who isn't linked to the provider, is made an administrator:
    // the session it began that switched to her profile ends, and the one
    // her password began stays.
    let hers = app.login("carol", "test-pass-1").await;
    let made = app.patch(&format!("/api/users/{carol_id}"), &admin, json!({"is_admin": true})).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.text());
    assert_eq!(app.get("/api/auth/me", &as_carol).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(app.get("/api/auth/me", &hers).await.body["is_admin"], true);

    // A session Bob's password began switches there with the PIN.
    let switched = app.post("/api/auth/switch", &bob, json!({"user_id": admin_id, "pin": "4321"})).await;
    assert_eq!(switched.status, StatusCode::OK, "{}", switched.text());
    assert_eq!(switched.body["user"]["is_admin"], true);
}

#[tokio::test]
async fn an_app_allowed_from_a_session_a_plain_http_provider_began_stays_out_of_administrators_profiles() {
    // Whoever answers for the plain-HTTP provider signs in as Bob, allows a
    // TV from that session, and knows the administrator's PIN.
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_provider(&app, &provider).await;
    let admin_id = app.get("/api/auth/me", &admin).await.body["id"].as_i64().unwrap();
    let pin = app.put("/api/me/pin", &admin, json!({"pin": "4321", "password": "secret-one"})).await;
    assert_eq!(pin.status, StatusCode::NO_CONTENT, "{}", pin.text());
    let (bob, _) = app.user(&admin, "bob", json!({})).await;
    let (_, carol_id) = app.user(&admin, "carol", json!({})).await;
    confirm(&app, &bob, "test-pass-1").await;
    link(&app, &provider, &bob, "bob-sub").await;
    let theirs = session(&sign_in(&app, &provider, "bob-sub").await);
    let (_, refresh) = app.tv_allowed_by(&theirs).await;

    let refused = async |refresh: &str, pin: &str| {
        let switch = app.app_switch(refresh, admin_id, Some(pin)).await;
        assert_eq!(switch.status, StatusCode::BAD_REQUEST, "{}", switch.text());
        assert_eq!((&switch.body["error"], &switch.body["reason"]), (&json!("invalid_grant"), &json!("not_allowed")));
        assert!(switch.body["error_description"].as_str().unwrap().contains("plain HTTP"), "{}", switch.text());
        assert!(switch.body.get("access_token").is_none());
    };
    refused(&refresh, "4321").await;
    refused(&refresh, "0000").await;
    // Its refreshed tokens are the same grant's, and so is the grant on
    // another profile.
    let refreshed = app.app_refresh(&refresh).await;
    assert_eq!(refreshed.status, StatusCode::OK, "{}", refreshed.text());
    let refresh = refreshed.body["refresh_token"].as_str().unwrap().to_owned();
    refused(&refresh, "4321").await;
    let switched = app.app_switch(&refresh, carol_id, None).await;
    assert_eq!(switched.status, StatusCode::OK, "{}", switched.text());
    let (as_carol, refresh) =
        (switched.body["access_token"].as_str().unwrap(), switched.body["refresh_token"].as_str().unwrap());
    refused(refresh, "4321").await;

    // An app allowed from the session the provider began and switched to
    // Carol's profile carries it too.
    let switched = app.post("/api/auth/switch", &theirs, json!({"user_id": carol_id})).await;
    assert_eq!(switched.status, StatusCode::OK, "{}", switched.text());
    let (_, from_hers) = app.tv_allowed_by(switched.body["token"].as_str().unwrap()).await;
    refused(&from_hers, "4321").await;

    // Carol, who isn't linked to the provider, is made an administrator:
    // the apps on her profile that the provider's sessions allowed end.
    let made = app.patch(&format!("/api/users/{carol_id}"), &admin, json!({"is_admin": true})).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.text());
    assert_eq!(app.get("/api/auth/me", as_carol).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(app.app_refresh(refresh).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(app.app_refresh(&from_hers).await.status, StatusCode::BAD_REQUEST);

    // The TV a session Bob's password began allows switches there with
    // the PIN.
    let (_, own) = app.tv_allowed_by(&bob).await;
    let switched = app.app_switch(&own, admin_id, Some("4321")).await;
    assert_eq!(switched.status, StatusCode::OK, "{}", switched.text());
}

#[tokio::test]
async fn a_plain_http_providers_word_adds_no_passkey() {
    // The test provider is plain HTTP. Whoever answers for it signs in as
    // Bob and confirms there, to add a passkey of their own: it would sign
    // in by itself from then on, as an administrator once Bob is made one.
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_provider(&app, &provider).await;
    let on = app.put("/api/settings", &admin, json!({"passkey_sign_in": true})).await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.text());
    let (bob, bob_id) = app.user(&admin, "bob", json!({})).await;
    confirm(&app, &bob, "test-pass-1").await;
    link(&app, &provider, &bob, "bob-sub").await;
    let at_the_provider = async |token: &str, subject: &str| {
        let confirming = started(&page(&app, Method::POST, "/api/me/provider/confirm", Some(token), None).await);
        let back = callback(&app, &provider.sign_in(&confirming.url, subject), Some(&confirming.cookie)).await;
        location(&back).to_owned()
    };
    let options = async |token: &str| page(&app, Method::POST, "/api/me/passkeys/options", Some(token), None).await;
    let refused = async |token: &str| {
        // Asked to confirm again, with the password this time.
        let asked = options(token).await;
        assert_eq!(asked.status, StatusCode::FORBIDDEN, "{}", asked.text());
        assert_eq!(asked.body["code"], "confirm", "{}", asked.text());
        assert!(asked.body["message"].as_str().unwrap().contains("plain HTTP"), "{}", asked.text());
        // Nor is one added without asking first.
        let made_up = json!({"challenge": "made-up", "credential": {}});
        let added = page(&app, Method::POST, "/api/me/passkeys", Some(token), Some(made_up)).await;
        assert!(added.status.is_client_error(), "{}", added.text());
        assert_ne!(added.status, StatusCode::CREATED);
    };

    let theirs = session(&sign_in(&app, &provider, "bob-sub").await);
    assert_eq!(options(&theirs).await.body["message"], "confirm it's you first");
    assert_eq!(at_the_provider(&theirs, "bob-sub").await, "/account/security?provider=confirmed");
    refused(&theirs).await;
    // In a session Bob's password began too: it is the confirmation that
    // counts.
    sqlx::query("UPDATE sessions SET confirmed_at = NULL").execute(&app.state.db.write).await.unwrap();
    assert_eq!(at_the_provider(&bob, "bob-sub").await, "/account/security?provider=confirmed");
    refused(&bob).await;
    // His password confirms him for one, in the session the provider began
    // as well.
    let mut passkey = Passkey::new();
    for token in [&bob, &theirs] {
        confirm(&app, token, "test-pass-1").await;
        let asked = options(token).await;
        assert_eq!(asked.status, StatusCode::OK, "{}", asked.text());
    }
    let asked = options(&bob).await;
    let added =
        page(&app, Method::POST, "/api/me/passkeys", Some(&bob), Some(passkey.register(&asked.body, ORIGIN))).await;
    assert_eq!(added.status, StatusCode::CREATED, "{}", added.text());
    // And the passkey he has: the provider's word after it changes that
    // back.
    let asked = page(&app, Method::POST, "/api/auth/passkey/options", None, None).await;
    let with_it = json!({"passkey": passkey.assert(&asked.body, ORIGIN)});
    let confirmed = page(&app, Method::POST, "/api/me/confirm", Some(&theirs), Some(with_it)).await;
    assert_eq!(confirmed.status, StatusCode::OK, "{}", confirmed.text());
    assert_eq!(options(&theirs).await.status, StatusCode::OK);
    assert_eq!(at_the_provider(&theirs, "bob-sub").await, "/account/security?provider=confirmed");
    refused(&theirs).await;

    // With two-step sign-in, the provider and the account's code are still
    // the provider's word: whoever answers for it may have set the
    // authenticator app up, on a server that requires one.
    let (dave, _) = app.user(&admin, "dave", json!({})).await;
    let (_, recovery) = app.turn_on_two_step(&dave, "test-pass-1").await;
    let code = |n: usize| json!({"password": "test-pass-1", "code": recovery[n]});
    let confirmed = page(&app, Method::POST, "/api/me/confirm", Some(&dave), Some(code(0))).await;
    assert_eq!(confirmed.status, StatusCode::OK, "{}", confirmed.text());
    link(&app, &provider, &dave, "dave-sub").await;
    sqlx::query("UPDATE sessions SET confirmed_at = NULL").execute(&app.state.db.write).await.unwrap();
    assert_eq!(at_the_provider(&dave, "dave-sub").await, "/account/security?provider=second_step");
    let finished = page(&app, Method::POST, "/api/me/confirm", Some(&dave), Some(json!({"code": recovery[1]}))).await;
    assert_eq!(finished.status, StatusCode::OK, "{}", finished.text());
    refused(&dave).await;
    let confirmed = page(&app, Method::POST, "/api/me/confirm", Some(&dave), Some(code(2))).await;
    assert_eq!(confirmed.status, StatusCode::OK, "{}", confirmed.text());
    assert_eq!(options(&dave).await.status, StatusCode::OK);

    // Bob is made an administrator: the only passkey on his account is his.
    let made = app.patch(&format!("/api/users/{bob_id}"), &admin, json!({"is_admin": true})).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.text());
    let passkeys: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM passkeys WHERE user_id = ?")
        .bind(bob_id)
        .fetch_one(&app.state.db.read)
        .await
        .unwrap();
    assert_eq!(passkeys, 1);
}

#[tokio::test]
async fn a_plain_http_issuer_doesnt_pass_for_another_by_how_its_scheme_is_written() {
    // What tells a plain-HTTP issuer apart reads the issuer as kept, and a
    // provider may call itself anything: one that writes its scheme as a
    // parser still reads it isn't saved, so administrators stay refused.
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_provider(&app, &provider).await;
    for scheme in ["HTTP://", "Http://", "ht\ttp://", "http:/\n/"] {
        let typed = provider.issuer.replace("http://", scheme);
        let says = typed.clone();
        provider.behave(|b| b.discovery = Some(Box::new(move |d| d["issuer"] = json!(says))));
        let more = json!({"issuer": typed, "client_secret": oidc::CLIENT_SECRET});
        let saved = set_up(&app, &admin, &provider, more).await;
        assert_eq!(saved.status, StatusCode::BAD_REQUEST, "{scheme:?}: {}", saved.text());
    }
    provider.behave(|b| b.discovery = None);
    let kept = provider_of(&app.get("/api/sign-in", &admin).await.body);
    assert_eq!(kept["provider"]["issuer"], provider.issuer);
    confirm(&app, &admin, "secret-one").await;
    let refused = page(&app, Method::POST, "/api/me/provider/link", Some(&admin), None).await;
    assert_eq!(refused.body["code"], "not_for_administrators", "{}", refused.text());
}

#[tokio::test]
async fn a_plain_http_providers_word_sets_no_pin() {
    // Mallory is a member, and can answer for the provider on its network.
    // She signs in as Bob, whose account has no password, and gives his
    // profile a PIN she knows: with it she would switch to his profile from
    // her own session, as an administrator once Bob is made one.
    let provider = Provider::start().await;
    let app = TestApp::new().await;
    let admin = with_provider(&app, &provider).await;
    let on = app.put("/api/settings", &admin, json!({"passkey_sign_in": true})).await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.text());
    let (bob, bob_id) = app.user(&admin, "bob", json!({})).await;
    let (mallory, _) = app.user(&admin, "mallory", json!({})).await;
    confirm(&app, &bob, "test-pass-1").await;
    link(&app, &provider, &bob, "bob-sub").await;
    let mut passkey = Passkey::new();
    let asked = page(&app, Method::POST, "/api/me/passkeys/options", Some(&bob), None).await;
    let added =
        page(&app, Method::POST, "/api/me/passkeys", Some(&bob), Some(passkey.register(&asked.body, ORIGIN))).await;
    assert_eq!(added.status, StatusCode::CREATED, "{}", added.text());
    // As an account the provider made would be.
    let no_password = async || {
        sqlx::query("UPDATE users SET password_hash = '!provider' WHERE id = ?")
            .bind(bob_id)
            .execute(&app.state.db.write)
            .await
            .unwrap();
    };
    no_password().await;
    let theirs = session(&sign_in(&app, &provider, "bob-sub").await);
    let confirming = started(&page(&app, Method::POST, "/api/me/provider/confirm", Some(&theirs), None).await);
    let back = callback(&app, &provider.sign_in(&confirming.url, "bob-sub"), Some(&confirming.cookie)).await;
    assert_eq!(location(&back), "/account/security?provider=confirmed");

    // Asked to confirm again, with the passkey the account has.
    let set = app.put("/api/me/pin", &theirs, json!({"pin": "2468"})).await;
    assert_eq!(set.status, StatusCode::FORBIDDEN, "{}", set.text());
    assert_eq!(set.body["code"], "confirm", "{}", set.text());
    assert!(set.body["message"].as_str().unwrap().contains("plain HTTP"), "{}", set.text());
    // An account with the provider alone has no way to.
    sqlx::query("DELETE FROM passkeys").execute(&app.state.db.write).await.unwrap();
    let set = app.put("/api/me/pin", &theirs, json!({"pin": "2468"})).await;
    assert_eq!(set.body["code"], "confirm_another_way", "{}", set.text());
    // Taking a PIN off sets nothing.
    let none = app.put("/api/me/pin", &theirs, json!({"pin": null})).await;
    assert_eq!(none.status, StatusCode::NO_CONTENT, "{}", none.text());

    // Bob is given a password, and made an administrator.
    for change in [json!({"password": "another-pass-2"}), json!({"is_admin": true})] {
        let made = app.patch(&format!("/api/users/{bob_id}"), &admin, change).await;
        assert_eq!(made.status, StatusCode::OK, "{}", made.text());
    }
    let switched = app.post("/api/auth/switch", &mallory, json!({"user_id": bob_id, "pin": "2468"})).await;
    assert_eq!(switched.status, StatusCode::FORBIDDEN, "{}", switched.text());
    assert!(switched.body["message"].as_str().unwrap().contains("needs its password"), "{}", switched.text());
}
