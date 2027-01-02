//! Metadata providers end to end: libraries are scanned and their metadata
//! fetched from a local stand-in for TVmaze, TheTVDB, MusicBrainz, the
//! Cover Art Archive and fanart.tv that answers with the fixtures in
//! `tests/fixtures/providers`. Nothing leaves the machine: the pictures the
//! answers name are stored beforehand, as if downloaded by an earlier
//! refresh.

use crate::common;

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use parking_lot::Mutex;
use pley_transcoder_api::MediaInfo;
use serde_json::{Value, json};
use tower::ServiceExt;

use pley::providers::Endpoints;
use pley::providers::tvdb::PROJECT_KEY;
use pley::{AppState, Config};

const TVMAZE_SHOW: &str = include_str!("fixtures/providers/tvmaze_show.json");
const TVMAZE_EPISODES: &str = include_str!("fixtures/providers/tvmaze_episodes.json");
const TVMAZE_SEARCH: &str = include_str!("fixtures/providers/tvmaze_search.json");
const TVDB_SERIES: &str = include_str!("fixtures/providers/tvdb_series.json");
const TVDB_EPISODES: &str = include_str!("fixtures/providers/tvdb_episodes.json");
const MB_GROUP_SEARCH: &str = include_str!("fixtures/providers/musicbrainz_release_group_search.json");
const MB_ARTIST: &str = include_str!("fixtures/providers/musicbrainz_artist.json");
const MB_GENRES: &str = include_str!("fixtures/providers/musicbrainz_genres.txt");

const AUDNEXUS_BOOK: &str = include_str!("fixtures/providers/audnexus_book.json");
const OL_SEARCH: &str = include_str!("fixtures/providers/openlibrary_search.json");
const OL_WORK: &str = include_str!("fixtures/providers/openlibrary_work.json");

/// The TheTVDB key an administrator gives the stand-in.
const TEST_KEY: &str = "test-key";

const DISCOVERY: &str = "48117b90-a16e-34ca-a514-19c702df1158";
const DAFT_PUNK: &str = "056e4f3e-d505-4dad-8ec1-d04f521cbb56";
const FANART_THUMB: &str = "https://assets.fanart.tv/fanart/music/daft-punk-thumb.jpg";
const FANART_BACKGROUND: &str = "https://assets.fanart.tv/fanart/music/daft-punk-background.jpg";

// ------------------------------------------------------------------ stand-in services

type TvdbShow = (i64, &'static str, &'static [&'static str], i32, Option<&'static str>);

/// More of TheTVDB's shows: the id, the name, what else it is called (in
/// French first), the year and the IMDb id. It lacks a Signal Bay from 2003,
/// so a search for that one finds the first, as does one for The Ferrymen
/// without "(US)", whose IMDb id it lacks. Glass Harbor and Tin Harbor are its
/// English titles of Japanese shows ([`tvdb_show`]). TMDB and TVmaze have these shows too, by the
/// same ids, and leave out what TheTVDB tells their titles apart by ([`plain`]).
const TVDB_SHOWS: &[TvdbShow] = &[
    (290010, "Signal Bay", &["Signal Bay"], 1978, Some("tt0290010")),
    (290020, "The Ferrymen (US)", &["Les Passeurs", "The Ferrymen"], 2015, None),
    (290030, "Paper Tide (2022)", &["Paper Tide"], 2022, Some("tt0290030")),
    (290040, "Glass Harbor (2021)", &["Glass Harbor"], 2021, Some("tt0290040")),
    (290050, "Tin Harbor", &["Le Port"], 2013, None),
];

/// Shows that only TMDB has: the id, the title, the year and how popular it is.
/// The titles of two countries' shows of one name don't say which is which. In
/// another language than English it has Night Ferry without "(US)".
const TMDB_SHOWS: [(i64, &str, i32, i32); 3] =
    [(290101, "The Ledger", 2001, 20), (290102, "The Ledger", 2005, 80), (290103, "Night Ferry (US)", 2010, 10)];

fn plain(name: &str) -> &str {
    name.split(" (").next().unwrap_or(name)
}

/// What TheTVDB's search finds for `query`, of `year` when given: a name that
/// is only part of it, or that it is only part of, too, and what it has in
/// parentheses doesn't matter.
fn tvdb_search(query: &str, year: Option<&str>) -> Value {
    let found = TVDB_SHOWS.iter().filter(|(_, name, others, first, _)| {
        let named = |name: &&str| query.contains(name) || name.contains(plain(query));
        others.iter().chain([name]).any(named) && year.is_none_or(|year| year == first.to_string())
    });
    let found: Vec<Value> = found
        .map(|(id, name, others, year, _)| {
            json!({"tvdb_id": id.to_string(), "type": "series", "name": name, "aliases": others, "year": year.to_string()})
        })
        .collect();
    json!({"status": "success", "data": found})
}

fn tvdb_show(id: i64) -> Option<Value> {
    let (_, name, others, year, imdb) = TVDB_SHOWS.iter().find(|show| show.0 == id)?;
    let remote: Vec<Value> = imdb.iter().map(|imdb| json!({"id": imdb, "type": 2, "sourceName": "IMDB"})).collect();
    let (language, original) = match id {
        290040 => ("jpn", "Garasu no Minato"),
        290050 => ("jpn", "Buriki no Minato"),
        _ => ("eng", *name),
    };
    Some(json!({"status": "success", "data": {
        "id": id, "name": original, "year": year.to_string(), "firstAired": format!("{year}-03-01"),
        "originalLanguage": language, "image": null, "overview": "A show.", "remoteIds": remote,
        "translations": {"overviewTranslations": [], "nameTranslations": [
            {"language": "eng", "name": name}, {"language": "fra", "name": others[0]}
        ]}
    }}))
}

/// TMDB's answer on `path` in `language`: a show by its id, found by TheTVDB's
/// or IMDb's, or searched for by `query`.
fn tmdb_answer(path: &str, query: &str, language: &str) -> Option<Value> {
    let entry = |id: i64, name: &str, year: i32, popularity: i32| {
        json!({"id": id, "name": name, "original_name": name, "first_air_date": format!("{year}-03-01"),
            "popularity": popularity})
    };
    let own = TMDB_SHOWS.map(|(id, name, year, popularity)| {
        entry(id, if language.starts_with("en") { name } else { plain(name) }, year, popularity)
    });
    if path == "search/tv" {
        let found = own.iter().filter(|show| query.starts_with(plain(show["name"].as_str().unwrap())));
        return Some(json!({"results": found.collect::<Vec<_>>()}));
    }
    let show = |id: &str| {
        let known = TVDB_SHOWS.iter().find(|show| show.0.to_string() == id || show.4 == Some(id));
        known.map(|(id, name, _, year, _)| entry(*id, plain(name), *year, 1))
    };
    if let Some(id) = path.strip_prefix("find/") {
        return Some(json!({"tv_results": show(id).as_slice()}));
    }
    let id = path.strip_prefix("tv/")?;
    show(id).or_else(|| own.into_iter().find(|show| show["id"].as_i64() == id.parse().ok()))
}

fn tvmaze_show(id: i64) -> Option<Value> {
    let (_, name, _, year, imdb) = TVDB_SHOWS.iter().find(|show| show.0 == id)?;
    Some(json!({"id": id, "name": plain(name), "premiered": format!("{year}-03-01"),
        "externals": {"thetvdb": id, "imdb": imdb}}))
}

#[derive(Clone, Default)]
struct Mock {
    /// "GET /tvmaze/shows/4242?…" for every request.
    requests: Arc<Mutex<Vec<String>>>,
    tvdb_logins: Arc<AtomicUsize>,
}

impl Mock {
    fn requested(&self, prefix: &str) -> usize {
        self.requests.lock().iter().filter(|r| r.starts_with(prefix)).count()
    }
}

fn json_reply(body: &str) -> Response {
    ([(header::CONTENT_TYPE, "application/json")], body.to_owned()).into_response()
}

async fn record(State(mock): State<Mock>, req: Request<Body>, next: axum::middleware::Next) -> Response {
    let line = format!("{} {}", req.method(), req.uri());
    mock.requests.lock().push(line);
    next.run(req).await
}

fn tvdb_authorized(headers: &HeaderMap) -> bool {
    // The first token "expires" right away, so pley has to log in again.
    headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).is_some_and(|v| v == "Bearer token-2")
}

async fn start_mock() -> (Mock, String) {
    let mock = Mock::default();
    let app = Router::new()
        // TVmaze
        .route(
            "/tvmaze/search/shows",
            get(|Query(q): Query<Vec<(String, String)>>| async move {
                let wanted = q.iter().any(|(k, v)| k == "q" && v == "Harbour Lights");
                if wanted { json_reply(TVMAZE_SEARCH) } else { json_reply("[]") }
            }),
        )
        .route(
            "/tvmaze/lookup/shows",
            get(|Query(q): Query<Vec<(String, String)>>| async move {
                let asked = q.iter().find(|(k, _)| k == "thetvdb").and_then(|(_, id)| tvmaze_show(id.parse().ok()?));
                let Some(show) = asked else { return StatusCode::NOT_FOUND.into_response() };
                let location = format!("/tvmaze/shows/{}", show["id"]);
                (StatusCode::MOVED_PERMANENTLY, [(header::LOCATION, location)]).into_response()
            }),
        )
        .route(
            "/tvmaze/shows/{id}",
            get(|Path(id): Path<i64>| async move {
                match tvmaze_show(id) {
                    _ if id == 4242 => json_reply(TVMAZE_SHOW),
                    Some(show) => axum::Json(show).into_response(),
                    None => StatusCode::NOT_FOUND.into_response(),
                }
            }),
        )
        .route("/tvmaze/shows/{id}/episodes", get(|| async { json_reply(TVMAZE_EPISODES) }))
        // TheTVDB
        .route(
            "/tvdb/login",
            post(|State(mock): State<Mock>, body: axum::Json<Value>| async move {
                // The administrator's key, which takes no PIN, or Pley's,
                // which takes one or none.
                let key = body["apikey"].as_str().unwrap_or_default();
                if !(key == PROJECT_KEY || key == TEST_KEY && body.get("pin").is_none()) {
                    return StatusCode::UNAUTHORIZED.into_response();
                }
                let n = mock.tvdb_logins.fetch_add(1, Ordering::SeqCst) + 1;
                axum::Json(json!({ "status": "success", "data": { "token": format!("token-{n}") } })).into_response()
            }),
        )
        .route(
            "/tvdb/series/{id}/extended",
            get(|Path(id): Path<i64>, headers: HeaderMap| async move {
                if !tvdb_authorized(&headers) {
                    return StatusCode::UNAUTHORIZED.into_response();
                }
                tvdb_show(id).map_or_else(|| json_reply(TVDB_SERIES), |show| axum::Json(show).into_response())
            }),
        )
        .route(
            "/tvdb/series/{id}/episodes/default",
            get(|Path(id): Path<i64>, headers: HeaderMap| async move {
                if !tvdb_authorized(&headers) {
                    StatusCode::UNAUTHORIZED.into_response()
                } else if tvdb_show(id).is_some() {
                    json_reply(r#"{"status": "success", "data": {"episodes": []}}"#)
                } else {
                    json_reply(TVDB_EPISODES)
                }
            }),
        )
        .route(
            "/tvdb/search",
            get(|Query(q): Query<Vec<(String, String)>>, headers: HeaderMap| async move {
                if !tvdb_authorized(&headers) {
                    return StatusCode::UNAUTHORIZED.into_response();
                }
                let asked = |key: &str| q.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
                axum::Json(tvdb_search(asked("query").unwrap_or_default(), asked("year"))).into_response()
            }),
        )
        .route(
            "/tvdb/search/remoteid/{id}",
            get(|Path(imdb): Path<String>, headers: HeaderMap| async move {
                if !tvdb_authorized(&headers) {
                    return StatusCode::UNAUTHORIZED.into_response();
                }
                let found = TVDB_SHOWS.iter().filter(|show| show.4 == Some(imdb.as_str()));
                let found: Vec<Value> = found.map(|show| json!({"series": {"id": show.0}})).collect();
                axum::Json(json!({"status": "success", "data": found})).into_response()
            }),
        )
        // TMDB
        .route(
            "/tmdb/{*path}",
            get(|Path(path): Path<String>, Query(q): Query<Vec<(String, String)>>| async move {
                let given = |name| q.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str()).unwrap_or_default();
                tmdb_answer(&path, given("query"), given("language"))
                    .map_or_else(|| StatusCode::NOT_FOUND.into_response(), |answer| axum::Json(answer).into_response())
            }),
        )
        // MusicBrainz and the Cover Art Archive
        .route("/mb/genre/all", get(|| async { MB_GENRES }))
        .route(
            "/mb/release-group",
            get(|Query(q): Query<Vec<(String, String)>>| async move {
                let query = q.iter().find(|(k, _)| k == "query").map(|(_, v)| v.as_str()).unwrap_or_default();
                if query == r#"releasegroup:"Discovery" AND artist:"Daft Punk""# {
                    json_reply(MB_GROUP_SEARCH)
                } else {
                    json_reply(r#"{"release-groups": []}"#)
                }
            }),
        )
        .route(
            "/mb/artist/{id}",
            get(|Path(id): Path<String>| async move {
                if id == DAFT_PUNK { json_reply(MB_ARTIST) } else { StatusCode::NOT_FOUND.into_response() }
            }),
        )
        // Audnexus and Open Library, with invented books. The Lantern Sea's
        // ASIN isn't sold in the United Kingdom's region; B0BROKEN01 is
        // asked while Audnexus fails.
        .route(
            "/audnexus/books/{asin}",
            get(|Path(asin): Path<String>, Query(q): Query<Vec<(String, String)>>, headers: HeaderMap| async move {
                let us = q.iter().any(|(k, v)| k == "region" && v == "us");
                if asin == "B0BROKEN01" {
                    StatusCode::BAD_GATEWAY.into_response()
                } else if asin == "B0LANTERN1" && us {
                    // The cover's address is the stand-in's own.
                    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or_default();
                    json_reply(&AUDNEXUS_BOOK.replace("BASE", &format!("http://{host}")))
                } else {
                    StatusCode::NOT_FOUND.into_response()
                }
            }),
        )
        .route(
            "/ol/search.json",
            get(|Query(q): Query<Vec<(String, String)>>| async move {
                let asked = |key: &str, value: &str| q.iter().any(|(k, v)| k == key && v == value);
                if asked("title", "Small Hours") || asked("q", "key:/works/OL3W") {
                    json_reply(OL_SEARCH)
                } else if asked("q", "key:/works/OL9W") {
                    // A work looked up by its id, for Fix Match.
                    json_reply(
                        r#"{"numFound": 1, "docs": [{"key": "/works/OL9W", "title": "Collected Nights",
                            "author_name": ["Imogen Vale"], "first_publish_year": 1999, "cover_i": 11}]}"#,
                    )
                } else {
                    json_reply(r#"{"numFound": 0, "docs": []}"#)
                }
            }),
        )
        .route(
            "/ol/works/{id}",
            get(|Path(id): Path<String>| async move {
                match id.as_str() {
                    "OL3W.json" => json_reply(OL_WORK),
                    "OL9W.json" => json_reply(
                        r#"{"key": "/works/OL9W", "title": "Collected Nights", "description": "Every night, collected.",
                            "covers": [11, -1, 12, 11]}"#,
                    ),
                    _ => StatusCode::NOT_FOUND.into_response(),
                }
            }),
        )
        // fanart.tv: Daft Punk's pictures, for one personal (client) key
        .route(
            "/fanart/music/{mbid}",
            get(|Path(mbid): Path<String>, headers: HeaderMap| async move {
                let key = headers.get("client-key").and_then(|k| k.to_str().ok());
                if key == Some("down-key") {
                    StatusCode::INTERNAL_SERVER_ERROR.into_response()
                } else if key != Some("fanart-key") {
                    StatusCode::UNAUTHORIZED.into_response()
                } else if mbid == DAFT_PUNK {
                    json_reply(&format!(
                        r#"{{"name": "Daft Punk", "mbid_id": "{DAFT_PUNK}",
                            "artistthumb": [{{"id": "1", "url": "{FANART_THUMB}", "likes": "4"}}],
                            "artistbackground": [{{"id": "2", "url": "{FANART_BACKGROUND}", "likes": "1"}}]}}"#
                    ))
                } else {
                    StatusCode::NOT_FOUND.into_response()
                }
            }),
        )
        .layer(axum::middleware::from_fn_with_state(mock.clone(), record))
        .with_state(mock.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr: SocketAddr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (mock, format!("http://{addr}"))
}

