//! `.plexmatch` files (docs/DEVELOPMENT.md, .plexmatch files): which show
//! a folder is and which episodes its files are, whatever their names say.
//! TMDB is a local stand-in that knows two shows; nothing leaves the machine.

use crate::common;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::{Query, State};
use axum::http::{StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use parking_lot::Mutex;
use serde_json::{Value, json};

use common::TestApp;

#[derive(Clone, Default)]
struct Mock {
    requests: Arc<Mutex<Vec<String>>>,
}

impl Mock {
    fn requested(&self, prefix: &str) -> usize {
        self.requests.lock().iter().filter(|r| r.starts_with(prefix)).count()
    }
}

fn show(name: &str, date: &str) -> Value {
    json!({
        "name": name, "original_name": name, "overview": format!("The story of {name}."), "tagline": "",
        "vote_average": 7.0, "first_air_date": date, "genres": [], "networks": [], "poster_path": null,
        "backdrop_path": null, "external_ids": {"imdb_id": null, "tvdb_id": null},
        "content_ratings": {"results": []}, "aggregate_credits": {"cast": []}, "created_by": []
    })
}

fn tmdb_answer(path: &str, query: &[(String, String)]) -> Option<Value> {
    let param = |name: &str| query.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str());
    let result = |id: i64, name: &str, date: &str| json!({"results": [{"id": id, "name": name, "original_name": name, "first_air_date": date, "popularity": 10.0}]});
    Some(match path {
        "/search/tv" => match param("query") {
            Some("Harbor Lights") => result(101, "Harbor Lights", "2015-09-14"),
            Some("Quay Street") => result(202, "Quay Street", "2021-03-01"),
            _ => json!({"results": []}),
        },
        "/find/290001" if param("external_source") == Some("tvdb_id") => {
            json!({"movie_results": [], "tv_results": [{"id": 101}]})
        }
        "/tv/101" => show("Harbor Lights", "2015-09-14"),
        "/tv/202" => show("Quay Street", "2021-03-01"),
        path => {
            let (id, season) = path.strip_prefix("/tv/")?.split_once("/season/")?;
            let season: i64 = season.parse().ok()?;
            let episodes: Vec<Value> = (1..=4)
                .map(|n| {
                    json!({"episode_number": n, "name": format!("{id} S{season}E{n}"), "overview": "",
                           "air_date": "2016-01-01", "still_path": null, "vote_average": 7.0, "crew": [],
                           "guest_stars": []})
                })
                .collect();
            json!({"name": format!("Season {season}"), "overview": "", "poster_path": null,
                   "air_date": "2016-01-01", "episodes": episodes})
        }
    })
}

async fn serve(State(mock): State<Mock>, uri: Uri, Query(query): Query<Vec<(String, String)>>) -> Response {
    mock.requests.lock().push(format!("{}?{}", uri.path(), uri.query().unwrap_or_default()));
    match uri.path().strip_prefix("/tmdb").and_then(|path| tmdb_answer(path, &query)) {
        Some(body) => axum::Json(body).into_response(),
        None => (StatusCode::NOT_FOUND, axum::Json(json!({"status_code": 34}))).into_response(),
    }
}

