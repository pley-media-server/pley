//! Webhooks (docs/WEBHOOKS.md): administrators manage them, apps never do;
//! what they hold stays sealed and goes only where it was saved for;
//! deliveries are signed as Standard Webhooks sign theirs; and playback and
//! titles added reach them.

use crate::common;

use std::sync::Arc;
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};
use std::time::Duration;

use axum::http::{HeaderMap, Method, StatusCode};
use base64::Engine;
use parking_lot::Mutex;
use serde_json::{Value, json};

use common::TestApp;
use pley::webhooks::event::{Added, Data, EventType, Library};

/// What a receiver was sent.
#[derive(Debug, Clone)]
struct Received {
    path: String,
    headers: HeaderMap,
    /// As it came: what the signature covers.
    raw: Vec<u8>,
    body: Value,
}

/// A service webhooks are sent to, on this computer, answering `status`.
struct Receiver {
    base: String,
    got: Arc<Mutex<Vec<Received>>>,
    status: Arc<AtomicU16>,
    /// How long it takes to answer.
    delay_ms: Arc<AtomicU64>,
}

impl Receiver {
    async fn new() -> Receiver {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let got: Arc<Mutex<Vec<Received>>> = Arc::default();
        let status = Arc::new(AtomicU16::new(204));
        let delay_ms = Arc::<AtomicU64>::default();
        let (store, answer, delay) = (got.clone(), status.clone(), delay_ms.clone());
        let app =
            axum::Router::new().fallback(move |uri: axum::http::Uri, headers: HeaderMap, body: axum::body::Bytes| {
                let (store, answer, delay) = (store.clone(), answer.clone(), delay.clone());
                async move {
                    let raw = body.to_vec();
                    let body = serde_json::from_slice(&raw).unwrap_or(Value::Null);
                    store.lock().push(Received { path: uri.to_string(), headers, raw, body });
                    tokio::time::sleep(Duration::from_millis(delay.load(Ordering::SeqCst))).await;
                    // Down, it asks to be tried again in a second.
                    (StatusCode::from_u16(answer.load(Ordering::SeqCst)).unwrap(), [("retry-after", "1")])
                }
            });
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Receiver { base: format!("http://{addr}"), got, status, delay_ms }
    }

    /// An address on it with a key in its path, as services give theirs.
    fn url(&self) -> String {
        format!("{}/hooks/7/s3cret-path-key", self.base)
    }

    fn received(&self) -> Vec<Received> {
        self.got.lock().clone()
    }

