//! Watch Together (docs/API.md, "Watch Together"): who joins a room, whose
//! player does what in it, and what its members hear. How a room moves on
//! and waits is tested in src/rooms.rs.

use crate::common;

use axum::http::StatusCode;
use serde_json::{Value, json};

use common::{Reply, TestApp};

struct World {
    app: TestApp,
    admin: String,
    ann: String,
    ann_id: i64,
    ben: String,
    ben_id: i64,
    film: i64,
}

async fn world() -> World {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    app.media_file("movies/Film (2001)/Film (2001).mkv", 2048);
    let movies = app.library(&admin, "Movies", "movies", "movies").await;
    let film = app.ids(movies, &admin).await["Film"];
    sqlx::query("UPDATE items SET duration_ms = 3600000").execute(&app.state.db.write).await.unwrap();
    let (ann, ann_id) = app.user(&admin, "ann", json!({"display_name": "Ann Lee"})).await;
    let (ben, ben_id) = app.user(&admin, "ben", json!({})).await;
    World { app, admin, ann, ann_id, ben, ben_id, film }
}

impl World {
    async fn create(&self) -> Value {
        let body = json!({"item_id": self.film, "client_id": "ann-tab", "position_ms": 600_000, "playing": false});
        let made = self.app.post("/api/rooms", &self.ann, body).await;
        assert_eq!(made.status, StatusCode::OK, "{}", made.text());
        made.body
    }

    async fn join(&self, room: &Value, token: &str, client: &str) -> Reply {
        let uri = format!("/api/rooms/{}/join", room["code"].as_str().unwrap());
        self.app.post(&uri, token, json!({"client_id": client})).await
    }

    async fn act(&self, room: &Value, what: &str, token: &str, body: Value) -> Reply {
        let (code, member) = (room["code"].as_str().unwrap(), room["member_id"].as_str().unwrap());
        self.app.post(&format!("/api/rooms/{code}/members/{member}/{what}"), token, body).await
    }
}

/// The room events sent since `events` subscribed, with whom each is for.
fn room_events(events: &mut tokio::sync::broadcast::Receiver<pley::events::ServerEvent>) -> Vec<(i64, Value)> {
    let mut out = Vec::new();
    while let Ok(event) = events.try_recv() {
        let json = serde_json::to_value(&event).unwrap();
        if json["type"].as_str().unwrap().starts_with("room_") {
            out.push((event.user_id().expect("for one user"), json));
        }
    }
    out
}

