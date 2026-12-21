//! Ways to sign in besides a password, and what they share.
//!
//! * **Switches.** Passkeys, the provider and Tailscale are each off until
//!   an administrator turns them on (Settings → Sign-in). Off, a way to
//!   sign in counts for nothing: nobody signs in with it, and what an
//!   account has of it is neither a way in nor a second step
//!   ([`ways_in`], [`has_passkey`]).
//! * **Public addresses.** Passkeys and a provider's sign-in are bound to
//!   an address: a passkey to its host (the WebAuthn RP ID), a provider's
//!   answer to the exact return address registered there. Pley has no fixed
//!   address of its own, and `Host` and `X-Forwarded-Proto` are whatever the
//!   client sends, so an administrator lists the addresses people reach it
//!   at (`public_addresses`, Settings → Network), and the browser's
//!   `Origin` only picks one of them, exactly ([`reached_origin`]). At any
//!   other address neither is offered.
//! * **One factor or two.** A password, the provider and Tailscale prove
//!   one thing each ([`Strength::One`]): an account with two-step sign-in,
//!   or on a server that requires it, gives its second step after them. A
//!   passkey verifies the person on their own device ([`Strength::Two`]),
//!   and nothing more is asked.
//! * **Confirmation.** Adding or removing a way to sign in takes a session
//!   whose person confirmed who they are within the last minutes
//!   ([`CONFIRM_SECS`]), with what signing in takes. Accounts without a
//!   password confirm so wherever a password is asked
//!   ([`crate::api::auth::confirm_password`]).
//! * **Return paths.** Where a sign-in goes once done is a path of this
//!   server's ([`return_path`]), never an address.

pub mod cbor;
pub mod jws;
pub mod passkeys;
pub mod provider;
pub mod tailscale;
pub mod webauthn;

use std::net::{IpAddr, Ipv6Addr};

use axum::http::{HeaderMap, header};

use crate::db::Db;
use crate::settings::Settings;
use crate::util::now;

/// Why a passkey or a provider isn't offered: the page isn't at one of the
/// public addresses.
pub const NOT_LISTED: &str =
    "passkeys and the sign-in provider work only at this server's public addresses (Settings → Network)";

/// How much a first step of signing in proves, which decides whether a
/// second step follows it (`crate::api::auth::second_step`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Strength {
    /// One factor: a password, the provider, Tailscale.
    One,
    /// Two in one: a passkey, which verifies the person on their device.
    Two,
}

/// How long a confirmation lasts.
pub const CONFIRM_SECS: i64 = 5 * 60;
/// The most public addresses.
pub const MAX_ADDRESSES: usize = 16;
/// The longest return path kept (an app's sign-in carries its whole query,
/// well under this), small enough that a thousand waiting stay small.
const RETURN_PATH_MAX: usize = 2 * 1024;

/// A public address as kept, or why it can't be one: an https origin
/// (`https://media.example.com`, a port if any), or plain HTTP on this
/// computer (`http://localhost:7539`), where browsers allow passkeys and
/// secure cookies too. No path, query, fragment or user name.
pub fn public_address(value: &str) -> Result<String, String> {
    let wrong = || format!("{value} isn't an address like https://media.example.com");
    let url = url::Url::parse(value.trim()).map_err(|_| wrong())?;
    let plain = url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none();
    if !plain {
        return Err(wrong());
    }
    match url.scheme() {
        "https" => {}
        "http" if is_loopback_host(&url) => {}
        "http" => {
            return Err(format!(
                "{value} is plain HTTP: browsers allow passkeys and a provider's sign-in only over HTTPS (or at \
                 localhost)"
            ));
        }
        _ => return Err(wrong()),
    }
    if matches!(url.host(), Some(url::Host::Ipv4(_) | url::Host::Ipv6(_))) && url.scheme() == "https" {
        return Err(format!("{value} is an IP address: passkeys need the server's name"));
    }
    Ok(url.origin().ascii_serialization())
}

