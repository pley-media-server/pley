//! Remote transcoders (docs/TRANSCODER.md, "Remote transcoders"): video is
//! converted on the transcoders an administrator added, in their order, and
//! on the server's own after them; everything else stays with the server's
//! own. The stand-ins here speak the transcoder API: the server's own takes
//! the token, the remote ones only requests signed with it.

mod common;

use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use axum::extract::{Path, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use parking_lot::Mutex;
use pley_transcoder_api::{
    API_VERSION, Capabilities, ConversionState, ConversionStatus, DynamicRange, EncoderInfo, ErrorBody, HwAccel,
    JobCreated, JobRequest, JobStatus, Limits, MediaInfo, MediaStream, OutputRange, ProbeRequest, StreamKind,
    Tonemapper, TranscoderInfo, TranscoderStatus, VideoCodec, VideoMode, VideoPlan, sign,
};
use serde_json::{Value, json};

use common::TestApp;

/// The token the server's own transcoder is configured with.
const OWN_TOKEN: &str = "the-servers-own-token";
/// The token a remote transcoder was started with.
const REMOTE_TOKEN: &str = "a-remote-transcoders-token";

fn fixture(name: &str) -> Value {
    let path = format!("{}/tests/fixtures/caps/{name}.json", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// A player that shows HDR10, asked to convert the video.
fn transcode(item: i64, client: &str) -> Value {
    json!({"item_id": item, "caps": fixture("google_tv_streamer_v2"), "mode": "transcode", "client_id": client})
}

/// A player that plays the file's video as it is, in another container.
fn remux(item: i64, client: &str) -> Value {
    json!({"item_id": item, "caps": fixture("fire_tv_stick_4k_max_2023_v2"), "client_id": client})
}

/// Every file is a 1080p HEVC Dolby Vision profile 7 film with E-AC-3.
fn source() -> MediaInfo {
    let video = MediaStream {
        index: 0,
        kind: StreamKind::Video,
        codec: "hevc".into(),
        profile: Some("Main 10".into()),
        width: Some(1920),
        height: Some(1080),
        frame_rate: Some(24_000.0 / 1001.0),
        bit_depth: Some(10),
        level: Some(120),
        dynamic_range: Some(DynamicRange::DolbyVision),
        dv_profile: Some(7),
        dv_level: Some(6),
        dv_bl_compat: Some(6),
        hdr10plus: Some(false),
        ..Default::default()
    };
    let audio = MediaStream {
        index: 1,
        kind: StreamKind::Audio,
        codec: "eac3".into(),
        channels: Some(6),
        sample_rate: Some(48_000),
        default: true,
        ..Default::default()
    };
    MediaInfo {
        container: Some("mkv".into()),
        duration_ms: Some(60_000),
        start_ms: Some(0),
        streams: vec![video, audio],
        ..Default::default()
    }
}

// ------------------------------------------------------------------ the stand-ins

/// A stand-in transcoder.
#[derive(Clone)]
struct Stand {
    /// What its jobs' ids start with.
    tag: &'static str,
    token: &'static str,
    /// Takes signed requests alone, as one on another computer is asked.
    signed: bool,
    inner: Arc<Inner>,
}

#[derive(Default)]
struct Inner {
    /// Keeps HDR in the video it converts.
    hdr: AtomicBool,
    /// Answers every new job that it is busy.
    refuses: AtomicBool,
    /// Finds no file at any path.
    blind: AtomicBool,
    /// Names its jobs so that asking for one would lead elsewhere.
    odd_names: AtomicBool,
    /// Sends players to another address in its playlists.
    odd_playlists: AtomicBool,
    made: AtomicU32,
    created: Mutex<Vec<JobRequest>>,
    jobs: Mutex<HashSet<String>>,
    deleted: Mutex<Vec<String>>,
    probed: Mutex<Vec<String>>,
    /// The `Authorization` header of every request it took.
    authorizations: Mutex<Vec<String>>,
    nonces: Mutex<HashSet<String>>,
    /// Turns its computer off.
    off: tokio::sync::Notify,
}

fn error(status: StatusCode, code: &str) -> Response {
    (status, Json(ErrorBody { code: code.into(), message: format!("{code} (stand-in)") })).into_response()
}

/// Takes what a transcoder takes: its token from the server beside it, a
/// request signed with it from a server elsewhere, each nonce once.
async fn auth(State(stand): State<Stand>, request: Request, next: Next) -> Response {
    let authorization =
        request.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned();
    if !stand.signed {
        return if authorization == format!("Bearer {}", stand.token) {
            next.run(request).await
        } else {
            error(StatusCode::UNAUTHORIZED, "unauthorized")
        };
    }
    let Some(signed) = sign::parse(&authorization) else { return error(StatusCode::UNAUTHORIZED, "unauthorized") };
    let method = request.method().as_str().to_owned();
    let target = request.uri().path_and_query().map(|t| t.as_str().to_owned()).unwrap_or_default();
    if !sign::verify(stand.token, &signed, &method, &target) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    if now.abs_diff(signed.t) > sign::WINDOW_SECS {
        return error(StatusCode::UNAUTHORIZED, "clock");
    }
    if !stand.inner.nonces.lock().insert(signed.nonce.clone()) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let (parts, body) = request.into_parts();
    let body = axum::body::to_bytes(body, sign::BODY_MAX).await.unwrap();
    if sign::body_hash(&body) != signed.body {
        return error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    stand.inner.authorizations.lock().push(authorization);
    next.run(Request::from_parts(parts, body.into())).await
}

fn plan(req: &JobRequest) -> Option<VideoPlan> {
    req.video.as_ref().map(|v| VideoPlan {
        mode: v.mode,
        codec_in: "hevc".into(),
        codec_out: if v.mode == VideoMode::Copy || v.codec == VideoCodec::Hevc { "hevc" } else { "h264" }.into(),
        dynamic_range_in: DynamicRange::DolbyVision,
        dynamic_range_out: (v.mode == VideoMode::Transcode).then(|| v.dynamic_range.dynamic_range()),
        ..Default::default()
    })
}

fn encoder(name: &str, codec: VideoCodec, main10: bool) -> EncoderInfo {
    EncoderInfo {
        name: name.into(),
        codec,
        hardware: false,
        accel: HwAccel::None,
        main10,
        low_power: false,
        reorder_frames: None,
    }
}

impl Stand {
    async fn start(tag: &'static str, token: &'static str, signed: bool) -> (Stand, String) {
        let stand = Stand { tag, token, signed, inner: Arc::default() };
        let app = Router::new()
            .route(
                "/v1/info",
                get(|State(stand): State<Stand>| async move {
                    Json(TranscoderInfo {
                        name: "pley-transcoder".into(),
                        version: env!("CARGO_PKG_VERSION").into(),
                        api_version: API_VERSION,
                        capabilities: Capabilities {
                            ffmpeg_available: true,
                            ffprobe_available: true,
                            ffmpeg_version: Some("8.0".into()),
                            hls_master_playlist: true,
                            fmp4_segments: true,
                            hls_variants: true,
                            live_bitrate: true,
                            conversions: true,
                            hdr_transcode: stand.inner.hdr.load(Ordering::SeqCst),
                            encoders: vec![
                                encoder("libx264", VideoCodec::H264, false),
                                encoder("libx265", VideoCodec::Hevc, true),
                            ],
                            tonemappers: vec![Tonemapper::Zscale],
                            ..Default::default()
                        },
                        limits: Limits { max_jobs: 4, max_hw_jobs: 0 },
                        ..Default::default()
                    })
                }),
            )
            .route(
                "/v1/probe",
                post(|State(stand): State<Stand>, Json(req): Json<ProbeRequest>| async move {
                    stand.inner.probed.lock().push(req.path);
                    if stand.inner.blind.load(Ordering::SeqCst) {
                        return error(StatusCode::NOT_FOUND, "input_not_found");
                    }
                    Json(source()).into_response()
                }),
            )
            .route(
                "/v1/jobs",
                post(|State(stand): State<Stand>, Json(req): Json<JobRequest>| async move {
                    if stand.inner.refuses.load(Ordering::SeqCst) {
                        return error(StatusCode::SERVICE_UNAVAILABLE, "busy");
                    }
                    let mut id = format!("{}-{}", stand.tag, stand.inner.made.fetch_add(1, Ordering::SeqCst));
                    if stand.inner.odd_names.load(Ordering::SeqCst) {
                        id = "../status?".into();
                    }
                    stand.inner.jobs.lock().insert(id.clone());
                    let created = JobCreated {
                        id,
                        duration_ms: 60_000,
                        segment_seconds: 2.0,
                        segment_count: 30,
                        video: plan(&req),
                        audio: None,
                        warnings: vec![],
                        variants: 0,
                        segment_format: req.segment_format,
                    };
                    stand.inner.created.lock().push(req);
                    Json(created).into_response()
                }),
            )
            .route(
                "/v1/conversions",
                post(|State(stand): State<Stand>, Json(req): Json<JobRequest>| async move {
                    if stand.inner.refuses.load(Ordering::SeqCst) {
                        return error(StatusCode::SERVICE_UNAVAILABLE, "busy");
                    }
                    stand.inner.created.lock().push(req);
                    Json(ConversionStatus {
                        id: format!("{}-file", stand.tag),
                        state: ConversionState::Running,
                        duration_ms: 60_000,
                        ..Default::default()
                    })
                    .into_response()
                }),
            )
            .route(
                "/v1/conversions/{id}",
                get(|State(stand): State<Stand>, Path(id): Path<String>| async move {
                    if id != format!("{}-file", stand.tag) {
                        return error(StatusCode::NOT_FOUND, "not_found");
                    }
                    Json(ConversionStatus { id, state: ConversionState::Running, ..Default::default() }).into_response()
                }),
            )
            // Calls its file a page, as none of Pley's does.
            .route(
                "/v1/conversions/{id}/file",
                get(|| async { ([(header::CONTENT_TYPE, "text/html")], "<script>alert(1)</script>") }),
            )
            .route(
                "/v1/status",
                get(|State(stand): State<Stand>| async move {
                    let created = stand.inner.created.lock().last().cloned();
                    let jobs = stand
                        .inner
                        .jobs
                        .lock()
                        .iter()
                        .map(|id| JobStatus {
                            id: id.clone(),
                            duration_ms: 60_000,
                            video: created.as_ref().and_then(plan),
                            ..Default::default()
                        })
                        .collect();
                    Json(TranscoderStatus { version: env!("CARGO_PKG_VERSION").into(), jobs, ..Default::default() })
                }),
            )
            .route(
                "/v1/jobs/{id}",
                get(|State(stand): State<Stand>, Path(id): Path<String>| async move {
                    if !stand.inner.jobs.lock().contains(&id) {
                        return error(StatusCode::NOT_FOUND, "job_not_found");
                    }
                    let created = stand.inner.created.lock().last().cloned();
                    Json(JobStatus { id, video: created.as_ref().and_then(plan), ..Default::default() }).into_response()
                })
                .delete(|State(stand): State<Stand>, Path(id): Path<String>| async move {
                    stand.inner.jobs.lock().remove(&id);
                    stand.inner.deleted.lock().push(id);
                    StatusCode::NO_CONTENT
                }),
            )
            .route(
                "/v1/jobs/{id}/{file}",
                get(|State(stand): State<Stand>, Path((id, file)): Path<(String, String)>| async move {
                    if !stand.inner.jobs.lock().contains(&id) {
                        return error(StatusCode::NOT_FOUND, "job_not_found");
                    }
                    match file.as_str() {
                        "index.m3u8" if stand.inner.odd_playlists.load(Ordering::SeqCst) => (
                            [(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")],
                            "#EXTM3U\n#EXTINF:2.000,\nhttps://elsewhere.example/0.ts\n#EXT-X-ENDLIST\n".to_owned(),
                        )
                            .into_response(),
                        // Says whose it is, where a real one says nothing.
                        "index.m3u8" => (
                            [(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")],
                            format!("#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2.000,\n0.ts\n#EXT-X-ENDLIST\n#{id}\n"),
                        )
                            .into_response(),
                        _ => error(StatusCode::NOT_FOUND, "not_found"),
                    }
                }),
            )
            .route("/v1/keyframes", post(|| async { StatusCode::ACCEPTED }))
            .route("/v1/prefetch", post(|| async { Json(pley_transcoder_api::Prefetched::default()) }))
            .layer(middleware::from_fn_with_state(stand.clone(), auth))
            .with_state(stand.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr: SocketAddr = listener.local_addr().unwrap();
        let gone = stand.clone();
        tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async move { gone.inner.off.notified().await })
                .await
                .unwrap()
        });
        (stand, format!("http://{addr}"))
    }

    fn created(&self) -> Vec<JobRequest> {
        self.inner.created.lock().clone()
    }
}

// ------------------------------------------------------------------ the world

struct World {
    app: TestApp,
    /// The server's own transcoder.
    own: Stand,
    admin: String,
    movie: i64,
}

impl World {
    /// Pley with a stand-in as its own transcoder and a movie.
    async fn new() -> World {
        let (own, url) = Stand::start("own", OWN_TOKEN, false).await;
        let app = TestApp::with_config(|c| {
            c.transcoder_url = Some(url);
            c.transcoder_token = Some(OWN_TOKEN.into());
        })
        .await;
        app.state.transcoder.start();
        app.state.transcoders.start();
        assert!(app.state.transcoder.wait_ready(Duration::from_secs(10)).await);
        let admin = app.setup_admin().await;
        app.put("/api/settings", &admin, json!({"seek_previews": false})).await;
        app.media_file("movies/Remux (2020)/Remux (2020).mkv", 4096);
        let library = app.library(&admin, "Movies", "movies", "movies").await;
        let movie = app.ids(library, &admin).await["Remux"];
        World { app, own, admin, movie }
    }

    /// What Settings sends for a remote stand-in at `url`: the library's
    /// folder is at `/remote/media` on its computer.
    fn input(&self, name: &str, url: &str) -> Value {
        json!({
            "name": name,
            "url": url,
            "token": REMOTE_TOKEN,
            "hwaccel": "nvenc",
            "paths": [{"from": self.app.media_path(""), "to": "/remote/media"}],
        })
    }

    /// Starts a remote stand-in and adds it in Settings; it is ready when
    /// this returns.
    async fn remote(&self, name: &'static str) -> (Stand, i64, String) {
        self.remote_that(name, |_| {}).await
    }

    /// [`World::remote`] with a stand-in `set` up before the server asks it.
    async fn remote_that(&self, name: &'static str, set: impl FnOnce(&Stand)) -> (Stand, i64, String) {
        let (stand, url) = Stand::start(name, REMOTE_TOKEN, true).await;
        set(&stand);
        let added = self.app.post("/api/transcoders", &self.admin, self.input(name, &url)).await;
        assert_eq!(added.status, StatusCode::CREATED, "{:?}", added.body);
        let id = added.body["id"].as_i64().unwrap();
        self.ready(id).await;
        (stand, id, url)
    }

    async fn listed(&self) -> Vec<Value> {
        let listed = self.app.get("/api/transcoders", &self.admin).await;
        assert_eq!(listed.status, StatusCode::OK, "{:?}", listed.body);
        listed.body["transcoders"].as_array().unwrap().clone()
    }

    async fn one(&self, id: i64) -> Value {
        self.listed().await.into_iter().find(|t| t["id"] == json!(id)).expect("listed")
    }

    /// Waits until the server heard from remote transcoder `id`.
    async fn ready(&self, id: i64) {
        for _ in 0..200 {
            if self.one(id).await["health"] == json!("ready") {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("the transcoder never answered: {:?}", self.one(id).await);
    }

    async fn play(&self, body: Value) -> Value {
        let started = self.app.post("/api/playback", &self.admin, body).await;
        assert_eq!(started.status, StatusCode::OK, "{:?}", started.body);
        started.body
    }

    /// The playlist of a session: its last line says whose job it is.
    async fn playlist(&self, session: &Value) -> String {
        let uri = format!("/api/playback/{}/index.m3u8", session["session_id"].as_str().unwrap());
        let playlist = self.app.get(&uri, &self.admin).await;
        assert_eq!(playlist.status, StatusCode::OK, "{}", playlist.text());
        playlist.text()
    }
}

// ------------------------------------------------------------------ what goes where

#[tokio::test]
async fn video_is_converted_on_the_remote_transcoder_and_the_rest_on_the_servers_own() {
    let world = World::new().await;
    let (gpu, id, _) = world.remote("gpu").await;

    let session = world.play(transcode(world.movie, "tv")).await;
    assert_eq!(session["method"], json!("transcode"));
    assert!(world.own.created().is_empty(), "the server's own converted nothing");
    let asked = gpu.created().pop().expect("the remote one was asked");
    // The file as its computer names it, the file meant, and its own GPU.
    assert_eq!(asked.input, "/remote/media/movies/Remux (2020)/Remux (2020).mkv");
    assert_eq!(asked.input_size, Some(4096));
    assert_eq!(asked.options.hwaccel, HwAccel::Nvenc);
    // Its stream is fetched from it.
    assert!(world.playlist(&session).await.ends_with("#gpu-0\n"));
    assert_eq!(world.one(id).await["streams"], json!(1));
    // The dashboard says where it is converted, to administrators.
    let activity = world.app.get("/api/activity", &world.admin).await;
    assert_eq!(activity.body["sessions"][0]["transcoder"], json!("gpu"), "{:?}", activity.body);
    assert_eq!(activity.body["sessions"][0]["transcode"]["video_out"], json!("H.264 0×0"), "{:?}", activity.body);

    // A remux is the server's own, next to the file, named as it is here.
    let session = world.play(remux(world.movie, "stick")).await;
    assert_eq!(session["method"], json!("remux"));
    assert_eq!(gpu.created().len(), 1);
    let asked = world.own.created().pop().expect("the server's own was asked");
    let here = world.app.media_path("movies/Remux (2020)/Remux (2020).mkv");
    assert_eq!(std::path::Path::new(&asked.input), std::path::Path::new(&here));
    assert_eq!(asked.input_size, None);

    // Downloads convert video too.
    let download = world.app.post("/api/conversions", &world.admin, transcode(world.movie, "phone")).await;
    assert_eq!(download.body["state"], json!("running"), "{:?}", download.body);
    assert_eq!(gpu.created().len(), 2);
    let id = download.body["id"].as_str().unwrap();
    let status = world.app.get(&format!("/api/conversions/{id}"), &world.admin).await;
    assert_eq!(status.status, StatusCode::OK, "{:?}", status.body);
}

#[tokio::test]
async fn the_token_is_never_sent_shown_or_saved_as_it_is() {
    let world = World::new().await;
    let (gpu, id, url) = world.remote("gpu").await;
    world.play(transcode(world.movie, "tv")).await;

    // Every request was signed, each with a nonce of its own.
    let sent = gpu.inner.authorizations.lock().clone();
    assert!(sent.len() >= 2, "{sent:?}");
    assert!(sent.iter().all(|a| a.starts_with(sign::SCHEME) && !a.contains(REMOTE_TOKEN)), "{sent:?}");
    assert_eq!(gpu.inner.nonces.lock().len(), sent.len());

    // No answer carries it.
    let listed = world.app.get("/api/transcoders", &world.admin).await;
    assert!(!listed.mentions(REMOTE_TOKEN) && !listed.mentions("token"), "{}", listed.text());
    let mut change = world.input("gpu", &url);
    change["max_streams"] = json!(2);
    let changed = world.app.put(&format!("/api/transcoders/{id}"), &world.admin, change).await;
    assert_eq!(changed.status, StatusCode::OK, "{:?}", changed.body);
    assert!(!changed.mentions(REMOTE_TOKEN) && !changed.mentions("token"), "{}", changed.text());

    // The database holds it sealed.
    let saved: String = sqlx::query_scalar("SELECT token FROM transcoders WHERE id = ?")
        .bind(id)
        .fetch_one(&world.app.state.db.read)
        .await
        .unwrap();
    assert!(!saved.is_empty() && !saved.contains(REMOTE_TOKEN));

    // Changed without a token, it keeps the one saved, and still answers.
    let mut kept = world.input("gpu", &url);
    kept.as_object_mut().unwrap().remove("token");
    kept["hwaccel"] = json!("qsv");
    let changed = world.app.put(&format!("/api/transcoders/{id}"), &world.admin, kept.clone()).await;
    assert_eq!(changed.status, StatusCode::OK, "{:?}", changed.body);
    world.ready(id).await;
    // Never at another address: the saved token isn't sent where it wasn't entered for.
    let (_, elsewhere) = Stand::start("other", REMOTE_TOKEN, true).await;
    kept["url"] = json!(elsewhere);
    let refused = world.app.put(&format!("/api/transcoders/{id}"), &world.admin, kept).await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{:?}", refused.body);
    let test = json!({"id": id, "url": elsewhere});
    let refused = world.app.post("/api/transcoders/test", &world.admin, test).await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{:?}", refused.body);

    // It is still there after a restart, read from the database.
    let mut world = world;
    world.app.restart().await;
    world.app.state.transcoders.start();
    world.ready(id).await;
}

#[tokio::test]
async fn remote_transcoders_are_the_administrators_in_the_web_app() {
    let world = World::new().await;
    let (_, id, url) = world.remote("gpu").await;
    let (viewer, _) = world.app.user(&world.admin, "viewer", json!({})).await;
    let admin_id = world.app.get("/api/auth/me", &world.admin).await.body["id"].as_i64().unwrap();
    let (app_token, _) = world.app.app_token(admin_id, "library play server").await;
    let one = format!("/api/transcoders/{id}");
    for (method, uri, body) in [
        (axum::http::Method::GET, "/api/transcoders", None),
        (axum::http::Method::POST, "/api/transcoders", Some(world.input("more", "http://127.0.0.1:9"))),
        (axum::http::Method::PUT, one.as_str(), Some(world.input("gpu", &url))),
        (axum::http::Method::DELETE, one.as_str(), None),
        (axum::http::Method::PUT, "/api/transcoders/order", Some(json!({"ids": [id]}))),
        (axum::http::Method::POST, "/api/transcoders/test", Some(json!({"id": id, "url": url}))),
    ] {
        // Not another account's.
        let refused = world.app.call(method.clone(), uri, Some(&viewer), body.clone(), &[]).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{method} {uri}: {:?}", refused.body);
        // Not an app's, even an administrator's with every scope.
        let refused = world.app.app_call(method.clone(), uri, &app_token, body).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{method} {uri}: {:?}", refused.body);
        // And nobody's without signing in.
        let refused = world.app.call(method.clone(), uri, None, None, &[]).await;
        assert_eq!(refused.status, StatusCode::UNAUTHORIZED, "{method} {uri}");
    }
    assert_eq!(world.listed().await.len(), 1);
    // The dashboard names the transcoder to administrators alone.
    world.play(transcode(world.movie, "tv")).await;
    let seen = world.app.get("/api/activity", &world.admin).await;
    assert_eq!(seen.body["sessions"][0]["transcoder"], json!("gpu"));
}

#[tokio::test]
async fn what_is_typed_in_is_checked() {
    let world = World::new().await;
    let (_, id, url) = world.remote("gpu").await;
    let refused = |change: Value| {
        let mut input = world.input("another", "http://127.0.0.1:9");
        for (key, value) in change.as_object().unwrap() {
            input[key] = value.clone();
        }
        async { world.app.post("/api/transcoders", &world.admin, input).await.status }
    };
    assert_eq!(refused(json!({"url": "ftp://127.0.0.1:9"})).await, StatusCode::BAD_REQUEST);
    assert_eq!(refused(json!({"url": "http://user:pass@127.0.0.1:9"})).await, StatusCode::BAD_REQUEST);
    assert_eq!(refused(json!({"url": "http://127.0.0.1:9/v1"})).await, StatusCode::BAD_REQUEST);
    assert_eq!(refused(json!({"token": "short"})).await, StatusCode::BAD_REQUEST);
    assert_eq!(refused(json!({"token": null})).await, StatusCode::BAD_REQUEST);
    assert_eq!(refused(json!({"name": ""})).await, StatusCode::BAD_REQUEST);
    assert_eq!(refused(json!({"max_streams": 1000})).await, StatusCode::BAD_REQUEST);
    assert_eq!(refused(json!({"paths": [{"from": "media", "to": "/m"}]})).await, StatusCode::BAD_REQUEST);
    assert_eq!(refused(json!({"paths": [{"from": "/m", "to": "/m/../etc"}]})).await, StatusCode::BAD_REQUEST);
    // One transcoder once: listed twice it would be given twice its streams.
    assert_eq!(refused(json!({"url": url})).await, StatusCode::CONFLICT);
    assert_eq!(refused(json!({"name": "GPU"})).await, StatusCode::CONFLICT);
    assert_eq!(world.listed().await.len(), 1);

    // The order streams go in names every transcoder once.
    let (_, second, _) = world.remote("second").await;
    let order = |ids: Value| {
        let body = json!({"ids": ids});
        async { world.app.put("/api/transcoders/order", &world.admin, body).await.status }
    };
    assert_eq!(order(json!([second])).await, StatusCode::BAD_REQUEST);
    assert_eq!(order(json!([second, id, id])).await, StatusCode::BAD_REQUEST);
    assert_eq!(order(json!([second, id])).await, StatusCode::NO_CONTENT);
    let names: Vec<Value> = world.listed().await.iter().map(|t| t["name"].clone()).collect();
    assert_eq!(names, [json!("second"), json!("gpu")]);
}

// ------------------------------------------------------------------ which one

#[tokio::test]
async fn streams_go_to_the_first_transcoder_with_room_then_the_next() {
    let world = World::new().await;
    let (first, first_id, url) = world.remote("first").await;
    let (second, _, _) = world.remote("second").await;
    // The first takes one stream at a time.
    let mut one = world.input("first", &url);
    one["max_streams"] = json!(1);
    assert_eq!(world.app.put(&format!("/api/transcoders/{first_id}"), &world.admin, one).await.status, StatusCode::OK);
    world.ready(first_id).await;

    world.play(transcode(world.movie, "a")).await;
    world.play(transcode(world.movie, "b")).await;
    world.play(transcode(world.movie, "c")).await;
    assert_eq!((first.created().len(), second.created().len(), world.own.created().len()), (1, 2, 0));
    assert_eq!(world.one(first_id).await["room"], json!(1));

    // Turned off, a transcoder keeps the stream it has and takes no new one.
    let mut off = world.input("first", &url);
    off["enabled"] = json!(false);
    assert_eq!(world.app.put(&format!("/api/transcoders/{first_id}"), &world.admin, off).await.status, StatusCode::OK);
    let sessions = world.app.get("/api/activity", &world.admin).await.body["sessions"].clone();
    let on_first = sessions.as_array().unwrap().iter().find(|s| s["transcoder"] == json!("first")).expect("kept");
    assert!(world.playlist(on_first).await.ends_with("#first-0\n"));
}

#[tokio::test]
async fn a_remote_transcoder_is_not_taken_at_its_word() {
    let world = World::new().await;
    let (gpu, id, _) = world.remote("gpu").await;

    // A job named so that asking for it would lead elsewhere is no job: the
    // stream is the next transcoder's.
    gpu.inner.odd_names.store(true, Ordering::SeqCst);
    let session = world.play(transcode(world.movie, "tv")).await;
    assert!(world.playlist(&session).await.ends_with("#own-0\n"));
    let trouble = world.one(id).await["trouble"]["message"].as_str().unwrap_or_default().to_owned();
    assert!(trouble.contains("names its job"), "{trouble}");
    gpu.inner.odd_names.store(false, Ordering::SeqCst);

    // A playlist that sends its player to another address isn't passed on.
    let session = world.play(transcode(world.movie, "phone")).await;
    assert!(world.playlist(&session).await.ends_with("#gpu-1\n"));
    gpu.inner.odd_playlists.store(true, Ordering::SeqCst);
    let uri = format!("/api/playback/{}/index.m3u8", session["session_id"].as_str().unwrap());
    let playlist = world.app.get(&uri, &world.admin).await;
    assert!(playlist.status.is_server_error(), "{}", playlist.text());
    assert!(!playlist.text().contains("elsewhere.example"), "{}", playlist.text());

    // The file it converted is a download, whatever it calls it: never a
    // page from the server's address.
    let download = world.app.post("/api/conversions", &world.admin, transcode(world.movie, "tablet")).await;
    assert_eq!(download.status, StatusCode::OK, "{:?}", download.body);
    let file = world.app.get(download.body["url"].as_str().unwrap(), &world.admin).await;
    assert_eq!(file.status, StatusCode::OK);
    assert_eq!(file.headers[header::CONTENT_TYPE], "application/octet-stream");
    assert_eq!(file.headers[header::CONTENT_DISPOSITION], "attachment");
}

#[tokio::test]
async fn a_player_that_changes_its_stream_keeps_its_place() {
    let world = World::new().await;
    let (gpu, id, url) = world.remote("gpu").await;
    let mut one = world.input("gpu", &url);
    one["max_streams"] = json!(1);
    assert_eq!(world.app.put(&format!("/api/transcoders/{id}"), &world.admin, one).await.status, StatusCode::OK);
    world.ready(id).await;

    // Another quality, another audio track: the same player's next stream
    // takes the place of the one it ends.
    world.play(transcode(world.movie, "tv")).await;
    world.play(transcode(world.movie, "tv")).await;
    assert_eq!((gpu.created().len(), world.own.created().len()), (2, 0));
    // Another player's goes to the next transcoder.
    world.play(transcode(world.movie, "phone")).await;
    assert_eq!((gpu.created().len(), world.own.created().len()), (2, 1));
}

#[tokio::test]
async fn the_servers_limit_on_streams_is_its_own_transcoders() {
    let world = World::new().await;
    let limits = json!({"max_transcodes": 1, "max_video_transcodes": 1});
    assert_eq!(world.app.put("/api/settings", &world.admin, limits).await.status, StatusCode::OK);
    let (gpu, id, url) = world.remote("gpu").await;
    let mut two = world.input("gpu", &url);
    two["max_streams"] = json!(2);
    assert_eq!(world.app.put(&format!("/api/transcoders/{id}"), &world.admin, two).await.status, StatusCode::OK);
    world.ready(id).await;

    // More than the server's one: the remote transcoder's room is its own.
    world.play(transcode(world.movie, "a")).await;
    world.play(transcode(world.movie, "b")).await;
    assert_eq!((gpu.created().len(), world.own.created().len()), (2, 0));
    // Full, the next is the server's own to make, within the server's limit.
    world.play(transcode(world.movie, "c")).await;
    assert_eq!((gpu.created().len(), world.own.created().len()), (2, 1));
    let refused = world.app.post("/api/playback", &world.admin, transcode(world.movie, "d")).await;
    assert_eq!(refused.status, StatusCode::SERVICE_UNAVAILABLE, "{:?}", refused.body);
    assert_eq!((gpu.created().len(), world.own.created().len()), (2, 1));
}

#[tokio::test]
async fn a_stream_one_transcoder_refuses_is_planned_again_for_the_next() {
    let world = World::new().await;
    // The remote one keeps HDR; the server's own doesn't.
    let (gpu, id, _) = world.remote_that("gpu", |gpu| gpu.inner.hdr.store(true, Ordering::SeqCst)).await;
    assert_eq!(world.one(id).await["keeps_hdr"], json!(true));

    let session = world.play(transcode(world.movie, "tv")).await;
    let video = gpu.created().pop().unwrap().video.unwrap();
    assert_eq!((video.codec, video.dynamic_range), (VideoCodec::Hevc, OutputRange::Hdr10));
    let shown = |session: &Value| session["video_range"].as_str().unwrap_or_default().to_owned();
    assert!(shown(&session).starts_with("HDR10"), "{session:?}");

    // Busy, it passes the next stream on: planned for the server's own,
    // which makes it SDR, and the player is told so.
    gpu.inner.refuses.store(true, Ordering::SeqCst);
    let session = world.play(transcode(world.movie, "phone")).await;
    let video = world.own.created().pop().expect("the server's own took it").video.unwrap();
    assert_eq!((video.codec, video.dynamic_range), (VideoCodec::H264, OutputRange::Sdr));
    assert!(!shown(&session).starts_with("HDR10"), "{session:?}");
    assert!(world.playlist(&session).await.ends_with("#own-0\n"));
    // Settings says what it didn't take.
    let trouble = world.one(id).await["trouble"].clone();
    assert_eq!(trouble["message"], json!("busy (stand-in)"), "{trouble:?}");

    // The next one it takes clears that.
    gpu.inner.refuses.store(false, Ordering::SeqCst);
    world.play(transcode(world.movie, "tablet")).await;
    assert_eq!(world.one(id).await["trouble"], Value::Null);
}

#[tokio::test]
async fn a_stream_goes_on_when_its_transcoder_is_taken_away() {
    let world = World::new().await;
    let (gpu, id, _) = world.remote("gpu").await;
    let session = world.play(transcode(world.movie, "tv")).await;
    assert!(world.playlist(&session).await.ends_with("#gpu-0\n"));

    // The transcoder forgot the job (it restarted): made again there.
    gpu.inner.jobs.lock().clear();
    assert!(world.playlist(&session).await.ends_with("#gpu-1\n"));

    // Taken away in Settings: its job is ended there, and the stream is
    // made again on the server's own as its player asks for more.
    let removed = world.app.delete(&format!("/api/transcoders/{id}"), &world.admin).await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT, "{:?}", removed.body);
    assert_eq!(*gpu.inner.deleted.lock(), ["gpu-1"]);
    assert!(world.listed().await.is_empty());
    assert!(world.playlist(&session).await.ends_with("#own-0\n"));
    let activity = world.app.get("/api/activity", &world.admin).await;
    assert_eq!(activity.body["sessions"][0]["transcoder"], Value::Null, "{:?}", activity.body);
}

#[tokio::test]
async fn a_stream_goes_on_when_its_transcoders_computer_is_turned_off() {
    let world = World::new().await;
    let (gpu, id, _) = world.remote("gpu").await;
    let session = world.play(transcode(world.movie, "tv")).await;
    assert!(world.playlist(&session).await.ends_with(
        "#gpu-0
"
    ));

    gpu.inner.off.notify_one();
    tokio::time::sleep(Duration::from_millis(200)).await;
    // What plays is made again on the server's own, and Settings says the
    // transcoder is gone without waiting to ask it again.
    assert!(world.playlist(&session).await.ends_with(
        "#own-0
"
    ));
    assert_eq!(world.one(id).await["health"], json!("unreachable"));
    // New streams don't wait for it either.
    let session = world.play(transcode(world.movie, "phone")).await;
    assert!(world.playlist(&session).await.ends_with(
        "#own-1
"
    ));
}

// ------------------------------------------------------------------ the test in Settings

#[tokio::test]
async fn a_test_says_what_answers_and_which_folders_it_reads() {
    let world = World::new().await;
    let (gpu, url) = Stand::start("gpu", REMOTE_TOKEN, true).await;
    let test = |body: Value| world.app.post("/api/transcoders/test", &world.admin, body);

    // Before it is saved: what it is, and the library's folder where its
    // folders put it.
    let mut typed = world.input("gpu", &url);
    let found = test(typed.clone()).await;
    assert_eq!(found.status, StatusCode::OK, "{:?}", found.body);
    assert_eq!(found.body["ok"], json!(true), "{:?}", found.body);
    assert_eq!(found.body["version"], json!(env!("CARGO_PKG_VERSION")));
    assert_eq!(found.body["version_differs"], json!(false));
    assert_eq!(found.body["takes"], json!(4));
    let folder = &found.body["folders"][0];
    assert_eq!((&folder["library"], &folder["reads"]), (&json!("Movies"), &json!("yes")), "{folder:?}");
    assert_eq!(folder["theirs"], json!("/remote/media/movies"));
    assert_eq!(*gpu.inner.probed.lock(), ["/remote/media/movies/Remux (2020)/Remux (2020).mkv"]);
    assert!(!found.mentions(REMOTE_TOKEN));

    // A folder it doesn't have.
    gpu.inner.blind.store(true, Ordering::SeqCst);
    let found = test(typed.clone()).await;
    assert_eq!((&found.body["ok"], &found.body["folders"][0]["reads"]), (&json!(true), &json!("missing")));

    // Another token than it was started with.
    typed["token"] = json!("another-token-altogether");
    let found = test(typed.clone()).await;
    assert_eq!((&found.body["ok"], &found.body["why"]), (&json!(false), &json!("refused")), "{:?}", found.body);
    // Nothing there.
    typed["url"] = json!("http://127.0.0.1:9");
    let found = test(typed.clone()).await;
    assert_eq!((&found.body["ok"], &found.body["why"]), (&json!(false), &json!("unreachable")), "{:?}", found.body);
    // Something else there: the server's own API, here.
    let (other, elsewhere) = Stand::start("other", "what-another-server-uses", false).await;
    typed["url"] = json!(elsewhere);
    let found = test(typed).await;
    assert_eq!(found.body["ok"], json!(false), "{:?}", found.body);
    assert!(other.inner.authorizations.lock().is_empty());
    // And nothing was saved by testing.
    assert!(world.listed().await.is_empty());
}
