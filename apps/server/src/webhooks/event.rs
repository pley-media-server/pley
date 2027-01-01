//! What webhooks tell, as Pley's own format sends it: an event's type, when,
//! which server, and what happened (`data`). Who played or asked is named
//! by their id and name, devices by their name, titles by what describes
//! them; never a file's path, an address or a key.

use serde::{Deserialize, Serialize};

use crate::db::Db;
use crate::playback::DeviceKind;

/// An event a webhook may be sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EventType {
    #[serde(rename = "playback.started")]
    PlaybackStarted,
    #[serde(rename = "playback.paused")]
    PlaybackPaused,
    #[serde(rename = "playback.resumed")]
    PlaybackResumed,
    #[serde(rename = "playback.stopped")]
    PlaybackStopped,
    /// A title played to its end: a play counted in its viewer's history.
    #[serde(rename = "playback.watched")]
    PlaybackWatched,
    /// A scan added titles to a library.
    #[serde(rename = "library.added")]
    LibraryAdded,
    #[serde(rename = "request.created")]
    RequestCreated,
    #[serde(rename = "request.approved")]
    RequestApproved,
    #[serde(rename = "request.declined")]
    RequestDeclined,
    /// A request's title, or more of its seasons, can be watched.
    #[serde(rename = "request.available")]
    RequestAvailable,
    /// A request couldn't be sent to Radarr or Sonarr.
    #[serde(rename = "request.failed")]
    RequestFailed,
    /// Sent by Test, never by anything happening.
    #[serde(rename = "webhook.test")]
    Test,
}

impl EventType {
    /// The events a webhook may be sent, in the order the settings list them.
    pub const ALL: [EventType; 11] = [
        EventType::PlaybackStarted,
        EventType::PlaybackPaused,
        EventType::PlaybackResumed,
        EventType::PlaybackStopped,
        EventType::PlaybackWatched,
        EventType::LibraryAdded,
        EventType::RequestCreated,
        EventType::RequestApproved,
        EventType::RequestDeclined,
        EventType::RequestAvailable,
        EventType::RequestFailed,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            EventType::PlaybackStarted => "playback.started",
            EventType::PlaybackPaused => "playback.paused",
            EventType::PlaybackResumed => "playback.resumed",
            EventType::PlaybackStopped => "playback.stopped",
            EventType::PlaybackWatched => "playback.watched",
            EventType::LibraryAdded => "library.added",
            EventType::RequestCreated => "request.created",
            EventType::RequestApproved => "request.approved",
            EventType::RequestDeclined => "request.declined",
            EventType::RequestAvailable => "request.available",
            EventType::RequestFailed => "request.failed",
            EventType::Test => "webhook.test",
        }
    }

    pub fn parse(name: &str) -> Option<EventType> {
        serde_json::from_value(serde_json::Value::String(name.to_owned())).ok()
    }

    /// How long after it happened it is still worth sending: a playback
    /// event a few minutes (lights dimmed for a film long over would be
    /// wrong), others a day.
    pub fn max_age_secs(self) -> i64 {
        match self {
            EventType::PlaybackStarted
            | EventType::PlaybackPaused
            | EventType::PlaybackResumed
            | EventType::PlaybackStopped => 5 * 60,
            _ => 24 * 3600,
        }
    }
}

/// Something that happened, as webhooks tell it.
#[derive(Debug, Clone, Serialize)]
pub struct Event {
    #[serde(rename = "type")]
    pub kind: EventType,
    /// When it happened: RFC 3339, in UTC.
    pub timestamp: String,
    pub server: Server,
    pub data: Data,
    /// When it happened (unix seconds).
    #[serde(skip)]
    pub at: i64,
    /// The library it is about, for webhooks limited to some.
    #[serde(skip)]
    pub library_id: Option<i64>,
    /// The account it is about (who played or asked), for webhooks limited
    /// to some.
    #[serde(skip)]
    pub user_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Server {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum Data {
    Playback(Box<Playback>),
    Added(Added),
    Request(Box<Request>),
    Test(Test),
}

/// An account, by its id and the name it shows (its display name, or its
/// username).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Person {
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Library {
    pub id: i64,
    pub name: String,
    /// movies, shows, music or audiobooks.
    pub kind: String,
    /// It holds movies and shows, whichever `kind` says.
    pub mixed: bool,
}

/// A title above another one: an episode's show, a track's album.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Parent {
    pub id: i64,
    pub title: String,
}

/// The ids other services know a title by.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Ids {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tmdb: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub imdb: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tvdb: Option<i64>,
}

