//! Ways to sign in (see [`crate::sign_in`]): which ones a page is offered,
//! an account's own, confirming who one is before changing them, passkeys,
//! and what an administrator sees of them all.

use std::net::IpAddr;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::Response;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::auth::{login_response, second_step, use_passkey};
use super::tailscale::Over;
use super::{provider, tailscale};
use crate::auth::{AdminUser, AuthUser, ClientIp, CurrentToken, SourceIp, hash_token, verify_password};
use crate::error::{ApiResult, AppError};
use crate::sign_in::passkeys::{Assertion, PasskeyDto, Registration};
use crate::sign_in::{self, CONFIRM_SECS, NOT_LISTED, Strength};
use crate::state::AppState;
use crate::util::now;

const NOT_OVER_HTTP: &str = "a provider reached over plain HTTP doesn't confirm you for a new passkey or PIN: \
    confirm with your password or a passkey you have";
const ONLY_OVER_HTTP: &str = "a provider reached over plain HTTP doesn't confirm you for a new passkey or PIN: \
    an administrator can give this account a password";

// ------------------------------------------------------------------ what a page is offered

/// A way to sign in that a page is offered. Apps skip the kinds they don't
/// know.
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Offered {
    /// As the person this device belongs to on the tailnet, whose account
    /// is linked.
    Tailscale {
        #[serde(rename = "as")]
        who: String,
    },
    Password,
    Passkey,
    /// The sign-in provider, by the name on its button.
    Provider {
        name: String,
    },
}

#[derive(Serialize)]
pub struct Options {
    /// In the order the page shows them.
    methods: Vec<Offered>,
}

/// `POST /api/auth/options`: the ways to sign in this page is offered,
/// which it shows as they come. A password always; a passkey and the
/// provider when they are on and the page is at a public address
/// ([`sign_in::reached_origin`]: a `POST`, since a page's `GET` to its own
/// server carries no `Origin`); Tailscale when it is on and this connection
/// comes from a person whose account is linked. Another site's page is told
/// of the password only. Nothing here depends on a name someone typed, and
/// no challenge is made.
pub async fn options(State(state): State<AppState>, over: Over, headers: HeaderMap) -> Json<Options> {
    let mut methods = Vec::new();
    if let Some(who) = tailscale::offered(&state, over, &headers).await {
        methods.push(Offered::Tailscale { who });
    }
    methods.push(Offered::Password);
    let settings = state.settings.get();
    if let Some(origin) = sign_in::reached_origin(&headers, &settings) {
        if settings.passkey_sign_in && has_a_name(&origin) {
            methods.push(Offered::Passkey);
        }
        if let Some(name) = state.providers.shown_name().await {
            methods.push(Offered::Provider { name });
        }
    }
    Json(Options { methods })
}

/// Whether the public address `origin` is a name, not an IP address:
/// browsers make passkeys for names only.
fn has_a_name(origin: &str) -> bool {
    sign_in::host_of(origin).is_some_and(|host| host.parse::<IpAddr>().is_err())
}

// ------------------------------------------------------------------ an account's own

/// A way to sign in the server has on, as an account sees its own.
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Mine {
    Password {
        /// Whether the account has one.
        set: bool,
    },
    Passkey {
        passkeys: Vec<PasskeyDto>,
    },
    Provider {
        name: String,
        link: Option<provider::LinkDto>,
    },
    Tailscale {
        /// Who this connection comes from on the tailnet, when it can link.
        here: Option<String>,
        link: Option<tailscale::LinkDto>,
    },
}

#[derive(Serialize)]
pub struct MySignIn {
    methods: Vec<Mine>,
    /// Where passkeys and the provider work.
    public_addresses: Vec<String>,
    /// The ways this account confirms who is using it ([`confirm`]).
    confirm_with: Vec<&'static str>,
}

