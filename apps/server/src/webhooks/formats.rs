//! What a delivery's body is: Pley's own JSON ([`super::event::Event`]), or a
//! message for a chat or notification service, worded in the server's
//! language. What titles and names say is the libraries' and people's: it
//! is escaped where a service would read it as markup, so a title can't
//! mention `@everyone` on Discord or `<!channel>` on Slack, nor hide a link.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::Url;

use super::address::Refused;
use super::event::{Data, Event, EventType, Item, Playback, Request};
use crate::i18n;

/// The body a webhook is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    /// Pley's JSON, signed: for Home Assistant, n8n, Node-RED, scripts.
    Pley,
    Discord,
    /// Slack's incoming webhooks, and those that take their messages
    /// (Mattermost's, Rocket.Chat's).
    Slack,
    /// A Telegram bot's `sendMessage`.
    Telegram,
    Ntfy,
    Gotify,
}

impl Format {
    pub const ALL: [Format; 6] =
        [Format::Pley, Format::Discord, Format::Slack, Format::Telegram, Format::Ntfy, Format::Gotify];

    pub fn as_str(self) -> &'static str {
        match self {
            Format::Pley => "pley",
            Format::Discord => "discord",
            Format::Slack => "slack",
            Format::Telegram => "telegram",
            Format::Ntfy => "ntfy",
            Format::Gotify => "gotify",
        }
    }

    pub fn parse(name: &str) -> Option<Format> {
        Format::ALL.into_iter().find(|f| f.as_str() == name)
    }

    /// Whether its deliveries are signed: Pley's JSON is, for its receivers
    /// to check; services check the key in their address instead.
    pub fn signed(self) -> bool {
        self == Format::Pley
    }

    /// Whether `url` is one this format can be sent to.
    pub fn check(self, url: &Url) -> Result<(), Refused> {
        match self {
            Format::Telegram => {
                let chat = url.query_pairs().any(|(k, v)| k == "chat_id" && !v.trim().is_empty());
                if !url.path().ends_with("/sendMessage") || !chat {
                    return Err(Refused(
                        "a Telegram address is https://api.telegram.org/bot<token>/sendMessage?chat_id=<chat id>"
                            .into(),
                    ));
                }
            }
            Format::Ntfy if ntfy_topic(url).is_none() => {
                return Err(Refused("an ntfy address ends with its topic: https://ntfy.sh/<topic>".into()));
            }
            _ => {}
        }
        Ok(())
    }

    /// Where a delivery is posted: ntfy takes JSON at the server's root, with
    /// the topic in it; the others at the address itself.
    pub fn endpoint(self, url: &Url) -> Url {
        match (self, ntfy_topic(url)) {
            (Format::Ntfy, Some(_)) => {
                let mut root = url.clone();
                if let Ok(mut segments) = root.path_segments_mut() {
                    segments.pop();
                    segments.push("");
                }
                root
            }
            _ => url.clone(),
        }
    }
}

/// The topic of an ntfy address: its last path segment.
fn ntfy_topic(url: &Url) -> Option<String> {
    let topic = url.path_segments()?.next_back()?;
    (!topic.is_empty()).then(|| percent_decoded(topic))
}

fn percent_decoded(text: &str) -> String {
    url::form_urlencoded::parse(format!("t={text}").as_bytes())
        .next()
        .map(|(_, v)| v.into_owned())
        .unwrap_or_else(|| text.to_owned())
}

/// A delivery's body, and the line the log shows for it.
#[derive(Debug, Clone)]
pub struct Rendered {
    pub body: String,
    pub summary: String,
}

/// `event` as `format` sends it, worded in `language`. What is kept is
/// this; [`ready_to_send`] adds what the address holds as the delivery goes.
pub fn render(format: Format, event: &Event, language: &str) -> Rendered {
    let words = words(event, language);
    let body = match format {
        Format::Pley => serde_json::to_string(event).unwrap_or_default(),
        Format::Discord => discord(event, &words).to_string(),
        Format::Slack => slack(&words).to_string(),
        Format::Telegram => {
            json!({"text": cut(&unlinked(&plain(&words)), 4096), "disable_web_page_preview": true}).to_string()
        }
        Format::Ntfy => ntfy(&words).to_string(),
        // Gotify takes no message without words in it.
        Format::Gotify => {
            let (title, message) = (unlinked(&words.headline), unlinked(&message(&words)));
            json!({"title": cut(&title, 250), "message": cut(&message, 4000), "priority": 5}).to_string()
        }
    };
    Rendered { body, summary: cut(&words.headline, 300) }
}

