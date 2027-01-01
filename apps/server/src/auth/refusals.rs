//! The log's lines about requests the compatibility APIs refuse (`401`,
//! `403`): without them, someone connecting a tool has only its own word
//! that something failed. A line has what was asked for, from where, and
//! which token it came with, by its name; never the token, nor the query it
//! may be in.
//!
//! Lines are `info`. Anyone can send a bad token and some apps ask for what
//! they may not have at every start, so a refusal is no sign of something
//! wrong with the server, and the report people share has the log's warnings
//! and errors, where a token's name has no place.
//!
//! They are limited too ([`Refusals`]), so that nobody can fill the log.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::{MatchedPath, Request, State};
use axum::http::{Extensions, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::Response;
use parking_lot::Mutex;

use super::compatibility::{self, Origins, Scopes};
use super::{AuthService, hash_token, source_ip_of};
use crate::state::AppState;
use crate::util::now;

/// How long the same refusal, and a group whose lines are used up
/// ([`Group`]), stays out of the log.
const WINDOW: Duration = Duration::from_secs(60 * 60);
/// The longest path and method a line has, in characters.
const MAX_PATH: usize = 200;
const MAX_METHOD: usize = 16;
/// The longest part of a path written as it came. What a path holds on these
/// APIs is shorter (ids of 32 characters, 36 with dashes), and a token is
/// longer.
const MAX_SEGMENT: usize = 40;
/// The lines one token, or one address without one, gets in a [`WINDOW`]:
/// enough for a tool whose every request is refused to show what it asks
/// for, and too few to use up its [`Group`]'s.
const EACH: usize = 10;

// ------------------------------------------------------------------ what a request came with

/// The token a request came with, as its sign-in found it. Never the token
/// itself.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Sent {
    Nothing,
    /// A token where the API doesn't look for one.
    Elsewhere,
    /// A token, but not one for other apps.
    Another,
    /// One for other apps, by its SHA-256.
    Hash(String),
    /// A token of this server's, by its id.
    Token(i64),
}

/// In each request's extensions: filled by the sign-in, read by [`log`] when
/// the request is refused.
#[derive(Default)]
struct Slot(Mutex<Option<Sent>>);

fn note(extensions: &Extensions, sent: Sent) {
    if let Some(slot) = extensions.get::<Arc<Slot>>() {
        *slot.0.lock() = Some(sent);
    }
}

/// The request came with `token`, or without any, which is yet to be
/// checked.
pub(crate) fn sent(extensions: &Extensions, token: Option<&str>) {
    note(
        extensions,
        match token {
            None => Sent::Nothing,
            Some(token) if token.starts_with(compatibility::PREFIX) => Sent::Hash(hash_token(token)),
            Some(_) => Sent::Another,
        },
    );
}

/// The request came with a token the API doesn't read where it is.
pub(crate) fn sent_elsewhere(extensions: &Extensions) {
    note(extensions, Sent::Elsewhere);
}

/// The request came with the token `id`, or something that stands for it.
pub(crate) fn sent_token(extensions: &Extensions, id: i64) {
    note(extensions, Sent::Token(id));
}

/// The address a request was sent to, in the extensions of one whose path
/// was rewritten for routing.
#[derive(Clone)]
pub(crate) struct AsSent(pub Uri);

/// Why a request was refused, in the extensions of an answer that knows
/// better than its status.
#[derive(Clone, Copy)]
pub(crate) struct Why(pub &'static str);

pub(crate) const NEEDS_MANAGE: Why = Why("this needs manage");

// ------------------------------------------------------------------ the limits

/// Whose refusals share a number of lines an hour, so that what strangers
/// send never keeps one's own tools out of the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Group {
    /// Of this server's tokens.
    Tokens,
    /// Without one, from this computer or its network.
    Near,
    /// Without one, from the internet.
    Far,
}

impl Group {
    /// The lines it gets in a [`WINDOW`].
    fn lines(self) -> u32 {
        match self {
            Group::Tokens => 60,
            Group::Near | Group::Far => 30,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Group::Tokens => "of known tokens",
            Group::Near => "without a known token from the local network",
            Group::Far => "without a known token from the internet",
        }
    }
}