impl Ids {
    fn is_empty(&self) -> bool {
        self.tmdb.is_none() && self.imdb.is_none() && self.tvdb.is_none()
    }
}

/// A title of a library.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Item {
    pub id: i64,
    /// movie, show, season, episode, artist, album, track, audiobook or part
    /// (an audiobook's file).
    pub kind: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<i64>,
    pub library: Library,
    /// An episode's or a season's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show: Option<Parent>,
    /// An episode's season number.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub season: Option<i64>,
    /// An episode's number in its season.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub episode: Option<i64>,
    /// A track's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album: Option<Parent>,
    /// A track's or an album's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artist: Option<Parent>,
    /// A track's number on its album.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track: Option<i64>,
    /// An audiobook's file's book.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub book: Option<Parent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<i64>,
    #[serde(skip_serializing_if = "Ids::is_empty")]
    pub ids: Ids,
}

/// A Live TV channel.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Channel {
    pub id: i64,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Device {
    /// What its player calls it, or a name from its User-Agent.
    pub name: Option<String>,
    pub kind: DeviceKind,
    /// pley, plex or jellyfin (the API its player uses), cast or airplay (a
    /// device the server plays on: Google Cast's, AirPlay's).
    pub player: &'static str,
}

/// A playback started, paused, resumed, stopped, or played to its end.
#[derive(Debug, Clone, Serialize)]
pub struct Playback {
    /// The same for each event of one playback, through a quality or audio
    /// switch too ([`playback_id`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub playback_id: Option<String>,
    pub user: Person,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<Device>,
    /// What plays: a title, or a Live TV channel.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<Item>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel: Option<Channel>,
    /// Where it is (a title's; none on Live TV).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position_ms: Option<i64>,
    /// How far through the title that is, 0 to 1, where its length is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<f64>,
}

/// Titles a scan added to a library: movies, episodes, albums and
/// audiobooks (an album or a book once, however many files it has).
#[derive(Debug, Clone, Serialize)]
pub struct Added {
    pub library: Library,
    /// How many, of which `items` lists the first [`ADDED_LISTED`].
    pub count: usize,
    pub items: Vec<Item>,
}

/// The most titles a `library.added` event lists.
pub const ADDED_LISTED: usize = 25;

/// A request, as it is at the event.
#[derive(Debug, Clone, Serialize)]
pub struct Request {
    pub request: RequestInfo,
    /// The library's title, once it is there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RequestInfo {
    pub id: i64,
    /// movie or show.
    pub kind: &'static str,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<i64>,
    /// The seasons asked for (a show's; none: all of them).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seasons: Option<Vec<i64>>,
    /// request.available: the seasons that became ready (a show's), and
    /// whether everything asked for is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seasons_ready: Option<Vec<i64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub complete: Option<bool>,
    pub status: &'static str,
    pub requested_by: Person,
    /// Why it was declined, or couldn't be sent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Its poster, on TMDB's picture server.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub poster_url: Option<String>,
    pub ids: Ids,
}

#[derive(Debug, Clone, Serialize)]
pub struct Test {
    pub webhook: TestWebhook,
}

#[derive(Debug, Clone, Serialize)]
pub struct TestWebhook {
    /// None while it isn't saved yet.
    pub id: Option<i64>,
    pub name: String,
}

/// `secs` as RFC 3339 in UTC, to the second.
pub fn timestamp(secs: i64) -> String {
    crate::util::rfc3339(secs)
}

/// A playback as webhooks name it: a hash of its session's id, the same for
/// each of its events. The id itself never leaves the server: on the
/// compatibility APIs it stands for the token that started the playback.
pub fn playback_id(session_id: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(&Sha256::digest(format!("pley webhook playback {session_id}").as_bytes())[..16])
}

#[derive(Clone, sqlx::FromRow)]
struct ItemRow {
    id: i64,
    kind: String,
    title: String,
    year: Option<i64>,
    idx: Option<i64>,
    duration_ms: Option<i64>,
    tmdb_id: Option<i64>,
    imdb_id: Option<String>,
    tvdb_id: Option<i64>,
    library_id: i64,
    library_name: String,
    library_kind: String,
    library_mixed: bool,
    parent_id: Option<i64>,
    parent_title: Option<String>,
    parent_idx: Option<i64>,
    grandparent_id: Option<i64>,
    grandparent_title: Option<String>,
    grandparent_tmdb: Option<i64>,
    grandparent_imdb: Option<String>,
    grandparent_tvdb: Option<i64>,
}