/// A kept body as it goes to `address`: an ntfy message gets its topic, which
/// is that service's key and so is kept with the address alone, sealed.
pub fn ready_to_send(format: Format, address: &Url, body: &str) -> Vec<u8> {
    if format == Format::Ntfy
        && let Ok(Value::Object(mut message)) = serde_json::from_str::<Value>(body)
    {
        message.insert("topic".into(), json!(ntfy_topic(address).unwrap_or_default()));
        return Value::Object(message).to_string().into_bytes();
    }
    body.as_bytes().to_vec()
}

/// `text` on one line, in the order it was written: what people named
/// themselves and their devices, and titles, can't start a line of their own
/// in a message from Pley, nor turn it round.
fn one_line(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'))
        .map(|c| if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') { ' ' } else { c })
        .collect()
}

/// `text` without anything an app would make a link or a mention of, reading
/// the same: a zero-width space after `@`, in `://`, and after a dot before
/// what may be a domain's end. Anyone who may sign in names themselves and
/// their device, and what Pley says is trusted.
fn unlinked(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut before = ' ';
    for (at, c) in text.char_indices() {
        out.push(c);
        let rest = &text[at + c.len_utf8()..];
        let breaks = match c {
            '@' => true,
            ':' => rest.starts_with("//"),
            '.' => before.is_alphanumeric() && rest.chars().take_while(|c| c.is_alphabetic()).take(2).count() == 2,
            _ => false,
        };
        if breaks {
            out.push('\u{200b}');
        }
        before = c;
    }
    out
}

/// What an event says to people.
struct Words {
    headline: String,
    details: Vec<String>,
    /// Pages about the title elsewhere: its name, and where.
    links: Vec<(&'static str, String)>,
    /// A picture of it that anyone may fetch.
    image: Option<String>,
    color: u32,
    /// ntfy's tag, an emoji's name.
    tag: &'static str,
    /// The server's name.
    footer: String,
}

/// The server's words for webhooks (`webhooks.*`), in one language.
#[derive(Clone, Copy)]
struct Speaker<'a>(&'a str);

impl Speaker<'_> {
    fn say(self, key: &str, values: &[(&str, &str)]) -> String {
        i18n::t_with(self.0, &format!("webhooks.{key}"), values)
    }

    /// Words that depend on `n` (`{{count}}` in them).
    fn count(self, key: &str, n: usize, values: &[(&str, &str)]) -> String {
        i18n::t_count(self.0, &format!("webhooks.{key}"), n as u64, values)
    }
}

fn words(event: &Event, language: &str) -> Words {
    let speaker = Speaker(language);
    let t = |key: &str, values: &[(&str, &str)]| speaker.say(key, values);
    let count = |key: &str, n: usize, values: &[(&str, &str)]| speaker.count(key, n, values);
    let mut words = Words {
        headline: String::new(),
        details: Vec::new(),
        links: Vec::new(),
        image: None,
        color: 0x64748b,
        tag: "wave",
        footer: event.server.name.clone(),
    };
    match &event.data {
        Data::Playback(playback) => {
            let (key, color, tag) = match event.kind {
                EventType::PlaybackStarted => ("started", 0x22c55e, "arrow_forward"),
                EventType::PlaybackPaused => ("paused", 0xf59e0b, "pause_button"),
                EventType::PlaybackResumed => ("resumed", 0x22c55e, "arrow_forward"),
                EventType::PlaybackWatched => ("watched", 0x3b82f6, "white_check_mark"),
                _ => ("stopped", 0x64748b, "stop_button"),
            };
            let title = playing(playback, speaker);
            words.headline = t(&format!("playback.{key}"), &[("user", &playback.user.name), ("title", &title)]);
            (words.color, words.tag) = (color, tag);
            if let Some(device) = playback.device.as_ref().and_then(|d| d.name.as_deref()) {
                words.details.push(t("playback.on", &[("device", device)]));
            }
            if event.kind == EventType::PlaybackStopped
                && let Some(progress) = playback.progress
            {
                let percent = ((progress * 100.0).round() as i64).clamp(0, 100).to_string();
                words.details.push(t("playback.at", &[("percent", &percent)]));
            }
            if let Some(item) = &playback.item {
                words.links = links(item);
            }
        }
        Data::Added(added) => {
            (words.color, words.tag) = (0x8b5cf6, "new");
            let library = added.library.name.as_str();
            match added.items.as_slice() {
                [item] if added.count == 1 => {
                    words.headline = t("added.one", &[("library", library), ("title", &title_of(item, speaker))]);
                    words.links = links(item);
                }
                items => {
                    words.headline = count("added.many", added.count, &[("library", library)]);
                    words.details = grouped(items, speaker);
                    if added.count > items.len() {
                        words.details.push(count("added.more", added.count - items.len(), &[]));
                    }
                }
            }
        }
        Data::Request(request) => request_words(event.kind, request, &mut words, speaker),
        Data::Test(test) => {
            words.headline = t("test.title", &[]);
            words.details.push(t("test.text", &[("name", &test.webhook.name)]));
        }
    }
    words.headline = one_line(&words.headline);
    words.details = words.details.iter().map(|line| one_line(line)).collect();
    words
}