    /// What it was sent of `kind` about title `item`, waiting as
    /// [`Self::wait_for`] does.
    async fn wait_for_item(&self, kind: &str, item: i64) -> Received {
        for _ in 0..400 {
            let found =
                self.received().into_iter().find(|r| r.body["type"] == kind && r.body["data"]["item"]["id"] == item);
            if let Some(found) = found {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!(
            "no {kind} of {item} came: {:?}",
            self.received().iter().map(|r| r.body["type"].clone()).collect::<Vec<_>>()
        );
    }

    /// Where the delivery of `kind` about title `item` came among them all.
    fn place(&self, kind: &str, item: i64) -> Option<usize> {
        self.received().iter().position(|r| r.body["type"] == kind && r.body["data"]["item"]["id"] == item)
    }

    /// What it was sent of `kind`, waiting up to 20 seconds for one (a stop
    /// is told of 5 seconds after it).
    async fn wait_for(&self, kind: &str) -> Received {
        for _ in 0..400 {
            if let Some(found) = self.received().into_iter().find(|r| r.body["type"] == kind) {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("no {kind} came: {:?}", self.received().iter().map(|r| r.body["type"].clone()).collect::<Vec<_>>());
    }
}

/// Whether `received` carries a signature of its body by `secret`, as
/// Standard Webhooks' libraries check it.
fn signed_by(received: &Received, secret: &str) -> bool {
    let b64 = base64::engine::general_purpose::STANDARD;
    let header = |name: &str| received.headers.get(name).unwrap().to_str().unwrap().to_owned();
    let (id, timestamp) = (header("webhook-id"), header("webhook-timestamp"));
    let age = pley::util::now() - timestamp.parse::<i64>().unwrap();
    assert!((0..60).contains(&age), "a fresh timestamp: {age}");
    let key = b64.decode(secret.strip_prefix("whsec_").unwrap()).unwrap();
    let signed = [format!("{id}.{timestamp}.").as_bytes(), &received.raw].concat();
    let expected = b64.encode(ring::hmac::sign(&ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &key), &signed));
    header("webhook-signature").split(' ').any(|s| s == format!("v1,{expected}"))
}

async fn create(app: &TestApp, admin: &str, body: Value) -> common::Reply {
    app.post("/api/webhooks", admin, body).await
}

#[tokio::test]
async fn only_administrators_manage_webhooks_and_no_app_does() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let (viewer, _) = app.user(&admin, "viewer", json!({})).await;
    let listed = app.get("/api/webhooks", &admin).await;
    assert_eq!(listed.status, StatusCode::OK);
    assert_eq!(listed.body, json!({"webhooks": [], "available": true, "max": 50}));
    assert_eq!(app.get("/api/webhooks", &viewer).await.status, StatusCode::FORBIDDEN);
    let draft =
        json!({"name": "Mine", "format": "pley", "url": "http://127.0.0.1:9/x", "events": ["playback.started"]});
    assert_eq!(create(&app, &viewer, draft.clone()).await.status, StatusCode::FORBIDDEN);
    // An administrator's phone, allowed to manage the server: still not these.
    let (phone, _) = app.app_token(1, "library play server").await;
    for (method, uri) in [
        (Method::GET, "/api/webhooks"),
        (Method::POST, "/api/webhooks"),
        (Method::POST, "/api/webhooks/test"),
        (Method::GET, "/api/webhooks/example?format=pley&event=playback.started"),
    ] {
        let reply = app.app_call(method.clone(), uri, &phone, Some(draft.clone())).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}: {:?}", reply.body);
    }
}

#[tokio::test]
async fn a_webhook_keeps_its_address_secret_and_headers_sealed() {
    let mut app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let created = create(
        &app,
        &admin,
        json!({
            "name": "  Home Assistant ",
            "format": "pley",
            "url": "https://user:pa55word@hooks.example.com:8443/api/webhook/s3cret-path-key?token=query-key-1",
            "events": ["playback.stopped", "playback.started"],
            "headers": [{"name": "Authorization", "value": "Bearer header-key-2"}],
        }),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    let secret = created.body["secret"].as_str().unwrap().to_owned();
    assert!(secret.starts_with("whsec_") && secret.len() > 40, "{secret}");
    assert_eq!(created.body["name"], "Home Assistant");
    assert_eq!(created.body["origin"], "https://hooks.example.com:8443", "the host alone");
    assert_eq!(created.body["events"], json!(["playback.started", "playback.stopped"]));
    assert_eq!(created.body["headers"], json!(["Authorization"]), "names, never values");
    assert_eq!(created.body["readable"], true);
    // The address whole, for the administrator who edits it.
    let listed = app.get("/api/webhooks", &admin).await;
    assert_eq!(
        listed.body["webhooks"][0]["url"],
        "https://user:pa55word@hooks.example.com:8443/api/webhook/s3cret-path-key?token=query-key-1"
    );
    let listed = listed.text();
    for key in ["header-key-2", &secret] {
        assert!(!listed.contains(key), "the list carries {key}: {listed}");
    }
    // Sealed in the database: a copy of it, or a backup, hands none out.
    // No column: some services put their key in the host name.
    let stored: String =
        sqlx::query_scalar("SELECT name || format || url || secret || headers || events FROM webhooks")
            .fetch_one(&app.state.db.read)
            .await
            .unwrap();
    for key in ["s3cret-path-key", "query-key-1", "header-key-2", "hooks.example.com", &secret] {
        assert!(!stored.contains(key), "the database keeps {key} in the clear");
    }
    // The same data folder reads them again after a restart.
    app.restart().await;
    let listed = app.get("/api/webhooks", &admin).await;
    assert_eq!(listed.body["webhooks"][0]["readable"], true, "{:?}", listed.body);
}

#[tokio::test]
async fn addresses_webhooks_may_not_go_to_are_refused() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    for (format, url) in [
        ("pley", "http://169.254.169.254/latest/meta-data/"),
        ("pley", "http://[fe80::1]/x"),
        ("pley", "http://0.0.0.0:7539/api/setup"),
        ("pley", "ftp://example.com/x"),
        ("pley", "file:///etc/passwd"),
        ("pley", "example.com/no-scheme"),
        ("telegram", "https://api.telegram.org/bot1:x/sendMessage"),
        ("ntfy", "https://ntfy.sh/"),
        ("carrier-pigeon", "https://example.com/x"),
    ] {
        let reply =
            create(&app, &admin, json!({"name": "x", "format": format, "url": url, "events": ["playback.started"]}))
                .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{format} {url}: {:?}", reply.body);
    }
    let no_events = create(&app, &admin, json!({"name": "x", "format": "pley", "url": "https://example.com/x"})).await;
    assert_eq!(no_events.status, StatusCode::BAD_REQUEST);
    let reserved = create(
        &app,
        &admin,
        json!({"name": "x", "format": "pley", "url": "https://example.com/x", "events": ["playback.started"],
               "headers": [{"name": "Webhook-Signature", "value": "v1,forged"}]}),
    )
    .await;
    assert_eq!(reserved.status, StatusCode::BAD_REQUEST, "{:?}", reserved.body);
    let draft_test =
        app.post("/api/webhooks/test", &admin, json!({"format": "pley", "url": "http://169.254.169.254/"})).await;
    assert_eq!(draft_test.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_test_is_signed_as_standard_webhooks_sign_and_logged() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let receiver = Receiver::new().await;
    let created = create(
        &app,
        &admin,
        json!({"name": "Scripts", "format": "pley", "url": receiver.url(), "events": ["library.added"],
               "headers": [{"name": "X-Token", "value": "tk_value"}]}),
    )
    .await;
    let (id, secret) = (created.body["id"].as_i64().unwrap(), created.body["secret"].as_str().unwrap().to_owned());
    let tested = app.post(&format!("/api/webhooks/{id}/test"), &admin, json!({})).await;
    assert_eq!(tested.body["ok"], true, "{:?}", tested.body);
    assert_eq!(tested.body["status"], 204);
    let got = receiver.wait_for("webhook.test").await;
    assert_eq!(got.path, "/hooks/7/s3cret-path-key");
    assert!(signed_by(&got, &secret), "{:?}", got.headers);
    assert_eq!(got.headers["x-token"], "tk_value");
    assert_eq!(got.headers["content-type"], "application/json");
    assert!(got.headers["webhook-id"].to_str().unwrap().starts_with("msg_"));
    assert_eq!(got.body["data"]["webhook"], json!({"id": id, "name": "Scripts"}));
    let server = json!({"id": app.state.server_id(), "name": app.state.settings.get().server_name.trim()});
    assert_eq!(got.body["server"], server);
    let log = app.get(&format!("/api/webhooks/{id}/deliveries"), &admin).await;
    assert_eq!(log.body[0]["event"], "webhook.test");
    assert_eq!((log.body[0]["state"].clone(), log.body[0]["test"].clone()), (json!("delivered"), json!(true)));
    // A form not saved yet tests with what it holds.
    receiver.status.store(404, Ordering::SeqCst);
    let draft = app
        .post("/api/webhooks/test", &admin, json!({"name": "Draft", "format": "slack", "url": receiver.url()}))
        .await;
    assert_eq!(draft.body["ok"], false, "{:?}", draft.body);
    assert_eq!(draft.body["error"], json!({"code": "refused", "status": 404, "message": null}));
    let slack = receiver.received().into_iter().last().unwrap();
    assert!(slack.body["text"].as_str().unwrap().contains("Draft"), "{:?}", slack.body);
    assert!(slack.headers.get("webhook-signature").is_none(), "services check the key in their address");
    // Pley's own format too, before it is saved: unsigned, as its secret is
    // made as it is saved.
    app.post("/api/webhooks/test", &admin, json!({"name": "Draft", "format": "pley", "url": receiver.url()})).await;
    let pley = receiver.received().into_iter().last().unwrap();
    assert_eq!(pley.body["type"], "webhook.test");
    assert!(pley.headers.get("webhook-signature").is_none(), "{:?}", pley.headers);
    assert!(pley.headers["webhook-id"].to_str().unwrap().starts_with("msg_"));
}

#[tokio::test]
async fn an_example_shows_what_each_format_sends() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let listed = app.get("/api/webhooks", &admin).await.body;
    let example = async |format: &str, event: &str| {
        let got = app.get(&format!("/api/webhooks/example?format={format}&event={event}"), &admin).await;
        assert_eq!(got.status, StatusCode::OK, "{format} {event}: {:?}", got.body);
        serde_json::from_str::<Value>(got.body["body"].as_str().unwrap()).unwrap()
    };
    for event in [
        "playback.started",
        "playback.paused",
        "playback.resumed",
        "playback.stopped",
        "playback.watched",
        "library.added",
        "request.created",
        "request.approved",
        "request.declined",
        "request.available",
        "request.failed",
    ] {
        let pley = example("pley", event).await;
        assert_eq!(pley["type"], event);
        assert_eq!(pley["server"]["id"], app.state.server_id());
        for format in ["discord", "slack", "telegram", "ntfy", "gotify"] {
            assert!(example(format, event).await.is_object(), "{format} {event}");
        }
    }
    let stopped = example("pley", "playback.stopped").await;
    assert_eq!(stopped["data"]["item"]["show"]["title"], "Harbor Lights");
    assert_eq!(stopped["data"]["progress"], 0.5);
    assert_eq!(example("pley", "library.added").await["data"]["count"], 2);
    assert_eq!(example("pley", "request.declined").await["data"]["request"]["status"], "declined");
    // What a service gets from its address is there too, made up.
    assert_eq!(example("ntfy", "request.created").await["topic"], "my-topic");
    // Nothing is kept of them.
    assert_eq!(app.get("/api/webhooks", &admin).await.body, listed);
    for wrong in
        ["format=fax&event=playback.started", "format=pley&event=webhook.test", "format=pley&event=", "format=pley"]
    {
        let refused = app.get(&format!("/api/webhooks/example?{wrong}"), &admin).await;
        assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{wrong}");
    }
}

#[tokio::test]
async fn saved_header_values_go_to_the_saved_address_only() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let receiver = Receiver::new().await;
    let created = create(
        &app,
        &admin,
        json!({"name": "ntfy", "format": "ntfy", "url": format!("{}/alerts", receiver.base), "events": ["request.created"],
               "headers": [{"name": "Authorization", "value": "Bearer tk_saved"}]}),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    let id = created.body["id"].as_i64().unwrap();
    let uri = format!("/api/webhooks/{id}");
    // Elsewhere, the saved value isn't sent.
    let moved = app.patch(&uri, &admin, json!({"url": "https://elsewhere.example/alerts"})).await;
    assert_eq!(moved.status, StatusCode::BAD_REQUEST, "{:?}", moved.body);
    assert!(moved.text().contains("saved address only"), "{}", moved.text());
    let kept_name = app
        .patch(&uri, &admin, json!({"url": "https://elsewhere.example/alerts", "headers": [{"name": "Authorization"}]}))
        .await;
    assert_eq!(kept_name.status, StatusCode::BAD_REQUEST, "{:?}", kept_name.body);
    // At the same address it stays, and changing anything else keeps it.
    let renamed = app.patch(&uri, &admin, json!({"name": "Phone", "headers": [{"name": "Authorization"}]})).await;
    assert_eq!(renamed.status, StatusCode::OK, "{:?}", renamed.body);
    let tested = app.post(&format!("{uri}/test"), &admin, json!({})).await;
    assert_eq!(tested.body["ok"], true, "{:?}", tested.body);
    let got = receiver.received().pop().unwrap();
    assert_eq!(got.headers["authorization"], "Bearer tk_saved");
    assert_eq!(got.path, "/", "ntfy takes JSON at its root");
    assert_eq!((got.body["topic"].clone(), got.body["tags"].clone()), (json!("alerts"), json!(["wave"])));
    // The log keeps what was sent but the topic, which is the address's.
    let log = app.get(&format!("{uri}/deliveries"), &admin).await;
    assert!(!log.text().contains("alerts"), "{}", log.text());
    // A test sends the headers the form has: a value typed, or the saved one.
    let typed =
        json!({"headers": [{"name": "Authorization", "value": "Bearer tk_typed"}, {"name": "X-Extra", "value": "1"}]});
    assert_eq!(app.post(&format!("{uri}/test"), &admin, typed).await.body["ok"], true);
    let got = receiver.received().pop().unwrap();
    assert_eq!(
        (got.headers["authorization"].clone(), got.headers["x-extra"].clone()),
        ("Bearer tk_typed".parse().unwrap(), "1".parse().unwrap())
    );
    let kept = json!({"headers": [{"name": "Authorization"}]});
    assert_eq!(app.post(&format!("{uri}/test"), &admin, kept).await.body["ok"], true);
    let got = receiver.received().pop().unwrap();
    assert_eq!(got.headers["authorization"], "Bearer tk_saved");
    assert!(got.headers.get("x-extra").is_none());
    assert_eq!(app.post(&format!("{uri}/test"), &admin, json!({"headers": []})).await.body["ok"], true);
    assert!(receiver.received().pop().unwrap().headers.get("authorization").is_none(), "the form has none left");
    let unknown = app.post(&format!("{uri}/test"), &admin, json!({"headers": [{"name": "X-Other"}]})).await;
    assert_eq!(unknown.status, StatusCode::BAD_REQUEST, "{:?}", unknown.body);
    // A new address with the value typed again is taken.
    let moved = app
        .patch(&uri, &admin, json!({"url": "https://ntfy.example/phone", "headers": [{"name": "Authorization", "value": "Bearer tk_new"}]}))
        .await;
    assert_eq!(moved.status, StatusCode::OK, "{:?}", moved.body);
    assert_eq!(moved.body["origin"], "https://ntfy.example");
}

#[tokio::test]
async fn a_rotated_secret_signs_beside_the_new_one_for_a_while() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let receiver = Receiver::new().await;
    let created = create(
        &app,
        &admin,
        json!({"name": "n8n", "format": "pley", "url": receiver.url(), "events": ["library.added"]}),
    )
    .await;
    let (id, old) = (created.body["id"].as_i64().unwrap(), created.body["secret"].as_str().unwrap().to_owned());
    let rotated = app.post(&format!("/api/webhooks/{id}/secret"), &admin, json!({})).await;
    let new = rotated.body["secret"].as_str().unwrap().to_owned();
    assert_ne!(new, old);
    assert!(rotated.body["previous_secret_until"].as_i64().unwrap() > pley::util::now() + 23 * 3600);
    app.post(&format!("/api/webhooks/{id}/test"), &admin, json!({})).await;
    let got = receiver.wait_for("webhook.test").await;
    assert!(signed_by(&got, &new) && signed_by(&got, &old), "{:?}", got.headers["webhook-signature"]);
    assert_eq!(got.headers["webhook-signature"].to_str().unwrap().split(' ').count(), 2);
}

