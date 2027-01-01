//! TheTVDB v4 (<https://thetvdb.github.io/v4-api/>): TV shows, with Pley's
//! own project key, or an administrator's key and, for keys tied to a
//! subscription, the subscriber's PIN. `POST /login` trades them for a token
//! valid for a month; it is kept in memory and renewed when TheTVDB stops
//! accepting it.
//!
//! Written from TheTVDB's API documentation. Answers are read leniently
//! (missing fields, `null` lists, numbers sent as text) so a field TheTVDB
//! adds, drops or retypes costs that field, not the show.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use serde::Deserialize;
use serde::de::DeserializeOwned;

use super::tv::{EpisodeMeta, SeasonMeta, ShowMeta, ShowRow};
use super::{
    Api, ProviderError, RefusedKey, Throttle, full_date, loose_id, loose_text, nullable, text, title_score, year_of,
    year_score,
};
use crate::people::{self, NewCredit, PersonId, Role};
use crate::settings::Settings;

pub const API: &str = "https://api4.thetvdb.com/v4";
/// Pley's project key. TheTVDB gives keys to projects, not to the people
/// who use them, and this one needs no subscriber's PIN, so every
/// server can use TheTVDB without a key of its own. Project keys ship in
/// open-source servers' code; this one is no secret.
pub const PROJECT_KEY: &str = "69c47db3-3735-442d-88d0-9aee61091465";
const ARTWORK_HOST: &str = "https://artworks.thetvdb.com";
/// Artwork types (`/artwork/types`).
const POSTER: i64 = 2;
const BACKGROUND: i64 = 3;
/// A series' title logo, a see-through PNG.
const CLEARLOGO: i64 = 23;
/// Character types, for records without a `peopleType`.
const ACTOR: i64 = 3;
const CREATOR: i64 = 6;
/// Episode pages read at most (TheTVDB sends up to 500 episodes a page).
const MAX_PAGES: usize = 20;

pub struct Tvdb {
    api: Api,
    base: String,
    token: tokio::sync::Mutex<Option<Token>>,
    pub(super) refused: RefusedKey,
}

#[derive(Clone, PartialEq, Eq)]
struct Credentials {
    key: String,
    pin: String,
}

impl Credentials {
    /// The administrator's key, else Pley's, with the subscriber's PIN if
    /// there is one. Pley's key signs in with a PIN or without one.
    fn of(key: &str, pin: &str) -> Self {
        let key = match key.trim() {
            "" => PROJECT_KEY,
            key => key,
        };
        Self { key: key.to_owned(), pin: pin.trim().to_owned() }
    }
}

struct Token {
    credentials: Credentials,
    value: String,
}

