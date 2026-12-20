//! Recording Live TV (docs/API.md, "Recordings"): programs and series
//! scheduled from a stand-in provider's guide, recorded into a library and
//! scanned there; conflicts, the tuners a recording holds, stopping,
//! restarts, free space, caps, and who sees and deletes what; recording
//! off until turned on, a recordings folder of its own, recordings kept so
//! many days, the most space they take, and room made for new ones.

use crate::common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::get;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use common::TestApp;

/// A program of the stand-in's guide.
#[derive(Clone, Default)]
struct Prog {
    /// `one`, `two` or `three`.
    channel: &'static str,
    /// From now, in seconds.
    start: i64,
    stop: i64,
    title: &'static str,
    subtitle: Option<&'static str>,
    /// XMLTV's `xmltv_ns`, `0.1.` for S01E02.
    numbers: Option<&'static str>,
    key: Option<&'static str>,
    new: bool,
}

#[derive(Default)]
struct Provider {
    open: AtomicUsize,
}

struct Open(Arc<Provider>);

impl Drop for Open {
    fn drop(&mut self) {
        self.0.open.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Unix seconds as XMLTV's `YYYYMMDDHHMMSS` (UTC).
fn xmltv_time(t: i64) -> String {
    let days = t.div_euclid(86_400);
    let secs = t.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}{m:02}{d:02}{:02}{:02}{:02} +0000", secs / 3600, secs % 3600 / 60, secs % 60)
}

fn guide(programs: &[Prog], at: i64) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<tv>\
         <channel id=\"one\"><display-name>One</display-name></channel>\
         <channel id=\"two\"><display-name>Two</display-name></channel>\
         <channel id=\"three\"><display-name>Three</display-name></channel>\n",
    );
    for p in programs {
        xml.push_str(&format!(
            "<programme channel=\"{}\" start=\"{}\" stop=\"{}\"><title>{}</title>",
            p.channel,
            xmltv_time(at + p.start),
            xmltv_time(at + p.stop),
            p.title
        ));
        if let Some(sub) = p.subtitle {
            xml.push_str(&format!("<sub-title>{sub}</sub-title>"));
        }
        if let Some(n) = p.numbers {
            xml.push_str(&format!("<episode-num system=\"xmltv_ns\">{n}</episode-num>"));
        }
        if let Some(k) = p.key {
            xml.push_str(&format!("<episode-num system=\"dd_progid\">{k}</episode-num>"));
        }
        if p.new {
            xml.push_str("<new/>");
        }
        xml.push_str("</programme>\n");
    }
    xml.push_str("</tv>");
    xml
}

