//! Pictures from fanart.tv (<https://fanart.tv>), with the key an
//! administrator gets there for free: artists' pictures, by the artist's
//! MusicBrainz id (MusicBrainz has none), and title logos of movies and
//! shows that TMDB and TheTVDB have none for.

use std::time::Duration;

use parking_lot::Mutex;
use serde::Deserialize;

use super::musicbrainz::is_mbid;
use super::{Api, ProviderError, Throttle, loose_id, nullable, text};
use crate::logos::Candidate;

pub const API: &str = "https://webservice.fanart.tv/v3";
const NAME: &str = "fanart.tv";
/// A pass over a library stops asking fanart.tv after this many failures in
/// a row (fanart.tv is down or unreachable); its artists and titles wait for
/// the next scan.
const MAX_FAILURES: u32 = 5;
/// The widths of fanart.tv's title logos: HD ones, and the older others.
const HD_LOGO_WIDTH: i64 = 800;
const LOGO_WIDTH: i64 = 400;

/// An artist's picture and background, either missing.
#[derive(Debug, Default, PartialEq)]
pub struct ArtistPictures {
    pub picture: Option<String>,
    pub background: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Artist {
    #[serde(deserialize_with = "nullable")]
    artistthumb: Vec<Image>,
    #[serde(deserialize_with = "nullable")]
    artistbackground: Vec<Image>,
}

/// A movie's or a show's title logos.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Title {
    #[serde(deserialize_with = "nullable")]
    hdmovielogo: Vec<Image>,
    #[serde(deserialize_with = "nullable")]
    movielogo: Vec<Image>,
    #[serde(deserialize_with = "nullable")]
    hdtvlogo: Vec<Image>,
    #[serde(deserialize_with = "nullable")]
    clearlogo: Vec<Image>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Image {
    url: String,
    /// A count, sent as text.
    #[serde(deserialize_with = "loose_id")]
    likes: Option<i64>,
    /// The language of its words (ISO 639-1); "00" or none for none.
    lang: Option<String>,
}

/// A title fanart.tv is asked about: a movie by its TMDB id, a show by its
/// TheTVDB id.
#[derive(Debug, Clone, Copy)]
pub enum TitleId {
    Movie(i64),
    Show(i64),
}

/// What became of asking fanart.tv for a title's logos.
#[derive(Debug, PartialEq)]
pub enum Logos {
    /// All it has: none when it isn't asked, without a key.
    Found(Vec<Candidate>),
    /// It rejects the key: a new one has titles without a logo looked up
    /// again.
    Rejected,
    /// It didn't answer: the next scan asks again.
    Later,
}

/// What became of asking fanart.tv about an artist.
#[derive(Debug, PartialEq)]
pub enum Answer {
    /// The artist's pictures, either or both missing: all fanart.tv has, or
    /// none when it isn't asked (no key, a rejected one, no MusicBrainz id).
    Pictures(ArtistPictures),
    /// fanart.tv didn't answer: the next scan asks again.
    Later,
}

/// fanart.tv over one pass of a library (or one refresh), with the key set
/// when it started: asked until it rejects the key, or fails
/// [`MAX_FAILURES`] times in a row.
pub struct Pass {
    key: String,
    failures: u32,
    rejected: bool,
}

impl Pass {
    pub fn new(key: &str) -> Self {
        Self { key: key.to_owned(), failures: 0, rejected: false }
    }

    /// The key fanart.tv is asked with, while the pass still asks it.
    fn asking(&self) -> Option<&str> {
        (!self.key.is_empty() && !self.rejected && self.failures < MAX_FAILURES).then_some(self.key.as_str())
    }