/// Whether `url`'s host is this computer by name or address.
fn is_loopback_host(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// The public address Pley's own page was reached at: the request's
/// `Origin`, when it is exactly one of the listed addresses, and the
/// browser doesn't say the request came from another site
/// (`Sec-Fetch-Site`). A page can't choose its `Origin`, and anything else
/// (`Host`, `X-Forwarded-Proto`) is whatever the client sent, or a reverse
/// proxy changed. `None` for another site's page, a page at an address
/// that isn't listed, and a request no page sent (it has no `Origin`).
pub fn reached_origin(headers: &HeaderMap, settings: &Settings) -> Option<String> {
    if headers.get("sec-fetch-site").is_some_and(|site| site.as_bytes() != b"same-origin") {
        return None;
    }
    let origin = headers.get(header::ORIGIN)?.to_str().ok()?;
    settings.public_addresses.iter().find(|address| address.as_str() == origin).cloned()
}

/// The host of a public address (a passkey's RP ID).
pub fn host_of(address: &str) -> Option<String> {
    url::Url::parse(address).ok()?.host_str().map(|host| host.trim_matches(['[', ']']).to_owned())
}

/// `value` as a path of this server's to go to once signed in: one `/`
/// first (not `//` or `/\`, which browsers take for another host), no
/// scheme, backslash, control character or space, at most 2 KiB. `None`
/// for anything else, which callers take as `/`.
pub fn return_path(value: &str) -> Option<String> {
    let ok = value.len() <= RETURN_PATH_MAX
        && value.starts_with('/')
        && !value.starts_with("//")
        && !value.contains('\\')
        && !value.chars().any(|c| c.is_control() || c.is_whitespace())
        // An encoded second slash or backslash, which a page could decode
        // into one of the above.
        && !value.to_ascii_lowercase().starts_with("/%2f")
        && !value.to_ascii_lowercase().starts_with("/%5c");
    ok.then(|| value.to_owned())
}

/// What sign-ins waiting from `ip` count against: the address, or for IPv6
/// its /64 network, all of which one host may be given.
pub fn source_of(ip: Option<IpAddr>) -> String {
    match ip.map(|ip| ip.to_canonical()) {
        Some(IpAddr::V6(v6)) => format!("{}/64", Ipv6Addr::from(u128::from(v6) & (u128::MAX << 64))),
        Some(v4) => v4.to_string(),
        None => String::new(),
    }
}

/// Makes room in `waiting` for one more, which `made` says the age of:
/// what has run out goes, and at `max` the oldest, so that a flood of
/// sign-ins started and never finished delays the oldest rather than
/// refusing everyone's.
pub fn make_room<V>(waiting: &dashmap::DashMap<String, V>, max: usize, made: impl Fn(&V) -> std::time::Instant) {
    while waiting.len() >= max {
        let Some(oldest) = waiting.iter().min_by_key(|entry| made(entry.value())).map(|entry| entry.key().clone())
        else {
            return;
        };
        waiting.remove(&oldest);
    }
}

/// Marks the session `session_hash` as confirmed now: `by_plain_provider`
/// when the word of a provider reached over plain HTTP is what confirmed
/// it, with the account's code or not ([`confirmed_by_plain_provider`]).
pub async fn confirm(db: &Db, session_hash: &str, by_plain_provider: bool) -> sqlx::Result<()> {
    sqlx::query("UPDATE sessions SET confirmed_at = ?, confirmed_by_plain_provider = ? WHERE token_hash = ?")
        .bind(now())
        .bind(by_plain_provider)
        .bind(session_hash)
        .execute(&db.write)
        .await?;
    Ok(())
}

/// Whether the last confirmation of the session `session_hash` was a
/// plain-HTTP provider's word, which anyone on its network can give: it
/// adds no passkey and sets no PIN, which would work long after, and for an
/// administrator once the account is made one.
pub async fn confirmed_by_plain_provider(db: &Db, session_hash: &str) -> sqlx::Result<bool> {
    let by: Option<bool> = sqlx::query_scalar("SELECT confirmed_by_plain_provider FROM sessions WHERE token_hash = ?")
        .bind(session_hash)
        .fetch_optional(&db.read)
        .await?;
    // No session is confirmed by nothing.
    Ok(by.unwrap_or(true))
}

/// Whether the session `session_hash` of `user_id` was confirmed within
/// [`CONFIRM_SECS`].
pub async fn confirmed(db: &Db, user_id: i64, session_hash: &str) -> sqlx::Result<bool> {
    let at: Option<Option<i64>> =
        sqlx::query_scalar("SELECT confirmed_at FROM sessions WHERE token_hash = ? AND user_id = ?")
            .bind(session_hash)
            .bind(user_id)
            .fetch_optional(&db.read)
            .await?;
    Ok(at.flatten().is_some_and(|at| now() - at <= CONFIRM_SECS && at <= now()))
}

/// The ways an account signs in by itself, and its second step. Only what
/// is turned on counts.
#[derive(Debug, Clone, Copy, sqlx::FromRow)]
pub struct WaysIn {
    pub password: bool,
    /// An authenticator app (a second step only).
    pub app: bool,
    /// Its passkeys, while passkeys are on.
    pub passkeys: i64,
    /// Linked to someone at the sign-in provider, while it is on, for an
    /// account that may sign in with it (an administrator's can't at a
    /// plain-HTTP one).
    pub provider: bool,
    /// Linked to someone on the server's tailnet, for an account that isn't
    /// an administrator's (they can't sign in with Tailscale), while
    /// Tailscale sign-in is on.
    pub tailscale: bool,
}

impl WaysIn {
    /// How many ways the account signs in by itself: removing the last one
    /// is refused, so nobody locks themselves out (`pley reset-password`
    /// stays the way back for whoever runs the server).
    pub fn count(&self) -> i64 {
        i64::from(self.password) + self.passkeys + i64::from(self.provider) + i64::from(self.tailscale)
    }
}

/// How `user_id` signs in, read within `conn`'s transaction, with what
/// `settings` has turned on.
pub async fn ways_in(conn: &mut sqlx::SqliteConnection, user_id: i64, settings: &Settings) -> sqlx::Result<WaysIn> {
    sqlx::query_as(
        "SELECT password_hash NOT LIKE '!%' AS password,
                EXISTS (SELECT 1 FROM two_step WHERE user_id = users.id) AS app,
                CASE WHEN ?1 THEN (SELECT COUNT(*) FROM passkeys WHERE user_id = users.id) ELSE 0 END AS passkeys,
                ?2 AND EXISTS (SELECT 1 FROM provider_links WHERE user_id = users.id)
                    AND NOT (is_admin AND EXISTS (SELECT 1 FROM sign_in_provider WHERE issuer LIKE 'http://%'))
                    AS provider,
                ?3 AND NOT is_admin AND EXISTS (SELECT 1 FROM tailscale_links WHERE user_id = users.id) AS tailscale
         FROM users WHERE id = ?4",
    )
    .bind(settings.passkey_sign_in)
    .bind(settings.provider_sign_in)
    .bind(settings.tailscale_sign_in)
    .bind(user_id)
    .fetch_one(conn)
    .await
}

/// SQL that is true when the account of the `users` row `alias` has a
/// passkey that works: one of its own, while passkeys are on. The switch is
/// read where it is kept, so every query sees what was saved.
pub(crate) fn has_passkey(alias: &str) -> String {
    format!(
        "(EXISTS (SELECT 1 FROM passkeys k WHERE k.user_id = {alias}.id) \
         AND COALESCE((SELECT json_extract(value, '$.passkey_sign_in') FROM settings WHERE key = '{}'), 0))",
        crate::settings::KEY
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_addresses_are_https_origins_or_this_computer() {
        assert_eq!(public_address("https://Media.Example.com/").unwrap(), "https://media.example.com");
        assert_eq!(public_address("https://media.example.com:8443").unwrap(), "https://media.example.com:8443");
        assert_eq!(public_address("http://localhost:7539").unwrap(), "http://localhost:7539");
        assert_eq!(public_address("http://127.0.0.1:7539").unwrap(), "http://127.0.0.1:7539");
        for bad in [
            "http://media.example.com",
            "http://192.168.1.20:7539",
            "https://192.168.1.20",
            "https://media.example.com/pley",
            "https://user@media.example.com",
            "https://media.example.com/?a=b",
            "ftp://media.example.com",
            "media.example.com",
            "",
        ] {
            assert!(public_address(bad).is_err(), "{bad}");
        }
    }

    fn listed() -> Settings {
        Settings {
            public_addresses: vec!["https://media.example.com".to_owned(), "http://localhost:7539".to_owned()],
            ..Settings::default()
        }
    }

    #[test]
    fn only_pleys_own_page_at_a_public_address_is_reached() {
        let settings = listed();
        let with = |pairs: &[(&'static str, &str)]| {
            let mut headers = HeaderMap::new();
            for (name, value) in pairs {
                headers.insert(*name, value.parse().unwrap());
            }
            reached_origin(&headers, &settings).is_some()
        };
        assert!(with(&[("origin", "https://media.example.com"), ("host", "127.0.0.1:7539")]));
        assert!(with(&[("origin", "https://media.example.com"), ("sec-fetch-site", "same-origin")]));
        assert!(!with(&[("origin", "https://media.example.com"), ("sec-fetch-site", "cross-site")]));
        assert!(!with(&[("origin", "https://media.example.com"), ("sec-fetch-site", "same-site")]));
        assert!(!with(&[("origin", "https://evil.example"), ("host", "evil.example")]));
        // No page sent it: no address was reached.
        assert!(!with(&[]));
        assert!(!with(&[("host", "media.example.com"), ("x-forwarded-host", "media.example.com")]));
    }

    #[test]
    fn the_origin_only_picks_a_listed_address() {
        let settings = listed();
        let with = |origin: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(header::ORIGIN, origin.parse().unwrap());
            headers.insert(header::HOST, "evil.example".parse().unwrap());
            headers.insert("x-forwarded-proto", "https".parse().unwrap());
            reached_origin(&headers, &settings)
        };
        assert_eq!(with("https://media.example.com").as_deref(), Some("https://media.example.com"));
        assert_eq!(with("http://localhost:7539").as_deref(), Some("http://localhost:7539"));
        for other in ["https://evil.example", "http://media.example.com", "https://media.example.com:443", "null"] {
            assert_eq!(with(other), None, "{other}");
        }
        assert_eq!(host_of("https://media.example.com:8443").as_deref(), Some("media.example.com"));
        assert_eq!(host_of("http://[::1]:7539").as_deref(), Some("::1"));
    }

    #[test]
    fn an_ipv6_network_counts_as_one_source() {
        let at = |ip: &str| source_of(Some(ip.parse().unwrap()));
        assert_eq!(at("2001:db8:1:2:aaaa::1"), at("2001:db8:1:2:ffff::9"));
        assert_ne!(at("2001:db8:1:2::1"), at("2001:db8:1:3::1"));
        assert_eq!(at("::ffff:192.0.2.7"), "192.0.2.7");
        assert_ne!(at("192.0.2.7"), at("192.0.2.8"));
        assert_eq!(source_of(None), "");
    }

    #[test]
    fn the_oldest_waiting_makes_room() {
        let waiting = dashmap::DashMap::new();
        let now = std::time::Instant::now();
        for n in 0..3u64 {
            waiting.insert(n.to_string(), now - std::time::Duration::from_secs(10 - n));
        }
        make_room(&waiting, 3, |made| *made);
        assert_eq!(waiting.len(), 2);
        assert!(!waiting.contains_key("0"));
    }

    #[test]
    fn return_paths_stay_on_this_server() {
        for good in ["/", "/oauth/authorize?client_id=https%3A%2F%2Fa.b%2Fc.json&state=x", "/link?code=ABCD"] {
            assert_eq!(return_path(good).as_deref(), Some(good), "{good}");
        }
        for bad in [
            "",
            "https://evil.example/",
            "//evil.example/",
            "/\\evil.example/",
            "\\\\evil.example",
            "javascript:alert(1)",
            "/a\nb",
            "/a\tb",
            "/a b",
            "/%2F%2Fevil.example",
            "/%5Cevil.example",
            "evil",
        ] {
            assert_eq!(return_path(bad), None, "{bad:?}");
        }
        assert_eq!(return_path(&format!("/{}", "a".repeat(RETURN_PATH_MAX))), None);
    }
}
