//! A library of movies and shows together, driven headless against the fake server: its five tabs,
//! browsing its folders, and its playlists.

mod common;

use common::TestApp;
use pley_base::Key;
use pley_fixtures::{Mode, ServerEvent, ids};
use pley_shell::{LibraryTab, Route};
use pley_ui::Id;

fn open_on(app: &mut TestApp, tab: LibraryTab) {
    app.open(Route::Library { id: ids::MIXED, tab: Some(tab), sort: None });
}

fn press(app: &mut TestApp, keys: &[Key]) {
    for k in keys {
        app.press(*k);
    }
}

/// Entry `index` of the level shown, the `opened`th since the page came up.
fn entry(app: &TestApp, opened: u64, index: u64) -> Id {
    app.id(&[]).with(("folders", opened)).with(index)
}

fn up_chip(app: &TestApp) -> Id {
    app.id(&["folder-up", "up"])
}

#[test]
fn a_mixed_library_has_five_tabs_and_counts_titles() {
    let mut app = TestApp::start_with_mixed();
    app.open(Route::Library { id: ids::MIXED, tab: None, sort: None });
    assert!(app.until(|a| a.shows("Recently Added")), "it opens on Recommended, as the others do");
    let tabs = ["Folders", "Recommended", "Movies and shows", "Collections", "Playlists"];
    let drawn: Vec<&str> = app.list.texts().filter(|t| tabs.contains(t)).collect();
    assert_eq!(drawn, tabs);
    press(&mut app, &[Key::Up, Key::Right, Key::Ok]);
    assert!(app.until(|a| a.shows("241 titles")), "movies and shows are counted as titles");
    // Filtered, they still are.
    press(&mut app, &[Key::Down, Key::Right, Key::Right, Key::Ok]);
    assert!(app.until(|a| a.shows_part(" of 241 titles")));
    // A collection's too.
    press(&mut app, &[Key::Up, Key::Right, Key::Ok]);
    assert!(app.until(|a| a.shows("Slow Journeys") && a.shows("3 titles")));
}

#[test]
fn the_other_libraries_keep_their_tabs() {
    let mut app = TestApp::start_with_mixed();
    app.open(Route::Library { id: ids::MOVIES, tab: Some(LibraryTab::Folders), sort: None });
    assert!(app.until(|a| a.shows("1,500 movies")), "a tab it doesn't have is its Library tab");
    assert!(!app.shows("Folders") && !app.shows("Playlists") && !app.shows("Movies and shows"));
}

#[test]
fn folders_open_in_place_and_back_goes_up_to_the_folder_left() {
    let mut app = TestApp::start_with_mixed();
    open_on(&mut app, LibraryTab::Folders);
    assert!(app.until(|a| a.shows("Festival Shorts") && a.shows("Kite Weather")));
    let first = entry(&app, 0, 0);
    assert!(app.until(|a| a.focused() == Some(first)), "the first folder takes focus");
    assert!(app.shows("S1 · E1 · Workshop Notes"), "an episode in no folder of its own says its show");
    assert!(!app.shows("Up a folder"), "the top has nothing over it");

    // Nature, the fourth folder, then Mountains and Glaciers in it.
    press(&mut app, &[Key::Down, Key::Ok]);
    assert!(app.until(|a| a.shows("Mountains") && a.shows("Salt and Stone")));
    assert!(app.shows("Up a folder") && app.shows("Nature"), "it doesn't say where it is");
    assert_eq!(app.focused(), Some(entry(&app, 1, 0)));
    app.press(Key::Ok);
    assert!(app.until(|a| a.shows("Glaciers") && a.shows("Nature / Mountains")));
    app.press(Key::Ok);
    assert!(app.until(|a| a.shows("The Slowest River") && a.shows("Nature / Mountains / Glaciers")));

    // Back goes up one at a time, onto the folder it came from; the chip over the folder does too.
    app.press(Key::Back);
    assert!(app.until(|a| a.shows("Nature / Mountains")));
    assert_eq!(app.focused(), Some(entry(&app, 2, 0)));
    app.press(Key::Up);
    assert_eq!(app.focused(), Some(up_chip(&app)));
    app.press(Key::Ok);
    assert!(app.until(|a| a.shows("Salt and Stone") && a.focused() == Some(entry(a, 1, 0))));
    app.press(Key::Back);
    assert!(app.until(|a| a.shows("Festival Shorts") && a.focused() == Some(entry(a, 0, 3))), "not on Nature");

    // At the top Back leaves the page, as on every tab.
    app.press(Key::Back);
    assert!(app.until(|a| !matches!(a.route(), Some(Route::Library { .. }))));
}

