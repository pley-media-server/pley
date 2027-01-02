//! Covers embedded in albums' and audiobooks' files: when they are shown,
//! and when one that couldn't be read, or wasn't there, is looked for again.

use crate::common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use pley_transcoder_api::{
    API_VERSION, Capabilities, CoverRequest, ErrorBody, MediaInfo, MediaStream, ProbeRequest, StreamKind,
    TranscoderInfo,
};
use serde_json::{Value, json};

use common::TestApp;

/// What the transcoder stand-in does.
#[derive(Default)]
struct Stand {
    /// Covers take too long to read.
    covers_time_out: AtomicBool,
    /// FFmpeg makes nothing of the covers.
    covers_fail: AtomicBool,
    /// FFmpeg isn't installed.
    no_ffmpeg: AtomicBool,
    /// Files can't be probed for now.
    probes_fail: AtomicBool,
    /// Covers asked for.
    asked: AtomicUsize,
    /// Covers being read, and the most there were at once.
    reading: AtomicUsize,
    most: AtomicUsize,
}

impl Stand {
    fn asked(&self) -> usize {
        self.asked.swap(0, Ordering::SeqCst)
    }
}

/// The start of a PNG: enough to be told for one, and served as it is.
const PICTURE: &[u8] = b"\x89PNG\r\n\x1a\nits cover";

fn failure(status: StatusCode, code: &str) -> axum::response::Response {
    (status, Json(ErrorBody { code: code.into(), message: "not now".into() })).into_response()
}