/// `GET /api/me/sign-in`: the ways to sign in the server has on, each with
/// what this account has of it, and how the account confirms who is using
/// it. A managed profile has none.
pub async fn mine(
    State(state): State<AppState>,
    user: AuthUser,
    CurrentToken(token): CurrentToken,
    over: Over,
    headers: HeaderMap,
) -> ApiResult<Json<MySignIn>> {
    session_of(&user, token.as_deref())?;
    let settings = state.settings.get();
    let public_addresses = settings.public_addresses.clone();
    let (has_password, managed): (bool, bool) =
        sqlx::query_as("SELECT password_hash NOT LIKE '!%', managed FROM users WHERE id = ?")
            .bind(user.id)
            .fetch_one(&state.db.read)
            .await?;
    if managed {
        return Ok(Json(MySignIn { methods: Vec::new(), public_addresses, confirm_with: Vec::new() }));
    }
    let mut methods = vec![Mine::Password { set: has_password }];
    if settings.passkey_sign_in {
        methods.push(Mine::Passkey { passkeys: state.passkeys.list(user.id).await? });
    }
    if let Some((name, link)) = provider::mine(&state, &user).await? {
        methods.push(Mine::Provider { name, link });
    }
    if let Some((here, link)) = tailscale::mine(&state, &user, over, &headers).await? {
        methods.push(Mine::Tailscale { here, link });
    }
    let confirm_with = confirm_kinds(&state, &user).await?;
    Ok(Json(MySignIn { methods, public_addresses, confirm_with }))
}

// ------------------------------------------------------------------ confirming who one is

#[derive(Deserialize)]
pub struct Confirmation {
    #[serde(default)]
    password: Option<String>,
    /// With the password, for an account with two-step sign-in; alone,
    /// after signing in again at the provider.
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

/// The ways `user`'s account confirms who is using it, each what signing
/// in with it takes: `password` (with the code of an account that has
/// two-step sign-in), `passkey`, `provider` (then the account's code).
/// Tailscale never confirms: being on a linked device is no act of the
/// person's. The passkey and the provider work at a public address only.
pub(crate) async fn confirm_kinds(state: &AppState, user: &AuthUser) -> ApiResult<Vec<&'static str>> {
    let settings = state.settings.get();
    let mut conn = state.db.read.acquire().await?;
    let managed: bool =
        sqlx::query_scalar("SELECT managed FROM users WHERE id = ?").bind(user.id).fetch_one(&mut *conn).await?;
    if managed {
        return Ok(Vec::new());
    }
    let ways = sign_in::ways_in(&mut conn, user.id, &settings).await?;
    let required = state.auth.two_step_required();
    let mut kinds = Vec::new();
    // On a server that requires two-step sign-in, an account with a
    // passkey and no authenticator app signs in with the passkey: one
    // factor alone confirms nothing for it.
    let by_passkey_only = required && !ways.app && ways.passkeys > 0;
    if ways.password && !by_passkey_only {
        kinds.push("password");
    }
    if ways.passkeys > 0 {
        kinds.push("passkey");
    }
    if ways.provider && !by_passkey_only {
        kinds.push("provider");
    }
    Ok(kinds)
}

/// `POST /api/me/confirm {password, code?} | {passkey} | {code}`: confirms
/// who is using this session, for the next minutes: the account's password
/// and its code when it has two-step sign-in, or one of its passkeys, or,
/// after signing in again at the provider ([`super::provider::confirm`]),
/// the account's code. Never less than signing in takes. Only a session can
/// be confirmed.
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
    let mut by_plain_provider = false;
    if let Some(answer) = &body.passkey {
        state.passkeys.assert(&state.auth.throttle, answer, Some(user.id), source).await?;
        state.providers.finish_half(&session);
    } else if let Some(plain_http) =
        state.providers.half_confirmed(&session, user.id).filter(|_| body.password.is_none())
    {
        // The provider answered for the person: the account's code now.
        by_plain_provider = plain_http;
        if !state.two_step.is_on(user.id).await? {
            return Err(use_passkey());
        }
        state.two_step.check(&state.auth.throttle, user.id, body.code.as_deref()).await?;
        state.providers.finish_half(&session);
    } else {
        if hash.starts_with('!') {
            return Err(AppError::forbidden("this account has no password: confirm it's you another way"));
        }
        let attempt = state.auth.throttle.begin(&format!("confirm:{}", user.id))?;
        if !verify_password(body.password.unwrap_or_default(), hash).await? {
            attempt.failed();
            return Err(AppError::forbidden("the password is wrong"));
        }
        attempt.succeeded();
        if state.two_step.is_on(user.id).await? {
            state.two_step.check(&state.auth.throttle, user.id, body.code.as_deref()).await?;
        } else if signs_in_with_its_passkey(&state, user.id).await? {
            return Err(use_passkey());
        }
    }
    sign_in::confirm(&state.db, &session, by_plain_provider).await?;
    Ok(Json(Confirmed { confirmed_until: now() + CONFIRM_SECS }))
}

