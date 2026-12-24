//! Signing in with Tailscale (see [`crate::sign_in::tailscale`]): whether
//! this connection is offered it, signing in, an account's link, and what
//! an administrator sees of the server's `tailscaled`.

use std::convert::Infallible;

use axum::Json;
use axum::extract::{FromRequestParts, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use serde::{Deserialize, Serialize};

use super::auth::{login_response_by, second_step};
use super::sign_in::{confirmed, session_of, signs_in_by_itself};
use crate::auth::{AuthUser, Began, ClientIp, CurrentToken, from_another_site};
use crate::error::{ApiResult, AppError};
use crate::sign_in::tailscale::{Connection, Person, Refusal};
use crate::sign_in::{self, Strength};
use crate::state::AppState;
use crate::util::now;

/// The connection a request came over (see [`Connection::of`]).
pub struct Over(Option<Connection>);

impl<S: Send + Sync> FromRequestParts<S> for Over {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(Over(Connection::of(&parts.extensions)))
    }
}

const OFF: &str = "signing in with Tailscale is off on this server";
const NOT_FOR_ADMINISTRATORS: &str = "administrators can't sign in with Tailscale";

fn refused(refusal: Refusal) -> AppError {
    match refusal {
        Refusal::Unavailable => AppError::Unavailable(refusal.reason().into()),
        Refusal::NotHere => AppError::ForbiddenAs("tailscale_not_here", refusal.reason().into()),
        Refusal::NoPerson => AppError::ForbiddenAs("tailscale_no_person", refusal.reason().into()),
        Refusal::Relays => AppError::ForbiddenAs("tailscale_relays", refusal.reason().into()),
    }
}

fn is_on(state: &AppState) -> bool {
    state.settings.get().tailscale_sign_in
}

/// The person this request comes from on the tailnet, when Tailscale
/// sign-in is on.
async fn person(state: &AppState, over: Over, headers: &HeaderMap) -> ApiResult<Person> {
    if !is_on(state) {
        return Err(AppError::ForbiddenAs("off", OFF.into()));
    }
    state.tailscale.who(over.0, headers).await.map_err(refused)
}

/// Whom the sign-in page offers to sign in as with Tailscale, for
/// `POST /api/auth/options`: the person this connection comes from, when
/// Tailscale sign-in is on and an account that may use it (enabled, not an
/// administrator's) is linked to them. The page shows it only then, so
/// nobody is offered a button that can't work; signing in itself says the
/// same of that device, to that device.
pub(crate) async fn offered(state: &AppState, over: Over, headers: &HeaderMap) -> Option<String> {
    // Only Pley's own page is told who is here.
    if from_another_site(headers) {
        return None;
    }
    let person = person(state, over, headers).await.ok()?;
    let linked: Option<bool> = sqlx::query_scalar(
        "SELECT NOT u.disabled AND NOT u.is_admin FROM tailscale_links l JOIN users u ON u.id = l.user_id
         WHERE l.tailscale_user = ?",
    )
    .bind(person.id)
    .fetch_optional(&state.db.read)
    .await
    .ok()?;
    linked.unwrap_or(false).then_some(person.login_name)
}

#[derive(Deserialize)]
pub struct SignIn {
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    setup_id: Option<String>,
}

