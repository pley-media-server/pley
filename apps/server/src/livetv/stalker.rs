//! Stalker portals (Ministra), which set-top boxes sign in to with their
//! MAC address. A portal answers JSON in `js`, at `portal.php` or
//! `server/load.php`:
//!
//! - `handshake` gives a token for the MAC address, which every request
//!   after it carries; `get_profile` makes it good and says whether the
//!   account is, or asks for a user name and password (`do_auth`);
//! - `get_all_channels` lists the channels, `get_genres` their groups and
//!   `get_epg_info` their programs;
//! - a channel's `cmd` is a player's name and an address (`ffmpeg http://…`).
//!   Most only play from an address of the moment, which `create_link`
//!   gives: asked for each time the channel is connected to.
//!
//! A portal keeps one token for a MAC address: signing in again anywhere
//! ends the one before, so a source's requests share one ([`Portal`]), and
//! one refused signs in again, once.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::time::Duration;

use quick_xml::escape::escape;
use serde::Deserialize;
use serde_json::Value;
use serde_json::value::RawValue;

use super::{describe, m3u};
use crate::util::utc;

/// What set-top boxes call themselves: portals, and the servers their
/// channels play from, often answer nothing else.
pub const USER_AGENT: &str = "Mozilla/5.0 (QtEmbedded; U; Linux; C) AppleWebKit/533.3 (KHTML, like Gecko) \
     MAG200 stbapp ver: 2 rev: 250 Safari/533.3";
const MODEL: &str = "Model: MAG250; Link: WiFi";
/// How a channel's address as kept begins when it is a `cmd` to ask the
/// portal for a link with, rather than an address that plays.
const LINK: &str = "stalker:";
const NOT_ONE: &str = "the address doesn't answer as a Stalker portal does";
/// The longest answer waited for: signing in and a channel's link, then
/// lists, then the guide.
const SOON: Duration = Duration::from_secs(15);
const LIST: Duration = Duration::from_secs(120);
const GUIDE: Duration = Duration::from_secs(300);
/// The largest answer read: a link or a page, then the channels or the guide.
const MAX_ANSWER_BYTES: usize = 4 << 20;
const MAX_LIST_BYTES: usize = 200 << 20;
/// The most pages of channels read from a portal that lists them only so.
const MAX_PAGES: i64 = 1000;
/// The longest name kept, and the longest `cmd` or address.
const MAX_TEXT: usize = 200;
const MAX_ADDRESS: usize = 2048;

/// What signs in to a portal.
#[derive(Debug, Clone, PartialEq)]
pub struct Details {
    pub url: String,
    /// As [`mac`] writes it.
    pub mac: String,
    /// For the portals that ask for them too.
    pub username: String,
    pub password: String,
    /// Sent in place of [`USER_AGENT`] unless empty.
    pub user_agent: String,
}

/// Why a portal didn't give what it was asked for.
#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    /// It doesn't take the account, or has no connection left for it: says
    /// nothing of the channel asked for.
    Refused(String),
    Failed(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Failure::Refused(why) | Failure::Failed(why)) = self;
        f.write_str(why)
    }
}

impl std::error::Error for Failure {}

/// What one request came to, before signing in again is tried.
enum Unanswered {
    /// The token isn't good any more.
    SignedOut,
    /// Nothing there answers.
    Unreachable(String),
    Failed(String),
}

#[derive(Clone)]
struct Session {
    api: url::Url,
    token: String,
}

/// A portal signed in to, for everything that asks it something.
pub struct Portal {
    http: reqwest::Client,
    pub details: Details,
    session: tokio::sync::Mutex<Option<Session>>,
}

impl Portal {
    pub fn new(http: reqwest::Client, details: Details) -> Self {
        Self { http, details, session: tokio::sync::Mutex::default() }
    }