    /// What fanart.tv's answer says about asking it again.
    fn record<T>(&mut self, result: &Result<T, ProviderError>) {
        match result {
            Ok(_) | Err(ProviderError::NotFound) => self.failures = 0,
            Err(ProviderError::Unauthorized(_)) => {
                tracing::warn!("fanart.tv rejected its key; its pictures wait for a new one");
                self.rejected = true;
            }
            Err(err) => {
                self.failures += 1;
                if self.failures == MAX_FAILURES {
                    tracing::warn!("fanart.tv is not answering ({err:#}); its pictures wait for the next scan");
                } else {
                    tracing::debug!("fanart.tv failed: {err:#}");
                }
            }
        }
    }

    /// What an artist comes to without asking fanart.tv, once the pass no
    /// longer asks it: no pictures without a key or with a rejected one (a
    /// new key looks artists up again), the next scan once it stopped
    /// answering.
    fn skipped(&self) -> Option<Answer> {
        if self.key.is_empty() || self.rejected {
            Some(Answer::Pictures(ArtistPictures::default()))
        } else if self.failures >= MAX_FAILURES {
            Some(Answer::Later)
        } else {
            None
        }
    }

    /// What fanart.tv's answer about an artist comes to, and what it says
    /// about asking it about the next.
    fn answered(&mut self, result: Result<ArtistPictures, ProviderError>) -> Answer {
        self.record(&result);
        match result {
            Ok(found) => Answer::Pictures(found),
            Err(ProviderError::NotFound | ProviderError::Unauthorized(_)) => {
                Answer::Pictures(ArtistPictures::default())
            }
            Err(_) => Answer::Later,
        }
    }
}

pub struct Fanart {
    api: Api,
    base: String,
}

impl Fanart {
    pub fn new(http: reqwest::Client, base: &str) -> Self {
        Self {
            api: Api::new(http, NAME, Throttle::new(10, Duration::from_secs(1))),
            base: base.trim_end_matches('/').to_owned(),
        }
    }

    /// The pictures of the artist with MusicBrainz id `mbid`, asked in
    /// `pass`, which keeps fanart.tv from being asked again in it once it
    /// rejects the key or stops answering.
    pub async fn pictures(&self, pass: &mut Pass, mbid: &str) -> Answer {
        if let Some(answer) = pass.skipped() {
            return answer;
        }
        let result = self.artist(mbid, &pass.key).await;
        pass.answered(result)
    }

    /// The pictures of the artist with MusicBrainz id `mbid`.
    async fn artist(&self, mbid: &str, key: &str) -> Result<ArtistPictures, ProviderError> {
        // The id goes in the address: only an id's characters do.
        if !is_mbid(mbid) {
            return Err(ProviderError::NotFound);
        }
        let artist: Artist = self.get(&format!("music/{mbid}"), key).await?;
        Ok(ArtistPictures {
            picture: most_liked(&artist.artistthumb),
            background: most_liked(&artist.artistbackground),
        })
    }

    /// The title logos fanart.tv has for `title`, asked in `pass`, which
    /// the lookups running at once share.
    pub async fn logos(&self, pass: &Mutex<Pass>, title: TitleId) -> Logos {
        let key = {
            let pass = pass.lock();
            match pass.asking() {
                Some(key) => key.to_owned(),
                None if pass.key.is_empty() => return Logos::Found(Vec::new()),
                None if pass.rejected => return Logos::Rejected,
                None => return Logos::Later,
            }
        };
        let path = match title {
            TitleId::Movie(tmdb_id) => format!("movies/{tmdb_id}"),
            TitleId::Show(tvdb_id) => format!("tv/{tvdb_id}"),
        };
        let result = self.get::<Title>(&path, &key).await;
        pass.lock().record(&result);
        let found = match result {
            Ok(found) => found,
            Err(ProviderError::NotFound) => return Logos::Found(Vec::new()),
            Err(ProviderError::Unauthorized(_)) => return Logos::Rejected,
            Err(_) => return Logos::Later,
        };
        let hd = found.hdmovielogo.iter().chain(&found.hdtvlogo).map(|i| (i, HD_LOGO_WIDTH));
        let older = found.movielogo.iter().chain(&found.clearlogo).map(|i| (i, LOGO_WIDTH));
        Logos::Found(hd.chain(older).filter_map(|(image, width)| logo(image, width)).collect())
    }