/// A transcoder stand-in to which a file is its tags, as JSON, and has a
/// cover where they have `cover`.
async fn start_transcoder(stand: Arc<Stand>) -> String {
    let tags = |path: &str| -> Value {
        std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    };
    let (probing, reading) = (stand.clone(), stand);
    let app = Router::new()
        .route(
            "/v1/info",
            get(|| async {
                Json(TranscoderInfo {
                    api_version: API_VERSION,
                    capabilities: Capabilities { ffmpeg_available: true, ..Default::default() },
                    ..Default::default()
                })
            }),
        )
        .route(
            "/v1/probe",
            post(move |Json(req): Json<ProbeRequest>| async move {
                if probing.probes_fail.load(Ordering::SeqCst) {
                    return failure(StatusCode::INTERNAL_SERVER_ERROR, "internal");
                }
                let mut tags = tags(&req.path);
                let has_cover_art = tags.as_object_mut().is_some_and(|tags| tags.remove("cover").is_some());
                Json(MediaInfo {
                    container: Some("flac".into()),
                    duration_ms: Some(60_000),
                    streams: vec![MediaStream {
                        index: 0,
                        kind: StreamKind::Audio,
                        codec: "flac".into(),
                        default: true,
                        ..Default::default()
                    }],
                    tags: serde_json::from_value(tags).unwrap_or_default(),
                    has_cover_art,
                    ..Default::default()
                })
                .into_response()
            }),
        )
        .route(
            "/v1/cover",
            post(move |Json(req): Json<CoverRequest>| async move {
                reading.asked.fetch_add(1, Ordering::SeqCst);
                let now = reading.reading.fetch_add(1, Ordering::SeqCst) + 1;
                reading.most.fetch_max(now, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(50)).await;
                reading.reading.fetch_sub(1, Ordering::SeqCst);
                if !std::path::Path::new(&req.path).is_file() {
                    return failure(StatusCode::NOT_FOUND, "not_found");
                }
                if reading.no_ffmpeg.load(Ordering::SeqCst) {
                    return failure(StatusCode::INTERNAL_SERVER_ERROR, "no_ffmpeg");
                }
                if reading.covers_time_out.load(Ordering::SeqCst) {
                    return failure(StatusCode::GATEWAY_TIMEOUT, "timeout");
                }
                if reading.covers_fail.load(Ordering::SeqCst) {
                    return failure(StatusCode::INTERNAL_SERVER_ERROR, "ffmpeg_failed");
                }
                ([(header::CONTENT_TYPE, "image/png")], PICTURE).into_response()
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

async fn app(stand: &Arc<Stand>) -> (TestApp, String) {
    let base = start_transcoder(stand.clone()).await;
    let app = TestApp::with_config(|c| c.transcoder_url = Some(base)).await;
    app.state.transcoder.start();
    assert!(app.state.transcoder.wait_ready(Duration::from_secs(10)).await);
    let token = app.setup_admin().await;
    // The files' own covers alone: nothing is asked of the internet.
    let r = app.put("/api/settings", &token, json!({"music_metadata": false, "book_metadata": false})).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    (app, token)
}

/// A track of the album Duke, with a cover in it or not: "Behind the Lines"
/// is its first.
fn track(app: &TestApp, name: &str, cover: bool) {
    let number = if name == "Behind the Lines" { "1" } else { "2" };
    let mut tags = json!({"album": "Duke", "album_artist": "Genesis", "title": name, "track": number});
    if cover {
        tags["cover"] = json!("yes");
    }
    let path = app.media.path().join(format!("music/Genesis/Duke/{name}.flac"));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, tags.to_string()).unwrap();
}

async fn scan(app: &TestApp, token: &str, lib: i64, force: bool) {
    let r = app.post(&format!("/api/libraries/{lib}/scan"), token, json!({"force": force})).await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{:?}", r.body);
    app.wait_for_scans().await;
}

async fn duke(app: &TestApp) -> i64 {
    sqlx::query_scalar("SELECT id FROM items WHERE kind = 'album' AND title = 'Duke'")
        .fetch_one(&app.state.db.read)
        .await
        .unwrap()
}

/// Whether the item shows the cover in its files.
async fn shown(app: &TestApp, token: &str, item: i64) -> bool {
    let r = app.get(&format!("/api/items/{item}/images/poster"), token).await;
    match r.status {
        StatusCode::OK => {
            assert_eq!(r.bytes, PICTURE);
            true
        }
        StatusCode::NOT_FOUND => false,
        status => panic!("{status}: {:?}", r.body),
    }
}

/// A cover that couldn't be read isn't asked for again with every request,
/// but is once its files are scanned again. Another file's is taken when one
/// is no good, but not right after one that took too long.
#[tokio::test]
async fn a_cover_that_could_not_be_read_is_read_later() {
    let stand = Arc::new(Stand::default());
    let (app, token) = app(&stand).await;
    track(&app, "Behind the Lines", true);
    track(&app, "Duchess", true);
    let lib = app.library(&token, "Music", "music", "music").await;
    let album = duke(&app).await;

    for (what, tried) in [(&stand.covers_time_out, 1), (&stand.covers_fail, 2)] {
        what.store(true, Ordering::SeqCst);
        // (A file's row says in seconds when it last changed.)
        tokio::time::sleep(Duration::from_millis(1100)).await;
        scan(&app, &token, lib, true).await;
        assert!(!shown(&app, &token, album).await);
        assert_eq!(stand.asked(), tried);
        assert!(!shown(&app, &token, album).await);
        assert_eq!(stand.asked(), 0, "not with every request");
        what.store(false, Ordering::SeqCst);
    }

    tokio::time::sleep(Duration::from_millis(1100)).await;
    scan(&app, &token, lib, true).await;
    assert!(shown(&app, &token, album).await);
    assert!(shown(&app, &token, album).await);
    assert_eq!(stand.asked(), 1, "kept once read");
}

/// Without FFmpeg no file is at fault: covers are shown as soon as it is
/// installed, with no scan and no wait.
#[tokio::test]
async fn covers_are_shown_once_ffmpeg_is_installed() {
    let stand = Arc::new(Stand::default());
    let (app, token) = app(&stand).await;
    track(&app, "Behind the Lines", true);
    track(&app, "Duchess", true);
    app.library(&token, "Music", "music", "music").await;
    let album = duke(&app).await;

    stand.no_ffmpeg.store(true, Ordering::SeqCst);
    assert!(!shown(&app, &token, album).await);
    assert_eq!(stand.asked(), 1, "the other file needs it as well");

    stand.no_ffmpeg.store(false, Ordering::SeqCst);
    assert!(shown(&app, &token, album).await);
}

/// A file gone since the scan doesn't keep the others' cover from being shown.
#[tokio::test]
async fn a_missing_file_leaves_the_cover_to_the_others() {
    let stand = Arc::new(Stand::default());
    let (app, token) = app(&stand).await;
    track(&app, "Behind the Lines", true);
    track(&app, "Duchess", true);
    app.library(&token, "Music", "music", "music").await;
    std::fs::remove_file(app.media.path().join("music/Genesis/Duke/Behind the Lines.flac")).unwrap();
    assert!(shown(&app, &token, duke(&app).await).await);
    assert_eq!(stand.asked(), 2);
}

/// The files' cover takes the place of a poster whose own file is gone, and
/// stays.
#[tokio::test]
async fn a_poster_that_is_gone_is_replaced() {
    let stand = Arc::new(Stand::default());
    let (app, token) = app(&stand).await;
    track(&app, "Duchess", true);
    app.library(&token, "Music", "music", "music").await;
    let album = duke(&app).await;
    sqlx::query("UPDATE items SET poster = ? WHERE id = ?")
        .bind(app.media_path("music/Genesis/Duke/cover.jpg"))
        .bind(album)
        .execute(&app.state.db.write)
        .await
        .unwrap();
    for _ in 0..2 {
        assert!(shown(&app, &token, album).await);
    }
    assert_eq!(stand.asked(), 1, "read once");
}

/// A picture beside the files that was away with its share, and is back while
/// the files' cover is read, stays the album's.
#[tokio::test]
async fn a_poster_that_comes_back_stays() {
    let stand = Arc::new(Stand::default());
    let (app, token) = app(&stand).await;
    track(&app, "Duchess", true);
    let beside = b"\x89PNG\r\n\x1a\nbeside";
    let file = app.media.path().join("music/Genesis/Duke/cover.png");
    std::fs::write(&file, beside).unwrap();
    app.library(&token, "Music", "music", "music").await;
    std::fs::remove_file(&file).unwrap();
    let uri = format!("/api/items/{}/images/poster", duke(&app).await);
    let back = async {
        while stand.asked.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        std::fs::write(&file, beside).unwrap();
    };
    let (r, ()) = tokio::join!(app.get(&uri, &token), back);
    assert_eq!((r.status, r.bytes.as_slice()), (StatusCode::OK, &beside[..]));
    let r = app.get(&uri, &token).await;
    assert_eq!((r.status, r.bytes.as_slice()), (StatusCode::OK, &beside[..]));
    assert_eq!(stand.asked(), 1);
}

/// A cover is kept although whoever asked for it stopped waiting.
#[tokio::test]
async fn a_cover_nobody_waits_for_is_kept() {
    let stand = Arc::new(Stand::default());
    let (app, token) = app(&stand).await;
    track(&app, "Duchess", true);
    app.library(&token, "Music", "music", "music").await;
    let album = duke(&app).await;
    let mut asking = Box::pin(shown(&app, &token, album));
    while stand.asked.load(Ordering::SeqCst) == 0 {
        assert!(tokio::time::timeout(Duration::from_millis(1), &mut asking).await.is_err(), "answered already");
    }
    drop(asking);
    assert!(shown(&app, &token, album).await);
    assert_eq!(stand.asked(), 1, "read once");
}

/// A page of albums asks for its covers together: they are read a few at a
/// time, so that none runs out of time in the transcoder's line.
#[tokio::test]
async fn covers_wait_their_turn() {
    let stand = Arc::new(Stand::default());
    let (app, token) = app(&stand).await;
    for album in 0..12 {
        let path = app.media.path().join(format!("music/Genesis/Album {album}/Song.flac"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let tags =
            json!({"album": format!("Album {album}"), "album_artist": "Genesis", "title": "Song", "cover": "yes"});
        std::fs::write(path, tags.to_string()).unwrap();
    }
    app.library(&token, "Music", "music", "music").await;
    let albums: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM items WHERE kind = 'album'").fetch_all(&app.state.db.read).await.unwrap();
    assert_eq!(albums.len(), 12);
    let all = futures::future::join_all(albums.iter().map(|album| shown(&app, &token, *album))).await;
    assert!(all.into_iter().all(|shown| shown));
    assert_eq!(stand.asked(), 12);
    assert!(stand.most.load(Ordering::SeqCst) <= 2);
}

/// Looking at an album before its files could be probed doesn't cost it its
/// cover.
#[tokio::test]
async fn an_album_seen_before_its_files_were_probed_gets_its_cover() {
    let stand = Arc::new(Stand::default());
    let (app, token) = app(&stand).await;
    track(&app, "Duchess", true);
    stand.probes_fail.store(true, Ordering::SeqCst);
    let lib = app.library(&token, "Music", "music", "music").await;
    assert!(!shown(&app, &token, duke(&app).await).await);

    stand.probes_fail.store(false, Ordering::SeqCst);
    scan(&app, &token, lib, false).await;
    assert!(shown(&app, &token, duke(&app).await).await);
}

/// A cover added to the files of an album that had none is shown after the
/// next scan, also where an older version noted that it had none.
#[tokio::test]
async fn a_cover_added_later_is_shown() {
    let stand = Arc::new(Stand::default());
    let (app, token) = app(&stand).await;
    track(&app, "Duchess", false);
    let lib = app.library(&token, "Music", "music", "music").await;
    let album = duke(&app).await;
    assert!(!shown(&app, &token, album).await);
    assert_eq!(stand.asked(), 0, "there is none to read");
    let notes = app.state.config.cache_dir().join("covers");
    std::fs::create_dir_all(&notes).unwrap();
    std::fs::write(notes.join(format!("{album}.none")), b"").unwrap();

    track(&app, "Duchess", true);
    scan(&app, &token, lib, false).await;
    assert_eq!(duke(&app).await, album);
    assert!(shown(&app, &token, album).await);
}

/// A picture beside the files wins over the one in them.
#[tokio::test]
async fn a_picture_in_the_folder_comes_first() {
    let stand = Arc::new(Stand::default());
    let (app, token) = app(&stand).await;
    track(&app, "Duchess", true);
    let beside = b"\x89PNG\r\n\x1a\nbeside";
    std::fs::write(app.media.path().join("music/Genesis/Duke/cover.png"), beside).unwrap();
    app.library(&token, "Music", "music", "music").await;
    let r = app.get(&format!("/api/items/{}/images/poster", duke(&app).await), &token).await;
    assert_eq!((r.status, r.bytes.as_slice()), (StatusCode::OK, &beside[..]));
    assert_eq!(stand.asked(), 0);
}
