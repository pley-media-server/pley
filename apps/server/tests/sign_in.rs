//! What the ways to sign in share (src/sign_in): the addresses they work
//! at, confirming who one is before changing them, and sign-outs.

use crate::common;

use axum::http::{Method, StatusCode};
use serde_json::json;

use common::TestApp;
use pley::two_step::code_at;
use pley::util::now;

#[tokio::test]
async fn sign_in_addresses_are_https_origins_kept_as_such() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let saved = app
        .put(
            "/api/settings",
            &admin,
            json!({"sign_in_addresses": ["https://Media.Example.com/", "http://localhost:7539", " "]}),
        )
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());
    assert_eq!(saved.body["sign_in_addresses"], json!(["https://media.example.com", "http://localhost:7539"]));
    for bad in ["http://192.168.1.20:7539", "https://media.example.com/pley", "https://10.0.0.2", "pley.local"] {
        let refused = app.put("/api/settings", &admin, json!({"sign_in_addresses": [bad]})).await;
        assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let many: Vec<String> = (0..17).map(|n| format!("https://pley{n}.example.com")).collect();
    let refused = app.put("/api/settings", &admin, json!({"sign_in_addresses": many})).await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);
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
    pley::sign_in::confirm(&app.state.db, &session).await.unwrap();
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