/// Whether `user_id`, which has no authenticator app, signs in with its
/// passkey rather than its password: the server requires two-step sign-in,
/// and a passkey is the account's.
pub(crate) async fn signs_in_with_its_passkey(state: &AppState, user_id: i64) -> ApiResult<bool> {
    Ok(state.auth.two_step_required() && state.passkeys.any(user_id).await?)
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

/// [`confirmed`], for adding a passkey: not on the word of a provider
/// reached over plain HTTP, which anyone on its network can give. A passkey
/// signs in long after, by itself, and as an administrator once the account
/// is made one. The account's password or a passkey it has confirms it
/// instead, asked for as a first confirmation is (`confirm`); an account
/// with neither is told it has no way to (`confirm_another_way`).
async fn confirmed_for_a_passkey(state: &AppState, user: &AuthUser, session: &str) -> ApiResult<()> {
    confirmed(state, user, session).await?;
    not_a_plain_providers_word(state, user, session).await
}

/// Refuses what only the word of a provider reached over plain HTTP
/// confirmed in `session`, for what lasts past it: a new passkey, and the
/// PIN of an account without a password ([`super::accounts::set_my_pin`]).
pub(crate) async fn not_a_plain_providers_word(state: &AppState, user: &AuthUser, session: &str) -> ApiResult<()> {
    if sign_in::confirmed_by_plain_provider(&state.db, session).await? {
        let another = confirm_kinds(state, user).await?.iter().any(|kind| *kind != "provider");
        return Err(if another {
            AppError::ForbiddenAs("confirm", NOT_OVER_HTTP.into())
        } else {
            AppError::ForbiddenAs("confirm_another_way", ONLY_OVER_HTTP.into())
        });
    }
    Ok(())
}

/// The public address the page that sent this is at
/// ([`sign_in::reached_origin`]), or why not.
pub(crate) fn reached(state: &AppState, headers: &HeaderMap) -> ApiResult<String> {
    sign_in::reached_origin(headers, &state.settings.get())
        .ok_or_else(|| AppError::ForbiddenAs("not_a_public_address", NOT_LISTED.into()))
}

// ------------------------------------------------------------------ passkeys

/// `POST /api/auth/passkey/options`: a challenge to sign in with a passkey,
/// or to confirm who one is with one, as
/// `PublicKeyCredentialRequestOptions` in JSON. Only from a page at one of
/// the public addresses, while passkeys are on.
pub async fn passkey_options(
    State(state): State<AppState>,
    headers: HeaderMap,
    SourceIp(source): SourceIp,
) -> ApiResult<Json<Value>> {
    let origin = reached(&state, &headers)?;
    Ok(Json(state.passkeys.sign_in_options(&origin, source)?))
}

/// `POST /api/auth/passkey {challenge, credential}`: signs in with a
/// passkey; nothing more is asked (it is user-verified, so two steps in
/// one, [`Strength::Two`]).
pub async fn passkey_sign_in(
    State(state): State<AppState>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    SourceIp(source): SourceIp,
    Json(body): Json<Assertion>,
) -> ApiResult<Response> {
    // The assertion is bound to a public address already; a session is
    // still only handed to Pley's own page there, never another site's.
    reached(&state, &headers)?;
    let asserted = state.passkeys.assert(&state.auth.throttle, &body, None, source).await?;
    let (username, disabled): (String, bool) = sqlx::query_as("SELECT username, disabled FROM users WHERE id = ?")
        .bind(asserted.user_id)
        .fetch_one(&state.db.read)
        .await?;
    if disabled {
        return Err(AppError::forbidden("this account is disabled"));
    }
    let codes = second_step(&state, asserted.user_id, &username, Strength::Two, None, None).await?;
    tracing::info!("'{username}' signed in with a passkey");
    login_response(&state, asserted.user_id, &headers, ip.as_deref(), codes).await
}

/// `POST /api/me/passkeys/options`: a challenge to add a passkey, as
/// `PublicKeyCredentialCreationOptions` in JSON, for a confirmed session at
/// a public address.
pub async fn passkey_registration_options(
    State(state): State<AppState>,
    user: AuthUser,
    CurrentToken(token): CurrentToken,
    SourceIp(source): SourceIp,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let session = session_of(&user, token.as_deref())?;
    signs_in_by_itself(&state, &user).await?;
    confirmed_for_a_passkey(&state, &user, &session).await?;
    let origin = reached(&state, &headers)?;
    let server_name = state.settings.get().server_name.clone();
    Ok(Json(state.passkeys.registration_options(user.id, &session, &origin, &server_name, source).await?))
}

/// `POST /api/me/passkeys {challenge, credential}`: adds the passkey the
/// browser made, named after that browser as a signed-in device is.
pub async fn add_passkey(
    State(state): State<AppState>,
    user: AuthUser,
    CurrentToken(token): CurrentToken,
    headers: HeaderMap,
    Json(body): Json<Registration>,
) -> ApiResult<(StatusCode, Json<PasskeyDto>)> {
    let session = session_of(&user, token.as_deref())?;
    signs_in_by_itself(&state, &user).await?;
    confirmed_for_a_passkey(&state, &user, &session).await?;
    let agent = headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok());
    let passkey = state.passkeys.register(user.id, &session, &body, agent).await?;
    tracing::info!("'{}' added a passkey", user.username);
    Ok((StatusCode::CREATED, Json(passkey)))
}

