//! The TV carries on at another of the server's addresses when the saved one
//! stops answering, once the server there proves it is the one signed in to;
//! an address that can't prove it gets nothing but the challenge.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::json;

use super::*;
use crate::auth::StoredTokens;
use crate::auth::proof::{from_base64url, proof};
use crate::device::scratch_dir;
use crate::http::{FakeTransport, Request, Response};
use crate::store::keys;

/// The address the TV saved: nothing answers there.
const SAVED: &str = "http://192.168.1.20:7539";
/// The server on its tailnet.
const TAILNET: &str = "http://100.101.102.103:7539";
/// Another device, on the tailnet, at a name the server once had.
const IMPOSTOR: &str = "https://nas.tail1234.ts.net";
/// The server at plain http on the internet, where its tokens would travel in the clear.
const PUBLIC_HTTP: &str = "http://203.0.113.7:7539";
/// Where the server proves it holds the sign-in's key.
const PROVING: [&str; 2] = [TAILNET, PUBLIC_HTTP];
/// Another server the TV keeps, on the host of the server's tailnet address.
const NEIGHBOR: &str = "http://100.101.102.103:8000";
const ID: &str = "0123456789abcdef0123456789abcdef01234567";
const KEY: &str = "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE";

struct Rig {
    fake: Arc<FakeTransport>,
    store: Store,
    snapshots: Snapshots,
    tokens: Arc<Tokens>,
    api: Api,
}

/// A TV signed in to the server at [`SAVED`], which keeps `kept` as its other
/// addresses; the saved address answers `saved_answers` (none: nothing does).
fn rig(kept: &[&str], saved_answers: Option<u16>, saved_up: Arc<AtomicBool>) -> Rig {
    let fake = Arc::new(FakeTransport::new(move |r: &Request| {
        let u = crate::addresses::Url::parse(&r.url).unwrap();
        let (path, query) = u.path.split_once('?').unwrap_or((&u.path, ""));
        let challenge = query.split('&').find_map(|p| p.strip_prefix("challenge="));
        match u.origin().as_str() {
            SAVED if saved_up.load(Ordering::SeqCst) => match saved_answers {
                Some(status) if status != 200 => Ok(Response::json(status, &json!({ "code": "internal" }))),
                _ => Ok(Response::json(200, &json!({ "id": ID, "name": "Den", "version": "1" }))),
            },
            address if PROVING.contains(&address) => match (path, challenge) {
                ("/api/server", Some(c)) => {
                    let p = proof(&from_base64url(KEY).unwrap(), ID, address, c);
                    Ok(Response::json(200, &json!({ "id": ID, "name": "Den", "version": "1", "proof": p })))
                }
                ("/.well-known/oauth-authorization-server", _) => Ok(Response::json(
                    200,
                    &json!({
                        "issuer": address,
                        "token_endpoint": format!("{address}/api/oauth/token"),
                        "revocation_endpoint": format!("{address}/api/oauth/revoke"),
                    }),
                )),
                _ => Ok(Response::json(200, &json!({}))),
            },
            // Answers as Pley, but with a proof made under another key.
            IMPOSTOR => {
                let p = proof(&[9u8; 32], ID, IMPOSTOR, challenge.unwrap_or(""));
                Ok(Response::json(200, &json!({ "id": ID, "name": "Den", "version": "1", "proof": p })))
            }
            _ => Err(NetError::Refused),
        }
    }));
    let http = Http::new(fake.clone(), "ua");
    let dir = scratch_dir("relocate");
    let store = Store::open(dir.join("store")).unwrap();
    let snapshots = Snapshots::open(dir.join("snapshots"));
    let tokens = Arc::new(Tokens::with_clock(SAVED, store.clone(), http.clone(), Arc::new(crate::task::SystemClock)));
    let stored = StoredTokens {
        issuer: SAVED.into(),
        access_token: "pley_at_a".into(),
        refresh_token: Some("pley_rt_b".into()),
        expires_at: u64::MAX / 2,
        scope: "library play".into(),
        token_endpoint: format!("{SAVED}/api/oauth/token"),
        revocation_endpoint: format!("{SAVED}/api/oauth/revoke"),
        server_id: Some(ID.into()),
        proof_id: Some("17".into()),
        proof_key: Some(KEY.into()),
    };
    store.set(&keys::tokens(SAVED), &stored).unwrap();
    store.remember_server(SAVED, "Den", None, 1).unwrap();
    store.set_other_addresses(SAVED, kept.iter().map(|k| k.to_string()).collect()).unwrap();
    store.set_active_server(Some(SAVED)).unwrap();
    let api = Api::new(http.clone(), SAVED, tokens.clone());
    Rig { fake, store, snapshots, tokens, api }
}