#[test]
fn titles_in_a_folder_open_their_page_and_the_folder_is_there_after() {
    let mut app = TestApp::start_with_mixed();
    open_on(&mut app, LibraryTab::Folders);
    assert!(app.until(|a| a.shows("Kite Weather")));
    // Under Nature: an episode, the nearest title.
    press(&mut app, &[Key::Down, Key::Down, Key::Left, Key::Ok]);
    assert!(app.until(|a| a.route() == Some(&Route::Item { id: ids::MIXED_EPISODE })), "{:?}", app.route());
    app.press(Key::Back);
    assert!(app.until(|a| a.focused() == Some(entry(a, 0, 4))), "back on the episode");
    press(&mut app, &[Key::Right, Key::Right, Key::Menu]);
    let actions = Route::ItemActions { id: ids::MIXED_MOVIE, continue_watching: false };
    assert_eq!(app.route(), Some(&actions), "a title's usual menu");
    app.press(Key::Back);
    // A folder has none.
    press(&mut app, &[Key::Up, Key::Menu]);
    assert!(matches!(app.route(), Some(Route::Library { .. })), "{:?}", app.route());
}

#[test]
fn a_long_folder_goes_on_to_its_end_under_a_held_down() {
    let mut app = TestApp::start_with_mixed();
    open_on(&mut app, LibraryTab::Folders);
    assert!(app.until(|a| a.shows("Festival Shorts")));
    app.advance(0.2);
    press(&mut app, &[Key::Right, Key::Ok]);
    assert!(app.until(|a| a.shows("Short Film 001")));
    for _ in 0..40 {
        app.press(Key::Down);
        assert!(app.focused().is_some(), "focus was lost");
    }
    let last_row = (ids::MIXED_SHORTS as u64 - 1) / 7 * 7;
    assert!(app.until(|a| a.shows("Short Film 230")), "the page after 200 titles never came");
    press(&mut app, &[Key::Down; 6]);
    assert_eq!(app.focused(), Some(entry(&app, 1, last_row)));
    // A change in the library reads the folder again, as far as it went, focus where it was.
    app.server.emit(ServerEvent::LibraryChanged { library_id: ids::MIXED });
    let mut frames = 0;
    app.until(|_| {
        frames += 1;
        frames > 100
    });
    assert_eq!(app.focused(), Some(entry(&app, 1, last_row)));
    assert!(app.shows("Short Film 230"));
}

