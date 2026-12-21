//! What the ways to sign in share (src/sign_in): the public addresses
//! they work at, which ones a page is offered, an account's own,
//! confirming who one is before changing them, and sign-outs.

use crate::common;

use axum::http::{Method, StatusCode};
use serde_json::json;

use common::TestApp;
use pley::two_step::code_at;
use pley::util::now;

#[tokio::test]
async fn public_addresses_are_https_origins_kept_as_such() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let saved = app
        .put(
            "/api/settings",
            &admin,
            json!({"public_addresses": ["https://Media.Example.com/", "http://localhost:7539", " "]}),
        )
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());
    assert_eq!(saved.body["public_addresses"], json!(["https://media.example.com", "http://localhost:7539"]));
    for bad in ["http://192.168.1.20:7539", "https://media.example.com/pley", "https://10.0.0.2", "pley.local"] {
        let refused = app.put("/api/settings", &admin, json!({"public_addresses": [bad]})).await;
        assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let many: Vec<String> = (0..17).map(|n| format!("https://pley{n}.example.com")).collect();
    let refused = app.put("/api/settings", &admin, json!({"public_addresses": many})).await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_page_is_offered_only_what_works_there() {
    const ORIGIN: &str = "https://pley.example.com";
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let offered = async |headers: &[(&str, &str)]| {
        let reply = app.call(Method::POST, "/api/auth/options", None, None, headers).await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
        reply.body["methods"].clone()
    };
    let password = json!([{"kind": "password"}]);

    // Out of the box, a password and nothing else; with passkeys on but no
    // public address, the same.
    assert_eq!(offered(&[("origin", ORIGIN)]).await, password);
    let on = app.put("/api/settings", &admin, json!({"passkey_sign_in": true})).await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.text());
    assert_eq!(offered(&[("origin", ORIGIN)]).await, password);

    // At a public address, the passkey too, in the order the page shows.
    let listed = app.put("/api/settings", &admin, json!({"public_addresses": [ORIGIN]})).await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.text());
    assert_eq!(offered(&[("origin", ORIGIN)]).await, json!([{"kind": "password"}, {"kind": "passkey"}]));
    assert_eq!(offered(&[("origin", ORIGIN), ("sec-fetch-site", "same-origin")]).await[1]["kind"], "passkey");

    // Anywhere else, whatever `Host` and the forwarded headers say, and
    // for another site's page: the password only.
    for headers in [
        vec![],
        vec![("origin", "https://evil.example")],
        vec![("origin", "http://pley.example.com")],
        vec![("origin", "https://pley.example.com:8443")],
        vec![("host", "pley.example.com"), ("x-forwarded-host", "pley.example.com"), ("x-forwarded-proto", "https")],
        vec![("origin", ORIGIN), ("sec-fetch-site", "cross-site")],
        vec![("origin", ORIGIN), ("sec-fetch-site", "same-site")],
    ] {
        assert_eq!(offered(&headers).await, password, "{headers:?}");
    }

    // Off again, nothing of it. The answer takes no name, so it is the
    // same whoever asks; and a GET, which carries no `Origin`, isn't
    // answered.
    let off = app.put("/api/settings", &admin, json!({"passkey_sign_in": false})).await;
    assert_eq!(off.status, StatusCode::OK, "{}", off.text());
    assert_eq!(offered(&[("origin", ORIGIN)]).await, password);
    let got = app.call(Method::GET, "/api/auth/options", None, None, &[("origin", ORIGIN)]).await;
    assert_eq!(got.status, StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn an_account_sees_its_own_ways_to_sign_in() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let (bob, bob_id) = app.user(&admin, "bob", json!({})).await;

    // Out of the box: a password, confirmed with it.
    let mine = app.get("/api/me/sign-in", &bob).await;
    assert_eq!(mine.status, StatusCode::OK, "{}", mine.text());
    assert_eq!(mine.body["methods"], json!([{"kind": "password", "set": true}]));
    assert_eq!(mine.body["confirm_with"], json!(["password"]));
    assert_eq!(mine.body["public_addresses"], json!([]));

    // Each way the server turns on shows, with what the account has of it.
    let turned_on = json!({"public_addresses": ["https://pley.example.com"], "passkey_sign_in": true});
    let on = app.put("/api/settings", &admin, turned_on).await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.text());
    let mine = app.get("/api/me/sign-in", &bob).await;
    assert_eq!(mine.body["methods"], json!([{"kind": "password", "set": true}, {"kind": "passkey", "passkeys": []}]));
    assert_eq!(mine.body["public_addresses"], json!(["https://pley.example.com"]));

    // An account without a password says so, and has nothing to confirm
    // with until it has another way.
    sqlx::query("UPDATE users SET password_hash = '!provider' WHERE id = ?")
        .bind(bob_id)
        .execute(&app.state.db.write)
        .await
        .unwrap();
    let mine = app.get("/api/me/sign-in", &bob).await;
    assert_eq!(mine.body["methods"][0], json!({"kind": "password", "set": false}));
    assert_eq!(mine.body["confirm_with"], json!([]));

    // A session's own: never an app's, nor anyone's who isn't signed in.
    let (access, _) = app.app_token(bob_id, "library play").await;
    assert_eq!(app.app_call(Method::GET, "/api/me/sign-in", &access, None).await.status, StatusCode::FORBIDDEN);
    assert_eq!(app.call(Method::GET, "/api/me/sign-in", None, None, &[]).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn an_administrator_unlinks_one_kind_of_link() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let (bob, bob_id) = app.user(&admin, "bob", json!({})).await;
    let (carol, carol_id) = app.user(&admin, "carol", json!({})).await;
    for (table, columns, values) in [
        ("provider_links", "issuer, subject", "'https://id.example.com', 'bob'"),
        ("tailscale_links", "tailscale_user, login_name", "7, 'bob@example.com'"),
    ] {
        let sql = format!("INSERT INTO {table} (user_id, {columns}, created_at) VALUES (?, {values}, 0)");
        sqlx::query(sqlx::AssertSqlSafe(sql)).bind(bob_id).execute(&app.state.db.write).await.unwrap();
    }
    let links = async || -> (i64, i64) {
        sqlx::query_as(
            "SELECT (SELECT COUNT(*) FROM provider_links WHERE user_id = ?1),
                    (SELECT COUNT(*) FROM tailscale_links WHERE user_id = ?1)",
        )
        .bind(bob_id)
        .fetch_one(&app.state.db.read)
        .await
        .unwrap()
    };
    let unlink = async |token: &str, id: i64, kind: &str| {
        app.delete(&format!("/api/users/{id}/sign-in-links/{kind}"), token).await.status
    };

    // Only an administrator, of someone else, by a kind there is.
    assert_eq!(unlink(&carol, bob_id, "tailscale").await, StatusCode::FORBIDDEN);
    assert_eq!(unlink(&admin, bob_id, "passkey").await, StatusCode::NOT_FOUND);
    assert_eq!(unlink(&admin, bob_id, "provider_links").await, StatusCode::NOT_FOUND);
    assert_eq!(unlink(&admin, carol_id, "tailscale").await, StatusCode::NOT_FOUND, "she has none");
    assert_eq!(unlink(&admin, 1, "tailscale").await, StatusCode::BAD_REQUEST, "one's own, in Account");
    let (access, _) = app.app_token(1, "library play").await;
    let uri = format!("/api/users/{bob_id}/sign-in-links/tailscale");
    assert_eq!(app.app_call(Method::DELETE, &uri, &access, None).await.status, StatusCode::FORBIDDEN);
    assert_eq!(links().await, (1, 1));
    assert_eq!(app.get("/api/auth/me", &bob).await.status, StatusCode::OK);

    // One kind goes, the other stays, and the account is signed out.
    assert_eq!(unlink(&admin, bob_id, "tailscale").await, StatusCode::NO_CONTENT);
    assert_eq!(links().await, (1, 0));
    assert_eq!(app.get("/api/auth/me", &bob).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(app.get("/api/auth/me", &carol).await.status, StatusCode::OK);
    assert_eq!(unlink(&admin, bob_id, "provider").await, StatusCode::NO_CONTENT);
    assert_eq!(links().await, (0, 0));
    assert_eq!(app.try_login("bob", "test-pass-1").await.status, StatusCode::OK, "the password still works");
}

#[tokio::test]
async fn confirming_takes_the_password_and_the_code() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let (bob, bob_id) = app.user(&admin, "bob", json!({})).await;

    let wrong = app.post("/api/me/confirm", &bob, json!({"password": "nope-nope"})).await;
    assert_eq!(wrong.status, StatusCode::FORBIDDEN);
    let right = app.post("/api/me/confirm", &bob, json!({"password": "test-pass-1"})).await;
    assert_eq!(right.status, StatusCode::OK, "{}", right.text());
    assert!(right.body["confirmed_until"].as_i64().unwrap() > now());

    // With two-step sign-in, its code too.
    let (secret, _) = app.turn_on_two_step(&bob, "test-pass-1").await;
    let without = app.post("/api/me/confirm", &bob, json!({"password": "test-pass-1"})).await;
    assert_eq!(without.status, StatusCode::UNAUTHORIZED);
    assert_eq!(without.body["code"], "two_step");
    let code = code_at(&secret, now() + 30);
    let with = app.post("/api/me/confirm", &bob, json!({"password": "test-pass-1", "code": code})).await;
    assert_eq!(with.status, StatusCode::OK, "{}", with.text());

    // Wrong passwords are limited.
    for _ in 0..5 {
        app.post("/api/me/confirm", &bob, json!({"password": "nope-nope"})).await;
    }
    let limited = app.post("/api/me/confirm", &bob, json!({"password": "test-pass-1"})).await;
    assert_eq!(limited.status, StatusCode::TOO_MANY_REQUESTS);

    // Never an app's.
    let (access, _) = app.app_token(bob_id, "library play").await;
    let by_app = app.app_call(Method::POST, "/api/me/confirm", &access, Some(json!({"password": "test-pass-1"}))).await;
    assert_eq!(by_app.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn an_account_without_a_password_confirms_before_changing_its_pin() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let (bob, bob_id) = app.user(&admin, "bob", json!({})).await;
    // As an account a provider made would be.
    sqlx::query("UPDATE users SET password_hash = '!provider' WHERE id = ?")
        .bind(bob_id)
        .execute(&app.state.db.write)
        .await
        .unwrap();
    let refused = app.put("/api/me/pin", &bob, json!({"pin": "1234"})).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    let no_password = app.post("/api/me/confirm", &bob, json!({"password": "test-pass-1"})).await;
    assert_eq!(no_password.status, StatusCode::FORBIDDEN);

    // Confirmed (as a passkey does), it may; five minutes later, no more.
    let session = pley::auth::hash_token(&bob);
    pley::sign_in::confirm(&app.state.db, &session, false).await.unwrap();
    let set = app.put("/api/me/pin", &bob, json!({"pin": "1234"})).await;
    assert_eq!(set.status, StatusCode::NO_CONTENT, "{}", set.text());
    sqlx::query("UPDATE sessions SET confirmed_at = ? WHERE token_hash = ?")
        .bind(now() - pley::sign_in::CONFIRM_SECS - 1)
        .bind(&session)
        .execute(&app.state.db.write)
        .await
        .unwrap();
    let stale = app.put("/api/me/pin", &bob, json!({"pin": "4321"})).await;
    assert_eq!(stale.status, StatusCode::FORBIDDEN);
}