// ------------------------------------------------------------------ pley

struct TestApp {
    router: Router,
    state: AppState,
    media: tempfile::TempDir,
    _data: tempfile::TempDir,
}

impl TestApp {
    /// pley talking to the stand-in services at `base`.
    async fn new(base: &str) -> Self {
        Self::with_endpoints(Endpoints {
            tvmaze: format!("{base}/tvmaze"),
            tvdb: format!("{base}/tvdb"),
            musicbrainz: format!("{base}/mb"),
            cover_art: format!("{base}/caa"),
            fanart: format!("{base}/fanart"),
            tmdb: format!("{base}/tmdb"),
            tmdb_images: format!("{base}/tmdb-images"),
            opensubtitles: format!("{base}/opensubtitles"),
            audnexus: format!("{base}/audnexus"),
            openlibrary: format!("{base}/ol"),
            openlibrary_covers: format!("{base}/olcovers"),
        })
        .await
    }

    async fn with_endpoints(endpoints: Endpoints) -> Self {
        let data = common::tempdir();
        let mut config = Config::for_data_dir(data.path());
        config.transcoder_path = Some(data.path().join("no-transcoder-in-tests"));
        config.metadata_endpoints = Some(endpoints);
        let state = common::start(config).await;
        let router = common::openapi::described(pley::api::router(state.clone()));
        Self { router, state, media: tempfile::tempdir().unwrap(), _data: data }
    }

    /// Store a picture for every image URL in `texts`, as if downloaded
    /// before: refreshes find them and download nothing.
    async fn seed_pictures(&self, texts: &[&str]) {
        let urls = regex::Regex::new(r#"https://[^"\s]+\.jpg"#).unwrap();
        for text in texts {
            for url in urls.find_iter(text) {
                self.seed_picture(url.as_str()).await;
            }
        }
    }

    async fn seed_picture(&self, url: &str) {
        // JPEG magic and the URL: a different picture for each URL.
        let mut bytes = b"\xff\xd8\xff\xe0".to_vec();
        bytes.extend_from_slice(url.as_bytes());
        let blob = self.state.store.put(&bytes, "jpg").await.unwrap();
        sqlx::query("INSERT OR REPLACE INTO remote_images (url, blob, fetched_at) VALUES (?, ?, 0)")
            .bind(url)
            .bind(blob)
            .execute(&self.state.db.write)
            .await
            .unwrap();
    }

    fn media_file(&self, rel: &str) {
        let path = self.media.path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, vec![7u8; 2048]).unwrap();
    }