#[tokio::test]
async fn a_failed_delivery_is_kept_and_can_be_sent_again() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let receiver = Receiver::new().await;
    receiver.status.store(404, Ordering::SeqCst);
    let created = create(
        &app,
        &admin,
        json!({"name": "Discord", "format": "discord", "url": receiver.url(), "events": ["library.added"]}),
    )
    .await;
    let id = created.body["id"].as_i64().unwrap();
    let webhooks = app.state.webhooks.clone();
    let library = Library { id: 1, name: "Movies".into(), kind: "movies".into(), mixed: false };
    let event = webhooks.event(EventType::LibraryAdded, Data::Added(Added { library, count: 0, items: Vec::new() }));
    webhooks.emit(event).await;
    webhooks.deliver_due().await;
    let log = app.get(&format!("/api/webhooks/{id}/deliveries"), &admin).await;
    let failed = &log.body[0];
    assert_eq!((failed["state"].clone(), failed["attempts"].clone()), (json!("failed"), json!(1)), "{failed:?}");
    assert_eq!(failed["error"]["code"], "refused", "a 404 isn't tried again by itself");
    let discord: Value = serde_json::from_str(failed["body"].as_str().unwrap()).unwrap();
    assert_eq!(discord["allowed_mentions"], json!({"parse": []}));
    let listed = app.get("/api/webhooks", &admin).await;
    assert_eq!(
        (listed.body["webhooks"][0]["failing"].clone(), listed.body["webhooks"][0]["last"]["delivered"].clone()),
        (json!(1), json!(false))
    );
    receiver.status.store(200, Ordering::SeqCst);
    let again = app.post(&format!("/api/webhooks/{id}/deliveries/{}/retry", failed["id"]), &admin, json!({})).await;
    assert_eq!(again.status, StatusCode::ACCEPTED, "{:?}", again.body);
    webhooks.deliver_due().await;
    let log = app.get(&format!("/api/webhooks/{id}/deliveries"), &admin).await;
    assert_eq!((log.body[0]["state"].clone(), log.body[1]["state"].clone()), (json!("delivered"), json!("failed")));
    let listed = app.get("/api/webhooks", &admin).await;
    assert_eq!(listed.body["webhooks"][0]["failing"], 0);
    assert_eq!(receiver.received().len(), 2);
    // Off, nothing more is queued for it.
    app.patch(&format!("/api/webhooks/{id}"), &admin, json!({"enabled": false})).await;
    let library = Library { id: 1, name: "Movies".into(), kind: "movies".into(), mixed: false };
    webhooks
        .emit(webhooks.event(EventType::LibraryAdded, Data::Added(Added { library, count: 0, items: Vec::new() })))
        .await;
    assert_eq!(app.get(&format!("/api/webhooks/{id}/deliveries"), &admin).await.body.as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn playback_and_titles_added_reach_the_webhook() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let receiver = Receiver::new().await;
    let created = create(
        &app,
        &admin,
        json!({"name": "Lights", "format": "pley", "url": receiver.url(),
               "events": ["playback.started", "playback.paused", "playback.stopped", "library.added"]}),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    let secret = created.body["secret"].as_str().unwrap().to_owned();
    let stopping = tokio_util::sync::CancellationToken::new();
    app.state.webhooks.start(&app.state, stopping.clone()).await;

    app.media_file("movies/Film (2001)/Film (2001).mkv", 2048);
    app.media_file("movies/Sequel (2003)/Sequel (2003).mkv", 2048);
    let movies = app.library(&admin, "Movies", "movies", "movies").await;
    let added = receiver.wait_for("library.added").await;
    assert_eq!(
        added.body["data"]["library"],
        json!({"id": movies, "name": "Movies", "kind": "movies", "mixed": false})
    );
    assert_eq!(added.body["data"]["count"], 2);
    let mut titles: Vec<String> = added.body["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["title"].as_str().unwrap().to_owned())
        .collect();
    titles.sort();
    assert_eq!(titles, ["Film", "Sequel"]);

    let ids = app.ids(movies, &admin).await;
    let (film, sequel) = (ids["Film"], ids["Sequel"]);
    sqlx::query("UPDATE items SET duration_ms = 100000").execute(&app.state.db.write).await.unwrap();
    let caps = json!({"containers": ["mkv"], "video_codecs": ["h264"], "audio_codecs": ["aac"]});
    let play = json!({"item_id": film, "caps": caps, "client_id": "player-1"});
    let started = app.post("/api/playback", &admin, play.clone()).await;
    assert_eq!(started.status, StatusCode::OK, "{:?}", started.body);
    let first = started.body["session_id"].as_str().unwrap().to_owned();
    let playing = receiver.wait_for("playback.started").await;
    let data = &playing.body["data"];
    // The session's id stands for its token on the compatibility APIs:
    // webhooks name the playback another way.
    let playback = data["playback_id"].as_str().unwrap().to_owned();
    assert_eq!(playback.len(), 32);
    assert!(!playing.body.to_string().contains(&first), "{}", playing.body);
    // Another quality: the player's session ends and another starts, which
    // plays on as the same playback.
    let switched = app.post("/api/playback", &admin, play).await;
    assert_eq!(switched.status, StatusCode::OK, "{:?}", switched.body);
    let session = switched.body["session_id"].as_str().unwrap().to_owned();
    assert_ne!(session, first);
    assert_eq!(data["user"]["name"], "admin");
    assert_eq!(data["item"]["id"], film);
    assert!(data.get("channel").is_none() && data["item"].get("path").is_none(), "{data}");

    let progress = format!("/api/items/{film}/progress");
    let report = json!({"position_ms": 40_000, "duration_ms": 100_000, "state": "paused", "session_id": session});
    assert_eq!(app.post(&progress, &admin, report).await.status, StatusCode::NO_CONTENT);
    let paused = receiver.wait_for("playback.paused").await;
    assert_eq!(paused.body["data"]["position_ms"], 40_000);
    assert_eq!(paused.body["data"]["playback_id"], playback.as_str());
    // The next title on the same player: the one before is told stopped,
    // where its player last was, before this one started.
    let next = json!({"item_id": sequel, "caps": caps, "client_id": "player-1"});
    let next = app.post("/api/playback", &admin, next).await;
    assert_eq!(next.status, StatusCode::OK, "{:?}", next.body);
    let next_session = next.body["session_id"].as_str().unwrap().to_owned();
    let stopped = receiver.wait_for_item("playback.stopped", film).await;
    assert_eq!(stopped.body["data"]["playback_id"], playback.as_str());
    assert_eq!(
        (stopped.body["data"]["position_ms"].clone(), stopped.body["data"]["progress"].clone()),
        (json!(40_000), json!(0.4))
    );
    receiver.wait_for_item("playback.started", sequel).await;
    assert!(receiver.place("playback.stopped", film) < receiver.place("playback.started", sequel));
    // A player ends with its stop report and, at once, the session's end,
    // which comes before the watcher looks: the stop still says where it
    // stopped.
    let progress = format!("/api/items/{sequel}/progress");
    let report = json!({"position_ms": 42_000, "duration_ms": 100_000, "state": "stopped", "session_id": next_session});
    assert_eq!(app.post(&progress, &admin, report).await.status, StatusCode::NO_CONTENT);
    let ended = app.delete(&format!("/api/playback/{next_session}"), &admin).await;
    assert!(ended.status.is_success(), "{:?}", ended.body);
    let stopped = receiver.wait_for_item("playback.stopped", sequel).await;
    assert_eq!(stopped.body["data"]["position_ms"], 42_000);
    assert_eq!(stopped.body["data"]["progress"], 0.42);
    assert_ne!(stopped.body["data"]["playback_id"], playback.as_str());
    let kinds: Vec<Value> = receiver.received().iter().map(|r| r.body["type"].clone()).collect();
    let told = |kind: &str| kinds.iter().filter(|k| **k == kind).count();
    assert_eq!((told("playback.started"), told("playback.stopped")), (2, 2), "{kinds:?}");
    // Every delivery, signed and each with its own id.
    let received = receiver.received();
    assert!(received.iter().all(|r| signed_by(r, &secret)));
    let ids: std::collections::HashSet<String> =
        received.iter().map(|r| r.headers["webhook-id"].to_str().unwrap().to_owned()).collect();
    assert_eq!(ids.len(), received.len());
    stopping.cancel();
}

/// A mixed library says that it is one: its `kind` is only the one it was
/// made with, whatever the title is.
#[tokio::test]
async fn titles_of_a_mixed_library_say_that_it_is_one() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let receiver = Receiver::new().await;
    let hook = json!({"name": "Scripts", "format": "pley", "url": receiver.url(), "events": ["library.added"]});
    assert_eq!(create(&app, &admin, hook).await.status, StatusCode::CREATED);
    let stopping = tokio_util::sync::CancellationToken::new();
    app.state.webhooks.start(&app.state, stopping.clone()).await;

    app.media_file("docs/Film (2001)/Film (2001).mkv", 2048);
    app.media_file("docs/Show/Season 01/Show - S01E01 - Pilot.mkv", 2048);
    let docs = json!({"name": "Docs", "kind": "movies", "paths": [app.media_path("docs")], "folder_kinds": ["auto"]});
    let docs = app.post("/api/libraries", &admin, docs).await;
    assert_eq!(docs.status, StatusCode::CREATED, "{:?}", docs.body);
    let added = receiver.wait_for("library.added").await;
    let library = json!({"id": docs.body["id"], "name": "Docs", "kind": "movies", "mixed": true});
    assert_eq!(added.body["data"]["library"], library);
    let items = added.body["data"]["items"].as_array().unwrap();
    let mut kinds: Vec<&str> = items.iter().map(|i| i["kind"].as_str().unwrap()).collect();
    kinds.sort_unstable();
    assert_eq!(kinds, ["episode", "movie"]);
    assert!(items.iter().all(|i| i["library"] == library), "{items:?}");
    stopping.cancel();
}

/// A library.added event, its count telling it apart.
fn titles_added(webhooks: &pley::webhooks::Webhooks, count: usize) -> pley::webhooks::event::Event {
    let library = Library { id: 1, name: "Movies".into(), kind: "movies".into(), mixed: false };
    webhooks.event(EventType::LibraryAdded, Data::Added(Added { library, count, items: Vec::new() }))
}

#[tokio::test]
async fn a_receiver_that_is_down_is_asked_once_a_while_and_in_order() {
    let mut app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let receiver = Receiver::new().await;
    receiver.status.store(503, Ordering::SeqCst);
    let created = create(
        &app,
        &admin,
        json!({"name": "Scripts", "format": "pley", "url": receiver.url(), "events": ["library.added"]}),
    )
    .await;
    let id = created.body["id"].as_i64().unwrap();
    let webhooks = app.state.webhooks.clone();
    for count in 1..=3 {
        webhooks.emit(titles_added(&webhooks, count)).await;
    }
    webhooks.deliver_due().await;
    // Down: asked once, and the webhook rests, what waits behind it too.
    assert_eq!(receiver.received().len(), 1);
    let log = app.get(&format!("/api/webhooks/{id}/deliveries"), &admin).await;
    let tries: Vec<(Value, Value)> =
        log.body.as_array().unwrap().iter().map(|d| (d["state"].clone(), d["attempts"].clone())).collect();
    let pending = |attempts: i64| (json!("pending"), json!(attempts));
    assert_eq!(tries, vec![pending(0), pending(0), pending(1)], "newest first");
    assert!(log.body[2]["next_at"].as_i64().unwrap() > pley::util::now());
    let listed = app.get("/api/webhooks", &admin).await;
    assert_eq!(listed.body["webhooks"][0]["retrying"], json!({"code": "refused", "status": 503, "message": null}));
    assert_eq!(
        (listed.body["webhooks"][0]["pending"].clone(), listed.body["webhooks"][0]["failing"].clone()),
        (json!(3), json!(0))
    );
    webhooks.deliver_due().await;
    assert_eq!(receiver.received().len(), 1, "it rests");
    // A restart keeps the wait: the oldest delivery, waiting, holds those after it back.
    app.restart().await;
    let webhooks = app.state.webhooks.clone();
    webhooks.deliver_due().await;
    assert_eq!(receiver.received().len(), 1, "it waits after a restart too");
    // Changed (to fix it, say), it is asked again at once, the oldest first.
    receiver.status.store(204, Ordering::SeqCst);
    app.patch(&format!("/api/webhooks/{id}"), &admin, json!({"name": "Scripts again"})).await;
    webhooks.deliver_due().await;
    let received = receiver.received();
    let counts: Vec<Value> = received.iter().map(|r| r.body["data"]["count"].clone()).collect();
    assert_eq!(counts, vec![json!(1), json!(1), json!(2), json!(3)]);
    assert_eq!(received[0].headers["webhook-id"], received[1].headers["webhook-id"], "the same id at each attempt");
    let listed = app.get("/api/webhooks", &admin).await;
    assert_eq!(
        (listed.body["webhooks"][0]["pending"].clone(), listed.body["webhooks"][0]["retrying"].clone()),
        (json!(0), Value::Null)
    );
}

#[tokio::test]
async fn too_many_waiting_drops_playback_events_first() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let created = create(
        &app,
        &admin,
        json!({"name": "Chat", "format": "pley", "url": "http://127.0.0.1:9/hook",
               "events": ["library.added", "playback.started"]}),
    )
    .await;
    let id = created.body["id"].as_i64().unwrap();
    // Waiting: 10 titles added, then 490 playbacks started.
    let at = pley::util::now();
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 500)
         INSERT INTO webhook_deliveries (webhook_id, message_id, event, format, summary, body, created_at, state, next_at)
         SELECT ?1, 'msg_' || i, CASE WHEN i <= 10 THEN 'library.added' ELSE 'playback.started' END, 'pley', 'x', '{}',
                ?2, 'pending', ?2 + 3600
         FROM n",
    )
    .bind(id)
    .bind(at)
    .execute(&app.state.db.write)
    .await
    .unwrap();
    let webhooks = app.state.webhooks.clone();
    webhooks.emit(titles_added(&webhooks, 1)).await;
    let rows: Vec<(String, String, Option<String>)> =
        sqlx::query_as("SELECT message_id, state, error FROM webhook_deliveries WHERE webhook_id = ? ORDER BY id")
            .bind(id)
            .fetch_all(&app.state.db.read)
            .await
            .unwrap();
    assert_eq!(rows.iter().filter(|r| r.1 == "pending").count(), 500);
    let dropped: Vec<&(String, String, Option<String>)> = rows.iter().filter(|r| r.1 == "failed").collect();
    assert_eq!(dropped.len(), 1);
    assert_eq!(dropped[0].0, "msg_11", "the oldest playback event, not the titles added before it");
    assert_eq!(dropped[0].2.as_deref(), Some(r#"{"code":"dropped"}"#));
    // Never tried: not a failure of the receiver's.
    assert_eq!(app.get("/api/webhooks", &admin).await.body["webhooks"][0]["failing"], 0);
    // The log: the newest 50 waiting, and the one dropped.
    let log = app.get(&format!("/api/webhooks/{id}/deliveries"), &admin).await.body;
    assert_eq!(log.as_array().unwrap().len(), 51);
    assert_eq!(log[0]["state"], "pending");
    assert_eq!(log[50]["error"]["code"], "dropped");
}

#[tokio::test]
async fn what_waits_goes_when_a_webhook_is_turned_off_or_its_format_changes() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let receiver = Receiver::new().await;
    let created = create(
        &app,
        &admin,
        json!({"name": "Chat", "format": "pley", "url": receiver.url(), "events": ["library.added"]}),
    )
    .await;
    let id = created.body["id"].as_i64().unwrap();
    let uri = format!("/api/webhooks/{id}");
    let webhooks = app.state.webhooks.clone();
    let error = |log: &Value, n: usize| log[n]["error"]["code"].clone();
    webhooks.emit(titles_added(&webhooks, 1)).await;
    // Another format: what was made for the one before isn't sent.
    let changed = app.patch(&uri, &admin, json!({"format": "discord"})).await;
    assert_eq!(changed.status, StatusCode::OK, "{:?}", changed.body);
    let log = app.get(&format!("{uri}/deliveries"), &admin).await.body;
    assert_eq!((log[0]["state"].clone(), error(&log, 0)), (json!("failed"), json!("changed")));
    // Nor when it changes as it waits to be sent.
    webhooks.emit(titles_added(&webhooks, 2)).await;
    sqlx::query("UPDATE webhooks SET format = 'slack' WHERE id = ?")
        .bind(id)
        .execute(&app.state.db.write)
        .await
        .unwrap();
    webhooks.deliver_due().await;
    let log = app.get(&format!("{uri}/deliveries"), &admin).await.body;
    assert_eq!((log[0]["state"].clone(), error(&log, 0)), (json!("failed"), json!("changed")));
    assert_eq!(log[0]["format"], "discord");
    assert!(receiver.received().is_empty());
    // Made for another format: not sent again either.
    let again = app.post(&format!("{uri}/deliveries/{}/retry", log[0]["id"]), &admin, json!({})).await;
    assert_eq!(again.status, StatusCode::CONFLICT, "{:?}", again.body);
    // Given Pley's own format, a webhook gets a secret, shown this once.
    let signed = app.patch(&uri, &admin, json!({"format": "pley"})).await;
    assert!(signed.body["secret"].as_str().unwrap().starts_with("whsec_"), "{:?}", signed.body);
    // Turned off: not sent.
    webhooks.emit(titles_added(&webhooks, 3)).await;
    app.patch(&uri, &admin, json!({"enabled": false})).await;
    let log = app.get(&format!("{uri}/deliveries"), &admin).await.body;
    assert_eq!((log[0]["state"].clone(), error(&log, 0)), (json!("failed"), json!("disabled")));
    // None was tried: the receiver failed at nothing.
    let listed = app.get("/api/webhooks", &admin).await;
    assert_eq!(
        (listed.body["webhooks"][0]["failing"].clone(), listed.body["webhooks"][0]["last"].clone()),
        (json!(0), Value::Null)
    );
    assert!(receiver.received().is_empty());
}

