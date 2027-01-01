//! An example of each event, made up, for the settings to show what a
//! webhook sends before anything happens.

use crate::i18n;
use crate::playback::DeviceKind;

use super::event::{
    Added, Data, Device, EventType, Ids, Item, Library, Parent, Person, Playback, Request, RequestInfo,
};

/// Where an example goes, for the formats that send a part of their address:
/// ntfy's topic.
pub const ADDRESS: &str = "https://ntfy.sh/my-topic";

/// The length of the episode that plays.
const DURATION_MS: i64 = 58 * 60 * 1000;

/// What an event of `kind` tells, Pley's own words in `language`.
pub fn data(kind: EventType, language: &str) -> Data {
    match kind {
        EventType::PlaybackStarted => playback(0.0),
        EventType::PlaybackPaused | EventType::PlaybackResumed => playback(0.25),
        EventType::PlaybackStopped => playback(0.5),
        EventType::PlaybackWatched => playback(1.0),
        EventType::LibraryAdded => {
            let items = vec![movie(901, "The Quiet Harbor", 2022), movie(902, "Lantern Bay", 2020)];
            Data::Added(Added { library: library(1, "Movies", "movies"), count: items.len(), items })
        }
        EventType::RequestCreated => request("pending", None),
        EventType::RequestApproved => request("approved", None),
        EventType::RequestDeclined => request("declined", Some("Already on another service")),
        EventType::RequestAvailable => request("available", None),
        EventType::RequestFailed => {
            request("failed", Some(&i18n::t_with(language, "requests.notAnswering", &[("service", "Radarr")])))
        }
        EventType::Test => super::test_data(None, "Pley".into()),
    }
}

fn person() -> Person {
    Person { id: 2, name: "Ana".into() }
}

fn library(id: i64, name: &str, kind: &str) -> Library {
    Library { id, name: name.into(), kind: kind.into(), mixed: false }
}

fn movie(id: i64, title: &str, year: i64) -> Item {
    Item {
        id,
        kind: "movie".into(),
        title: title.into(),
        year: Some(year),
        library: library(1, "Movies", "movies"),
        show: None,
        season: None,
        episode: None,
        album: None,
        artist: None,
        track: None,
        book: None,
        duration_ms: Some(104 * 60 * 1000),
        ids: Ids { tmdb: Some(12345), imdb: Some("tt1234567".into()), tvdb: None },
    }
}

/// An episode, `progress` of the way through.
fn playback(progress: f64) -> Data {
    let episode = Item {
        kind: "episode".into(),
        library: library(2, "TV Shows", "shows"),
        show: Some(Parent { id: 790, title: "Harbor Lights".into() }),
        season: Some(1),
        episode: Some(1),
        duration_ms: Some(DURATION_MS),
        ids: Ids { tmdb: Some(12345), imdb: None, tvdb: Some(67890) },
        ..movie(812, "Pilot", 2021)
    };
    Data::Playback(Box::new(Playback {
        playback_id: Some(super::event::playback_id("example")),
        user: person(),
        device: Some(Device { name: Some("Living room TV".into()), kind: DeviceKind::Tv, player: "pley" }),
        item: Some(episode),
        channel: None,
        position_ms: Some((DURATION_MS as f64 * progress) as i64),
        progress: Some(progress),
    }))
}

/// A movie asked for, now `status`.
fn request(status: &'static str, reason: Option<&str>) -> Data {
    let ready = status == "available";
    Data::Request(Box::new(Request {
        request: RequestInfo {
            id: 7,
            kind: "movie",
            title: "The Quiet Harbor".into(),
            year: Some(2022),
            seasons: None,
            seasons_ready: None,
            complete: ready.then_some(true),
            status,
            requested_by: person(),
            reason: reason.map(str::to_owned),
            poster_url: Some(format!("{}/w342/example.jpg", crate::metadata::IMAGES)),
            ids: Ids { tmdb: Some(12345), imdb: None, tvdb: None },
        },
        item_id: ready.then_some(901),
    }))
}
