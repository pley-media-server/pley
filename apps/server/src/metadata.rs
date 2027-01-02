//! Metadata agent backed by The Movie Database (TMDB). Enabled when an API key
//! (v3 key or v4 read access token) is configured in the settings. Local
//! artwork always wins over downloaded artwork.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, bail};
use futures::StreamExt;
use parking_lot::Mutex;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use sqlx::SqliteConnection;

use crate::db::Db;
use crate::library::{LibraryKind, LibraryRow};
use crate::overrides::RATING_LOCKED;

/// Items looked up at the same time. Each lookup makes a few requests (and
/// may fetch two pictures); TMDB allows about 40 a second and 429 answers
/// are retried with a pause.
const LOOKUPS: usize = 8;

/// Whether a title looked up at `$last` (seconds), and in the library since
/// `$added`, is looked up again now, as SQL: a day after at first, then
/// after as long again as it had been in the library by then, up to a
/// month. A title a source adds later is found without a Refresh, and one
/// it never will costs a few requests a month. A title no source found has
/// the time of its last lookup, negated, as its `metadata_at`; a show
/// whose new episodes a source didn't describe yet is looked up as theirs.
macro_rules! looked_up_again {
    ($last:literal, $added:literal) => {
        concat!("unixepoch() - ", $last, " >= MIN(MAX(", $last, " - ", $added, ", 86400), 2592000)")
    };
}
pub(crate) use looked_up_again;

/// An episode `e` of the show `items` that no fetch described, in a season
/// that is fetched (one locked isn't), as the start of an SQL subquery.
macro_rules! undescribed_episode {
    () => {
        "SELECT 1 FROM items e JOIN items s ON s.id = e.parent_id
         WHERE e.grandparent_id = items.id AND +e.kind = 'episode' AND e.metadata_at IS NULL
           AND e.metadata_locked = 0 AND s.metadata_locked = 0"
    };
}

/// Of the titles due to be looked up again, how many of a kind a scan
/// does, those waiting longest first: a library with many (after an
/// update, say) goes through them over a few scans, without asking a
/// source for all of them at once.
pub(crate) const LOOKED_UP_AGAIN: i64 = 50;
/// Title logos looked for after a scan, of titles matched before logos were
/// fetched: a large library gets them over a few scans.
const LOGOS_BACKFILLED: i64 = 500;
use crate::people;
use crate::providers::{Endpoints, ProviderError, Providers, RefusedKey, TvSource, fanart, title_score};
use crate::settings::SettingsStore;
use crate::store::{self, Store};
use crate::util::{composed, normalize_key, now, sort_title};

pub(crate) const API: &str = "https://api.themoviedb.org/3";
pub(crate) const IMAGES: &str = "https://image.tmdb.org/t/p";
/// The most of a TMDB answer read: its biggest, a long show's with its
/// credits and pictures, take a few megabytes.
const MAX_ANSWER_BYTES: usize = 32 << 20;

pub struct MetadataAgent {
    db: Db,
    settings: Arc<SettingsStore>,
    http: reqwest::Client,
    /// TMDB's API base URL ([`Endpoints::tmdb`]).
    api: String,
    store: Arc<Store>,
    /// One credits backfill at a time (startup and scans can both start one).
    backfill: tokio::sync::Mutex<()>,
    /// TV shows from TVmaze or TheTVDB, music from MusicBrainz.
    providers: Providers,
    /// TMDB's.
    refused: RefusedKey,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct Candidate {
    id: i64,
    kind: String,
    title: String,
    year: Option<i64>,
    tmdb_id: Option<i64>,
    imdb_id: Option<String>,
    tvdb_id: Option<i64>,
    poster: Option<String>,
    backdrop: Option<String>,
}

#[derive(Deserialize)]
struct SearchResults {
    #[serde(default)]
    results: Vec<SearchResult>,
}

#[derive(Deserialize)]
struct SearchResult {
    id: i64,
    #[serde(alias = "name")]
    title: Option<String>,
    #[serde(alias = "original_name")]
    original_title: Option<String>,
    #[serde(alias = "first_air_date")]
    release_date: Option<String>,
    #[serde(default)]
    popularity: f64,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    poster_path: Option<String>,
}

/// A possible TMDB match, for "Fix match".
#[derive(Debug, Clone, serde::Serialize)]
pub struct MatchCandidate {
    pub tmdb_id: i64,
    pub title: String,
    pub original_title: Option<String>,
    pub year: Option<i64>,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
}

/// Artwork TMDB has for an item.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ArtworkCandidate {
    /// Full-size image (what gets downloaded when chosen).
    pub url: String,
    pub preview_url: String,
    pub width: i64,
    pub height: i64,
    pub language: Option<String>,
    pub votes: f64,
}

#[derive(Deserialize)]
struct Images {
    #[serde(default)]
    posters: Vec<ImageInfo>,
    #[serde(default)]
    backdrops: Vec<ImageInfo>,
    #[serde(default)]
    stills: Vec<ImageInfo>,
    #[serde(default)]
    logos: Vec<ImageInfo>,
}

impl Images {
    /// The title logos, as PNGs.
    fn logo_candidates(&self) -> Vec<crate::logos::Candidate> {
        self.logos
            .iter()
            .map(|i| crate::logos::Candidate {
                url: crate::logos::tmdb_url(IMAGES, &i.file_path),
                language: i.iso_639_1.clone(),
                region: None,
                width: i.width,
                votes: i.vote_average,
                vector: i.file_path.ends_with(".svg"),
            })
            .collect()
    }
}

#[derive(Deserialize)]
struct ImageInfo {
    file_path: String,
    #[serde(default)]
    width: i64,
    #[serde(default)]
    height: i64,
    iso_639_1: Option<String>,
    #[serde(default)]
    vote_average: f64,
}

#[derive(Deserialize)]
struct Named {
    name: String,
}

#[derive(Deserialize)]
struct MovieDetails {
    title: Option<String>,
    original_title: Option<String>,
    original_language: Option<String>,
    #[serde(default)]
    origin_country: Vec<String>,
    overview: Option<String>,
    tagline: Option<String>,
    vote_average: Option<f64>,
    vote_count: Option<i64>,
    release_date: Option<String>,
    runtime: Option<i64>,
    #[serde(default)]
    genres: Vec<Named>,
    #[serde(default)]
    production_companies: Vec<Named>,
    poster_path: Option<String>,
    backdrop_path: Option<String>,
    imdb_id: Option<String>,
    release_dates: Option<ReleaseDates>,
    credits: Option<people::Credits>,
    #[serde(default)]
    belongs_to_collection: Option<crate::collections::TmdbCollection>,
    images: Option<Images>,
}

/// What TMDB gives of a movie or show in one language.
#[derive(Deserialize)]
struct Words {
    #[serde(alias = "name")]
    title: Option<String>,
    overview: Option<String>,
    tagline: Option<String>,
    poster_path: Option<String>,
}

impl Words {
    /// These words, with those of `other` where there are none.
    fn or(self, other: Words) -> Words {
        let pick = |a: Option<String>, b: Option<String>| a.filter(|s| !s.trim().is_empty()).or(b);
        Words {
            title: pick(self.title, other.title),
            overview: pick(self.overview, other.overview),
            tagline: pick(self.tagline, other.tagline),
            poster_path: pick(self.poster_path, other.poster_path),
        }
    }
}

/// The one of `languages` a title made in `original` (TMDB's code, "sv") is
/// described in: of several, such as Brazil's and Portugal's Portuguese, that
/// of a country it comes from, else the first.
fn original_language<'a>(languages: &'a [String], original: &str, countries: &[String]) -> Option<&'a str> {
    let mut same = languages.iter().filter(|l| same_language(l, original)).peekable();
    let first = *same.peek()?;
    let region = |l: &str| l.split(['-', '_']).nth(1).is_some_and(|r| countries.iter().any(|c| c == r));
    Some(same.find(|l| region(l)).unwrap_or(first))
}

/// The languages that fill in what a show described in `language` lacks:
/// the metadata language, another region's of the same one too (Taiwan's
/// Chinese for China's), then English, unless the metadata language is.
fn fallback_languages<'a>(language: &str, metadata_language: &'a str) -> Vec<&'a str> {
    let mut languages = vec![metadata_language];
    if !primary(metadata_language).eq_ignore_ascii_case("en") {
        languages.push("en-US");
    }
    languages.retain(|l| !l.eq_ignore_ascii_case(language));
    languages
}

/// Whether two languages are the same one, whatever their regions: TMDB files
/// Norwegian under "no" as well as "nb" and "nn", and Cantonese under "cn".
pub(crate) fn same_language(a: &str, b: &str) -> bool {
    tags(a)[0].eq_ignore_ascii_case(tags(b)[0])
}

/// The codes TMDB tags pictures in `language` with.
fn tags(language: &str) -> Vec<&str> {
    match primary(language) {
        "no" | "nb" | "nn" => vec!["no", "nb", "nn"],
        "zh" | "cn" => vec!["zh", "cn"],
        other => vec![other],
    }
}

/// A language without its region: "sv" of "sv-SE".
fn primary(language: &str) -> &str {
    language.split(['-', '_']).next().unwrap_or(language)
}

#[derive(Deserialize)]
struct ReleaseDates {
    #[serde(default)]
    results: Vec<CountryReleases>,
}

#[derive(Deserialize)]
struct CountryReleases {
    iso_3166_1: String,
    #[serde(default)]
    release_dates: Vec<Certification>,
}

#[derive(Deserialize)]
struct Certification {
    #[serde(default)]
    certification: String,
}

#[derive(Deserialize)]
struct TvDetails {
    name: Option<String>,
    original_name: Option<String>,
    original_language: Option<String>,
    #[serde(default)]
    origin_country: Vec<String>,
    overview: Option<String>,
    tagline: Option<String>,
    vote_average: Option<f64>,
    vote_count: Option<i64>,
    first_air_date: Option<String>,
    #[serde(default)]
    genres: Vec<Named>,
    #[serde(default)]
    networks: Vec<Named>,
    poster_path: Option<String>,
    backdrop_path: Option<String>,
    external_ids: Option<ExternalIds>,
    content_ratings: Option<ContentRatings>,
    aggregate_credits: Option<people::AggregateCredits>,
    #[serde(default, deserialize_with = "people::whole_credits")]
    created_by: Vec<people::Creator>,
    images: Option<Images>,
}

/// What a title logo is picked from (backfill): a movie's or show's titles,
/// its original language and its pictures.
#[derive(Deserialize)]
struct LogoDetails {
    #[serde(alias = "name")]
    title: Option<String>,
    #[serde(alias = "original_name")]
    original_title: Option<String>,
    original_language: Option<String>,
    #[serde(default)]
    origin_country: Vec<String>,
    images: Option<Images>,
}

/// Just the credits of a show (backfill).
#[derive(Deserialize)]
struct ShowCredits {
    #[serde(default, deserialize_with = "people::whole_credits")]
    created_by: Vec<people::Creator>,
    aggregate_credits: Option<people::AggregateCredits>,
}

#[derive(Deserialize)]
struct ExternalIds {
    imdb_id: Option<String>,
    tvdb_id: Option<i64>,
}

