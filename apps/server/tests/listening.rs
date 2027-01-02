//! A music library's Recommended rows (docs/API.md: Listening): each
//! person's own, from what they play.

use crate::common;

use std::collections::HashMap;

use serde_json::{Value, json};

use common::TestApp;

const DAY: i64 = 86_400;

/// A library of four artists, three of them house, with its albums' ids.
async fn music(app: &TestApp, admin: &str) -> (i64, HashMap<String, i64>) {
    for (artist, album, tracks) in [
        ("Band", "Record", 3),
        ("Band", "Second", 3),
        ("Another", "First", 3),
        ("Third", "Thing", 3),
        ("Jazzer", "Blue", 3),
    ] {
        for n in 1..=tracks {
            app.media_file(&format!("music/{artist}/{album}/0{n} - {album} {n}.mp3"), 512);
        }
    }
    let lib = app.library(admin, "Music", "music", "music").await;
    let artists = app.ids(lib, admin).await;
    for (artist, genre) in [("Band", "House"), ("Another", "House"), ("Third", "house"), ("Jazzer", "Jazz")] {
        sqlx::query("INSERT OR IGNORE INTO item_genres (genre, library_id, kind, item_id) VALUES (?, ?, 'artist', ?)")
            .bind(genre)
            .bind(lib)
            .bind(artists[artist])
            .execute(&app.state.db.write)
            .await
            .unwrap();
    }
    let albums: Vec<(String, i64)> =
        sqlx::query_as("SELECT title, id FROM items WHERE kind = 'album'").fetch_all(&app.state.db.read).await.unwrap();
    (lib, albums.into_iter().collect())
}

/// Every track of an album played `times` times by the user named, the last `days` ago.
async fn played(app: &TestApp, user: &str, album: i64, times: i64, days: i64) {
    let at = pley::util::now() - days * DAY;
    sqlx::query(
        "INSERT INTO user_item_state (user_id, item_id, position_ms, watched, play_count, last_played_at, updated_at)
         SELECT u.id, i.id, 0, 1, ?, ?, ? FROM users u, items i WHERE u.username = ? AND i.parent_id = ?",
    )
    .bind(times)
    .bind(at)
    .bind(at)
    .bind(user)
    .bind(album)
    .execute(&app.state.db.write)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO play_history (user_id, item_id, viewed_at)
         SELECT u.id, i.id, ? FROM users u, items i WHERE u.username = ? AND i.parent_id = ?",
    )
    .bind(at)
    .bind(user)
    .bind(album)
    .execute(&app.state.db.write)
    .await
    .unwrap();
}

/// The library's rows, by their key without its library.
async fn rows(app: &TestApp, token: &str, lib: i64) -> Vec<(String, Value)> {
    let hubs = app.get(&format!("/api/libraries/{lib}/hubs"), token).await.body;
    hubs["hubs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| (h["key"].as_str().unwrap().trim_end_matches(&format!(":{lib}")).to_owned(), h.clone()))
        .collect()
}

fn titles(hub: &Value) -> Vec<&str> {
    let mut titles: Vec<&str> = hub["items"].as_array().unwrap().iter().map(|i| i["title"].as_str().unwrap()).collect();
    titles.sort_unstable();
    titles
}

#[tokio::test]
async fn a_music_librarys_rows_go_by_what_each_person_plays() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let (kid, _) = app.user(&admin, "kid", json!({"all_libraries": true})).await;
    let (lib, albums) = music(&app, &admin).await;
    let name: String = sqlx::query_scalar("SELECT username FROM users WHERE is_admin = 1")
        .fetch_one(&app.state.db.read)
        .await
        .unwrap();

    played(&app, &name, albums["Record"], 1, 1).await;
    played(&app, &name, albums["Blue"], 4, 200).await;
    // Played once, long ago: not one to rediscover.
    played(&app, &name, albums["Thing"], 1, 200).await;

    let mine = rows(&app, &admin, lib).await;
    let keys: Vec<&str> = mine.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(keys, ["recently_played", "rediscover", "because_you_played", "not_played", "recently_added"]);
    assert_eq!(mine[0].1["items"][0]["title"], "Record");
    assert_eq!(titles(&mine[0].1), ["Record"], "what was last played months ago isn't there");
    assert_eq!(titles(&mine[1].1), ["Blue"]);
    let state = &mine[1].1["items"][0]["user_state"];
    assert_eq!(state["play_count"], 12, "its three tracks' plays: {state}");
    assert!(state["last_played_at"].is_i64(), "{state}");
    assert_eq!(mine[2].1["title"], "Because You Played Band");
    assert_eq!(titles(&mine[2].1), ["First", "Thing"], "by those like Band, not Band's own");
    assert_eq!(titles(&mine[3].1), ["Second"], "First is suggested above already");

    // An album just played isn't suggested, though its artist is like another.
    played(&app, &name, albums["First"], 1, 0).await;
    let after = rows(&app, &admin, lib).await;
    assert_eq!(after[0].1["items"][0]["title"], "First", "the last played first");
    // Which artist Because You Played goes by changes with the day, and so what's left unplayed below it.
    for (key, hub) in after[1..].iter().filter(|(key, _)| key != "recently_added") {
        assert!(!titles(hub).contains(&"First"), "{key}: {hub}");
    }

    // What one person plays is theirs.
    let theirs = rows(&app, &kid, lib).await;
    assert_eq!(theirs.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["not_played", "recently_added"]);
    assert_eq!(theirs[0].1["items"].as_array().unwrap().len(), 5);
}