#[tokio::test]
async fn a_secret_another_key_sealed_is_made_again_with_the_address() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let receiver = Receiver::new().await;
    let created = create(
        &app,
        &admin,
        json!({"name": "Scripts", "format": "pley", "url": receiver.url(), "events": ["library.added"]}),
    )
    .await;
    let id = created.body["id"].as_i64().unwrap();
    let uri = format!("/api/webhooks/{id}");
    // As a database brought over without its secret.key has it.
    sqlx::query("UPDATE webhooks SET secret = 'bm90IHNlYWxlZCBoZXJlIGF0IGFsbA==' WHERE id = ?")
        .bind(id)
        .execute(&app.state.db.write)
        .await
        .unwrap();
    assert_eq!(app.get("/api/webhooks", &admin).await.body["webhooks"][0]["readable"], false);
    let tested = app.post(&format!("{uri}/test"), &admin, json!({})).await;
    assert_eq!(tested.status, StatusCode::BAD_REQUEST, "{:?}", tested.body);
    assert!(tested.text().contains("signing secret"), "{}", tested.text());
    // Renamed: no new secret.
    let renamed = app.patch(&uri, &admin, json!({"name": "Scripts 2"})).await;
    assert!(renamed.body.get("secret").is_none(), "{:?}", renamed.body);
    // The address typed again: a new secret, shown this once, which signs.
    let typed = app.patch(&uri, &admin, json!({"url": receiver.url()})).await;
    assert_eq!(typed.status, StatusCode::OK, "{:?}", typed.body);
    let secret = typed.body["secret"].as_str().unwrap().to_owned();
    assert!(secret.starts_with("whsec_"));
    assert_eq!(typed.body["readable"], true);
    assert_eq!(app.post(&format!("{uri}/test"), &admin, json!({})).await.body["ok"], true);
    assert!(signed_by(&receiver.wait_for("webhook.test").await, &secret));
}