/// `POST /api/auth/tailscale {code?, setup_id?}`: signs in as the
/// account linked to the person this connection comes from, from Pley's
/// own page. Tailscale is one factor: an account with a second step sends
/// it too, as `POST /api/auth/login` takes it, and who is asking is asked
/// again each time.
pub async fn sign_in(
    State(state): State<AppState>,
    over: Over,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Json(body): Json<SignIn>,
) -> ApiResult<Response> {
    // A sign-in is a person's choice on Pley's page, never another site's.
    if from_another_site(&headers) {
        return Err(AppError::forbidden("this request didn't come from Pley's page"));
    }
    let source = over.0.map(|c| c.peer.ip().to_canonical());
    let person = person(&state, over, &headers).await?;
    let peer = source.map(|ip| ip.to_string()).unwrap_or_default();
    let attempt = state.auth.throttle.begin(&format!("tailscale@{peer}"))?;
    let row: Option<(i64, String, bool, bool)> = sqlx::query_as(
        "SELECT u.id, u.username, u.disabled, u.is_admin FROM tailscale_links l JOIN users u ON u.id = l.user_id
         WHERE l.tailscale_user = ?",
    )
    .bind(person.id)
    .fetch_optional(&state.db.read)
    .await?;
    let Some((user_id, username, disabled, is_admin)) = row else {
        attempt.failed();
        tracing::info!("someone on the tailnet whose account isn't linked to one of Pley's tried to sign in");
        return Err(AppError::ForbiddenAs(
            "not_linked",
            "no account here is linked to you on the tailnet: sign in another way, then link it in Account".into(),
        ));
    };
    if is_admin {
        return Err(AppError::forbidden(NOT_FOR_ADMINISTRATORS));
    }
    if disabled {
        return Err(AppError::forbidden("this account is disabled"));
    }
    let codes =
        second_step(&state, user_id, &username, Strength::One, body.code.as_deref(), body.setup_id.as_deref()).await?;
    attempt.succeeded();
    let _ = sqlx::query("UPDATE tailscale_links SET last_used_at = ?, login_name = ? WHERE tailscale_user = ?")
        .bind(now())
        .bind(&person.login_name)
        .bind(person.id)
        .execute(&state.db.write)
        .await;
    tracing::info!("'{username}' signed in with Tailscale");
    login_response_by(&state, user_id, &headers, ip.as_deref(), codes, Began::Tailscale).await
}

// ------------------------------------------------------------------ an account's link

#[derive(Serialize)]
pub struct LinkDto {
    login_name: Option<String>,
    created_at: i64,
    last_used_at: Option<i64>,
    /// Whether this connection comes from the linked person.
    here: bool,
}

/// Who this connection comes from on the tailnet, when it can link, and
/// whom `user`'s account is linked to, for `GET /api/me/sign-in`: `None`
/// while Tailscale sign-in is off, and for an administrator.
pub(crate) async fn mine(
    state: &AppState,
    user: &AuthUser,
    over: Over,
    headers: &HeaderMap,
) -> ApiResult<Option<(Option<String>, Option<LinkDto>)>> {
    if !is_on(state) || user.account_admin {
        return Ok(None);
    }
    let row: Option<(i64, Option<String>, i64, Option<i64>)> = sqlx::query_as(
        "SELECT tailscale_user, login_name, created_at, last_used_at FROM tailscale_links WHERE user_id = ?",
    )
    .bind(user.id)
    .fetch_optional(&state.db.read)
    .await?;
    // Only Pley's own page is told who is here.
    let here = if from_another_site(headers) { None } else { state.tailscale.who(over.0, headers).await.ok() };
    let link = row.map(|(id, login_name, created_at, last_used_at)| LinkDto {
        login_name,
        created_at,
        last_used_at,
        here: here.as_ref().is_some_and(|person| person.id == id),
    });
    Ok(Some((here.map(|person| person.login_name), link)))
}