/// What makes two refusals the same.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Refusal {
    api: &'static str,
    /// The token's id, when it is this server's.
    token: Option<i64>,
    /// The address, or the network of an IPv6 one.
    from: Option<IpAddr>,
    method: String,
    /// The route rather than the path: an app asks for the same thing of
    /// each title.
    route: String,
    status: StatusCode,
    /// What [`why`] says: someone who puts one thing right sees the next.
    why: String,
}

impl Refusal {
    /// Whether both came with the same token, or without one from the same
    /// address.
    fn same_sender(&self, other: &Refusal) -> bool {
        self.token == other.token && (self.token.is_some() || self.from == other.from)
    }
}

/// What to write about a refusal.
#[derive(Debug, PartialEq, Eq)]
enum Say {
    Nothing,
    /// That it happened.
    It,
    /// That its group's lines are used up.
    NoMore,
}

/// The refusals logged lately: each once in a [`WINDOW`], [`EACH`] of one
/// sender, and no more than its [`Group`]'s lines. Only logged ones are
/// kept, so those limits are this one's too.
#[derive(Default)]
pub struct Refusals(Mutex<Logged>);

#[derive(Default)]
struct Logged {
    seen: HashMap<Refusal, Instant>,
    /// When each group's window began, and its lines since.
    groups: [Option<(Instant, u32)>; 3],
}

impl Refusals {
    fn say(&self, refusal: Refusal, group: Group, now: Instant) -> Say {
        let mut logged = self.0.lock();
        let lately = |at: Instant| now.saturating_duration_since(at) < WINDOW;
        if logged.seen.get(&refusal).is_some_and(|at| lately(*at))
            || logged.seen.iter().filter(|(seen, at)| lately(**at) && seen.same_sender(&refusal)).count() >= EACH
        {
            return Say::Nothing;
        }
        let (since, lines) = logged.groups[group as usize].filter(|(since, _)| lately(*since)).unwrap_or((now, 0));
        // One past the last says that there are no more.
        logged.groups[group as usize] = Some((since, (lines + 1).min(group.lines() + 1)));
        if lines >= group.lines() {
            return if lines == group.lines() { Say::NoMore } else { Say::Nothing };
        }
        logged.seen.retain(|_, at| lately(*at));
        logged.seen.insert(refusal, now);
        Say::It
    }
}

// ------------------------------------------------------------------ the line

/// A token of this server's that a refused request came with.
struct Known {
    id: i64,
    name: String,
    /// What it allows now, as the log names it ("play, activity").
    allows: String,
    /// Why it doesn't work, when it doesn't.
    fault: Option<&'static str>,
}

#[derive(sqlx::FromRow)]
struct NamedRow {
    name: String,
    #[sqlx(flatten)]
    token: super::CompatibilityRow,
}

/// The token a request from `from` came with, if it is this server's.
async fn known(auth: &AuthService, sent: &Sent, from: Option<IpAddr>) -> sqlx::Result<Option<Known>> {
    let column = match sent {
        Sent::Nothing | Sent::Elsewhere | Sent::Another => return Ok(None),
        Sent::Hash(_) => "t.token_hash",
        Sent::Token(_) => "t.id",
    };
    let sql = format!(
        "SELECT t.name, {} FROM compatibility_tokens t JOIN users u ON u.id = t.user_id WHERE {column} = ?",
        super::compatibility_columns()
    );
    let query = sqlx::query_as::<_, NamedRow>(sqlx::AssertSqlSafe(sql));
    let query = match sent {
        Sent::Hash(hash) => query.bind(hash.clone()),
        Sent::Token(id) => query.bind(*id),
        Sent::Nothing | Sent::Elsewhere | Sent::Another => return Ok(None),
    };
    let Some(NamedRow { name, token }) = query.fetch_optional(&auth.db.read).await? else { return Ok(None) };
    // As `AuthService::compatibility_user_of` refuses them.
    let fault = if token.expires_at <= now() {
        Some("which has ended")
    } else if token.disabled {
        Some("whose account is disabled")
    } else if token.without_two_step && auth.two_step_required() {
        Some("whose account has no two-step sign-in, which this server requires")
    } else if !Origins::from_stored(token.allowed_from.as_deref()).allow(from) {
        Some("which may not be used from there")
    } else {
        None
    };
    // Less what went with the account's role, as `compatibility_allows` has it.
    let scopes = Scopes::from_stored(&token.scope);
    let allows = compatibility::Scope::ALL
        .into_iter()
        .filter(|scope| scopes.contains(*scope) && (token.role_admin || !scope.administrators_only()))
        .map(compatibility::Scope::name)
        .collect::<Vec<_>>()
        .join(", ");
    Ok(Some(Known { id: token.id, name, allows, fault }))
}