    /// The channels it lists for the account; `uid` names their source in
    /// the guide channels of those it gives none.
    pub async fn channels(&self, uid: &str) -> Result<Vec<m3u::Entry>, Failure> {
        let genres = self.list(&[("type", "itv"), ("action", "get_genres")]).await.unwrap_or_default();
        let groups = groups(&genres);
        let base = self.session(None).await?.api;
        let all = self.list(&[("type", "itv"), ("action", "get_all_channels")]).await?;
        let mut found = entries(rows(&all), &groups, &base, uid);
        // Some portals list them only as boxes show them, a page at a time.
        let mut page = 1;
        while found.is_empty() || page > 1 {
            let p = page.to_string();
            let listed = self
                .list(&[
                    ("type", "itv"),
                    ("action", "get_ordered_list"),
                    ("genre", "*"),
                    ("sortby", "number"),
                    ("p", &p),
                ])
                .await?;
            let on_page = entries(rows(&listed), &groups, &base, uid);
            let total = number(&listed["total_items"]).unwrap_or(0);
            let per_page = number(&listed["max_page_items"]).filter(|n| *n > 0).unwrap_or(14);
            let last = on_page.is_empty() || page * per_page >= total;
            found.extend(on_page);
            if last {
                break;
            }
            if page == MAX_PAGES {
                tracing::warn!(channels = found.len(), listed = total, "the portal lists more channels than are read");
                break;
            }
            page += 1;
        }
        let mut seen = HashSet::new();
        found.retain(|e| seen.insert(e.key.clone()));
        Ok(found)
    }

    /// Where the channel kept as `stream` plays now.
    pub async fn link(&self, stream: &str) -> Result<String, Failure> {
        let Some(cmd) = stream.strip_prefix(LINK) else { return Ok(stream.to_owned()) };
        let asked = [("type", "itv"), ("action", "create_link"), ("cmd", cmd), ("forced_storage", "undefined")];
        let js = self.ask(&asked, SOON, MAX_ANSWER_BYTES).await?;
        linked(&js, cmd)
    }

    /// Writes the programs of the next `hours` as XMLTV to `out`, for
    /// `channels`: each one's guide channel and name, by its id.
    pub async fn guide(
        &self,
        hours: i64,
        channels: HashMap<String, (String, String)>,
        out: std::path::PathBuf,
    ) -> anyhow::Result<()> {
        let hours = hours.to_string();
        let asked = [("type", "itv"), ("action", "get_epg_info"), ("period", &hours)];
        let answer = self.answer(&asked, GUIDE, MAX_LIST_BYTES).await?;
        crate::util::blocking(move || {
            let mut file = std::io::BufWriter::new(std::fs::File::create(out)?);
            write_guide(&answer, &channels, &mut file)?;
            Ok(file.flush()?)
        })
        .await
    }

    async fn list(&self, asked: &[(&str, &str)]) -> Result<Value, Failure> {
        self.ask(asked, LIST, MAX_LIST_BYTES).await
    }

    /// The `js` of the answer.
    async fn ask(&self, asked: &[(&str, &str)], wait: Duration, max: usize) -> Result<Value, Failure> {
        js(&self.answer(asked, wait, max).await?).map_err(Failure::Failed)
    }

    async fn answer(&self, asked: &[(&str, &str)], wait: Duration, max: usize) -> Result<Vec<u8>, Failure> {
        let mut session = self.session(None).await?;
        for again in [true, false] {
            match self.request(&session.api, &session.token, asked, wait, max).await {
                Ok(answer) => return Ok(answer),
                Err(Unanswered::Unreachable(why) | Unanswered::Failed(why)) => return Err(Failure::Failed(why)),
                Err(Unanswered::SignedOut) if again => session = self.session(Some(&session.token)).await?,
                Err(Unanswered::SignedOut) => break,
            }
        }
        Err(refused())
    }

