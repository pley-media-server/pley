//! Intro and credits timestamps from TheIntroDB (<https://theintrodb.org>),
//! which a community keeps for films and episodes. Pley asks it for the
//! markers its own detection left an episode without, which is what a season
//! holding one episode needs, and a show whose intro changes every week.
//!
//! The API is v4, the one the other integrations speak. Reading needs no key:
//! an episode is addressed by its show's TVDB, TMDB or IMDb id with the
//! episode's numbers, and the answer carries segments in milliseconds.
//! Written from the answers themselves, read leniently: a segment that is
//! malformed costs that segment, not the episode.

use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::Deserialize;

use crate::providers::Throttle;
use crate::settings::SettingsStore;

/// The API, v4.
pub const API: &str = "https://api.theintrodb.org/v4";
/// What requests name themselves as, the way the other integrations do.
const USER_AGENT: &str = concat!("Pley/", env!("CARGO_PKG_VERSION"), " (+https://github.com/pley-media-server/pley)");
/// The most of an answer read: a long show's segments, a few kilobytes.
const MAX_ANSWER_BYTES: usize = 256 << 10;
/// How long one request may take: the background worker asks, and must keep
/// moving.
const TIMEOUT: Duration = Duration::from_secs(15);
/// What requests may do without a key: 30 in any 10 s (`X-RateLimit-Limit`),
/// 5,000 lookups a day (`X-UsageLimit-Limit`). Asking under the burst limit
/// leaves the day's budget to the episodes that need it.
const BURST: (usize, Duration) = (30, Duration::from_secs(10));
/// What a key allows: 120 in any 10 s, 100,000 a day.
const KEYED_BURST: (usize, Duration) = (120, Duration::from_secs(10));
/// How long a rate limit's answer holds requests back when it names no time
/// of its own.
const PAUSE: Duration = Duration::from_secs(60);

/// What an episode is to TheIntroDB: its show, and its place in it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Address {
    pub tvdb_id: Option<i64>,
    pub tmdb_id: Option<i64>,
    pub imdb_id: Option<String>,
    /// Its season and episode numbers; both `None` for a film.
    pub season: Option<i64>,
    pub episode: Option<i64>,
}

impl Address {
    /// Whether there is an id to ask with.
    pub fn is_empty(&self) -> bool {
        self.queries().is_empty()
    }

    /// The requests worth making, best first.
    ///
    /// TVDB first: it is the media's identity in v4, and a TMDB id is always
    /// read in TMDB's numbering, which answers another episode's segments for
    /// a show that doesn't follow it. A `404` is no proof the media is absent,
    /// only that it isn't stored under that id, so the others are tried after
    /// it.
    fn queries(&self) -> Vec<String> {
        let numbers = match (self.season, self.episode) {
            (Some(season), Some(episode)) if season >= 0 && episode > 0 => {
                format!("&season={season}&episode={episode}")
            }
            (None, None) => String::new(),
            _ => return Vec::new(),
        };
        let mut queries = Vec::new();
        if let Some(id) = self.tvdb_id.filter(|id| *id > 0) {
            queries.push(format!("/media?tvdb_id={id}{numbers}"));
        }
        if let Some(id) = self.tmdb_id.filter(|id| *id > 0) {
            queries.push(format!("/media?tmdb_id={id}{numbers}"));
        }
        let imdb = self.imdb_id.as_deref().map(str::trim).unwrap_or_default();
        if imdb.len() > 2 && imdb.starts_with("tt") && imdb[2..].bytes().all(|b| b.is_ascii_digit()) {
            queries.push(format!("/media?imdb_id={imdb}{numbers}"));
        }
        queries
    }
}

/// A stretch of a file TheIntroDB says to skip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Segment {
    pub start_ms: i64,
    /// `None`: it runs to the end of the file, as credits usually do.
    pub end_ms: Option<i64>,
}

/// An episode's intro and credits, as far as TheIntroDB has them.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Answer {
    pub intro: Option<Segment>,
    pub credits: Option<Segment>,
}

impl Answer {
    pub fn is_empty(&self) -> bool {
        self.intro.is_none() && self.credits.is_none()
    }

