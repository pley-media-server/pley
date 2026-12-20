//! Ways to sign in besides a password (see [`crate::sign_in`]): confirming
//! who one is before changing them, and passkeys.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::auth::login_response;
use crate::auth::{AuthUser, ClientIp, CurrentToken, SourceIp, hash_token, verify_password};
use crate::error::{ApiResult, AppError};
use crate::sign_in::passkeys::{Assertion, PasskeyDto, Registration};
use crate::sign_in::{self, CONFIRM_SECS, NOT_LISTED};
use crate::state::AppState;
use crate::util::now;

#[derive(Deserialize)]
pub struct Confirmation {
    #[serde(default)]
    password: Option<String>,
    /// With the password, for an account with two-step sign-in.
    #[serde(default)]
    code: Option<String>,
    /// One of the account's passkeys, in place of both.
    #[serde(default)]
    passkey: Option<Assertion>,
}

#[derive(Serialize)]
pub struct Confirmed {
    /// Until when the session may add and remove ways to sign in.
    confirmed_until: i64,
}

/// `POST /api/me/confirm {password, code?} | {passkey} | {code}`: confirms
/// who is using this session, for the next minutes: the account's password
/// and its second step when it has one, or one of its passkeys, or, after
/// signing in again at the provider ([`super::provider::confirm`]), the
/// account's code. Never less than signing in takes. Only a session can be
/// confirmed.
pub async fn confirm(
    State(state): State<AppState>,
    user: AuthUser,
    CurrentToken(token): CurrentToken,
    SourceIp(source): SourceIp,
    Json(body): Json<Confirmation>,
) -> ApiResult<Json<Confirmed>> {
    let session = session_of(&user, token.as_deref())?;
    let (hash, managed): (String, bool) = sqlx::query_as("SELECT password_hash, managed FROM users WHERE id = ?")
        .bind(user.id)
        .fetch_one(&state.db.read)
        .await?;
    if managed {
        return Err(AppError::forbidden("managed profiles are signed in to through their household"));
    }
    if let Some(answer) = &body.passkey {
        state.passkeys.assert(&state.auth.throttle, answer, Some(user.id), source).await?;
        state.providers.finish_half(&session);
    } else if body.password.is_none() && state.providers.half_confirmed(&session, user.id) {
        // The provider answered for the person: its second step now, a code
        // (a passkey alone confirms, above).
        if !state.two_step.is_on(user.id).await? {
            return Err(passkey_needed());
        }
        state.two_step.check(&state.auth.throttle, user.id, body.code.as_deref()).await?;
        state.providers.finish_half(&session);
    } else {
        if hash.starts_with('!') {
            return Err(AppError::forbidden(
                "this account has no password: confirm it's you with a passkey or the sign-in provider",
            ));
        }
        let attempt = state.auth.throttle.begin(&format!("confirm:{}", user.id))?;
        if !verify_password(body.password.unwrap_or_default(), hash).await? {
            attempt.failed();
            return Err(AppError::forbidden("the password is wrong"));
        }
        attempt.succeeded();
        if state.two_step.is_on(user.id).await? {
            state.two_step.check(&state.auth.throttle, user.id, body.code.as_deref()).await?;
        } else if second_step_is_a_passkey(&state, user.id).await? {
            return Err(passkey_needed());
        }
    }
    sign_in::confirm(&state.db, &session).await?;
    Ok(Json(Confirmed { confirmed_until: now() + CONFIRM_SECS }))
}

/// Whether `user_id`, which has no authenticator app, signs in with a
/// passkey after its password: the server requires a second step, and that
/// is the account's.
pub(crate) async fn second_step_is_a_passkey(state: &AppState, user_id: i64) -> ApiResult<bool> {
    Ok(state.auth.two_step_required() && state.passkeys.any(user_id).await?)
}

fn passkey_needed() -> AppError {
    AppError::ForbiddenAs("passkey", "this server requires two-step sign-in: confirm it's you with a passkey".into())
}

/// The hash of the session `user` came with: confirmations are a person's,
/// at a browser, never an app's.
pub(crate) fn session_of(user: &AuthUser, token: Option<&str>) -> ApiResult<String> {
    match token {
        Some(token) if user.app.is_none() && user.compatibility.is_none() => Ok(hash_token(token)),
        _ => Err(AppError::forbidden("only a signed-in browser can do this")),
    }
}

/// Refuses what takes a recent confirmation ([`confirm`]) without one.
pub(crate) async fn confirmed(state: &AppState, user: &AuthUser, session: &str) -> ApiResult<()> {
    if sign_in::confirmed(&state.db, user.id, session).await? {
        return Ok(());
    }
    Err(AppError::ForbiddenAs("confirm", "confirm it's you first".into()))
}

/// The sign-in address the page that sent this is at, or why not.
pub(crate) fn address_of(state: &AppState, headers: &HeaderMap) -> ApiResult<String> {
    sign_in::listed_origin(headers, &state.settings.get().sign_in_addresses)
        .ok_or_else(|| AppError::ForbiddenAs("not_a_sign_in_address", NOT_LISTED.into()))
}

// ------------------------------------------------------------------ passkeys

/// `POST /api/auth/passkey/options`: a challenge to sign in with a passkey,
/// or to answer a second step or a confirmation with one, as
/// `PublicKeyCredentialRequestOptions` in JSON. Only from a page at one of
/// the sign-in addresses.
pub async fn passkey_options(
    State(state): State<AppState>,
    headers: HeaderMap,
    SourceIp(source): SourceIp,
) -> ApiResult<Json<Value>> {
    let origin = address_of(&state, &headers)?;
    Ok(Json(state.passkeys.sign_in_options(&origin, source)?))
}