fn down() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}

#[test]
fn a_server_away_from_its_saved_address_is_found_on_its_tailnet() {
    let r = rig(&[IMPOSTOR, TAILNET], None, down());
    r.store.set_household(SAVED, &[]).unwrap();
    r.store.set_last_profile(SAVED, 2).unwrap();
    r.store.set_subtitle_offset(SAVED, 5, 2, 300).unwrap();
    r.snapshots.put(SAVED, 2, "home", &json!({ "hubs": [] })).unwrap();

    let reached = reach(&r.api, &r.tokens, &r.store, &r.snapshots, Duration::from_secs(1));
    assert_eq!(reached, Ok(Reach::Moved(TAILNET.into())));

    // The sign-in is the same, at the new address, its endpoints read there.
    let moved: StoredTokens = r.store.get(&keys::tokens(TAILNET)).unwrap();
    assert_eq!((moved.issuer.as_str(), moved.access_token.as_str()), (TAILNET, "pley_at_a"));
    assert_eq!(moved.token_endpoint, format!("{TAILNET}/api/oauth/token"));
    assert_eq!(moved.proof_key.as_deref(), Some(KEY));
    assert_eq!(r.store.get_raw(&keys::tokens(SAVED)), None);
    assert!(!r.tokens.signed_in());
    // The saved server, and what was kept for it, follow; the address it left is kept first.
    let servers = r.store.servers();
    assert_eq!(servers.len(), 1);
    assert_eq!(servers[0].url, TAILNET);
    assert_eq!(servers[0].other_addresses, [SAVED, IMPOSTOR]);
    assert_eq!(r.store.active_server().as_deref(), Some(TAILNET));
    assert_eq!(r.store.last_profile(TAILNET), Some(2));
    assert_eq!(r.store.last_profile(SAVED), None);
    assert_eq!(r.store.subtitle_offset(TAILNET, 5, 2), 300);
    assert!(r.store.get_raw(&keys::household(TAILNET)).is_some());
    assert!(r.snapshots.read(TAILNET, 2, "home").is_some());
    assert!(r.snapshots.read(SAVED, 2, "home").is_none());

    // The other device answered first, and got the challenge alone: no token, no other request.
    let to_impostor: Vec<Request> = r.fake.requests().into_iter().filter(|q| q.url.starts_with(IMPOSTOR)).collect();
    assert_eq!(to_impostor.len(), 1);
    assert!(to_impostor[0].url.starts_with(&format!("{IMPOSTOR}/api/server?challenge=")));
    assert!(r.fake.requests().iter().all(|q| q.header_value("Authorization").is_none()));
}

#[test]
fn an_address_that_answers_isnt_left_even_with_an_error() {
    let r = rig(&[TAILNET], Some(500), Arc::new(AtomicBool::new(true)));
    let reached = reach(&r.api, &r.tokens, &r.store, &r.snapshots, Duration::from_secs(1));
    assert!(matches!(reached, Err(ApiError::Status { status: 500, .. })), "{reached:?}");
    assert!(r.fake.requests().iter().all(|q| q.url.starts_with(SAVED)));
    assert_eq!(r.store.active_server().as_deref(), Some(SAVED));

    let up = rig(&[TAILNET], None, Arc::new(AtomicBool::new(true)));
    assert_eq!(reach(&up.api, &up.tokens, &up.store, &up.snapshots, Duration::from_secs(1)), Ok(Reach::Answered));
}

