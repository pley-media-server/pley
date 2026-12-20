//! Ways to sign in besides a password, and what they share.
//!
//! * **Sign-in addresses.** Passkeys and a provider's sign-in are bound to
//!   an address: a passkey to its host (the WebAuthn RP ID), a provider's
//!   answer to the exact return address registered there. Pley has no fixed
//!   address of its own, and `Host` and `X-Forwarded-Proto` are whatever the
//!   client sends, so an administrator lists the addresses people sign in
//!   at (`sign_in_addresses`, Settings → Server → Sign-in), and the
//!   browser's `Origin` only picks one of them, exactly ([`listed_origin`]).
//!   At any other address neither is offered.
//! * **Confirmation.** Adding or removing a way to sign in takes a session
//!   whose person confirmed who they are within the last minutes
//!   ([`CONFIRM_SECS`]): their password and code, or a passkey. Accounts
//!   without a password confirm so wherever a password is asked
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
use crate::util::now;

/// Why a passkey or a provider isn't offered: the page isn't at one of the
/// sign-in addresses.
pub const NOT_LISTED: &str =
    "passkeys and sign-in providers work only at this server's sign-in addresses (Settings → Server → Sign-in)";

/// How long a confirmation lasts.
pub const CONFIRM_SECS: i64 = 5 * 60;
/// The most sign-in addresses.
pub const MAX_ADDRESSES: usize = 16;
/// The longest return path kept (an app's sign-in carries its whole query,
/// well under this), small enough that a thousand waiting stay small.
const RETURN_PATH_MAX: usize = 2 * 1024;

/// A sign-in address as kept, or why it can't be one: an https origin
/// (`https://media.example.com`, a port if any), or plain HTTP on this
/// computer (`http://localhost:7539`), where browsers allow passkeys and
/// secure cookies too. No path, query, fragment or user name.
pub fn sign_in_address(value: &str) -> Result<String, String> {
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

/// Whether a request that would get a session comes from Pley's own page
/// at one of the `listed` sign-in addresses, or from no page at all (a
/// script, which sends no `Origin`): never another site's page, whose
/// browser says `Sec-Fetch-Site` or an `Origin` that isn't listed. `Host`
/// isn't compared: a reverse proxy may change it.
pub fn from_a_listed_page(headers: &HeaderMap, listed: &[String]) -> bool {
    if headers.get("sec-fetch-site").is_some_and(|site| site.as_bytes() != b"same-origin") {
        return false;
    }
    !headers.contains_key(header::ORIGIN) || listed_origin(headers, listed).is_some()
}

/// The sign-in address the browser's page is at: its `Origin`, when it is
/// exactly one of `listed`. A page can't choose its `Origin`, and anything
/// else (`Host`, `X-Forwarded-Proto`) is whatever the client sent.
pub fn listed_origin(headers: &HeaderMap, listed: &[String]) -> Option<String> {
    let origin = headers.get(header::ORIGIN)?.to_str().ok()?;
    listed.iter().find(|address| address.as_str() == origin).cloned()
}

/// The host of a sign-in address (a passkey's RP ID).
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

/// Marks the session `session_hash` as confirmed now.
pub async fn confirm(db: &Db, session_hash: &str) -> sqlx::Result<()> {
    sqlx::query("UPDATE sessions SET confirmed_at = ? WHERE token_hash = ?")
        .bind(now())
        .bind(session_hash)
        .execute(&db.write)
        .await?;
    Ok(())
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

/// The ways an account signs in by itself, and its second steps.
#[derive(Debug, Clone, Copy, sqlx::FromRow)]
pub struct WaysIn {
    pub password: bool,
    /// An authenticator app (a second step only).
    pub app: bool,
    pub passkeys: i64,
    /// Linked to someone at the sign-in provider, for an account that may
    /// sign in with it (an administrator's can't at a plain-HTTP one).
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

/// How `user_id` signs in, read within `conn`'s transaction. Tailscale
/// counts only while Tailscale sign-in is on (`tailscale_on`).
pub async fn ways_in(conn: &mut sqlx::SqliteConnection, user_id: i64, tailscale_on: bool) -> sqlx::Result<WaysIn> {
    sqlx::query_as(
        "SELECT password_hash NOT LIKE '!%' AS password,
                EXISTS (SELECT 1 FROM two_step WHERE user_id = users.id) AS app,
                (SELECT COUNT(*) FROM passkeys WHERE user_id = users.id) AS passkeys,
                EXISTS (SELECT 1 FROM provider_links WHERE user_id = users.id)
                    AND NOT (is_admin AND EXISTS (SELECT 1 FROM sign_in_provider WHERE issuer LIKE 'http://%'))
                    AS provider,
                ? AND NOT is_admin AND EXISTS (SELECT 1 FROM tailscale_links WHERE user_id = users.id) AS tailscale
         FROM users WHERE id = ?",
    )
    .bind(tailscale_on)
    .bind(user_id)
    .fetch_one(conn)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_in_addresses_are_https_origins_or_this_computer() {
        assert_eq!(sign_in_address("https://Media.Example.com/").unwrap(), "https://media.example.com");
        assert_eq!(sign_in_address("https://media.example.com:8443").unwrap(), "https://media.example.com:8443");
        assert_eq!(sign_in_address("http://localhost:7539").unwrap(), "http://localhost:7539");
        assert_eq!(sign_in_address("http://127.0.0.1:7539").unwrap(), "http://127.0.0.1:7539");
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
            assert!(sign_in_address(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_a_listed_page_or_none_gets_a_session() {
        let listed = vec!["https://media.example.com".to_owned()];
        let with = |pairs: &[(&'static str, &str)]| {
            let mut headers = HeaderMap::new();
            for (name, value) in pairs {
                headers.insert(*name, value.parse().unwrap());
            }
            from_a_listed_page(&headers, &listed)
        };
        assert!(with(&[]));
        assert!(with(&[("origin", "https://media.example.com"), ("host", "127.0.0.1:7539")]));
        assert!(with(&[("origin", "https://media.example.com"), ("sec-fetch-site", "same-origin")]));
        assert!(!with(&[("origin", "https://media.example.com"), ("sec-fetch-site", "cross-site")]));
        assert!(!with(&[("origin", "https://evil.example"), ("host", "evil.example")]));
        assert!(!with(&[("sec-fetch-site", "same-site")]));
    }

    #[test]
    fn the_origin_only_picks_a_listed_address() {
        let listed = vec!["https://media.example.com".to_owned(), "http://localhost:7539".to_owned()];
        let with = |origin: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(header::ORIGIN, origin.parse().unwrap());
            headers.insert(header::HOST, "evil.example".parse().unwrap());
            headers.insert("x-forwarded-proto", "https".parse().unwrap());
            listed_origin(&headers, &listed)
        };
        assert_eq!(with("https://media.example.com").as_deref(), Some("https://media.example.com"));
        assert_eq!(with("http://localhost:7539").as_deref(), Some("http://localhost:7539"));
        for other in ["https://evil.example", "http://media.example.com", "https://media.example.com:443", "null"] {
            assert_eq!(with(other), None, "{other}");
        }
        assert_eq!(listed_origin(&HeaderMap::new(), &listed), None);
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