#[derive(Debug, Deserialize)]
struct Envelope<T> {
    data: Option<T>,
    links: Option<Links>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Links {
    next: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct Login {
    token: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct SearchResult {
    #[serde(deserialize_with = "loose_text")]
    tvdb_id: Option<String>,
    /// "series-81189"
    #[serde(deserialize_with = "loose_text")]
    id: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    name: Option<String>,
    #[serde(deserialize_with = "loose_text")]
    year: Option<String>,
    first_air_time: Option<String>,
    #[serde(deserialize_with = "nullable")]
    aliases: Vec<serde_json::Value>,
    /// Language → title.
    translations: Option<HashMap<String, serde_json::Value>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RemoteIdResult {
    series: Option<SeriesId>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct SeriesId {
    #[serde(deserialize_with = "loose_id")]
    id: Option<i64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Series {
    #[serde(deserialize_with = "loose_id")]
    id: Option<i64>,
    name: Option<String>,
    overview: Option<String>,
    image: Option<String>,
    first_aired: Option<String>,
    #[serde(deserialize_with = "loose_text")]
    year: Option<String>,
    original_language: Option<String>,
    #[serde(deserialize_with = "loose_id")]
    default_season_type: Option<i64>,
    #[serde(deserialize_with = "nullable")]
    genres: Vec<Named>,
    original_network: Option<Named>,
    latest_network: Option<Named>,
    #[serde(deserialize_with = "nullable")]
    remote_ids: Vec<RemoteId>,
    #[serde(deserialize_with = "nullable")]
    artworks: Vec<Artwork>,
    #[serde(deserialize_with = "nullable")]
    characters: Vec<Character>,
    #[serde(deserialize_with = "nullable")]
    seasons: Vec<Season>,
    #[serde(deserialize_with = "nullable")]
    content_ratings: Vec<ContentRating>,
    translations: Option<Translations>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Named {
    name: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RemoteId {
    #[serde(deserialize_with = "loose_text")]
    id: Option<String>,
    #[serde(rename = "type", deserialize_with = "loose_id")]
    kind: Option<i64>,
    source_name: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Artwork {
    image: Option<String>,
    language: Option<String>,
    #[serde(rename = "type", deserialize_with = "loose_id")]
    kind: Option<i64>,
    score: Option<f64>,
    #[serde(deserialize_with = "loose_id")]
    width: Option<i64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Character {
    /// The part played.
    name: Option<String>,
    #[serde(deserialize_with = "loose_id")]
    people_id: Option<i64>,
    person_name: Option<String>,
    #[serde(rename = "personImgURL")]
    person_img_url: Option<String>,
    image: Option<String>,
    people_type: Option<String>,
    #[serde(rename = "type", deserialize_with = "loose_id")]
    kind: Option<i64>,
    #[serde(deserialize_with = "loose_id")]
    sort: Option<i64>,
    #[serde(deserialize_with = "loose_id")]
    episode_id: Option<i64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Season {
    #[serde(deserialize_with = "loose_id")]
    number: Option<i64>,
    name: Option<String>,
    image: Option<String>,
    #[serde(rename = "type")]
    kind: Option<SeasonType>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct SeasonType {
    #[serde(deserialize_with = "loose_id")]
    id: Option<i64>,
    #[serde(rename = "type")]
    kind: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ContentRating {
    name: Option<String>,
    country: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Translations {
    #[serde(deserialize_with = "nullable")]
    name_translations: Vec<Translation>,
    #[serde(deserialize_with = "nullable")]
    overview_translations: Vec<Translation>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Translation {
    language: Option<String>,
    name: Option<String>,
    overview: Option<String>,
    is_alias: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct EpisodePage {
    #[serde(deserialize_with = "nullable")]
    episodes: Vec<Episode>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Episode {
    #[serde(deserialize_with = "loose_id")]
    id: Option<i64>,
    name: Option<String>,
    overview: Option<String>,
    aired: Option<String>,
    image: Option<String>,
    #[serde(deserialize_with = "loose_id")]
    number: Option<i64>,
    #[serde(deserialize_with = "loose_id")]
    season_number: Option<i64>,
}

impl Tvdb {
    pub fn new(http: reqwest::Client, base: &str) -> Self {
        let throttle = Throttle::new(20, Duration::from_secs(1));
        Self {
            api: Api::new(http, "TheTVDB", throttle),
            base: base.trim_end_matches('/').to_owned(),
            token: tokio::sync::Mutex::new(None),
            refused: RefusedKey::default(),
        }
    }

    /// Everything TheTVDB has about a show: found by its TheTVDB or IMDb id,
    /// else by title and year; names and summaries in the metadata language
    /// when TheTVDB has them, or in the show's own when the settings name it.
    pub async fn show(&self, show: &ShowRow, settings: &Settings) -> Result<ShowMeta, ProviderError> {
        let auth = Credentials::of(&settings.tvdb_api_key, &settings.tvdb_pin);
        let lang = language(&settings.metadata_language);
        let id = match show.tvdb_id {
            Some(id) => id,
            None => self.find(&auth, show).await?.ok_or(ProviderError::NotFound)?,
        };
        let series: Series =
            self.get(&auth, &format!("/series/{id}/extended"), &[("meta", "translations".into())]).await?;
        let mut episodes = self.episodes(&auth, id, None).await?;
        let original = kept_original(&series, &lang, settings);
        let complete = |e: &Episode| has_real_name(e) && text(e.overview.as_deref()).is_some();
        let translated = if series.original_language.as_deref() == Some(lang.as_str())
            || (original.is_some() && episodes.iter().all(complete))
        {
            None
        } else {
            match self.episodes(&auth, id, Some(&lang)).await {
                Ok(list) => Some(list),
                Err(ProviderError::Unauthorized(name)) => return Err(ProviderError::Unauthorized(name)),
                // No translation: the original names stay.
                Err(err) => {
                    tracing::debug!("TheTVDB episodes of series {id} in {lang}: {err:#}");
                    None
                }
            }
        };
        let country = country(&crate::ratings::region_in(settings));
        let Some(original) = original else {
            return Ok(to_meta(series, episodes, translated, &[&lang], country));
        };
        fill_in(&mut episodes, translated.unwrap_or_default());
        Ok(to_meta(series, episodes, None, &[&original, &lang], country))
    }

    /// A show matched before, without its episodes: its titles and pictures,
    /// in one request.
    pub async fn series(&self, show: &ShowRow, settings: &Settings) -> Result<ShowMeta, ProviderError> {
        let auth = Credentials::of(&settings.tvdb_api_key, &settings.tvdb_pin);
        let id = show.tvdb_id.ok_or(ProviderError::NotFound)?;
        let series: Series =
            self.get(&auth, &format!("/series/{id}/extended"), &[("meta", "translations".into())]).await?;
        let lang = language(&settings.metadata_language);
        let original = kept_original(&series, &lang, settings);
        let langs: Vec<&str> = original.as_deref().into_iter().chain([lang.as_str()]).collect();
        Ok(to_meta(series, Vec::new(), None, &langs, country(&crate::ratings::region_in(settings))))
    }

    async fn find(&self, auth: &Credentials, show: &ShowRow) -> Result<Option<i64>, ProviderError> {
        if let Some(imdb) = show.imdb_id.as_deref().filter(|i| i.starts_with("tt")) {
            match self.get::<Vec<RemoteIdResult>>(auth, &format!("/search/remoteid/{imdb}"), &[]).await {
                Ok(found) => {
                    if let Some(id) = found.iter().find_map(|r| r.series.as_ref()?.id) {
                        return Ok(Some(id));
                    }
                }
                Err(ProviderError::NotFound) => {}
                Err(err) => return Err(err),
            }
        }
        let title = crate::util::composed(&show.title);
        let mut query = vec![("query", title.clone()), ("type", "series".to_owned())];
        if let Some(year) = show.year {
            query.push(("year", year.to_string()));
        }
        let mut results = self.search(auth, &query).await?;
        if results.is_empty() && show.year.is_some() {
            results = self.search(auth, &query[..2]).await?;
        }
        Ok(best_match(&results, &title, show.year))
    }

    async fn search(&self, auth: &Credentials, query: &[(&str, String)]) -> Result<Vec<SearchResult>, ProviderError> {
        match self.get(auth, "/search", query).await {
            Err(ProviderError::NotFound) => Ok(Vec::new()),
            other => other,
        }
    }

    /// The episodes in the series' default order, in `lang` when given.
    async fn episodes(&self, auth: &Credentials, id: i64, lang: Option<&str>) -> Result<Vec<Episode>, ProviderError> {
        let path = match lang {
            Some(lang) => format!("/series/{id}/episodes/default/{lang}"),
            None => format!("/series/{id}/episodes/default"),
        };
        let mut out = Vec::new();
        for page in 0..MAX_PAGES {
            let answer: Envelope<EpisodePage> = self.request(auth, &path, &[("page", page.to_string())]).await?;
            let episodes = answer.data.map(|d| d.episodes).unwrap_or_default();
            let next = answer.links.and_then(|l| l.next).is_some_and(|n| !n.is_null() && n != "");
            let empty = episodes.is_empty();
            out.extend(episodes);
            if empty || !next {
                break;
            }
        }
        Ok(out)
    }

    async fn get<T: DeserializeOwned>(
        &self,
        auth: &Credentials,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<T, ProviderError> {
        self.request::<T>(auth, path, query).await?.data.ok_or(ProviderError::NotFound)
    }

    /// An authenticated request; a token TheTVDB no longer accepts is
    /// replaced once.
    async fn request<T: DeserializeOwned>(
        &self,
        auth: &Credentials,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<Envelope<T>, ProviderError> {
        let url = format!("{}{path}", self.base);
        let mut renewed = false;
        loop {
            let token = self.token(auth).await?;
            let request = self.api.http.get(&url).query(query).bearer_auth(&token);
            match self.api.json(request).await {
                Err(ProviderError::Unauthorized(_)) if !renewed => {
                    renewed = true;
                    self.forget(&token).await;
                }
                other => return other,
            }
        }
    }

    /// Whether TheTVDB signs in with this key and PIN, or with Pley's key
    /// when none is given. The token Pley uses meanwhile is left alone.
    pub async fn check(&self, key: &str, pin: &str) -> Result<(), ProviderError> {
        let auth = Credentials::of(key, pin);
        let mut body = serde_json::json!({ "apikey": auth.key });
        if !auth.pin.is_empty() {
            body["pin"] = auth.pin.into();
        }
        let login: Envelope<Login> =
            self.api.json(self.api.http.post(format!("{}/login", self.base)).json(&body)).await?;
        login
            .data
            .and_then(|d| d.token)
            .filter(|t| !t.is_empty())
            .map(|_| self.refused.answered(&auth.key, true))
            .ok_or(ProviderError::Unauthorized("TheTVDB"))
    }

    async fn token(&self, auth: &Credentials) -> Result<String, ProviderError> {
        let mut cached = self.token.lock().await;
        if let Some(token) = cached.as_ref().filter(|t| t.credentials == *auth) {
            return Ok(token.value.clone());
        }
        let mut body = serde_json::json!({ "apikey": auth.key });
        if !auth.pin.is_empty() {
            body["pin"] = auth.pin.clone().into();
        }
        let login: Result<Envelope<Login>, _> =
            self.api.json(self.api.http.post(format!("{}/login", self.base)).json(&body)).await;
        let value = login.and_then(|login| {
            login.data.and_then(|d| d.token).filter(|t| !t.is_empty()).ok_or(ProviderError::Unauthorized("TheTVDB"))
        });
        if matches!(value, Ok(_) | Err(ProviderError::Unauthorized(_))) {
            self.refused.answered(&auth.key, value.is_ok());
        }
        let value = value?;
        *cached = Some(Token { credentials: auth.clone(), value: value.clone() });
        Ok(value)
    }

    async fn forget(&self, token: &str) {
        let mut cached = self.token.lock().await;
        if cached.as_ref().is_some_and(|t| t.value == token) {
            *cached = None;
        }
    }
}

/// TheTVDB's language code for the metadata language: ISO 639-2 ("en-US" →
/// "eng"), except its own codes for Brazilian Portuguese and Traditional
/// Chinese.
pub(crate) fn language(setting: &str) -> String {
    let mut parts = setting.split(['-', '_']);
    let lang = parts.next().unwrap_or_default().to_ascii_lowercase();
    let region = parts.next().unwrap_or_default().to_ascii_uppercase();
    let code = match (lang.as_str(), region.as_str()) {
        ("pt", "BR") => "pt",
        ("zh", "TW" | "HK") => "zhtw",
        ("nb" | "nn", _) => "nor",
        (other, _) => match LANGUAGES.iter().find(|(alpha2, _)| *alpha2 == other) {
            Some((_, code)) => code,
            None if other.len() == 3 => return other.to_owned(),
            None => "eng",
        },
    };
    code.to_owned()
}

/// Languages by ISO 639-1 and the code TheTVDB has for them (ISO 639-2).
const LANGUAGES: &[(&str, &str)] = &[
    ("en", "eng"),
    ("fr", "fra"),
    ("de", "deu"),
    ("es", "spa"),
    ("it", "ita"),
    ("pt", "por"),
    ("nl", "nld"),
    ("sv", "swe"),
    ("da", "dan"),
    ("fi", "fin"),
    ("no", "nor"),
    ("pl", "pol"),
    ("cs", "ces"),
    ("ru", "rus"),
    ("uk", "ukr"),
    ("tr", "tur"),
    ("ar", "ara"),
    ("he", "heb"),
    ("hi", "hin"),
    ("ja", "jpn"),
    ("ko", "kor"),
    ("zh", "zho"),
    ("el", "ell"),
    ("hu", "hun"),
    ("ro", "ron"),
    ("hr", "hrv"),
    ("sk", "slk"),
    ("sl", "slv"),
    ("bg", "bul"),
    ("th", "tha"),
    ("vi", "vie"),
    ("id", "ind"),
];

/// The ISO 639-1 code of one of TheTVDB's languages ("eng" → "en"), as
/// pictures are tagged with the metadata language; `None` for one Pley
/// doesn't know.
fn iso_639_1(code: &str) -> Option<&'static str> {
    match code {
        "pt" => Some("pt"),
        "zhtw" => Some("zh"),
        _ => LANGUAGES.iter().find(|(_, tvdb)| *tvdb == code).map(|(alpha2, _)| *alpha2),
    }
}

/// The country of one of TheTVDB's languages that it keeps apart from the
/// language's other code (ISO 3166-1 alpha-2): Brazilian Portuguese (`pt`,
/// beside `por`) and Traditional Chinese (`zhtw`, beside `zho`).
fn region(code: &str) -> Option<&'static str> {
    match code {
        "pt" => Some("BR"),
        "zhtw" => Some("TW"),
        _ => None,
    }
}

/// The language a series was made in, when it is described in that one and not
/// in `lang`, the metadata language: the settings name it.
fn kept_original(series: &Series, lang: &str, settings: &Settings) -> Option<String> {
    let original = series.original_language.as_deref()?;
    (original != lang && keeps_original(&settings.original_languages, original)).then(|| original.to_owned())
}

/// Whether `languages` (settings, "sv-SE") name TheTVDB's language `original`
/// ("swe").
fn keeps_original(languages: &[String], original: &str) -> bool {
    // `language` answers English for a language it doesn't know.
    let known = |l: &str| language(l) != "eng" || l.to_ascii_lowercase().starts_with("en");
    languages.iter().any(|l| known(l) && language(l) == original)
}

/// Whether an episode has a name that isn't only its number: TheTVDB has
/// "Episode 1" as the original name of many it has a real one for in another
/// language.
fn has_real_name(episode: &Episode) -> bool {
    text(episode.name.as_deref())
        .is_some_and(|name| !crate::metadata::is_placeholder_name(&name, episode.number.unwrap_or_default()))
}

/// Gives the episodes that lack a name or a summary those of `translated`. A
/// name that is only a number gives way to a real one.
fn fill_in(episodes: &mut [Episode], translated: Vec<Episode>) {
    let mut translated: HashMap<i64, Episode> = translated.into_iter().filter_map(|e| Some((e.id?, e))).collect();
    for episode in episodes {
        let Some(other) = episode.id.and_then(|id| translated.remove(&id)) else { continue };
        if !has_real_name(episode) && (has_real_name(&other) || text(episode.name.as_deref()).is_none()) {
            episode.name = other.name;
        }
        if text(episode.overview.as_deref()).is_none() {
            episode.overview = other.overview;
        }
    }
}

/// Countries by ISO 3166 alpha-2 and the alpha-3 code TheTVDB files content
/// ratings under.
const COUNTRIES: &[(&str, &str)] = &[
    ("GB", "gbr"),
    ("IE", "irl"),
    ("CA", "can"),
    ("AU", "aus"),
    ("NZ", "nzl"),
    ("FR", "fra"),
    ("BE", "bel"),
    ("CH", "che"),
    ("DE", "deu"),
    ("AT", "aut"),
    ("ES", "esp"),
    ("MX", "mex"),
    ("IT", "ita"),
    ("BR", "bra"),
    ("PT", "prt"),
    ("NL", "nld"),
    ("SE", "swe"),
    ("DK", "dnk"),
    ("FI", "fin"),
    ("NO", "nor"),
    ("PL", "pol"),
    ("CZ", "cze"),
    ("RU", "rus"),
    ("UA", "ukr"),
    ("TR", "tur"),
    ("SA", "sau"),
    ("IL", "isr"),
    ("IN", "ind"),
    ("JP", "jpn"),
    ("KR", "kor"),
    ("CN", "chn"),
    ("TW", "twn"),
    ("AR", "arg"),
    ("HK", "hkg"),
    ("PH", "phl"),
    ("SG", "sgp"),
    ("ZA", "zaf"),
];

/// The country TheTVDB files content ratings under (ISO 3166 alpha-3) for
/// the server's country (alpha-2, "GB" → "gbr"); the US's for one it
/// doesn't list.
fn country(region: &str) -> &'static str {
    COUNTRIES.iter().find(|(alpha2, _)| alpha2.eq_ignore_ascii_case(region)).map_or("usa", |(_, alpha3)| alpha3)
}

/// The alpha-2 code of one of TheTVDB's countries ("gbr" → "GB").
fn alpha2(alpha3: &str) -> Option<&'static str> {
    if alpha3 == "usa" {
        return Some("US");
    }
    COUNTRIES.iter().find(|(_, a3)| *a3 == alpha3).map(|(alpha2, _)| *alpha2)
}

/// A picture's full URL (TheTVDB sends full URLs, older records paths).
fn image_url(path: Option<&str>) -> Option<String> {
    let path = path?.trim();
    Some(if path.is_empty() {
        return None;
    } else if let Some(rest) = path.strip_prefix("http://") {
        format!("https://{rest}")
    } else if path.starts_with("https://") {
        path.to_owned()
    } else if path.starts_with('/') {
        format!("{ARTWORK_HOST}{path}")
    } else {
        format!("{ARTWORK_HOST}/banners/{path}")
    })
}

/// The search result whose titles (and aliases) and year fit best; earlier
/// results win ties.
fn best_match(results: &[SearchResult], title: &str, year: Option<i64>) -> Option<i64> {
    results
        .iter()
        .enumerate()
        .filter(|(_, r)| r.kind.as_deref().is_none_or(|k| k == "series"))
        .filter_map(|(position, r)| {
            let id = r
                .tvdb_id
                .as_deref()
                .and_then(|s| s.trim().parse().ok())
                .or_else(|| r.id.as_deref()?.rsplit('-').next()?.parse().ok())?;
            let translations = r.translations.iter().flat_map(|t| t.values()).filter_map(|v| v.as_str());
            let aliases = r.aliases.iter().filter_map(|a| a.as_str().or_else(|| a.get("name")?.as_str()));
            let fit = title_score(title, r.name.as_deref().into_iter().chain(translations).chain(aliases));
            let found = year_of(r.year.as_deref()).or_else(|| year_of(r.first_air_time.as_deref()));
            (fit > 0.0).then(|| (id, fit + year_score(year, found) - position as f64 / 1000.0))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}

fn is_kind(c: &Character, name: &str, kind: i64) -> bool {
    match c.people_type.as_deref() {
        Some(t) => t.eq_ignore_ascii_case(name),
        None => c.kind == Some(kind),
    }
}

fn credit(c: &Character, role: Role) -> Option<NewCredit> {
    Some(NewCredit {
        person: PersonId::Tvdb(c.people_id?),
        name: text(c.person_name.as_deref())?,
        photo: image_url(c.person_img_url.as_deref()).or_else(|| image_url(c.image.as_deref())),
        role,
        character: if role == Role::Actor { text(c.name.as_deref()) } else { None },
    })
}

/// `langs`: the languages to describe the show in, the first preferred, then
/// English. More than one when the first is the show's original language.
fn to_meta(
    series: Series,
    episodes: Vec<Episode>,
    translated: Option<Vec<Episode>>,
    langs: &[&str],
    country: &str,
) -> ShowMeta {
    let translations = series.translations.unwrap_or_default();
    let pick = |list: &[Translation], field: fn(&Translation) -> Option<&str>| {
        let find = |wanted: &str| {
            list.iter()
                .filter(|t| t.is_alias != Some(true) && t.language.as_deref() == Some(wanted))
                .find_map(|t| text(field(t)))
        };
        langs.iter().find_map(|lang| find(lang)).or_else(|| find("eng"))
    };
    let original = text(series.name.as_deref());
    let title = if langs.len() > 1 { original.clone() } else { None }
        .or_else(|| pick(&translations.name_translations, |t| t.name.as_deref()))
        .or_else(|| original.clone());
    let summary = pick(&translations.overview_translations, |t| t.overview.as_deref())
        .or_else(|| text(series.overview.as_deref()));

    let rating = |wanted: &str| {
        series
            .content_ratings
            .iter()
            .find(|r| r.country.as_deref() == Some(wanted))
            .and_then(|r| text(r.name.as_deref()))
    };
    let content_rating = rating(country).map(|r| (country, r)).or_else(|| rating("usa").map(|r| ("usa", r)));
    let mut artworks: Vec<&Artwork> =
        series.artworks.iter().filter(|a| image_url(a.image.as_deref()).is_some()).collect();
    artworks.sort_by(|a, b| b.score.unwrap_or(0.0).total_cmp(&a.score.unwrap_or(0.0)));
    let artwork = |kind: i64, language: Option<&str>| {
        artworks
            .iter()
            .find(|a| a.kind == Some(kind) && a.language.as_deref() == language)
            .and_then(|a| image_url(a.image.as_deref()))
    };
    let best = |kind: i64| artworks.iter().find(|a| a.kind == Some(kind)).and_then(|a| image_url(a.image.as_deref()));
    // A poster in the show's language, else TheTVDB's main one; a
    // background without text, else one in the show's language.
    let in_langs = |kind: i64| langs.iter().find_map(|lang| artwork(kind, Some(lang)));
    let poster = in_langs(POSTER).or_else(|| image_url(series.image.as_deref())).or_else(|| best(POSTER));
    let backdrop = artwork(BACKGROUND, None).or_else(|| in_langs(BACKGROUND)).or_else(|| best(BACKGROUND));
    // Its title logos, PNGs, each in a language Pley knows or without words.
    let logos: Vec<crate::logos::Candidate> = artworks
        .iter()
        .filter(|a| a.kind == Some(CLEARLOGO))
        .filter_map(|a| {
            let url = image_url(a.image.as_deref())?;
            // Kept under TheTVDB's `clearlogo` folder too: a picture of
            // another type is never shown over a title, whatever its number.
            if !url.contains("/clearlogo/")
                || !url.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("png"))
            {
                return None;
            }
            let code = a.language.as_deref().filter(|l| !l.is_empty());
            let language = match code {
                Some(code) => Some(iso_639_1(code)?.to_owned()),
                None => None,
            };
            Some(crate::logos::Candidate {
                url,
                language,
                region: code.and_then(region).map(str::to_owned),
                width: a.width.unwrap_or(0),
                votes: a.score.unwrap_or(0.0),
                vector: false,
            })
        })
        .collect();

    let translated: HashMap<i64, (Option<String>, Option<String>)> = translated
        .unwrap_or_default()
        .into_iter()
        .filter_map(|e| Some((e.id?, (text(e.name.as_deref()), text(e.overview.as_deref())))))
        .collect();
    let episodes: Vec<EpisodeMeta> = episodes
        .iter()
        .filter_map(|e| {
            let (name, overview) = e.id.and_then(|id| translated.get(&id).cloned()).unwrap_or_default();
            Some(EpisodeMeta {
                season: e.season_number?,
                number: e.number?,
                title: name.or_else(|| text(e.name.as_deref())),
                summary: overview.or_else(|| text(e.overview.as_deref())),
                aired: full_date(e.aired.as_deref()),
                rating: None,
                still: image_url(e.image.as_deref()),
            })
        })
        .collect();

    // Seasons of the order the episodes come in; a season premiered when its
    // first episode aired.
    let default_type = series.default_season_type;
    let mut numbers = HashSet::new();
    let seasons: Vec<SeasonMeta> = series
        .seasons
        .iter()
        .filter(|s| {
            let kind = s.kind.as_ref();
            match (default_type, kind.and_then(|k| k.id)) {
                (Some(wanted), Some(id)) => wanted == id,
                _ => kind.and_then(|k| k.kind.as_deref()).is_none_or(|k| k == "official" || k == "default"),
            }
        })
        .filter_map(|s| {
            let number = s.number?;
            numbers.insert(number).then(|| SeasonMeta {
                number,
                name: text(s.name.as_deref()),
                summary: None,
                premiered: episodes.iter().filter(|e| e.season == number).filter_map(|e| e.aired.clone()).min(),
                poster: image_url(s.image.as_deref()),
            })
        })
        .collect();

    let mut actors: Vec<&Character> =
        series.characters.iter().filter(|c| c.episode_id.is_none() && is_kind(c, "Actor", ACTOR)).collect();
    // Billing order; unsorted parts last, in TheTVDB's order.
    actors.sort_by_key(|c| c.sort.filter(|s| *s > 0).unwrap_or(i64::MAX));
    let cast = actors.into_iter().filter_map(|c| credit(c, Role::Actor)).collect();
    let creators = series
        .characters
        .iter()
        .filter(|c| c.episode_id.is_none() && is_kind(c, "Creator", CREATOR))
        .filter_map(|c| credit(c, Role::Creator))
        .collect();

    ShowMeta {
        original_title: original.filter(|o| Some(o) != title.as_ref()),
        title: title.unwrap_or_default(),
        original_language: series.original_language.as_deref().and_then(iso_639_1).map(str::to_owned),
        kept_language: (langs.len() > 1).then(|| {
            let language = iso_639_1(langs[0]).unwrap_or(langs[0]);
            region(langs[0]).map_or_else(|| language.to_owned(), |region| format!("{language}-{region}"))
        }),
        logos: Some(logos),
        summary,
        year: year_of(series.year.as_deref()).or_else(|| year_of(series.first_aired.as_deref())),
        premiered: full_date(series.first_aired.as_deref()),
        rating: None,
        content_rating_country: content_rating.as_ref().and_then(|(country, _)| alpha2(country)).map(str::to_owned),
        content_rating: content_rating.map(|(_, rating)| rating),
        genres: series.genres.iter().filter_map(|g| text(g.name.as_deref())).collect(),
        network: series
            .original_network
            .as_ref()
            .and_then(|n| text(n.name.as_deref()))
            .or_else(|| series.latest_network.as_ref().and_then(|n| text(n.name.as_deref()))),
        imdb_id: series
            .remote_ids
            .iter()
            .find(|r| r.source_name.as_deref().is_some_and(|s| s.eq_ignore_ascii_case("imdb")) || r.kind == Some(2))
            .and_then(|r| text(r.id.as_deref()))
            .filter(|i| i.starts_with("tt")),
        tvdb_id: series.id,
        tvmaze_id: None,
        poster,
        backdrop,
        credits: people::provider_show_credits(cast, creators),
        seasons,
        episodes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_country_pley_has_ratings_for_has_its_code() {
        for system in crate::ratings::SYSTEMS {
            let code = country(system.country);
            assert!(system.country == "US" || code != "usa", "{} has no code", system.country);
            assert_eq!(alpha2(code), Some(system.country));
        }
    }

    const SERIES: &str = include_str!("../../tests/fixtures/providers/tvdb_series.json");
    const EPISODES: &str = include_str!("../../tests/fixtures/providers/tvdb_episodes.json");
    const EPISODES_FRA: &str = include_str!("../../tests/fixtures/providers/tvdb_episodes_fra.json");
    const SEARCH: &str = include_str!("../../tests/fixtures/providers/tvdb_search.json");

    fn series() -> Series {
        serde_json::from_str::<Envelope<Series>>(SERIES).unwrap().data.unwrap()
    }

    fn episodes(json: &str) -> Vec<Episode> {
        serde_json::from_str::<Envelope<EpisodePage>>(json).unwrap().data.unwrap().episodes
    }

    #[test]
    fn series_in_english() {
        let meta = to_meta(series(), episodes(EPISODES), None, &["eng"], "usa");
        assert_eq!(meta.title, "Harbour Lights");
        assert_eq!(meta.original_title, None);
        assert_eq!(meta.summary.as_deref(), Some("Coastguard Nell Ward comes home to Cornwall."));
        assert_eq!((meta.year, meta.premiered.as_deref()), (Some(2015), Some("2015-09-14")));
        assert_eq!(meta.content_rating.as_deref(), Some("TV-14"));
        assert_eq!(meta.genres, ["Drama", "Mystery"]);
        assert_eq!(meta.network.as_deref(), Some("BBC One"));
        assert_eq!((meta.imdb_id.as_deref(), meta.tvdb_id), (Some("tt4000001"), Some(290001)));
        assert_eq!(
            meta.poster.as_deref(),
            Some("https://artworks.thetvdb.com/banners/v4/series/290001/posters/eng.jpg")
        );
        assert_eq!(
            meta.backdrop.as_deref(),
            Some("https://artworks.thetvdb.com/banners/v4/series/290001/backgrounds/textless.jpg")
        );

        // Aired order only: the DVD order's season 1 is left out.
        let numbers: Vec<i64> = meta.seasons.iter().map(|s| s.number).collect();
        assert_eq!(numbers, [0, 1, 2]);
        let first = meta.season(1).unwrap();
        assert_eq!(first.poster.as_deref(), Some("https://artworks.thetvdb.com/banners/v4/season/1001/posters/s1.jpg"));
        assert_eq!(first.premiered.as_deref(), Some("2015-09-14"));
        assert_eq!(meta.season(2).unwrap().poster, None);

        assert_eq!(meta.episodes.len(), 5);
        let pilot = meta.episode(1, 1).unwrap();
        assert_eq!(pilot.title.as_deref(), Some("The Wreck"));
        assert_eq!(pilot.summary.as_deref(), Some("A boat runs aground in the fog."));
        assert_eq!(pilot.aired.as_deref(), Some("2015-09-14"));
        assert_eq!(pilot.still.as_deref(), Some("https://artworks.thetvdb.com/banners/episodes/290001/3001.jpg"));
        assert_eq!(meta.episode(0, 1).unwrap().title.as_deref(), Some("A Harbour Christmas"));

        let cast: Vec<(PersonId, Role, Option<&str>)> =
            meta.credits.iter().map(|c| (c.person, c.role, c.character.as_deref())).collect();
        assert_eq!(
            cast,
            vec![
                (PersonId::Tvdb(501), Role::Actor, Some("Nell Ward")),
                (PersonId::Tvdb(502), Role::Actor, Some("Tom Ward")),
                (PersonId::Tvdb(503), Role::Actor, Some("The Lighthouse")),
                (PersonId::Tvdb(510), Role::Creator, None),
            ]
        );
        assert_eq!(
            meta.credits[0].photo.as_deref(),
            Some("https://artworks.thetvdb.com/banners/v4/person/501/photo.jpg")
        );
        // Without a photo of the person, the one in character.
        assert_eq!(meta.credits[1].photo.as_deref(), Some("https://artworks.thetvdb.com/banners/v4/character/602.jpg"));

        // ClearLogos, by score, with their languages as pictures are
        // tagged; ClearArt isn't one.
        let mut meta = meta;
        assert_eq!(meta.original_language.as_deref(), Some("en"));
        let offer = meta.logo_offer("en-US");
        let logos: Vec<(&str, Option<&str>)> =
            offer.logos.iter().map(|l| (l.url.rsplit('/').next().unwrap(), l.language.as_deref())).collect();
        assert_eq!(logos, [("fra.png", Some("fr")), ("textless.png", None), ("eng.png", Some("en"))]);
        assert_eq!(picked(&offer, "en").as_deref(), Some("eng.png"));
        assert_eq!(picked(&offer, "de").as_deref(), Some("textless.png"));
    }

    /// The file of the logo picked for the series, shown in `language`.
    fn picked(offer: &crate::logos::Offer, language: &str) -> Option<String> {
        let offer = crate::logos::Offer { language: language.into(), ..offer.clone() };
        let logo = crate::logos::pick(&offer, "Harbour Lights")?;
        Some(logo.url.rsplit('/').next().unwrap().to_owned())
    }

    #[test]
    fn clearlogos_keep_simplified_and_traditional_chinese_apart() {
        let mut json: serde_json::Value = serde_json::from_str(SERIES).unwrap();
        let logo = |language: &str| {
            serde_json::json!({"image": format!("https://artworks.thetvdb.com/banners/v4/series/290001/clearlogo/{language}.png"),
                "language": language, "type": CLEARLOGO, "score": 10, "width": 800})
        };
        let artworks = json["data"]["artworks"].as_array_mut().unwrap();
        artworks.extend([logo("zho"), logo("zhtw"), logo("pt"), logo("por")]);
        let series = serde_json::from_value::<Envelope<Series>>(json).unwrap().data.unwrap();
        let mut meta = to_meta(series, Vec::new(), None, &["eng"], "usa");
        let offer = meta.logo_offer("en-US");
        assert!(offer.complete);
        for (language, logo) in [("zh-TW", "zhtw.png"), ("zh-CN", "zho.png"), ("pt-BR", "pt.png"), ("pt-PT", "por.png")]
        {
            assert_eq!(picked(&offer, language).as_deref(), Some(logo), "{language}");
        }
    }

    #[test]
    fn a_series_in_its_original_language_has_its_logo_in_it() {
        let mut settings = Settings { metadata_language: "fr-FR".into(), ..Settings::default() };
        let offer = |settings: &Settings| {
            let (series, lang) = (series(), language(&settings.metadata_language));
            let original = kept_original(&series, &lang, settings);
            let langs: Vec<&str> = original.as_deref().into_iter().chain([lang.as_str()]).collect();
            to_meta(series, Vec::new(), None, &langs, "fra").logo_offer(&settings.metadata_language)
        };
        let french = offer(&settings);
        assert_eq!((french.language.as_str(), french.title.as_str()), ("fr-FR", "Les Feux du port"));
        settings.original_languages = vec!["en-GB".into()];
        let original = offer(&settings);
        assert_eq!((original.language.as_str(), original.title.as_str()), ("en", "Harbour Lights"));
        let logo = crate::logos::pick(&original, "Harbour Lights").unwrap();
        assert!(logo.url.ends_with("/eng.png"), "{}", logo.url);
    }

    #[test]
    fn series_in_french() {
        let meta = to_meta(series(), episodes(EPISODES), Some(episodes(EPISODES_FRA)), &["fra"], "fra");
        assert_eq!(meta.title, "Les Feux du port");
        assert_eq!(meta.original_title.as_deref(), Some("Harbour Lights"));
        assert_eq!(meta.summary.as_deref(), Some("La garde-côte Nell Ward rentre en Cornouailles."));
        assert_eq!(
            meta.poster.as_deref(),
            Some("https://artworks.thetvdb.com/banners/v4/series/290001/posters/fra.jpg")
        );
        // No French rating: the US one.
        assert_eq!(meta.content_rating.as_deref(), Some("TV-14"));
        assert_eq!(meta.content_rating_country.as_deref(), Some("US"));
        assert_eq!(meta.episode(1, 1).unwrap().title.as_deref(), Some("L'Épave"));
        // Not translated: the original title.
        assert_eq!(meta.episode(1, 2).unwrap().title.as_deref(), Some("Undertow"));
        let british = to_meta(series(), vec![], None, &["eng"], "gbr");
        assert_eq!(british.content_rating.as_deref(), Some("12"));
        assert_eq!(british.content_rating_country.as_deref(), Some("GB"));
    }

    #[test]
    fn a_series_in_its_original_language() {
        let mut own = episodes(EPISODES);
        let pilot = own.iter_mut().find(|e| e.id == Some(3001)).unwrap();
        pilot.overview = None;
        fill_in(&mut own, episodes(EPISODES_FRA));
        let meta = to_meta(series(), own, None, &["eng", "fra"], "fra");
        assert_eq!((meta.title.as_str(), meta.original_title.as_deref()), ("Harbour Lights", None));
        assert_eq!(meta.summary.as_deref(), Some("Coastguard Nell Ward comes home to Cornwall."));
        assert_eq!(
            meta.poster.as_deref(),
            Some("https://artworks.thetvdb.com/banners/v4/series/290001/posters/eng.jpg")
        );
        let pilot = meta.episode(1, 1).unwrap();
        assert_eq!(pilot.title.as_deref(), Some("The Wreck"), "its own name stays");
        let french = episodes(EPISODES_FRA).into_iter().find(|e| e.id == Some(3001)).unwrap().overview;
        assert!(french.is_some());
        assert_eq!(pilot.summary, french, "the metadata language's, for want of its own");
    }

    #[test]
    fn a_name_that_is_only_a_number_gives_way_to_a_real_one() {
        let named = |own: &str, translated: &str| {
            let episode = |name: &str| Episode {
                id: Some(1),
                name: Some(name.to_owned()),
                season_number: Some(1),
                number: Some(1),
                ..Episode::default()
            };
            let mut episodes = vec![episode(own)];
            fill_in(&mut episodes, vec![episode(translated)]);
            episodes.remove(0).name.unwrap()
        };
        assert_eq!(named("Episode 1", "The Wreck"), "The Wreck");
        assert_eq!(named("第 1 集", "The Wreck"), "The Wreck");
        assert_eq!(named("Avsnitt 1", "Episode 1"), "Avsnitt 1", "neither is real: its own stays");
        assert_eq!(named("Vraket", "The Wreck"), "Vraket");
        assert_eq!(named("", "Episode 1"), "Episode 1", "better than nothing");
    }

    #[test]
    fn languages_that_stay_original() {
        let chosen = ["sv-SE".to_owned(), "pt-BR".to_owned(), "xx".to_owned()];
        assert!(keeps_original(&chosen, "swe"));
        assert!(keeps_original(&chosen, "pt"));
        assert!(!keeps_original(&chosen, "por"), "Portugal's isn't Brazil's");
        assert!(!keeps_original(&chosen, "eng"), "an unknown language isn't English");
        assert!(keeps_original(&["en-GB".to_owned()], "eng"));
        assert!(!keeps_original(&[], "swe"));
    }

    #[test]
    fn search_prefers_title_and_year() {
        let results: Vec<SearchResult> = serde_json::from_str::<Envelope<_>>(SEARCH).unwrap().data.unwrap();
        assert_eq!(best_match(&results, "Harbour Lights", Some(2015)), Some(290001));
        assert_eq!(best_match(&results, "Harbour Lights", Some(1998)), Some(70001));
        assert_eq!(best_match(&results, "Harbor Lights", None), Some(290001), "aliases count");
        assert_eq!(best_match(&results, "Unrelated", None), None);
    }

    #[test]
    fn languages_and_countries() {
        assert_eq!(language("en-US"), "eng");
        assert_eq!(language("pt-BR"), "pt");
        assert_eq!(language("pt-PT"), "por");
        assert_eq!(language("zh-TW"), "zhtw");
        assert_eq!(language("zh-CN"), "zho");
        assert_eq!(language("nb-NO"), "nor");
        assert_eq!(language("xx"), "eng");
        assert_eq!(language("nb-NO"), "nor");
        assert_eq!(
            (iso_639_1("eng"), iso_639_1("zhtw"), iso_639_1("pt"), iso_639_1("xyz")),
            (Some("en"), Some("zh"), Some("pt"), None)
        );
        assert_eq!(country("US"), "usa");
        assert_eq!(country("GB"), "gbr");
        assert_eq!(country("de"), "deu");
        assert_eq!(country("XX"), "usa");
    }

    #[test]
    fn picture_urls() {
        assert_eq!(
            image_url(Some("/banners/posters/1.jpg")).as_deref(),
            Some("https://artworks.thetvdb.com/banners/posters/1.jpg")
        );
        assert_eq!(
            image_url(Some("posters/1.jpg")).as_deref(),
            Some("https://artworks.thetvdb.com/banners/posters/1.jpg")
        );
        assert_eq!(
            image_url(Some("http://artworks.thetvdb.com/banners/1.jpg")).as_deref(),
            Some("https://artworks.thetvdb.com/banners/1.jpg")
        );
        assert_eq!(image_url(Some(" ")), None);
    }
}