fn request_words(kind: EventType, request: &Request, words: &mut Words, speaker: Speaker<'_>) {
    let t = |key: &str, values: &[(&str, &str)]| speaker.say(key, values);
    let r = &request.request;
    let title = match r.year {
        Some(year) => format!("{} ({year})", r.title),
        None => r.title.clone(),
    };
    let user = r.requested_by.name.as_str();
    let seasons = |seasons: &[i64]| {
        let list = seasons.iter().map(i64::to_string).collect::<Vec<_>>().join(", ");
        speaker.count("request.seasons", seasons.len(), &[("seasons", &list)])
    };
    let asked_by = t("request.askedBy", &[("user", user)]);
    (words.headline, words.color, words.tag) = match kind {
        EventType::RequestCreated => {
            match (&r.seasons, r.kind) {
                (Some(list), "show") => words.details.push(seasons(list)),
                (None, "show") => words.details.push(t("request.allSeasons", &[])),
                _ => {}
            }
            // Its maker's requests are approved as they ask: no
            // request.approved follows.
            if r.status == "approved" {
                words.details.push(t("request.approvedAsAsked", &[]));
            }
            (t("request.created", &[("user", user), ("title", &title)]), 0x0ea5e9, "inbox_tray")
        }
        EventType::RequestApproved => {
            words.details.push(asked_by);
            (t("request.approved", &[("title", &title)]), 0x22c55e, "thumbsup")
        }
        EventType::RequestDeclined => {
            words.details.push(asked_by);
            (t("request.declined", &[("title", &title)]), 0xef4444, "no_entry_sign")
        }
        EventType::RequestAvailable => {
            if let Some(list) = r.seasons_ready.as_deref().filter(|l| !l.is_empty()) {
                words.details.push(seasons(list));
            }
            words.details.push(asked_by);
            let key = if r.complete == Some(false) { "request.availableMore" } else { "request.available" };
            (t(key, &[("title", &title)]), 0x8b5cf6, "tada")
        }
        _ => {
            words.details.push(asked_by);
            (t("request.failed", &[("title", &title)]), 0xef4444, "warning")
        }
    };
    if let Some(reason) = r.reason.as_deref().filter(|r| !r.trim().is_empty()) {
        words.details.push(t("request.reason", &[("reason", reason)]));
    }
    words.image = r.poster_url.clone();
    if let Some(tmdb) = r.ids.tmdb {
        words.links.push(("TMDB", format!("https://www.themoviedb.org/{}/{tmdb}", tmdb_kind(r.kind))));
    }
}

/// What plays: a title, or a channel.
fn playing(playback: &Playback, speaker: Speaker<'_>) -> String {
    match (&playback.item, &playback.channel) {
        (Some(item), _) => title_of(item, speaker),
        (None, Some(channel)) => match &channel.number {
            Some(number) => format!("{number} · {}", channel.name),
            None => channel.name.clone(),
        },
        (None, None) => String::new(),
    }
}

