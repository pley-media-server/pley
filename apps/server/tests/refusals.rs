//! The log's lines about requests the compatibility APIs refuse
//! (src/auth/refusals.rs, SECURITY.md): what was asked for, from where and
//! with which token, never the token itself, and not over and over.

use crate::common;

use std::io::Write;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::MakeWriter;

use common::TestApp;

const TOKENS: &str = "/api/me/compatibility-tokens";
const HOME: &str = "192.168.1.20:50000";

/// What this test's thread logs, as the log file has it with the debug log
/// on.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Log {
    type Writer = Log;

    fn make_writer(&'a self) -> Log {
        self.clone()
    }
}

impl Log {
    fn start(&self) -> tracing::subscriber::DefaultGuard {
        let subscriber = tracing_subscriber::fmt()
            .with_env_filter(EnvFilter::new("pley=debug"))
            .with_ansi(false)
            .with_target(false)
            .with_writer(self.clone())
            .finish();
        tracing::subscriber::set_default(subscriber)
    }

    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }

    /// The refusals logged, each from its level on.
    fn refusals(&self) -> Vec<String> {
        let text = self.text();
        text.lines()
            .filter(|line| line.contains("-compatible API refused"))
            .map(|line| line[line.find("INFO").expect("at the level info")..].to_owned())
            .collect()
    }
}

#[derive(Clone, Copy)]
enum Api {
    Jellyfin,
    Plex,
}

/// The status of a request to `api`, on its own port, from `peer`.
async fn ask(app: &TestApp, api: Api, method: Method, uri: &str, peer: &str, headers: &[(&str, &str)]) -> StatusCode {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .extension(ConnectInfo(peer.parse::<std::net::SocketAddr>().unwrap()));
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let request = request.body(Body::empty()).unwrap();
    match api {
        Api::Jellyfin => app.jellyfin.clone().oneshot(request).await.unwrap().status(),
        Api::Plex => app.plex.clone().oneshot(request).await.unwrap().status(),
    }
}

/// A token named `name`, and its id.
async fn token(app: &TestApp, admin: &str, name: &str, scope: &str, from: &[&str]) -> (String, i64) {
    let made = app.post(TOKENS, admin, json!({"name": name, "scope": scope, "allowed_from": from})).await;
    assert_eq!(made.status, StatusCode::CREATED, "{:?}", made.body);
    (made.body["token"].as_str().unwrap().to_owned(), made.body["id"].as_i64().unwrap())
}

#[tokio::test]
async fn the_log_says_what_was_refused_and_why_without_the_token() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let (tool, tool_id) = token(&app, &admin, "Reviewarr", "play", &[]).await;
    let unknown = format!("pley_ct_{}", "u".repeat(43));
    let log = Log::default();
    let _logging = log.start();

    // (API, path, its token header, the refusal of a scope's line and status)
    for (api, name, path, header, change) in [
        (Api::Jellyfin, "Jellyfin", "/UserViews", "x-emby-token", (Method::POST, "/Library/Refresh")),
        (Api::Plex, "Plex", "/library/sections", "x-plex-token", (Method::GET, "/library/sections/all/refresh")),
    ] {
        let seen = log.refusals().len();
        // A scope the token doesn't have.
        let (method, uri) = change;
        let status = ask(&app, api, method.clone(), uri, HOME, &[(header, &tool)]).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{name}");
        // A token nobody made, in a header and in the query.
        let query = if matches!(api, Api::Jellyfin) { "api_key" } else { "X-Plex-Token" };
        let in_query = format!("{path}?{query}={unknown}&x=secret-query");
        assert_eq!(ask(&app, api, Method::GET, &in_query, HOME, &[]).await, StatusCode::UNAUTHORIZED);
        let status = ask(&app, api, Method::GET, path, "203.0.113.9:443", &[(header, &unknown)]).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        // None, and one of Pley's own.
        assert_eq!(ask(&app, api, Method::GET, path, "192.168.1.21:1", &[]).await, StatusCode::UNAUTHORIZED);
        let status = ask(&app, api, Method::GET, path, "192.168.1.22:1", &[(header, &admin)]).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        let refused = format!("INFO {name}-compatible API refused");
        assert_eq!(
            log.refusals()[seen..],
            [
                format!(
                    "{refused} {method} {uri} from 192.168.1.20 (403): token \"Reviewarr\", which allows play; this \
                     needs manage"
                ),
                format!("{refused} GET {path} from 192.168.1.20 (401): its token is unknown, or was revoked"),
                format!("{refused} GET {path} from 203.0.113.9 (401): its token is unknown, or was revoked"),
                format!("{refused} GET {path} from 192.168.1.21 (401): no token"),
                format!("{refused} GET {path} from 192.168.1.22 (401): its token isn't one for other apps"),
            ]
        );
    }

    // Where the other API takes a token, and this one doesn't: on the route
    // and from the address that had another cause above.
    let bearer = format!("Bearer {tool}");
    let status =
        ask(&app, Api::Jellyfin, Method::GET, "/UserViews", "192.168.1.21:1", &[("authorization", &bearer)]).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let in_query = format!("/UserViews?token={tool}");
    let status = ask(&app, Api::Jellyfin, Method::GET, &in_query, "192.168.1.24:1", &[]).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let lines = log.refusals();
    for (line, from) in lines[lines.len() - 2..].iter().zip(["192.168.1.21", "192.168.1.24"]) {
        assert_eq!(
            *line,
            format!(
                "INFO Jellyfin-compatible API refused GET /UserViews from {from} (401): its token isn't where this API \
                 looks for one"
            )
        );
    }

    // A stream's address, whose source stands for the token.
    app.state.auth.end_compatibility_token(1, tool_id).await.unwrap();
    let source = app.jf_ids().source(1, tool_id);
    let stream = format!("/Videos/{source}/stream?static=true&MediaSourceId={source}");
    assert_eq!(ask(&app, Api::Jellyfin, Method::GET, &stream, "192.168.1.23:1", &[]).await, StatusCode::UNAUTHORIZED);
    assert_eq!(
        log.refusals().last().unwrap(),
        "INFO Jellyfin-compatible API refused GET /Videos/…/stream from 192.168.1.23 (401): its token is unknown, or \
         was revoked"
    );

    let text = log.text();
    for secret in [&tool, &unknown, &admin, &source, "pley_ct_"] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
    assert!(log.refusals().iter().all(|line| !line.contains('?') && !line.contains("secret-query")), "{text}");
}