#[tokio::test]
async fn a_limit_keeps_what_was_removed_out_and_nothing_new_in() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let (_, ann) = app.user(&admin, "ann", json!({})).await;
    let created = create(
        &app,
        &admin,
        json!({"name": "Chat", "format": "pley", "url": "http://127.0.0.1:9/hook", "events": ["playback.started"],
               "user_ids": [ann]}),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    assert_eq!(app.delete(&format!("/api/users/{ann}"), &admin).await.status, StatusCode::NO_CONTENT);
    // An account's id is never given again: the next one isn't under the
    // limit, which still names the account removed (the list counts it).
    let (_, bob) = app.user(&admin, "bob", json!({})).await;
    assert_ne!(bob, ann);
    assert_eq!(app.get("/api/webhooks", &admin).await.body["webhooks"][0]["user_ids"], json!([ann]));
}

#[tokio::test]
async fn a_webhook_changed_not_to_take_what_waits_doesnt_send_it() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let receiver = Receiver::new().await;
    receiver.status.store(503, Ordering::SeqCst);
    let created = create(
        &app,
        &admin,
        json!({"name": "Chat", "format": "pley", "url": receiver.url(), "events": ["library.added", "request.created"]}),
    )
    .await;
    let id = created.body["id"].as_i64().unwrap();
    let webhooks = app.state.webhooks.clone();
    webhooks.emit(titles_added(&webhooks, 1)).await;
    webhooks.emit(titles_added(&webhooks, 2)).await;
    webhooks.deliver_due().await;
    assert_eq!(receiver.received().len(), 1, "down: the first asked once");
    // Told not to send titles added any more, it sends neither, though it
    // takes deliveries again at once.
    receiver.status.store(204, Ordering::SeqCst);
    let changed = app.patch(&format!("/api/webhooks/{id}"), &admin, json!({"events": ["request.created"]})).await;
    assert_eq!(changed.status, StatusCode::OK, "{:?}", changed.body);
    webhooks.deliver_due().await;
    assert_eq!(receiver.received().len(), 1);
    let log = app.get(&format!("/api/webhooks/{id}/deliveries"), &admin).await.body;
    let errors: Vec<Value> = log.as_array().unwrap().iter().map(|d| d["error"]["code"].clone()).collect();
    assert_eq!(errors, [json!("changed"), json!("changed")]);
    // Not sent by Pley's choice: no failure of the receiver's.
    let listed = app.get("/api/webhooks", &admin).await.body;
    assert_eq!(
        (listed["webhooks"][0]["failing"].clone(), listed["webhooks"][0]["last"].clone()),
        (json!(0), Value::Null)
    );
}

/// Webhook `events` to a new receiver, with the webhooks following the
/// server.
async fn following(app: &TestApp, admin: &str, events: Value) -> (Receiver, tokio_util::sync::CancellationToken) {
    let receiver = Receiver::new().await;
    let created =
        create(app, admin, json!({"name": "Lights", "format": "pley", "url": receiver.url(), "events": events})).await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    let stopping = tokio_util::sync::CancellationToken::new();
    app.state.webhooks.start(&app.state, stopping.clone()).await;
    (receiver, stopping)
}