    async fn call(&self, method: Method, uri: &str, token: Option<&str>, body: Option<Value>) -> (StatusCode, Value) {
        let mut req = Request::builder().method(method).uri(uri);
        if let Some(token) = token {
            req = req.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let req = match body {
            Some(b) => req.header(header::CONTENT_TYPE, "application/json").body(Body::from(b.to_string())).unwrap(),
            None => req.body(Body::empty()).unwrap(),
        };
        let resp = self.router.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 16 * 1024 * 1024).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn get(&self, uri: &str, token: &str) -> Value {
        let (status, body) = self.call(Method::GET, uri, Some(token), None).await;
        assert_eq!(status, StatusCode::OK, "GET {uri}: {body}");
        body
    }

    async fn setup_admin(&self) -> String {
        let (status, body) = self
            .call(
                Method::POST,
                "/api/setup",
                None,
                Some(
                    json!({"username": "admin", "password": "secret-one", "setup_code": self.state.auth.setup.shown()}),
                ),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["token"].as_str().unwrap().to_owned()
    }

    async fn wait_for_scans(&self) {
        // Long enough for the real services too (MusicBrainz: a request a second).
        for _ in 0..2400 {
            if self.state.scanner.statuses().is_empty() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("scan did not finish");
    }

    async fn library(&self, token: &str, kind: &str, rel: &str) -> i64 {
        let path = self.media.path().join(rel);
        std::fs::create_dir_all(&path).unwrap();
        let body = json!({"name": rel, "kind": kind, "paths": [path.to_string_lossy()]});
        let (status, body) = self.call(Method::POST, "/api/libraries", Some(token), Some(body)).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        self.wait_for_scans().await;
        body["id"].as_i64().unwrap()
    }

    /// Scans a library again, every file of it when `force`.
    async fn scan(&self, token: &str, lib: i64, force: bool) {
        let uri = format!("/api/libraries/{lib}/scan");
        let (status, body) = self.call(Method::POST, &uri, Some(token), Some(json!({"force": force}))).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");
        self.wait_for_scans().await;
    }

    /// Renames a folder once its files were fingerprinted: a scan knows them by
    /// that after, and Windows moves no folder with a file that is being read.
    async fn rename(&self, from: &str, to: &str) {
        self.state.store.fingerprint_pending().await;
        let [from, to] = [from, to].map(|path| self.media.path().join(path));
        for _ in 0..100 {
            if std::fs::rename(&from, &to).is_ok() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        std::fs::rename(&from, &to).unwrap();
    }

    /// The show and the episode that the file `rel` is in, its folders parted
    /// by `/` on Windows too.
    async fn file_in(&self, rel: &str) -> (i64, i64) {
        sqlx::query_as(
            r"SELECT e.grandparent_id, e.id FROM media_files f JOIN items e ON e.id = f.item_id
              WHERE instr(replace(f.path, '\', '/'), ?) > 0",
        )
        .bind(format!("/{rel}"))
        .fetch_one(&self.state.db.read)
        .await
        .unwrap_or_else(|err| panic!("{rel}: {err}"))
    }

    /// The id of each show at its source: TMDB's, or TheTVDB's.
    async fn source_ids(&self) -> Vec<Option<i64>> {
        sqlx::query_scalar("SELECT COALESCE(tmdb_id, tvdb_id) FROM items WHERE kind = 'show'")
            .fetch_all(&self.state.db.read)
            .await
            .unwrap()
    }

    async fn change_settings(&self, token: &str, change: Value) {
        let (status, body) = self.call(Method::PUT, "/api/settings", Some(token), Some(change)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        self.wait_for_scans().await;
    }

    /// The title and year of each show as its source gives them.
    async fn titles(&self) -> Vec<(String, Option<i64>)> {
        sqlx::query_as("SELECT title, year FROM items WHERE kind = 'show' ORDER BY id")
            .fetch_all(&self.state.db.read)
            .await
            .unwrap()
    }

    /// What was done with an episode: whether it was watched, and its rating.
    async fn done_with(&self, token: &str, episode: i64) -> (bool, Value) {
        let state = self.get(&format!("/api/items/{episode}"), token).await["user_state"].take();
        (state["watched"].as_bool().unwrap_or(false), state["rating"].clone())
    }

    /// The only top-level item of a library.
    async fn single_item(&self, token: &str, lib: i64) -> Value {
        let list = self.get(&format!("/api/libraries/{lib}/items"), token).await;
        let items = list["items"].as_array().unwrap();
        assert_eq!(items.len(), 1, "{list}");
        self.get(&format!("/api/items/{}", items[0]["id"]), token).await
    }

    async fn children(&self, token: &str, id: &Value) -> Vec<Value> {
        self.get(&format!("/api/items/{id}/children"), token).await["items"].as_array().unwrap().clone()
    }

    async fn musicbrainz_id(&self, id: &Value) -> Option<String> {
        sqlx::query_scalar("SELECT musicbrainz_id FROM items WHERE id = ?")
            .bind(id.as_i64().unwrap())
            .fetch_one(&self.state.db.read)
            .await
            .unwrap()
    }
}

fn names(credits: &Value) -> Vec<(String, String, Option<String>)> {
    credits
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["name"].as_str().unwrap().to_owned(),
                c["role"].as_str().unwrap().to_owned(),
                c["character"].as_str().map(str::to_owned),
            )
        })
        .collect()
}

fn titled<'a>(items: &'a [Value], title: &str) -> &'a Value {
    items.iter().find(|i| i["title"] == title).unwrap_or_else(|| panic!("no {title} in {items:?}"))
}

#[tokio::test]
async fn shows_from_tvmaze_then_thetvdb_by_automatic() {
    let (mock, base) = start_mock().await;
    let app = TestApp::new(&base).await;
    app.seed_pictures(&[TVMAZE_SHOW, TVMAZE_EPISODES, TVDB_SERIES, TVDB_EPISODES]).await;
    let token = app.setup_admin().await;
    app.media_file("tv/Harbour Lights (2015)/Season 01/Harbour Lights - S01E01.mkv");
    app.media_file("tv/Harbour Lights (2015)/Season 01/Harbour Lights - S01E02.mkv");
    app.media_file("tv/Harbour Lights (2015)/Specials/Harbour Lights - S00E01.mkv");

    // TVmaze, chosen.
    let (status, body) =
        app.call(Method::PUT, "/api/settings", Some(&token), Some(json!({"tv_metadata": "tvmaze"}))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let lib = app.library(&token, "shows", "tv").await;
    let show = app.single_item(&token, lib).await;
    assert_eq!(show["title"], "Harbour Lights");
    assert_eq!(
        show["summary"],
        "Harbour Lights follows coastguard Nell Ward & her brother as storms bring old secrets ashore.\n\nFilmed in Cornwall."
    );
    assert_eq!((show["year"].as_i64(), show["release_date"].as_str()), (Some(2015), Some("2015-09-14")));
    assert_eq!(show["genres"], json!(["Drama", "Mystery"]));
    assert_eq!(show["studio"], "BBC One");
    assert_eq!(show["rating"], 7.9);
    assert!(show["poster_url"].is_string() && show["backdrop_url"].is_string(), "{show}");
    assert_eq!(
        names(&show["cast"]),
        [
            ("Mara Quinn".to_owned(), "actor".to_owned(), Some("Nell Ward".to_owned())),
            ("Daniel Rees".to_owned(), "actor".to_owned(), Some("Tom Ward".to_owned())),
            ("Ivo Pell".to_owned(), "actor".to_owned(), Some("The Lighthouse (voice)".to_owned())),
        ]
    );
    assert!(show["cast"][0]["photo_url"].is_string());
    assert_eq!(names(&show["crew"]), [("Owen Tregarthen".to_owned(), "creator".to_owned(), None)]);

    let seasons = app.children(&token, &show["id"]).await;
    let first = titled(&seasons, "Season 1");
    assert_eq!(app.get(&format!("/api/items/{}", first["id"]), &token).await["summary"], "Nell comes home.");
    let episodes = app.children(&token, &first["id"]).await;
    let pilot = titled(&episodes, "The Wreck");
    assert_eq!(pilot["summary"], "A boat runs aground in the fog.");
    assert_eq!(pilot["release_date"], "2015-09-14");
    assert!(pilot["thumb_url"].is_string());
    titled(&episodes, "Undertow");
    // TVmaze's specials, numbered by air date.
    let specials = app.children(&token, &titled(&seasons, "Specials")["id"]).await;
    titled(&specials, "A Harbour Christmas");
    assert_eq!(mock.requested("GET /tvmaze/search/shows"), 1);
    assert_eq!(mock.requested("GET /tvmaze/shows/4242/episodes?specials=1"), 1);

    // A hand edit outlives the next source.
    let (status, _) = app
        .call(Method::PATCH, &format!("/api/items/{}", show["id"]), Some(&token), Some(json!({"summary": "Mine."})))
        .await;
    assert_eq!(status, StatusCode::OK);

    // Automatic without a TMDB key: TheTVDB, with Pley's key. In the UK,
    // with titles in US English: the ratings are the UK's.
    let settings = json!({"tv_metadata": "auto", "country": "GB"});
    let (status, body) = app.call(Method::PUT, "/api/settings", Some(&token), Some(settings)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!((body["tv_metadata"].as_str(), body["tvdb_api_key"].as_str()), (Some("auto"), Some("")));
    app.wait_for_scans().await;

    let show = app.single_item(&token, lib).await;
    assert_eq!(show["summary"], "Mine.");
    // TVmaze has no content ratings; TheTVDB does, the server's country's.
    assert_eq!(show["content_rating"], "12");
    assert_eq!(names(&show["cast"])[0], ("Mara Quinn".to_owned(), "actor".to_owned(), Some("Nell Ward".to_owned())));
    assert_eq!(names(&show["crew"]), [("Owen Tregarthen".to_owned(), "creator".to_owned(), None)]);
    let seasons = app.children(&token, &show["id"]).await;
    let specials = app.children(&token, &titled(&seasons, "Specials")["id"]).await;
    titled(&specials, "A Harbour Christmas");
    // Found by the TheTVDB id TVmaze knew; the first token was refused once.
    assert_eq!(mock.requested("GET /tvdb/search"), 0);
    assert_eq!(mock.requested("GET /tvdb/series/290001/extended"), 2);
    assert_eq!(mock.tvdb_logins.load(Ordering::SeqCst), 2);

    // TheTVDB has no ratings, and leaves what it has no value for as it is:
    // an edit reset is what the show had, not the edit for good.
    let path = format!("/api/items/{}", show["id"]);
    let (status, edited) = app.call(Method::PATCH, &path, Some(&token), Some(json!({"rating": 2}))).await;
    assert_eq!((status, &edited["rating"]), (StatusCode::OK, &json!(2.0)), "{edited}");
    let (status, _) = app.call(Method::POST, &format!("{path}/refresh"), Some(&token), None).await;
    assert!(status.is_success());
    for _ in 0..200 {
        if mock.requested("GET /tvdb/series/290001/extended") > 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let (status, reset) = app.call(Method::DELETE, &format!("{path}/edits"), Some(&token), None).await;
    assert_eq!((status, &reset["rating"], &reset["locked_fields"]), (StatusCode::OK, &json!(7.9), &json!([])));
    assert_ne!(reset["summary"], "Mine.", "TheTVDB's, which it was fetched under");
}

/// Folders of different names are one show by the match of any source, also
/// when one of them has another source's id too.
#[tokio::test]
async fn folders_matched_by_any_source_are_one_show() {
    for source in ["tvmaze", "tvdb"] {
        let (_mock, base) = start_mock().await;
        let app = TestApp::new(&base).await;
        app.seed_pictures(&[TVMAZE_SHOW, TVMAZE_EPISODES, TVDB_SERIES, TVDB_EPISODES]).await;
        let token = app.setup_admin().await;
        let (status, body) =
            app.call(Method::PUT, "/api/settings", Some(&token), Some(json!({"tv_metadata": source}))).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        // TheTVDB is asked by the ids in the names, TVmaze by the titles.
        app.media_file("tv/Harbour Lights (2015) {tvdb-290001}/Season 01/Harbour Lights - S01E01.mkv");
        app.media_file("tv/Harbour.Lights {tvdb-290001}/Season 01/Harbour Lights - S01E02.mkv");
        app.media_file("tv/Harbour Lights {tvdb-290001} {tmdb-5}/Specials/Harbour Lights - S00E01.mkv");
        let lib = app.library(&token, "shows", "tv").await;
        let show = app.single_item(&token, lib).await;
        assert_eq!(show["title"], "Harbour Lights", "{source}");
        let seasons = app.children(&token, &show["id"]).await;
        assert_eq!(seasons.len(), 2, "{source}: {seasons:?}");
        let first = app.children(&token, &titled(&seasons, "Season 1")["id"]).await;
        assert_eq!(first.len(), 2, "{source}: {first:?}");
    }
}

/// The file of a show folder's first episode, or of a season's release.
fn first_of(folder: &str) -> String {
    match folder.split_once(".S01.") {
        Some((show, rest)) => format!("tv/{folder}/{show}.S01E01.{rest}.mkv"),
        None => format!("tv/{folder}/Season 01/Episode S01E01.mkv"),
    }
}

/// Two shows of one name stay two when a source, which lacks one of them,
/// gives both folders the same id: their years differ, or one of them lacks
/// what the source's title tells them apart by. Whichever came first, each
/// keeps what was done with it, and the next scans leave them so.
#[tokio::test]
async fn two_shows_a_source_gave_one_id_stay_two() {
    for [a, b] in [["Signal Bay (1978)", "Signal Bay (2003)"], ["The Ferrymen", "The Ferrymen (US)"]] {
        for [first, second] in [[a, b], [b, a]] {
            let (_mock, base) = start_mock().await;
            let app = TestApp::new(&base).await;
            let token = app.setup_admin().await;
            app.media_file(&first_of(first));
            let lib = app.library(&token, "shows", "tv").await;
            let (show, episode) = app.file_in(&first_of(first)).await;
            let uri = format!("/api/items/{episode}/watched");
            assert_eq!(app.call(Method::POST, &uri, Some(&token), Some(json!({}))).await.0, StatusCode::NO_CONTENT);
            app.media_file(&first_of(second));
            let mut other = None;
            for force in [false, false, true] {
                app.scan(&token, lib, force).await;
                assert_eq!(app.file_in(&first_of(first)).await, (show, episode), "{first}, then {second}");
                let found = app.file_in(&first_of(second)).await;
                assert_eq!(*other.get_or_insert(found), found, "{first}, then {second}");
                assert!(found.0 != show && found.1 != episode, "{first}, then {second}: one show");
                let ids = app.source_ids().await;
                assert!(ids.len() == 2 && ids[0].is_some() && ids[0] == ids[1], "the source gave them one id: {ids:?}");
                for (episode, watched) in [(episode, true), (found.1, false)] {
                    let item = app.get(&format!("/api/items/{episode}"), &token).await;
                    assert_eq!(item["user_state"]["watched"].as_bool().unwrap_or(false), watched, "{item}");
                }
            }
        }
    }
}

/// A search also finds a show whose name is only part of the folder's, or that
/// has more than it: a show's shorts, or its remake in another country, stay a
/// show of their own. Not a folder of a season, nor one by another name of the
/// show.
#[tokio::test]
async fn a_folder_named_as_another_show_is_stays_apart() {
    for (first, second, shows) in [
        ("Signal Bay", "Signal Bay Shorts", 2),
        ("The Ferrymen (US)", "The Ferrymen Shorts", 2),
        ("Signal Bay (1978)", "Signal Bay Australia (1979)", 2),
        ("The Ferrymen (US)", "Ferrymen (2015)", 2),
        ("Ferrymen (2015)", "Ferrymen", 1),
        ("Signal Bay", "Signal Bay (1978)", 1),
        ("Signal Bay", "Signal.Bay.S01.1080p.WEB-GRP", 1),
        ("Signal Bay", "Signal.Bay.S01.GERMAN.DL.1080p.WEB-GRP", 1),
        ("Signal Bay", "Signal.Bay.S00.1080p.WEB-GRP", 1),
        ("Signal Bay", "Signal Bay Specials", 2),
        ("The Ferrymen", "The.Ferrymen.S01.1080p.WEB-GRP", 1),
        ("The Ferrymen (US)", "The.Ferrymen.S01.1080p.WEB-GRP", 2),
        ("The Ferrymen (US)", "Les Passeurs", 1),
        ("Signal Bay", "Signal Bay Shorts {tvdb-290010}", 1),
        ("The Ferrymen (US)", "Ferrymen {tvdb-290020}", 1),
    ] {
        become_shows([(first, None), (second, None)], shows).await;
    }
    // Nor does the title in another language have anything of their names.
    for (first, second, shows) in [
        ("Tin Harbor (2013)", "Tin Harbor Shorts", 2),
        ("Tin Harbor", "Le Port", 1),
        ("Le Port", "Le Port Shorts", 2),
        // An id says which show its own folder is.
        ("Tin Harbor (2013) {tvdb-290050}", "Tin Harbor Shorts", 2),
        ("Tin Harbor (2013) {tvdb-290050}", "Le Port", 1),
        ("Tin Harbor (2013) {tvdb-290050}", "Tin Harbor Shorts {tvdb-290050}", 1),
        ("Le Port", "Le Port Shorts {tvdb-290050}", 1),
    ] {
        let french = json!({"metadata_language": "fr-FR"});
        become_shows_with(french, [(first, None), (second, None)], shows).await;
    }
}

/// A folder whose match is in doubt doesn't keep those apart that came before
/// and after it, nor does one of them take it along.
#[tokio::test]
async fn a_folder_in_doubt_leaves_the_others_one_show() {
    let (_mock, base) = start_mock().await;
    let app = TestApp::new(&base).await;
    let token = app.setup_admin().await;
    let folders = ["Signal Bay", "Signal Bay (2003)", "Signal Bay (1978)"];
    app.media_file(&first_of(folders[0]));
    let lib = app.library(&token, "shows", "tv").await;
    for folder in &folders[1..] {
        app.media_file(&first_of(folder));
        app.scan(&token, lib, false).await;
    }
    for force in [false, true] {
        let mut shows = Vec::new();
        for folder in folders {
            shows.push(app.file_in(&first_of(folder)).await.0);
        }
        assert!(shows[0] == shows[2] && shows[0] != shows[1], "{shows:?}");
        app.scan(&token, lib, force).await;
    }
}

/// Folders that name the match's id are one show, also when one of them lacks
/// the year that the source's title has. So is a folder kept apart for that
/// once it says which show it is: by the year, or by the id in its name or its
/// `tvshow.nfo`, after it was matched too.
#[tokio::test]
async fn a_folder_that_says_which_show_it_is_joins_it() {
    let by_ids = ["Paper Tide (2022) {tvdb-290030}", "Paper Tide {tvdb-290030}"];
    for way in ["ids from the start", "year", "id", "nfo"] {
        let (_mock, base) = start_mock().await;
        let app = TestApp::new(&base).await;
        let token = app.setup_admin().await;
        let from_the_start = way == "ids from the start";
        let [whole, mut plain] = if from_the_start { by_ids } else { ["Paper Tide (2022)", "Paper Tide"] };
        app.media_file(&first_of(whole));
        app.media_file(&first_of(plain));
        let lib = app.library(&token, "shows", "tv").await;
        if !from_the_start {
            assert_ne!(app.file_in(&first_of(whole)).await.0, app.file_in(&first_of(plain)).await.0, "{way}");
        }
        match way {
            "year" => {
                app.rename("tv/Paper Tide", "tv/Paper.Tide.2022").await;
                plain = "Paper.Tide.2022";
            }
            "id" => {
                app.rename("tv/Paper Tide", "tv/Paper Tide {tvdb-290030}").await;
                plain = "Paper Tide {tvdb-290030}";
            }
            "nfo" => {
                let nfo = "<tvshow><uniqueid type=\"tvdb\" default=\"true\">290030</uniqueid></tvshow>";
                std::fs::write(app.media.path().join("tv/Paper Tide/tvshow.nfo"), nfo).unwrap();
            }
            _ => {}
        }
        for force in [false, false, true] {
            app.scan(&token, lib, force).await;
            let [one, other] = [app.file_in(&first_of(whole)).await, app.file_in(&first_of(plain)).await];
            assert_eq!(one, other, "{way}");
            assert_eq!(app.single_item(&token, lib).await["title"], "Paper Tide (2022)", "{way}");
        }
    }
}

/// A show folder, with a file in it that says something of the show.
type Folder = (&'static str, Option<(&'static str, String)>);

fn nfo(fields: &str) -> Option<(&'static str, String)> {
    Some(("tvshow.nfo", format!("<tvshow>{fields}</tvshow>")))
}

fn plexmatch(lines: &str) -> Option<(&'static str, String)> {
    Some((".plexmatch", lines.to_owned()))
}

/// Folders that TheTVDB gives one id are `shows` shows, whichever came first
/// and after each scan that follows.
async fn become_shows(folders: [Folder; 2], shows: usize) {
    become_shows_with(json!({}), folders, shows).await;
}

/// As [`become_shows`], with these settings.
async fn become_shows_with(settings: Value, folders: [Folder; 2], shows: usize) {
    let [first, second] = &folders;
    for [one, other] in [[first, second], [second, first]] {
        let (_mock, base) = start_mock().await;
        let app = TestApp::new(&base).await;
        let token = app.setup_admin().await;
        app.change_settings(&token, settings.clone()).await;
        let add = |(folder, file): &Folder| {
            app.media_file(&first_of(folder));
            if let Some((name, text)) = file {
                std::fs::write(app.media.path().join("tv").join(folder).join(name), text).unwrap();
            }
        };
        add(one);
        let lib = app.library(&token, "shows", "tv").await;
        add(other);
        for force in [false, false, true] {
            app.scan(&token, lib, force).await;
            let same = app.file_in(&first_of(one.0)).await.0 == app.file_in(&first_of(other.0)).await.0;
            assert_eq!(same, shows == 1, "{one:?}, then {other:?}");
            let ids = app.source_ids().await;
            assert!(ids.len() == shows && ids.iter().all(|id| id.is_some() && *id == ids[0]), "{ids:?}");
        }
    }
}

/// NFO files without an id, whose title and year take the place of the
/// source's, don't make one show of two: their years differ, or only the other
/// folder's details have the title as the source gives it. They don't keep the
/// folders of one show apart either, when their years are the same or off by
/// one, or when both have the match's id. Two titles of their own do: the
/// source's, which neither has then, may be that of a third show.
#[tokio::test]
async fn nfo_files_without_an_id_keep_two_shows_apart() {
    let titled = |title: &str, rest: &str| nfo(&format!("<title>{title}</title>{rest}"));
    let year = |title: &str, year: i32| titled(title, &format!("<year>{year}</year>"));
    let aired = |title: &str, date: &str| titled(title, &format!("<premiered>{date}</premiered>"));
    let with_id =
        |year: i32| titled("Signal Bay", &format!("<year>{year}</year><uniqueid type=\"tvdb\">290010</uniqueid>"));
    let (bay, tide) = ("Signal Bay", "Paper Tide");
    let own = |folder: &'static str, rest: &str| (folder, titled(folder, rest));
    let ferrymen = "<uniqueid type=\"tvdb\">290020</uniqueid>";
    for (first, second, shows) in [
        (("Signal Bay (1978)", year(bay, 1978)), ("Signal Bay (2003)", year(bay, 2003)), 2),
        (("Signal Bay (1978)", None), ("Signal Bay (2003)", year(bay, 2003)), 2),
        (("Signal Bay (1978)", year(bay, 1978)), ("Signal Bay (2003)", None), 2),
        (("Signal Bay", None), ("Signal Bay Remade", year(bay, 2003)), 2),
        (("Signal Bay (1978)", aired(bay, "1978-03-01")), ("Signal Bay (2003)", aired(bay, "2003-10-18")), 2),
        (("Paper Tide (2022)", None), ("Paper Tide", year(tide, 1999)), 2),
        (("Paper Tide (2022)", None), ("Paper Tide", aired(tide, "1999-10-20")), 2),
        (("Paper Tide (2022)", None), ("Paper Tide", titled(tide, "")), 2),
        (("Paper Tide (2022)", None), ("Paper Tide", nfo("<year>2022</year>")), 1),
        (("Les Passeurs", titled("The Ferrymen", "")), ("The Ferrymen (US)", titled("The Ferrymen", "")), 1),
        (("The Ferrymen", titled("The Ferrymen", "")), ("The Ferrymen (US)", titled("The Ferrymen", "")), 2),
        (("Signal Bay", None), ("Signal Bay Shorts", titled("Signal Bay Shorts", "")), 2),
        (("Signal Bay", titled(bay, "")), ("Signal Bay Shorts", titled("Signal Bay Shorts", "")), 2),
        (("Signal Bay (1978) {tvdb-290010}", None), ("Signal Bay Shorts", titled("Signal Bay Shorts", "")), 2),
        (("The Ferrymen (US) {tvdb-290020}", None), ("The Ferrymen Shorts", titled("The Ferrymen Shorts", "")), 2),
        (("The Ferrymen (US)", None), ("Les Passeurs", titled("Les Passeurs", "")), 1),
        (own("Signal Bay Webisodes", ""), own("Signal Bay Superfan Episodes", ""), 2),
        (own("The Ferrymen (US)", ""), own("Les Passeurs", ""), 2),
        (own("The Ferrymen (US)", ferrymen), own("Les Passeurs", ferrymen), 1),
        (own("The Ferrymen (US)", ""), ("The.Ferrymen.US.S01.1080p.WEB-GRP", titled("The Ferrymen", "")), 1),
        (("Paper Tide (2022)", None), ("Paper Tide", year(tide, 2022)), 1),
        (("Signal Bay (1978)", year(bay, 1978)), ("Signal Bay", year(bay, 1978)), 1),
        (("Signal Bay (1978)", year(bay, 1978)), ("Signal Bay", year(bay, 1979)), 1),
        (("Signal Bay (1978)", None), ("Signal Bay", year(bay, 1977)), 1),
        (("Signal Bay (1978)", with_id(1978)), ("Signal Bay", with_id(1984)), 1),
    ] {
        become_shows([first, second], shows).await;
    }
    // Nor does one that has none of the title in another language, where the
    // other show has both.
    for (first, second, shows) in [
        (("Les Passeurs (2015)", None), own("The Ferrymen Shorts", ""), 2),
        (("Les Passeurs (2015) {tvdb-290020}", None), own("The Ferrymen Shorts", ""), 2),
        (("Les Passeurs (2015)", None), own("The Ferrymen (US)", ""), 1),
    ] {
        become_shows_with(json!({"metadata_language": "fr-FR"}), [first, second], shows).await;
    }
}

/// Any year in a folder's name may be the show's: one in square brackets, or
/// either of the years it ran. The year of a full date, as a release of one
/// episode has it, is not.
#[tokio::test]
async fn every_year_in_a_folders_name_counts_but_that_of_a_date() {
    for (first, second, shows) in [
        ("Paper Tide (2022)", "Paper Tide [2022]", 1),
        ("Signal Bay (1978)", "Signal Bay (1978-1984) Complete 1080p", 1),
        ("Signal Bay (1978)", "Signal.Bay.2024.01.15.A.Guest.1080p.WEB-GRP", 1),
        ("Signal Bay (1978)", "Signal Bay [2003]", 2),
        ("Signal Bay (1978)", "Signal Bay (2003-2009)", 2),
    ] {
        become_shows([(first, None), (second, None)], shows).await;
    }
}

/// The year in a folder's `.plexmatch` file counts as one in its name does,
/// and before that one, also when the file has no title or the folder's.
#[tokio::test]
async fn the_year_in_a_plexmatch_file_tells_shows_apart() {
    for (first, second, shows) in [
        (("Signal Bay (1978)", None), ("Signal Bay", plexmatch("year: 2003")), 2),
        (("Signal Bay (1978)", None), ("Signal Bay", plexmatch("title: Signal Bay\nyear: 2003")), 2),
        (("Paper Tide (2022)", None), ("Paper Tide", plexmatch("year: 2022")), 1),
        (("Paper Tide (2022)", None), ("Paper Tide (2002)", plexmatch("year: 2022")), 1),
    ] {
        become_shows([first, second], shows).await;
    }
}

/// A folder's IMDb id settles its match when the other folder's show has it,
/// from the source: the folder would be listed on its own otherwise, for want
/// of the year in the title. Another one says that it is another show.
#[tokio::test]
async fn the_imdb_id_a_folder_gives_says_which_show_it_is() {
    let uniqueid = nfo("<uniqueid type=\"imdb\" default=\"true\">tt0290030</uniqueid>");
    for (first, second, shows) in [
        (("Paper Tide (2022)", None), ("Paper Tide {imdb-tt0290030}", None), 1),
        (("Paper Tide (2022)", None), ("Paper Tide", uniqueid), 1),
        (("Paper Tide (2022)", None), ("Paper Tide", plexmatch("imdbid: tt0290030")), 1),
        (("Paper Tide {imdb-tt0290030}", None), ("Tide on Paper {imdb-tt0290030}", None), 1),
        (("Signal Bay (1978)", None), ("Signal Bay {imdb-tt0290011}", None), 2),
        (("The Ferrymen (US)", None), ("The Ferrymen {imdb-tt0290021}", None), 2),
    ] {
        become_shows([first, second], shows).await;
    }
}

/// Folders that give the same id are one show also when it isn't the one that
/// the source has for their title.
#[tokio::test]
async fn folders_that_give_one_id_are_one_show_whatever_the_source_has() {
    for (first, second, shows) in [
        ("Paper Tide (2022) {imdb-tt0290031}", "Paper Tide {imdb-tt0290031}", 1),
        ("Paper Tide (2022) {imdb-tt0290031}", "Paper Tide {imdb-tt0290032}", 2),
        ("Signal Bay (1978) {imdb-tt0290011}", "Signal Bay {imdb-tt0290012}", 2),
    ] {
        become_shows([(first, None), (second, None)], shows).await;
    }
}

/// Two countries' shows of one name stay two: TMDB's titles don't say which
/// country's they are, so both folders get the more popular one's id, and
/// TheTVDB may have only the other's. A release's name has the country without
/// parentheses.
#[tokio::test]
async fn shows_of_two_countries_stay_two() {
    let tmdb = || json!({"tmdb_api_key": "key"});
    for (settings, first, second, shows) in [
        (tmdb(), "The Ledger (UK)", "The Ledger (US)", 2),
        (tmdb(), "The.Ledger.UK.S01.1080p.WEB-GRP", "The Ledger (US) (2005)", 2),
        (tmdb(), "The.Ledger.UK.S01E01.1080p.WEB-GRP", "The.Ledger.US.S01E01.1080p.WEB-GRP", 2),
        (tmdb(), "The Ledger (2004) (UK)", "The Ledger (2005) (US)", 2),
        (tmdb(), "The Ledger (UK)", "The Ledger (GB)", 1),
        (tmdb(), "The Ledger (USA)", "The.Ledger.US.S01.1080p.WEB-GRP", 1),
        (tmdb(), "The Ledger (US)", "The Ledger", 1),
        (tmdb(), "The Ledger (UK) {tmdb-290102}", "The Ledger (US) {tmdb-290102}", 1),
        (json!({}), "The Ferrymen (UK)", "Les Passeurs (2015)", 2),
        (json!({}), "The Ferrymen (USA)", "Les Passeurs (2015)", 1),
    ] {
        become_shows_with(settings, [(first, None), (second, None)], shows).await;
    }
}

/// Nor does a folder that names no country make them one, whichever came first,
/// at once or a scan after the other.
#[tokio::test]
async fn shows_of_two_countries_stay_two_beside_a_folder_without_one() {
    let (plain, uk, us) = ("The Ledger", "The Ledger (UK)", "The Ledger (US)");
    // A country after the year isn't in the show's key.
    let dated = "The Ledger (2005) (UK)";
    for folders in [
        [plain, uk, us],
        [plain, us, uk],
        [uk, plain, us],
        [uk, us, plain],
        [us, plain, uk],
        [us, uk, plain],
        [plain, dated, us],
    ] {
        let uk = if folders.contains(&dated) { dated } else { uk };
        for at_once in [true, false] {
            let (_mock, base) = start_mock().await;
            let app = TestApp::new(&base).await;
            let token = app.setup_admin().await;
            app.change_settings(&token, json!({"tmdb_api_key": "key"})).await;
            app.media_file(&first_of(folders[0]));
            let lib = app.library(&token, "shows", "tv").await;
            for folder in &folders[1..] {
                app.media_file(&first_of(folder));
                if !at_once {
                    app.scan(&token, lib, false).await;
                }
            }
            for force in [false, true] {
                app.scan(&token, lib, force).await;
                let mut shows = Vec::new();
                for folder in [uk, us, plain] {
                    shows.push(app.file_in(&first_of(folder)).await.0);
                }
                assert_ne!(shows[0], shows[1], "{folders:?}, at once: {at_once}");
                assert!(shows[..2].contains(&shows[2]), "{folders:?}, at once: {at_once}");
            }
        }
    }
}

/// Another show's id added to the name of a folder that is matched already
/// doesn't change the match, but keeps the folder out of the show that the
/// match is right for. So it is with an IMDb id, which the folder's show takes
/// for its own when the source gives none.
#[tokio::test]
async fn a_matched_folder_that_got_another_id_stays_apart() {
    for (was, id, other) in [
        ("Signal Bay", "{tvdb-290011}", "Signal Bay (1978)"),
        ("Signal Bay", "{imdb-tt0290011}", "Signal Bay (1978)"),
        ("The Ferrymen", "{imdb-tt0290021}", "The Ferrymen (US)"),
    ] {
        let (_mock, base) = start_mock().await;
        let app = TestApp::new(&base).await;
        let token = app.setup_admin().await;
        app.media_file(&first_of(was));
        let lib = app.library(&token, "shows", "tv").await;
        let named = format!("{was} {id}");
        app.rename(&format!("tv/{was}"), &format!("tv/{named}")).await;
        app.scan(&token, lib, false).await;
        app.media_file(&first_of(other));
        for force in [false, true] {
            app.scan(&token, lib, force).await;
            assert_ne!(app.file_in(&first_of(other)).await.0, app.file_in(&first_of(&named)).await.0, "{named}");
            let ids = app.source_ids().await;
            assert!(ids.len() == 2 && ids[0].is_some() && ids[0] == ids[1], "{named}: {ids:?}");
        }
    }
}

/// A year or title edited by hand before Pley kept what the source gives
/// under an edit (`item_defaults`) keeps a show from others of its match until
/// a refresh brings that. A show that is never refreshed, as its metadata is
/// locked, goes by the edit.
#[tokio::test]
async fn a_show_edited_before_defaults_were_kept_waits_for_a_refresh() {
    for (folder, edit, other, locked, [at_once, refreshed]) in [
        ("Signal Bay (2003)", json!({"year": 2003}), "Signal Bay (1978)", false, [2, 2]),
        ("Signal Bay (2003)", json!({"year": 2003}), "Signal Bay (1978)", true, [2, 2]),
        ("Paper Tide (2021)", json!({"year": 2021}), "Paper Tide (2022)", false, [2, 1]),
        ("Paper Tide (2021)", json!({"title": "Tide"}), "Paper Tide (2022)", false, [2, 1]),
        ("Paper Tide (2021)", json!({"year": 2021, "title": "Tide"}), "Paper Tide (2022)", true, [1, 1]),
    ] {
        let (_mock, base) = start_mock().await;
        let app = TestApp::new(&base).await;
        let token = app.setup_admin().await;
        app.media_file(&first_of(folder));
        let lib = app.library(&token, "shows", "tv").await;
        if locked {
            let file = app.media.path().join("tv").join(folder).join("tvshow.nfo");
            std::fs::write(file, "<tvshow><lockdata>true</lockdata></tvshow>").unwrap();
            app.scan(&token, lib, false).await;
        }
        let show = app.file_in(&first_of(folder)).await.0;
        let (status, body) =
            app.call(Method::PATCH, &format!("/api/items/{show}"), Some(&token), Some(edit.clone())).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        // (Described episodes, for a scan doesn't fetch their show again.)
        for sql in ["DELETE FROM item_defaults", "UPDATE items SET metadata_at = unixepoch() WHERE kind = 'episode'"] {
            sqlx::query(sql).execute(&app.state.db.write).await.unwrap();
        }
        app.media_file(&first_of(other));
        for (force, shows) in [(false, at_once), (false, at_once), (true, refreshed), (false, refreshed)] {
            app.scan(&token, lib, force).await;
            assert_eq!(app.source_ids().await.len(), shows, "{folder}, {edit}, locked: {locked}, force: {force}");
        }
    }
}

/// Shows that the source's title keeps apart stay so in a metadata language
/// whose title doesn't have what tells them apart.
#[tokio::test]
async fn shows_stay_apart_in_another_metadata_language() {
    let (_mock, base) = start_mock().await;
    let app = TestApp::new(&base).await;
    let token = app.setup_admin().await;
    app.media_file(&first_of("Paper Tide"));
    app.media_file(&first_of("Paper Tide (2022)"));
    let lib = app.library(&token, "shows", "tv").await;
    for (language, title) in [("fr-FR", "Paper Tide"), ("en-US", "Paper Tide (2022)")] {
        let change = json!({"metadata_language": language});
        let (status, body) = app.call(Method::PUT, "/api/settings", Some(&token), Some(change)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        for force in [true, false] {
            app.scan(&token, lib, force).await;
            let list = app.get(&format!("/api/libraries/{lib}/items"), &token).await;
            let titles: Vec<&Value> = list["items"].as_array().unwrap().iter().map(|show| &show["title"]).collect();
            assert_eq!(titles, [title, title], "{language}");
        }
    }
}

/// Folders whose shows TheTVDB's English titles keep apart.
const KEPT_APART: [[&str; 2]; 2] = [["Glass Harbor", "Glass Harbor (2021)"], ["The Ferrymen (US)", "The Ferrymen"]];

/// Shows that a title kept apart with `settings` stay two, each with what was
/// done with it, once `change` has brought them a title without what it told
/// them apart by.
async fn stay_two_after(settings: Value, pairs: &[[&str; 2]], change: Value) {
    for folders in pairs {
        let (_mock, base) = start_mock().await;
        let app = TestApp::new(&base).await;
        let token = app.setup_admin().await;
        app.change_settings(&token, settings.clone()).await;
        for folder in folders {
            app.media_file(&first_of(folder));
        }
        let lib = app.library(&token, "shows", "tv").await;
        let mut found = Vec::new();
        for (folder, rating) in folders.iter().zip([2, 9]) {
            let place = app.file_in(&first_of(folder)).await;
            let uri = format!("/api/items/{}/rating", place.1);
            let (status, body) = app.call(Method::PUT, &uri, Some(&token), Some(json!({"rating": rating}))).await;
            assert!(status.is_success(), "{body}");
            found.push(place);
        }
        let uri = format!("/api/items/{}/watched", found[0].1);
        assert_eq!(app.call(Method::POST, &uri, Some(&token), Some(json!({}))).await.0, StatusCode::NO_CONTENT);
        let mut done = Vec::new();
        for (_, episode) in &found {
            done.push(app.done_with(&token, *episode).await);
        }
        assert!(found[0].0 != found[1].0 && done[0] != done[1], "{folders:?}: {found:?}, {done:?}");
        let titles = app.titles().await;

        app.change_settings(&token, change.clone()).await;
        for force in [true, false, true] {
            app.scan(&token, lib, force).await;
            assert_ne!(app.titles().await, titles, "{change}: another title");
            for ((folder, place), done) in folders.iter().zip(&found).zip(&done) {
                assert_eq!(app.file_in(&first_of(folder)).await, *place, "{change}: {folder}");
                assert_eq!(app.done_with(&token, place.1).await, *done, "{change}: {folder}");
            }
        }
    }
}

#[tokio::test]
async fn shows_kept_apart_stay_two_once_tmdb_has_a_key() {
    stay_two_after(json!({}), &KEPT_APART, json!({"tmdb_api_key": "key"})).await;
}

#[tokio::test]
async fn shows_kept_apart_stay_two_with_tvmaze() {
    stay_two_after(json!({}), &KEPT_APART, json!({"tv_metadata": "tvmaze"})).await;
}

#[tokio::test]
async fn shows_kept_apart_stay_two_in_another_language() {
    let french = || json!({"metadata_language": "fr-FR"});
    stay_two_after(json!({}), &KEPT_APART, french()).await;
    // Its French title, and its original one, have nothing of either name.
    stay_two_after(json!({}), &[["Tin Harbor (2013)", "Tin Harbor Shorts"]], french()).await;
    stay_two_after(json!({"tmdb_api_key": "key"}), &[["Night Ferry", "Night Ferry (2010)"]], french()).await;
}

/// What makes one show of them, or lets them go, does so after the title went
/// too: the year in the folder's name, and Fix Match.
#[tokio::test]
async fn shows_kept_apart_by_a_title_that_went_can_be_settled() {
    let (whole, plain) = ("Glass Harbor (2021)", "Glass Harbor");
    for (way, shows) in [("year", 1), ("the same match", 1), ("another match", 2)] {
        let (_mock, base) = start_mock().await;
        let app = TestApp::new(&base).await;
        let token = app.setup_admin().await;
        app.media_file(&first_of(whole));
        app.media_file(&first_of(plain));
        let lib = app.library(&token, "shows", "tv").await;
        app.change_settings(&token, json!({"tmdb_api_key": "key"})).await;
        let (show, other) = (app.file_in(&first_of(plain)).await.0, app.file_in(&first_of(whole)).await.0);
        assert_ne!(show, other, "{way}");
        let mut folder = plain;
        let rematch = async |id: i64| {
            let uri = format!("/api/items/{show}/match");
            let (status, body) = app.call(Method::POST, &uri, Some(&token), Some(json!({"tmdb_id": id}))).await;
            assert!(status.is_success(), "{body}");
        };
        match way {
            "year" => {
                folder = "Glass.Harbor.2021";
                app.rename(&format!("tv/{plain}"), &format!("tv/{folder}")).await;
            }
            "the same match" => rematch(290040).await,
            _ => rematch(290010).await,
        }
        for force in [false, true] {
            app.scan(&token, lib, force).await;
            let one = app.file_in(&first_of(folder)).await.0 == app.file_in(&first_of(whole)).await.0;
            assert_eq!(one, shows == 1, "{way}: {:?}", app.titles().await);
        }
    }
}

/// Fix Match settles the match of its own show only: a folder with a longer
/// name, which its NFO file gives as the title too, stays apart until that
/// match is chosen for it as well.
#[tokio::test]
async fn a_show_matched_by_hand_doesnt_take_in_a_folder_with_a_longer_name() {
    let (bay, shorts) = ("Signal Bay", "Signal Bay Shorts");
    for [first, second] in [[bay, shorts], [shorts, bay]] {
        let (_mock, base) = start_mock().await;
        let app = TestApp::new(&base).await;
        let token = app.setup_admin().await;
        app.media_file(&first_of(first));
        app.media_file(&first_of(second));
        let nfo = "<tvshow><title>Signal Bay Shorts</title></tvshow>";
        std::fs::write(app.media.path().join("tv").join(shorts).join("tvshow.nfo"), nfo).unwrap();
        let lib = app.library(&token, "shows", "tv").await;
        app.change_settings(&token, json!({"tmdb_api_key": "key"})).await;
        for (folder, shows) in [(bay, 2), (shorts, 1)] {
            let uri = format!("/api/items/{}/match", app.file_in(&first_of(folder)).await.0);
            let (status, body) = app.call(Method::POST, &uri, Some(&token), Some(json!({"tmdb_id": 290010}))).await;
            assert!(status.is_success(), "{body}");
            for force in [false, true] {
                app.scan(&token, lib, force).await;
                let ids = app.source_ids().await;
                assert!(ids.len() == shows && ids.iter().all(|id| *id == Some(290010)), "{folder}: {ids:?}");
            }
        }
    }
}

/// A title counts as long as the show has the id it was given with: matched to
/// another show since, a folder is one with the others of that one.
#[tokio::test]
async fn a_new_match_forgets_the_title_of_the_earlier_one() {
    let (_mock, base) = start_mock().await;
    let app = TestApp::new(&base).await;
    let token = app.setup_admin().await;
    app.media_file(&first_of("Glass Harbor"));
    let lib = app.library(&token, "shows", "tv").await;
    assert_eq!(app.titles().await, [("Glass Harbor (2021)".to_owned(), Some(2021))]);
    let nfo = "<tvshow><uniqueid type=\"tvdb\" default=\"true\">290010</uniqueid></tvshow>";
    std::fs::write(app.media.path().join("tv/Glass Harbor/tvshow.nfo"), nfo).unwrap();
    app.media_file(&first_of("Signal Bay"));
    for force in [false, true] {
        app.scan(&token, lib, force).await;
        assert_eq!(app.titles().await, [("Signal Bay".to_owned(), Some(1978))]);
    }
}

/// A server whose Automatic took shows from TVmaze, with no key set,
/// fetches them again from TheTVDB once upgraded; one with a key keeps its
/// source, and its shows.
#[tokio::test]
async fn shows_automatic_took_from_tvmaze_are_fetched_again() {
    let (_mock, base) = start_mock().await;
    let app = TestApp::new(&base).await;
    app.seed_pictures(&[TVMAZE_SHOW, TVMAZE_EPISODES]).await;
    let token = app.setup_admin().await;
    let (status, body) =
        app.call(Method::PUT, "/api/settings", Some(&token), Some(json!({"tv_metadata": "tvmaze"}))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    app.media_file("tv/Harbour Lights (2015)/Season 01/Harbour Lights - S01E01.mkv");
    let lib = app.library(&token, "shows", "tv").await;
    let id = app.single_item(&token, lib).await["id"].as_i64().unwrap();

    let db = &app.state.db.write;
    let fetched = || async {
        sqlx::query_scalar::<_, Option<i64>>("SELECT metadata_at FROM items WHERE id = ?")
            .bind(id)
            .fetch_one(&app.state.db.read)
            .await
            .unwrap()
            .is_some()
    };
    let upgrade = |settings: &'static str| async move {
        sqlx::query("UPDATE settings SET value = ? WHERE key = 'server'").bind(settings).execute(db).await.unwrap();
        sqlx::query(include_str!("../migrations/0075_automatic_tv_from_thetvdb.sql")).execute(db).await.unwrap();
    };
    assert!(fetched().await);
    upgrade(r#"{"tv_metadata": "auto", "tmdb_api_key": "key"}"#).await;
    assert!(fetched().await, "Automatic stays TMDB");
    upgrade(r#"{"tv_metadata": "tvmaze"}"#).await;
    assert!(fetched().await, "TVmaze, chosen, stays");
    upgrade(r#"{"tvdb_api_key": "mine"}"#).await;
    assert!(fetched().await, "Automatic was TheTVDB already");
    upgrade("not JSON").await;
    assert!(!fetched().await, "unreadable settings were the defaults: Automatic was TVmaze");
    sqlx::query("UPDATE items SET metadata_at = 1 WHERE id = ?").bind(id).execute(db).await.unwrap();
    upgrade(r#"{"server_name": "Attic", "tvdb_api_key": " "}"#).await;
    assert!(!fetched().await, "Automatic was TVmaze, and is TheTVDB");
}

#[tokio::test]
async fn settings_test_keys_and_services() {
    let (mock, base) = start_mock().await;
    let app = TestApp::new(&base).await;
    let token = app.setup_admin().await;
    let test = |body: Value| {
        let app = &app;
        let token = token.clone();
        async move {
            let (status, reply) = app.call(Method::POST, "/api/settings/test", Some(&token), Some(body)).await;
            assert_eq!(status, StatusCode::OK, "{reply}");
            (reply["ok"].as_bool().unwrap(), reply["message"].as_str().unwrap().to_owned())
        }
    };

    // A key typed in the form, not saved: it signs in, and pley's own token
    // (none yet) is left alone.
    let (ok, message) = test(json!({"service": "tvdb", "api_key": TEST_KEY})).await;
    assert!(ok, "{message}");
    assert_eq!(message, "TheTVDB accepted the key.");
    let (ok, message) = test(json!({"service": "tvdb", "api_key": "wrong"})).await;
    assert!(!ok);
    assert!(message.starts_with("TheTVDB rejected this key."), "{message}");
    let (ok, message) = test(json!({"service": "tvdb", "api_key": TEST_KEY, "pin": "1234"})).await;
    assert_eq!((ok, message.as_str()), (false, "TheTVDB rejected this key and PIN."));
    // Nothing saved and nothing typed: Pley's key, with the PIN.
    let (ok, message) = test(json!({"service": "tvdb", "pin": "1234"})).await;
    assert_eq!((ok, message.as_str()), (true, "TheTVDB accepted Pley's key."));
    assert_eq!(mock.requested("POST /tvdb/login"), 4);

    let (ok, message) = test(json!({"service": "tvmaze"})).await;
    assert_eq!((ok, message.as_str()), (true, "TVmaze answered."));
    let (ok, message) = test(json!({"service": "musicbrainz"})).await;
    assert_eq!((ok, message.as_str()), (true, "MusicBrainz answered."));
    // No transcoder runs in the tests.
    let (ok, message) = test(json!({"service": "transcoder"})).await;
    assert!(!ok && message.starts_with("Couldn't reach the transcoder"), "{message}");

    // Administrators only.
    let (status, _) = app.call(Method::POST, "/api/settings/test", None, Some(json!({"service": "tvmaze"}))).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn music_from_musicbrainz() {
    let (mock, base) = start_mock().await;
    let app = TestApp::new(&base).await;
    app.seed_picture(&format!("{base}/caa/release-group/{DISCOVERY}/front-500")).await;
    let token = app.setup_admin().await;
    app.media_file("music/Daft Punk/Discovery/01 - One More Time.mp3");
    app.media_file("music/Daft Punk/Discovery/02 - Aerodynamic.mp3");
    let lib = app.library(&token, "music", "music").await;

    let artist = app.single_item(&token, lib).await;
    assert_eq!(artist["title"], "Daft Punk");
    assert_eq!(artist["genres"], json!(["Electronic", "House", "French House", "Dance", "Disco"]));
    assert_eq!(app.musicbrainz_id(&artist["id"]).await.as_deref(), Some(DAFT_PUNK));

    let albums = app.children(&token, &artist["id"]).await;
    let album = app.get(&format!("/api/items/{}", titled(&albums, "Discovery")["id"]), &token).await;
    assert_eq!((album["year"].as_i64(), album["release_date"].as_str()), (Some(2001), Some("2001-02-26")));
    assert_eq!(album["genres"], json!(["House", "Electronic", "French House", "Progressive House", "Dance"]));
    assert!(album["poster_url"].is_string(), "the Cover Art Archive's cover: {album}");
    assert_eq!(app.musicbrainz_id(&album["id"]).await.as_deref(), Some(DISCOVERY));
    // The album credits the artist: a lookup instead of a search.
    assert_eq!(mock.requested("GET /mb/artist?"), 0);
    assert_eq!(mock.requested(&format!("GET /mb/artist/{DAFT_PUNK}")), 1);

    // Turned off: nothing is asked for.
    let (status, _) =
        app.call(Method::PUT, "/api/settings", Some(&token), Some(json!({"music_metadata": false}))).await;
    assert_eq!(status, StatusCode::OK);
    let before = mock.requests.lock().len();
    let (status, body) =
        app.call(Method::POST, &format!("/api/items/{}/refresh", album["id"]), Some(&token), None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["message"].as_str().unwrap().contains("MusicBrainz"));
    assert_eq!(mock.requests.lock().len(), before);
}

/// An album whose cover couldn't be downloaded is asked for it again, alone,
/// by a scan of the whole library a day later, not by every scan. One left
/// without a cover before Pley kept when to ask is asked for at the next
/// scan. An album with a cover in its files, or whose files weren't read
/// yet, or one MusicBrainz didn't find, isn't.
#[tokio::test]
async fn album_covers_that_failed_are_tried_again() {
    let (mock, base) = start_mock().await;
    let app = TestApp::new(&base).await;
    let token = app.setup_admin().await;
    app.media_file("music/Daft Punk/Discovery/01 - One More Time.mp3");
    app.media_file("music/Nobody Known/Demo/01 - Song.mp3");
    // Nothing is stored for the cover's address, which isn't one pictures
    // are downloaded from: the download fails.
    let lib = app.library(&token, "music", "music").await;
    let album = || {
        let db = app.state.db.read.clone();
        async move {
            sqlx::query_as::<_, (Option<String>, Option<i64>, i64, i64)>(
                "SELECT poster, cover_due_at, metadata_at, updated_at FROM items
                 WHERE kind = 'album' AND title = 'Discovery'",
            )
            .fetch_one(&db)
            .await
            .unwrap()
        }
    };
    let set = |change: &'static str| {
        let db = app.state.db.write.clone();
        async move {
            sqlx::query(sqlx::AssertSqlSafe(format!("UPDATE items SET {change} WHERE kind = 'album'")))
                .execute(&db)
                .await
                .unwrap();
        }
    };
    let scan = || async {
        let (status, body) = app.call(Method::POST, &format!("/api/libraries/{lib}/scan"), Some(&token), None).await;
        assert!(status.is_success(), "{body}");
        app.wait_for_scans().await;
    };
    let (poster, due, looked_up, updated) = album().await;
    assert_eq!(poster, None);
    assert_eq!(due, Some(looked_up + 86_400), "asked again a day later");

    // The cover can be had now, but it isn't time yet.
    app.seed_picture(&format!("{base}/caa/release-group/{DISCOVERY}/front-500")).await;
    let asked = mock.requested("GET /mb/");
    scan().await;
    assert_eq!(album().await, (None, due, looked_up, updated));

    // Time, but its files, which no transcoder read, may have a cover.
    set("cover_due_at = 1").await;
    scan().await;
    assert_eq!(album().await.0, None, "files not read yet may have a cover");

    // They have one.
    let info = |cover: bool| {
        let db = app.state.db.write.clone();
        async move {
            sqlx::query("UPDATE media_files SET probed = 1, media_info = json_object('has_cover_art', json(?))")
                .bind(if cover { "true" } else { "false" })
                .execute(&db)
                .await
                .unwrap();
        }
    };
    info(true).await;
    scan().await;
    assert_eq!(album().await.0, None, "the cover in the files wins");
    info(false).await;

    // Locked: nothing of it is fetched.
    set("metadata_locked = 1").await;
    scan().await;
    assert_eq!(album().await.0, None, "a locked album is left alone");
    set("metadata_locked = 0").await;

    // As an album from before Pley kept when to ask.
    set("cover_due_at = NULL").await;
    scan().await;
    let (poster, due, again, _) = album().await;
    assert!(poster.is_some(), "the cover came");
    assert_eq!((due, again), (None, looked_up), "only the cover was fetched");
    assert_eq!(mock.requested("GET /mb/"), asked, "MusicBrainz isn't asked for it");
}

/// Covers that can't be downloaded are asked for until five in a row fail;
/// the next scan goes on with the others.
#[tokio::test]
async fn a_scan_stops_asking_for_covers_that_fail() {
    let (_mock, base) = start_mock().await;
    let app = TestApp::new(&base).await;
    let token = app.setup_admin().await;
    let music = |on: bool| app.call(Method::PUT, "/api/settings", Some(&token), Some(json!({"music_metadata": on})));
    assert_eq!(music(false).await.0, StatusCode::OK);
    for n in 1..=6 {
        app.media_file(&format!("music/Daft Punk/Album {n}/01 - Song.mp3"));
    }
    let lib = app.library(&token, "music", "music").await;
    // Found before, their files read, without a cover.
    for sql in ["UPDATE items SET metadata_at = 1, musicbrainz_id = ?", "UPDATE media_files SET probed = (? <> '')"] {
        sqlx::query(sql).bind(DISCOVERY).execute(&app.state.db.write).await.unwrap();
    }
    // Music's details, back on, are fetched by a scan of their own.
    assert_eq!(music(true).await.0, StatusCode::OK);
    app.wait_for_scans().await;
    sqlx::query("UPDATE items SET cover_due_at = NULL").execute(&app.state.db.write).await.unwrap();
    for asked in [5, 6] {
        let (status, body) = app.call(Method::POST, &format!("/api/libraries/{lib}/scan"), Some(&token), None).await;
        assert!(status.is_success(), "{body}");
        app.wait_for_scans().await;
        let waiting: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM items WHERE cover_due_at IS NOT NULL")
            .fetch_one(&app.state.db.read)
            .await
            .unwrap();
        assert_eq!(waiting, asked);
    }
}

/// Artists' pictures from fanart.tv: none without a key. Once one is set,
/// the artists MusicBrainz found are looked up again and get fanart.tv's,
/// the key never in an address, while one it didn't find isn't searched
/// again. Pictures in the artist's folder win, and fanart.tv isn't asked
/// when the folder has both. An artist fanart.tv fails for is asked again
/// by the next scan. The settings' test says whether a key works.
#[tokio::test]
async fn artists_pictures_from_fanart_tv() {
    let (mock, base) = start_mock().await;
    let app = TestApp::new(&base).await;
    for url in [FANART_THUMB, FANART_BACKGROUND] {
        app.seed_picture(url).await;
    }
    let blob = |url: &'static str| {
        let db = app.state.db.read.clone();
        async move {
            sqlx::query_scalar::<_, String>("SELECT blob FROM remote_images WHERE url = ?")
                .bind(url)
                .fetch_one(&db)
                .await
                .unwrap()
        }
    };
    let pictures = |id: i64| {
        let db = app.state.db.read.clone();
        async move {
            sqlx::query_as::<_, (Option<String>, Option<String>)>("SELECT poster, backdrop FROM items WHERE id = ?")
                .bind(id)
                .fetch_one(&db)
                .await
                .unwrap()
        }
    };
    let artist = |name: &'static str| {
        let db = app.state.db.read.clone();
        async move {
            sqlx::query_as::<_, (i64, i64)>("SELECT id, metadata_at FROM items WHERE kind = 'artist' AND title = ?")
                .bind(name)
                .fetch_one(&db)
                .await
                .unwrap()
        }
    };
    let token = app.setup_admin().await;
    app.media_file("music/Daft Punk/Discovery/01 - One More Time.mp3");
    app.media_file("music/Nobody Known/Demo/01 - Song.mp3");
    let lib = app.library(&token, "music", "music").await;
    let (daft_punk, _) = artist("Daft Punk").await;
    let (_, unknown_at) = artist("Nobody Known").await;
    assert!(unknown_at < 0, "MusicBrainz doesn't know this one");

    // No key: no pictures, and fanart.tv isn't asked.
    assert_eq!(pictures(daft_punk).await, (None, None));
    assert_eq!(mock.requested("GET /fanart/"), 0);

    // The settings' test, with a key typed and not saved.
    let test = |key: &'static str| {
        app.call(Method::POST, "/api/settings/test", Some(&token), Some(json!({"service": "fanart", "api_key": key})))
    };
    let (_, wrong) = test("wrong-key").await;
    assert_eq!(
        (&wrong["ok"], &wrong["refused"], &wrong["message"]),
        (&json!(false), &json!(true), &json!("fanart.tv rejected this key."))
    );
    let (_, right) = test("fanart-key").await;
    assert_eq!((&right["ok"], &right["message"]), (&json!(true), &json!("fanart.tv accepted the key.")));

    // fanart.tv failing: Daft Punk is left to the next scan to ask again.
    let searches = mock.requested("GET /mb/artist?");
    let (status, body) =
        app.call(Method::PUT, "/api/settings", Some(&token), Some(json!({"fanart_api_key": "down-key"}))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    app.wait_for_scans().await;
    assert!(mock.requested("GET /fanart/") > 0);
    assert_eq!(pictures(daft_punk).await, (None, None));
    let due: Option<i64> = sqlx::query_scalar("SELECT metadata_at FROM items WHERE id = ?")
        .bind(daft_punk)
        .fetch_one(&app.state.db.read)
        .await
        .unwrap();
    assert_eq!(due, None, "looked up again by the next scan");

    // A key: Daft Punk is looked up again and gets fanart.tv's pictures.
    let (status, body) =
        app.call(Method::PUT, "/api/settings", Some(&token), Some(json!({"fanart_api_key": " fanart-key "}))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    app.wait_for_scans().await;
    assert_eq!(pictures(daft_punk).await, (Some(blob(FANART_THUMB).await), Some(blob(FANART_BACKGROUND).await)));
    assert!(mock.requests.lock().iter().all(|r| !r.contains("fanart-key")), "the key isn't in an address");
    let item = app.get(&format!("/api/items/{daft_punk}"), &token).await;
    assert!(item["poster_url"].is_string() && item["backdrop_url"].is_string(), "{item}");
    assert_eq!(mock.requested("GET /mb/artist?"), searches, "the artist MusicBrainz didn't find isn't searched again");
    assert_eq!(artist("Nobody Known").await.1, unknown_at);

    // The folder's pictures win, and with both there fanart.tv isn't asked.
    let own = app.media.path().join("music/Daft Punk/artist.jpg");
    let own_background = app.media.path().join("music/Daft Punk/fanart.jpg");
    std::fs::write(&own, b"\xff\xd8\xff\xe0own").unwrap();
    std::fs::write(&own_background, b"\xff\xd8\xff\xe0own background").unwrap();
    let asked = mock.requested("GET /fanart/");
    let (status, _) =
        app.call(Method::POST, &format!("/api/libraries/{lib}/scan"), Some(&token), Some(json!({"force": true}))).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    app.wait_for_scans().await;
    let (poster, backdrop) = pictures(daft_punk).await;
    assert_eq!(poster.as_deref().map(std::path::Path::new), Some(own.as_path()), "the folder's picture");
    assert_eq!(
        backdrop.as_deref().map(std::path::Path::new),
        Some(own_background.as_path()),
        "the folder's background"
    );
    assert_eq!(mock.requested("GET /fanart/"), asked, "fanart.tv isn't asked for an artist whose folder has both");
}

/// Books from Open Library by their title and writer, from Audnexus once
/// their files carry an ASIN, and from neither when no one has them.
#[tokio::test]
async fn audiobooks_from_open_library_and_audnexus() {
    let (mock, base) = start_mock().await;
    let app = TestApp::new(&base).await;
    app.seed_picture(&format!("{base}/audnexus-images/lantern.jpg")).await;
    app.seed_picture(&format!("{base}/olcovers/b/id/7-L.jpg")).await;
    let token = app.setup_admin().await;
    let (status, body) = app.call(Method::PUT, "/api/settings", Some(&token), Some(json!({"country": "GB"}))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    app.media_file("books/Ada Quill/The Lantern Sea (Unabridged)/01.mp3");
    app.media_file("books/Imogen Vale/Small Hours/01.mp3");
    let lib = app.library(&token, "audiobooks", "books").await;

    let list = app.get(&format!("/api/libraries/{lib}/items"), &token).await;
    let books = list["items"].as_array().unwrap();
    let id_of = |title: &str| {
        books.iter().find(|b| b["title"] == title).unwrap_or_else(|| panic!("no {title}: {list}"))["id"]
            .as_i64()
            .unwrap()
    };
    let (lantern, hours) = (id_of("The Lantern Sea (Unabridged)"), id_of("Small Hours"));
    let metadata_at = |id: i64| {
        let db = app.state.db.read.clone();
        async move {
            sqlx::query_scalar::<_, Option<i64>>("SELECT metadata_at FROM items WHERE id = ?")
                .bind(id)
                .fetch_one(&db)
                .await
                .unwrap()
        }
    };

    // Open Library: the work by the book's writer, with its description.
    let found = app.get(&format!("/api/items/{hours}"), &token).await;
    assert_eq!(found["year"].as_i64(), Some(1987), "{found}");
    assert_eq!(found["summary"], "A night porter's quiet year.");
    assert!(found["poster_url"].is_string(), "{found}");

    // No ASIN, and not on Open Library: asked once, then left alone.
    assert!(metadata_at(lantern).await.is_some_and(|t| t < 0));
    assert_eq!(mock.requested("GET /audnexus/"), 0, "nothing asks Audnexus without an ASIN");

    // Its files carry an ASIN: a refresh asks Audnexus, in the United
    // Kingdom's region, then the United States'.
    let info = MediaInfo {
        tags: [("asin".to_owned(), "B0LANTERN1".to_owned())].into(),
        duration_ms: Some(60_000),
        ..Default::default()
    };
    sqlx::query("UPDATE media_files SET media_info = ? WHERE item_id IN (SELECT id FROM items WHERE parent_id = ?)")
        .bind(serde_json::to_string(&info).unwrap())
        .bind(lantern)
        .execute(&app.state.db.write)
        .await
        .unwrap();
    let (status, body) = app.call(Method::POST, &format!("/api/items/{lantern}/refresh"), Some(&token), None).await;
    assert!(status.is_success(), "{body}");
    // The refresh runs in the background.
    for _ in 0..200 {
        if metadata_at(lantern).await.is_some_and(|t| t > 0) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let book = app.get(&format!("/api/items/{lantern}"), &token).await;
    assert_eq!(book["authors"], json!(["Ada Quill"]), "{book}");
    assert_eq!(book["book"]["narrators"], json!(["June Ashby"]), "{book}");
    assert_eq!(
        (book["book"]["series"].as_str(), book["book"]["series_index"].as_f64()),
        (Some("Tidewardens"), Some(2.0))
    );
    assert_eq!((book["year"].as_i64(), book["release_date"].as_str()), (Some(2019), Some("2019-03-05")));
    assert_eq!(book["summary"], "A lighthouse keeper charts a sea that glows.");
    assert_eq!(book["genres"], json!(["Science Fiction & Fantasy", "Fantasy"]));
    assert!(book["poster_url"].is_string(), "{book}");
    assert_eq!(mock.requested("GET /audnexus/books/B0LANTERN1?region=uk"), 1);
    assert_eq!(mock.requested("GET /audnexus/books/B0LANTERN1?region=us"), 1);

    // A part added: the scan writes what the files say over what was
    // fetched, and the book is looked up again after it.
    let searches = mock.requested("GET /ol/search.json");
    app.media_file("books/Imogen Vale/Small Hours/02.mp3");
    let scan = json!({"force": false});
    let (status, body) = app.call(Method::POST, &format!("/api/libraries/{lib}/scan"), Some(&token), Some(scan)).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    app.wait_for_scans().await;
    let found = app.get(&format!("/api/items/{hours}"), &token).await;
    assert_eq!(
        (found["year"].as_i64(), found["summary"].as_str()),
        (Some(1987), Some("A night porter's quiet year.")),
        "{found}"
    );
    assert!(mock.requested("GET /ol/search.json") > searches);

    // Audnexus failing, in the server's region and the United States': Open
    // Library's details are written, and the book is left to be fetched so
    // that Audnexus is asked again.
    let info = MediaInfo { tags: [("asin".to_owned(), "B0BROKEN01".to_owned())].into(), ..Default::default() };
    sqlx::query("UPDATE media_files SET media_info = ? WHERE item_id IN (SELECT id FROM items WHERE parent_id = ?)")
        .bind(serde_json::to_string(&info).unwrap())
        .bind(hours)
        .execute(&app.state.db.write)
        .await
        .unwrap();
    let (status, body) = app.call(Method::POST, &format!("/api/items/{hours}/refresh"), Some(&token), None).await;
    assert!(status.is_success(), "{body}");
    for _ in 0..200 {
        if mock.requested("GET /audnexus/books/B0BROKEN01?region=us") > 0 && metadata_at(hours).await.is_none() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(metadata_at(hours).await, None);
    assert_eq!(mock.requested("GET /audnexus/books/B0BROKEN01?region=uk"), 1);
    assert_eq!(mock.requested("GET /audnexus/books/B0BROKEN01?region=us"), 1);
    let found = app.get(&format!("/api/items/{hours}"), &token).await;
    assert_eq!(found["summary"], "A night porter's quiet year.", "{found}");

    // Turned off: nothing is asked for.
    let (status, _) = app.call(Method::PUT, "/api/settings", Some(&token), Some(json!({"book_metadata": false}))).await;
    assert_eq!(status, StatusCode::OK);
    let before = mock.requests.lock().len();
    let (status, body) = app.call(Method::POST, &format!("/api/items/{hours}/refresh"), Some(&token), None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["message"].as_str().unwrap().contains("Open Library"));
    assert_eq!(mock.requests.lock().len(), before);
}

/// Fix Match for a book: a work or a recording chosen by hand wins over the
/// search, takes away what the earlier match filled in, keeps hand edits,
/// and once undone the search finds the book again.
#[tokio::test]
async fn audiobooks_matched_by_hand() {
    let (mock, base) = start_mock().await;
    let app = TestApp::new(&base).await;
    app.seed_picture(&format!("{base}/audnexus-images/lantern.jpg")).await;
    app.seed_picture(&format!("{base}/olcovers/b/id/7-L.jpg")).await;
    app.seed_picture(&format!("{base}/olcovers/b/id/11-L.jpg")).await;
    let token = app.setup_admin().await;
    app.media_file("books/Imogen Vale/Small Hours/01.mp3");
    let lib = app.library(&token, "audiobooks", "books").await;
    let found = app.single_item(&token, lib).await;
    let id = found["id"].as_i64().unwrap();
    assert_eq!(found["book"]["openlibrary_id"], "OL3W", "{found}");
    let poster = || {
        let db = app.state.db.read.clone();
        async move {
            sqlx::query_scalar::<_, Option<String>>("SELECT poster FROM items WHERE id = ?")
                .bind(id)
                .fetch_one(&db)
                .await
                .unwrap()
        }
    };
    let searched_cover = poster().await;
    assert!(searched_cover.is_some());

    // Open Library's works by the book's own writer, and an ASIN typed
    // looked up on Audnexus.
    let candidates = app.get(&format!("/api/items/{id}/matches"), &token).await;
    let works: Vec<&Value> = candidates.as_array().unwrap().iter().map(|c| &c["openlibrary_id"]).collect();
    assert_eq!(works, [&json!("OL1W"), &json!("OL3W"), &json!("OL2W")], "{candidates}");
    assert!(mock.requested("GET /ol/search.json?title=Small+Hours&limit=12&fields=key%2Ctitle%2Csubtitle%2Cauthor_name%2Cfirst_publish_year%2Ccover_i%2Cedition_count&author=Imogen+Vale") > 0);
    // An empty author asks for none, even with the book's own title.
    app.get(&format!("/api/items/{id}/matches?title=Small%20Hours&author="), &token).await;
    let fields = "fields=key%2Ctitle%2Csubtitle%2Cauthor_name%2Cfirst_publish_year%2Ccover_i%2Cedition_count";
    assert!(
        mock.requests.lock().iter().any(|r| r == &format!("GET /ol/search.json?title=Small+Hours&limit=12&{fields}")),
        "searched without a writer"
    );
    let recording = app.get(&format!("/api/items/{id}/matches?title=b0lantern1"), &token).await;
    assert_eq!(recording[0]["asin"], "B0LANTERN1", "{recording}");
    assert_eq!(recording[0]["narrators"], json!(["June Ashby"]));
    assert_eq!(recording[0]["year"], 2019);

    // Ids of other shapes, or a movie's, aren't a book's match.
    for body in [json!({"asin": "nope"}), json!({"openlibrary_id": "OL9M"}), json!({"tmdb_id": 5}), json!({})] {
        let (status, _) = app.call(Method::POST, &format!("/api/items/{id}/match"), Some(&token), Some(body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    // Another work: what the first match filled in goes.
    let (status, book) = app
        .call(Method::POST, &format!("/api/items/{id}/match"), Some(&token), Some(json!({"openlibrary_id": "OL9W"})))
        .await;
    assert_eq!(status, StatusCode::OK, "{book}");
    assert_eq!(book["book"]["openlibrary_id"], "OL9W");
    assert_eq!((book["year"].as_i64(), book["summary"].as_str()), (Some(1999), Some("Every night, collected.")));
    assert_eq!(book["locked_fields"], json!(["match"]));
    assert!(poster().await.is_some_and(|p| Some(&p) != searched_cover.as_ref()), "the chosen work's cover");
    // Its covers to choose from: its editions', once each.
    let covers = app.get(&format!("/api/items/{id}/artwork/poster"), &token).await;
    let urls: Vec<&str> = covers.as_array().unwrap().iter().map(|c| c["url"].as_str().unwrap()).collect();
    assert_eq!(urls, [format!("{base}/olcovers/b/id/11-L.jpg"), format!("{base}/olcovers/b/id/12-L.jpg")]);
    assert!(app.get(&format!("/api/items/{id}/artwork/backdrop"), &token).await.as_array().unwrap().is_empty());

    // Hand edits of who reads it and its series, kept through a new match.
    let edit = json!({"narrators": ["Ada Quill"], "series": "Night Porters", "series_index": 2.5});
    let (status, book) = app.call(Method::PATCH, &format!("/api/items/{id}"), Some(&token), Some(edit)).await;
    assert_eq!(status, StatusCode::OK, "{book}");
    assert_eq!(book["book"]["narrators"], json!(["Ada Quill"]));
    assert_eq!(
        (book["book"]["series"].as_str(), book["book"]["series_index"].as_f64()),
        (Some("Night Porters"), Some(2.5))
    );

    // A recording: Audnexus's details, over the work's.
    let (status, book) = app
        .call(Method::POST, &format!("/api/items/{id}/match"), Some(&token), Some(json!({"asin": "b0lantern1"})))
        .await;
    assert_eq!(status, StatusCode::OK, "{book}");
    assert_eq!(book["book"]["asin"], "B0LANTERN1");
    assert!(book["book"].get("openlibrary_id").is_none(), "{book}");
    assert_eq!(book["summary"], "A lighthouse keeper charts a sea that glows.");
    assert_eq!((book["year"].as_i64(), book["release_date"].as_str()), (Some(2019), Some("2019-03-05")));
    assert_eq!(book["book"]["narrators"], json!(["Ada Quill"]), "the hand edit wins");
    assert_eq!(book["book"]["series"], "Night Porters");
    // A refresh asks only for it.
    let searches = mock.requested("GET /ol/search.json");
    let (status, _) = app.call(Method::POST, &format!("/api/items/{id}/refresh"), Some(&token), None).await;
    assert!(status.is_success());
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(mock.requested("GET /ol/search.json"), searches);

    // Undone: the search finds the book again, and the recording's details go.
    let (status, book) =
        app.call(Method::PATCH, &format!("/api/items/{id}"), Some(&token), Some(json!({"match": null}))).await;
    assert_eq!(status, StatusCode::OK, "{book}");
    let mut book = book;
    for _ in 0..200 {
        book = app.get(&format!("/api/items/{id}"), &token).await;
        // The refresh runs in the background.
        if book["book"]["openlibrary_id"] == "OL3W" && book["year"] == 1987 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(book["book"]["openlibrary_id"], "OL3W", "{book}");
    assert!(book["book"].get("asin").is_none(), "{book}");
    assert_eq!((book["year"].as_i64(), book["release_date"].as_str()), (Some(1987), None), "{book}");
    assert_eq!(book["summary"], "A night porter's quiet year.");
    assert_eq!(book["locked_fields"], json!(["narrators", "series", "series_index"]));

    // Unlocked, they're what the files say again (nothing, here).
    let unlock = json!({"narrators": null, "series": null, "series_index": null});
    let (status, book) = app.call(Method::PATCH, &format!("/api/items/{id}"), Some(&token), Some(unlock)).await;
    assert_eq!(status, StatusCode::OK, "{book}");
    assert_eq!(book["book"]["narrators"], json!([]), "{book}");
    assert_eq!((book["book"]["series"].as_str(), book["book"]["series_index"].as_f64()), (None, None));
    assert_eq!(book["locked_fields"], json!([]));
    // What the files don't give is fetched again after the answer.
    let mut book = book;
    for _ in 0..200 {
        if book["year"] == 1987 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
        book = app.get(&format!("/api/items/{id}"), &token).await;
    }
    assert_eq!((book["year"].as_i64(), book["book"]["openlibrary_id"].as_str()), (Some(1987), Some("OL3W")), "{book}");

    // A book's fields are a book's only.
    let part = app.children(&token, &json!(id)).await[0]["id"].clone();
    let (status, _) =
        app.call(Method::PATCH, &format!("/api/items/{part}"), Some(&token), Some(json!({"series": "X"}))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Turned off: Fix Match says how to turn them on.
    let (status, _) = app.call(Method::PUT, "/api/settings", Some(&token), Some(json!({"book_metadata": false}))).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = app.call(Method::GET, &format!("/api/items/{id}/matches"), Some(&token), None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["message"].as_str().unwrap().contains("Open Library"));
    // And an unlocked field doesn't take away what was fetched, which
    // nothing would fetch again.
    let path = format!("/api/items/{id}");
    let (status, _) = app.call(Method::PATCH, &path, Some(&token), Some(json!({"series": "Kept"}))).await;
    assert_eq!(status, StatusCode::OK);
    let (status, book) = app.call(Method::PATCH, &path, Some(&token), Some(json!({"series": null}))).await;
    assert_eq!(status, StatusCode::OK, "{book}");
    assert_eq!((book["year"].as_i64(), book["summary"].as_str()), (Some(1987), Some("A night porter's quiet year.")));
}

/// A book whose cover couldn't be downloaded is asked for it again as an
/// album is, at the source it was matched to. Nothing else of it is fetched.
#[tokio::test]
async fn audiobook_covers_that_failed_are_tried_again() {
    let (mock, base) = start_mock().await;
    let app = TestApp::new(&base).await;
    let token = app.setup_admin().await;
    app.media_file("books/Imogen Vale/Small Hours/01.mp3");
    app.media_file("books/Ada Quill/The Lantern Sea (Unabridged)/01.mp3");
    let lib = app.library(&token, "audiobooks", "books").await;
    let run = |sql: &'static str| {
        let db = app.state.db.write.clone();
        async move { sqlx::query(sql).execute(&db).await.unwrap() }
    };
    // Their posters, when they are asked for one again, and when they were
    // looked up: The Lantern Sea, then Small Hours.
    let books = || {
        let db = app.state.db.read.clone();
        async move {
            sqlx::query_as::<_, (Option<String>, Option<i64>, i64)>(
                "SELECT poster, cover_due_at, metadata_at FROM items WHERE kind = 'audiobook' ORDER BY title DESC",
            )
            .fetch_all(&db)
            .await
            .unwrap()
        }
    };
    let scan = || async {
        let (status, body) = app.call(Method::POST, &format!("/api/libraries/{lib}/scan"), Some(&token), None).await;
        assert!(status.is_success(), "{body}");
        app.wait_for_scans().await;
    };
    // One is a recording on Audible, the other a work on Open Library.
    run("UPDATE media_files SET probed = 1, media_info = json_object('tags',
             CASE WHEN path LIKE '%Lantern%' THEN json_object('asin', 'B0LANTERN1') ELSE json_object() END)")
    .await;
    run("UPDATE items SET metadata_at = NULL WHERE title LIKE '%Lantern%'").await;
    scan().await;
    let failed = books().await;
    for (poster, due, looked_up) in &failed {
        assert_eq!((poster, *due), (&None, Some(looked_up + 86_400)), "asked again a day later");
    }

    // The covers can be had now, but it isn't time yet.
    app.seed_picture(&format!("{base}/audnexus-images/lantern.jpg")).await;
    app.seed_picture(&format!("{base}/olcovers/b/id/7-L.jpg")).await;
    scan().await;
    assert_eq!(books().await, failed);

    run("UPDATE items SET cover_due_at = 1 WHERE kind = 'audiobook'").await;
    let described = mock.requested("GET /ol/works/");
    scan().await;
    for ((poster, due, looked_up), before) in books().await.iter().zip(&failed) {
        assert!(poster.is_some(), "the cover came");
        assert_eq!((*due, *looked_up), (None, before.2), "only the cover was fetched");
    }
    assert_eq!(mock.requested("GET /ol/works/"), described, "the work's description isn't asked for");

    // A work without a cover is asked for one less often.
    run("UPDATE items SET poster = NULL, openlibrary_id = 'OL404W', added_at = unixepoch() - 10 * 86400
         WHERE title = 'Small Hours'")
    .await;
    scan().await;
    let (poster, due, _) = books().await.remove(1);
    let days = (due.unwrap() - failed[1].2) / 86_400;
    assert_eq!((poster, days), (None, 10));
}

/// Resetting one field of a book reads its files again, under its other
/// edits too: reset later with the sources off, those are still what the
/// source gave.
#[tokio::test]
async fn an_audiobooks_edits_are_reset_one_after_the_other() {
    let (_mock, base) = start_mock().await;
    let app = TestApp::new(&base).await;
    app.seed_picture(&format!("{base}/audnexus-images/lantern.jpg")).await;
    app.seed_picture(&format!("{base}/olcovers/b/id/7-L.jpg")).await;
    let token = app.setup_admin().await;
    app.media_file("books/Imogen Vale/Small Hours/01.mp3");
    let lib = app.library(&token, "audiobooks", "books").await;
    let path = format!("/api/items/{}", app.single_item(&token, lib).await["id"]);
    let asin = Some(json!({"asin": "B0LANTERN1"}));
    let (status, book) = app.call(Method::POST, &format!("{path}/match"), Some(&token), asin).await;
    assert_eq!(status, StatusCode::OK, "{book}");

    let mine = json!({"summary": "Mine.", "series": "Night Porters", "series_index": 9, "narrators": ["Me"], "year": 2001,
                      "genres": ["Mine"]});
    let (status, _) = app.call(Method::PATCH, &path, Some(&token), Some(mine)).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = app.call(Method::PATCH, &path, Some(&token), Some(json!({"genres": null}))).await;
    assert_eq!(status, StatusCode::OK);
    // The refresh runs in the background.
    let mut book = Value::Null;
    for _ in 0..200 {
        book = app.get(&path, &token).await;
        if book["genres"] == json!(["Science Fiction & Fantasy", "Fantasy"]) && book["release_date"] == "2019-03-05" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!((&book["summary"], &book["year"]), (&json!("Mine."), &json!(2001)), "{book}");

    let off = Some(json!({"book_metadata": false}));
    let (status, _) = app.call(Method::PUT, "/api/settings", Some(&token), off).await;
    assert_eq!(status, StatusCode::OK);
    let (status, book) = app.call(Method::DELETE, &format!("{path}/edits"), Some(&token), None).await;
    assert_eq!(status, StatusCode::OK, "{book}");
    assert_eq!(book["summary"], "A lighthouse keeper charts a sea that glows.", "{book}");
    assert_eq!((&book["year"], &book["book"]["narrators"]), (&json!(2019), &json!(["June Ashby"])));
    assert_eq!((&book["book"]["series"], &book["book"]["series_index"]), (&json!("Tidewardens"), &json!(2.0)));
}

// ------------------------------------------------------------------ the real services
//
// `cargo test -p pley-server --test integration providers:: -- --ignored`
// checks the providers' real answers (a handful of requests). TheTVDB is asked
// with Pley's key, or PLEY_TEST_TVDB_KEY (and PLEY_TEST_TVDB_PIN for keys that
// need one).

#[tokio::test]
#[ignore = "talks to TVmaze, MusicBrainz and the Cover Art Archive"]
async fn live_tvmaze_and_musicbrainz() {
    let app = TestApp::with_endpoints(Endpoints::default()).await;
    let token = app.setup_admin().await;
    let (status, body) =
        app.call(Method::PUT, "/api/settings", Some(&token), Some(json!({"tv_metadata": "tvmaze"}))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    app.media_file("tv/Breaking Bad (2008)/Season 01/Breaking Bad - S01E01.mkv");
    app.media_file("tv/Breaking Bad (2008)/Specials/Breaking Bad - S00E01.mkv");
    app.media_file("music/Daft Punk/Discovery/01 - One More Time.mp3");

    let tv = app.library(&token, "shows", "tv").await;
    let show = app.single_item(&token, tv).await;
    assert_eq!((show["title"].as_str(), show["year"].as_i64()), (Some("Breaking Bad"), Some(2008)), "{show}");
    assert_eq!(show["studio"], "AMC");
    assert!(show["summary"].as_str().is_some_and(|s| s.contains("Walter White") && !s.contains('<')), "{show}");
    assert!(show["poster_url"].is_string(), "{show}");
    assert!(names(&show["cast"]).contains(&("Bryan Cranston".into(), "actor".into(), Some("Walter White".into()))));
    let seasons = app.children(&token, &show["id"]).await;
    let first = app.children(&token, &titled(&seasons, "Season 1")["id"]).await;
    assert!(titled(&first, "Pilot")["thumb_url"].is_string());
    let specials = app.children(&token, &titled(&seasons, "Specials")["id"]).await;
    titled(&specials, "El Camino: A Breaking Bad Movie");

    let music = app.library(&token, "music", "music").await;
    let artist = app.single_item(&token, music).await;
    assert_eq!(app.musicbrainz_id(&artist["id"]).await.as_deref(), Some(DAFT_PUNK));
    assert!(artist["genres"].as_array().is_some_and(|g| !g.is_empty()), "{artist}");
    let albums = app.children(&token, &artist["id"]).await;
    let album = app.get(&format!("/api/items/{}", titled(&albums, "Discovery")["id"]), &token).await;
    assert_eq!((album["year"].as_i64(), album["release_date"].as_str()), (Some(2001), Some("2001-02-26")));
    assert!(album["genres"].as_array().is_some_and(|g| g.iter().any(|g| g == "House")), "{album}");
    assert!(album["poster_url"].is_string(), "no cover from the Cover Art Archive: {album}");
}

#[tokio::test]
#[ignore = "talks to TheTVDB"]
async fn live_thetvdb() {
    // Pley's key, unless one is given.
    let key = std::env::var("PLEY_TEST_TVDB_KEY").unwrap_or_default();
    let pin = std::env::var("PLEY_TEST_TVDB_PIN").unwrap_or_default();
    let app = TestApp::with_endpoints(Endpoints::default()).await;
    let token = app.setup_admin().await;
    let settings = json!({"tv_metadata": "tvdb", "tvdb_api_key": key, "tvdb_pin": pin});
    let (status, body) = app.call(Method::PUT, "/api/settings", Some(&token), Some(settings)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    app.media_file("tv/Breaking Bad (2008)/Season 01/Breaking Bad - S01E01.mkv");
    app.media_file("tv/Breaking Bad (2008)/Specials/Breaking Bad - S00E01.mkv");

    let tv = app.library(&token, "shows", "tv").await;
    let show = app.single_item(&token, tv).await;
    assert_eq!((show["title"].as_str(), show["year"].as_i64()), (Some("Breaking Bad"), Some(2008)), "{show}");
    assert!(show["summary"].is_string() && show["poster_url"].is_string(), "{show}");
    assert!(show["content_rating"].is_string(), "{show}");
    assert!(names(&show["cast"]).iter().any(|(name, _, _)| name == "Bryan Cranston"), "{show}");
    let seasons = app.children(&token, &show["id"]).await;
    let first = app.children(&token, &titled(&seasons, "Season 1")["id"]).await;
    titled(&first, "Pilot");
}

#[tokio::test]
#[ignore = "talks to Audnexus and Open Library"]
async fn live_audnexus_and_open_library() {
    let app = TestApp::with_endpoints(Endpoints::default()).await;
    let token = app.setup_admin().await;
    app.media_file("books/Andy Weir/Project Hail Mary/01.mp3");
    app.media_file("books/Mary Wollstonecraft Shelley/Frankenstein, or, The Modern Prometheus/01.mp3");
    let lib = app.library(&token, "audiobooks", "books").await;
    let list = app.get(&format!("/api/libraries/{lib}/items"), &token).await;
    // Open Library by title and writer.
    for item in list["items"].as_array().unwrap() {
        let book = app.get(&format!("/api/items/{}", item["id"]), &token).await;
        // Not every work has a description.
        assert!(book["year"].is_i64() && book["poster_url"].is_string(), "{book}");
    }
    // Audnexus by the ASIN in the files.
    let hail_mary = list["items"].as_array().unwrap().iter().find(|b| b["title"] == "Project Hail Mary").unwrap();
    let info = MediaInfo { tags: [("asin".to_owned(), "B08G9PRS1K".to_owned())].into(), ..Default::default() };
    sqlx::query("UPDATE media_files SET media_info = ? WHERE item_id IN (SELECT id FROM items WHERE parent_id = ?)")
        .bind(serde_json::to_string(&info).unwrap())
        .bind(hail_mary["id"].as_i64())
        .execute(&app.state.db.write)
        .await
        .unwrap();
    sqlx::query("UPDATE items SET narrators = NULL WHERE id = ?")
        .bind(hail_mary["id"].as_i64())
        .execute(&app.state.db.write)
        .await
        .unwrap();
    app.state.metadata.refresh_item(hail_mary["id"].as_i64().unwrap()).await.unwrap();
    let book = app.get(&format!("/api/items/{}", hail_mary["id"]), &token).await;
    assert!(book["book"]["narrators"].as_array().is_some_and(|n| n.iter().any(|n| n == "Ray Porter")), "{book}");
}