    /// The session everything shares, signed in to when there is none or it
    /// is still the one whose token was refused (`refused`).
    async fn session(&self, refused: Option<&str>) -> Result<Session, Failure> {
        let mut kept = self.session.lock().await;
        if let Some(session) = kept.as_ref().filter(|s| refused != Some(&s.token)) {
            return Ok(session.clone());
        }
        *kept = None;
        let session = self.sign_in().await?;
        *kept = Some(session.clone());
        Ok(session)
    }

    async fn sign_in(&self) -> Result<Session, Failure> {
        let mut session = self.handshake().await?;
        let mut profile = self.profile(&mut session, false).await?;
        if number(&profile["status"]) == Some(2) {
            if self.details.username.is_empty() {
                return Err(Failure::Refused("the portal asks for a user name and password".into()));
            }
            let login = [
                ("type", "stb"),
                ("action", "do_auth"),
                ("login", self.details.username.as_str()),
                ("password", self.details.password.as_str()),
            ];
            if self.sign_in_step(&session, &login).await? != Value::Bool(true) {
                return Err(Failure::Refused("the portal refused the user name and password".into()));
            }
            profile = self.profile(&mut session, true).await?;
        }
        if number(&profile["status"]).is_some_and(|s| s != 0) || number(&profile["blocked"]) == Some(1) {
            let said = [&profile["block_msg"], &profile["msg"]].into_iter().find_map(text);
            return Err(match said {
                Some(said) => Failure::Refused(format!("the portal refused the MAC address: {said}")),
                None => refused(),
            });
        }
        Ok(session)
    }

    /// Finds the portal's API at the address typed, by the one that gives a
    /// token.
    async fn handshake(&self) -> Result<Session, Failure> {
        let mut denied = false;
        for api in apis(&self.details.url) {
            let asked = [("type", "stb"), ("action", "handshake"), ("token", "")];
            match self.request(&api, "", &asked, SOON, MAX_ANSWER_BYTES).await {
                // Something else there may answer with a page: looked for on.
                Ok(answer) => match js(&answer).map(|js| long(&js["token"])) {
                    Ok(Some(token)) => return Ok(Session { api, token }),
                    Ok(None) => return Err(refused()),
                    Err(_) => {}
                },
                Err(Unanswered::Unreachable(why)) => return Err(Failure::Failed(why)),
                // The portal refusing the account, or a folder closed to all.
                Err(Unanswered::SignedOut) => denied = true,
                Err(Unanswered::Failed(_)) => {}
            }
        }
        Err(if denied { refused() } else { Failure::Failed(NOT_ONE.into()) })
    }

    async fn profile(&self, session: &mut Session, signed_in: bool) -> Result<Value, Failure> {
        let second = if signed_in { "1" } else { "0" };
        let asked = [
            ("type", "stb"),
            ("action", "get_profile"),
            ("hd", "1"),
            ("num_banks", "2"),
            ("stb_type", "MAG250"),
            ("client_type", "STB"),
            ("image_version", "218"),
            ("hw_version", "1.7-BD-00"),
            ("auth_second_step", second),
            ("not_valid_token", "0"),
        ];
        let profile = self.sign_in_step(session, &asked).await?;
        if let Some(token) = long(&profile["token"]) {
            session.token = token;
        }
        Ok(profile)
    }

    /// A request of signing in, where a token refused is the account refused.
    async fn sign_in_step(&self, session: &Session, asked: &[(&str, &str)]) -> Result<Value, Failure> {
        let answer = self.request(&session.api, &session.token, asked, SOON, MAX_ANSWER_BYTES).await;
        match answer {
            Ok(answer) => js(&answer).map_err(Failure::Failed),
            Err(Unanswered::SignedOut) => Err(refused()),
            Err(Unanswered::Unreachable(why) | Unanswered::Failed(why)) => Err(Failure::Failed(why)),
        }
    }