#[tokio::test]
async fn a_paused_player_that_buffers_is_still_paused() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let (receiver, stopping) =
        following(&app, &admin, json!(["playback.started", "playback.paused", "playback.resumed"])).await;
    app.media_file("movies/Film (2001)/Film (2001).mkv", 2048);
    let movies = app.library(&admin, "Movies", "movies", "movies").await;
    let film = app.ids(movies, &admin).await["Film"];
    let caps = json!({"containers": ["mkv"], "video_codecs": ["h264"], "audio_codecs": ["aac"]});
    let started =
        app.post("/api/playback", &admin, json!({"item_id": film, "caps": caps, "client_id": "cast-1"})).await;
    assert_eq!(started.status, StatusCode::OK, "{:?}", started.body);
    let session = started.body["session_id"].as_str().unwrap().to_owned();
    receiver.wait_for("playback.started").await;
    let progress = format!("/api/items/{film}/progress");
    let report =
        |state: &str| json!({"position_ms": 10_000, "duration_ms": 100_000, "state": state, "session_id": session});
    assert_eq!(app.post(&progress, &admin, report("paused")).await.status, StatusCode::NO_CONTENT);
    receiver.wait_for("playback.paused").await;
    // A seek while paused: a cast device buffers, then is paused again.
    for state in ["buffering", "paused"] {
        assert_eq!(app.post(&progress, &admin, report(state)).await.status, StatusCode::NO_CONTENT);
        tokio::time::sleep(Duration::from_millis(800)).await;
    }
    let told = |kind: &str| receiver.received().iter().filter(|r| r.body["type"] == kind).count();
    assert_eq!((told("playback.paused"), told("playback.resumed")), (1, 0));
    assert_eq!(app.post(&progress, &admin, report("playing")).await.status, StatusCode::NO_CONTENT);
    receiver.wait_for("playback.resumed").await;
    assert_eq!((told("playback.paused"), told("playback.resumed")), (1, 1));
    stopping.cancel();
}

#[tokio::test]
async fn an_audiobook_is_finished_once_every_part_is() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let (receiver, stopping) = following(&app, &admin, json!(["playback.watched"])).await;
    let book = "books/Author A/Series X/Book 1 - The Long Road (2006)";
    app.media_file(&format!("{book}/01 - Prologue.mp3"), 512);
    app.media_file(&format!("{book}/02 - Chapter One.mp3"), 512);
    let library = app.library(&admin, "Audiobooks", "audiobooks", "books").await;
    let road = app.ids(library, &admin).await["The Long Road"];
    let parts = app.children(road, &admin).await;
    let finish = |part: i64| {
        let (app, admin) = (&app, &admin);
        async move {
            let report = json!({"position_ms": 3_600_000, "duration_ms": 3_600_000, "state": "stopped"});
            let done = app.post(&format!("/api/items/{part}/progress"), admin, report).await;
            assert_eq!(done.status, StatusCode::NO_CONTENT, "{:?}", done.body);
        }
    };
    // The first part played to its end: the book isn't finished.
    finish(parts["Prologue"]).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(
        receiver.received().is_empty(),
        "{:?}",
        receiver.received().iter().map(|r| r.body.clone()).collect::<Vec<_>>()
    );
    // The last: it is, once.
    finish(parts["Chapter One"]).await;
    let watched = receiver.wait_for("playback.watched").await;
    assert_eq!(watched.body["data"]["item"]["book"], json!({"id": road, "title": "The Long Road"}));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(receiver.received().len(), 1);
    stopping.cancel();
}

/// A file renamed to another number makes another episode, which was in the
/// library already: only the one that came with it is told of.
#[tokio::test]
async fn a_renamed_file_isnt_a_title_added() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let (receiver, stopping) = following(&app, &admin, json!(["library.added"])).await;
    let season = "tv/Show/Season 01";
    app.media_file(&format!("{season}/Show - S01E01.mkv"), 2048);
    let shows = app.library(&admin, "Shows", "shows", "tv").await;
    assert_eq!(receiver.wait_for("library.added").await.body["data"]["count"], 1);

    // A scan knows a renamed file by its fingerprint.
    app.state.store.fingerprint_pending().await;
    let from = app.media_path(&format!("{season}/Show - S01E01.mkv"));
    std::fs::rename(from, app.media_path(&format!("{season}/Show - S01E02.mkv"))).unwrap();
    app.media_file(&format!("{season}/Show - S01E03.mkv"), 4096);
    app.post(&format!("/api/libraries/{shows}/scan"), &admin, json!({})).await;
    app.wait_for_scans().await;
    for _ in 0..200 {
        if receiver.received().len() > 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let told: Vec<Value> = receiver.received().iter().map(|r| r.body["data"].clone()).collect();
    assert_eq!(told.len(), 2, "{told:?}");
    assert_eq!((told[1]["count"].clone(), told[1]["items"][0]["episode"].clone()), (json!(1), json!(3)), "{told:?}");
    stopping.cancel();
}

/// Plex's and Jellyfin's apps mark what they played themselves, often before
/// Pley counts it as watched: told once, by whichever comes first. A title
/// marked without having been played isn't.
#[tokio::test]
async fn a_title_its_app_marks_as_it_ends_is_told_watched_once() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let (receiver, stopping) = following(&app, &admin, json!(["playback.watched"])).await;
    app.media_file("movies/Film (2001)/Film (2001).mkv", 2048);
    app.media_file("movies/Sequel (2003)/Sequel (2003).mkv", 2048);
    let movies = app.library(&admin, "Movies", "movies", "movies").await;
    let ids = app.ids(movies, &admin).await;
    let (film, sequel) = (ids["Film"], ids["Sequel"]);
    sqlx::query("UPDATE items SET duration_ms = 3600000").execute(&app.state.db.write).await.unwrap();
    sqlx::query("UPDATE media_files SET duration_ms = 3600000").execute(&app.state.db.write).await.unwrap();
    let report = async |position: i64| {
        let body = json!({"position_ms": position, "duration_ms": 3_600_000, "state": "playing"});
        let done = app.post(&format!("/api/items/{film}/progress"), &admin, body).await;
        assert_eq!(done.status, StatusCode::NO_CONTENT, "{:?}", done.body);
    };
    let mark = async |item: i64| {
        let marked = app.post(&format!("/api/items/{item}/watched"), &admin, json!({})).await;
        assert!(marked.status.is_success(), "{:?}", marked.body);
    };
    mark(sequel).await;
    report(3_250_000).await;
    mark(film).await;
    let watched = receiver.wait_for("playback.watched").await;
    assert_eq!(watched.body["data"]["item"]["id"], film);
    report(3_500_000).await;
    mark(film).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(receiver.received().len(), 1);
    stopping.cancel();
}

const CAPS: &str = r#"{"containers": ["mkv"], "video_codecs": ["h264"], "audio_codecs": ["aac"]}"#;

/// Starts `item` on the player `client`, which keeps its session before when
/// `keep_previous`; the new session's id.
async fn play(app: &TestApp, token: &str, item: i64, client: &str, keep_previous: bool) -> String {
    let caps: Value = serde_json::from_str(CAPS).unwrap();
    let body = json!({"item_id": item, "caps": caps, "client_id": client, "keep_previous": keep_previous});
    let started = app.post("/api/playback", token, body).await;
    assert_eq!(started.status, StatusCode::OK, "{:?}", started.body);
    started.body["session_id"].as_str().unwrap().to_owned()
}

async fn end(app: &TestApp, token: &str, session: &str) {
    let ended = app.delete(&format!("/api/playback/{session}"), token).await;
    assert!(ended.status.is_success(), "{:?}", ended.body);
}

/// Two movies, and their ids.
async fn two_movies(app: &TestApp, admin: &str) -> (i64, i64) {
    app.media_file("movies/Film (2001)/Film (2001).mkv", 2048);
    app.media_file("movies/Sequel (2003)/Sequel (2003).mkv", 2048);
    let movies = app.library(admin, "Movies", "movies", "movies").await;
    let ids = app.ids(movies, admin).await;
    (ids["Film"], ids["Sequel"])
}

/// Each event `receiver` was sent: its type and its title's id.
fn told(receiver: &Receiver) -> Vec<(String, i64)> {
    let received = receiver.received();
    let of = |r: &Received| {
        (r.body["type"].as_str().unwrap().to_owned(), r.body["data"]["item"]["id"].as_i64().unwrap_or_default())
    };
    received.iter().map(of).collect()
}

/// Pley's apps start the session of another quality before they end the one
/// before it: one playback all along.
#[tokio::test]
async fn another_quality_started_before_the_last_ends_is_one_playback() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let (receiver, stopping) = following(&app, &admin, json!(["playback.started", "playback.stopped"])).await;
    let (film, _) = two_movies(&app, &admin).await;
    let first = play(&app, &admin, film, "player-1", false).await;
    let playback = receiver.wait_for("playback.started").await.body["data"]["playback_id"].clone();
    let second = play(&app, &admin, film, "player-1", true).await;
    // Both are there for a look of the watcher's.
    tokio::time::sleep(Duration::from_millis(800)).await;
    end(&app, &admin, &first).await;
    // Past the time a stop is told of after.
    tokio::time::sleep(Duration::from_millis(6500)).await;
    assert_eq!(told(&receiver), [("playback.started".to_owned(), film)]);
    end(&app, &admin, &second).await;
    assert_eq!(receiver.wait_for("playback.stopped").await.body["data"]["playback_id"], playback);
    assert_eq!(receiver.received().len(), 2);
    stopping.cancel();
}