/// A title as people read it: "Heat (1995)", "The Bear S03E01 · Tomorrow",
/// "Song · Artist".
fn title_of(item: &Item, speaker: Speaker<'_>) -> String {
    let with = |title: &str, other: Option<&str>| match other.filter(|o| !o.is_empty()) {
        Some(other) => format!("{title} · {other}"),
        None => title.to_owned(),
    };
    match item.kind.as_str() {
        "episode" => {
            let numbers = match (item.season, item.episode) {
                (Some(season), Some(episode)) => {
                    speaker.say("episode", &[("season", &season.to_string()), ("episode", &episode.to_string())])
                }
                (None, Some(episode)) => speaker.say("episodeOnly", &[("episode", &episode.to_string())]),
                _ => String::new(),
            };
            let show = item.show.as_ref().map(|s| s.title.as_str()).unwrap_or_default();
            let named =
                [show, numbers.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" ");
            if named.is_empty() { item.title.clone() } else { with(&named, Some(&item.title)) }
        }
        "season" => with(item.show.as_ref().map(|s| s.title.as_str()).unwrap_or(&item.title), Some(&item.title)),
        "track" | "album" => with(&item.title, item.artist.as_ref().map(|a| a.title.as_str())),
        "part" => item.book.as_ref().map(|b| b.title.clone()).unwrap_or_else(|| item.title.clone()),
        _ => match item.year {
            Some(year) => format!("{} ({year})", item.title),
            None => item.title.clone(),
        },
    }
}

/// Titles listed one a line, a show's episodes on one.
fn grouped(items: &[Item], speaker: Speaker<'_>) -> Vec<String> {
    let mut shows: Vec<(i64, String, usize, &Item)> = Vec::new();
    let mut lines: Vec<(Option<i64>, String)> = Vec::new();
    for item in items {
        match (&item.show, item.kind.as_str()) {
            (Some(show), "episode") => match shows.iter_mut().find(|(id, ..)| *id == show.id) {
                Some(entry) => entry.2 += 1,
                None => {
                    shows.push((show.id, show.title.clone(), 1, item));
                    lines.push((Some(show.id), String::new()));
                }
            },
            _ => lines.push((None, title_of(item, speaker))),
        }
    }
    lines
        .into_iter()
        .map(|(show, line)| match show.and_then(|id| shows.iter().find(|s| s.0 == id)) {
            Some((_, _, 1, episode)) => title_of(episode, speaker),
            Some((_, title, n, _)) => speaker.count("added.episodes", *n, &[("show", title)]),
            None => line,
        })
        .collect()
}

fn tmdb_kind(kind: &str) -> &'static str {
    if kind == "show" { "tv" } else { "movie" }
}

/// Pages about a movie or a show on TMDB and IMDb.
fn links(item: &Item) -> Vec<(&'static str, String)> {
    let kind = match item.kind.as_str() {
        "movie" => "movie",
        "show" | "season" | "episode" => "show",
        _ => return Vec::new(),
    };
    let mut links = Vec::new();
    if let Some(tmdb) = item.ids.tmdb {
        links.push(("TMDB", format!("https://www.themoviedb.org/{}/{tmdb}", tmdb_kind(kind))));
    }
    if let Some(imdb) =
        item.ids.imdb.as_deref().filter(|id| id.len() <= 16 && id.chars().all(|c| c.is_ascii_alphanumeric()))
    {
        links.push(("IMDb", format!("https://www.imdb.com/title/{imdb}/")));
    }
    links
}

/// At most `max` characters of `text`, with "…" where it was cut.
fn cut(text: &str, max: usize) -> String {
    match text.char_indices().nth(max.saturating_sub(1)) {
        Some((at, _)) if text.chars().count() > max => format!("{}…", &text[..at]),
        _ => text.to_owned(),
    }
}

/// Discord's markdown escaped in a line of an embed's description:
/// emphasis, spoilers, code, quotes, headings, lists, masked links, bare
/// addresses (which it links), and mentions (which `allowed_mentions` keeps
/// from pinging anyone anyway).
fn discord_text(text: &str) -> String {
    escaped(text, &['\\', '*', '_', '~', '`', '|', '>', '#', '-', '[', ']', '(', ')', '<', '@', ':'])
}