/// `DELETE /api/me/passkeys/{id}`: removes a passkey, and signs the account
/// out everywhere but here, as a new password does: whoever had it may have
/// signed in with it. Not the last way the account signs in, nor, while the
/// server requires two-step sign-in, the last passkey of an account with no
/// authenticator app, which signs in with it.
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
    let ways = sign_in::ways_in(&mut tx, user.id, &state.settings.get()).await?;
    if ways.passkeys > 0 && ways.count() <= 1 {
        return Err(AppError::conflict(
            "this is the only way this account signs in: add another passkey first, or ask an administrator for a \
             password",
        ));
    }
    // A password, a provider and Tailscale are one factor each: without an
    // authenticator app, the last passkey is what the account signs in with.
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

// ------------------------------------------------------------------ administration

/// A way to sign in as Settings → Sign-in shows it.
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Status {
    Password,
    Passkey {
        on: bool,
    },
    Provider {
        on: bool,
        #[serde(flatten)]
        status: provider::Status,
    },
    Tailscale {
        on: bool,
        #[serde(flatten)]
        status: tailscale::Status,
    },
}

#[derive(Serialize)]
pub struct SignInStatus {
    public_addresses: Vec<String>,
    methods: Vec<Status>,
}

pub(crate) async fn status_of(state: &AppState) -> ApiResult<SignInStatus> {
    let settings = state.settings.get();
    Ok(SignInStatus {
        public_addresses: settings.public_addresses.clone(),
        methods: vec![
            Status::Password,
            Status::Passkey { on: settings.passkey_sign_in },
            Status::Provider { on: settings.provider_sign_in, status: provider::status(state).await? },
            Status::Tailscale { on: settings.tailscale_sign_in, status: tailscale::status(state).await? },
        ],
    })
}

/// `GET /api/sign-in`: every way to sign in as the server has it: whether
/// it is on (the `…_sign_in` settings), the provider as set up (never its
/// secret) with the return addresses to register there, the server's
/// `tailscaled` as Pley sees it, and how many accounts are linked to each.
pub async fn status(State(state): State<AppState>, _admin: AdminUser) -> ApiResult<Json<SignInStatus>> {
    Ok(Json(status_of(&state).await?))
}
