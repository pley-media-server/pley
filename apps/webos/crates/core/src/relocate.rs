//! The server at its other addresses (docs/API.md, "The server's other
//! addresses"): its address on the home network and those on the owner's
//! Tailscale network, as the server names them to a signed-in app. The TV
//! keeps them with the saved server and, when the saved address stops
//! answering, tries them in turn; the first where the server proves it holds
//! the sign-in's key becomes the saved address, the sign-in and everything
//! kept for the server moving with it.

use std::time::Duration;

use crate::addresses::{keep, try_order};
use crate::api::Api;
use crate::auth::proof::{self, ServerProof};
use crate::auth::{AuthError, ServerMetadata, Tokens, fetch_metadata_within};
use crate::discovery::{self, ConnectProblem, FoundServer};
use crate::http::{ApiError, Http, NetError};
use crate::store::{Snapshots, Store};

/// How long each of the server's other addresses has to prove it, and then
/// to give its sign-in endpoints.
pub const TRY_TIMEOUT: Duration = Duration::from_secs(3);

/// Whether `e` means nothing answered at the address: the connection failed
/// or timed out. Any HTTP answer, an error's too, is an answer.
pub fn no_answer(e: &NetError) -> bool {
    matches!(e, NetError::TimedOut | NetError::Refused | NetError::UnknownHost | NetError::Tls(_) | NetError::Failed(_))
}

/// Asks the server at `api`'s address for its other addresses and keeps them
/// with the saved server ([`keep`]). An older server (404) or an answer that
/// doesn't read keeps none; when the server gives no answer, or refuses,
/// what was kept stays.
pub fn learn(api: &Api, store: &Store) -> Result<(), ApiError> {
    let kept = match api.other_addresses() {
        Ok(answer) => keep(api.server(), &answer),
        Err(e) if e.is(404) || matches!(e, ApiError::Unreadable(_)) => Vec::new(),
        Err(e) => return Err(e),
    };
    // A write that fails keeps what was kept before: the next start asks again.
    let _ = store.set_other_addresses(api.server(), kept);
    Ok(())
}

/// The first of `kept`, tried in [`try_order`] after `failed`, where the server
/// proves it holds `proof`'s key, with the sign-in endpoints it gives there
/// (checked as at sign-in: its issuer is that address). An address that
/// doesn't prove it is asked nothing else. None when no address does.
pub fn find(
    http: &Http,
    failed: &str,
    kept: &[String],
    proof: &ServerProof,
    random: &dyn Fn(usize) -> Vec<u8>,
) -> Option<(String, ServerMetadata)> {
    try_order(failed, kept).into_iter().find_map(|address| {
        proof::prove_within(http, &address, proof, random, TRY_TIMEOUT).ok()?;
        let metadata = fetch_metadata_within(http, &address, TRY_TIMEOUT).ok()?;
        Some((address, metadata))
    })
}

/// Moves the server signed in to with `from` to `to`, where it proved it and
/// gave `metadata`: the sign-in ([`Tokens::move_to`]), the saved server and
/// what is kept for it ([`Store::move_server`]) and its snapshots. The
/// settings the app holds follow on its own thread
/// ([`crate::store::Settings::move_server`]).
pub fn move_server(
    http: &Http,
    store: &Store,
    snapshots: &Snapshots,
    from: &Tokens,
    to: &str,
    metadata: &ServerMetadata,
) -> Result<(), AuthError> {
    let old = from.issuer().to_string();
    from.move_to(&Tokens::shared(to, store, http), metadata)?;
    // The sign-in has moved: what didn't follow it is asked of the server again.
    let _ = store.move_server(&old, to);
    snapshots.move_server(&old, to);
    Ok(())
}

/// What a check of the server in use found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reach {
    /// The saved address answered.
    Answered,
    /// The saved address didn't, and the server is at this one now.
    Moved(String),
}

/// Checks the server in use (`GET /api/server` at `api`'s address, `timeout`).
/// When nothing answers there, its other addresses are tried ([`find`]) with
/// the proof of `tokens`' sign-in, and the server moved to the first that
/// proves it ([`move_server`]). Why not, when neither worked: what the saved
/// address answered, or didn't.
pub fn reach(
    api: &Api,
    tokens: &Tokens,
    store: &Store,
    snapshots: &Snapshots,
    timeout: Duration,
) -> Result<Reach, ApiError> {
    let e = match api.reachable(timeout) {
        Ok(_) => return Ok(Reach::Answered),
        Err(ApiError::Net(e)) if no_answer(&e) => e,
        Err(e) => return Err(e),
    };
    let saved = api.server();
    // A sign-in without a key (a server before proofs) can't tell the server from another device.
    let Some(proof) = tokens.load().and_then(|t| t.proof()) else { return Err(ApiError::Net(e)) };
    let kept = store.other_addresses(saved);
    if kept.is_empty() {
        return Err(ApiError::Net(e));
    }
    let Some((to, metadata)) = find(api.http(), saved, &kept, &proof, &proof::random_bytes) else {
        return Err(ApiError::Net(e));
    };
    move_server(api.http(), store, snapshots, tokens, &to, &metadata)?;
    Ok(Reach::Moved(to))
}

/// A saved server chosen from the list ([`discovery::check`]). When nothing
/// answers at its address, its other addresses are tried as [`reach`] tries
/// them, with the sign-in the TV holds for it, and the server is moved to the
/// first that proves it: the server found is then the one at that address,
/// and the app's settings follow it ([`crate::store::Settings::move_server`]).
pub fn check_saved(
    http: &Http,
    store: &Store,
    snapshots: &Snapshots,
    url: &str,
) -> Result<FoundServer, ConnectProblem> {
    let problem = match discovery::check(http, url) {
        Ok(found) => return Ok(found),
        Err(problem @ ConnectProblem::Unreachable { .. }) => problem,
        Err(problem) => return Err(problem),
    };
    let tokens = Tokens::shared(url, store, http);
    let Some(proof) = tokens.load().and_then(|t| t.proof()) else { return Err(problem) };
    let Some((to, metadata)) = find(http, url, &store.other_addresses(url), &proof, &proof::random_bytes) else {
        return Err(problem);
    };
    if move_server(http, store, snapshots, &tokens, &to, &metadata).is_err() {
        return Err(problem);
    }
    discovery::check(http, &to)
}

#[cfg(test)]
mod tests;