impl ItemRow {
    fn into_item(self) -> Item {
        let parent = self.parent_id.zip(self.parent_title.clone()).map(|(id, title)| Parent { id, title });
        let grandparent =
            self.grandparent_id.zip(self.grandparent_title.clone()).map(|(id, title)| Parent { id, title });
        let mut item = Item {
            id: self.id,
            kind: self.kind.clone(),
            title: self.title,
            year: self.year,
            library: Library {
                id: self.library_id,
                name: self.library_name,
                kind: self.library_kind,
                mixed: self.library_mixed,
            },
            show: None,
            season: None,
            episode: None,
            album: None,
            artist: None,
            track: None,
            book: None,
            duration_ms: self.duration_ms.filter(|d| *d > 0),
            ids: Ids { tmdb: self.tmdb_id, imdb: self.imdb_id, tvdb: self.tvdb_id },
        };
        match self.kind.as_str() {
            "episode" => {
                (item.show, item.season, item.episode) = (grandparent, self.parent_idx, self.idx);
                // Other services know an episode by its show: its own ids,
                // which an NFO may give it, would link to another show.
                item.ids =
                    Ids { tmdb: self.grandparent_tmdb, imdb: self.grandparent_imdb, tvdb: self.grandparent_tvdb };
            }
            "season" => (item.show, item.season) = (parent, self.idx),
            "track" => (item.album, item.artist, item.track) = (parent, grandparent, self.idx),
            "album" => item.artist = parent,
            "part" => item.book = parent,
            _ => {}
        }
        item
    }
}

/// A library is a mixed one as `LibraryRow::mixed_folders` tells it.
const ITEMS: &str = "SELECT i.id, i.kind, i.title, i.year, i.idx, i.duration_ms, i.tmdb_id, i.imdb_id, i.tvdb_id,
        i.library_id, l.name AS library_name, l.kind AS library_kind, l.paths LIKE '[[%' AS library_mixed,
        p.id AS parent_id, p.title AS parent_title, p.idx AS parent_idx,
        g.id AS grandparent_id, g.title AS grandparent_title, g.tmdb_id AS grandparent_tmdb,
        g.imdb_id AS grandparent_imdb, g.tvdb_id AS grandparent_tvdb
    FROM items i JOIN libraries l ON l.id = i.library_id
    LEFT JOIN items p ON p.id = i.parent_id
    LEFT JOIN items g ON g.id = i.grandparent_id";

/// Title `id`, if it is still there.
pub async fn item(db: &Db, id: i64) -> sqlx::Result<Option<Item>> {
    let row: Option<ItemRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!("{ITEMS} WHERE i.id = ?")))
        .bind(id)
        .fetch_optional(&db.read)
        .await?;
    Ok(row.map(ItemRow::into_item))
}

/// The ids of the newest title and the newest file, which only grow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::FromRow)]
pub struct Newest {
    pub item: i64,
    pub file: i64,
}

/// What library `library_id` gained since `after`, through `through`: its
/// movies, episodes, albums and audiobooks, oldest first, the first
/// [`ADDED_LISTED`] of them described, and how many there are. Tracks are
/// told by their album, and audiobooks' files by their book. A file renamed
/// or matched otherwise can make a new title, but stays the file it was:
/// that title was there already.
pub async fn added_since(db: &Db, library_id: i64, after: Newest, through: Newest) -> sqlx::Result<(usize, Vec<Item>)> {
    const ADDED: &str = "i.library_id = ?1 AND i.id > ?2 AND i.id <= ?3
        AND i.kind IN ('movie', 'episode', 'album', 'audiobook')
        AND (EXISTS (SELECT 1 FROM media_files f WHERE f.item_id = i.id AND f.id > ?4)
             OR EXISTS (SELECT 1 FROM items c JOIN media_files f ON f.item_id = c.id
                        WHERE c.parent_id = i.id AND c.kind IN ('track', 'part') AND f.id > ?4))";
    let count: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT COUNT(*) FROM items i WHERE {ADDED}")))
        .bind(library_id)
        .bind(after.item)
        .bind(through.item)
        .bind(after.file)
        .fetch_one(&db.read)
        .await?;
    let rows: Vec<ItemRow> =
        sqlx::query_as(sqlx::AssertSqlSafe(format!("{ITEMS} WHERE {ADDED} ORDER BY i.id LIMIT ?5")))
            .bind(library_id)
            .bind(after.item)
            .bind(through.item)
            .bind(after.file)
            .bind(ADDED_LISTED as i64)
            .fetch_all(&db.read)
            .await?;
    Ok((count as usize, rows.into_iter().map(ItemRow::into_item).collect()))
}