/// Pley with TMDB at the stand-in, and an administrator.
async fn world() -> (TestApp, Mock, String) {
    let mock = Mock::default();
    let router = Router::new().fallback(serve).with_state(mock.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr: SocketAddr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let base = format!("http://{addr}");
    let app = TestApp::with_config(|c| {
        c.metadata_endpoints = Some(pley::providers::Endpoints {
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
        });
    })
    .await;
    let admin = app.setup_admin().await;
    let reply = app.put("/api/settings", &admin, json!({"tmdb_api_key": "test-key"})).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    app.wait_for_scans().await;
    (app, mock, admin)
}

fn write(app: &TestApp, rel: &str, text: &str) {
    let path = app.media_path(rel);
    std::fs::create_dir_all(std::path::Path::new(&path).parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// Has every file count as probed, as if a transcoder had read it: a rescan
/// finds it unchanged.
async fn probed(app: &TestApp) {
    sqlx::query("UPDATE media_files SET probed = 1").execute(&app.state.db.write).await.unwrap();
}

async fn rescan(app: &TestApp, admin: &str, library: i64) {
    let reply = app.post(&format!("/api/libraries/{library}/scan"), admin, json!({})).await;
    assert_eq!(reply.status, StatusCode::ACCEPTED);
    app.wait_for_scans().await;
}

/// Every episode's file, by its show, season and episode.
async fn episodes(app: &TestApp) -> Vec<String> {
    let rows: Vec<(String, i64, i64, String)> = sqlx::query_as(
        "SELECT s.title, n.idx, e.idx, f.path FROM media_files f JOIN items e ON e.id = f.item_id
         JOIN items n ON n.id = e.parent_id JOIN items s ON s.id = e.grandparent_id
         ORDER BY s.title, n.idx, e.idx, f.path",
    )
    .fetch_all(&app.state.db.read)
    .await
    .unwrap();
    rows.into_iter()
        .map(|(show, season, episode, path)| {
            let file = path.replace('\\', "/");
            format!("{show} {season}x{episode} {}", file.rsplit('/').next().unwrap())
        })
        .collect()
}

/// Waits until the library's episodes, refreshed in the background, are `expected`.
async fn settled(app: &TestApp, expected: &[&str]) {
    for _ in 0..300 {
        if episodes(app).await == expected {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(episodes(app).await, expected);
}

async fn show_id(app: &TestApp, title: &str) -> i64 {
    sqlx::query_scalar("SELECT id FROM items WHERE kind = 'show' AND title = ?")
        .bind(title)
        .fetch_one(&app.state.db.read)
        .await
        .unwrap()
}

#[tokio::test]
async fn an_id_and_a_season_match_folders_named_after_neither() {
    let (app, mock, admin) = world().await;
    // Each season in a folder of its own name, as some releases come.
    app.media_file("shows/The Long Tide/01.mkv", 1000);
    app.media_file("shows/The Long Tide/02.mkv", 1001);
    write(&app, "shows/The Long Tide/.plexmatch", "tmdbid: 101\nseason: 1\n");
    app.media_file("shows/The Return/01.mkv", 1002);
    write(&app, "shows/The Return/.plexmatch", "\u{feff}TmdbId: 101\r\nSeason: 2\r\n");
    app.library(&admin, "Shows", "shows", "shows").await;

    settled(&app, &["Harbor Lights 1x1 01.mkv", "Harbor Lights 1x2 02.mkv", "Harbor Lights 2x1 01.mkv"]).await;
    assert_eq!(mock.requested("/tmdb/search/"), 0);
}

#[tokio::test]
async fn lines_and_patterns_number_files_their_names_dont() {
    let (app, _, admin) = world().await;
    app.media_file("shows/Harbor Lights/Part One/Landfall.mkv", 1000);
    app.media_file("shows/Harbor Lights/Part One/Storm.mkv", 1001);
    app.media_file("shows/Harbor Lights/Part Two/HL-201-dusk.mkv", 1002);
    app.media_file("shows/Harbor Lights/Part Two/Making Of.mkv", 1003);
    // A name that says so keeps its own number.
    app.media_file("shows/Harbor Lights/Part Two/Harbor Lights S02E04.mkv", 1004);
    write(
        &app,
        "shows/Harbor Lights/.plexmatch",
        "# From the box set\ntmdbid: 101\nep: S01E01: Part One/Landfall.mkv\nep: S01E02-E03: Part One/Storm.mkv\n\
         ep: SP01: Part Two/Making Of.mkv\npattern: Part Two/HL-{see}-*\n",
    );
    app.library(&admin, "Shows", "shows", "shows").await;

    settled(
        &app,
        &[
            "Harbor Lights 0x1 Making Of.mkv",
            "Harbor Lights 1x1 Landfall.mkv",
            "Harbor Lights 1x2 Storm.mkv",
            "Harbor Lights 2x1 HL-201-dusk.mkv",
            "Harbor Lights 2x4 Harbor Lights S02E04.mkv",
        ],
    )
    .await;
}

#[tokio::test]
async fn a_file_that_comes_changes_and_goes_matches_scanned_episodes_again() {
    let (app, _, admin) = world().await;
    app.media_file("shows/Quay Street/01 - Landfall.mkv", 1000);
    let library = app.library(&admin, "Shows", "shows", "shows").await;
    settled(&app, &["Quay Street 1x1 01 - Landfall.mkv"]).await;
    let show = show_id(&app, "Quay Street").await;

    let hints = "shows/Quay Street/.plexmatch";
    write(&app, hints, "tmdbid: 101\nep: S02E03: 01 - Landfall.mkv\n");
    // A change of that file alone is noticed.
    probed(&app).await;
    app.state.scanner.enqueue_changes(library, vec![app.media.path().join(hints)]);
    app.wait_for_scans().await;
    settled(&app, &["Harbor Lights 2x3 01 - Landfall.mkv"]).await;
    assert_eq!(show_id(&app, "Harbor Lights").await, show);

    // And of a file that is still to be probed, with no transcoder to do it.
    sqlx::query("UPDATE media_files SET probed = 0").execute(&app.state.db.write).await.unwrap();
    write(&app, hints, "tmdbid: 101\nep: S02E04: 01 - Landfall.mkv\n# longer\n");
    rescan(&app, &admin, library).await;
    settled(&app, &["Harbor Lights 2x4 01 - Landfall.mkv"]).await;
    // With the details of the episode it is now.
    let title: String = sqlx::query_scalar("SELECT title FROM items WHERE kind = 'episode'")
        .fetch_one(&app.state.db.read)
        .await
        .unwrap();
    assert_eq!(title, "101 S2E4");

    std::fs::remove_file(app.media_path(hints)).unwrap();
    probed(&app).await;
    rescan(&app, &admin, library).await;
    settled(&app, &["Quay Street 1x1 01 - Landfall.mkv"]).await;
    assert_eq!(show_id(&app, "Quay Street").await, show);
}

#[tokio::test]
async fn a_title_and_year_are_what_a_show_is_searched_for_by() {
    let (app, _, admin) = world().await;
    app.media_file("shows/hl complete box/Season 1/e01.mkv", 1000);
    write(&app, "shows/hl complete box/.plexmatch", "title: Harbor Lights\nyear: 2015\n");
    let library = app.library(&admin, "Shows", "shows", "shows").await;
    settled(&app, &["Harbor Lights 1x1 e01.mkv"]).await;
    let show = show_id(&app, "Harbor Lights").await;

    // The one it found is let go of with the title.
    write(&app, "shows/hl complete box/.plexmatch", "title: Quay Street\n");
    rescan(&app, &admin, library).await;
    settled(&app, &["Quay Street 1x1 e01.mkv"]).await;
    assert_eq!(show_id(&app, "Quay Street").await, show);
}

#[tokio::test]
async fn what_was_watched_follows_a_file_to_its_new_episode() {
    let (app, _, admin) = world().await;
    app.media_file("shows/Quay Street/Quay Street 1.mkv", 1000);
    app.media_file("shows/Quay Street/Quay Street 2.mkv", 1001);
    let library = app.library(&admin, "Shows", "shows", "shows").await;
    settled(&app, &["Quay Street 1x1 Quay Street 1.mkv", "Quay Street 1x2 Quay Street 2.mkv"]).await;
    let watched = async || -> Vec<(i64, i64)> {
        sqlx::query_as(
            "SELECT n.idx, e.idx FROM user_item_state u JOIN items e ON e.id = u.item_id
             JOIN items n ON n.id = e.parent_id WHERE u.watched = 1 AND e.kind = 'episode'",
        )
        .fetch_all(&app.state.db.read)
        .await
        .unwrap()
    };
    let first: i64 = sqlx::query_scalar("SELECT id FROM items WHERE kind = 'episode' AND idx = 1")
        .fetch_one(&app.state.db.read)
        .await
        .unwrap();
    watch(&app, &admin, first).await;
    assert_eq!(watched().await, [(1, 1)]);

    write(&app, "shows/Quay Street/.plexmatch", "season: 2\n");
    probed(&app).await;
    rescan(&app, &admin, library).await;
    settled(&app, &["Quay Street 2x1 Quay Street 1.mkv", "Quay Street 2x2 Quay Street 2.mkv"]).await;
    assert_eq!(watched().await, [(2, 1)]);
}

#[tokio::test]
async fn it_wins_over_an_nfo_file_but_not_over_fix_match() {
    let (app, _, admin) = world().await;
    app.media_file("shows/Box/Season 1/e01.mkv", 1000);
    write(&app, "shows/Box/tvshow.nfo", r#"<tvshow><title>Quay</title><uniqueid type="tmdb">202</uniqueid></tvshow>"#);
    write(&app, "shows/Box/.plexmatch", "tmdbid: 101\n");
    let library = app.library(&admin, "Shows", "shows", "shows").await;
    settled(&app, &["Harbor Lights 1x1 e01.mkv"]).await;

    let show = show_id(&app, "Harbor Lights").await;
    let reply = app.post(&format!("/api/items/{show}/match"), &admin, json!({"tmdb_id": 202})).await;
    assert!(reply.status.is_success(), "{:?}", reply.body);
    settled(&app, &["Quay Street 1x1 e01.mkv"]).await;
    write(&app, "shows/Box/.plexmatch", "tmdbid: 101\ntitle: Harbor Lights\n");
    rescan(&app, &admin, library).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    settled(&app, &["Quay Street 1x1 e01.mkv"]).await;
}

/// A show's match, and the episodes watched, by season and episode.
async fn kept(app: &TestApp, show: i64) -> (Option<i64>, Vec<(i64, i64)>) {
    let tmdb = sqlx::query_scalar("SELECT tmdb_id FROM items WHERE id = ?").bind(show);
    let watched = sqlx::query_as(
        "SELECT n.idx, e.idx FROM user_item_state u JOIN items e ON e.id = u.item_id
         JOIN items n ON n.id = e.parent_id
         WHERE u.watched = 1 AND e.kind = 'episode' AND e.grandparent_id = ? ORDER BY 1, 2",
    )
    .bind(show);
    (tmdb.fetch_one(&app.state.db.read).await.unwrap(), watched.fetch_all(&app.state.db.read).await.unwrap())
}

async fn watch(app: &TestApp, admin: &str, item: i64) {
    let reply = app.post(&format!("/api/items/{item}/watched"), admin, json!({})).await;
    assert!(reply.status.is_success(), "{:?}", reply.body);
}

#[tokio::test]
async fn sonarrs_files_leave_a_library_scanned_before_as_it_was() {
    let (app, _, admin) = world().await;
    app.media_file("shows/Harbor Lights/Season 1/Harbor Lights - S01E01.mkv", 1000);
    app.media_file("shows/Harbor Lights/Season 1/Harbor Lights - S01E02.mkv", 1001);
    app.media_file("shows/Quay Street/Season 1/Quay Street - S01E01.mkv", 1002);
    let library = app.library(&admin, "Shows", "shows", "shows").await;
    let before = episodes(&app).await;
    let (harbor, quay) = (show_id(&app, "Harbor Lights").await, show_id(&app, "Quay Street").await);
    watch(&app, &admin, harbor).await;

    // The second one's id is one TMDB doesn't know.
    let lines =
        "Episode: S01E01: Season 1/Harbor Lights - S01E01.mkv\nEpisode: S01E02: Season 1/Harbor Lights - S01E02.mkv\n";
    write(
        &app,
        "shows/Harbor Lights/.plexmatch",
        &format!("Title: Harbor Lights\nYear: 2015\nTvdbId: 290001\n{lines}"),
    );
    write(&app, "shows/Quay Street/.plexmatch", "Title: Quay Street\nYear: 2021\nTvdbId: 999\n");
    probed(&app).await;
    rescan(&app, &admin, library).await;
    assert_eq!(episodes(&app).await, before);
    assert_eq!(kept(&app, harbor).await, (Some(101), vec![(1, 1), (1, 2)]));
    assert_eq!(kept(&app, quay).await, (Some(202), vec![]));
}

#[tokio::test]
async fn shows_become_one_and_part_again_with_what_was_watched() {
    let (app, _, admin) = world().await;
    app.media_file("shows/Harbor Lights/Harbor Lights S01E01.mkv", 1000);
    app.media_file("shows/Quay Street/Quay Street S02E01.mkv", 1001);
    let library = app.library(&admin, "Shows", "shows", "shows").await;
    let (harbor, quay) = (show_id(&app, "Harbor Lights").await, show_id(&app, "Quay Street").await);
    watch(&app, &admin, harbor).await;
    watch(&app, &admin, quay).await;
    probed(&app).await;

    write(&app, "shows/Harbor Lights/.plexmatch", "tmdbid: 101\n");
    write(&app, "shows/Quay Street/.plexmatch", "tmdbid: 101\n");
    rescan(&app, &admin, library).await;
    let one = ["Harbor Lights 1x1 Harbor Lights S01E01.mkv", "Harbor Lights 2x1 Quay Street S02E01.mkv"];
    settled(&app, &one).await;
    assert_eq!(kept(&app, harbor).await, (Some(101), vec![(1, 1), (2, 1)]));

    // Without the file of the folder the show is named after, the other
    // one's still says what it is.
    std::fs::remove_file(app.media_path("shows/Harbor Lights/.plexmatch")).unwrap();
    write(&app, "shows/Quay Street/.plexmatch", "tmdbid: 202\n# longer\n");
    rescan(&app, &admin, library).await;
    settled(&app, &["Harbor Lights 1x1 Harbor Lights S01E01.mkv", "Quay Street 2x1 Quay Street S02E01.mkv"]).await;
    assert_eq!(kept(&app, harbor).await, (Some(101), vec![(1, 1)]));
    assert_eq!(kept(&app, show_id(&app, "Quay Street").await).await, (Some(202), vec![(2, 1)]));
}

#[tokio::test]
async fn a_folder_without_its_file_leaves_the_show_it_was_joined_to() {
    let (app, _, admin) = world().await;
    app.media_file("shows/Harbor Lights/Harbor Lights S01E01.mkv", 1000);
    app.media_file("shows/Quay Street/Quay Street S02E01.mkv", 1001);
    write(&app, "shows/Harbor Lights/.plexmatch", "tmdbid: 202\n");
    write(&app, "shows/Quay Street/.plexmatch", "tmdbid: 202\n");
    let library = app.library(&admin, "Shows", "shows", "shows").await;
    settled(&app, &["Quay Street 1x1 Harbor Lights S01E01.mkv", "Quay Street 2x1 Quay Street S02E01.mkv"]).await;

    // The first folder's, which the show is named after.
    std::fs::remove_file(app.media_path("shows/Harbor Lights/.plexmatch")).unwrap();
    probed(&app).await;
    rescan(&app, &admin, library).await;
    settled(&app, &["Harbor Lights 1x1 Harbor Lights S01E01.mkv", "Quay Street 2x1 Quay Street S02E01.mkv"]).await;
}

/// The same when only that file's change is looked at, as the folder watcher
/// has it: the show's other folders say what they are all the same.
#[tokio::test]
async fn a_folders_file_that_goes_is_noticed_by_itself() {
    let (app, _, admin) = world().await;
    let folders = ["Odd A", "Odd B", "Odd C"];
    for (i, folder) in folders.into_iter().enumerate() {
        app.media_file(&format!("shows/{folder}/01.mkv"), 1000 + i);
        write(&app, &format!("shows/{folder}/.plexmatch"), &format!("tmdbid: 101\nseason: {}\n", i + 1));
    }
    let library = app.library(&admin, "Shows", "shows", "shows").await;
    settled(&app, &["Harbor Lights 1x1 01.mkv", "Harbor Lights 2x1 01.mkv", "Harbor Lights 3x1 01.mkv"]).await;

    // The one the show is named after.
    probed(&app).await;
    let first = app.media_path("shows/Odd A/.plexmatch");
    std::fs::remove_file(&first).unwrap();
    app.state.scanner.enqueue_changes(library, vec![first.into()]);
    app.wait_for_scans().await;
    settled(&app, &["Harbor Lights 2x1 01.mkv", "Harbor Lights 3x1 01.mkv", "Odd A 1x1 01.mkv"]).await;
}

/// Bonus material keeps its place beside the episodes that a pattern
/// numbers, whose names begin alike; a line that names it makes it one.
#[tokio::test]
async fn a_pattern_leaves_bonus_material_alone() {
    let (app, _, admin) = world().await;
    app.media_file("shows/Harbor Lights/01 - Landfall.mkv", 1000);
    app.media_file("shows/Harbor Lights/01 - Landfall-trailer.mkv", 1001);
    app.media_file("shows/Harbor Lights/02 - Storm-behindthescenes.mkv", 1002);
    let hints = "shows/Harbor Lights/.plexmatch";
    write(&app, hints, "tmdbid: 101\nseason: 1\npattern: {ep} - *\n");
    let library = app.library(&admin, "Shows", "shows", "shows").await;
    settled(&app, &["Harbor Lights 1x1 01 - Landfall.mkv"]).await;
    let extras = "SELECT count(*) FROM items WHERE kind = 'extra'";
    let count: i64 = sqlx::query_scalar(extras).fetch_one(&app.state.db.read).await.unwrap();
    assert_eq!(count, 2);

    write(&app, hints, "tmdbid: 101\nseason: 1\npattern: {ep} - *\nep: SP01: 02 - Storm-behindthescenes.mkv\n");
    probed(&app).await;
    rescan(&app, &admin, library).await;
    settled(&app, &["Harbor Lights 0x1 02 - Storm-behindthescenes.mkv", "Harbor Lights 1x1 01 - Landfall.mkv"]).await;
}

/// A show that only its season folders' files name stays what it is while
/// none of them can be read, and isn't looked up by its folder's name.
#[cfg(unix)]
#[tokio::test]
async fn a_show_stays_matched_while_its_season_folders_cant_be_read() {
    use std::os::unix::fs::PermissionsExt;
    let (app, mock, admin) = world().await;
    app.media_file("shows/Box/The Long Tide/01.mkv", 1000);
    write(&app, "shows/Box/The Long Tide/.plexmatch", "tmdbid: 101\nseason: 1\n");
    let library = app.library(&admin, "Shows", "shows", "shows").await;
    let expected = ["Harbor Lights 1x1 01.mkv"];
    settled(&app, &expected).await;
    let show = show_id(&app, "Harbor Lights").await;
    watch(&app, &admin, show).await;
    let before = kept(&app, show).await;
    probed(&app).await;

    let season = app.media_path("shows/Box/The Long Tide");
    let mode = |mode: u32| std::fs::set_permissions(&season, std::fs::Permissions::from_mode(mode)).unwrap();
    mode(0o000);
    // Whoever runs as root reads it all the same.
    if std::fs::read_dir(&season).is_ok() {
        mode(0o755);
        return;
    }
    let searched = mock.requested("/tmdb/search/tv");
    rescan(&app, &admin, library).await;
    mode(0o755);
    settled(&app, &expected).await;
    assert_eq!((show_id(&app, "Harbor Lights").await, kept(&app, show).await), (show, before.clone()));
    assert_eq!(mock.requested("/tmdb/search/tv"), searched, "not looked up by its folder's name");

    rescan(&app, &admin, library).await;
    settled(&app, &expected).await;
    assert_eq!(kept(&app, show).await, before);

    // Its file gone from a folder that can be read, it is.
    std::fs::remove_file(app.media_path("shows/Box/The Long Tide/.plexmatch")).unwrap();
    probed(&app).await;
    rescan(&app, &admin, library).await;
    settled(&app, &["Box 1x1 01.mkv"]).await;
}

#[tokio::test]
async fn a_season_that_comes_with_a_file_speaks_for_itself_alone() {
    let (app, _, admin) = world().await;
    app.media_file("shows/Quay Street/Season 1/Quay Street S01E01.mkv", 1000);
    let library = app.library(&admin, "Shows", "shows", "shows").await;
    let show = show_id(&app, "Quay Street").await;
    assert_eq!(kept(&app, show).await.0, Some(202));

    // Another show's id would bring its age rating to the seasons there.
    app.media_file("shows/Quay Street/Season 2/01.mkv", 1001);
    write(&app, "shows/Quay Street/Season 2/.plexmatch", "tmdbid: 101\ntitle: Harbor Lights\nseason: 2\n");
    probed(&app).await;
    rescan(&app, &admin, library).await;
    settled(&app, &["Quay Street 1x1 Quay Street S01E01.mkv", "Quay Street 2x1 01.mkv"]).await;
    assert_eq!(kept(&app, show).await.0, Some(202));

    // Every season says so: they agree.
    write(&app, "shows/Quay Street/Season 1/.plexmatch", "tmdbid: 101\n");
    rescan(&app, &admin, library).await;
    settled(&app, &["Harbor Lights 1x1 Quay Street S01E01.mkv", "Harbor Lights 2x1 01.mkv"]).await;
}

#[tokio::test]
async fn shows_matched_by_hand_stay_apart_whatever_their_files_say() {
    let (app, _, admin) = world().await;
    app.media_file("shows/Box One/S01E01.mkv", 1000);
    app.media_file("shows/Box Two/S02E01.mkv", 1001);
    let library = app.library(&admin, "Shows", "shows", "shows").await;
    let (one, two) = (show_id(&app, "Box One").await, show_id(&app, "Box Two").await);
    let reply = app.post(&format!("/api/items/{two}/match"), &admin, json!({"tmdb_id": 202})).await;
    assert!(reply.status.is_success(), "{:?}", reply.body);
    let apart = ["Harbor Lights 1x1 S01E01.mkv", "Quay Street 2x1 S02E01.mkv"];
    settled(&app, &["Box One 1x1 S01E01.mkv", "Quay Street 2x1 S02E01.mkv"]).await;

    write(&app, "shows/Box One/.plexmatch", "tmdbid: 101\n");
    write(&app, "shows/Box Two/.plexmatch", "tmdbid: 101\ntitle: Harbor Lights\n");
    probed(&app).await;
    // The second scan knows what the files said in the first.
    for _ in 0..2 {
        rescan(&app, &admin, library).await;
        settled(&app, &apart).await;
        assert_eq!((kept(&app, one).await.0, kept(&app, two).await.0), (Some(101), Some(202)));
    }

    // One whose file names the show chosen by hand goes with it.
    app.media_file("shows/Box Three/S03E01.mkv", 1002);
    write(&app, "shows/Box Three/.plexmatch", "tmdbid: 202\n");
    rescan(&app, &admin, library).await;
    settled(&app, &[apart[0], apart[1], "Quay Street 3x1 S03E01.mkv"]).await;
}

#[tokio::test]
async fn in_a_mixed_library_it_makes_a_folder_a_show() {
    let (app, _, admin) = world().await;
    app.media_file("media/Box/Landfall.mkv", 1000);
    app.media_file("media/Some Film/Some Film.mkv", 1001);
    write(&app, "media/Box/.plexmatch", "tmdbid: 101\nep: S01E01: Landfall.mkv\n");
    // A season's folder doesn't make a show of the one it is in.
    app.media_file("media/Films/Other Film.mkv", 1002);
    app.media_file("media/Films/Season 1/S01E01.mkv", 1003);
    write(&app, "media/Films/Season 1/.plexmatch", "tmdbid: 202\n");
    // Directly in a library folder it would speak for every title: left out.
    write(&app, "media/.plexmatch", "tmdbid: 202\n");
    let body = json!({"name": "Mixed", "kind": "shows", "paths": [app.media_path("media")], "folder_kinds": ["auto"]});
    let made = app.post("/api/libraries", &admin, body).await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.body);
    app.wait_for_scans().await;

    settled(&app, &["Harbor Lights 1x1 Landfall.mkv", "Quay Street 1x1 S01E01.mkv"]).await;
    let films: Vec<String> = sqlx::query_scalar("SELECT title FROM items WHERE kind = 'movie' ORDER BY title")
        .fetch_all(&app.state.db.read)
        .await
        .unwrap();
    assert_eq!(films, ["Other Film", "Some Film"]);
}