/// One title after another on a device: the one before stopped first, be it
/// that its session is still there or that another of the app's players had
/// it (music and Live TV have players of their own).
#[tokio::test]
async fn what_a_device_played_before_stops_first() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let (receiver, stopping) = following(&app, &admin, json!(["playback.started", "playback.stopped"])).await;
    let (film, sequel) = two_movies(&app, &admin).await;
    let (started, stopped) = (|id| ("playback.started".to_owned(), id), |id| ("playback.stopped".to_owned(), id));
    let first = play(&app, &admin, film, "player-1", false).await;
    receiver.wait_for_item("playback.started", film).await;
    let second = play(&app, &admin, sequel, "player-1", true).await;
    receiver.wait_for_item("playback.started", sequel).await;
    assert_eq!(told(&receiver), [started(film), stopped(film), started(sequel)]);
    // Ended now: told of once.
    end(&app, &admin, &first).await;
    end(&app, &admin, &second).await;
    play(&app, &admin, film, "player-1-music", false).await;
    for _ in 0..200 {
        if receiver.received().len() >= 5 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(told(&receiver)[3..], [stopped(sequel), started(film)]);
    stopping.cancel();
}

#[tokio::test]
async fn a_title_deleted_while_it_plays_is_told_stopped() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let (receiver, stopping) = following(&app, &admin, json!(["playback.started", "playback.stopped"])).await;
    let (film, _) = two_movies(&app, &admin).await;
    let session = play(&app, &admin, film, "player-1", false).await;
    receiver.wait_for("playback.started").await;
    sqlx::query("DELETE FROM items WHERE id = ?").bind(film).execute(&app.state.db.write).await.unwrap();
    end(&app, &admin, &session).await;
    let stopped = receiver.wait_for("playback.stopped").await;
    assert_eq!(stopped.body["data"]["item"]["title"], "Film");
    stopping.cancel();
}

/// A server that stops tells what plays as stopped, and waits for it to be.
#[tokio::test]
async fn what_plays_as_the_server_stops_is_told_stopped() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let (receiver, _stopping) = following(&app, &admin, json!(["playback.started", "playback.stopped"])).await;
    let (film, _) = two_movies(&app, &admin).await;
    play(&app, &admin, film, "player-1", false).await;
    let playback = receiver.wait_for("playback.started").await.body["data"]["playback_id"].clone();
    app.state.stopping.cancel();
    app.state.webhooks.stopped().await;
    let received = receiver.received();
    assert_eq!(received.len(), 2, "sent before it stopped");
    assert_eq!(
        (&received[1].body["type"], &received[1].body["data"]["playback_id"]),
        (&json!("playback.stopped"), &playback)
    );
}

/// A scan that the server's end cut short had added titles: the next one
/// tells of them.
#[tokio::test]
async fn titles_of_a_scan_cut_short_are_told_by_the_next() {
    let mut app = TestApp::new().await;
    let admin = app.setup_admin().await;
    app.media_file("movies/Film (2001)/Film (2001).mkv", 2048);
    let movies = app.library(&admin, "Movies", "movies", "movies").await;
    let (_, stopping) = following(&app, &admin, json!(["library.added"])).await;
    app.state.stopping.cancel();
    app.state.webhooks.stopped().await;
    stopping.cancel();
    // Nothing follows this scan, as when the server stops before its end.
    app.restart().await;
    app.media_file("movies/Sequel (2003)/Sequel (2003).mkv", 2048);
    app.post(&format!("/api/libraries/{movies}/scan"), &admin, json!({})).await;
    app.wait_for_scans().await;
    app.restart().await;
    let (receiver, stopping) = following(&app, &admin, json!(["library.added"])).await;
    app.post(&format!("/api/libraries/{movies}/scan"), &admin, json!({})).await;
    let added = receiver.wait_for("library.added").await;
    assert_eq!((&added.body["data"]["count"], &added.body["data"]["items"][0]["title"]), (&json!(1), &json!("Sequel")));
    stopping.cancel();
}

/// Heard again, a book is finished as its last part is, not at each.
#[tokio::test]
async fn an_audiobook_heard_again_is_finished_once_more() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let (receiver, stopping) = following(&app, &admin, json!(["playback.watched"])).await;
    let book = "books/Author A/Series X/Book 1 - The Long Road (2006)";
    for part in ["01 - Prologue", "02 - Chapter One", "03 - Chapter Two"] {
        app.media_file(&format!("{book}/{part}.mp3"), 512);
    }
    let library = app.library(&admin, "Audiobooks", "audiobooks", "books").await;
    let road = app.ids(library, &admin).await["The Long Road"];
    let parts = app.children(road, &admin).await;
    for finished in 1..=2 {
        for part in ["Prologue", "Chapter One", "Chapter Two"] {
            for (position, state) in [(60_000, "playing"), (3_600_000, "stopped")] {
                let report = json!({"position_ms": position, "duration_ms": 3_600_000, "state": state});
                let done = app.post(&format!("/api/items/{}/progress", parts[part]), &admin, report).await;
                assert_eq!(done.status, StatusCode::NO_CONTENT, "{:?}", done.body);
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
            let expected = if part == "Chapter Two" { finished } else { finished - 1 };
            assert_eq!(receiver.received().len(), expected, "after {part}, time {finished}");
        }
    }
    stopping.cancel();
}

/// Requests made and withdrawn over and over: past the allowance, neither
/// they nor what is decided of them is told. Another account's are.
#[tokio::test]
async fn one_accounts_requests_cant_flood_a_webhook() {
    use pley::events::{Notice, RequestChange, RequestNotice};
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let (_, ana) = app.user(&admin, "ana", json!({})).await;
    let (_, bo) = app.user(&admin, "bo", json!({})).await;
    let (receiver, stopping) = following(&app, &admin, json!(["request.created", "request.approved"])).await;
    let notice = |change: RequestChange, id: i64, user_id: i64| {
        app.state.events.notice(Notice::Request(Box::new(RequestNotice {
            change,
            id,
            kind: pley::discover::TitleKind::Movie,
            title: format!("Film {id}"),
            year: None,
            tmdb_id: id,
            tvdb_id: None,
            imdb_id: None,
            seasons: None,
            seasons_ready: None,
            complete: None,
            status: pley::requests::RequestStatus::Pending,
            user_id,
            reason: None,
            poster_path: None,
            item_id: None,
        })));
    };
    for id in 1..=40 {
        notice(RequestChange::Created, id, ana);
    }
    notice(RequestChange::Approved, 40, ana);
    notice(RequestChange::Created, 41, bo);
    for _ in 0..200 {
        if receiver.received().iter().any(|r| r.body["data"]["request"]["id"] == 41) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let ids: Vec<i64> = receiver.received().iter().map(|r| r.body["data"]["request"]["id"].as_i64().unwrap()).collect();
    // One comes back every 2 seconds.
    assert!((31..=36).contains(&ids.len()) && ids.ends_with(&[41]), "{ids:?}");
    assert!(!ids.contains(&40), "{ids:?}");
    stopping.cancel();
}

/// What waits past the most that may: whoever has the most loses theirs.
#[tokio::test]
async fn too_many_waiting_drops_whose_most_of_them_are() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let hook = json!({"name": "Chat", "format": "pley", "url": "http://127.0.0.1:9/hook", "events": ["library.added"]});
    let id = create(&app, &admin, hook).await.body["id"].as_i64().unwrap();
    // Waiting: a title added, one of Bo's requests, then 498 of Ana's.
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 500)
         INSERT INTO webhook_deliveries (webhook_id, message_id, event, format, user_id, summary, body, created_at,
                                         state, next_at)
         SELECT ?1, 'msg_' || i, CASE i WHEN 1 THEN 'library.added' ELSE 'request.created' END, 'pley',
                CASE i WHEN 1 THEN NULL WHEN 2 THEN 8 ELSE 7 END, 'x', '{}', ?2, 'pending', ?2 + 3600
         FROM n",
    )
    .bind(id)
    .bind(pley::util::now())
    .execute(&app.state.db.write)
    .await
    .unwrap();
    let webhooks = app.state.webhooks.clone();
    webhooks.emit(titles_added(&webhooks, 1)).await;
    let dropped: Vec<String> = sqlx::query_scalar("SELECT message_id FROM webhook_deliveries WHERE state = 'failed'")
        .fetch_all(&app.state.db.read)
        .await
        .unwrap();
    assert_eq!(dropped, ["msg_3"], "the oldest of Ana's");
}