#[test]
fn choosing_folders_again_goes_back_to_the_top() {
    let mut app = TestApp::start_with_mixed();
    let library = Route::Library { id: ids::MIXED, tab: None, sort: None };
    app.open(library.clone());
    assert!(app.until(|a| a.shows("Recently Added")));
    press(&mut app, &[Key::Up, Key::Left, Key::Ok]);
    assert!(app.until(|a| a.shows("Festival Shorts")));
    let tab = app.id(&["tabs", "folders"]);
    assert_eq!(app.focused(), Some(tab));
    press(&mut app, &[Key::Down, Key::Down, Key::Ok]);
    assert!(app.until(|a| a.shows("Mountains")));
    press(&mut app, &[Key::Up, Key::Up]);
    assert_eq!(app.focused(), Some(tab));
    app.press(Key::Down);
    assert_eq!(app.focused(), Some(up_chip(&app)), "Down from the tabs goes to the way up");
    press(&mut app, &[Key::Up, Key::Ok]);
    assert!(app.until(|a| a.shows("Festival Shorts") && !a.shows("Up a folder")));
    assert_eq!(app.focused(), Some(tab));

    // Down goes back to the folder it was on. The tab is remembered; the folder isn't.
    app.press(Key::Down);
    assert_eq!(app.focused(), Some(entry(&app, 0, 3)));
    app.press(Key::Ok);
    assert!(app.until(|a| a.shows("Mountains")));
    press(&mut app, &[Key::Back, Key::Back]);
    app.open(library);
    assert!(app.until(|a| a.shows("Festival Shorts") && a.shows("Kite Weather")));
}

#[test]
fn a_folder_that_cant_be_had_offers_to_try_again() {
    let mut app = TestApp::start_with_mixed();
    open_on(&mut app, LibraryTab::Folders);
    assert!(app.until(|a| a.shows("Festival Shorts")));
    app.advance(0.2);
    app.server.set_mode(Mode::Down).unwrap();
    press(&mut app, &[Key::Down, Key::Ok]);
    assert!(app.until(|a| a.shows("Retry")), "no way to try again");
    assert!(app.shows("Up a folder"), "nor back up");
    assert!(app.until(|a| a.focused() == Some(a.id(&["state", "action"])) || a.focused() == Some(up_chip(a))));
    app.server.set_mode(Mode::Normal).unwrap();
    app.advance(0.5);
    if app.focused() == Some(up_chip(&app)) {
        app.press(Key::Down);
    }
    app.press(Key::Ok);
    assert!(app.until(|a| a.shows("Mountains")));
    assert!(app.until(|a| a.focused().is_some()));
}

#[test]
fn the_playlists_tab_shows_the_librarys_own() {
    let mut app = TestApp::start_with_mixed();
    open_on(&mut app, LibraryTab::Playlists);
    assert!(app.until(|a| a.shows("Rainy Sunday")));
    assert!(!app.shows("Favorites") && !app.shows("Unwatched Comedies"), "playlists of other libraries");
    assert!(!app.shows("New playlist"));
    let first = app.id(&["playlists-grid"]).with(0u64);
    assert!(app.until(|a| a.focused() == Some(first)));
    app.press(Key::Ok);
    assert_eq!(app.route(), Some(&Route::Playlist { id: ids::PLAYLIST_MIXED }));
    // The last one gone, the tab says how one comes to be there.
    app.press(Key::Back);
    let gone = app.state.api().unwrap().delete_playlist(ids::PLAYLIST_MIXED);
    assert!(gone.is_ok());
    app.server.emit(ServerEvent::LibraryChanged { library_id: ids::MIXED });
    assert!(app.until(|a| a.shows("No playlists yet")));
    assert!(app.shows("Add a movie or episode from this library to a playlist to see it here."));
    assert!(app.until(|a| a.focused() == Some(a.id(&["tabs", "playlists"]))), "{:?}", app.focused());
}

#[test]
fn audio_guidance_says_folders_and_where_up_goes() {
    let mut app = TestApp::start_with_mixed();
    open_on(&mut app, LibraryTab::Folders);
    assert!(app.until(|a| a.shows("Festival Shorts")));
    app.advance(0.2);
    app.ui.set_speaking(true);
    app.press(Key::Down);
    let words = app.ui.take_speech().unwrap_or_default();
    assert!(words.contains("Nature"), "{words}");
    app.press(Key::Ok);
    assert!(app.until(|a| a.shows("Mountains")));
    app.ui.take_speech();
    app.press(Key::Up);
    let words = app.ui.take_speech().unwrap_or_default();
    assert!(words.contains("Up a folder"), "{words}");
}