    /// fanart.tv's answer at `path`.
    async fn get<T: serde::de::DeserializeOwned>(&self, path: &str, key: &str) -> Result<T, ProviderError> {
        // An administrator's personal key is a client key, which fanart.tv
        // takes on its own (project keys are for applications' developers).
        // It goes in a header, not the address, which errors may show. A key
        // with a space or a character outside ASCII, as the settings refuse,
        // isn't fanart.tv's (and one with a control character can't be sent).
        if !key.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(ProviderError::Unauthorized(NAME));
        }
        let request = self.api.http.get(format!("{}/{path}", self.base)).header("client-key", key);
        self.api.json(request).await
    }

    /// Whether fanart.tv takes `key`: the pictures of an artist it has.
    pub async fn check(&self, key: &str) -> Result<(), ProviderError> {
        // Daft Punk, whom fanart.tv has pictures of.
        self.artist("056e4f3e-d505-4dad-8ec1-d04f521cbb56", key).await.map(|_| ())
    }
}

/// The picture fanart.tv's visitors liked most; the first of those liked as much.
fn most_liked(images: &[Image]) -> Option<String> {
    let mut best: Option<(String, i64)> = None;
    for image in images {
        let Some(url) = text(Some(&image.url)) else { continue };
        let likes = image.likes.unwrap_or(0);
        if best.as_ref().is_none_or(|(_, most)| likes > *most) {
            best = Some((url, likes));
        }
    }
    best.map(|(url, _)| url)
}