#[tokio::test]
async fn the_log_names_a_token_that_doesnt_work_any_more_or_from_there() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let (near, _) = token(&app, &admin, "Kometa", "activity manage", &["10.0.0.0/24"]).await;
    let (ended, ended_id) = token(&app, &admin, "Old tool", "play", &[]).await;
    sqlx::query("UPDATE compatibility_tokens SET expires_at = 1 WHERE id = ?")
        .bind(ended_id)
        .execute(&app.state.db.write)
        .await
        .unwrap();
    let (bob, bob_id) = app.user(&admin, "bob", json!({})).await;
    let (bobs, _) = token(&app, &bob, "Bob's", "play", &[]).await;
    let disabled = app.patch(&format!("/api/users/{bob_id}"), &admin, json!({"disabled": true})).await;
    assert!(disabled.status.is_success(), "{:?}", disabled.body);
    let log = Log::default();
    let _logging = log.start();

    for token in [&near, &ended, &bobs] {
        let status = ask(&app, Api::Plex, Method::GET, "/hubs/", HOME, &[("x-plex-token", token)]).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    let refused = "INFO Plex-compatible API refused GET /hubs/ from 192.168.1.20 (401): token";
    assert_eq!(
        log.refusals(),
        [
            format!("{refused} \"Kometa\", which may not be used from there"),
            format!("{refused} \"Old tool\", which has ended"),
            format!("{refused} \"Bob's\", whose account is disabled"),
        ]
    );
}

#[tokio::test]
async fn refused_requests_dont_fill_the_log() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let (tool, _) = token(&app, &admin, "Infuse", "play", &[]).await;
    let log = Log::default();
    let _logging = log.start();

    // An app that asks for the same thing each time it starts, as both APIs
    // are asked on Pley's port too.
    for _ in 0..5 {
        let status = ask(&app, Api::Jellyfin, Method::POST, "/Library/Refresh", HOME, &[("x-emby-token", &tool)]).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let extra = [("x-emby-token", tool.as_str())];
        let reply = app.call(Method::POST, "/library/refresh", None, None, &extra).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN);
    }
    assert_eq!(log.refusals().len(), 2, "one for each address: {}", log.text());

    // Someone on the internet, with a new token and another address each time.
    for n in 0..200 {
        let (peer, guess) = (format!("203.0.113.{n}:443"), format!("pley_ct_{n}"));
        let status = ask(&app, Api::Plex, Method::GET, "/library/all", &peer, &[("x-plex-token", &guess)]).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    assert_eq!(log.refusals().len(), 2 + 30);
    assert_eq!(log.text().matches("the rest of this hour's are left out").count(), 1);

    // One's own tool is still heard.
    let (other, _) = token(&app, &admin, "Kometa", "play", &[]).await;
    let refresh = "/library/sections/all/refresh";
    let status = ask(&app, Api::Plex, Method::GET, refresh, HOME, &[("x-plex-token", &other)]).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(log.refusals().last().unwrap().contains("token \"Kometa\""));
}