#[test]
fn without_an_address_that_proves_it_the_tv_stays() {
    let r = rig(&[IMPOSTOR, "http://10.0.0.5:7539"], None, down());
    let reached = reach(&r.api, &r.tokens, &r.store, &r.snapshots, Duration::from_secs(1));
    assert_eq!(reached, Err(ApiError::Net(NetError::Refused)));
    assert!(r.tokens.signed_in());
    assert_eq!(r.store.active_server().as_deref(), Some(SAVED));
    // Each tried once, the tailnet's first as the saved address is a home one, and asked nothing
    // but the challenge.
    let asked: Vec<String> = r.fake.requests().iter().skip(1).map(|q| q.url.clone()).collect();
    assert_eq!(asked.len(), 2);
    assert!(asked[0].starts_with(&format!("{IMPOSTOR}/api/server?challenge=")));
    assert!(asked[1].starts_with("http://10.0.0.5:7539/api/server?challenge="));

    let none = rig(&[], None, down());
    let reached = reach(&none.api, &none.tokens, &none.store, &none.snapshots, Duration::from_secs(1));
    assert_eq!(reached, Err(ApiError::Net(NetError::Refused)));
    assert_eq!(none.fake.requests().len(), 1);
}

#[test]
fn a_server_never_moves_to_plain_http_beyond_home() {
    let r = rig(&[PUBLIC_HTTP], None, down());
    let reached = reach(&r.api, &r.tokens, &r.store, &r.snapshots, Duration::from_secs(1));
    assert_eq!(reached, Err(ApiError::Net(NetError::Refused)));
    // The address the server named there is sent nothing, not even a challenge.
    assert!(r.fake.requests().iter().all(|q| q.url.starts_with(SAVED)));
    assert!(r.tokens.signed_in());
    assert_eq!(r.store.active_server().as_deref(), Some(SAVED));

    // Nor is the server moved there when asked to directly.
    let metadata = fetch_metadata_within(r.api.http(), PUBLIC_HTTP, TRY_TIMEOUT).unwrap();
    assert!(move_server(r.api.http(), &r.store, &r.snapshots, &r.tokens, PUBLIC_HTTP, &metadata).is_err());
    assert!(r.tokens.signed_in());
    assert_eq!(r.store.get_raw(&keys::tokens(PUBLIC_HTTP)), None);
}

#[test]
fn a_server_never_moves_onto_another_servers_host() {
    // Another saved server, at another port of the host the server names on its tailnet.
    let r = rig(&[TAILNET], None, down());
    r.store.remember_server(NEIGHBOR, "Attic", None, 0).unwrap();
    r.store.set_last_profile(NEIGHBOR, 4).unwrap();
    let reached = reach(&r.api, &r.tokens, &r.store, &r.snapshots, Duration::from_secs(1));
    assert_eq!(reached, Err(ApiError::Net(NetError::Refused)));
    assert!(r.fake.requests().iter().all(|q| q.url.starts_with(SAVED)));
    assert!(r.tokens.signed_in());
    assert_eq!(r.store.active_server().as_deref(), Some(SAVED));
    assert_eq!(r.store.last_profile(NEIGHBOR), Some(4));

    // Nor is the server moved there when asked to directly.
    let metadata = fetch_metadata_within(r.api.http(), TAILNET, TRY_TIMEOUT).unwrap();
    assert!(move_server(r.api.http(), &r.store, &r.snapshots, &r.tokens, TAILNET, &metadata).is_err());
    assert!(r.tokens.signed_in());
    let urls: Vec<String> = r.store.servers().into_iter().map(|s| s.url).collect();
    assert_eq!(urls, [NEIGHBOR, SAVED]);

    // A sign-in the TV holds for a server it no longer lists is another server's too.
    let s = rig(&[TAILNET], None, down());
    s.store.set_raw(&keys::tokens("https://100.101.102.103"), b"{}").unwrap();
    let reached = reach(&s.api, &s.tokens, &s.store, &s.snapshots, Duration::from_secs(1));
    assert_eq!(reached, Err(ApiError::Net(NetError::Refused)));
    assert!(s.fake.requests().iter().all(|q| q.url.starts_with(SAVED)));
}