#[derive(Deserialize)]
struct ContentRatings {
    #[serde(default)]
    results: Vec<ContentRating>,
}

#[derive(Deserialize)]
struct ContentRating {
    iso_3166_1: String,
    rating: String,
}

#[derive(Deserialize)]
struct SeasonDetails {
    name: Option<String>,
    overview: Option<String>,
    poster_path: Option<String>,
    air_date: Option<String>,
    #[serde(default)]
    episodes: Vec<EpisodeDetails>,
}

impl SeasonDetails {
    fn episode(&self, number: i64) -> Option<&EpisodeDetails> {
        self.episodes.iter().find(|e| e.episode_number == number)
    }
}

/// An episode of the season the library has, as the season's metadata sees
/// it: its number (`None` when its file name gave none), its title and the
/// length of its file.
struct SeasonItem<'a> {
    number: Option<i64>,
    title: &'a str,
    duration_ms: Option<i64>,
}

/// The season's episode an item stands for: by its number, or for an episode
/// whose file name gave none, by its title (the same words, any case and
/// punctuation) when exactly one episode of the season has it, no other file
/// of the season has its number, and its length is close to the file's. A
/// film kept in a show's folder isn't taken for the episode of the same name
/// (Firefly's pilot and the film are both "Serenity").
fn season_episode<'a>(
    episodes: &'a [EpisodeDetails],
    item: &SeasonItem,
    taken: &HashSet<i64>,
) -> Option<&'a EpisodeDetails> {
    if let Some(n) = item.number {
        return episodes.iter().find(|e| e.episode_number == n);
    }
    let wanted = crate::util::normalize_key(item.title);
    if wanted.is_empty() {
        return None;
    }
    let mut same =
        episodes.iter().filter(|e| e.name.as_deref().is_some_and(|n| crate::util::normalize_key(n) == wanted));
    let ep = match (same.next(), same.next()) {
        (Some(ep), None) => ep,
        _ => return None,
    };
    let length_fits = match (ep.runtime.filter(|r| *r > 0), item.duration_ms.filter(|d| *d > 0)) {
        (Some(minutes), Some(ms)) => {
            let ratio = ms as f64 / (minutes as f64 * 60_000.0);
            (0.7..=1.3).contains(&ratio)
        }
        _ => true,
    };
    (!taken.contains(&ep.episode_number) && length_fits).then_some(ep)
}

/// Whether `name` is one TMDB makes up for an episode it has no name for in
/// that language, or TheTVDB was given for want of one: the episode's number
/// and a word or two, "Episode 3", "Épisode 3", "第 3 集", "3화", or the number
/// as an ordinal, "3. epizód". A title of more, or with punctuation, such as
/// "Pilot (1)", is a real one.
pub(crate) fn is_placeholder_name(name: &str, number: i64) -> bool {
    let number = number.to_string();
    let name = name.trim();
    if name.is_empty() {
        return true;
    }
    if !name.split(|c: char| !c.is_ascii_digit()).any(|digits| digits == number) {
        return false;
    }
    let ordinal = format!("{number}.");
    let rest = if name.contains(&ordinal) { name.replacen(&ordinal, " ", 1) } else { name.replacen(&number, " ", 1) };
    !rest.chars().any(|c| c.is_ascii_digit() || c.is_ascii_punctuation())
        && rest.split_whitespace().count() <= 2
        && rest.chars().filter(|c| !c.is_whitespace()).count() <= 12
}

impl EpisodeDetails {
    /// Its name, unless TMDB made it up.
    fn real_name(&self) -> Option<&str> {
        self.name.as_deref().map(str::trim).filter(|n| !is_placeholder_name(n, self.episode_number))
    }

    fn summary(&self) -> Option<&str> {
        self.overview.as_deref().filter(|s| !s.is_empty())
    }
}

/// An episode's title and summary in the show's language, with those of
/// `others` (the same episode asked for in other languages, the first
/// preferred) where TMDB has no translation: its summary when there is none,
/// its name when the episode's is only a made-up one and theirs isn't too.
/// Whatever TMDB has in the show's language stays.
fn episode_words(ep: &EpisodeDetails, others: &[&EpisodeDetails]) -> (String, Option<String>) {
    let number = ep.episode_number;
    let title = ep
        .real_name()
        .or_else(|| others.iter().find_map(|e| e.real_name()))
        .or_else(|| ep.name.as_deref().map(str::trim).filter(|n| !n.is_empty()))
        .map_or_else(|| format!("Episode {number}"), str::to_owned);
    (title, ep.summary().or_else(|| others.iter().find_map(|e| e.summary())).map(str::to_owned))
}

#[derive(Deserialize)]
struct EpisodeDetails {
    episode_number: i64,
    name: Option<String>,
    overview: Option<String>,
    air_date: Option<String>,
    still_path: Option<String>,
    vote_average: Option<f64>,
    /// Minutes.
    #[serde(default)]
    runtime: Option<i64>,
    #[serde(default, deserialize_with = "people::whole_credits")]
    crew: Vec<people::CrewCredit>,
    #[serde(default, deserialize_with = "people::whole_credits")]
    guest_stars: Vec<people::CastCredit>,
}