    /// One request, as a set-top box makes it.
    async fn request(
        &self,
        api: &url::Url,
        token: &str,
        asked: &[(&str, &str)],
        wait: Duration,
        max: usize,
    ) -> Result<Vec<u8>, Unanswered> {
        use reqwest::header;
        let unreachable = |e: reqwest::Error| Unanswered::Unreachable(describe(&e));
        let mut url = api.clone();
        url.query_pairs_mut().extend_pairs(asked).append_pair("JsHttpRequest", "1-xml");
        let agent = Some(self.details.user_agent.as_str()).filter(|a| !a.is_empty()).unwrap_or(USER_AGENT);
        let mac = self.details.mac.replace(':', "%3A");
        let mut req = self
            .http
            .get(url)
            .timeout(wait)
            .header(header::USER_AGENT, agent)
            .header("X-User-Agent", MODEL)
            .header(header::REFERER, page(api).as_str())
            .header(header::COOKIE, format!("mac={mac}; stb_lang=en; timezone=UTC"));
        if !token.is_empty() {
            req = req.bearer_auth(token);
        }
        let mut resp = req.send().await.map_err(unreachable)?;
        if matches!(resp.status().as_u16(), 401 | 403) {
            return Err(Unanswered::SignedOut);
        }
        if !resp.status().is_success() {
            return Err(Unanswered::Failed(format!("the portal answered {}", resp.status())));
        }
        let mut answer = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(unreachable)? {
            if answer.len() + chunk.len() > max {
                return Err(Unanswered::Failed(format!("the portal's answer is larger than {} MB", max >> 20)));
            }
            answer.extend_from_slice(&chunk);
        }
        // Said in words, with a 200.
        if answer.len() < 256 && String::from_utf8_lossy(&answer).contains("Authorization failed") {
            return Err(Unanswered::SignedOut);
        }
        Ok(answer)
    }
}

fn refused() -> Failure {
    Failure::Refused("the portal refused the MAC address".into())
}

/// A MAC address however it was typed (`00:1A:79:…`, `00-1a-79-…`,
/// `001a79…`) as portals write it.
pub fn mac(typed: &str) -> Option<String> {
    let digits: Vec<char> = typed.trim().chars().filter(|c| !matches!(c, ':' | '-' | '.' | ' ')).collect();
    if digits.len() != 12 || !digits.iter().all(char::is_ascii_hexdigit) {
        return None;
    }
    let pairs: Vec<String> = digits.chunks(2).map(|pair| pair.iter().collect::<String>().to_uppercase()).collect();
    Some(pairs.join(":"))
}

/// Where the API of a portal typed as `typed` may be, the likeliest first:
/// providers give the page boxes open (`http://host/c/`,
/// `http://host/stalker_portal/c/`), the host alone or the API itself.
fn apis(typed: &str) -> Vec<url::Url> {
    let Ok(mut url) = url::Url::parse(typed.trim()) else { return Vec::new() };
    url.set_query(None);
    url.set_fragment(None);
    let path = url.path().trim_end_matches('/').to_owned();
    if path.ends_with(".php") {
        url.set_path(&path);
        return vec![url];
    }
    let path = path.strip_suffix("/index.html").unwrap_or(&path);
    let root = path.strip_suffix("/c").unwrap_or(path);
    let places: &[&str] = if root.ends_with("/stalker_portal") {
        &["/server/load.php", "/portal.php"]
    } else {
        &["/portal.php", "/stalker_portal/server/load.php", "/server/load.php"]
    };
    places
        .iter()
        .map(|place| {
            let mut api = url.clone();
            api.set_path(&format!("{root}{place}"));
            api
        })
        .collect()
}

/// The folder the portal at `api` is in, ending in `/`.
fn root(api: &url::Url) -> url::Url {
    let path = api.path();
    let root = ["/server/load.php", "/portal.php"].iter().find_map(|place| path.strip_suffix(place));
    let root = root.or_else(|| path.rsplit_once('/').map(|(folder, _)| folder)).unwrap_or_default();
    let mut url = api.clone();
    url.set_path(&format!("{root}/"));
    url
}