#[tokio::test]
async fn albums_hidden_from_someone_stay_out_of_their_rows() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let (kid, kid_id) = app.user(&admin, "kid", json!({"all_libraries": true})).await;
    let (lib, albums) = music(&app, &admin).await;
    played(&app, "kid", albums["Record"], 1, 1).await;
    played(&app, "kid", albums["Blue"], 4, 200).await;
    for album in ["Record", "Blue", "First", "Second"] {
        sqlx::query("INSERT INTO item_labels (item_id, label) VALUES (?, 'grown-ups')")
            .bind(albums[album])
            .execute(&app.state.db.write)
            .await
            .unwrap();
    }
    sqlx::query("INSERT INTO user_label_rules (user_id, label, kind) VALUES (?, 'grown-ups', 'hide')")
        .bind(kid_id)
        .execute(&app.state.db.write)
        .await
        .unwrap();
    for (key, hub) in rows(&app, &kid, lib).await {
        assert_eq!(titles(&hub), ["Thing"], "{key}");
    }
}

#[tokio::test]
async fn because_you_played_goes_on_past_artists_with_nothing_to_suggest() {
    let app = TestApp::new().await;
    let admin = app.setup_admin().await;
    let (kid, kid_id) = app.user(&admin, "kid", json!({"all_libraries": true})).await;
    // More artists just like Band than the row looks at, and one a little less so.
    let alike: Vec<String> = (1..=25).map(|n| format!("Alike {n}")).collect();
    for artist in alike.iter().map(String::as_str).chain(["Band", "Cousin"]) {
        app.media_file(&format!("music/{artist}/{artist} Album/01 - Song.mp3"), 512);
    }
    let lib = app.library(&admin, "Music", "music", "music").await;
    let artists = app.ids(lib, &admin).await;
    let albums: HashMap<String, i64> = sqlx::query_as("SELECT title, id FROM items WHERE kind = 'album'")
        .fetch_all(&app.state.db.read)
        .await
        .unwrap()
        .into_iter()
        .collect();
    let genre = async |artist: &str, genre: &str| {
        sqlx::query("INSERT INTO item_genres (genre, library_id, kind, item_id) VALUES (?, ?, 'artist', ?)")
            .bind(genre)
            .bind(lib)
            .bind(artists[artist])
            .execute(&app.state.db.write)
            .await
            .unwrap();
    };
    for artist in alike.iter().map(String::as_str).chain(["Band", "Cousin"]) {
        genre(artist, "House").await;
    }
    genre("Cousin", "Disco").await;
    let because = async |token: &str| {
        let rows = rows(&app, token, lib).await;
        let row = rows.iter().find(|(key, _)| key == "because_you_played");
        row.map(|(_, hub)| titles(hub).into_iter().map(str::to_owned).collect::<Vec<_>>())
    };

    // Theirs are in Jump Back In: played in its 90 days, before the 60 the artist comes from.
    let name: String = sqlx::query_scalar("SELECT username FROM users WHERE is_admin = 1")
        .fetch_one(&app.state.db.read)
        .await
        .unwrap();
    played(&app, &name, albums["Band Album"], 1, 1).await;
    for artist in &alike {
        played(&app, &name, albums[&format!("{artist} Album")], 1, 70).await;
    }
    assert_eq!(because(&admin).await, Some(vec!["Cousin Album".to_owned()]));

    // Or they are hidden from who asks.
    played(&app, "kid", albums["Band Album"], 1, 1).await;
    for artist in &alike {
        sqlx::query("INSERT INTO item_labels (item_id, label) VALUES (?, 'grown-ups')")
            .bind(artists[artist])
            .execute(&app.state.db.write)
            .await
            .unwrap();
    }
    sqlx::query("INSERT INTO user_label_rules (user_id, label, kind) VALUES (?, 'grown-ups', 'hide')")
        .bind(kid_id)
        .execute(&app.state.db.write)
        .await
        .unwrap();
    assert_eq!(because(&kid).await, Some(vec!["Cousin Album".to_owned()]));
}