#[tokio::test]
async fn friends_on_the_server_watch_together() {
    let w = world().await;
    let room = w.create().await;
    assert_eq!(room["item_id"], json!(w.film));
    assert_eq!(room["host_id"], room["member_id"]);
    assert_eq!(room["members"][0]["name"], json!("Ann Lee"), "as people see her");
    assert_eq!((&room["playing"], &room["position_ms"]), (&json!(false), &json!(600_000)));

    let mut events = w.app.state.events.subscribe();
    let joined = w.join(&room, &w.ben, "ben-tab").await;
    assert_eq!(joined.status, StatusCode::OK, "{}", joined.text());
    let bens = joined.body;
    assert_eq!(bens["host_id"], room["host_id"]);
    assert_eq!(bens["members"][1], json!({"id": bens["member_id"], "name": "ben", "state": "joining"}));
    let heard = room_events(&mut events);
    assert_eq!(heard.iter().map(|(user, _)| *user).collect::<Vec<_>>(), [w.ann_id, w.ben_id], "nobody else");
    assert_eq!(heard[0].1["type"], json!("room_changed"));
    assert_eq!(heard[0].1["members"].as_array().unwrap().len(), 2);

    let ready = json!({"state": "ready", "position_ms": 600_100, "revision": 0});
    let reported = w.act(&bens, "report", &w.ben, ready).await;
    assert_eq!(reported.status, StatusCode::OK, "{}", reported.text());
    assert_eq!(reported.body["members"][1]["state"], json!("ready"));
    room_events(&mut events);

    // The host seeks: both hear where to, and the room waits for both.
    let sought = w.act(&room, "command", &w.ann, json!({"command": "seek", "position_ms": 1_200_000})).await;
    assert_eq!(sought.status, StatusCode::OK, "{}", sought.text());
    assert_eq!((&sought.body["revision"], &sought.body["waiting"]), (&json!(1), &json!(true)));
    assert!(sought.body["at_ms"].as_i64() >= reported.body["at_ms"].as_i64(), "{}", sought.text());
    let state = json!({
        "type": "room_state", "code": room["code"], "playing": false, "waiting": true,
        "position_ms": 1_200_000, "revision": 1, "at_ms": sought.body["at_ms"],
    });
    let heard = room_events(&mut events);
    let states: Vec<_> = heard.iter().filter(|(_, e)| e["type"] == "room_state").collect();
    assert_eq!(states, [&(w.ann_id, state.clone()), &(w.ben_id, state)]);

    // Ann leaves: Ben is in charge, and the room ends with him.
    let uri = |view: &Value| {
        format!("/api/rooms/{}/members/{}", view["code"].as_str().unwrap(), view["member_id"].as_str().unwrap())
    };
    assert_eq!(w.app.delete(&uri(&room), &w.ann).await.status, StatusCode::NO_CONTENT);
    let played = w.act(&bens, "command", &w.ben, json!({"command": "play"})).await;
    assert_eq!(played.status, StatusCode::OK, "{}", played.text());
    assert_eq!(played.body["host_id"], bens["member_id"]);
    assert_eq!(w.app.delete(&uri(&bens), &w.ben).await.status, StatusCode::NO_CONTENT);
    assert_eq!(w.app.delete(&uri(&bens), &w.ben).await.status, StatusCode::NO_CONTENT, "again is no error");
    assert_eq!(w.join(&room, &w.ben, "ben-tab").await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_room_opens_only_to_those_who_may_play_its_title() {
    let w = world().await;
    let room = w.create().await;
    let (cat, cat_id) = w.app.user(&w.admin, "cat", json!({"all_libraries": false, "library_ids": []})).await;
    let refused = w.join(&room, &cat, "cat-tab").await;
    assert_eq!(refused.status, StatusCode::NOT_FOUND);
    let wrong = w.app.post("/api/rooms/ZZZZZZZZ/join", &cat, json!({"client_id": "cat-tab"})).await;
    assert_eq!((refused.status, &refused.body), (wrong.status, &wrong.body), "as a code that is no room's");
    let made = w.app.post("/api/rooms", &cat, json!({"item_id": w.film, "client_id": "cat-tab"})).await;
    assert_eq!(made.status, StatusCode::NOT_FOUND);

    // Someone whose libraries are taken away while they watch is out.
    let bens = w.join(&room, &w.ben, "ben-tab").await.body;
    let none = json!({"all_libraries": false, "library_ids": []});
    let changed = w.app.patch(&format!("/api/users/{}", w.ben_id), &w.admin, none).await;
    assert_eq!(changed.status, StatusCode::OK, "{}", changed.text());
    let ready = json!({"state": "ready", "position_ms": 600_000, "revision": 0});
    assert_eq!(w.act(&bens, "report", &w.ben, ready.clone()).await.status, StatusCode::NOT_FOUND);
    let now = w.act(&room, "report", &w.ann, ready).await.body;
    assert_eq!(now["members"].as_array().unwrap().len(), 1, "{now} {cat_id}");
}

#[tokio::test]
async fn members_act_for_their_own_player_alone() {
    let w = world().await;
    let room = w.create().await;
    let bens = w.join(&room, &w.ben, "ben-tab").await.body;
    let ready = json!({"state": "ready", "position_ms": 600_000, "revision": 0});
    // Ben, and an administrator, as Ann's player: her id is known to them.
    for token in [&w.ben, &w.admin] {
        assert_eq!(w.act(&room, "report", token, ready.clone()).await.status, StatusCode::NOT_FOUND);
        assert_eq!(w.act(&room, "command", token, json!({"command": "play"})).await.status, StatusCode::NOT_FOUND);
        let uri =
            format!("/api/rooms/{}/members/{}", room["code"].as_str().unwrap(), room["member_id"].as_str().unwrap());
        assert_eq!(w.app.delete(&uri, token).await.status, StatusCode::NO_CONTENT);
    }
    let still = w.act(&room, "report", &w.ann, ready).await.body;
    assert_eq!(still["host_id"], room["member_id"]);
    // Ben's own player isn't the host's.
    let refused = w.act(&bens, "command", &w.ben, json!({"command": "pause"})).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text());
}

#[tokio::test]
async fn what_a_player_sends_is_checked() {
    let w = world().await;
    let room = w.create().await;
    let bad = [
        ("command", json!({"command": "seek"})),
        ("command", json!({"command": "seek", "position_ms": -1})),
        ("command", json!({"command": "dance"})),
        ("report", json!({"state": "ready", "position_ms": 86_400_001_i64, "revision": 0})),
        ("report", json!({"state": "asleep", "position_ms": 0, "revision": 0})),
    ];
    for (what, body) in bad {
        let answer = w.act(&room, what, &w.ann, body.clone()).await;
        assert_eq!((answer.status, &answer.body["code"]), (StatusCode::BAD_REQUEST, &json!("bad_request")), "{body}");
    }
    for client in ["", &"x".repeat(129)] {
        assert_eq!(w.join(&room, &w.ben, client).await.status, StatusCode::BAD_REQUEST);
    }
    // A command held down is refused before it floods the members' streams.
    let mut last = StatusCode::OK;
    for _ in 0..40 {
        last = w.act(&room, "command", &w.ann, json!({"command": "play"})).await.status;
        if last != StatusCode::OK {
            break;
        }
    }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);
}