/// `POST /api/me/tailscale`: links the account to the person this
/// connection comes from on the tailnet, for a confirmed session. Not for
/// administrators, nor managed profiles.
pub async fn link(
    State(state): State<AppState>,
    user: AuthUser,
    CurrentToken(token): CurrentToken,
    over: Over,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    let session = session_of(&user, token.as_deref())?;
    if user.account_admin {
        return Err(AppError::forbidden(NOT_FOR_ADMINISTRATORS));
    }
    signs_in_by_itself(&state, &user).await?;
    confirmed(&state, &user, &session).await?;
    let person = person(&state, over, &headers).await?;
    let mut tx = state.db.write.begin().await?;
    let current: Option<i64> = sqlx::query_scalar("SELECT tailscale_user FROM tailscale_links WHERE user_id = ?")
        .bind(user.id)
        .fetch_optional(&mut *tx)
        .await?;
    match current {
        Some(id) if id == person.id => return Ok(StatusCode::NO_CONTENT),
        Some(_) => {
            return Err(AppError::ConflictAs(
                "already_linked",
                "your account is linked to someone else on the tailnet: unlink it first".into(),
            ));
        }
        None => {}
    }
    let taken: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM tailscale_links WHERE tailscale_user = ?)")
        .bind(person.id)
        .fetch_one(&mut *tx)
        .await?;
    if taken {
        return Err(AppError::ConflictAs(
            "linked_elsewhere",
            "you're already linked to another account here on the tailnet".into(),
        ));
    }
    sqlx::query("INSERT INTO tailscale_links (user_id, tailscale_user, login_name, created_at) VALUES (?, ?, ?, ?)")
        .bind(user.id)
        .bind(person.id)
        .bind(&person.login_name)
        .bind(now())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    tracing::info!("'{}' linked their account to Tailscale", user.username);
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /api/me/tailscale`: unlinks the account from Tailscale, and signs
/// it out everywhere but here. Not when it is the only way the account
/// signs in.
pub async fn unlink(
    State(state): State<AppState>,
    user: AuthUser,
    CurrentToken(token): CurrentToken,
) -> ApiResult<StatusCode> {
    let session = session_of(&user, token.as_deref())?;
    confirmed(&state, &user, &session).await?;
    let mut tx = state.db.write.begin().await?;
    let linked: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM tailscale_links WHERE user_id = ?)")
        .bind(user.id)
        .fetch_one(&mut *tx)
        .await?;
    if !linked {
        return Err(AppError::not_found("this account isn't linked to Tailscale"));
    }
    let ways = sign_in::ways_in(&mut tx, user.id, &state.settings.get()).await?;
    if ways.tailscale && ways.count() <= 1 {
        return Err(AppError::conflict(
            "Tailscale is the only way this account signs in: add a passkey first, or ask an administrator for a \
             password",
        ));
    }
    sqlx::query("DELETE FROM tailscale_links WHERE user_id = ?").bind(user.id).execute(&mut *tx).await?;
    crate::auth::sign_out_within(&mut tx, user.id, Some(&session)).await?;
    tx.commit().await?;
    state.oauth.forget_user(user.id);
    state.auth.forget_user(user.id);
    tracing::info!("'{}' unlinked their account from Tailscale, and was signed out everywhere else", user.username);
    Ok(StatusCode::NO_CONTENT)
}

// ------------------------------------------------------------------ administration

/// The server's `tailscaled` as Settings → Sign-in shows it.
#[derive(Serialize)]
pub struct Status {
    /// Where Pley asks `tailscaled`, if anywhere.
    socket: Option<String>,
    /// Whether it answered.
    reachable: bool,
    /// The node's MagicDNS name and tailnet addresses: where people sign in.
    name: Option<String>,
    addresses: Vec<String>,
    /// Accounts linked to someone on the tailnet.
    linked: i64,
}

/// The server's `tailscaled`, as Pley sees it, for `GET /api/sign-in`.
pub(crate) async fn status(state: &AppState) -> ApiResult<Status> {
    let linked: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tailscale_links").fetch_one(&state.db.read).await?;
    let node = state.tailscale.node().await.ok();
    Ok(Status {
        socket: state.tailscale.socket().map(|path| path.display().to_string()),
        reachable: node.is_some(),
        name: node.as_ref().and_then(|node| node.name.clone()),
        addresses: node.map(|node| node.addresses.iter().map(ToString::to_string).collect()).unwrap_or_default(),
        linked,
    })
}