    fn from_reply(reply: Reply) -> Self {
        Self { intro: best(&reply.intro, true), credits: best(&reply.credits, false) }
    }
}

/// What one request found, for the database to keep so it isn't asked again
/// soon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lookup {
    /// It has segments for the episode.
    Found(Answer),
    /// It knows the episode and has none.
    None,
    /// It doesn't know the episode (`404`): another address may.
    Unknown,
    /// It couldn't be asked now: offline, rate limited, an error. Nothing is
    /// kept, so the next analysis asks again.
    Unavailable,
}

pub struct IntroDb {
    http: reqwest::Client,
    /// Where the API is. `None` asks nothing: tests, and a server that turned
    /// the setting off.
    base: Option<String>,
    /// Its key, read with every request: an administrator may add one while
    /// requests are being made.
    key: Box<dyn Fn() -> String + Send + Sync>,
    /// Requests without a key, and with one.
    anonymous: Throttle,
    signed_in: Throttle,
    /// Nothing is asked before then, for whom: a key added meanwhile starts
    /// over rather than waiting out a limit it is no longer under.
    paused: Mutex<Option<(Instant, bool)>>,
}

impl IntroDb {
    pub fn new(base: Option<String>, settings: Arc<SettingsStore>) -> Arc<Self> {
        Self::with_key(base, move || settings.get().introdb_api_key.trim().to_owned())
    }

    fn with_key(base: Option<String>, key: impl Fn() -> String + Send + Sync + 'static) -> Arc<Self> {
        let http = reqwest::Client::builder().timeout(TIMEOUT).user_agent(USER_AGENT).build().expect("http client");
        Arc::new(Self {
            http,
            base,
            key: Box::new(key),
            anonymous: Throttle::new(BURST.0, BURST.1),
            signed_in: Throttle::new(KEYED_BURST.0, KEYED_BURST.1),
            paused: Mutex::new(None),
        })
    }

    /// Whether anything is asked at all.
    pub fn asks(&self) -> bool {
        self.base.is_some()
    }

    /// Ask for one media's segments, by each of its ids until one is answered
    /// with more than "not known".
    pub async fn ask(&self, address: &Address) -> Lookup {
        let Some(base) = self.base.as_deref() else { return Lookup::Unavailable };
        let queries = address.queries();
        let Some(last) = queries.len().checked_sub(1) else { return Lookup::Unavailable };
        for (n, query) in queries.iter().enumerate() {
            match self.fetch(base, query).await {
                Lookup::Unknown if n < last => continue,
                lookup => return lookup,
            }
        }
        Lookup::Unknown
    }

    /// One request, for one addressing.
    async fn fetch(&self, base: &str, query: &str) -> Lookup {
        let key = (self.key)();
        let signed_in = !key.is_empty();
        // A rate limit holds every request back: another id would not be
        // answered either. One asked of the anonymous limits doesn't hold
        // back a key that was added since.
        if self.paused.lock().is_some_and(|(until, paused_keyed)| paused_keyed == signed_in && Instant::now() < until) {
            return Lookup::Unavailable;
        }
        match signed_in {
            true => self.signed_in.wait().await,
            false => self.anonymous.wait().await,
        }
        let mut request = self.http.get(format!("{base}{query}")).header(reqwest::header::ACCEPT, "application/json");
        if signed_in {
            request = request.bearer_auth(&key);
        }
        let response = match request.send().await {
            Ok(response) => response,
            Err(e) => {
                tracing::debug!("TheIntroDB: {e}");
                return Lookup::Unavailable;
            }
        };
        match response.status().as_u16() {
            200..=299 => match crate::util::read_body(response, MAX_ANSWER_BYTES).await {
                Ok(body) => match serde_json::from_slice::<Reply>(&body) {
                    Ok(reply) => {
                        let answer = Answer::from_reply(reply);
                        if answer.is_empty() { Lookup::None } else { Lookup::Found(answer) }
                    }
                    Err(e) => {
                        tracing::debug!("TheIntroDB: unexpected answer: {e}");
                        Lookup::Unavailable
                    }
                },
                Err(e) => {
                    tracing::debug!("TheIntroDB: {e:#}");
                    Lookup::Unavailable
                }
            },
            404 => Lookup::Unknown,
            429 => {
                self.pause(response.headers(), signed_in);
                Lookup::Unavailable
            }
            status => {
                tracing::debug!("TheIntroDB answered HTTP {status}");
                Lookup::Unavailable
            }
        }
    }