#[test]
fn a_sign_in_without_a_key_never_moves() {
    let r = rig(&[TAILNET], None, down());
    let mut stored: StoredTokens = r.store.get(&keys::tokens(SAVED)).unwrap();
    (stored.server_id, stored.proof_id, stored.proof_key) = (None, None, None);
    r.store.set(&keys::tokens(SAVED), &stored).unwrap();
    let reached = reach(&r.api, &r.tokens, &r.store, &r.snapshots, Duration::from_secs(1));
    assert_eq!(reached, Err(ApiError::Net(NetError::Refused)));
    assert_eq!(r.fake.requests().len(), 1);
}

#[test]
fn the_servers_other_addresses_are_learned_with_the_sign_in() {
    let answer = json!({ "server_id": ID, "addresses": [
        { "url": SAVED, "network": "local" },
        { "url": "https://NAS.tail1234.ts.net/", "network": "tailscale" },
        { "url": TAILNET, "network": "tailscale" },
    ]});
    let status = Arc::new(std::sync::Mutex::new(200u16));
    let s = status.clone();
    let fake = Arc::new(FakeTransport::new(move |r: &Request| {
        assert_eq!(r.header_value("Authorization"), Some("Bearer pley_at_a"));
        match *s.lock().unwrap() {
            0 => Err(NetError::TimedOut),
            200 => Ok(Response::json(200, &answer)),
            other => Ok(Response::json(other, &json!({}))),
        }
    }));
    let http = Http::new(fake.clone(), "ua");
    let store = Store::open(scratch_dir("relocate-learn")).unwrap();
    store.remember_server(SAVED, "Den", None, 1).unwrap();
    let tokens = Arc::new(Tokens::with_clock(SAVED, store.clone(), http.clone(), Arc::new(crate::task::SystemClock)));
    let stored = StoredTokens {
        issuer: SAVED.into(),
        access_token: "pley_at_a".into(),
        refresh_token: None,
        expires_at: u64::MAX / 2,
        scope: "library".into(),
        token_endpoint: format!("{SAVED}/api/oauth/token"),
        revocation_endpoint: format!("{SAVED}/api/oauth/revoke"),
        server_id: None,
        proof_id: None,
        proof_key: None,
    };
    store.set(&keys::tokens(SAVED), &stored).unwrap();
    let api = Api::new(http, SAVED, tokens);

    learn(&api, &store).unwrap();
    assert_eq!(store.other_addresses(SAVED), [IMPOSTOR, TAILNET]);
    assert!(fake.asked().iter().all(|a| a == "GET /api/server/addresses"));
    // Out of reach, or refused: what was kept stays.
    *status.lock().unwrap() = 0;
    assert!(learn(&api, &store).is_err());
    *status.lock().unwrap() = 403;
    assert!(learn(&api, &store).is_err());
    assert_eq!(store.other_addresses(SAVED), [IMPOSTOR, TAILNET]);
    // An older server knows of no other address.
    *status.lock().unwrap() = 404;
    learn(&api, &store).unwrap();
    assert!(store.other_addresses(SAVED).is_empty());
    // A server the TV chooses again keeps what it named.
    *status.lock().unwrap() = 200;
    learn(&api, &store).unwrap();
    store.remember_server(SAVED, "Den", None, 2).unwrap();
    assert_eq!(store.other_addresses(SAVED), [IMPOSTOR, TAILNET]);
}