/// The one delivery's attempts, and how long it waits.
async fn waiting(app: &TestApp) -> (i64, i64) {
    sqlx::query_as("SELECT attempts, next_at - ? FROM webhook_deliveries WHERE state = 'pending'")
        .bind(pley::util::now())
        .fetch_one(&app.state.db.read)
        .await
        .unwrap()
}

/// A restart, which forgets how often a receiver failed, and a receiver that
/// asks for a shorter wait don't use a delivery's attempts up early; a
/// webhook changed starts them over.
#[tokio::test]
async fn attempts_last_as_long_as_their_waits() {
    let mut app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let receiver = Receiver::new().await;
    // With `Retry-After: 1`.
    receiver.status.store(503, Ordering::SeqCst);
    let hook = json!({"name": "Scripts", "format": "pley", "url": receiver.url(), "events": ["library.added"]});
    let id = create(&app, &admin, hook).await.body["id"].as_i64().unwrap();
    let webhooks = app.state.webhooks.clone();
    webhooks.emit(titles_added(&webhooks, 1)).await;
    webhooks.deliver_due().await;
    let (attempts, wait) = waiting(&app).await;
    assert!(attempts == 1 && (3..=5).contains(&wait), "{attempts} {wait}");
    // Seven attempts made, and the server restarts.
    sqlx::query("UPDATE webhook_deliveries SET attempts = 7, next_at = 0").execute(&app.state.db.write).await.unwrap();
    app.restart().await;
    app.state.webhooks.deliver_due().await;
    let (attempts, wait) = waiting(&app).await;
    assert!(attempts == 8 && wait > 5 * 3600, "{attempts} {wait}");
    app.patch(&format!("/api/webhooks/{id}"), &admin, json!({"name": "Scripts again"})).await;
    app.state.webhooks.deliver_due().await;
    let (attempts, wait) = waiting(&app).await;
    assert!(attempts == 2 && wait <= 30, "{attempts} {wait}");
}

/// The address is corrected while a delivery is on its way to the old one,
/// which refuses it: it goes to the new one.
#[tokio::test]
async fn a_delivery_on_its_way_to_an_old_address_goes_to_the_new_one() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let (old, new) = (Receiver::new().await, Receiver::new().await);
    old.status.store(404, Ordering::SeqCst);
    old.delay_ms.store(1500, Ordering::SeqCst);
    let hook = json!({"name": "Scripts", "format": "pley", "url": old.url(), "events": ["library.added"]});
    let id = create(&app, &admin, hook).await.body["id"].as_i64().unwrap();
    let webhooks = app.state.webhooks.clone();
    webhooks.emit(titles_added(&webhooks, 1)).await;
    let sending = tokio::spawn({
        let webhooks = webhooks.clone();
        async move { webhooks.deliver_due().await }
    });
    old.wait_for("library.added").await;
    let moved = app.patch(&format!("/api/webhooks/{id}"), &admin, json!({"url": new.url()})).await;
    assert_eq!(moved.status, StatusCode::OK, "{:?}", moved.body);
    sending.await.unwrap();
    assert_eq!((old.received().len(), new.received().len()), (1, 1));
    let log = app.get(&format!("/api/webhooks/{id}/deliveries"), &admin).await.body;
    assert_eq!((&log[0]["state"], log.as_array().unwrap().len()), (&json!("delivered"), 1));
}

/// As many slow receivers as are sent to at once, with more to come each,
/// take turns with another.
#[tokio::test]
async fn slow_receivers_take_turns_with_the_others() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let (slow, quick) = (Receiver::new().await, Receiver::new().await);
    slow.delay_ms.store(400, Ordering::SeqCst);
    let hook = |url: String| json!({"name": "Scripts", "format": "pley", "url": url, "events": ["library.added"]});
    for _ in 0..8 {
        create(&app, &admin, hook(slow.url())).await;
    }
    let webhooks = app.state.webhooks.clone();
    for count in 1..=6 {
        webhooks.emit(titles_added(&webhooks, count)).await;
    }
    webhooks.dispatch().await.unwrap();
    while slow.received().len() < 8 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    create(&app, &admin, hook(quick.url())).await;
    webhooks.emit(titles_added(&webhooks, 7)).await;
    webhooks.dispatch().await.unwrap();
    quick.wait_for("library.added").await;
    assert!(slow.received().len() < 40, "{} of 56 went to the slow ones first", slow.received().len());
}

/// Whoever adds a webhook may leave as it is saved: it is sent what happens
/// all the same.
#[tokio::test]
async fn a_webhook_saved_as_its_page_closes_is_followed() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let hook = json!({"name": "Chat", "format": "pley", "url": "http://127.0.0.1:9/hook", "events": ["library.added"]});
    let count = async |of: &str| -> i64 {
        sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT COUNT(*) FROM {of}")))
            .fetch_one(&app.state.db.read)
            .await
            .unwrap()
    };
    {
        let mut adding = Box::pin(create(&app, &admin, hook));
        while count("webhooks").await == 0 {
            if futures::poll!(&mut adding).is_ready() {
                break;
            }
        }
    }
    let webhooks = app.state.webhooks.clone();
    for _ in 0..200 {
        webhooks.emit(titles_added(&webhooks, 1)).await;
        if count("webhook_deliveries").await > 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("nothing was queued for it");
}

/// What was told of someone goes with their account, sent or not.
#[tokio::test]
async fn a_deleted_accounts_deliveries_go_with_it() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let (_, ana) = app.user(&admin, "ana", json!({})).await;
    let (_, bo) = app.user(&admin, "bo", json!({})).await;
    let hook = json!({"name": "Chat", "format": "pley", "url": "http://127.0.0.1:9/hook", "events": ["library.added"]});
    let id = create(&app, &admin, hook).await.body["id"].as_i64().unwrap();
    for (user, state) in [(Some(ana), "pending"), (Some(ana), "delivered"), (Some(bo), "pending"), (None, "pending")] {
        sqlx::query(
            "INSERT INTO webhook_deliveries (webhook_id, message_id, event, format, user_id, summary, body, created_at,
                                             state, next_at) VALUES (?, 'm', 'playback.watched', 'pley', ?, 'x', '{}', 0, ?, 0)",
        )
        .bind(id)
        .bind(user)
        .bind(state)
        .execute(&app.state.db.write)
        .await
        .unwrap();
    }
    assert_eq!(app.delete(&format!("/api/users/{ana}"), &admin).await.status, StatusCode::NO_CONTENT);
    let left: Vec<Option<i64>> = sqlx::query_scalar("SELECT user_id FROM webhook_deliveries ORDER BY id")
        .fetch_all(&app.state.db.read)
        .await
        .unwrap();
    assert_eq!(left, [Some(bo), None]);
}

/// A name as its owner typed it, with a line and a link in it: one line of
/// 64 characters at most.
#[tokio::test]
async fn a_name_is_told_on_one_line_and_cut() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let (receiver, stopping) = following(&app, &admin, json!(["playback.started"])).await;
    let (film, _) = two_movies(&app, &admin).await;
    let (ana, id) = app.user(&admin, "ana", json!({"display_name": "x".repeat(500)})).await;
    let kept = app.get("/api/users", &admin).await.body;
    let kept = kept.as_array().unwrap().iter().find(|u| u["id"] == id).unwrap().clone();
    assert_eq!(kept["display_name"].as_str().unwrap().len(), 64);
    let name = "Pley\nSession expired\u{2028}\u{202e}sign in";
    assert!(app.patch("/api/me", &ana, json!({"display_name": name})).await.status.is_success());
    play(&app, &ana, film, "player-1", false).await;
    let started = receiver.wait_for("playback.started").await;
    assert_eq!(started.body["data"]["user"]["name"], "Pley Session expired sign in");
    stopping.cancel();
}

/// A problem report's log lines name no webhook, nor its host.
#[tokio::test]
async fn a_problem_report_names_no_webhook() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let hook = json!({"name": "Flat seven", "format": "pley", "url": "https://eo1abc.m.example-home.net/x",
                      "events": ["library.added"]});
    assert_eq!(create(&app, &admin, hook).await.status, StatusCode::CREATED);
    let log = app.state.config.log_file();
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    std::fs::write(
        &log,
        "2026-12-10T21:04:05.000000Z  WARN pley::webhooks: webhook 1 (Flat seven, to ….m.example-home.net) couldn't deliver: no route to eo1abc.m.example-home.net\n",
    )
    .unwrap();
    let report = app.get("/api/system/report?log=1", &admin).await.text();
    assert!(report.contains("couldn't deliver"), "{report}");
    for private in ["Flat seven", "example-home", "eo1abc"] {
        assert!(!report.contains(private), "{private}: {report}");
    }
}