/// The stand-in provider: three channels sending MPEG-TS packets for as
/// long as they are read, and a guide of `programs`.
async fn provider(programs: Vec<Prog>) -> (String, Arc<Provider>) {
    let counts = Arc::new(Provider::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let playlist = format!(
        "#EXTM3U url-tvg=\"{base}/guide.xml\"\n\
         #EXTINF:-1 tvg-id=\"one\" tvg-chno=\"1\",One\n{base}/live/1.ts\n\
         #EXTINF:-1 tvg-id=\"two\" tvg-chno=\"2\",Two\n{base}/live/2.ts\n\
         #EXTINF:-1 tvg-id=\"three\" tvg-chno=\"3\",Three\n{base}/live/3.ts\n"
    );
    let xml = guide(&programs, pley::util::now());
    let app = Router::new()
        .route("/list.m3u", get(move || async move { playlist }))
        .route("/guide.xml", get(move || async move { ([(header::CONTENT_TYPE, "application/xml")], xml) }))
        .route(
            "/live/{n}",
            get(|State(counts): State<Arc<Provider>>, Path(_n): Path<String>| async move {
                counts.open.fetch_add(1, Ordering::SeqCst);
                let guard = Open(counts.clone());
                let packets = futures::stream::unfold(guard, |guard| async move {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    let mut chunk = vec![0u8; 188 * 10];
                    for packet in chunk.chunks_mut(188) {
                        packet[0] = 0x47;
                        packet[1] = 0x1f;
                        packet[2] = 0xff;
                        packet[3] = 0x10;
                    }
                    Some((Ok::<_, std::io::Error>(bytes::Bytes::from(chunk)), guard))
                });
                ([(header::CONTENT_TYPE, "video/mp2t")], Body::from_stream(packets)).into_response()
            }),
        )
        .with_state(counts.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (base, counts)
}

/// A server with the provider as a source of `connections`, a TV library
/// for recordings (no free space asked for), and its recorder running.
struct Dvr {
    app: TestApp,
    admin: String,
    library: i64,
    /// Channels One, Two and Three.
    channels: [i64; 3],
    recorder: CancellationToken,
}

async fn dvr(programs: Vec<Prog>, connections: i64) -> (Dvr, Arc<Provider>) {
    let (base, provider) = provider(programs).await;
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let added = app
        .post(
            "/api/live/sources",
            &admin,
            json!({"name": "P", "kind": "m3u", "url": format!("{base}/list.m3u"), "max_connections": connections}),
        )
        .await;
    assert_eq!(added.status, StatusCode::CREATED, "{:?}", added.body);
    wait_until_read(&app, &admin).await;
    let library = app.library(&admin, "TV", "shows", "tv").await;
    let mut settings = app.get("/api/live/settings", &admin).await.body;
    assert_eq!(settings["recording_enabled"], false, "recording is off until turned on");
    settings["recording_enabled"] = json!(true);
    settings["recordings_tv_library"] = json!(library);
    settings["recordings_min_free_auto"] = json!(false);
    settings["recordings_min_free_gb"] = json!(0);
    let saved = app.put("/api/live/settings", &admin, settings).await;
    assert_eq!(saved.status, StatusCode::OK, "{:?}", saved.body);
    let listed = app.get("/api/live/channels", &admin).await.body;
    let id = |i: usize| listed[i]["id"].as_i64().unwrap();
    let channels = [id(0), id(1), id(2)];
    let recorder = app.state.stopping.child_token();
    app.state.live.start_recordings(recorder.clone());
    (Dvr { app, admin, library, channels, recorder }, provider)
}

async fn wait_until_read(app: &TestApp, admin: &str) {
    for _ in 0..100 {
        let sources = app.get("/api/live/sources", admin).await.body;
        if sources[0]["guide_at"].is_i64() && !sources[0]["refreshing"].as_bool().unwrap_or(true) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the source wasn't read");
}

/// The guide from `back` seconds ago for `hours`.
async fn guide_from(d: &Dvr, back: i64, hours: i64) -> Value {
    let at = pley::util::now();
    let guide = d.app.get(&format!("/api/live/guide?from={}&to={}", at - back, at + hours * 3600), &d.admin).await;
    assert_eq!(guide.status, StatusCode::OK, "{:?}", guide.body);
    guide.body
}

/// The guide's start of the first program on `channel` titled `title`.
async fn start_of(d: &Dvr, channel: i64, title: &str) -> i64 {
    let guide = guide_from(d, 600, 12).await;
    guide["programs"][channel.to_string()]
        .as_array()
        .unwrap_or_else(|| panic!("no programs for {channel}: {guide:?}"))
        .iter()
        .find(|p| p["title"] == title)
        .unwrap_or_else(|| panic!("no {title}"))["start"]
        .as_i64()
        .unwrap()
}

/// Polls `token`'s recordings until `done` says, for at most `secs`.
async fn wait_for(app: &TestApp, token: &str, secs: u64, done: impl Fn(&Value) -> bool) -> Value {
    let mut last = Value::Null;
    for _ in 0..secs * 10 {
        last = app.get("/api/live/recordings", token).await.body;
        if done(&last) {
            return last;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("not as expected in time: {last:#}");
}

fn find(list: &Value, id: i64) -> &Value {
    list.as_array().unwrap().iter().find(|r| r["id"] == id).unwrap_or(&Value::Null)
}

fn state_of(list: &Value, id: i64) -> &str {
    find(list, id)["state"].as_str().unwrap_or("")
}

async fn record(d: &Dvr, token: &str, channel: i64, start: i64) -> Value {
    let body = json!({"channel_id": channel, "start": start, "padding_before": 0, "padding_after": 0});
    let r = d.app.post("/api/live/recordings", token, body).await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    r.body
}

#[tokio::test]
async fn a_scheduled_recording_records_and_lands_in_the_library() {
    let soon = Prog {
        channel: "one",
        start: 8,
        stop: 12,
        title: "The Show",
        subtitle: Some("Pilot: Part 1"),
        numbers: Some("0.1."),
        ..Prog::default()
    };
    let (d, _) = dvr(vec![soon], 2).await;
    let start = start_of(&d, d.channels[0], "The Show").await;
    let made = record(&d, &d.admin, d.channels[0], start).await;
    assert_eq!((made["state"].as_str(), made["mine"].as_bool()), (Some("scheduled"), Some(true)), "{made}");
    let id = made["id"].as_i64().unwrap();
    // The guide marks it.
    let guide = guide_from(&d, 60, 1).await;
    assert_eq!(guide["programs"][d.channels[0].to_string()][0]["recording"], "scheduled");

    wait_for(&d.app, &d.admin, 20, |l| state_of(l, id) == "recording").await;
    let list = wait_for(&d.app, &d.admin, 20, |l| state_of(l, id) == "done").await;
    let done = find(&list, id);
    assert!(done["bytes"].as_i64().unwrap() > 188 * 10, "{done}");
    assert_eq!(done["reason"], Value::Null, "{done}");
    let file = d.app.media.path().join("tv/The Show/Season 01/The Show - S01E02 - Pilot Part 1.ts");
    let bytes = std::fs::read(&file).unwrap_or_else(|e| panic!("{file:?}: {e}"));
    assert!(bytes.len() as i64 == done["bytes"].as_i64().unwrap() && bytes[0] == 0x47);
    let work = d.app.media.path().join("tv/.pley-recordings");
    assert_eq!(std::fs::read_dir(&work).map_or(0, |d| d.count()), 0, "nothing is left in the work folder");
    // Scanned: it plays from the library.
    let list = wait_for(&d.app, &d.admin, 20, |l| find(l, id)["item_id"].is_i64()).await;
    assert!(find(&list, id)["item_id"].is_i64());
    d.app.wait_for_scans().await;
    let shows = d.app.ids(d.library, &d.admin).await;
    assert!(shows.contains_key("The Show"), "{shows:?}");
    d.recorder.cancel();
}

#[tokio::test]
async fn a_series_records_its_new_airings_once_each() {
    let at = |channel, start, key: Option<&'static str>, numbers, new| Prog {
        channel,
        start,
        stop: start + 1800,
        title: "Quiz Night",
        key,
        numbers,
        new,
        ..Prog::default()
    };
    let programs = vec![
        at("one", 3600, Some("EP00000001.0001"), Some("0.0."), true),
        // A rerun.
        at("one", 7200, Some("EP00000001.0002"), Some("0.1."), false),
        // The first again on another channel, and by its numbers alone.
        at("two", 3600 * 3, Some("EP00000001.0001"), Some("0.0."), true),
        at("two", 3600 * 4, None, Some("0.0."), true),
        at("one", 3600 * 5, Some("EP00000001.0003"), Some("0.2."), true),
        // Another title.
        Prog { title: "Other", ..at("three", 3600, None, None, true) },
    ];
    let (d, _) = dvr(programs, 2).await;
    let rule = d.app.post("/api/live/rules", &d.admin, json!({"title": "quiz night"})).await;
    assert_eq!(rule.status, StatusCode::CREATED, "{:?}", rule.body);
    assert_eq!(rule.body["new_only"], true, "new only by default");
    assert_eq!((rule.body["padding_before"].as_i64(), rule.body["padding_after"].as_i64()), (Some(60), Some(180)));
    wait_for(&d.app, &d.admin, 10, |l| l.as_array().unwrap().len() >= 2).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let list = d.app.get("/api/live/recordings", &d.admin).await.body;
    let got: Vec<(i64, Option<i64>)> =
        list.as_array().unwrap().iter().map(|r| (r["channel_id"].as_i64().unwrap(), r["episode"].as_i64())).collect();
    assert_eq!(got, [(d.channels[0], Some(1)), (d.channels[0], Some(3))], "{list:#}");
    assert!(list.as_array().unwrap().iter().all(|r| r["series"] == true && r["state"] == "scheduled"));
    // The guide marks the series' programs.
    let guide = guide_from(&d, 0, 12).await;
    let on_one = guide["programs"][d.channels[0].to_string()].as_array().unwrap();
    assert!(on_one.iter().all(|p| p["series_rule"] == true), "{on_one:?}");
    assert_eq!(on_one[0]["recording"], "scheduled");
    assert_eq!(on_one[1]["recording"], Value::Null, "a rerun");

    // An episode canceled stays canceled, at its other airings too; the
    // series' end cancels the rest.
    let first = list[0]["id"].as_i64().unwrap();
    assert_eq!(d.app.delete(&format!("/api/live/recordings/{first}"), &d.admin).await.status, StatusCode::NO_CONTENT);
    d.app.state.live.recordings_changed();
    tokio::time::sleep(Duration::from_millis(800)).await;
    let list = d.app.get("/api/live/recordings", &d.admin).await.body;
    assert_eq!(list.as_array().unwrap().len(), 1, "{list:#}");
    let rule_id = rule.body["id"].as_i64().unwrap();
    let rules = d.app.get("/api/live/rules", &d.admin).await.body;
    assert_eq!(rules[0]["scheduled"], 1, "{rules}");
    let changed = d.app.put(&format!("/api/live/rules/{rule_id}"), &d.admin, json!({"new_only": false})).await;
    assert_eq!(changed.body["new_only"], false);
    let list = wait_for(&d.app, &d.admin, 10, |l| l.as_array().unwrap().len() == 2).await;
    assert!(list.as_array().unwrap().iter().any(|r| r["episode"] == 2), "the rerun, now: {list:#}");
    assert_eq!(d.app.delete(&format!("/api/live/rules/{rule_id}"), &d.admin).await.status, StatusCode::NO_CONTENT);
    wait_for(&d.app, &d.admin, 10, |l| l.as_array().unwrap().is_empty()).await;
    // Asked for again, the series records what it did, the episode canceled aside.
    let again = d.app.post("/api/live/rules", &d.admin, json!({"title": "Quiz Night", "new_only": false})).await;
    assert_eq!(again.status, StatusCode::CREATED, "{:?}", again.body);
    let list = wait_for(&d.app, &d.admin, 10, |l| l.as_array().unwrap().len() == 2).await;
    let episodes: Vec<i64> = list.as_array().unwrap().iter().filter_map(|r| r["episode"].as_i64()).collect();
    assert_eq!(episodes, [2, 3], "{list:#}");
    d.recorder.cancel();
}

#[tokio::test]
async fn recordings_beyond_the_connections_are_conflicts() {
    let programs = vec![
        Prog { channel: "one", start: 3600, stop: 7200, title: "First", ..Prog::default() },
        Prog { channel: "two", start: 3600, stop: 7200, title: "Second", ..Prog::default() },
        Prog { channel: "three", start: 7200, stop: 9000, title: "Later", ..Prog::default() },
    ];
    let (d, _) = dvr(programs, 1).await;
    let first = record(&d, &d.admin, d.channels[0], start_of(&d, d.channels[0], "First").await).await;
    let second = record(&d, &d.admin, d.channels[1], start_of(&d, d.channels[1], "Second").await).await;
    let later = record(&d, &d.admin, d.channels[2], start_of(&d, d.channels[2], "Later").await).await;
    let (first, second, later) =
        (first["id"].as_i64().unwrap(), second["id"].as_i64().unwrap(), later["id"].as_i64().unwrap());
    let list = wait_for(&d.app, &d.admin, 10, |l| find(l, second)["conflict"] == true).await;
    assert_eq!(find(&list, first)["conflict"], false, "the first asked for keeps the connection");
    assert_eq!(find(&list, later)["conflict"], false, "after the others");
    let guide = guide_from(&d, 0, 4).await;
    assert_eq!(guide["programs"][d.channels[1].to_string()][0]["recording"], "conflict");
    // The first canceled, the second has the connection.
    d.app.delete(&format!("/api/live/recordings/{first}"), &d.admin).await;
    wait_for(&d.app, &d.admin, 10, |l| find(l, second)["conflict"] == false && find(l, first).is_null()).await;
    d.recorder.cancel();
}

#[tokio::test]
async fn a_recordings_connection_isnt_taken_by_a_viewer_and_an_administrator_stops_it() {
    let programs = vec![Prog { channel: "one", start: -60, stop: 600, title: "Now On", ..Prog::default() }];
    let (d, provider) = dvr(programs, 1).await;
    let (bob, _) = d.app.user(&d.admin, "bob", json!({})).await;
    let now = d.app.post("/api/live/recordings", &d.admin, json!({"channel_id": d.channels[0], "now": true})).await;
    assert_eq!(now.status, StatusCode::CREATED, "{:?}", now.body);
    let id = now.body["id"].as_i64().unwrap();
    wait_for(&d.app, &d.admin, 10, |l| state_of(l, id) == "recording").await;
    // Recording, it tunes the channel.
    for _ in 0..50 {
        if provider.open.load(Ordering::SeqCst) == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(provider.open.load(Ordering::SeqCst), 1);

    // Neither Bob nor the administrator gets the connection for another channel.
    for (token, client) in [(&bob, "tv"), (&d.admin, "pc")] {
        let refused = d
            .app
            .post(&format!("/api/live/channels/{}/watch", d.channels[1]), token, json!({"client_id": client}))
            .await;
        assert_eq!(refused.status, StatusCode::CONFLICT, "{:?}", refused.body);
        let held = &refused.body["connections"][0];
        assert_eq!((held["recording"].as_bool(), held["can_take_over"].as_bool()), (Some(true), Some(false)), "{held}");
        let taken = d
            .app
            .post(
                &format!("/api/live/channels/{}/watch", d.channels[1]),
                token,
                json!({"client_id": client, "take_over": d.channels[0]}),
            )
            .await;
        assert_eq!(taken.status, StatusCode::FORBIDDEN, "{:?}", taken.body);
    }
    // Watching the channel recorded shares its connection.
    let joined =
        d.app.post(&format!("/api/live/channels/{}/watch", d.channels[0]), &bob, json!({"client_id": "tv"})).await;
    assert_eq!(joined.status, StatusCode::OK, "{:?}", joined.body);
    let tuners = d.app.get("/api/live/tuners", &d.admin).await.body;
    assert_eq!(tuners[0]["recordings"], 1, "{tuners}");

    // Bob may not delete it, nor see it.
    assert_eq!(d.app.delete(&format!("/api/live/recordings/{id}"), &bob).await.status, StatusCode::NOT_FOUND);
    tokio::time::sleep(Duration::from_secs(2)).await;
    // An administrator stops the connection: the recording ends with what it has.
    let stopped = d.app.delete(&format!("/api/live/tuners/{}", d.channels[0]), &d.admin).await;
    assert!(stopped.status.is_success(), "{:?}", stopped.body);
    let list = wait_for(&d.app, &d.admin, 10, |l| state_of(l, id) == "done").await;
    assert_eq!(find(&list, id)["reason"], "stopped", "{list:#}");
    assert!(d.app.media.path().join("tv/Now On").read_dir().unwrap().count() == 1);
    d.recorder.cancel();
}

#[tokio::test]
async fn a_restart_mid_recording_records_the_rest() {
    let programs = vec![Prog { channel: "two", start: -5, stop: 8, title: "Long", ..Prog::default() }];
    let (mut d, _) = dvr(programs, 2).await;
    let now = d
        .app
        .post("/api/live/recordings", &d.admin, json!({"channel_id": d.channels[1], "now": true, "padding_after": 0}))
        .await;
    let id = now.body["id"].as_i64().unwrap();
    wait_for(&d.app, &d.admin, 10, |l| state_of(l, id) == "recording").await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    // The server stops: the recording keeps its file and its state.
    d.app.state.live.stop_recordings().await;
    // Named for its recording and the name made as it started.
    let token: String = sqlx::query_scalar("SELECT work_name FROM live_recordings WHERE id = ?")
        .bind(id)
        .fetch_one(&d.app.state.db.read)
        .await
        .unwrap();
    let temp = d.app.media.path().join(format!("tv/.pley-recordings/{id}-{token}.ts"));
    let before = std::fs::metadata(&temp).unwrap().len();
    assert!(before > 0);
    let row: String = sqlx::query_scalar("SELECT state FROM live_recordings WHERE id = ?")
        .bind(id)
        .fetch_one(&d.app.state.db.read)
        .await
        .unwrap();
    assert_eq!(row, "recording");
    d.app.restart().await;
    d.app.state.live.start_recordings(d.app.state.stopping.child_token());
    let list = wait_for(&d.app, &d.admin, 20, |l| state_of(l, id) == "done").await;
    let done = find(&list, id);
    assert_eq!(done["reason"], "interrupted", "{done}");
    assert!(done["bytes"].as_u64().unwrap() > before + 188 * 10 * 10, "the rest was added: {done} after {before}");
    assert!(!temp.exists());
}

#[tokio::test]
async fn a_recording_with_too_little_free_space_fails() {
    let programs = vec![Prog { channel: "one", start: -5, stop: 60, title: "Big", ..Prog::default() }];
    let (d, _) = dvr(programs, 2).await;
    let mut settings = d.app.get("/api/live/settings", &d.admin).await.body;
    settings["recordings_min_free_auto"] = json!(false);
    settings["recordings_min_free_gb"] = json!(100_000);
    assert_eq!(d.app.put("/api/live/settings", &d.admin, settings).await.status, StatusCode::OK);
    let now = d.app.post("/api/live/recordings", &d.admin, json!({"channel_id": d.channels[0], "now": true})).await;
    let id = now.body["id"].as_i64().unwrap();
    let list = wait_for(&d.app, &d.admin, 10, |l| state_of(l, id) == "failed").await;
    assert_eq!(find(&list, id)["reason"], "disk_full");
    d.recorder.cancel();
}

#[tokio::test]
async fn an_account_schedules_so_many_recordings_and_series() {
    let programs: Vec<Prog> = (0..201)
        .map(|i| Prog {
            channel: "three",
            start: 3600 + i * 60,
            stop: 3660 + i * 60,
            title: "Minute",
            ..Prog::default()
        })
        .collect();
    let (d, _) = dvr(programs, 2).await;
    let guide = guide_from(&d, 0, 6).await;
    let starts: Vec<i64> = guide["programs"][d.channels[2].to_string()]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["start"].as_i64().unwrap())
        .collect();
    assert_eq!(starts.len(), 201);
    for start in &starts[..200] {
        record(&d, &d.admin, d.channels[2], *start).await;
    }
    let refused =
        d.app.post("/api/live/recordings", &d.admin, json!({"channel_id": d.channels[2], "start": starts[200]})).await;
    assert_eq!((refused.status, refused.body["code"].as_str()), (StatusCode::CONFLICT, Some("too_many_recordings")));
    for i in 0..500 {
        let r = d.app.post("/api/live/rules", &d.admin, json!({"title": format!("Series {i}")})).await;
        assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    }
    let refused = d.app.post("/api/live/rules", &d.admin, json!({"title": "One more"})).await;
    assert_eq!((refused.status, refused.body["code"].as_str()), (StatusCode::CONFLICT, Some("too_many_series")));
    // The same title again changes the series there.
    let again = d.app.post("/api/live/rules", &d.admin, json!({"title": "SERIES 7", "new_only": false})).await;
    assert_eq!((again.status, again.body["new_only"].as_bool()), (StatusCode::CREATED, Some(false)));
    // Bounded input.
    for bad in [json!({"title": "x".repeat(301)}), json!({"title": "?!"}), json!({"title": "A", "padding_after": 3601})]
    {
        assert_eq!(d.app.post("/api/live/rules", &d.admin, bad).await.status, StatusCode::BAD_REQUEST);
    }
    d.recorder.cancel();
}

#[tokio::test]
async fn recording_is_for_administrators_unless_opened_and_only_they_delete_files() {
    let programs = vec![
        Prog { channel: "one", start: 3600, stop: 7200, title: "Shared", ..Prog::default() },
        Prog { channel: "two", start: 3600, stop: 7200, title: "Mine", ..Prog::default() },
        Prog { channel: "three", start: -5, stop: 15, title: "Short", ..Prog::default() },
    ];
    let (d, _) = dvr(programs, 3).await;
    let (bob, _) = d.app.user(&d.admin, "bob", json!({})).await;
    let (carol, _) = d.app.user(&d.admin, "carol", json!({})).await;
    let shared_start = start_of(&d, d.channels[0], "Shared").await;
    let body = json!({"channel_id": d.channels[0], "start": shared_start});
    let refused = d.app.post("/api/live/recordings", &bob, body.clone()).await;
    assert_eq!((refused.status, refused.body["code"].as_str()), (StatusCode::FORBIDDEN, Some("no_recording_access")));
    let refused = d.app.post("/api/live/rules", &bob, json!({"title": "Shared"})).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(d.app.get("/api/live", &bob).await.body["can_record"], false);
    assert_eq!(d.app.get("/api/live", &d.admin).await.body["can_record"], true);

    let mut settings = d.app.get("/api/live/settings", &d.admin).await.body;
    assert_eq!(settings["recording"], "admins", "administrators by default");
    settings["recording"] = json!("everyone");
    d.app.put("/api/live/settings", &d.admin, settings).await;
    assert_eq!(d.app.get("/api/live", &bob).await.body["can_record"], true);
    let bobs = d.app.post("/api/live/recordings", &bob, body.clone()).await;
    assert_eq!(bobs.status, StatusCode::CREATED, "{:?}", bobs.body);
    let shared = bobs.body["id"].as_i64().unwrap();
    assert!(bobs.body.get("owners").is_none(), "owners are for administrators");
    let carols = record(&d, &carol, d.channels[1], start_of(&d, d.channels[1], "Mine").await).await;
    let mine = carols["id"].as_i64().unwrap();

    // Each sees their own; administrators see everyone's, with who asked.
    let ids = |l: &Value| l.as_array().unwrap().iter().map(|r| r["id"].as_i64().unwrap()).collect::<Vec<_>>();
    assert_eq!(ids(&d.app.get("/api/live/recordings", &bob).await.body), [shared]);
    assert_eq!(ids(&d.app.get("/api/live/recordings", &carol).await.body), [mine]);
    let all = d.app.get("/api/live/recordings", &d.admin).await.body;
    assert_eq!(find(&all, shared)["owners"][0]["username"], "bob", "{all:#}");
    assert_eq!(find(&all, shared)["mine"], false);
    assert_eq!(d.app.delete(&format!("/api/live/recordings/{mine}"), &bob).await.status, StatusCode::NOT_FOUND);

    // Carol asks for Bob's too: one recording, both see it.
    let again = d.app.post("/api/live/recordings", &carol, body).await;
    assert_eq!(again.body["id"], shared);
    assert_eq!(ids(&d.app.get("/api/live/recordings", &carol).await.body).len(), 2);
    // Bob cancels his: Carol's goes on.
    d.app.delete(&format!("/api/live/recordings/{shared}"), &bob).await;
    assert!(ids(&d.app.get("/api/live/recordings", &bob).await.body).is_empty());
    assert_eq!(state_of(&d.app.get("/api/live/recordings", &carol).await.body, shared), "scheduled");

    // A recording done: Bob can't delete its file, an administrator can.
    let short = d
        .app
        .post("/api/live/recordings", &bob, json!({"channel_id": d.channels[2], "now": true, "padding_after": 0}))
        .await;
    let short = short.body["id"].as_i64().unwrap();
    let list = wait_for(&d.app, &bob, 40, |l| state_of(l, short) == "done").await;
    assert!(find(&list, short)["bytes"].as_i64().unwrap() > 0);
    let file = d.app.media.path().join("tv/Short");
    assert_eq!(file.read_dir().unwrap().count(), 1);
    let refused = d.app.delete(&format!("/api/live/recordings/{short}?file=true"), &bob).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(file.read_dir().unwrap().count(), 1);
    let deleted = d.app.delete(&format!("/api/live/recordings/{short}?file=true"), &d.admin).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{:?}", deleted.body);
    assert_eq!(file.read_dir().unwrap().count(), 0);
    // It stays, deleted, so a series doesn't record it again.
    let list = d.app.get("/api/live/recordings", &bob).await.body;
    assert_eq!((state_of(&list, short), find(&list, short)["reason"].as_str()), ("deleted", Some("removed")));
    d.recorder.cancel();
}

#[tokio::test]
async fn recordings_of_someone_who_may_no_longer_record_dont_take_a_tuner() {
    let programs = vec![Prog { channel: "one", start: 6, stop: 30, title: "Revoked", ..Prog::default() }];
    let (d, provider) = dvr(programs, 1).await;
    let (bob, _) = d.app.user(&d.admin, "bob", json!({})).await;
    let mut settings = d.app.get("/api/live/settings", &d.admin).await.body;
    settings["recording"] = json!("everyone");
    d.app.put("/api/live/settings", &d.admin, settings.clone()).await;
    let made = record(&d, &bob, d.channels[0], start_of(&d, d.channels[0], "Revoked").await).await;
    let id = made["id"].as_i64().unwrap();
    // Recording is for administrators again before it starts.
    settings["recording"] = json!("admins");
    d.app.put("/api/live/settings", &d.admin, settings).await;
    let list = wait_for(&d.app, &d.admin, 20, |l| state_of(l, id) == "failed").await;
    assert_eq!(find(&list, id)["reason"], "stopped", "{list:#}");
    assert_eq!(provider.open.load(Ordering::SeqCst), 0, "no tuner was held for it");
    d.recorder.cancel();
}

#[tokio::test]
async fn a_recording_in_conflict_leaves_the_tuner_to_the_one_placed_before_it() {
    let programs = vec![
        Prog { channel: "one", start: 8, stop: 16, title: "First", ..Prog::default() },
        // Sooner, but asked for after: over before the first is.
        Prog { channel: "two", start: 5, stop: 12, title: "Second", ..Prog::default() },
    ];
    let (d, _) = dvr(programs, 1).await;
    let first = record(&d, &d.admin, d.channels[0], start_of(&d, d.channels[0], "First").await).await;
    // Asked for a second later (times are in seconds).
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let second = record(&d, &d.admin, d.channels[1], start_of(&d, d.channels[1], "Second").await).await;
    let (first, second) = (first["id"].as_i64().unwrap(), second["id"].as_i64().unwrap());
    wait_for(&d.app, &d.admin, 10, |l| find(l, second)["conflict"] == true).await;
    let list =
        wait_for(&d.app, &d.admin, 25, |l| state_of(l, first) == "done" && state_of(l, second) == "failed").await;
    assert_eq!(find(&list, first)["reason"], Value::Null, "recorded whole: {list:#}");
    assert_eq!(find(&list, second)["reason"], "no_tuner", "{list:#}");
    d.recorder.cancel();
}

#[tokio::test]
async fn live_tv_settings_save_while_the_recordings_library_is_away() {
    let (d, _) = dvr(Vec::new(), 1).await;
    let tv = d.app.media.path().join("tv");
    std::fs::rename(&tv, d.app.media.path().join("tv-away")).unwrap();
    let mut settings = d.app.get("/api/live/settings", &d.admin).await.body;
    settings["recording"] = json!("everyone");
    let saved = d.app.put("/api/live/settings", &d.admin, settings.clone()).await;
    assert_eq!(saved.status, StatusCode::OK, "{:?}", saved.body);
    // A library chosen anew is looked at.
    settings["recordings_tv_library"] = Value::Null;
    d.app.put("/api/live/settings", &d.admin, settings.clone()).await;
    settings["recordings_tv_library"] = json!(d.library);
    let refused = d.app.put("/api/live/settings", &d.admin, settings).await;
    assert_eq!((refused.status, refused.body["code"].as_str()), (StatusCode::CONFLICT, Some("recordings_folder")));
    d.recorder.cancel();
}

#[tokio::test]
async fn programs_read_before_the_update_get_their_titles_folded() {
    let programs: Vec<Prog> = (0..2500)
        .map(|i| Prog { channel: "one", start: i * 60, stop: i * 60 + 60, title: "Quiz Night!", ..Prog::default() })
        .collect();
    let (d, _) = dvr(programs, 1).await;
    d.recorder.cancel();
    let db = &d.app.state.db;
    let unfolded = sqlx::query("UPDATE live_programs SET title_key = NULL").execute(&db.write).await.unwrap();
    assert!(unfolded.rows_affected() > 2000, "more than a batch");
    let recorder = d.app.state.stopping.child_token();
    d.app.state.live.start_recordings(recorder.clone());
    for _ in 0..100 {
        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM live_programs WHERE title_key IS NULL")
            .fetch_one(&db.read)
            .await
            .unwrap();
        if left == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let keys: Vec<String> = sqlx::query_scalar("SELECT DISTINCT IFNULL(title_key, '-') FROM live_programs")
        .fetch_all(&db.read)
        .await
        .unwrap();
    assert_eq!(keys, ["quiznight"]);
    recorder.cancel();
}

/// Sets Live TV's settings `changes` as an administrator.
async fn set(d: &Dvr, changes: Value) {
    let mut settings = d.app.get("/api/live/settings", &d.admin).await.body;
    for (key, value) in changes.as_object().unwrap() {
        settings[key] = value.clone();
    }
    let saved = d.app.put("/api/live/settings", &d.admin, settings).await;
    assert_eq!(saved.status, StatusCode::OK, "{:?}", saved.body);
}

/// The file of recording `id`, done.
async fn file_of(d: &Dvr, id: i64) -> std::path::PathBuf {
    let path: String = sqlx::query_scalar("SELECT path FROM live_recordings WHERE id = ?")
        .bind(id)
        .fetch_one(&d.app.state.db.read)
        .await
        .unwrap();
    path.into()
}

#[tokio::test]
async fn recording_is_off_until_an_administrator_turns_it_on() {
    let programs = vec![Prog { channel: "one", start: 3600, stop: 7200, title: "Later", ..Prog::default() }];
    let (d, _) = dvr(programs, 2).await;
    set(&d, json!({"recording_enabled": false})).await;
    let start = start_of(&d, d.channels[0], "Later").await;
    let body = json!({"channel_id": d.channels[0], "start": start});
    let refused = d.app.post("/api/live/recordings", &d.admin, body.clone()).await;
    assert_eq!((refused.status, refused.body["code"].as_str()), (StatusCode::FORBIDDEN, Some("recording_off")));
    let refused = d.app.post("/api/live/rules", &d.admin, json!({"title": "Later"})).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    let live = d.app.get("/api/live", &d.admin).await.body;
    assert_eq!((live["can_record"].as_bool(), live["has_recordings"].as_bool()), (Some(false), Some(false)));
    // Administrators are told it's off; others aren't told what they can't change.
    assert_eq!(live["why_not_record"], "off");
    set(&d, json!({"access": "everyone", "recording": "admins"})).await;
    let (viewer, _) = d.app.user(&d.admin, "viewer", json!({})).await;
    assert_eq!(d.app.get("/api/live", &viewer).await.body["why_not_record"], Value::Null);

    // On, but not for everyone: they're told so.
    set(&d, json!({"recording_enabled": true})).await;
    assert_eq!(d.app.get("/api/live", &viewer).await.body["why_not_record"], "not_allowed");
    assert_eq!(d.app.get("/api/live", &d.admin).await.body["why_not_record"], Value::Null);
    set(&d, json!({"recording_enabled": false})).await;

    // Turned on, then off with one scheduled: it is kept, not recorded.
    set(&d, json!({"recording_enabled": true})).await;
    let made = d.app.post("/api/live/recordings", &d.admin, body).await;
    assert_eq!(made.status, StatusCode::CREATED, "{:?}", made.body);
    set(&d, json!({"recording_enabled": false})).await;
    let live = d.app.get("/api/live", &d.admin).await.body;
    assert_eq!((live["can_record"].as_bool(), live["has_recordings"].as_bool()), (Some(false), Some(true)));
    let list = d.app.get("/api/live/recordings", &d.admin).await.body;
    assert_eq!(state_of(&list, made.body["id"].as_i64().unwrap()), "scheduled");
    d.recorder.cancel();
}

#[tokio::test]
async fn a_recordings_folder_is_checked_then_joins_its_library() {
    let programs = vec![
        Prog { channel: "one", start: -5, stop: 10, title: "Now On", ..Prog::default() },
        Prog { channel: "two", start: -5, stop: 120, title: "Long On", ..Prog::default() },
    ];
    let (d, _) = dvr(programs, 2).await;
    let d = &d;
    let check = |path: Value| {
        let body = json!({"path": path, "tv_library": d.library});
        async move { d.app.post("/api/live/settings/recordings/check", &d.admin, body).await }
    };
    let relative = check(json!("dvr")).await;
    assert_eq!(relative.status, StatusCode::OK, "{:?}", relative.body);
    assert_eq!(relative.body["folder"]["problem"], "not_absolute");
    let data = d.app.state.config.data_dir.join("recordings");
    assert_eq!(check(json!(data)).await.body["folder"]["problem"], "in_data_folder");
    let folder = d.app.media.path().join("dvr");
    let found = check(json!(folder)).await.body;
    assert_eq!(found["folder"]["problem"], Value::Null, "{found}");
    assert_eq!(
        (found["folder"]["writable"].as_bool(), found["folder"]["will_create"].as_bool()),
        (Some(true), Some(true))
    );
    assert!(found["folder"]["free_bytes"].as_u64().is_some_and(|f| f > 0), "{found}");
    assert!(!folder.exists(), "a check makes nothing");
    // Without a folder: each library's first folder is checked.
    let libraries = d.app.post("/api/live/settings/recordings/check", &d.admin, json!({"tv_library": d.library})).await;
    assert_eq!(libraries.body["libraries"][0]["writable"], true, "{:?}", libraries.body);
    // For administrators only.
    let (bob, _) = d.app.user(&d.admin, "bob", json!({})).await;
    let refused = d.app.post("/api/live/settings/recordings/check", &bob, json!({"path": folder})).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);

    // Saved: made, and one of the library's folders.
    set(d, json!({"recordings_folder": folder})).await;
    let shows = folder.join("TV Shows");
    assert!(shows.is_dir());
    let library = d.app.get(&format!("/api/libraries/{}", d.library), &d.admin).await.body;
    let paths: Vec<String> = serde_json::from_value(library["paths"].clone()).unwrap();
    assert!(paths.contains(&shows.to_string_lossy().into_owned()), "{paths:?}");
    // It stays one while recordings go there.
    let first = vec![paths[0].clone()];
    let kept = d.app.patch(&format!("/api/libraries/{}", d.library), &d.admin, json!({"paths": first})).await;
    assert_eq!((kept.status, kept.body["code"].as_str()), (StatusCode::CONFLICT, Some("recordings_folder")));
    // A folder that can't be is refused when saved.
    let mut settings = d.app.get("/api/live/settings", &d.admin).await.body;
    settings["recordings_folder"] = json!(data);
    let refused = d.app.put("/api/live/settings", &d.admin, settings).await;
    assert_eq!((refused.status, refused.body["code"].as_str()), (StatusCode::CONFLICT, Some("recordings_folder")));

    // Recordings go there, and are scanned into the library.
    let body = json!({"channel_id": d.channels[0], "now": true, "padding_after": 0});
    let id = d.app.post("/api/live/recordings", &d.admin, body).await.body["id"].as_i64().unwrap();
    wait_for(&d.app, &d.admin, 30, |l| state_of(l, id) == "done").await;
    let file = file_of(d, id).await;
    assert!(file.starts_with(&shows), "{file:?}");
    wait_for(&d.app, &d.admin, 20, |l| find(l, id)["item_id"].is_i64()).await;

    // Its disk away: recordings fail, saying so, and nothing is made where
    // it was.
    std::fs::rename(&folder, d.app.media.path().join("away")).unwrap();
    let space = d.app.get("/api/live/recordings/space", &d.admin).await.body;
    assert_eq!(space["folders"][0]["found"], false, "{space}");
    assert_eq!(space["folders"][0]["free_bytes"], Value::Null, "{space}");
    let body = json!({"channel_id": d.channels[1], "now": true, "padding_after": 0});
    let asked = d.app.post("/api/live/recordings", &d.admin, body).await;
    let id = asked.body["id"].as_i64().unwrap_or_else(|| panic!("{:?} {}", asked.status, asked.body));
    let list = wait_for(&d.app, &d.admin, 20, |l| state_of(l, id) == "failed").await;
    assert_eq!(find(&list, id)["reason"], "no_folder", "{list:#}");
    assert!(!folder.exists(), "nothing is made where the disk was");
    d.recorder.cancel();
}

#[tokio::test]
async fn old_recordings_go_unless_kept_and_room_is_made_for_new_ones() {
    let programs = vec![
        Prog { channel: "one", start: -5, stop: 6, title: "Kept", ..Prog::default() },
        Prog { channel: "two", start: -5, stop: 6, title: "Old", ..Prog::default() },
        Prog { channel: "three", start: 20, stop: 120, title: "New", ..Prog::default() },
    ];
    let (d, _) = dvr(programs, 3).await;
    let now = |channel| {
        d.app.post("/api/live/recordings", &d.admin, json!({"channel_id": channel, "now": true, "padding_after": 0}))
    };
    let kept = now(d.channels[0]).await.body["id"].as_i64().unwrap();
    let old = now(d.channels[1]).await.body["id"].as_i64().unwrap();
    wait_for(&d.app, &d.admin, 30, |l| state_of(l, kept) == "done" && state_of(l, old) == "done").await;
    let (kept_file, old_file) = (file_of(&d, kept).await, file_of(&d, old).await);
    let kept_out = d.app.put(&format!("/api/live/recordings/{kept}"), &d.admin, json!({"keep": true})).await;
    assert_eq!((kept_out.status, kept_out.body["keep"].as_bool()), (StatusCode::OK, Some(true)), "{:?}", kept_out.body);

    // Kept a day, both three days old: the one not kept goes.
    sqlx::query("UPDATE live_recordings SET ended_at = ended_at - 3 * 86400")
        .execute(&d.app.state.db.write)
        .await
        .unwrap();
    set(&d, json!({"recordings_keep_days": 1})).await;
    let list = wait_for(&d.app, &d.admin, 20, |l| state_of(l, old) == "deleted").await;
    assert_eq!(find(&list, old)["reason"], "expired");
    assert_eq!((state_of(&list, kept), find(&list, kept)["expires_at"].as_i64()), ("done", None));
    assert!(!old_file.exists() && kept_file.exists());

    // The most recordings take, met by a big one (sparse: it takes no disk).
    set(&d, json!({"recordings_keep_days": 0, "recordings_max_gb": 2})).await;
    d.app.put(&format!("/api/live/recordings/{kept}"), &d.admin, json!({"keep": false})).await;
    std::fs::OpenOptions::new().write(true).open(&kept_file).unwrap().set_len(1_800_000_000).unwrap();
    let print = pley::store::fingerprint(&kept_file).unwrap();
    sqlx::query("UPDATE live_recordings SET file_size = ?, file_print = ? WHERE id = ?")
        .bind(1_800_000_000_i64)
        .bind(print)
        .bind(kept)
        .execute(&d.app.state.db.write)
        .await
        .unwrap();
    let space = d.app.get("/api/live/recordings/space", &d.admin).await.body;
    assert_eq!((space["used_bytes"].as_u64(), space["max_bytes"].as_u64()), (Some(1_800_000_000), Some(2 << 30)));
    assert!(space["folders"][0]["free_bytes"].as_u64().is_some(), "{space}");
    let new = start_of(&d, d.channels[2], "New").await;
    let new = record(&d, &d.admin, d.channels[2], new).await["id"].as_i64().unwrap();
    let list = wait_for(&d.app, &d.admin, 40, |l| state_of(l, new) == "failed").await;
    assert_eq!(find(&list, new)["reason"], "over_limit");
    assert!(kept_file.exists(), "nothing is deleted unless the settings say so");

    // Room made: the oldest goes, and the new one records.
    set(&d, json!({"recordings_make_room": true})).await;
    let again = d.app.post("/api/live/recordings", &d.admin, json!({"channel_id": d.channels[2], "now": true})).await;
    assert_eq!(again.body["id"].as_i64(), Some(new), "{:?}", again.body);
    let list = wait_for(&d.app, &d.admin, 20, |l| state_of(l, new) == "recording").await;
    assert_eq!((state_of(&list, kept), find(&list, kept)["reason"].as_str()), ("deleted", Some("made_room")));
    assert!(!kept_file.exists());
    d.recorder.cancel();
}
