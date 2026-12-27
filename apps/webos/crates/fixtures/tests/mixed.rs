//! The library of movies and shows together against the fixture server: its listing, its folders
//! page by page, and its playlists.

mod common;

use common::Api;
use pley_fixtures::{FixtureServer, Options, ids};
use serde_json::{Value, json};

fn server() -> FixtureServer {
    FixtureServer::start_with(Options { mixed: true, scan_every: None, ..Options::default() }).unwrap()
}

fn names(list: &Value, field: &str) -> Vec<String> {
    list.as_array().unwrap().iter().map(|v| v[field].as_str().unwrap().to_string()).collect()
}

#[test]
fn one_library_lists_movies_and_shows() {
    let server = server();
    let api = Api::alex(&server);
    let library = api.get(&format!("/api/libraries/{}", ids::MIXED)).json();
    assert_eq!((&library["mixed"], &library["kind"]), (&json!(true), &json!("movies")));
    let all = api.get(&format!("/api/libraries/{}/items", ids::MIXED)).json();
    assert_eq!(all["total"], library["item_count"]);
    let kinds = names(&all["items"], "kind");
    assert!(kinds.iter().any(|k| k == "movie") && kinds.iter().any(|k| k == "show"));
    // Without the option there is none, and the others are never mixed.
    let plain = FixtureServer::start();
    let libraries = Api::alex(&plain).get("/api/libraries").json();
    assert!(libraries.as_array().unwrap().iter().all(|l| l["mixed"] == json!(false) && l["id"] != ids::MIXED));
}

#[test]
fn folders_are_browsed_a_level_at_a_time() {
    let server = server();
    let api = Api::alex(&server);
    let level = |folder: &str| api.get(&format!("/api/libraries/{}/folders{folder}", ids::MIXED)).json();
    let top = level("");
    assert_eq!(names(&top["folders"], "name"), ["Atlas of Small Islands", "Festival Shorts", "History", "Nature"]);
    assert_eq!(names(&top["items"], "kind"), ["episode", "episode", "movie", "movie"]);
    assert_eq!((&top["parent"], &top["more"]), (&Value::Null, &json!(false)));
    let nature = level("?folder=0%2FNature");
    assert_eq!(names(&nature["folders"], "key"), ["0/Nature/Mountains"]);
    assert_eq!(names(&nature["items"], "title"), ["The Long Reef", "Salt and Stone"]);
    assert_eq!(nature["parent"], json!(""));
    assert_eq!(level("?folder=0%2FNature%2FMountains")["parent"], json!("0/Nature"));
    // A folder that is gone is empty; what isn't a folder of a mixed library is refused.
    assert_eq!(level("?folder=0%2FGone")["items"], json!([]));
    let refused = |path: &str| api.get(path).status;
    assert_eq!(refused(&format!("/api/libraries/{}/folders?folder=nature", ids::MIXED)), 400);
    assert_eq!(refused(&format!("/api/libraries/{}/folders", ids::MOVIES)), 400);
}

#[test]
fn a_long_folder_comes_in_pages() {
    let server = server();
    let api = Api::alex(&server);
    let page = |offset: i64| {
        let path = format!("/api/libraries/{}/folders?folder=0%2FFestival%20Shorts&offset={offset}", ids::MIXED);
        let page = api.get(&path).json();
        (page["items"].as_array().unwrap().len() as i64, page["more"].as_bool().unwrap())
    };
    assert_eq!(page(0), (200, true));
    assert_eq!(page(200), (ids::MIXED_SHORTS - 200, false));
    assert_eq!(page(ids::MIXED_SHORTS), (0, false));
}

#[test]
fn a_librarys_playlists_are_those_with_something_from_it() {
    let server = server();
    let api = Api::alex(&server);
    let of = |query: &str| names(&api.get(&format!("/api/playlists{query}")).json()["playlists"], "title");
    assert_eq!(of(""), ["Favorites", "Rainy Sunday", "Road Trip", "Unwatched Comedies"]);
    assert_eq!(of(&format!("?library_id={}", ids::MIXED)), ["Rainy Sunday"]);
    // A library's smart ones are among them.
    assert_eq!(of(&format!("?library_id={}", ids::MOVIES)), ["Favorites", "Unwatched Comedies"]);
}