    /// Hold requests back for as long as the answer says: a burst's seconds
    /// (`X-RateLimit-Reset`), or an exhausted day's, whose reset is until
    /// midnight (`X-UsageLimit-Reset`, up to a day).
    fn pause(&self, headers: &reqwest::header::HeaderMap, signed_in: bool) {
        let seconds = |name: &str| {
            headers
                .get(name)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.trim().parse::<u64>().ok())
                .filter(|seconds| *seconds > 0)
        };
        let wait = seconds("x-usagelimit-reset")
            .or_else(|| seconds("retry-after"))
            .or_else(|| seconds("x-ratelimit-reset"))
            .map(Duration::from_secs)
            .unwrap_or(PAUSE)
            .min(Duration::from_secs(24 * 60 * 60));
        tracing::info!("TheIntroDB asks for {wait:?} before the next request");
        *self.paused.lock() = Some((Instant::now() + wait, signed_in));
    }
}

/// The segment to use of `segments`: the one TheIntroDB is most sure of.
///
/// A segment without a start, or ending before it starts, is none; an intro
/// whose end it doesn't have is no intro either, while credits without one run
/// to the end of the file.
fn best(segments: &[Raw], needs_end: bool) -> Option<Segment> {
    segments
        .iter()
        .filter_map(|raw| {
            let start_ms = raw.start_ms.filter(|start| *start >= 0)?;
            if raw.end_ms.is_some_and(|end| end <= start_ms) || (needs_end && raw.end_ms.is_none()) {
                return None;
            }
            Some((raw.sureness(), Segment { start_ms, end_ms: raw.end_ms }))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, segment)| segment)
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Reply {
    /// `null` for none of a kind: the API sends that, not only `[]`.
    #[serde(deserialize_with = "crate::providers::nullable")]
    intro: Vec<Raw>,
    #[serde(deserialize_with = "crate::providers::nullable")]
    credits: Vec<Raw>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Raw {
    start_ms: Option<i64>,
    end_ms: Option<i64>,
    confidence: Option<f64>,
    submission_count: Option<u64>,
}

impl Raw {
    /// How much to trust a segment: its confidence, then how many people
    /// submitted it (what the other integrations do), at 0.5 and one when the
    /// answer doesn't say.
    fn sureness(&self) -> f64 {
        self.confidence.unwrap_or(0.5) + self.submission_count.unwrap_or(1) as f64 * 0.001
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn episode(tvdb: Option<i64>, tmdb: Option<i64>, imdb: Option<&str>) -> Address {
        Address { tvdb_id: tvdb, tmdb_id: tmdb, imdb_id: imdb.map(str::to_owned), season: Some(1), episode: Some(2) }
    }

    #[test]
    fn an_episode_is_addressed_by_the_show_and_its_numbers() {
        assert_eq!(
            episode(Some(121361), Some(1399), Some("tt0944947")).queries(),
            [
                "/media?tvdb_id=121361&season=1&episode=2",
                "/media?tmdb_id=1399&season=1&episode=2",
                "/media?imdb_id=tt0944947&season=1&episode=2",
            ],
            "every id is worth trying: a 404 can mean it is stored under another"
        );
        assert_eq!(
            episode(None, Some(1399), Some("tt0944947")).queries(),
            ["/media?tmdb_id=1399&season=1&episode=2", "/media?imdb_id=tt0944947&season=1&episode=2"]
        );
        assert_eq!(episode(None, None, Some("tt0944947")).queries(), ["/media?imdb_id=tt0944947&season=1&episode=2"]);
        // TVDB comes first: it is the media's identity in v4, and a TMDB id
        // answers another episode's segments for a show that doesn't follow
        // TMDB's numbering.
        assert!(episode(Some(121361), Some(1399), None).queries()[0].starts_with("/media?tvdb_id=121361"));
        // A film carries no numbers.
        let film = Address { tvdb_id: None, tmdb_id: Some(348), imdb_id: None, season: None, episode: None };
        assert_eq!(film.queries(), ["/media?tmdb_id=348"]);
        assert!(!film.is_empty());
    }

    #[test]
    fn what_cannot_be_asked_is_not_asked() {
        assert!(Address::default().is_empty(), "no id at all");
        // An episode needs both numbers, and neither can be a film's.
        for (season, episode) in [(Some(1), None), (None, Some(2)), (Some(0), Some(0)), (Some(-1), Some(2))] {
            let address = Address { tvdb_id: Some(121361), tmdb_id: None, imdb_id: None, season, episode };
            assert!(address.is_empty(), "{season:?} {episode:?}");
        }
        // A special is season 0, episode 1.
        let special =
            Address { tvdb_id: Some(121361), tmdb_id: None, imdb_id: None, season: Some(0), episode: Some(1) };
        assert_eq!(special.queries(), ["/media?tvdb_id=121361&season=0&episode=1"]);
        // Ids that aren't: zero, negative, an IMDb id without numbers.
        assert!(episode(Some(0), Some(0), None).is_empty());
        assert!(episode(Some(-4), None, None).is_empty());
        assert!(episode(None, None, Some("tt")).is_empty());
        assert!(episode(None, None, Some("1399")).is_empty());
    }

    #[test]
    fn the_answer_is_read_leniently() {
        let answer = Answer::from_reply(
            serde_json::from_str(
                r#"{"tvdb_id":121361,"type":"tv","season":1,"episode":1,
                    "intro":[{"start_ms":435985,"end_ms":535607}],
                    "credits":[{"start_ms":3629912,"end_ms":null}]}"#,
            )
            .unwrap(),
        );
        assert_eq!(answer.intro, Some(Segment { start_ms: 435_985, end_ms: Some(535_607) }));
        assert_eq!(answer.credits, Some(Segment { start_ms: 3_629_912, end_ms: None }), "credits to the end");
        assert!(!answer.is_empty());

        // No segments for this episode: known, and nothing to skip.
        let empty =
            Answer::from_reply(serde_json::from_str(r#"{"tvdb_id":1,"type":"tv","intro":[],"credits":[]}"#).unwrap());
        assert!(empty.is_empty());

        // Fields it adds, drops or sends as null cost nothing.
        let loose = Answer::from_reply(
            serde_json::from_str(
                r#"{"intro":[{"start_ms":1000,"end_ms":null},{"start_ms":2000,"end_ms":90000,"confidence":0.9},
                             {"start_ms":null,"end_ms":90000}],
                    "recap":null,"credits":null,"preview":[{"start_ms":5}]}"#,
            )
            .unwrap(),
        );
        assert_eq!(loose.intro, Some(Segment { start_ms: 2000, end_ms: Some(90_000) }));
        assert_eq!(loose.credits, None);
    }

    #[test]
    fn the_surest_segment_is_used() {
        let segments: Vec<Raw> = serde_json::from_str(
            r#"[{"start_ms":1000,"end_ms":9000,"confidence":0.4,"submission_count":9},
                {"start_ms":2000,"end_ms":9000,"confidence":0.8},
                {"start_ms":3000,"end_ms":9000,"confidence":0.8,"submission_count":3}]"#,
        )
        .unwrap();
        assert_eq!(best(&segments, true), Some(Segment { start_ms: 3000, end_ms: Some(9000) }));
        // A segment that ends before it starts, has no start, or has no end
        // for an intro.
        let broken: Vec<Raw> = serde_json::from_str(
            r#"[{"start_ms":9000,"end_ms":1000},{"start_ms":null,"end_ms":8000},
                {"start_ms":5000,"end_ms":null,"confidence":0.7},{"start_ms":4000}]"#,
        )
        .unwrap();
        assert_eq!(best(&broken, true), None);
        assert_eq!(best(&broken, false), Some(Segment { start_ms: 5000, end_ms: None }));
    }

    #[test]
    fn nothing_is_asked_without_an_api() {
        let api = IntroDb::with_key(None, String::new);
        assert!(!api.asks());
        let answer = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async { api.ask(&episode(Some(121361), None, None)).await });
        assert_eq!(answer, Lookup::Unavailable);
    }
}