/// The page boxes open, which their requests come from.
fn page(api: &url::Url) -> url::Url {
    let root = root(api);
    root.join("c/").unwrap_or(root)
}

fn js(answer: &[u8]) -> Result<Value, String> {
    let text = String::from_utf8_lossy(answer);
    serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}'))
        .ok()
        .and_then(|mut answer| answer.get_mut("js").map(Value::take))
        .ok_or_else(|| NOT_ONE.to_owned())
}

/// The names of the groups by id, from `get_genres` (`*` is every channel).
fn groups(genres: &Value) -> HashMap<String, String> {
    rows(genres)
        .iter()
        .filter_map(|g| Some((text(&g["id"])?, text(&g["title"])?)))
        .filter(|(id, _)| id != "*")
        .collect()
}

/// A list's rows: in `data`, or the answer itself.
fn rows(js: &Value) -> &[Value] {
    js["data"].as_array().or_else(|| js.as_array()).map_or(&[], Vec::as_slice)
}

fn entries(rows: &[Value], groups: &HashMap<String, String>, api: &url::Url, uid: &str) -> Vec<m3u::Entry> {
    rows.iter()
        .filter_map(|c| {
            let id = text(&c["id"])?;
            let guide_id = text(&c["xmltv_id"]);
            Some(m3u::Entry {
                url: stream(c, api)?,
                name: text(&c["name"]).unwrap_or_else(|| format!("Channel {id}")),
                number: text(&c["number"]).filter(|n| n != "0"),
                group: text(&c["tv_genre_id"]).and_then(|g| groups.get(&g).cloned()).unwrap_or_default(),
                logo: long(&c["logo"]).and_then(|l| logo(&l, api)).unwrap_or_default(),
                // The same on no other source: channels with one guide
                // channel are taken for one channel.
                guide_id: guide_id.unwrap_or_else(|| format!("{uid}-{id}")),
                key: id,
                user_agent: None,
            })
        })
        .collect()
}

/// How a channel is kept: its address, or its `cmd` after [`LINK`] when the
/// portal makes one each time. So it does for one it says is on `localhost`,
/// unless the portal is there itself.
fn stream(channel: &Value, api: &url::Url) -> Option<String> {
    let cmd = channel["cmd"].as_str().map(str::trim).filter(|c| !c.is_empty() && c.len() <= MAX_ADDRESS)?;
    let made = ["use_http_tmp_link", "use_load_balancing"].iter().any(|k| number(&channel[*k]) == Some(1));
    let nowhere =
        |url: &url::Url| matches!(url.host_str(), Some("localhost" | "127.0.0.1")) && url.host_str() != api.host_str();
    let plays = address(cmd).filter(|url| !made && !nowhere(url));
    Some(plays.map_or_else(|| format!("{LINK}{cmd}"), String::from))
}

/// The web address in a `cmd`, after the player it names, if any.
fn address(cmd: &str) -> Option<url::Url> {
    cmd.split_whitespace()
        .filter_map(|word| url::Url::parse(word).ok())
        .find(|url| matches!(url.scheme(), "http" | "https") && url.host_str().is_some())
}

/// The address `create_link` gave for `cmd`.
fn linked(js: &Value, cmd: &str) -> Result<String, Failure> {
    match text(&js["error"]).as_deref() {
        Some("limit") => return Err(Failure::Refused("the account's connections are all in use".into())),
        Some("access_denied") => return Err(Failure::Refused("the account doesn't have this channel".into())),
        Some(why) => return Err(Failure::Failed(format!("the portal doesn't have this channel now ({why})"))),
        None => {}
    }
    let mut url = [&js["cmd"], &js["url"]]
        .into_iter()
        .filter_map(Value::as_str)
        .filter(|cmd| cmd.len() <= MAX_ADDRESS)
        .find_map(address)
        .ok_or_else(|| Failure::Failed("the portal gave no address for this channel".into()))?;
    // Some portals leave the channel out of the address they make. Its
    // number is in the cmd: http://localhost/ch/1234_
    let channel: String =
        cmd.split_once("/ch/").map(|(_, n)| n.chars().take_while(char::is_ascii_digit).collect()).unwrap_or_default();
    if let Some(query) = url.query()
        && !channel.is_empty()
        && query.split('&').any(|pair| pair == "stream=")
    {
        let filled = |pair: &str| if pair == "stream=" { format!("stream={channel}") } else { pair.to_owned() };
        let query = query.split('&').map(filled).collect::<Vec<_>>().join("&");
        url.set_query(Some(&query));
    }
    Ok(url.into())
}