/// `POST /api/auth/passkey {challenge, credential}`: signs in with a
/// passkey; nothing more is asked (it is user-verified, so two steps in
/// one).
pub async fn passkey_sign_in(
    State(state): State<AppState>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    SourceIp(source): SourceIp,
    Json(body): Json<Assertion>,
) -> ApiResult<Response> {
    // The assertion is bound to a sign-in address already; a session is
    // still only handed to Pley's own page, never another site's.
    if !sign_in::from_a_listed_page(&headers, &state.settings.get().sign_in_addresses) {
        return Err(AppError::forbidden("this request didn't come from Pley's page"));
    }
    let asserted = state.passkeys.assert(&state.auth.throttle, &body, None, source).await?;
    let (username, disabled): (String, bool) = sqlx::query_as("SELECT username, disabled FROM users WHERE id = ?")
        .bind(asserted.user_id)
        .fetch_one(&state.db.read)
        .await?;
    if disabled {
        return Err(AppError::forbidden("this account is disabled"));
    }
    tracing::info!("'{username}' signed in with a passkey");
    login_response(&state, asserted.user_id, &headers, ip.as_deref(), None).await
}

#[derive(Serialize)]
pub struct PasskeyList {
    passkeys: Vec<PasskeyDto>,
}

/// `GET /api/me/passkeys`: the account's passkeys.
pub async fn passkeys(
    State(state): State<AppState>,
    user: AuthUser,
    CurrentToken(token): CurrentToken,
) -> ApiResult<Json<PasskeyList>> {
    session_of(&user, token.as_deref())?;
    Ok(Json(PasskeyList { passkeys: state.passkeys.list(user.id).await? }))
}

/// `POST /api/me/passkeys/options`: a challenge to add a passkey, as
/// `PublicKeyCredentialCreationOptions` in JSON, for a confirmed session at
/// a sign-in address.
pub async fn passkey_registration_options(
    State(state): State<AppState>,
    user: AuthUser,
    CurrentToken(token): CurrentToken,
    SourceIp(source): SourceIp,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let session = session_of(&user, token.as_deref())?;
    signs_in_by_itself(&state, &user).await?;
    confirmed(&state, &user, &session).await?;
    let origin = address_of(&state, &headers)?;
    let server_name = state.settings.get().server_name.clone();
    Ok(Json(state.passkeys.registration_options(user.id, &session, &origin, &server_name, source).await?))
}

#[derive(Deserialize)]
pub struct NewPasskey {
    name: String,
    #[serde(flatten)]
    registration: Registration,
}

/// `POST /api/me/passkeys {name, challenge, credential}`: adds the passkey
/// the browser made.
pub async fn add_passkey(
    State(state): State<AppState>,
    user: AuthUser,
    CurrentToken(token): CurrentToken,
    Json(body): Json<NewPasskey>,
) -> ApiResult<(StatusCode, Json<PasskeyDto>)> {
    let session = session_of(&user, token.as_deref())?;
    signs_in_by_itself(&state, &user).await?;
    confirmed(&state, &user, &session).await?;
    let passkey = state.passkeys.register(user.id, &session, &body.registration, &body.name).await?;
    tracing::info!("'{}' added a passkey", user.username);
    Ok((StatusCode::CREATED, Json(passkey)))
}

/// `DELETE /api/me/passkeys/{id}`: removes a passkey, and signs the account
/// out everywhere but here, as a new password does: whoever had it may have
/// signed in with it. Not the last way the account signs in, nor, while the
/// server requires two-step sign-in, the last second step of an account
/// with no authenticator app.
pub async fn remove_passkey(
    State(state): State<AppState>,
    user: AuthUser,
    CurrentToken(token): CurrentToken,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    let session = session_of(&user, token.as_deref())?;
    confirmed(&state, &user, &session).await?;
    let mut tx = state.db.write.begin().await?;
    let found: Option<i64> = sqlx::query_scalar("SELECT id FROM passkeys WHERE id = ? AND user_id = ?")
        .bind(id)
        .bind(user.id)
        .fetch_optional(&mut *tx)
        .await?;
    if found.is_none() {
        return Err(AppError::not_found("no such passkey"));
    }
    let ways = sign_in::ways_in(&mut tx, user.id, state.settings.get().tailscale_sign_in).await?;
    if ways.count() <= 1 {
        return Err(AppError::conflict(
            "this is the only way this account signs in: add another passkey first, or ask an administrator for a \
             password",
        ));
    }
    // A password, a provider and Tailscale are one factor each: without an
    // authenticator app, the last passkey is the second step they need.
    let one_factor = ways.password || ways.provider || ways.tailscale;
    if state.auth.two_step_required() && one_factor && !ways.app && ways.passkeys == 1 {
        return Err(AppError::conflict(
            "this server requires two-step sign-in: set up an authenticator app before you remove your last passkey",
        ));
    }
    sqlx::query("DELETE FROM passkeys WHERE id = ?").bind(id).execute(&mut *tx).await?;
    crate::auth::sign_out_within(&mut tx, user.id, Some(&session)).await?;
    tx.commit().await?;
    state.oauth.forget_user(user.id);
    state.auth.forget_user(user.id);
    tracing::info!("'{}' removed a passkey, and was signed out everywhere else", user.username);
    Ok(StatusCode::NO_CONTENT)
}

/// Refuses managed profiles, which sign in through their household only.
pub(crate) async fn signs_in_by_itself(state: &AppState, user: &AuthUser) -> ApiResult<()> {
    let managed: bool =
        sqlx::query_scalar("SELECT managed FROM users WHERE id = ?").bind(user.id).fetch_one(&state.db.read).await?;
    if managed {
        return Err(AppError::forbidden("managed profiles are signed in to through their household"));
    }
    Ok(())
}