/// Logs the requests `api` refuses. A layer of its router, inside which the
/// route is known.
pub(crate) async fn log(
    State((state, api)): State<(AppState, &'static str)>,
    mut request: Request,
    next: Next,
) -> Response {
    let slot = Arc::new(Slot::default());
    request.extensions_mut().insert(slot.clone());
    let from = source_ip_of(request.extensions(), request.headers());
    let route = request.extensions().get::<MatchedPath>().cloned();
    let uri = request.extensions().get::<AsSent>().map_or_else(|| request.uri().clone(), |AsSent(uri)| uri.clone());
    let method = request.method().clone();
    let response = next.run(request).await;

    let status = response.status();
    if status != StatusCode::UNAUTHORIZED && status != StatusCode::FORBIDDEN {
        return response;
    }
    let sent = slot.0.lock().clone();
    // Without an answer from the database, nothing is said of the token.
    let (sent, token) = match &sent {
        Some(by) => match known(&state.auth, by, from).await {
            Ok(token) => (sent, token),
            Err(_) => (None, None),
        },
        None => (None, None),
    };
    let group = match (&token, from) {
        (Some(_), _) => Group::Tokens,
        (None, Some(ip)) if !crate::setup::is_local_address(ip) => Group::Far,
        (None, _) => Group::Near,
    };
    let method: String = method.as_str().chars().take(MAX_METHOD).collect();
    let why = why(sent.as_ref(), token.as_ref(), status, response.extensions().get::<Why>().copied());
    let refusal = Refusal {
        api,
        token: token.as_ref().map(|token| token.id),
        from: from.map(crate::accounts::counted_as),
        method: method.clone(),
        route: route.map(|route| route.as_str().to_owned()).unwrap_or_default(),
        status,
        why: why.clone(),
    };
    match state.auth.refusals.say(refusal, group, Instant::now()) {
        Say::Nothing => {}
        Say::NoMore => tracing::info!(
            "the compatibility APIs refuse more requests {} than the log takes: the rest of this hour's are left out",
            group.name()
        ),
        Say::It => {
            let from = from.map_or_else(|| "an unknown address".to_owned(), |ip| ip.to_string());
            tracing::info!(
                "{api}-compatible API refused {method} {} from {from} ({}){why}",
                shown_path(uri.path()),
                status.as_u16()
            );
        }
    }
    response
}

/// The line's end: what the request came with, and what was wrong with it.
fn why(sent: Option<&Sent>, token: Option<&Known>, status: StatusCode, why: Option<Why>) -> String {
    let token = match (sent, token) {
        (_, Some(token)) => {
            // Quoted with what would end the quotes escaped: apps choose the
            // names of the tokens they sign in for.
            let name = crate::oauth::clients::clean_name(&token.name).unwrap_or_default();
            match token.fault {
                Some(fault) => format!("token {name:?}, {fault}"),
                None if status == StatusCode::FORBIDDEN => {
                    format!("token {name:?}, which allows {}", token.allows)
                }
                None => format!("token {name:?}"),
            }
        }
        (Some(Sent::Nothing), None) => "no token".to_owned(),
        (Some(Sent::Elsewhere), None) => "its token isn't where this API looks for one".to_owned(),
        (Some(Sent::Another), None) => "its token isn't one for other apps".to_owned(),
        (Some(Sent::Hash(_) | Sent::Token(_)), None) => "its token is unknown, or was revoked".to_owned(),
        // The sign-in itself, or an endpoint that is closed to everyone.
        (None, None) => String::new(),
    };
    [token.as_str(), why.map_or("", |Why(why)| why)]
        .into_iter()
        .filter(|part| !part.is_empty())
        .enumerate()
        .map(|(at, part)| format!("{}{part}", if at == 0 { ": " } else { "; " }))
        .collect()
}

/// A path as the log has it: without what opens a stream
/// ([`crate::api::loggable_path`]), nor anything that could be a token, which
/// a mistyped address may have before its query (`/Items&api_key=…`), and
/// with no characters that would break or reorder the line.
fn shown_path(path: &str) -> String {
    let path: String = crate::api::loggable_path(path)
        .split('/')
        .map(|part| {
            let keyed = part.len() > MAX_SEGMENT || crate::util::percent_decode(part, false).contains('=');
            if keyed { "…" } else { part }
        })
        .collect::<Vec<_>>()
        .join("/");
    let mut shown =
        path.chars().filter(|c| !c.is_control() && !c.is_whitespace() && !crate::oauth::clients::is_format(*c));
    let mut cut: String = shown.by_ref().take(MAX_PATH).collect();
    if shown.next().is_some() {
        cut.push('…');
    }
    cut
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refusal(route: &str, from: &str) -> Refusal {
        Refusal {
            api: "Plex",
            token: None,
            from: from.parse().ok().map(crate::accounts::counted_as),
            method: "GET".to_owned(),
            route: route.to_owned(),
            status: StatusCode::UNAUTHORIZED,
            why: String::new(),
        }
    }

    #[test]
    fn a_refusal_is_said_once_an_hour() {
        let refusals = Refusals::default();
        let start = Instant::now();
        let say = |refusal, after| refusals.say(refusal, Group::Far, start + Duration::from_secs(after));
        assert_eq!(say(refusal("/hubs", "203.0.113.5"), 0), Say::It);
        assert_eq!(say(refusal("/hubs", "203.0.113.5"), 1), Say::Nothing);
        assert_eq!(say(refusal("/hubs", "203.0.113.5"), 3599), Say::Nothing);
        assert_eq!(say(refusal("/search", "203.0.113.5"), 3599), Say::It, "another route");
        assert_eq!(say(refusal("/hubs", "203.0.113.6"), 3599), Say::It, "another address");
        let put = Refusal { method: "PUT".to_owned(), ..refusal("/hubs", "203.0.113.5") };
        assert_eq!(say(put, 3599), Say::It, "another method");
        let mistyped = Refusal { why: ": its token is unknown".to_owned(), ..refusal("/hubs", "203.0.113.5") };
        assert_eq!(say(mistyped, 3599), Say::It, "another cause");
        assert_eq!(say(refusal("/hubs", "203.0.113.5"), 3600), Say::It, "an hour later");
        // All of an IPv6 network is one guesser's.
        assert_eq!(say(refusal("/hubs", "2001:db8::1"), 3600), Say::It);
        assert_eq!(say(refusal("/hubs", "2001:db8::2"), 3600), Say::Nothing);
    }

    #[test]
    fn strangers_cant_fill_the_log_nor_keep_others_out_of_it() {
        let refusals = Refusals::default();
        let start = Instant::now();
        let mut said = Vec::new();
        for n in 0..5000u32 {
            let from = std::net::Ipv4Addr::from(0x0800_0000 + n).to_string();
            said.push(refusals.say(refusal("/hubs", &from), Group::Far, start));
        }
        assert_eq!(said.iter().filter(|say| **say == Say::It).count(), 30);
        assert_eq!(said.iter().filter(|say| **say == Say::NoMore).count(), 1, "said once");
        assert_eq!(said[30], Say::NoMore);
        assert_eq!(refusals.0.lock().seen.len(), 30, "what isn't logged isn't kept");
        assert_eq!(refusals.say(refusal("/hubs", "192.168.1.4"), Group::Near, start), Say::It);
        assert_eq!(refusals.say(refusal("/hubs", "8.0.0.1"), Group::Tokens, start), Say::Nothing, "the same one");
        assert_eq!(refusals.say(refusal("/hubs", "9.0.0.1"), Group::Tokens, start), Say::It);
        // The next hour has lines of its own, and the last one's are forgotten.
        assert_eq!(refusals.say(refusal("/hubs", "9.9.9.9"), Group::Far, start + WINDOW), Say::It);
        assert_eq!(refusals.0.lock().seen.len(), 1);
    }

    #[test]
    fn one_sender_cant_use_up_its_groups_lines() {
        let refusals = Refusals::default();
        let now = Instant::now();
        let routes = |token: Option<i64>, from: &str, group| {
            (0..100)
                .map(|n| refusals.say(Refusal { token, ..refusal(&format!("/{n}"), from) }, group, now))
                .filter(|say| *say == Say::It)
                .count()
        };
        assert_eq!(routes(Some(1), "192.168.1.4", Group::Tokens), EACH);
        assert_eq!(routes(Some(1), "192.168.1.5", Group::Tokens), 0, "from wherever it is used");
        assert_eq!(routes(Some(2), "192.168.1.4", Group::Tokens), EACH, "another token there");
        assert_eq!(routes(None, "192.168.1.4", Group::Near), EACH);
        assert_eq!(routes(None, "192.168.1.5", Group::Near), EACH);
    }

    #[test]
    fn paths_are_short_and_hold_no_token() {
        assert_eq!(shown_path("/Library/VirtualFolders"), "/Library/VirtualFolders");
        assert_eq!(shown_path("/:/timeline"), "/:/timeline");
        let id = "0123456789abcdef0123456789abcdef";
        assert_eq!(shown_path(&format!("/Items/{id}/Refresh")), format!("/Items/{id}/Refresh"));
        // Where a token may end up: a source's id, a stream's session, an
        // address whose query was never begun.
        assert_eq!(
            shown_path(&format!("/Videos/{id}/{id}{id}/Subtitles/0/x.srt")),
            format!("/Videos/{id}/…/Subtitles/0/x.srt")
        );
        assert_eq!(
            shown_path("/video/:/transcode/universal/session/abc/base/0.ts"),
            "/video/:/transcode/universal/session/…/base/0.ts"
        );
        assert_eq!(shown_path(&format!("/Items/pley_ct_{id}{id}")), "/Items/…");
        let dashed = format!("{id}{id}").split_at(8).0.to_owned() + "-" + &format!("{id}{id}")[8..];
        assert_eq!(shown_path(&format!("/Items/{dashed}")), "/Items/…", "a source's id however it is written");
        assert_eq!(shown_path("/Items/1&api_key=secret"), "/Items/…");
        assert_eq!(shown_path("/Items/1%3Fapi_key%3Dsecret/x"), "/Items/…/x");
        assert_eq!(shown_path("/a\nb\u{202E}c\u{2028}\u{1b}[31m"), "/abc[31m");
        let long = shown_path(&"/abc".repeat(1000));
        assert_eq!(long.chars().count(), MAX_PATH + 1);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn a_tokens_name_stays_in_its_quotes() {
        let known = |name: &str, fault| Known { id: 1, name: name.to_owned(), allows: "play".to_owned(), fault };
        let forged = known("x\" from 10.0.0.1\n\u{202E}", None);
        assert_eq!(
            why(Some(&Sent::Token(1)), Some(&forged), StatusCode::FORBIDDEN, None),
            r#": token "x\" from 10.0.0.1", which allows play"#
        );
        let ended = known("Kometa", Some("which has ended"));
        assert_eq!(
            why(Some(&Sent::Token(1)), Some(&ended), StatusCode::UNAUTHORIZED, None),
            r#": token "Kometa", which has ended"#
        );
        assert_eq!(why(None, None, StatusCode::UNAUTHORIZED, None), "");
    }
}