/// A channel's logo: an address, a path on the portal, or the name of a
/// file among its logos.
fn logo(logo: &str, api: &url::Url) -> Option<String> {
    if let Ok(url) = url::Url::parse(logo) {
        return matches!(url.scheme(), "http" | "https").then(|| url.into());
    }
    let root = root(api);
    let url =
        if logo.contains('/') { root.join(logo) } else { root.join("misc/logos/320/").and_then(|l| l.join(logo)) };
    url.ok().map(String::from)
}

/// Writes what `get_epg_info` answered (`js.data`, each channel's programs
/// by its id) as XMLTV, a channel's programs read at a time: a portal's
/// guide runs to tens of megabytes.
fn write_guide(
    answer: &[u8],
    channels: &HashMap<String, (String, String)>,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    #[derive(Deserialize)]
    struct Answer<'a> {
        #[serde(borrow)]
        js: &'a RawValue,
    }
    #[derive(Deserialize)]
    struct Programs<'a> {
        #[serde(borrow)]
        data: HashMap<String, &'a RawValue>,
    }
    let answer = String::from_utf8_lossy(answer);
    let answer: Answer =
        serde_json::from_str(answer.trim_start_matches('\u{feff}')).map_err(|_| anyhow::anyhow!(NOT_ONE))?;
    // A portal without a guide answers an empty list, or `false`.
    let programs = serde_json::from_str::<Programs>(answer.js.get()).map(|p| p.data).unwrap_or_default();

    writeln!(out, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<tv>")?;
    let mut listed = HashSet::new();
    for (guide_id, name) in channels.values().filter(|(id, _)| listed.insert(id.as_str())) {
        writeln!(
            out,
            "<channel id=\"{}\"><display-name>{}</display-name></channel>",
            escape(guide_id.as_str()),
            escape(name.as_str())
        )?;
    }
    // Channels may share a guide channel (SD and HD): its programs once.
    let mut written = HashSet::new();
    for (id, programs) in &programs {
        let Some((guide_id, _)) = channels.get(id).filter(|(g, _)| !written.contains(g)) else { continue };
        let programs: Vec<Value> = serde_json::from_str(programs.get()).unwrap_or_default();
        for p in &programs {
            let (Some(start), Some(stop), Some(title)) =
                (number(&p["start_timestamp"]), number(&p["stop_timestamp"]), p["name"].as_str().map(plain))
            else {
                continue;
            };
            if title.is_empty() || stop <= start {
                continue;
            }
            written.insert(guide_id);
            write!(
                out,
                "<programme start=\"{}\" stop=\"{}\" channel=\"{}\"><title>{}</title>",
                stamp(start),
                stamp(stop),
                escape(guide_id.as_str()),
                escape(title.as_str())
            )?;
            for (tag, text) in [("desc", &p["descr"]), ("category", &p["category"])] {
                if let Some(text) = text.as_str().map(plain).filter(|t| !t.is_empty()) {
                    write!(out, "<{tag}>{}</{tag}>", escape(text.as_str()))?;
                }
            }
            writeln!(out, "</programme>")?;
        }
    }
    writeln!(out, "</tv>")?;
    Ok(())
}

/// Text without the control characters XML can't hold.
fn plain(text: &str) -> String {
    text.chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect::<String>().trim().to_owned()
}