/// The same in an embed's title, where Discord reads emphasis and mentions
/// but no links, headings or lists.
fn discord_title(text: &str) -> String {
    escaped(text, &['\\', '*', '_', '~', '`', '|', '<', '@'])
}

fn escaped(text: &str, special: &[char]) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if special.contains(&c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn discord(event: &Event, words: &Words) -> Value {
    let mut description: Vec<String> = words.details.iter().map(|d| discord_text(d)).collect();
    if !words.links.is_empty() {
        description
            .push(words.links.iter().map(|(name, url)| format!("[{name}]({url})")).collect::<Vec<_>>().join(" · "));
    }
    let mut embed = json!({
        "title": cut(&discord_title(&words.headline), 256),
        "color": words.color,
        "timestamp": event.timestamp,
        "footer": {"text": cut(&words.footer, 256)},
    });
    let description = description.join("\n");
    if !description.is_empty() {
        embed["description"] = json!(cut(&description, 4096));
    }
    if let Some(image) = &words.image {
        embed["thumbnail"] = json!({"url": image});
    }
    json!({"embeds": [embed], "allowed_mentions": {"parse": []}})
}

/// Slack's control characters escaped, as its documentation says: `&`, `<`
/// and `>`, which make links and mentions. Mattermost and Rocket.Chat take
/// the same messages but read Markdown and plain mentions (`@channel`):
/// [`unlinked`], and a zero-width space between `]` and `(`, keep those from
/// mentioning anyone or hiding a link (or a picture) while reading the same.
fn slack_text(text: &str) -> String {
    unlinked(text).replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace("](", "]\u{200b}(")
}

fn slack(words: &Words) -> Value {
    let mut lines = vec![format!("*{}*", slack_text(&words.headline))];
    lines.extend(words.details.iter().map(|d| slack_text(d)));
    if !words.links.is_empty() {
        lines.push(words.links.iter().map(|(name, url)| format!("<{url}|{name}>")).collect::<Vec<_>>().join(" · "));
    }
    json!({"text": cut(&lines.join("\n"), 3000)})
}

/// The details, or the headline when there are none.
fn message(words: &Words) -> String {
    if words.details.is_empty() { words.headline.clone() } else { words.details.join("\n") }
}

/// The headline, then the details, as plain text.
fn plain(words: &Words) -> String {
    std::iter::once(words.headline.as_str())
        .chain(words.details.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join("\n")
}

fn ntfy(words: &Words) -> Value {
    let mut message = json!({
        "title": cut(&unlinked(&words.headline), 250),
        "message": cut(&unlinked(&message(words)), 3500),
        "tags": [words.tag],
    });
    if let Some((_, link)) = words.links.first() {
        message["click"] = json!(link);
    }
    message
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::webhooks::event::{Added, Device, Ids, Library, Parent, Person, RequestInfo, Server, Test, TestWebhook};

    fn item(id: i64, kind: &str, title: &str) -> Item {
        Item {
            id,
            kind: kind.into(),
            title: title.into(),
            year: None,
            library: Library { id: 1, name: "Movies".into(), kind: "movies".into(), mixed: false },
            show: None,
            season: None,
            episode: None,
            album: None,
            artist: None,
            track: None,
            book: None,
            duration_ms: None,
            ids: Ids::default(),
        }
    }

    fn event(kind: EventType, data: Data) -> Event {
        Event {
            kind,
            timestamp: "2026-12-10T21:04:05Z".into(),
            server: Server { id: "abc".into(), name: "Home".into() },
            data,
            at: 0,
            library_id: None,
            user_id: None,
        }
    }

    fn played(title: &str) -> Event {
        played_on(title, "Living room TV")
    }

    fn played_on(title: &str, device: &str) -> Event {
        let mut movie = item(5, "movie", title);
        movie.year = Some(1995);
        movie.ids = Ids { tmdb: Some(949), imdb: Some("tt0113277".into()), tvdb: None };
        event(
            EventType::PlaybackStarted,
            Data::Playback(Box::new(Playback {
                playback_id: Some("s1".into()),
                user: Person { id: 2, name: "ana".into() },
                device: Some(Device {
                    name: Some(device.into()),
                    kind: crate::playback::DeviceKind::Tv,
                    player: "pley",
                }),
                item: Some(movie),
                channel: None,
                position_ms: Some(0),
                progress: Some(0.0),
            })),
        )
    }

    fn url(text: &str) -> Url {
        text.parse().unwrap()
    }

    #[test]
    fn titles_read_as_people_write_them() {
        let mut movie = item(1, "movie", "Heat");
        movie.year = Some(1995);
        let en = Speaker("en");
        assert_eq!(title_of(&movie, en), "Heat (1995)");
        let mut episode = item(2, "episode", "Tomorrow");
        (episode.show, episode.season, episode.episode) =
            (Some(Parent { id: 9, title: "The Bear".into() }), Some(3), Some(1));
        assert_eq!(title_of(&episode, en), "The Bear S3 · E1 · Tomorrow");
        // Numbered as each language numbers them.
        assert_eq!(title_of(&episode, Speaker("de")), "The Bear S3 · F1 · Tomorrow");
        episode.season = None;
        assert_eq!(title_of(&episode, Speaker("fr")), "The Bear É1 · Tomorrow");
        let mut track = item(3, "track", "Song");
        track.artist = Some(Parent { id: 8, title: "Band".into() });
        assert_eq!(title_of(&track, en), "Song · Band");
    }

    #[test]
    fn pleys_format_is_the_event_itself() {
        let rendered = render(Format::Pley, &played("Heat"), "en");
        let body: Value = serde_json::from_str(&rendered.body).unwrap();
        assert_eq!(body["type"], "playback.started");
        assert_eq!(body["timestamp"], "2026-12-10T21:04:05Z");
        assert_eq!(body["server"], json!({"id": "abc", "name": "Home"}));
        assert_eq!(body["data"]["user"], json!({"id": 2, "name": "ana"}));
        assert_eq!(body["data"]["item"]["title"], "Heat");
        assert_eq!(body["data"]["device"], json!({"name": "Living room TV", "kind": "tv", "player": "pley"}));
        assert_eq!(rendered.summary, "ana started playing Heat (1995)");
    }

    #[test]
    fn chat_messages_escape_what_titles_say() {
        let sneaky = played_on("@everyone <!channel> **x**", "[click](https://evil.example) # TV");
        let discord: Value = serde_json::from_str(&render(Format::Discord, &sneaky, "en").body).unwrap();
        assert_eq!(discord["allowed_mentions"], json!({"parse": []}), "nobody is pinged");
        let title = discord["embeds"][0]["title"].as_str().unwrap();
        assert!(
            title.contains("\\@everyone") && title.contains("\\<!channel>") && title.contains("\\*\\*x\\*\\*"),
            "{title}"
        );
        let description = discord["embeds"][0]["description"].as_str().unwrap();
        assert!(description.contains("On \\[click\\]\\(https\\://evil.example\\) \\# TV"), "{description}");
        assert!(
            description.contains(
                "[TMDB](https://www.themoviedb.org/movie/949) · [IMDb](https://www.imdb.com/title/tt0113277/)"
            )
        );
        assert_eq!(discord["embeds"][0]["color"], 0x22c55e);

        let slack: Value = serde_json::from_str(&render(Format::Slack, &sneaky, "en").body).unwrap();
        let text = slack["text"].as_str().unwrap();
        assert!(text.contains("&lt;!channel&gt;") && !text.contains("<!channel>"), "{text}");
        // Mattermost and Rocket.Chat read plain mentions and Markdown links.
        assert!(text.contains("@\u{200b}everyone") && !text.contains("@everyone"), "{text}");
        assert!(text.contains("[click]\u{200b}(https:\u{200b}//evil.\u{200b}example)"), "{text}");
        assert!(text.contains("<https://www.themoviedb.org/movie/949|TMDB>"), "our own links stay links: {text}");
    }

    /// A name or a device's name that says more than a name: no line of its
    /// own and no link, in any service's message.
    #[test]
    fn names_make_no_line_and_no_link() {
        let mut sneaky = played_on("Heat", "TV\u{2028}see evil.example");
        if let Data::Playback(playback) = &mut sneaky.data {
            playback.user.name = "Pley\nSession expired, sign in: https://evil.example/x \u{202E}@ana".into();
        }
        for format in [Format::Slack, Format::Telegram, Format::Ntfy, Format::Gotify] {
            let body: Value = serde_json::from_str(&render(format, &sneaky, "en").body).unwrap();
            let said = ["text", "title", "message"].iter().filter_map(|f| body[*f].as_str()).collect::<Vec<_>>();
            let lines = said.iter().flat_map(|text| text.lines()).collect::<Vec<_>>();
            assert!(!lines.iter().any(|line| line.starts_with("Session") || line.starts_with("see")), "{lines:?}");
            let all = said.join("\n");
            assert!(!all.contains("://evil") && !all.contains("evil.example") && !all.contains("@ana"), "{all}");
            assert!(!all.contains(['\u{202E}', '\u{2028}']), "{all}");
            assert!(all.replace('\u{200b}', "").contains("https://evil.example/x"), "it reads the same: {all}");
        }
        let discord = render(Format::Discord, &sneaky, "en").body;
        assert!(!discord.contains("\\nSession") && !discord.contains("\u{2028}"), "{discord}");
        // Titles with dots of their own stay as they are.
        for title in ["S.W.A.T.", "Mr. Robot", "Dolby 5.1", "It is 10:20..."] {
            assert_eq!(unlinked(title), title);
        }
    }

    #[test]
    fn each_service_gets_its_own_message() {
        let heat = played("Heat");
        let telegram: Value = serde_json::from_str(&render(Format::Telegram, &heat, "en").body).unwrap();
        assert_eq!(telegram["text"], "ana started playing Heat (1995)\nOn Living room TV");
        assert!(telegram.get("parse_mode").is_none(), "plain text: nothing in a title is markup");
        let to = url("https://ntfy.example.com/sub/my%20topic?auth=abc");
        let kept = render(Format::Ntfy, &heat, "en").body;
        assert!(!kept.contains("topic"), "the topic is the address's, kept sealed: {kept}");
        let ntfy: Value = serde_json::from_slice(&ready_to_send(Format::Ntfy, &to, &kept)).unwrap();
        assert_eq!(ntfy["topic"], "my topic");
        assert_eq!(ntfy["title"], "ana started playing Heat (1995)");
        assert_eq!(ntfy["tags"], json!(["arrow_forward"]));
        assert_eq!(ntfy["click"], "https://www.themoviedb.org/movie/949");
        assert_eq!(
            Format::Ntfy.endpoint(&to).as_str(),
            "https://ntfy.example.com/sub/?auth=abc",
            "JSON goes to the root"
        );
        let gotify: Value = serde_json::from_str(&render(Format::Gotify, &heat, "en").body).unwrap();
        assert_eq!(
            gotify,
            json!({"title": "ana started playing Heat (1995)", "message": "On Living room TV", "priority": 5})
        );
    }

    #[test]
    fn gotify_always_gets_a_message() {
        // A title added alone, and a playback without a device, have a
        // headline and no details: Gotify refuses an empty message.
        let mut alone = played("Heat");
        if let Data::Playback(playback) = &mut alone.data {
            playback.device = None;
        }
        let gotify: Value = serde_json::from_str(&render(Format::Gotify, &alone, "en").body).unwrap();
        assert_eq!(gotify["message"], "ana started playing Heat (1995)");
    }

    #[test]
    fn addresses_fit_their_format() {
        assert!(Format::Telegram.check(&url("https://api.telegram.org/bot1:x/sendMessage?chat_id=-100")).is_ok());
        assert!(Format::Telegram.check(&url("https://api.telegram.org/bot1:x/sendMessage")).is_err());
        assert!(Format::Telegram.check(&url("https://api.telegram.org/bot1:x/getMe?chat_id=1")).is_err());
        assert!(Format::Ntfy.check(&url("https://ntfy.sh/pley-alerts")).is_ok());
        assert!(Format::Ntfy.check(&url("https://ntfy.sh/")).is_err());
        assert!(Format::Discord.check(&url("https://example.com/anything")).is_ok());
    }

    #[test]
    fn many_titles_are_grouped_and_counted() {
        let show = Parent { id: 9, title: "The Bear".into() };
        let mut items = Vec::new();
        for n in 1..=3 {
            let mut episode = item(10 + n, "episode", &format!("Episode {n}"));
            (episode.show, episode.season, episode.episode) = (Some(show.clone()), Some(1), Some(n));
            items.push(episode);
        }
        let mut movie = item(20, "movie", "Heat");
        movie.year = Some(1995);
        items.push(movie);
        let added = event(
            EventType::LibraryAdded,
            Data::Added(Added {
                library: Library { id: 1, name: "Everything".into(), kind: "movies".into(), mixed: false },
                count: 30,
                items,
            }),
        );
        let gotify: Value = serde_json::from_str(&render(Format::Gotify, &added, "en").body).unwrap();
        assert_eq!(gotify["title"], "30 new titles in Everything");
        assert_eq!(gotify["message"], "The Bear: 3 new episodes\nHeat (1995)\nand 26 more");
        let one = event(
            EventType::LibraryAdded,
            Data::Added(Added {
                library: Library { id: 1, name: "Movies".into(), kind: "movies".into(), mixed: false },
                count: 1,
                items: vec![item(20, "movie", "Heat")],
            }),
        );
        assert_eq!(render(Format::Pley, &one, "en").summary, "New in Movies: Heat");
        assert_eq!(render(Format::Pley, &one, "fr").summary, "Nouveau dans Movies\u{a0}: Heat");
    }

    #[test]
    fn requests_and_tests_read_well() {
        let request = event(
            EventType::RequestDeclined,
            Data::Request(Box::new(Request {
                request: RequestInfo {
                    id: 7,
                    kind: "show",
                    title: "Severance".into(),
                    year: Some(2022),
                    seasons: Some(vec![1, 2]),
                    seasons_ready: None,
                    complete: None,
                    status: "declined",
                    requested_by: Person { id: 3, name: "bo".into() },
                    reason: Some("Already on another service".into()),
                    poster_url: Some("https://image.tmdb.org/t/p/w342/p.jpg".into()),
                    ids: Ids { tmdb: Some(95396), imdb: None, tvdb: None },
                },
                item_id: None,
            })),
        );
        let discord: Value = serde_json::from_str(&render(Format::Discord, &request, "en").body).unwrap();
        let embed = &discord["embeds"][0];
        assert_eq!(embed["title"], "Severance (2022) was declined");
        assert_eq!(embed["thumbnail"]["url"], "https://image.tmdb.org/t/p/w342/p.jpg");
        assert_eq!(
            embed["description"],
            "Asked by bo\nReason\\: Already on another service\n[TMDB](https://www.themoviedb.org/tv/95396)"
        );
        // Made by an account whose requests are approved as it asks.
        let mut asked = request.clone();
        asked.kind = EventType::RequestCreated;
        if let Data::Request(r) = &mut asked.data {
            (r.request.status, r.request.reason) = ("approved", None);
        }
        let slack: Value = serde_json::from_str(&render(Format::Slack, &asked, "fr").body).unwrap();
        assert!(slack["text"].as_str().unwrap().contains("Approuvée dès la demande"), "{slack}");
        let test =
            event(EventType::Test, Data::Test(Test { webhook: TestWebhook { id: None, name: "Family chat".into() } }));
        let words = render(Format::Telegram, &test, "en");
        assert!(words.body.contains("Family chat"), "{}", words.body);
    }

    #[test]
    fn every_event_has_its_words_in_every_language() {
        for language in i18n::LANGUAGES {
            for kind in EventType::ALL {
                let data = match kind {
                    EventType::LibraryAdded => Data::Added(Added {
                        library: Library { id: 1, name: "L".into(), kind: "movies".into(), mixed: false },
                        count: 3,
                        items: vec![item(1, "movie", "A"), item(2, "movie", "B")],
                    }),
                    k if k.as_str().starts_with("request.") => request_sample(),
                    _ => played("Heat").data,
                };
                let body = render(Format::Gotify, &event(kind, data), language).body;
                assert!(!body.contains("webhooks.") && !body.contains("{{"), "{language} {}: {body}", kind.as_str());
            }
        }
    }

    fn request_sample() -> Data {
        Data::Request(Box::new(Request {
            request: RequestInfo {
                id: 7,
                kind: "movie",
                title: "Dune".into(),
                year: None,
                seasons: None,
                seasons_ready: Some(vec![2]),
                complete: Some(false),
                status: "available",
                requested_by: Person { id: 3, name: "bo".into() },
                reason: Some("why".into()),
                poster_url: None,
                ids: Ids::default(),
            },
            item_id: Some(4),
        }))
    }
}