/// A title logo fanart.tv has, `width` wide: a PNG, in a language (ISO
/// 639-1) or without words.
fn logo(image: &Image, width: i64) -> Option<Candidate> {
    let url =
        text(Some(&image.url)).filter(|u| u.starts_with("https://") && u.to_ascii_lowercase().ends_with(".png"))?;
    let language = match image.lang.as_deref().map(str::trim).unwrap_or_default() {
        "" | "00" => None,
        lang if lang.len() == 2 && lang.bytes().all(|b| b.is_ascii_alphabetic()) => Some(lang.to_ascii_lowercase()),
        _ => return None,
    };
    Some(Candidate { url, language, region: None, width, votes: image.likes.unwrap_or(0) as f64, vector: false })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_most_liked_picture_is_chosen() {
        let answer: Artist = serde_json::from_str(
            r#"{"name": "Band", "artistthumb": [
                {"id": "1", "url": "https://assets.fanart.tv/a.jpg", "likes": "2"},
                {"id": "2", "url": "https://assets.fanart.tv/b.jpg", "likes": "7"},
                {"id": "3", "url": "https://assets.fanart.tv/c.jpg", "likes": 7},
                {"id": "4", "url": " ", "likes": "40"}],
               "artistbackground": null}"#,
        )
        .unwrap();
        assert_eq!(most_liked(&answer.artistthumb).as_deref(), Some("https://assets.fanart.tv/b.jpg"));
        assert_eq!(most_liked(&answer.artistbackground), None);
    }

    #[test]
    fn title_logos_are_pngs_with_their_language() {
        let answer: Title = serde_json::from_str(
            r#"{"name": "Film", "hdmovielogo": [
                {"id": "1", "url": "https://assets.fanart.tv/fanart/movies/1/hdmovielogo/en.png", "lang": "en", "likes": "3"},
                {"id": "2", "url": "https://assets.fanart.tv/fanart/movies/1/hdmovielogo/none.png", "lang": "00", "likes": "1"},
                {"id": "3", "url": "https://assets.fanart.tv/fanart/movies/1/hdmovielogo/a.jpg", "lang": "en", "likes": "9"},
                {"id": "4", "url": "https://assets.fanart.tv/fanart/movies/1/hdmovielogo/odd.png", "lang": "e n", "likes": "9"}],
               "movielogo": [{"id": "5", "url": "https://assets.fanart.tv/fanart/movies/1/movielogo/fr.png", "lang": "FR"}]}"#,
        )
        .unwrap();
        let logos: Vec<(String, Option<String>, i64, f64)> = answer
            .hdmovielogo
            .iter()
            .map(|i| (i, HD_LOGO_WIDTH))
            .chain(answer.movielogo.iter().map(|i| (i, LOGO_WIDTH)))
            .filter_map(|(image, width)| logo(image, width))
            .map(|c| (c.url.rsplit('/').next().unwrap().to_owned(), c.language, c.width, c.votes))
            .collect();
        assert_eq!(
            logos,
            [
                ("en.png".to_owned(), Some("en".to_owned()), 800, 3.0),
                ("none.png".to_owned(), None, 800, 1.0),
                ("fr.png".to_owned(), Some("fr".to_owned()), 400, 0.0),
            ]
        );
    }

    fn picture(url: &str) -> ArtistPictures {
        ArtistPictures { picture: Some(url.into()), background: None }
    }

    fn failure() -> Result<ArtistPictures, ProviderError> {
        Err(anyhow::anyhow!("fanart.tv answered HTTP 500").into())
    }

    #[test]
    fn a_pass_without_a_key_never_asks() {
        assert_eq!(Pass::new("").skipped(), Some(Answer::Pictures(ArtistPictures::default())));
    }

    #[test]
    fn a_rejected_key_stops_the_pass_asking_and_leaves_artists_looked_up() {
        let mut pass = Pass::new("key");
        assert_eq!(pass.skipped(), None);
        let rejected = pass.answered(Err(ProviderError::Unauthorized(NAME)));
        assert_eq!(rejected, Answer::Pictures(ArtistPictures::default()));
        assert_eq!(pass.skipped(), Some(Answer::Pictures(ArtistPictures::default())));
    }

    #[test]
    fn failures_in_a_row_stop_the_pass_asking_and_leave_artists_for_the_next_scan() {
        let mut pass = Pass::new("key");
        for _ in 1..MAX_FAILURES {
            assert_eq!(pass.answered(failure()), Answer::Later);
        }
        // An answer, even "no such artist", starts the count again.
        assert_eq!(pass.answered(Err(ProviderError::NotFound)), Answer::Pictures(ArtistPictures::default()));
        for _ in 1..MAX_FAILURES {
            pass.answered(failure());
        }
        assert_eq!(pass.answered(Ok(picture("a.jpg"))), Answer::Pictures(picture("a.jpg")));
        assert_eq!(pass.skipped(), None, "still asking after {} failures in a row", MAX_FAILURES - 1);

        for _ in 0..MAX_FAILURES {
            pass.answered(failure());
        }
        assert_eq!(pass.skipped(), Some(Answer::Later));
    }

    #[tokio::test]
    async fn neither_an_id_nor_a_key_that_cant_be_sent_reaches_fanart_tv() {
        // An address nothing listens on: a request sent would fail otherwise.
        let fanart = Fanart::new(reqwest::Client::new(), "http://127.0.0.1:9");
        let daft_punk = "056e4f3e-d505-4dad-8ec1-d04f521cbb56";
        assert!(matches!(fanart.artist("../tv/1?x=", "key").await, Err(ProviderError::NotFound)));
        assert!(matches!(fanart.artist(daft_punk, "k\u{e9}y").await, Err(ProviderError::Unauthorized(NAME))));
        assert!(matches!(fanart.artist(daft_punk, "k\ney").await, Err(ProviderError::Unauthorized(NAME))));
        assert!(matches!(fanart.artist(daft_punk, "two words").await, Err(ProviderError::Unauthorized(NAME))));
    }
}