/// Unix seconds as XMLTV writes a time.
fn stamp(secs: i64) -> String {
    let [year, month, day, hour, minute, second] = utc(secs);
    format!("{year:04}{month:02}{day:02}{hour:02}{minute:02}{second:02} +0000")
}

fn text(v: &Value) -> Option<String> {
    let text = match v {
        Value::String(s) => s.trim(),
        Value::Number(n) => return Some(n.to_string()),
        _ => return None,
    };
    (!text.is_empty()).then(|| text.chars().take(MAX_TEXT).collect())
}

/// An address or a token, which cut short would be no good: left out when it
/// is longer than any should be.
fn long(v: &Value) -> Option<String> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty() && s.len() <= MAX_ADDRESS).map(str::to_owned)
}

fn number(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(i64::from(*b)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn api() -> url::Url {
        url::Url::parse("http://tv.test:8080/stalker_portal/server/load.php").unwrap()
    }

    #[test]
    fn a_mac_address_is_taken_however_it_is_typed() {
        for typed in ["00:1a:79:0b:cd:ef", " 00-1A-79-0B-CD-EF ", "001a790bcdef"] {
            assert_eq!(mac(typed).as_deref(), Some("00:1A:79:0B:CD:EF"), "{typed}");
        }
        for bad in ["", "00:1a:79:0b:cd", "00:1a:79:0b:cd:eg", "00:1a:79:0b:cd:ef:01", "é01a790bcdef"] {
            assert_eq!(mac(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_api_is_looked_for_where_portals_have_it() {
        let found = |typed: &str| apis(typed).iter().map(|u| u.to_string()).collect::<Vec<_>>();
        let plain = [
            "http://tv.test/portal.php",
            "http://tv.test/stalker_portal/server/load.php",
            "http://tv.test/server/load.php",
        ];
        for typed in ["http://tv.test", "http://tv.test/c/", "http://tv.test/c", " http://tv.test/c/index.html?x=1 "] {
            assert_eq!(found(typed), plain, "{typed}");
        }
        assert_eq!(
            found("http://tv.test:8080/stalker_portal/c/"),
            ["http://tv.test:8080/stalker_portal/server/load.php", "http://tv.test:8080/stalker_portal/portal.php"]
        );
        assert_eq!(found("http://tv.test/x/portal.php"), ["http://tv.test/x/portal.php"]);
        assert!(found("tv.test").is_empty());
        assert_eq!(page(&api()).as_str(), "http://tv.test:8080/stalker_portal/c/");
        assert_eq!(page(&url::Url::parse(plain[0]).unwrap()).as_str(), "http://tv.test/c/");
    }

    #[test]
    fn channels_are_read_however_numbers_come() {
        let groups =
            groups(&json!([{"id": "*", "title": "All"}, {"id": "7", "title": "UK"}, {"id": 8, "title": "FR"}]));
        let signed = format!("http://cdn.test/14.png?sig={}", "a".repeat(400));
        let rows = json!([
            {"id": "12", "name": "One", "number": "1", "cmd": "ffrt http://localhost/ch/12_", "tv_genre_id": "7",
             "logo": "one.png", "xmltv_id": "one.uk", "use_http_tmp_link": "1"},
            {"id": 13, "name": "Deux", "number": 2, "cmd": "ffmpeg http://cdn.test/deux.ts", "tv_genre_id": 8,
             "logo": "http://cdn.test/2.png", "xmltv_id": "", "use_http_tmp_link": 0},
            {"id": "14", "cmd": "auto http://cdn.test/14.ts", "use_load_balancing": "1", "tv_genre_id": "99",
             "logo": signed},
            {"id": "17", "name": "Here", "cmd": "http://localhost/ch/17_"},
            {"id": "15", "name": "No cmd"},
            {"name": "No id", "cmd": "http://cdn.test/16.ts"}
        ]);
        let found = entries(rows.as_array().unwrap(), &groups, &api(), "4f9a1c");
        let brief: Vec<_> = found
            .iter()
            .map(|e| (e.key.as_str(), e.name.as_str(), e.group.as_str(), e.guide_id.as_str(), e.url.as_str()))
            .collect();
        assert_eq!(
            brief,
            [
                ("12", "One", "UK", "one.uk", "stalker:ffrt http://localhost/ch/12_"),
                ("13", "Deux", "FR", "4f9a1c-13", "http://cdn.test/deux.ts"),
                ("14", "Channel 14", "", "4f9a1c-14", "stalker:auto http://cdn.test/14.ts"),
                ("17", "Here", "", "4f9a1c-17", "stalker:http://localhost/ch/17_"),
            ]
        );
        assert_eq!(found[0].logo, "http://tv.test:8080/stalker_portal/misc/logos/320/one.png");
        assert_eq!(found[1].logo, "http://cdn.test/2.png");
        assert_eq!(found[2].logo, signed, "one with a long address is whole");
        assert_eq!(found[1].number.as_deref(), Some("2"));
    }

    #[test]
    fn a_link_is_the_address_the_portal_makes() {
        let cmd = "ffmpeg http://localhost/ch/12_";
        let link = |js: Value| linked(&js, cmd);
        assert_eq!(link(json!({"cmd": "ffmpeg http://cdn.test/a?t=1"})).unwrap(), "http://cdn.test/a?t=1");
        assert_eq!(
            link(json!({"cmd": "ffmpeg http://cdn.test/play/live.php?mac=00:1A&stream=&extension=ts"})).unwrap(),
            "http://cdn.test/play/live.php?mac=00:1A&stream=12&extension=ts"
        );
        assert!(matches!(link(json!({"error": "limit", "cmd": ""})), Err(Failure::Refused(_))));
        assert!(matches!(link(json!({"error": "nothing_to_play"})), Err(Failure::Failed(_))));
        for nowhere in [json!(false), json!({"cmd": ""}), json!({"cmd": "ffmpeg file:///etc/passwd"})] {
            assert!(matches!(link(nowhere), Err(Failure::Failed(_))));
        }
    }

    #[test]
    fn the_guide_is_written_as_xmltv() {
        let channels = HashMap::from([
            ("12".to_owned(), ("one.uk".to_owned(), "One & Only".to_owned())),
            ("13".to_owned(), ("one.uk".to_owned(), "One HD".to_owned())),
        ]);
        let news = json!({"start_timestamp": 1_798_761_600, "stop_timestamp": "1798765200", "name": "News <live>",
            "descr": "Today\u{0}", "category": ""});
        let answer = json!({"js": {"data": {
            "12": [news, {"name": "No times"}], "13": [news], "99": [news],
        }}});
        let mut out = Vec::new();
        write_guide(answer.to_string().as_bytes(), &channels, &mut out).unwrap();
        let listing = super::super::xmltv::list(out.as_slice(), 0, i64::MAX).unwrap();
        assert_eq!((listing.channels.len(), listing.listed_programs, listing.ended), (1, 1, true));
        let wanted = HashSet::from(["one.uk".to_owned()]);
        let programs = super::super::xmltv::programs(out.as_slice(), 0, i64::MAX, &wanted).unwrap();
        assert_eq!((programs[0].start, programs[0].stop), (1_798_761_600, 1_798_765_200));
        assert_eq!(programs[0].title, "News <live>");
        assert_eq!(programs[0].description.as_deref(), Some("Today"));

        // None at all is a guide of nothing.
        for none in [r#"{"js":{"data":[]}}"#, r#"{"js":false}"#] {
            let mut out = Vec::new();
            write_guide(none.as_bytes(), &channels, &mut out).unwrap();
            assert!(super::super::xmltv::list(out.as_slice(), 0, i64::MAX).unwrap().ended);
        }
        assert!(write_guide(b"<html>", &channels, &mut Vec::new()).is_err());
    }
}