#[derive(Deserialize)]
struct FindResults {
    #[serde(default)]
    movie_results: Vec<SearchResult>,
    #[serde(default)]
    tv_results: Vec<SearchResult>,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum TmdbError {
    #[error("TMDB rejected the API key")]
    Unauthorized,
    #[error("not found")]
    NotFound,
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

impl From<ProviderError> for TmdbError {
    fn from(err: ProviderError) -> Self {
        match err {
            ProviderError::Unauthorized(_) => TmdbError::Unauthorized,
            ProviderError::NotFound => TmdbError::NotFound,
            ProviderError::Other(err) => TmdbError::Other(err),
        }
    }
}

/// The columns TMDB gives of a movie or show, with a value or without one.
/// Its content rating is kept apart, and its title and year are left where
/// there is none.
const GIVEN: &[&str] =
    &["original_title", "summary", "tagline", "rating", "rating_votes", "genres", "studio", "release_date"];

/// Keeps what TMDB gives of a movie or show under its edits, in the
/// transaction that wrote it.
async fn keep_given(
    conn: &mut SqliteConnection,
    id: i64,
    titled: bool,
    year: Option<i64>,
    rating: Option<&str>,
    country: Option<&str>,
) -> sqlx::Result<()> {
    crate::overrides::keep_given(conn, id, GIVEN).await?;
    if titled {
        crate::overrides::keep_given(conn, id, &["title", "sort_title"]).await?;
    }
    if year.is_some() {
        crate::overrides::keep_given(conn, id, &["year"]).await?;
    }
    crate::overrides::keep_content_rating(conn, id, rating, country).await
}

impl MetadataAgent {
    pub fn new(db: Db, settings: Arc<SettingsStore>, store: Arc<Store>) -> Arc<Self> {
        Self::with_endpoints(db, settings, store, Some(Endpoints::default()))
    }

    /// `endpoints`: where TVmaze, TheTVDB and MusicBrainz are reached; `None`
    /// never contacts them.
    pub fn with_endpoints(
        db: Db,
        settings: Arc<SettingsStore>,
        store: Arc<Store>,
        endpoints: Option<Endpoints>,
    ) -> Arc<Self> {
        let http = reqwest::Client::builder()
            .user_agent(concat!("pley/", env!("CARGO_PKG_VERSION")))
            .timeout(Duration::from_secs(20))
            .build()
            .expect("http client");
        let api = endpoints.as_ref().map_or_else(|| API.to_owned(), |e| e.tmdb.clone());
        let providers = Providers::new(db.clone(), settings.clone(), store.clone(), endpoints);
        Arc::new(Self {
            db,
            settings,
            http,
            api,
            store,
            backfill: tokio::sync::Mutex::new(()),
            providers,
            refused: RefusedKey::default(),
        })
    }

    /// Whether any metadata source is in use (TMDB, a TV source, MusicBrainz
    /// or the audiobooks' sources).
    pub fn enabled(&self) -> bool {
        self.tmdb_enabled() || self.can_refresh("show") || self.can_refresh("album") || self.can_refresh("audiobook")
    }

    /// TMDB has a key: movies, collections, "Fix match" and artwork choices.
    pub fn tmdb_enabled(&self) -> bool {
        !self.settings.get().tmdb_api_key.is_empty()
    }

    /// The services in use that refused the administrator's key when last
    /// asked.
    pub fn refused_keys(&self) -> Vec<&'static str> {
        let tmdb = self.refused.is(self.settings.get().tmdb_api_key.trim());
        [(tmdb, "TMDB"), (self.providers.tvdb_key_refused(), "TheTVDB")]
            .into_iter()
            .filter_map(|(refused, name)| refused.then_some(name))
            .collect()
    }

    /// Whether scans read NFO files (see [`crate::library::nfo`]).
    pub fn read_nfo(&self) -> bool {
        self.settings.get().read_nfo
    }

    /// Whether items of this kind (`movie`, `show`, `episode`, `album`, …)
    /// get metadata from somewhere.
    pub fn can_refresh(&self, kind: &str) -> bool {
        match kind {
            "movie" => self.tmdb_enabled(),
            "show" | "season" | "episode" => match self.providers.tv_source() {
                Some(TvSource::Tmdb) => self.tmdb_enabled(),
                Some(_) => true,
                None => false,
            },
            "artist" | "album" | "track" => self.providers.music_enabled(),
            "audiobook" | "part" => self.providers.books_enabled(),
            _ => false,
        }
    }

    /// Whether scans of a library of this kind fetch metadata.
    pub fn enabled_for(&self, kind: LibraryKind) -> bool {
        self.can_refresh(match kind {
            LibraryKind::Movies => "movie",
            LibraryKind::Shows => "show",
            LibraryKind::Music => "album",
            LibraryKind::Audiobooks => "audiobook",
        })
    }

    /// Fetch metadata for items that never had any (or all, when `force`):
    /// shows with episodes added since they were fetched among them, and
    /// `again` a few of those found nothing for a while ago
    /// ([`looked_up_again`]).
    pub async fn refresh_library(
        &self,
        lib: &LibraryRow,
        force: bool,
        again: bool,
        progress: &(dyn Fn(u64, u64) + Sync),
    ) -> anyhow::Result<()> {
        let kind = match lib.kind() {
            LibraryKind::Movies => "movie",
            LibraryKind::Shows => "show",
            LibraryKind::Music => return self.providers.refresh_music_library(lib, force, again, progress).await,
            LibraryKind::Audiobooks => return self.providers.refresh_book_library(lib, force, again, progress).await,
        };
        // An episode comes with no details: its show is fetched again. Shows
        // are fetched whole, so an episode isn't looked up without them.
        let mut items: Vec<Candidate> = sqlx::query_as(concat!(
            "SELECT id, kind, title, year, tmdb_id, imdb_id, tvdb_id, poster, backdrop FROM items
             WHERE library_id = ?1 AND kind = ?2 AND metadata_locked = 0
               AND (?3 OR metadata_at IS NULL OR (kind = 'show' AND metadata_at > 0 AND EXISTS (",
            undescribed_episode!(),
            " AND e.added_at >= items.metadata_at)))
             ORDER BY added_at DESC"
        ))
        .bind(lib.id)
        .bind(kind)
        .bind(force)
        .fetch_all(&self.db.read)
        .await?;
        if again && !force {
            // Episodes the source didn't describe are looked up again with
            // their show, as titles it found nothing for are.
            let due: Vec<Candidate> = sqlx::query_as(concat!(
                "SELECT id, kind, title, year, tmdb_id, imdb_id, tvdb_id, poster, backdrop FROM items
                 WHERE library_id = ?1 AND kind = ?2 AND metadata_locked = 0
                   AND ((metadata_at < 0 AND ",
                looked_up_again!("(-metadata_at)", "added_at"),
                ") OR (kind = 'show' AND metadata_at > 0 AND EXISTS (",
                undescribed_episode!(),
                " AND ",
                looked_up_again!("items.metadata_at", "e.added_at"),
                ")))
                 ORDER BY ABS(metadata_at) LIMIT ?3"
            ))
            .bind(lib.id)
            .bind(kind)
            .bind(LOOKED_UP_AGAIN)
            .fetch_all(&self.db.read)
            .await?;
            let fresh: HashSet<i64> = items.iter().map(|item| item.id).collect();
            items.extend(due.into_iter().filter(|item| !fresh.contains(&item.id)));
        }
        let total = items.len() as u64;
        if total == 0 {
            self.backfill_logos(lib.id).await;
            return Ok(());
        }
        tracing::info!("fetching metadata for {total} {kind}s in library {}", lib.name);
        let mut done = 0u64;
        let fanart = &self.providers.fanart_pass();
        let mut stream = futures::stream::iter(items.into_iter().map(|item| async move {
            let id = item.id;
            let result = self.refresh_candidate(item, fanart).await;
            // Written here rather than in the loop below: while the loop
            // waits, the stream is not polled, and another refresh in it may
            // hold the (single) write connection.
            if matches!(result, Err(TmdbError::NotFound)) {
                let _ = sqlx::query("UPDATE items SET metadata_at = ? WHERE id = ?")
                    .bind(-now())
                    .bind(id)
                    .execute(&self.db.write)
                    .await;
            }
            (id, result)
        }))
        .buffer_unordered(LOOKUPS);
        while let Some((id, result)) = stream.next().await {
            done += 1;
            match result {
                Ok(()) => {}
                Err(TmdbError::Unauthorized) => {
                    let source =
                        if kind == "show" { self.providers.tv_source().map_or("TMDB", TvSource::name) } else { "TMDB" };
                    if source == "TheTVDB" && self.settings.get().tvdb_api_key.trim().is_empty() {
                        // Pley's own key: what an administrator can do is use
                        // another source.
                        tracing::error!(
                            "TheTVDB rejected Pley's key; choose TVmaze or add a TMDB key in Settings → Metadata"
                        );
                    } else {
                        tracing::error!("{source} rejected the API key; check Settings → Metadata");
                    }
                    bail!("invalid {source} API key");
                }
                Err(TmdbError::NotFound) => tracing::debug!("no metadata match for item {id}"),
                Err(TmdbError::Other(err)) => tracing::warn!("metadata for item {id} failed: {err:#}"),
            }
            if done.is_multiple_of(5) || done == total {
                progress(done, total);
            }
        }
        self.backfill_credits(Some(lib.id)).await;
        self.backfill_logos(lib.id).await;
        Ok(())
    }

    /// Make the movies of item `item_id`'s library matched to the same title
    /// one movie ([`crate::library::merge`]), as the scanner does after each
    /// scan. Returns the item's id after: another when it went into a copy.
    async fn merge_movies(&self, item_id: i64) -> i64 {
        let library: Option<i64> =
            match sqlx::query_scalar("SELECT library_id FROM items WHERE id = ? AND kind = 'movie'")
                .bind(item_id)
                .fetch_optional(&self.db.read)
                .await
            {
                Ok(library) => library,
                Err(err) => {
                    tracing::warn!("merging copies of movie {item_id} failed: {err}");
                    return item_id;
                }
            };
        let Some(library) = library else { return item_id };
        match crate::library::merge::same_movies(&self.db, library).await {
            Ok(merged) => merged.iter().find(|&&(from, _)| from == item_id).map_or(item_id, |&(_, into)| into),
            Err(err) => {
                tracing::warn!("merging copies of the same movie in library {library} failed: {err}");
                item_id
            }
        }
    }

    /// Cast and crew of movies and shows matched before credits were stored:
    /// one request per movie, and one per show and season.
    pub async fn backfill_credits(&self, library_id: Option<i64>) {
        if !self.tmdb_enabled() {
            return;
        }
        let _running = self.backfill.lock().await;
        // Shows only when TMDB is their source.
        let shows = self.providers.tv_source() == Some(TvSource::Tmdb);
        let items: Vec<(i64, String, i64)> = match sqlx::query_as(
            "SELECT id, kind, tmdb_id FROM items
             WHERE (kind = 'movie' OR (kind = 'show' AND ?2)) AND tmdb_id IS NOT NULL AND credits_at IS NULL
               AND metadata_locked = 0 AND (?1 IS NULL OR library_id = ?1)",
        )
        .bind(library_id)
        .bind(shows)
        .fetch_all(&self.db.read)
        .await
        {
            Ok(items) => items,
            Err(err) => {
                tracing::warn!("credits backfill: {err}");
                return;
            }
        };
        if items.is_empty() {
            return;
        }
        tracing::info!("fetching cast and crew for {} items", items.len());
        let mut stream = futures::stream::iter(items.into_iter().map(|(id, kind, tmdb_id)| async move {
            let result = if kind == "movie" {
                self.movie_credits(id, tmdb_id).await
            } else {
                self.show_credits(id, tmdb_id).await
            };
            // Nothing to fetch: don't ask again. Written here, not in the
            // loop below (see `refresh_library`).
            if matches!(result, Err(TmdbError::NotFound)) {
                let _ = people::replace(&self.db, id, &[]).await;
            }
            (id, result)
        }))
        .buffer_unordered(LOOKUPS);
        while let Some((id, result)) = stream.next().await {
            match result {
                Ok(()) | Err(TmdbError::NotFound) => {}
                Err(TmdbError::Unauthorized) => return,
                Err(TmdbError::Other(err)) => tracing::debug!("cast and crew of item {id} failed: {err:#}"),
            }
        }
    }

    /// Title logos of movies and shows matched before logos were fetched, or
    /// to be looked for again (a source didn't answer, the title changed):
    /// one request each to their source (and fanart.tv's when none fits),
    /// the newest first, [`LOGOS_BACKFILLED`] a scan. Not those whose logo
    /// was chosen by hand or is a local file, which no source changes.
    pub async fn backfill_logos(&self, library_id: i64) {
        if !self.settings.get().title_logos {
            return;
        }
        // Movies and shows from TMDB, shows from TheTVDB; TVmaze has no logos.
        let tmdb = self.tmdb_enabled();
        let shows_from = match self.providers.tv_source() {
            Some(TvSource::Tmdb) if tmdb => "tmdb",
            Some(TvSource::Tvdb) => "tvdb",
            _ => "",
        };
        if !tmdb && shows_from.is_empty() {
            return;
        }
        let _running = self.backfill.lock().await;
        let items: Vec<(i64, String, Option<i64>, String)> = match sqlx::query_as(
            "SELECT id, kind, tmdb_id, title FROM items
             WHERE library_id = ?1 AND logo_at IS NULL AND metadata_at > 0 AND metadata_locked = 0
               AND (logo IS NULL OR logo LIKE 'blob:%')
               AND NOT EXISTS (SELECT 1 FROM item_overrides o WHERE o.item_id = items.id AND o.field = 'logo')
               AND ((kind = 'movie' AND ?2 AND tmdb_id IS NOT NULL)
                 OR (kind = 'show' AND ((?3 = 'tmdb' AND tmdb_id IS NOT NULL) OR (?3 = 'tvdb' AND tvdb_id IS NOT NULL))))
             ORDER BY added_at DESC LIMIT ?4",
        )
        .bind(library_id)
        .bind(tmdb)
        .bind(shows_from)
        .bind(LOGOS_BACKFILLED)
        .fetch_all(&self.db.read)
        .await
        {
            Ok(items) => items,
            Err(err) => {
                tracing::warn!("title logos backfill: {err}");
                return;
            }
        };
        if items.is_empty() {
            return;
        }
        tracing::info!("looking for the title logos of {} items", items.len());
        let fanart = &self.providers.fanart_pass();
        let mut stream = futures::stream::iter(items.into_iter().map(|(id, kind, tmdb_id, title)| async move {
            let offer = match (kind.as_str(), tmdb_id) {
                ("show", _) if shows_from == "tvdb" => self.providers.show_logos(id).await.map_err(TmdbError::from),
                ("movie", Some(tmdb_id)) => self.tmdb_logos(&format!("/movie/{tmdb_id}"), &title).await,
                (_, Some(tmdb_id)) => self.tmdb_logos(&format!("/tv/{tmdb_id}"), &title).await,
                _ => Err(TmdbError::NotFound),
            };
            let result = match offer {
                Ok(mut offer) => {
                    self.fanart_logos(id, &mut offer, fanart).await;
                    crate::logos::settle(&self.db, &self.store, id, &offer).await.map_err(TmdbError::Other)
                }
                Err(err) => Err(err),
            };
            // Gone from its source: nothing to look for until it is
            // matched again. Written here, while the stream is polled
            // (see `refresh_library`).
            if matches!(result, Err(TmdbError::NotFound)) {
                let _ = sqlx::query("UPDATE items SET logo_at = ? WHERE id = ?")
                    .bind(now())
                    .bind(id)
                    .execute(&self.db.write)
                    .await;
            }
            (id, result)
        }))
        .buffer_unordered(LOOKUPS);
        while let Some((id, result)) = stream.next().await {
            match result {
                Ok(()) | Err(TmdbError::NotFound) => {}
                Err(TmdbError::Unauthorized) => return,
                Err(TmdbError::Other(err)) => tracing::debug!("title logo of item {id} failed: {err:#}"),
            }
        }
    }

    /// fanart.tv's title logos added to `offer` for movie or show `item_id`
    /// when none of its own fits the title the item shows: one request,
    /// asked in `pass` (with fanart.tv's key, when one is set).
    async fn fanart_logos(&self, item_id: i64, offer: &mut crate::logos::Offer, pass: &Mutex<fanart::Pass>) {
        let item = match crate::logos::automatic(&self.db, item_id).await {
            Ok(Some(item)) => item,
            Ok(None) => return,
            Err(err) => {
                tracing::debug!("title logo of item {item_id}: {err}");
                return;
            }
        };
        // No logo stands for a title other than the source's (edited by hand
        // or by an NFO file), and one that fits is enough.
        if normalize_key(&item.title) != normalize_key(&offer.title) || crate::logos::pick(offer, &item.title).is_some()
        {
            return;
        }
        let title = match item.kind.as_str() {
            "movie" => item.tmdb_id.map(fanart::TitleId::Movie),
            _ => item.tvdb_id.map(fanart::TitleId::Show),
        };
        if let Some(title) = title {
            match self.providers.fanart_logos(pass, title).await {
                fanart::Logos::Found(logos) => offer.logos.extend(logos),
                // A logo there already may be fanart.tv's, and stays. With
                // none, the title is done with until there is a new key.
                fanart::Logos::Rejected => offer.complete &= !item.has_logo,
                // A logo of fanart.tv's that fits may be there still.
                fanart::Logos::Later => offer.complete = false,
            }
        }
    }

    async fn movie_credits(&self, item_id: i64, tmdb_id: i64) -> Result<(), TmdbError> {
        let credits: people::Credits = self.get(&format!("/movie/{tmdb_id}/credits"), &[]).await?;
        people::replace(&self.db, item_id, &people::movie_credits(&credits))
            .await
            .map_err(|e| TmdbError::Other(e.into()))
    }

    async fn show_credits(&self, show_id: i64, tmdb_id: i64) -> Result<(), TmdbError> {
        let show: ShowCredits =
            self.get(&format!("/tv/{tmdb_id}"), &[("append_to_response", "aggregate_credits".into())]).await?;
        let seasons: Vec<(i64, i64)> = sqlx::query_as(
            "SELECT id, idx FROM items WHERE parent_id = ? AND kind = 'season' AND idx IS NOT NULL AND metadata_locked = 0",
        )
        .bind(show_id)
        .fetch_all(&self.db.read)
        .await
        .map_err(|e| TmdbError::Other(e.into()))?;
        for (season_id, number) in seasons {
            let season: SeasonDetails = match self.get(&format!("/tv/{tmdb_id}/season/{number}"), &[]).await {
                Ok(s) => s,
                Err(TmdbError::NotFound) => continue,
                Err(e) => return Err(e),
            };
            self.store_episode_credits(season_id, &season).await?;
        }
        // The show last: its `credits_at` marks the whole show as done.
        let credits = people::show_credits(&show.aggregate_credits.unwrap_or_default(), &show.created_by);
        people::replace(&self.db, show_id, &credits).await.map_err(|e| TmdbError::Other(e.into()))
    }

    async fn store_episode_credits(&self, season_id: i64, season: &SeasonDetails) -> Result<(), TmdbError> {
        let episodes: Vec<(i64, i64)> = sqlx::query_as(
            "SELECT id, idx FROM items WHERE parent_id = ? AND kind = 'episode' AND idx IS NOT NULL AND metadata_locked = 0",
        )
        .bind(season_id)
        .fetch_all(&self.db.read)
        .await
        .map_err(|e| TmdbError::Other(e.into()))?;
        for (episode_id, number) in episodes {
            let Some(ep) = season.episodes.iter().find(|e| e.episode_number == number) else { continue };
            people::replace(&self.db, episode_id, &people::episode_credits(&ep.guest_stars, &ep.crew))
                .await
                .map_err(|e| TmdbError::Other(e.into()))?;
        }
        Ok(())
    }

    /// Forget people no longer credited anywhere (after scans removed items).
    pub async fn prune_people(&self) {
        if let Err(err) = people::prune(&self.db).await {
            tracing::warn!("pruning people failed: {err}");
        }
    }

    /// A person's photo on disk, downloaded the first time.
    pub async fn person_photo(&self, url: &str) -> anyhow::Result<PathBuf> {
        let blob = self.store.remote(url).await?;
        self.store.path(&blob).context("invalid blob")
    }

    /// Refresh one item (movie, show, season or episode → its show). A movie
    /// then matched to the title of another copy is merged with it.
    pub async fn refresh_item(&self, item_id: i64) -> anyhow::Result<()> {
        if self.refresh_unmerged(item_id).await? {
            self.merge_movies(item_id).await;
        }
        Ok(())
    }

    /// As [`Self::refresh_item`], without merging. Whether it refreshed a
    /// movie.
    async fn refresh_unmerged(&self, item_id: i64) -> anyhow::Result<bool> {
        let row: Option<(String, Option<i64>, Option<i64>)> =
            sqlx::query_as("SELECT kind, parent_id, grandparent_id FROM items WHERE id = ?")
                .bind(item_id)
                .fetch_optional(&self.db.read)
                .await?;
        let Some((kind, parent, grandparent)) = row else { bail!("item not found") };
        if !self.can_refresh(&kind) {
            return Ok(false);
        }
        let target = match kind.as_str() {
            "movie" | "show" | "artist" | "album" => item_id,
            "season" => parent.context("season without show")?,
            "episode" => grandparent.context("episode without show")?,
            "track" => parent.context("track without album")?,
            "audiobook" => item_id,
            "part" => parent.context("part without book")?,
            _ => return Ok(false),
        };
        // Not one locked by its NFO file (Jellyfin's lockdata): that is never
        // fetched online.
        let item: Option<Candidate> = sqlx::query_as(
            "SELECT id, kind, title, year, tmdb_id, imdb_id, tvdb_id, poster, backdrop FROM items
             WHERE id = ? AND metadata_locked = 0",
        )
        .bind(target)
        .fetch_optional(&self.db.read)
        .await?;
        let Some(item) = item else { return Ok(false) };
        let movie = item.kind == "movie";
        let fanart = self.providers.fanart_pass();
        self.refresh_candidate(item, &fanart).await.map_err(|e| anyhow::anyhow!(e.to_string()))?;
        Ok(movie)
    }

    /// Fetch `item`'s metadata, fanart.tv asked in `fanart` for a title logo
    /// its source has none for.
    async fn refresh_candidate(&self, item: Candidate, fanart: &Mutex<fanart::Pass>) -> Result<(), TmdbError> {
        let id = item.id;
        let logo = match item.kind.as_str() {
            "movie" => self.refresh_movie(&item).await?,
            "show" => match self.providers.tv_source() {
                Some(source @ (TvSource::Tvmaze | TvSource::Tvdb)) => {
                    Some(self.providers.refresh_show(source, id).await?)
                }
                _ => self.refresh_show(&item).await?,
            },
            "artist" | "album" => {
                self.providers.refresh_music_item(id).await?;
                None
            }
            "audiobook" => {
                self.providers.refresh_book_item(id).await?;
                None
            }
            _ => return Ok(()),
        };
        // NFO files win over whatever was just fetched, and hand edits over
        // them.
        crate::overrides::apply_tree(&self.db, id).await.map_err(|e| TmdbError::Other(e.into()))?;
        // The logo last: it stands for the title the item shows after them.
        if let Some(mut offer) = logo {
            if self.settings.get().title_logos {
                self.fanart_logos(id, &mut offer, fanart).await;
                crate::logos::settle(&self.db, &self.store, id, &offer).await.map_err(TmdbError::Other)?;
            } else {
                crate::logos::put_off(&self.db, &self.store, id, offer).await.map_err(TmdbError::Other)?;
            }
        }
        Ok(())
    }

    /// The languages pictures are asked for in, as TMDB tags them: the
    /// metadata language, those titles are kept in, English and none.
    /// Without them TMDB answers only the request's.
    fn image_languages(&self) -> Vec<String> {
        let settings = self.settings.get();
        let mut languages: Vec<String> = Vec::new();
        for language in std::iter::once(&settings.metadata_language).chain(&settings.original_languages) {
            for tag in tags(language) {
                if !languages.iter().any(|l| l == tag) {
                    languages.push(tag.to_owned());
                }
            }
        }
        for tag in ["en", "null"] {
            if !languages.iter().any(|l| l == tag) {
                languages.push(tag.to_owned());
            }
        }
        languages
    }

    /// What the logo of TMDB title `path` (`/movie/{id}`, `/tv/{id}`), matched
    /// before, is picked from: one request, and another for its title when it
    /// is kept in its original language.
    async fn tmdb_logos(&self, path: &str, fallback_title: &str) -> Result<crate::logos::Offer, TmdbError> {
        let query =
            [("append_to_response", "images".into()), ("include_image_language", self.image_languages().join(","))];
        let mut details: LogoDetails = self.get(path, &query).await?;
        let original = self.original_language(details.original_language.as_deref(), &details.origin_country);
        if let Some(language) = &original {
            let words: Words = self.get_in(path, &[], language).await?;
            details.title = words.title.filter(|t| !t.trim().is_empty()).or(details.title);
        }
        Ok(self.logo_offer(path, details, original, fallback_title).await)
    }

    /// What a title logo is picked from for TMDB title `path`, shown in
    /// `language` (the metadata language for `None`), with the logos already
    /// fetched. Logos in the original language are asked for only when none
    /// of those fit and the original title is the one shown: one more
    /// request, rarely.
    async fn logo_offer(
        &self,
        path: &str,
        details: LogoDetails,
        language: Option<String>,
        fallback_title: &str,
    ) -> crate::logos::Offer {
        let title = details.title.filter(|t| !t.is_empty()).unwrap_or_else(|| fallback_title.to_owned());
        let mut offer = crate::logos::Offer {
            complete: true,
            language: language.unwrap_or_else(|| self.settings.get().metadata_language.clone()),
            original_title: details.original_title.filter(|o| !o.is_empty() && *o != title),
            title,
            original_language: details.original_language.filter(|l| !l.is_empty()),
            logos: details.images.as_ref().map(Images::logo_candidates).unwrap_or_default(),
        };
        let asked = self.image_languages();
        let asked: Vec<&str> = asked.iter().map(String::as_str).collect();
        if self.settings.get().title_logos
            && crate::logos::pick(&offer, &offer.title).is_none()
            && let Some(original) = crate::logos::wants_original(&offer, &asked)
        {
            let query = [("include_image_language", tags(&original).join(","))];
            match self.get::<Images>(&format!("{path}/images"), &query).await {
                Ok(more) => offer.logos.extend(more.logo_candidates()),
                Err(err) => {
                    tracing::debug!("logos of {path} in its original language: {err}");
                    offer.complete = false;
                }
            }
        }
        offer
    }

    /// TMDB results for a title, best first ("Fix match").
    pub async fn search_matches(
        &self,
        tv: bool,
        title: &str,
        year: Option<i64>,
    ) -> anyhow::Result<Vec<MatchCandidate>> {
        let (path, year_param) = if tv { ("/search/tv", "first_air_date_year") } else { ("/search/movie", "year") };
        let title = &composed(title);
        let mut query = vec![("query", title.to_owned()), ("include_adult", "false".to_owned())];
        if let Some(y) = year {
            query.push((year_param, y.to_string()));
        }
        let results: SearchResults = self.get(path, &query).await.map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let best = best_match(&results.results, title, year);
        let mut out: Vec<MatchCandidate> = results
            .results
            .into_iter()
            .take(12)
            .map(|r| MatchCandidate {
                tmdb_id: r.id,
                title: r.title.clone().or(r.original_title.clone()).unwrap_or_default(),
                original_title: r.original_title.filter(|o| Some(o) != r.title.as_ref()),
                year: r.release_date.as_deref().and_then(year_of),
                overview: r.overview.filter(|o| !o.is_empty()),
                poster_url: r.poster_path.map(|p| format!("{IMAGES}/w185{p}")),
            })
            .collect();
        if let Some(best) = best {
            out.sort_by_key(|c| c.tmdb_id != best);
        }
        Ok(out)
    }

    /// Match a movie or show to another TMDB entry and refresh it. The
    /// choice is kept as an override ([`crate::overrides::MATCH`]): the ids
    /// of the item's NFO file don't undo it. A movie matched to the title of
    /// another copy is merged with it: returns the item's id after.
    pub async fn rematch(&self, item_id: i64, tmdb_id: i64) -> anyhow::Result<i64> {
        self.rematch_unmerged(item_id, tmdb_id).await?;
        Ok(self.merge_movies(item_id).await)
    }

    /// As [`Self::rematch`], leaving copies of the same title apart until the
    /// library's next scan merges them: the Plex import's, which keeps the
    /// ids it found until it has brought what was done with them.
    pub async fn rematch_unmerged(&self, item_id: i64, tmdb_id: i64) -> anyhow::Result<()> {
        // A movie other copies were merged into: they go back to being
        // movies of their own, found again by their names.
        let row: Option<(String, i64)> = sqlx::query_as("SELECT kind, library_id FROM items WHERE id = ?")
            .bind(item_id)
            .fetch_optional(&self.db.read)
            .await?;
        let mut split = Vec::new();
        if let Some(("movie", library)) = row.as_ref().map(|(k, l)| (k.as_str(), *l))
            && let Some(lib) = crate::library::get_library(&self.db, library).await?
        {
            split = crate::library::merge::split(&self.db, &lib, item_id).await?;
        }
        let mut tx = self.db.write.begin().await?;
        // The other ids were the old title's.
        let matched = sqlx::query(
            "UPDATE items SET tmdb_id = ?, imdb_id = NULL, tvdb_id = NULL, tvmaze_id = NULL, metadata_at = NULL
             WHERE id = ? AND kind IN ('movie', 'show')",
        )
        .bind(tmdb_id)
        .bind(item_id)
        .execute(&mut *tx)
        .await?
        .rows_affected()
            > 0;
        if matched {
            sqlx::query(
                "INSERT INTO item_overrides (item_id, field, value) VALUES (?, ?, ?)
                 ON CONFLICT(item_id, field) DO UPDATE SET value = excluded.value",
            )
            .bind(item_id)
            .bind(crate::overrides::MATCH)
            .bind(tmdb_id.to_string())
            .execute(&mut *tx)
            .await?;
            crate::overrides::rematched(&mut tx, item_id).await?;
        }
        tx.commit().await?;
        // A show refreshed from TVmaze or TheTVDB is found there by the ids
        // TMDB has for the chosen entry.
        if matches!(self.providers.tv_source(), Some(TvSource::Tvmaze | TvSource::Tvdb)) {
            let kind: Option<String> = sqlx::query_scalar("SELECT kind FROM items WHERE id = ?")
                .bind(item_id)
                .fetch_optional(&self.db.read)
                .await?;
            if kind.as_deref() == Some("show") {
                let ids: ExternalIds = self
                    .get(&format!("/tv/{tmdb_id}/external_ids"), &[])
                    .await
                    .map_err(|e| anyhow::anyhow!(e.to_string()))?;
                self.providers.rematched(item_id, ids.imdb_id, ids.tvdb_id).await?;
            }
        }
        // An NFO file naming the old title no longer describes the item:
        // what it set gives way to the chosen title's metadata.
        crate::overrides::nfo_set_aside(&self.db, item_id).await?;
        for id in split {
            if let Err(err) = self.refresh_unmerged(id).await {
                tracing::warn!("metadata for movie {id}, split from {item_id}, failed: {err:#}");
            }
        }
        self.refresh_unmerged(item_id).await?;
        Ok(())
    }

    /// Audiobooks on Open Library or Audible for Fix Match: `title` (or an
    /// ASIN) by `author`, after the book's own recording (`own_asin`).
    pub async fn search_books(
        &self,
        title: &str,
        author: Option<&str>,
        own_asin: Option<&str>,
    ) -> anyhow::Result<Vec<crate::providers::books::BookCandidate>> {
        self.providers.search_books(title, author, own_asin).await
    }

    /// Match audiobook `item_id` to `chosen` and fetch it again; kept as an
    /// override, as a movie's or show's match is.
    pub async fn rematch_book(&self, item_id: i64, chosen: &crate::providers::books::BookMatch) -> anyhow::Result<()> {
        self.providers.rematch_book(item_id, chosen).await
    }

    /// Fix Match undone for audiobook `item_id`: what its match filled in
    /// goes, for the next refresh to find it again.
    pub async fn forget_book_match(&self, item_id: i64) -> anyhow::Result<()> {
        self.providers.forget_book_match(item_id).await
    }

    /// Covers Audible and Open Library have for audiobook `item_id`.
    pub async fn book_covers(&self, item_id: i64) -> anyhow::Result<Vec<ArtworkCandidate>> {
        self.providers.book_covers(item_id).await
    }

    /// Posters, backdrops, episode stills or title logos TMDB has for an item.
    pub async fn artwork_candidates(&self, item_id: i64, kind: &str) -> anyhow::Result<Vec<ArtworkCandidate>> {
        #[allow(clippy::type_complexity)]
        let row: Option<(String, Option<i64>, Option<i64>, Option<i64>, Option<i64>)> = sqlx::query_as(
            "SELECT i.kind, i.tmdb_id, i.idx, p.tmdb_id, gp.tmdb_id FROM items i
             LEFT JOIN items p ON p.id = i.parent_id LEFT JOIN items gp ON gp.id = i.grandparent_id WHERE i.id = ?",
        )
        .bind(item_id)
        .fetch_optional(&self.db.read)
        .await?;
        let Some((item_kind, tmdb, idx, parent_tmdb, show_tmdb)) = row else { bail!("item not found") };
        let season_number = || {
            sqlx::query_scalar::<_, Option<i64>>(
                "SELECT p.idx FROM items i JOIN items p ON p.id = i.parent_id WHERE i.id = ?",
            )
            .bind(item_id)
            .fetch_one(&self.db.read)
        };
        let path = match item_kind.as_str() {
            "movie" => format!("/movie/{}/images", tmdb.context("not matched to TMDB yet")?),
            "show" => format!("/tv/{}/images", tmdb.context("not matched to TMDB yet")?),
            "season" => format!(
                "/tv/{}/season/{}/images",
                parent_tmdb.context("the show is not matched yet")?,
                idx.unwrap_or(1)
            ),
            "episode" => {
                let season = season_number().await?.unwrap_or(1);
                format!(
                    "/tv/{}/season/{season}/episode/{}/images",
                    show_tmdb.context("the show is not matched yet")?,
                    idx.context("the episode has no number yet")?
                )
            }
            _ => bail!("{item_kind} items have no TMDB artwork"),
        };
        let lang = self.settings.get().metadata_language.clone();
        // Without a language filter TMDB only returns images in the request language.
        let images: Images = self
            .get(&path, &[("include_image_language", self.image_languages().join(","))])
            .await
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let list = match kind {
            "poster" => images.posters,
            "backdrop" => images.backdrops,
            "thumb" => images.stills,
            "logo" if matches!(item_kind.as_str(), "movie" | "show") => images.logos,
            _ => bail!("unknown artwork kind"),
        };
        let preview = match kind {
            "poster" => "w342",
            "logo" => "w300",
            _ => "w780",
        };
        let mut out: Vec<ArtworkCandidate> = list
            .into_iter()
            .map(|i| ArtworkCandidate {
                // TMDB's SVG logos as PNGs: Pley serves no SVG.
                url: crate::logos::tmdb_url(IMAGES, &i.file_path),
                preview_url: crate::logos::tmdb_url(IMAGES, &i.file_path).replacen(
                    "/original/",
                    &format!("/{preview}/"),
                    1,
                ),
                width: i.width,
                height: i.height,
                language: i.iso_639_1,
                votes: i.vote_average,
            })
            .collect();
        // Images in the metadata language first, then the best rated.
        out.sort_by(|a, b| {
            let rank = |c: &ArtworkCandidate| match c.language.as_deref() {
                Some(l) if same_language(l, &lang) => 0,
                None => 1,
                _ => 2,
            };
            rank(a).cmp(&rank(b)).then(b.votes.total_cmp(&a.votes))
        });
        out.truncate(60);
        Ok(out)
    }

    /// The bytes of a chosen picture ([`Self::artwork_candidates`]'s, or a
    /// library tool's), for [`crate::api::editing::store_picture`] to check
    /// and re-encode. Only the image hosts of
    /// [`crate::store::allowed_image_url`] are fetched, so the server can't
    /// be pointed at other addresses.
    pub async fn download_artwork(&self, url: &str) -> anyhow::Result<Vec<u8>> {
        if !crate::store::allowed_image_url(url) {
            bail!(
                "pictures are taken from TMDB, TheTVDB, TVmaze, the Cover Art Archive, Open Library, Audible, fanart.tv, ThePosterDB and GitHub's raw files only"
            );
        }
        self.store.download(url).await
    }

    /// Whether TMDB accepts `key` (one not saved yet, say): one request.
    pub async fn check_tmdb(&self, key: &str) -> Result<(), ProviderError> {
        let language = self.settings.get().metadata_language.clone();
        match self.get_with::<serde::de::IgnoredAny>(key, "/configuration", &[], &language).await {
            Ok(_) => Ok(()),
            Err(TmdbError::Unauthorized) => Err(ProviderError::Unauthorized("TMDB")),
            Err(TmdbError::NotFound) => Err(ProviderError::NotFound),
            Err(TmdbError::Other(err)) => Err(ProviderError::Other(err)),
        }
    }

    /// Whether TheTVDB (with this key and PIN), TVmaze, MusicBrainz or the
    /// audiobooks' sources answer.
    pub async fn check_provider(&self, check: crate::providers::Check<'_>) -> Result<(), ProviderError> {
        self.providers.check(check).await
    }

    pub(crate) async fn get<T: DeserializeOwned>(&self, path: &str, query: &[(&str, String)]) -> Result<T, TmdbError> {
        let language = self.settings.get().metadata_language.clone();
        self.get_in(path, query, &language).await
    }

    /// [`Self::get`] in `language` rather than the metadata language.
    async fn get_in<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, String)],
        language: &str,
    ) -> Result<T, TmdbError> {
        let key = self.settings.get().tmdb_api_key.clone();
        self.get_with(&key, path, query, language).await
    }

    async fn get_with<T: DeserializeOwned>(
        &self,
        key: &str,
        path: &str,
        query: &[(&str, String)],
        language: &str,
    ) -> Result<T, TmdbError> {
        let key = key.trim();
        if key.is_empty() {
            return Err(TmdbError::Unauthorized);
        }
        let mut req = self.http.get(format!("{}{path}", self.api)).query(query).query(&[("language", language)]);
        req = if key.starts_with("eyJ") { req.bearer_auth(key) } else { req.query(&[("api_key", key)]) };
        // Errors leave the URL out: it carries the API key (logged otherwise).
        for attempt in 0..3 {
            let resp = req
                .try_clone()
                .context("request clone")?
                .send()
                .await
                .map_err(|e| TmdbError::Other(e.without_url().into()))?;
            let status = resp.status().as_u16();
            // A key tried in Settings before it is saved says nothing of the
            // one in use.
            if matches!(status, 200 | 401 | 404) && key == self.settings.get().tmdb_api_key.trim() {
                self.refused.answered(key, status != 401);
            }
            match status {
                200 => {
                    let body = crate::util::read_body(resp, MAX_ANSWER_BYTES).await.map_err(TmdbError::Other)?;
                    return serde_json::from_slice(&body).map_err(|e| TmdbError::Other(e.into()));
                }
                401 => return Err(TmdbError::Unauthorized),
                404 => return Err(TmdbError::NotFound),
                429 => tokio::time::sleep(Duration::from_millis(1000 * (attempt + 1))).await,
                status => return Err(TmdbError::Other(anyhow::anyhow!("TMDB returned HTTP {status}"))),
            }
        }
        Err(TmdbError::Other(anyhow::anyhow!("TMDB rate limit")))
    }

    /// The server's country ([`crate::ratings::region_in`]).
    pub(crate) fn region(&self) -> String {
        crate::ratings::region_in(&self.settings.get())
    }

    async fn find_by_imdb(&self, imdb: &str, tv: bool) -> Result<Option<i64>, TmdbError> {
        let found: FindResults = self.get(&format!("/find/{imdb}"), &[("external_source", "imdb_id".into())]).await?;
        Ok(if tv { found.tv_results.first() } else { found.movie_results.first() }.map(|r| r.id))
    }

    /// The TMDB show a show's IMDb or TheTVDB id (from an NFO file, or an
    /// earlier source) names, before a search by title.
    async fn find_show(&self, item: &Candidate) -> Result<Option<i64>, TmdbError> {
        let ids = [
            item.imdb_id.clone().filter(|i| i.starts_with("tt")).map(|i| (i, "imdb_id")),
            item.tvdb_id.map(|i| (i.to_string(), "tvdb_id")),
        ];
        for (id, source) in ids.into_iter().flatten() {
            let found: FindResults = match self.get(&format!("/find/{id}"), &[("external_source", source.into())]).await
            {
                Err(TmdbError::NotFound) => continue,
                other => other?,
            };
            if let Some(show) = found.tv_results.first() {
                return Ok(Some(show.id));
            }
        }
        Ok(None)
    }

    async fn search(&self, tv: bool, title: &str, year: Option<i64>) -> Result<Option<i64>, TmdbError> {
        let (path, year_param) = if tv { ("/search/tv", "first_air_date_year") } else { ("/search/movie", "year") };
        let title = &composed(title);
        let mut query = vec![("query", title.to_owned()), ("include_adult", "false".to_owned())];
        if let Some(y) = year {
            query.push((year_param, y.to_string()));
        }
        let mut results: SearchResults = self.get(path, &query).await?;
        if results.results.is_empty() && year.is_some() {
            results = self.get(path, &query[..2]).await?;
        }
        Ok(best_match(&results.results, title, year))
    }

    async fn refresh_movie(&self, item: &Candidate) -> Result<Option<crate::logos::Offer>, TmdbError> {
        let tmdb_id = match item.tmdb_id {
            Some(id) => id,
            None => {
                let by_imdb = match &item.imdb_id {
                    Some(imdb) => self.find_by_imdb(imdb, false).await?,
                    None => None,
                };
                match by_imdb {
                    Some(id) => id,
                    None => self.search(false, &item.title, item.year).await?.ok_or(TmdbError::NotFound)?,
                }
            }
        };
        let path = format!("/movie/{tmdb_id}");
        let mut details: MovieDetails = self
            .get(
                &path,
                &[
                    ("append_to_response", "release_dates,credits,images".into()),
                    ("include_image_language", self.image_languages().join(",")),
                ],
            )
            .await?;
        let mut words = Words {
            title: details.title,
            overview: details.overview,
            tagline: details.tagline,
            poster_path: details.poster_path,
        };
        let original = self.original_language(details.original_language.as_deref(), &details.origin_country);
        if let Some(language) = &original {
            words = self.get_in::<Words>(&path, &[], language).await?.or(words);
        }
        let region = self.region();
        // The region's certification, else the US's, with its country. TMDB
        // lists many countries' releases with a blank one.
        let (certification, country) = details
            .release_dates
            .as_ref()
            .and_then(|rd| {
                let of = |country: &str| {
                    let c = rd.results.iter().find(|c| c.iso_3166_1 == country)?;
                    let found = c.release_dates.iter().map(|r| r.certification.trim()).find(|c| !c.is_empty())?;
                    Some((found.to_owned(), country.to_owned()))
                };
                of(&region).or_else(|| of("US"))
            })
            .unzip();
        let poster = self.artwork(item.poster.as_deref(), words.poster_path.as_deref(), "w780").await;
        let backdrop = self.artwork(item.backdrop.as_deref(), details.backdrop_path.as_deref(), "w1280").await;
        let title = words.title.clone().unwrap_or_else(|| item.title.clone());
        let logo = LogoDetails {
            title: Some(title.clone()),
            original_title: details.original_title.clone(),
            original_language: details.original_language.take(),
            origin_country: Vec::new(),
            images: details.images.take(),
        };
        let logo = self.logo_offer(&path, logo, original, &title).await;
        let genres: Vec<String> = details.genres.iter().map(|g| g.name.clone()).collect();
        let age = certification
            .as_deref()
            .and_then(|c| crate::ratings::age(country.as_deref(), crate::ratings::Kind::Film, c));
        let year = details.release_date.as_deref().and_then(year_of);
        let mut tx = self.db.write.begin().await.map_err(|e| TmdbError::Other(e.into()))?;
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE items SET title = ?, sort_title = ?, original_title = ?, year = COALESCE(?, year), summary = ?, tagline = ?,
                rating = ?, rating_votes = ?, content_rating = CASE WHEN {RATING_LOCKED} THEN content_rating ELSE ? END,
                content_rating_country = CASE WHEN {RATING_LOCKED} THEN content_rating_country ELSE ? END,
                rating_age = CASE WHEN {RATING_LOCKED} THEN rating_age ELSE ? END,
                genres = ?, studio = ?, release_date = ?, duration_ms = COALESCE(duration_ms, ?),
                tmdb_id = ?, imdb_id = COALESCE(?, imdb_id), poster = COALESCE(?, poster), backdrop = COALESCE(?, backdrop),
                metadata_at = ?, updated_at = ?
             WHERE id = ?"
        )))
        .bind(&title)
        .bind(sort_title(&title))
        .bind(details.original_title.filter(|o| *o != title))
        .bind(year)
        .bind(words.overview.filter(|s| !s.is_empty()))
        .bind(words.tagline.filter(|s| !s.is_empty()))
        .bind(details.vote_average.filter(|v| *v > 0.0))
        .bind(details.vote_average.filter(|v| *v > 0.0).and(details.vote_count))
        .bind(&certification)
        .bind(&country)
        .bind(age)
        .bind(serde_json::to_string(&genres).ok())
        .bind(details.production_companies.first().map(|c| c.name.clone()))
        .bind(details.release_date.filter(|d| !d.is_empty()))
        .bind(details.runtime.filter(|r| *r > 0).map(|r| r * 60_000))
        .bind(tmdb_id)
        .bind(details.imdb_id)
        .bind(poster)
        .bind(backdrop)
        .bind(now())
        .bind(now())
        .bind(item.id)
        .execute(&mut *tx)
        .await
        .map_err(|e| TmdbError::Other(e.into()))?;
        keep_given(&mut tx, item.id, words.title.is_some(), year, certification.as_deref(), country.as_deref())
            .await
            .map_err(|e| TmdbError::Other(e.into()))?;
        tx.commit().await.map_err(|e| TmdbError::Other(e.into()))?;
        if let Some(credits) = &details.credits {
            people::replace(&self.db, item.id, &people::movie_credits(credits))
                .await
                .map_err(|e| TmdbError::Other(e.into()))?;
        }
        let collection = details.belongs_to_collection.as_ref();
        if let Err(err) = crate::collections::link_tmdb(&self.db, &self.store, item.id, collection).await {
            tracing::warn!("collection of item {} not updated: {err:#}", item.id);
        }
        Ok(Some(logo))
    }