/// The library `id`.
pub async fn library(db: &Db, id: i64) -> sqlx::Result<Option<Library>> {
    let row = crate::library::get_library(db, id).await?;
    Ok(row.map(|row| Library { id: row.id, mixed: row.is_mixed(), name: row.name, kind: row.kind }))
}

/// Account `id`, as webhooks name it: on one line and 64 characters at most,
/// as its owner chose it and others read it in a message from Pley. One
/// deleted since is named by its id.
pub async fn person(db: &Db, id: i64) -> sqlx::Result<Person> {
    let names: Option<(Option<String>, String)> =
        sqlx::query_as("SELECT display_name, username FROM users WHERE id = ?")
            .bind(id)
            .fetch_optional(&db.read)
            .await?;
    let clean = crate::oauth::clients::clean_name;
    let name = names.and_then(|(shown, username)| shown.as_deref().and_then(clean).or_else(|| clean(&username)));
    Ok(Person { id, name: name.unwrap_or_else(|| format!("#{id}")) })
}

/// Live TV channel `id` by the name and number its viewers see.
pub async fn channel(db: &Db, id: i64) -> sqlx::Result<Option<Channel>> {
    let row: Option<(i64, String, Option<String>)> = sqlx::query_as(
        "SELECT id, COALESCE(NULLIF(TRIM(custom_name), ''), name), COALESCE(NULLIF(TRIM(custom_number), ''), number)
         FROM live_channels WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(&db.read)
    .await?;
    Ok(row.map(|(id, name, number)| Channel { id, name, number }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip_and_ages_follow_what_they_tell() {
        for kind in EventType::ALL.into_iter().chain([EventType::Test]) {
            assert_eq!(EventType::parse(kind.as_str()), Some(kind));
            assert_eq!(serde_json::to_value(kind).unwrap(), serde_json::json!(kind.as_str()));
        }
        assert_eq!(EventType::parse("playback.exploded"), None);
        assert_eq!(EventType::PlaybackStarted.max_age_secs(), 300);
        assert_eq!(EventType::LibraryAdded.max_age_secs(), 86_400);
    }

    #[test]
    fn times_are_rfc_3339() {
        assert_eq!(timestamp(0), "1970-01-01T00:00:00Z");
        assert_eq!(timestamp(1_765_400_645), "2025-12-10T21:04:05Z");
    }

    #[test]
    fn an_episode_names_its_show_and_numbers() {
        let row = ItemRow {
            id: 12,
            kind: "episode".into(),
            title: "Pilot".into(),
            year: Some(2008),
            idx: Some(1),
            duration_ms: Some(3_480_000),
            tmdb_id: None,
            imdb_id: None,
            tvdb_id: None,
            library_id: 2,
            library_name: "TV Shows".into(),
            library_kind: "shows".into(),
            library_mixed: false,
            parent_id: Some(11),
            parent_title: Some("Season 1".into()),
            parent_idx: Some(1),
            grandparent_id: Some(10),
            grandparent_title: Some("The Show".into()),
            grandparent_tmdb: Some(1396),
            grandparent_imdb: None,
            grandparent_tvdb: Some(81189),
        };
        let own = ItemRow { tmdb_id: Some(62085), tvdb_id: Some(349232), ..row.clone() };
        let item = row.into_item();
        assert_eq!(item.show, Some(Parent { id: 10, title: "The Show".into() }));
        assert_eq!((item.season, item.episode), (Some(1), Some(1)));
        assert_eq!(item.ids, Ids { tmdb: Some(1396), imdb: None, tvdb: Some(81189) }, "the show's ids");
        // Its own, from an NFO, would link to another show.
        assert_eq!(own.into_item().ids, item.ids);
        let json = serde_json::to_value(&item).unwrap();
        assert_eq!(json["library"], serde_json::json!({"id": 2, "name": "TV Shows", "kind": "shows", "mixed": false}));
        assert!(json.get("album").is_none() && json.get("track").is_none(), "{json}");
    }
}
