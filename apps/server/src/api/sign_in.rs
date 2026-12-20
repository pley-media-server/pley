//! Confirming who one is before changing how one signs in (see
//! [`crate::sign_in`]).

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};

use crate::auth::{AuthUser, CurrentToken, hash_token, verify_password};
use crate::error::{ApiResult, AppError};
use crate::sign_in::{self, CONFIRM_SECS};
use crate::state::AppState;
use crate::util::now;

#[derive(Deserialize)]
pub struct Confirmation {
    #[serde(default)]
    password: Option<String>,
    /// With the password, for an account with two-step sign-in.
    #[serde(default)]
    code: Option<String>,
}

#[derive(Serialize)]
pub struct Confirmed {
    /// Until when the session may add and remove ways to sign in.
    confirmed_until: i64,
}

/// `POST /api/me/confirm {password, code?}`: confirms who is using this
/// session, for the next minutes: the account's password, and its second
/// step when it has one. Only a session can be confirmed.
pub async fn confirm(
    State(state): State<AppState>,
    user: AuthUser,
    CurrentToken(token): CurrentToken,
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
    if hash.starts_with('!') {
        return Err(AppError::forbidden("this account has no password: confirm it's you with a passkey"));
    }
    let attempt = state.auth.throttle.begin(&format!("confirm:{}", user.id))?;
    if !verify_password(body.password.unwrap_or_default(), hash).await? {
        attempt.failed();
        return Err(AppError::forbidden("the password is wrong"));
    }
    attempt.succeeded();
    state.two_step.check(&state.auth.throttle, user.id, body.code.as_deref()).await?;
    sign_in::confirm(&state.db, &session).await?;
    Ok(Json(Confirmed { confirmed_until: now() + CONFIRM_SECS }))
}

/// The hash of the session `user` came with: confirmations are a person's,
/// at a browser, never an app's.
pub(crate) fn session_of(user: &AuthUser, token: Option<&str>) -> ApiResult<String> {
    match token {
        Some(token) if user.app.is_none() && user.compatibility.is_none() => Ok(hash_token(token)),
        _ => Err(AppError::forbidden("only a signed-in browser can do this")),
    }
}