    async fn refresh_show(&self, item: &Candidate) -> Result<Option<crate::logos::Offer>, TmdbError> {
        let tmdb_id = match item.tmdb_id {
            Some(id) => id,
            None => match self.find_show(item).await? {
                Some(id) => id,
                None => self.search(true, &item.title, item.year).await?.ok_or(TmdbError::NotFound)?,
            },
        };
        let path = format!("/tv/{tmdb_id}");
        let mut details: TvDetails = self
            .get(
                &path,
                &[
                    ("append_to_response", "external_ids,content_ratings,aggregate_credits,images".into()),
                    ("include_image_language", self.image_languages().join(",")),
                ],
            )
            .await?;
        let mut words = Words {
            title: details.name,
            overview: details.overview,
            tagline: details.tagline,
            poster_path: details.poster_path,
        };
        let original = self.original_language(details.original_language.as_deref(), &details.origin_country);
        if let Some(language) = &original {
            words = self.get_in::<Words>(&path, &[], language).await?.or(words);
        }
        let metadata_language = self.settings.get().metadata_language.clone();
        let language = original.unwrap_or_else(|| metadata_language.clone());
        let region = self.region();
        let (rating, country) = details
            .content_ratings
            .as_ref()
            .and_then(|r| {
                let of = |country: &str| {
                    let c = r.results.iter().find(|c| c.iso_3166_1 == country && !c.rating.trim().is_empty())?;
                    Some((c.rating.clone(), country.to_owned()))
                };
                of(&region).or_else(|| of("US"))
            })
            .unzip();
        let poster = self.artwork(item.poster.as_deref(), words.poster_path.as_deref(), "w780").await;
        let backdrop = self.artwork(item.backdrop.as_deref(), details.backdrop_path.as_deref(), "w1280").await;
        let title = words.title.clone().unwrap_or_else(|| item.title.clone());
        let logo = LogoDetails {
            title: Some(title.clone()),
            original_title: details.original_name.clone(),
            original_language: details.original_language.take(),
            origin_country: Vec::new(),
            images: details.images.take(),
        };
        let logo = self.logo_offer(&path, logo, Some(language.clone()), &title).await;
        let genres: Vec<String> = details.genres.iter().map(|g| g.name.clone()).collect();
        let age = rating.as_deref().and_then(|r| crate::ratings::age(country.as_deref(), crate::ratings::Kind::Tv, r));
        let year = details.first_air_date.as_deref().and_then(year_of);
        let mut tx = self.db.write.begin().await.map_err(|e| TmdbError::Other(e.into()))?;
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE items SET title = ?, sort_title = ?, original_title = ?, year = COALESCE(?, year), summary = ?, tagline = ?,
                rating = ?, rating_votes = ?, content_rating = CASE WHEN {RATING_LOCKED} THEN content_rating ELSE ? END,
                content_rating_country = CASE WHEN {RATING_LOCKED} THEN content_rating_country ELSE ? END,
                rating_age = CASE WHEN {RATING_LOCKED} THEN rating_age ELSE ? END,
                genres = ?, studio = ?, release_date = ?, tmdb_id = ?, imdb_id = COALESCE(?, imdb_id),
                poster = COALESCE(?, poster), backdrop = COALESCE(?, backdrop), updated_at = ?
             WHERE id = ?"
        )))
        .bind(&title)
        .bind(sort_title(&title))
        .bind(details.original_name.filter(|o| *o != title))
        .bind(year)
        .bind(words.overview.filter(|s| !s.is_empty()))
        .bind(words.tagline.filter(|s| !s.is_empty()))
        .bind(details.vote_average.filter(|v| *v > 0.0))
        .bind(details.vote_average.filter(|v| *v > 0.0).and(details.vote_count))
        .bind(&rating)
        .bind(&country)
        .bind(age)
        .bind(serde_json::to_string(&genres).ok())
        .bind(details.networks.first().map(|n| n.name.clone()))
        .bind(details.first_air_date.filter(|d| !d.is_empty()))
        .bind(tmdb_id)
        .bind(details.external_ids.and_then(|e| e.imdb_id).filter(|i| !i.is_empty()))
        .bind(poster)
        .bind(backdrop)
        .bind(now())
        .bind(item.id)
        .execute(&mut *tx)
        .await
        .map_err(|e| TmdbError::Other(e.into()))?;
        keep_given(&mut tx, item.id, words.title.is_some(), year, rating.as_deref(), country.as_deref())
            .await
            .map_err(|e| TmdbError::Other(e.into()))?;
        tx.commit().await.map_err(|e| TmdbError::Other(e.into()))?;
        if let Some(credits) = &details.aggregate_credits {
            people::replace(&self.db, item.id, &people::show_credits(credits, &details.created_by))
                .await
                .map_err(|e| TmdbError::Other(e.into()))?;
        }

        // Seasons and their episodes: those there now, so that an episode
        // that comes while they are fetched is one added since.
        let fetched_at = now();
        let seasons: Vec<(i64, i64, Option<String>)> = sqlx::query_as(
            "SELECT id, idx, poster FROM items WHERE parent_id = ? AND kind = 'season' AND metadata_locked = 0",
        )
        .bind(item.id)
        .fetch_all(&self.db.read)
        .await
        .map_err(|e| TmdbError::Other(e.into()))?;
        for (season_id, number, season_poster) in seasons {
            let path = format!("/tv/{tmdb_id}/season/{number}");
            let season: SeasonDetails = match self.get_in(&path, &[], &language).await {
                Ok(s) => s,
                Err(TmdbError::NotFound) => continue,
                Err(e) => return Err(e),
            };
            let poster = self.artwork(season_poster.as_deref(), season.poster_path.as_deref(), "w780").await;
            let name = season
                .name
                .clone()
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| if number == 0 { "Specials".into() } else { format!("Season {number}") });

            #[allow(clippy::type_complexity)]
            let episodes: Vec<(i64, Option<i64>, String, Option<i64>, Option<String>)> = sqlx::query_as(
                "SELECT id, idx, title, duration_ms, thumb FROM items
                 WHERE parent_id = ? AND kind = 'episode' AND metadata_locked = 0",
            )
            .bind(season_id)
            .fetch_all(&self.db.read)
            .await
            .map_err(|e| TmdbError::Other(e.into()))?;
            // Numbers the season's files have, which no other may take by its title.
            let taken: HashSet<i64> = episodes.iter().filter_map(|e| e.1).collect();
            // The stills first, then the season and its episodes in one
            // transaction: a commit each kept the database's one writer
            // busy, and the rest of a new library's fetch waiting for it.
            let mut found = Vec::new();
            let mut unnamed = Vec::new();
            for (episode_id, number, file_title, duration_ms, thumb) in episodes {
                let item = SeasonItem { number, title: &file_title, duration_ms };
                let Some(ep) = season_episode(&season.episodes, &item, &taken) else {
                    if number.is_none() {
                        unnamed.push((episode_id, file_title, duration_ms, thumb));
                    }
                    continue;
                };
                let still = self.artwork(thumb.as_deref(), ep.still_path.as_deref(), "w780").await;
                found.push((episode_id, ep, still));
            }
            // A file without a number may be named in the metadata language
            // rather than in the show's own.
            let mut translated = None;
            if !unnamed.is_empty() && !language.eq_ignore_ascii_case(&metadata_language) {
                translated = self.season_in(tmdb_id, number, &metadata_language).await?;
            }
            if let Some(translated) = &translated {
                let mut taken: HashSet<i64> =
                    taken.iter().copied().chain(found.iter().map(|(_, ep, _)| ep.episode_number)).collect();
                for (episode_id, file_title, duration_ms, thumb) in unnamed {
                    let item = SeasonItem { number: None, title: &file_title, duration_ms };
                    let named = season_episode(&translated.episodes, &item, &taken);
                    let Some(ep) = named.and_then(|e| season.episode(e.episode_number)) else { continue };
                    taken.insert(ep.episode_number);
                    let still = self.artwork(thumb.as_deref(), ep.still_path.as_deref(), "w780").await;
                    found.push((episode_id, ep, still));
                }
            }
            let others =
                self.season_in_others(tmdb_id, number, &found, &language, &metadata_language, translated).await?;
            let mut tx = self.db.write.begin().await.map_err(|e| TmdbError::Other(e.into()))?;
            sqlx::query(
                "UPDATE items SET title = ?, sort_title = ?, summary = ?, release_date = ?, year = ?, poster = COALESCE(?, poster),
                    metadata_at = ?, updated_at = ? WHERE id = ?",
            )
            .bind(&name)
            .bind(format!("{number:04}"))
            .bind(
                std::iter::once(&season)
                    .chain(&others)
                    .filter_map(|s| s.overview.as_ref())
                    .find(|s| !s.is_empty()),
            )
            .bind(season.air_date.clone().filter(|d| !d.is_empty()))
            .bind(season.air_date.as_deref().and_then(year_of))
            .bind(poster)
            .bind(now())
            .bind(now())
            .bind(season_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| TmdbError::Other(e.into()))?;
            let given = ["title", "sort_title", "summary", "release_date", "year"];
            crate::overrides::keep_given(&mut tx, season_id, &given).await.map_err(|e| TmdbError::Other(e.into()))?;
            for (episode_id, ep, still) in found {
                let ep_number = ep.episode_number;
                let same: Vec<&EpisodeDetails> = others.iter().filter_map(|s| s.episode(ep_number)).collect();
                let (title, summary) = episode_words(ep, &same);
                sqlx::query(
                    "UPDATE items SET idx = ?, title = ?, sort_title = ?, summary = ?, release_date = ?, year = ?, rating = ?,
                        thumb = COALESCE(?, thumb), metadata_at = ?, updated_at = ? WHERE id = ?",
                )
                .bind(ep_number)
                .bind(&title)
                .bind(sort_title(&title))
                .bind(summary)
                .bind(ep.air_date.clone().filter(|d| !d.is_empty()))
                .bind(ep.air_date.as_deref().and_then(year_of))
                .bind(ep.vote_average.filter(|v| *v > 0.0))
                .bind(still)
                .bind(now())
                .bind(now())
                .bind(episode_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| TmdbError::Other(e.into()))?;
                let given = ["title", "sort_title", "summary", "release_date", "year", "rating"];
                crate::overrides::keep_given(&mut tx, episode_id, &given)
                    .await
                    .map_err(|e| TmdbError::Other(e.into()))?;
                people::replace_in(&mut tx, episode_id, &people::episode_credits(&ep.guest_stars, &ep.crew))
                    .await
                    .map_err(|e| TmdbError::Other(e.into()))?;
            }
            tx.commit().await.map_err(|e| TmdbError::Other(e.into()))?;
        }
        // The show is fetched once its seasons are: one TMDB didn't answer
        // for leaves it to be fetched again at the next scan, as a show
        // TMDB didn't answer for is.
        sqlx::query("UPDATE items SET metadata_at = ? WHERE id = ?")
            .bind(fetched_at)
            .bind(item.id)
            .execute(&self.db.write)
            .await
            .map_err(|e| TmdbError::Other(e.into()))?;
        Ok(Some(logo))
    }

    /// The language a movie or show made in `original` is described in
    /// instead of the metadata language, when the settings name it.
    fn original_language(&self, original: Option<&str>, countries: &[String]) -> Option<String> {
        let settings = self.settings.get();
        original_language(&settings.original_languages, original?, countries)
            .filter(|l| *l != settings.metadata_language)
            .map(str::to_owned)
    }

    /// The season in the metadata language, then in English, for its episodes
    /// `language` has no translation of: TMDB answers for those with no
    /// overview and a name of its own making ("Épisode 3"), until someone
    /// translates them, which can take weeks for a new season. Each is asked
    /// only while one of the episodes the library has lacks either;
    /// `translated` is the season in the metadata language when it was asked
    /// for already.
    async fn season_in_others(
        &self,
        tmdb_id: i64,
        number: i64,
        found: &[(i64, &EpisodeDetails, Option<String>)],
        language: &str,
        metadata_language: &str,
        mut translated: Option<SeasonDetails>,
    ) -> Result<Vec<SeasonDetails>, TmdbError> {
        let mut others: Vec<SeasonDetails> = Vec::new();
        for next in fallback_languages(language, metadata_language) {
            let lacks = |ep: &EpisodeDetails, has: fn(&EpisodeDetails) -> bool| {
                !has(ep) && !others.iter().filter_map(|s| s.episode(ep.episode_number)).any(has)
            };
            let untranslated = found
                .iter()
                .any(|(_, ep, _)| lacks(ep, |e| e.real_name().is_some()) || lacks(ep, |e| e.summary().is_some()));
            if !untranslated {
                break;
            }
            others.extend(match translated.take_if(|_| next == metadata_language) {
                Some(season) => Some(season),
                None => self.season_in(tmdb_id, number, next).await?,
            });
        }
        Ok(others)
    }

    /// A season in `language`, if TMDB has the season.
    async fn season_in(&self, tmdb_id: i64, number: i64, language: &str) -> Result<Option<SeasonDetails>, TmdbError> {
        match self.get_in(&format!("/tv/{tmdb_id}/season/{number}"), &[], language).await {
            Ok(season) => Ok(Some(season)),
            Err(TmdbError::NotFound) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// The TMDB picture `remote` as a stored reference, unless the item has
    /// local (sidecar) artwork, which always wins. Pictures already stored
    /// from the same URL are not downloaded again.
    async fn artwork(&self, current: Option<&str>, remote: Option<&str>, size: &str) -> Option<String> {
        let remote = remote?;
        if let Some(cur) = current
            && !store::is_blob(cur)
            && Path::new(cur).exists()
        {
            return None;
        }
        let url = format!("{IMAGES}/{size}{remote}");
        match self.store.remote(&url).await {
            Ok(blob) => Some(blob),
            Err(err) => {
                tracing::debug!("artwork download failed for {url}: {err:#}");
                None
            }
        }
    }
}

fn year_of(date: &str) -> Option<i64> {
    date.get(..4).and_then(|y| y.parse().ok())
}

/// Pick the result whose title and year match best (popularity breaks ties).
fn best_match(results: &[SearchResult], title: &str, year: Option<i64>) -> Option<i64> {
    if normalize_key(title).is_empty() {
        return None;
    }
    results
        .iter()
        .take(10)
        .enumerate()
        .filter_map(|(rank, r)| {
            let titles = [r.title.as_deref(), r.original_title.as_deref()];
            let fit = title_score(title, titles.into_iter().flatten());
            let year_score = match (year, r.release_date.as_deref().and_then(year_of)) {
                (Some(want), Some(got)) if want == got => 2.0,
                (Some(want), Some(got)) if (want - got).abs() == 1 => 1.0,
                (Some(_), Some(_)) => -1.0,
                _ => 0.0,
            };
            // A result needs a title that matches, or to be TMDB's first
            // answer for the right year (its title may be in another language).
            let plausible = fit > 0.0 || (rank == 0 && year_score >= 2.0);
            plausible.then(|| (r.id, fit + year_score + r.popularity.min(100.0) / 1000.0))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn episodes_are_found_by_number_or_else_by_title() {
        let season: SeasonDetails = serde_json::from_value(serde_json::json!({
            "name": "Season 1", "overview": null, "poster_path": null, "air_date": null,
            "episodes": [
                {"episode_number": 1, "name": "Midnight on the Firing Line"},
                {"episode_number": 4, "name": "Infection"},
                {"episode_number": 6, "name": "Mind War"},
                {"episode_number": 7, "name": "The War Prayer"},
                {"episode_number": 8, "name": "The War Prayer"},
            ],
        }))
        .unwrap();
        let none = HashSet::new();
        let found = |number, title| {
            let item = SeasonItem { number, title, duration_ms: None };
            season_episode(&season.episodes, &item, &none).map(|e| e.episode_number)
        };
        assert_eq!(found(Some(4), "Whatever the file said"), Some(4));
        assert_eq!(found(Some(9), "Infection"), None, "a number wins over a title");
        // Without a number: the title, any case and punctuation.
        assert_eq!(found(None, "mind-war"), Some(6));
        assert_eq!(found(None, "INFECTION"), Some(4));
        assert_eq!(found(None, "Infection Part 2"), None);
        // Two episodes of that title: none is taken.
        assert_eq!(found(None, "The War Prayer"), None);
        assert_eq!(found(None, ""), None);
    }

    #[test]
    fn guest_stars_and_creators_without_their_person_are_left_out() {
        let episode: EpisodeDetails = serde_json::from_value(serde_json::json!({
            "episode_number": 1,
            "guest_stars": [{"character": "Nobody", "order": 0}, {"id": 4, "name": "Greg Grunberg", "order": 1}],
        }))
        .unwrap();
        assert_eq!(episode.guest_stars.iter().map(|c| c.id).collect::<Vec<_>>(), [4]);

        let created_by = serde_json::json!({"created_by": [{"credit_id": "a"}, {"id": 2, "name": "J. J. Abrams"}]});
        let show: TvDetails = serde_json::from_value(created_by.clone()).unwrap();
        assert_eq!(show.created_by.iter().map(|c| c.id).collect::<Vec<_>>(), [2]);
        let credits: ShowCredits = serde_json::from_value(created_by).unwrap();
        assert_eq!(credits.created_by.iter().map(|c| c.id).collect::<Vec<_>>(), [2]);
    }

    /// Firefly's folder holds the film Serenity too, and TMDB calls the
    /// pilot "Serenity": the film is no episode.
    #[test]
    fn a_title_never_takes_a_number_a_file_has_nor_a_length_far_off() {
        let season: SeasonDetails = serde_json::from_value(serde_json::json!({
            "name": "Season 1", "overview": null, "poster_path": null, "air_date": null,
            "episodes": [
                {"episode_number": 1, "name": "Serenity", "runtime": 86},
                {"episode_number": 2, "name": "The Train Job", "runtime": 43},
            ],
        }))
        .unwrap();
        let film = |taken: &HashSet<i64>, duration_ms| {
            let item = SeasonItem { number: None, title: "Serenity", duration_ms };
            season_episode(&season.episodes, &item, taken).map(|e| e.episode_number)
        };
        // The pilot's file is there, numbered.
        assert_eq!(film(&HashSet::from([1, 2]), None), None);
        // It isn't, but the film runs two hours.
        assert_eq!(film(&HashSet::from([2]), Some(119 * 60_000)), None);
        // An unnumbered pilot of about its length is the pilot.
        assert_eq!(film(&HashSet::from([2]), Some(85 * 60_000)), Some(1));
        // Without a length, the title decides.
        assert_eq!(film(&HashSet::from([2]), None), Some(1));
    }

    #[test]
    fn names_tmdb_makes_up_for_untranslated_episodes() {
        for name in [
            "Episode 3",
            "Épisode 3",
            "Folge 3",
            "Odcinek 3",
            "Bölüm 3",
            "第 3 集",
            "第3話",
            "3화",
            "3. epizód",
            "3. Bölüm",
            "  ",
            "",
        ] {
            assert!(is_placeholder_name(name, 3), "{name:?}");
        }
        for name in [
            "Pilot (1)",
            "Episode 13",
            "Love on the Brain",
            "3 Days Later Than Planned",
            "Chapter Three",
            "Episode 3.5",
        ] {
            assert!(!is_placeholder_name(name, 3), "{name:?}");
        }
        assert!(!is_placeholder_name("Pilot (1)", 1), "punctuation makes it a title");
    }

    #[test]
    fn a_title_is_in_its_original_language_when_that_is_chosen() {
        let chosen = ["sv-SE", "pt-PT", "pt-BR", "nb-NO", "zh-CN"].map(str::to_owned);
        let of = |original: &str, country: &str| original_language(&chosen, original, &[country.to_owned()]);
        assert_eq!(of("sv", "SE"), Some("sv-SE"));
        assert_eq!(of("sv", "FI"), Some("sv-SE"));
        assert_eq!(of("pt", "BR"), Some("pt-BR"));
        assert_eq!(of("pt", "AO"), Some("pt-PT"));
        assert_eq!(of("no", "NO"), Some("nb-NO"));
        assert_eq!(of("cn", "HK"), Some("zh-CN"));
        assert_eq!(of("en", "SE"), None);
        assert_eq!(original_language(&[], "sv", &[]), None);
    }

    #[test]
    fn what_a_language_lacks_is_in_the_metadata_language_then_english() {
        // The metadata language itself, as without a language chosen.
        assert_eq!(fallback_languages("fr-FR", "fr-FR"), ["en-US"]);
        assert!(fallback_languages("en-US", "en-US").is_empty());
        assert!(fallback_languages("en-GB", "en-GB").is_empty());
        // A show's own.
        assert_eq!(fallback_languages("sv-SE", "fr-FR"), ["fr-FR", "en-US"]);
        assert_eq!(fallback_languages("sv-SE", "en-GB"), ["en-GB"]);
        assert_eq!(fallback_languages("zh-CN", "zh-TW"), ["zh-TW", "en-US"]);
        assert_eq!(fallback_languages("en-GB", "en-US"), ["en-US"]);
        assert_eq!(fallback_languages("en-GB", "fr-FR"), ["fr-FR", "en-US"]);
        assert_eq!(fallback_languages("en-US", "fr-FR"), ["fr-FR"]);
    }

    #[test]
    fn untranslated_episodes_take_their_english_words() {
        let episode = |number: i64, name: &str, overview: &str| -> EpisodeDetails {
            serde_json::from_value(serde_json::json!({"episode_number": number, "name": name, "overview": overview}))
                .unwrap()
        };
        let words = |ep: &EpisodeDetails, en: Option<&EpisodeDetails>| {
            let (title, summary) = episode_words(ep, en.as_slice());
            (title, summary.unwrap_or_default())
        };
        let english = episode(1, "Collide", "A collision at Sea-Tac.");
        // Translated: the French words stay.
        assert_eq!(
            words(&episode(1, "Collision", "Une collision."), Some(&english)),
            ("Collision".into(), "Une collision.".into())
        );
        // Not translated: TMDB's made-up name and no summary.
        assert_eq!(
            words(&episode(1, "Épisode 1", ""), Some(&english)),
            ("Collide".into(), "A collision at Sea-Tac.".into())
        );
        // A French name without a summary keeps its name.
        assert_eq!(
            words(&episode(1, "Collision", ""), Some(&english)),
            ("Collision".into(), "A collision at Sea-Tac.".into())
        );
        // English has no name either: the French one stays.
        assert_eq!(
            words(&episode(7, "Épisode 7", ""), Some(&episode(7, "Episode 7", ""))),
            ("Épisode 7".into(), "".into())
        );
        // Nothing at all: a number.
        assert_eq!(words(&episode(2, "", ""), None), ("Episode 2".into(), "".into()));
    }

    fn result(id: i64, title: &str, date: &str, popularity: f64) -> SearchResult {
        SearchResult {
            id,
            title: Some(title.into()),
            original_title: None,
            release_date: Some(date.into()),
            popularity,
            overview: None,
            poster_path: None,
        }
    }

    #[test]
    fn picks_title_and_year_match() {
        let results = vec![
            result(1, "The Thing", "2011-10-12", 50.0),
            result(2, "The Thing", "1982-06-25", 40.0),
            result(3, "The Thing from Another World", "1951-04-06", 10.0),
        ];
        assert_eq!(best_match(&results, "The Thing", Some(1982)), Some(2));
        assert_eq!(best_match(&results, "The Thing", None), Some(1));
        assert_eq!(best_match(&[], "x", None), None);
    }

    #[test]
    fn a_title_without_its_accents_matches() {
        let mut beartown = result(1, "Beartown", "2020-10-18", 5.0);
        beartown.original_title = Some("Björnstad".into());
        assert_eq!(best_match(&[beartown], "Bjornstad", None), Some(1));
        // The title as it is written wins over a more popular one that
        // differs in its accents.
        let results = vec![result(2, "Rån", "2015-01-01", 90.0), result(3, "Ran", "1985-06-01", 10.0)];
        assert_eq!(best_match(&results, "Ran", None), Some(3));
        assert_eq!(best_match(&results, "Rån", None), Some(2));
    }

    #[test]
    fn refuses_results_that_do_not_match() {
        let results = vec![result(7, "Something Else Entirely", "2019-03-01", 90.0)];
        // No title in common and no year to go by: no match (not the most popular).
        assert_eq!(best_match(&results, "Family Trip", None), None);
        assert_eq!(best_match(&results, "Family Trip", Some(2015)), None);
        // TMDB's first answer for the exact year is trusted (localized titles).
        assert_eq!(best_match(&results, "Family Trip", Some(2019)), Some(7));
        // A title made only of symbols matches nothing.
        assert_eq!(best_match(&[result(8, "Anything", "2001-01-01", 1.0)], "!!!", None), None);
    }
}
