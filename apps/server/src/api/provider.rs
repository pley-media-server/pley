//! Signing in with the server's OpenID Connect provider (see
//! [`crate::sign_in::provider`]): setting it up, starting a sign-in, the
//! provider's answer, the second step after it, and an account's link.

use axum::Json;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};

use super::accounts::{create_invited, valid_invite};
use super::auth::{can_set_up_two_step, login_response_by, owes_second_step, second_step};
use super::sign_in::{SignInStatus, confirm_kinds, confirmed, reached, session_of, signs_in_by_itself, status_of};
use crate::auth::{AdminUser, AuthUser, Began, ClientIp, CurrentToken, SourceIp, forwarded_https, validate_username};
use crate::error::{ApiResult, AppError};
use crate::settings::SettingsPatch;
use crate::sign_in::provider::{
    self, Answer, CALLBACK_PATH, MAX_FIELD, MAX_NAME, NewLink, Pending, Provider, Purpose, STATE_LIFETIME,
    TICKET_LIFETIME,
};
use crate::sign_in::{self, Strength, return_path};
use crate::state::AppState;

/// The cookie that binds a sign-in at the provider to the browser that
/// started it, and the one that holds its ticket for a second step.
const PROVIDER_COOKIE: &str = "pley_provider";
const PENDING_COOKIE: &str = "pley_pending";
/// Where Account shows how one signs in: the provider's answer to a link
/// or a confirmation comes back here.
const ACCOUNT: &str = "/account/security";
/// What accounts made with the provider have for a password: none.
const NO_PASSWORD: &str = "!provider";
/// The longest display name an invitation accepted with the provider
/// takes: as long as a username.
const DISPLAY_NAME_MAX: usize = 64;
const NOT_FOR_ADMINISTRATORS: &str =
    "administrators can't sign in with a provider reached over plain HTTP: anyone on its network could answer for it";

/// Whether `issuer` is reached over plain HTTP, where anyone on its network
/// can answer for it: administrators don't sign in, link or confirm there.
fn plain_http(issuer: &str) -> bool {
    issuer.starts_with("http://")
}

/// How a session the provider at `issuer` signs in began: one from a
/// provider over plain HTTP stays out of administrators' profiles.
fn began_at(issuer: &str) -> Began {
    if plain_http(issuer) { Began::PlainProvider } else { Began::Otherwise }
}

/// Whether `user_id` is an administrator's account.
async fn is_admin(state: &AppState, user_id: i64) -> Result<bool, &'static str> {
    sqlx::query_scalar::<_, bool>("SELECT is_admin FROM users WHERE id = ?")
        .bind(user_id)
        .fetch_optional(&state.db.read)
        .await
        .map_err(|_| "unavailable")
        .map(|admin| admin.unwrap_or(false))
}

/// Refuses an administrator's account at a plain-HTTP provider.
async fn not_an_administrator_over_http(state: &AppState, user: &AuthUser) -> ApiResult<()> {
    if user.account_admin && state.providers.get().await?.is_some_and(|p| plain_http(&p.issuer)) {
        return Err(AppError::ForbiddenAs("not_for_administrators", NOT_FOR_ADMINISTRATORS.into()));
    }
    Ok(())
}

/// A cookie's name: with `__Host-` at an https address, which pins it to
/// this host (no subdomain can set it) and to HTTPS.
fn cookie_name(base: &str, secure: bool) -> String {
    if secure { format!("__Host-{base}") } else { base.to_owned() }
}

fn cookie(base: &str, value: &str, secure: bool, same_site: &str, lifetime: std::time::Duration) -> String {
    let name = cookie_name(base, secure);
    let secure = if secure { "; Secure" } else { "" };
    format!("{name}={value}; Path=/; HttpOnly; SameSite={same_site}; Max-Age={}{secure}", lifetime.as_secs())
}

fn clear(base: &str, secure: bool) -> String {
    let name = cookie_name(base, secure);
    let secure = if secure { "; Secure" } else { "" };
    format!("{name}=; Path=/; HttpOnly; Max-Age=0{secure}")
}

/// The value of the cookie `name` among `headers`'.
fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(n, _)| *n == name)
        .map(|(_, value)| value.to_owned())
        .filter(|value| !value.is_empty())
}

fn is_https(address: &str) -> bool {
    address.starts_with("https://")
}

/// A `303 See Other` to a path of this server's, setting `cookies`.
fn see_other(location: &str, cookies: &[String]) -> Response {
    let mut response = (
        StatusCode::SEE_OTHER,
        [
            (header::LOCATION, location.to_owned()),
            (header::CACHE_CONTROL, "no-store".to_owned()),
            // The provider's answer carried a code.
            (header::REFERRER_POLICY, "no-referrer".to_owned()),
        ],
    )
        .into_response();
    for cookie in cookies {
        if let Ok(value) = HeaderValue::from_str(cookie) {
            response.headers_mut().append(header::SET_COOKIE, value);
        }
    }
    response
}

fn encoded(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

// ------------------------------------------------------------------ administration

/// The provider as Settings → Sign-in shows it.
#[derive(Serialize)]
pub struct Status {
    provider: Option<ProviderDto>,
    /// Accounts linked to someone there.
    linked: i64,
    /// The return addresses to register at the provider: one per public
    /// address.
    redirect_uris: Vec<String>,
}

#[derive(Serialize)]
pub struct ProviderDto {
    name: String,
    issuer: String,
    client_id: String,
    /// Whether a client secret is kept; it is never shown again.
    client_secret_set: bool,
}

/// The provider as set up (never its secret), for `GET /api/sign-in`.
pub(crate) async fn status(state: &AppState) -> ApiResult<Status> {
    let row: Option<(String, String, String, bool)> =
        sqlx::query_as("SELECT name, issuer, client_id, client_secret IS NOT NULL FROM sign_in_provider WHERE id = 1")
            .fetch_optional(&state.db.read)
            .await?;
    let linked: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM provider_links").fetch_one(&state.db.read).await?;
    let provider = row.map(|(name, issuer, client_id, client_secret_set)| ProviderDto {
        name,
        issuer,
        client_id,
        client_secret_set,
    });
    let redirect_uris =
        state.settings.get().public_addresses.iter().map(|address| format!("{address}{CALLBACK_PATH}")).collect();
    Ok(Status { provider, linked, redirect_uris })
}

#[derive(Deserialize)]
pub struct ProviderInput {
    name: String,
    issuer: String,
    client_id: String,
    /// Absent: the one kept stays. Empty: none (a public client).
    #[serde(default)]
    client_secret: Option<String>,
}

/// Text an administrator typed: trimmed, 1 to `max` characters, no control
/// characters.
fn field(value: &str, what: &str, max: usize) -> ApiResult<String> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > max || value.chars().any(char::is_control) {
        return Err(AppError::bad_request(format!("the {what} must be 1 to {max} characters")));
    }
    Ok(value.to_owned())
}

/// `PUT /api/sign-in-provider {name, issuer, client_id, client_secret?}`:
/// sets the provider up, once its issuer answers discovery as it should.
/// People sign in with it once it is turned on (the `provider_sign_in`
/// setting). Its issuer doesn't change while accounts are linked there:
/// links are to that issuer's people; and a new issuer takes the client
/// secret again.
pub async fn save_provider(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(body): Json<ProviderInput>,
) -> ApiResult<Json<SignInStatus>> {
    let name = field(&body.name, "name", MAX_NAME)?;
    let issuer = provider::issuer(&body.issuer).map_err(AppError::bad_request)?;
    let client_id = field(&body.client_id, "client ID", MAX_FIELD)?;
    let current = state.providers.get().await;
    let same_issuer = matches!(&current, Ok(Some(current)) if current.issuer == issuer);
    let client_secret = match body.client_secret {
        Some(secret) if secret.trim().is_empty() => None,
        Some(secret) => Some(field(&secret, "client secret", MAX_FIELD)?),
        // The secret kept goes only to the issuer it was given for: another
        // issuer's token endpoint would get it.
        None if !same_issuer && matches!(&current, Ok(Some(current)) if current.client_secret.is_some()) => {
            return Err(AppError::bad_request("enter the client secret again for the new issuer"));
        }
        None => match &current {
            Ok(current) => current.as_ref().and_then(|c| c.client_secret.clone()),
            Err(_) => return Err(AppError::bad_request("enter the client secret again")),
        },
    };
    state.providers.check(&issuer).await.map_err(|why| {
        AppError::bad_request(format!("{issuer} doesn't answer as an OpenID Connect provider: {why}"))
    })?;
    let mut tx = state.db.write.begin().await?;
    let other_issuer: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM provider_links WHERE issuer <> ?")
        .bind(&issuer)
        .fetch_one(&mut *tx)
        .await?;
    if other_issuer > 0 {
        return Err(AppError::conflict(
            "accounts are linked to the provider's people: remove the provider, which unlinks them, before you \
             change its issuer",
        ));
    }
    let provider = Provider { name, issuer, client_id, client_secret };
    state.providers.save(&mut tx, &provider).await?;
    tx.commit().await?;
    state.providers.forget();
    state.providers.warm(true).await;
    tracing::info!("'{}' set up the sign-in provider {}", admin.username, provider.issuer);
    Ok(Json(status_of(&state).await?))
}

/// `DELETE /api/sign-in-provider`: removes the provider and every link to
/// it, signing the linked accounts out (their sessions may have come from
/// it), and turns signing in with it off. Refused while an account signs
/// in with it alone.
pub async fn remove_provider(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    CurrentToken(token): CurrentToken,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.write.begin().await?;
    let only: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT COUNT(*) FROM provider_links l JOIN users u ON u.id = l.user_id
         WHERE u.password_hash LIKE '!%' AND NOT {}",
        sign_in::has_passkey("u")
    )))
    .fetch_one(&mut *tx)
    .await?;
    if only > 0 {
        return Err(AppError::conflict(format!(
            "{only} account(s) sign in only with the provider: give them a password (Settings → Users) or have them \
             add a passkey first"
        )));
    }
    let linked: Vec<i64> = sqlx::query_scalar("SELECT user_id FROM provider_links").fetch_all(&mut *tx).await?;
    sqlx::query("DELETE FROM provider_links").execute(&mut *tx).await?;
    sqlx::query("DELETE FROM sign_in_provider").execute(&mut *tx).await?;
    let here = token.as_deref().map(crate::auth::hash_token);
    for &user_id in &linked {
        let keep = if user_id == admin.id { here.as_deref() } else { None };
        crate::auth::sign_out_within(&mut tx, user_id, keep).await?;
    }
    tx.commit().await?;
    state.settings.update(&state.db, SettingsPatch { provider_sign_in: Some(false), ..Default::default() }).await?;
    state.providers.forget();
    for user_id in linked {
        state.oauth.forget_user(user_id);
        state.auth.forget_user(user_id);
    }
    tracing::info!("'{}' removed the sign-in provider", admin.username);
    Ok(StatusCode::NO_CONTENT)
}

// ------------------------------------------------------------------ signing in

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartPurpose {
    SignIn,
    Invite,
}

#[derive(Deserialize)]
pub struct Start {
    purpose: StartPurpose,
    /// Where to go once signed in: a path of this server's.
    #[serde(default)]
    return_to: Option<String>,
    /// For an invitation: its code, and the account's username and name.
    #[serde(default)]
    invite: Option<String>,
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    display_name: Option<String>,
}

#[derive(Serialize)]
pub struct StartAnswer {
    /// Where to send the browser: the provider's sign-in page.
    url: String,
}

/// The answer to a started sign-in: the provider's address, and the cookie
/// that binds it to this browser (`SameSite=Lax`: the provider's answer is
/// a navigation from its site).
fn started(address: &str, started: provider::Started) -> Response {
    let secure = is_https(address);
    let cookie = cookie(PROVIDER_COOKIE, &started.binding, secure, "Lax", STATE_LIFETIME);
    (
        [(header::SET_COOKIE, cookie), (header::CACHE_CONTROL, "no-store".to_owned())],
        Json(StartAnswer { url: started.url }),
    )
        .into_response()
}

/// `POST /api/auth/provider/start {purpose, return_to?, invite?, username?,
/// display_name?}`: starts signing in with the provider, or accepting an
/// invitation with it, from a page at one of the public addresses.
pub async fn start(
    State(state): State<AppState>,
    headers: HeaderMap,
    SourceIp(source): SourceIp,
    Json(body): Json<Start>,
) -> ApiResult<Response> {
    let address = reached(&state, &headers)?;
    let return_to = body.return_to.as_deref().and_then(return_path).unwrap_or_else(|| "/".to_owned());
    let purpose = match body.purpose {
        StartPurpose::SignIn => Purpose::SignIn,
        StartPurpose::Invite => {
            let code = body.invite.ok_or_else(|| AppError::bad_request("which invitation?"))?;
            let username = body.username.unwrap_or_default().trim().to_owned();
            validate_username(&username)?;
            valid_invite(&state, &code).await?;
            let taken: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users WHERE username = ?)")
                .bind(&username)
                .fetch_one(&state.db.read)
                .await?;
            if taken {
                return Err(AppError::conflict(format!("the username '{username}' is taken")));
            }
            if state.auth.two_step_required() {
                can_set_up_two_step(&state)?;
            }
            let display_name = body.display_name.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty());
            // Kept, with the username, until the provider answers.
            if display_name.as_ref().is_some_and(|name| name.chars().count() > DISPLAY_NAME_MAX) {
                return Err(AppError::bad_request(format!("a name is at most {DISPLAY_NAME_MAX} characters")));
            }
            Purpose::Invite { code, username, display_name }
        }
    };
    let begun = state.providers.start(&address, purpose, return_to, source).await?;
    Ok(started(&address, begun))
}

/// `GET /api/auth/provider/callback?state&code&iss | ?state&error`: the
/// provider's answer, a navigation from its site (so no session is read
/// here). It goes on to where the sign-in was headed, or back with
/// `provider_error`.
pub async fn callback(
    State(state): State<AppState>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    SourceIp(source): SourceIp,
    answer: Result<Query<Answer>, QueryRejection>,
) -> Response {
    let answer = answer.map(|Query(a)| a).unwrap_or_default();
    let key = format!("provider@{}", sign_in::source_of(source));
    let Ok(attempt) = state.auth.throttle.begin(&key) else {
        return see_other("/login?provider_error=busy", &[]);
    };
    let (pending, outcome) =
        state.providers.finish(&answer, |secure| cookie_value(&headers, &cookie_name(PROVIDER_COOKIE, secure))).await;
    let Some(pending) = pending else {
        attempt.failed();
        tracing::info!(
            "a sign-in with the provider was refused: {}",
            outcome.err().map(|e| e.to_string()).unwrap_or_default()
        );
        return see_other("/login?provider_error=expired", &[]);
    };
    let secure = is_https(&pending.address);
    let mut cookies = vec![clear(PROVIDER_COOKIE, secure)];
    let claims = match outcome {
        Ok(claims) => {
            attempt.succeeded();
            claims
        }
        Err(failure) => {
            if failure.counts() {
                attempt.failed();
            }
            tracing::info!("a sign-in with the provider didn't work: {failure}");
            return see_other(&failed_at(&pending, failure.code()), &cookies);
        }
    };
    // The issuer the ID token was checked against, and the provider was at
    // when the sign-in started.
    let issuer = pending.issuer.clone();
    let link = NewLink { issuer: &issuer, subject: &claims.subject, shown_as: claims.shown_as.as_deref() };
    let over_http = plain_http(&issuer);
    let admin_over_http = match &pending.purpose {
        Purpose::Link { user_id, .. } | Purpose::Confirm { user_id, .. } if over_http => {
            is_admin(&state, *user_id).await
        }
        _ => Ok(false),
    };
    match admin_over_http {
        Ok(false) => {}
        Ok(true) => return see_other(&failed_at(&pending, "not_for_administrators"), &cookies),
        Err(code) => return see_other(&failed_at(&pending, code), &cookies),
    }
    let done = match &pending.purpose {
        Purpose::SignIn => signed_in(&state, &pending, link, &headers, ip.as_deref(), source).await,
        Purpose::Link { user_id, session } => linked(&state, *user_id, session, link).await,
        Purpose::Confirm { user_id, session } => confirmed_as(&state, *user_id, session, link).await,
        Purpose::Invite { code, username, display_name } => {
            match create_invited(&state, code, username, display_name.as_deref(), NO_PASSWORD, Some(link)).await {
                Ok(id) => {
                    tracing::info!("'{username}' joined with an invitation and the sign-in provider");
                    go_on(&state, &pending, id, username, &headers, ip.as_deref(), source).await
                }
                Err(err) => Err(code_of(&err)),
            }
        }
    };
    match done {
        Ok((location, more)) => {
            cookies.extend(more);
            see_other(&location, &cookies)
        }
        Err(code) => see_other(&failed_at(&pending, code), &cookies),
    }
}

/// Where a sign-in for `pending` goes when it didn't work, saying `code`.
fn failed_at(pending: &Pending, code: &str) -> String {
    match &pending.purpose {
        Purpose::SignIn if pending.return_to != "/" => {
            format!("/login?provider_error={code}&next={}", encoded(&pending.return_to))
        }
        Purpose::SignIn => format!("/login?provider_error={code}"),
        Purpose::Link { .. } | Purpose::Confirm { .. } => format!("{ACCOUNT}?provider_error={code}"),
        Purpose::Invite { code: invite, .. } => format!("/invite/{}?provider_error={code}", encoded(invite)),
    }
}

/// The code a person is told for `err`, from making an account or a link.
fn code_of(err: &AppError) -> &'static str {
    match err {
        AppError::NotFound(_) => "invite",
        AppError::Conflict(_) => "taken",
        AppError::ConflictAs(code, _) => code,
        AppError::TooManyRequests(_) => "busy",
        _ => {
            tracing::warn!("a sign-in with the provider failed: {err}");
            "unavailable"
        }
    }
}

type Done = Result<(String, Vec<String>), &'static str>;

/// Signs in the account linked to `link`'s person.
async fn signed_in(
    state: &AppState,
    pending: &Pending,
    link: NewLink<'_>,
    headers: &HeaderMap,
    ip: Option<&str>,
    source: Option<std::net::IpAddr>,
) -> Done {
    let row: Option<(i64, String, bool, bool)> = sqlx::query_as(
        "SELECT u.id, u.username, u.disabled, u.is_admin FROM provider_links l JOIN users u ON u.id = l.user_id
         WHERE l.issuer = ? AND l.subject = ?",
    )
    .bind(link.issuer)
    .bind(link.subject)
    .fetch_optional(&state.db.read)
    .await
    .map_err(|_| "unavailable")?;
    let Some((user_id, username, disabled, admin)) = row else {
        tracing::info!("someone signed in at the provider whose account isn't linked to one of Pley's");
        return Err("not_linked");
    };
    if disabled {
        return Err("disabled");
    }
    if admin && plain_http(link.issuer) {
        tracing::info!("'{username}' was refused the sign-in provider: it is plain HTTP, and they're an administrator");
        return Err("not_for_administrators");
    }
    let _ = sqlx::query("UPDATE provider_links SET last_used_at = ?, shown_as = ? WHERE issuer = ? AND subject = ?")
        .bind(crate::util::now())
        .bind(link.shown_as)
        .bind(link.issuer)
        .bind(link.subject)
        .execute(&state.db.write)
        .await;
    go_on(state, pending, user_id, &username, headers, ip, source).await
}

/// Signs `user_id` in after the provider: a session, or a ticket for its
/// second step when it has one (or the server requires one), which the
/// sign-in page finishes with `POST /api/auth/continue`.
async fn go_on(
    state: &AppState,
    pending: &Pending,
    user_id: i64,
    username: &str,
    headers: &HeaderMap,
    ip: Option<&str>,
    source: Option<std::net::IpAddr>,
) -> Done {
    let secure = is_https(&pending.address);
    // The provider is one factor, whatever it says of how the person
    // signed in there.
    let began = began_at(&pending.issuer);
    if owes_second_step(state, user_id, Strength::One).await.map_err(|_| "unavailable")? {
        let ticket = state
            .providers
            .ticket(user_id, username, pending.return_to.clone(), secure, began, source)
            .map_err(|_| "busy")?;
        let cookie = cookie(PENDING_COOKIE, &ticket, secure, "Strict", TICKET_LIFETIME);
        let location = format!("/login?continue=provider&next={}", encoded(&pending.return_to));
        return Ok((location, vec![cookie]));
    }
    let agent = headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok());
    let token = state.auth.create_session_by(user_id, agent, ip, began).await.map_err(|err| match err {
        // Made an administrator since the provider answered.
        AppError::Forbidden(_) if began != Began::Otherwise => "not_for_administrators",
        _ => "unavailable",
    })?;
    tracing::info!("'{username}' signed in with the sign-in provider");
    let session = crate::auth::session_cookie(&token, secure || forwarded_https(headers));
    Ok((pending.return_to.clone(), vec![session]))
}

/// Links `user_id`, whose session `session` started it, to `link`'s person.
async fn linked(state: &AppState, user_id: i64, session: &str, link: NewLink<'_>) -> Done {
    let mut tx = state.db.write.begin().await.map_err(|_| "unavailable")?;
    let here: Option<String> = sqlx::query_scalar(
        "SELECT u.username FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.token_hash = ? AND s.user_id = ?",
    )
    .bind(session)
    .bind(user_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|_| "unavailable")?;
    let Some(username) = here else { return Err("signed_out") };
    provider::add_link(&mut tx, user_id, link).await.map_err(|err| code_of(&err))?;
    tx.commit().await.map_err(|_| "unavailable")?;
    tracing::info!("'{username}' linked their account to the sign-in provider");
    Ok((format!("{ACCOUNT}?provider=linked"), Vec::new()))
}

/// Confirms the session `session` of `user_id`, when `link`'s person is
/// the one the account is linked to. The provider is one factor, as at
/// sign-in: an account with two-step sign-in is only half confirmed, and
/// gives its code to `POST /api/me/confirm` next, from Account. What a
/// provider over plain HTTP confirms is marked so: it adds no passkey and
/// sets no PIN.
async fn confirmed_as(state: &AppState, user_id: i64, session: &str, link: NewLink<'_>) -> Done {
    let linked: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM provider_links l JOIN sessions s ON s.user_id = l.user_id
                        WHERE l.user_id = ? AND l.issuer = ? AND l.subject = ? AND s.token_hash = ?)",
    )
    .bind(user_id)
    .bind(link.issuer)
    .bind(link.subject)
    .bind(session)
    .fetch_one(&state.db.read)
    .await
    .map_err(|_| "unavailable")?;
    if !linked {
        return Err("not_linked");
    }
    if owes_second_step(state, user_id, Strength::One).await.map_err(|_| "unavailable")? {
        state.providers.half_confirm(session, user_id, plain_http(link.issuer));
        return Ok((format!("{ACCOUNT}?provider=second_step"), Vec::new()));
    }
    sign_in::confirm(&state.db, session, plain_http(link.issuer)).await.map_err(|_| "unavailable")?;
    Ok((format!("{ACCOUNT}?provider=confirmed"), Vec::new()))
}

#[derive(Deserialize)]
pub struct Continue {
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    setup_id: Option<String>,
}

/// `POST /api/auth/continue {code?, setup_id?}`: the second step of a
/// sign-in with the provider, as `POST /api/auth/login` takes it after a
/// password, with the ticket in this browser's cookie. Asked with none, it
/// says which step it is (`two_step`, `two_step_setup`), or that the
/// account signs in with its passkey (`use_passkey`).
pub async fn continue_sign_in(
    State(state): State<AppState>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Json(body): Json<Continue>,
) -> ApiResult<Response> {
    reached(&state, &headers)?;
    let expired = || AppError::ForbiddenAs("expired", "this sign-in took too long: sign in again".into());
    let (value, secure) = [true, false]
        .into_iter()
        .find_map(|secure| cookie_value(&headers, &cookie_name(PENDING_COOKIE, secure)).map(|v| (v, secure)))
        .ok_or_else(expired)?;
    let ticket = state.providers.ticket_of(&value).filter(|t| t.secure == secure).ok_or_else(expired)?;
    let disabled: bool = sqlx::query_scalar("SELECT disabled FROM users WHERE id = ?")
        .bind(ticket.user_id)
        .fetch_optional(&state.db.read)
        .await?
        .unwrap_or(true);
    if disabled {
        state.providers.spend(&value);
        return Err(AppError::forbidden("this account is disabled"));
    }
    let codes = second_step(
        &state,
        ticket.user_id,
        &ticket.username,
        Strength::One,
        body.code.as_deref(),
        body.setup_id.as_deref(),
    )
    .await?;
    state.providers.spend(&value);
    tracing::info!("'{}' signed in with the sign-in provider and a second step", ticket.username);
    // The second step doesn't change how the sign-in began.
    let mut response = login_response_by(&state, ticket.user_id, &headers, ip.as_deref(), codes, ticket.began).await?;
    if let Ok(clear) = HeaderValue::from_str(&clear(PENDING_COOKIE, secure)) {
        response.headers_mut().append(header::SET_COOKIE, clear);
    }
    Ok(response)
}

// ------------------------------------------------------------------ an account's link

#[derive(Serialize, sqlx::FromRow)]
pub struct LinkDto {
    /// What the person is called at the provider: a label for its owner,
    /// never matched against anything.
    shown_as: Option<String>,
    created_at: i64,
    last_used_at: Option<i64>,
}

/// The provider's name and whom at it `user`'s account is linked to, for
/// `GET /api/me/sign-in`: `None` while no provider is on, and for an
/// administrator at a plain-HTTP one.
pub(crate) async fn mine(state: &AppState, user: &AuthUser) -> ApiResult<Option<(String, Option<LinkDto>)>> {
    let Ok(provider) = state.providers.active().await else { return Ok(None) };
    if user.account_admin && plain_http(&provider.issuer) {
        return Ok(None);
    }
    let link: Option<LinkDto> =
        sqlx::query_as("SELECT shown_as, created_at, last_used_at FROM provider_links WHERE user_id = ?")
            .bind(user.id)
            .fetch_optional(&state.db.read)
            .await?;
    Ok(Some((provider.name, link)))
}

/// `POST /api/me/provider/link`: starts linking the account to someone at
/// the provider, for a confirmed session at a public address. The
/// provider's answer comes back to Account.
pub async fn link(
    State(state): State<AppState>,
    user: AuthUser,
    CurrentToken(token): CurrentToken,
    SourceIp(source): SourceIp,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let session = session_of(&user, token.as_deref())?;
    signs_in_by_itself(&state, &user).await?;
    not_an_administrator_over_http(&state, &user).await?;
    confirmed(&state, &user, &session).await?;
    let address = reached(&state, &headers)?;
    let purpose = Purpose::Link { user_id: user.id, session };
    let begun = state.providers.start(&address, purpose, ACCOUNT.to_owned(), source).await?;
    Ok(started(&address, begun))
}

/// `POST /api/me/provider/confirm`: confirms who is using this session by
/// signing in again at the provider as the person the account is linked
/// to, from a public address. The provider's answer comes back to Account,
/// and the session is confirmed as `POST /api/me/confirm` does, or half
/// confirmed until the account's code (see [`confirmed_as`]). Only for an
/// account that confirms so ([`confirm_kinds`]).
pub async fn confirm(
    State(state): State<AppState>,
    user: AuthUser,
    CurrentToken(token): CurrentToken,
    SourceIp(source): SourceIp,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let session = session_of(&user, token.as_deref())?;
    let linked: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM provider_links WHERE user_id = ?)")
        .bind(user.id)
        .fetch_one(&state.db.read)
        .await?;
    if !linked {
        return Err(AppError::not_found("this account isn't linked to the sign-in provider"));
    }
    not_an_administrator_over_http(&state, &user).await?;
    // An account that signs in with its passkey confirms with it: the
    // provider and no code would be less than its sign-in takes.
    if state.providers.on() && !confirm_kinds(&state, &user).await?.contains(&"provider") {
        return Err(super::auth::use_passkey());
    }
    let address = reached(&state, &headers)?;
    let purpose = Purpose::Confirm { user_id: user.id, session };
    let begun = state.providers.start(&address, purpose, ACCOUNT.to_owned(), source).await?;
    Ok(started(&address, begun))
}

/// `DELETE /api/me/provider`: unlinks the account from the provider, and
/// signs it out everywhere but here, as a new password does. Not when it
/// is the only way the account signs in.
pub async fn unlink(
    State(state): State<AppState>,
    user: AuthUser,
    CurrentToken(token): CurrentToken,
) -> ApiResult<StatusCode> {
    let session = session_of(&user, token.as_deref())?;
    confirmed(&state, &user, &session).await?;
    let mut tx = state.db.write.begin().await?;
    let linked: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM provider_links WHERE user_id = ?)")
        .bind(user.id)
        .fetch_one(&mut *tx)
        .await?;
    if !linked {
        return Err(AppError::not_found("this account isn't linked to the sign-in provider"));
    }
    let ways = sign_in::ways_in(&mut tx, user.id, &state.settings.get()).await?;
    if ways.provider && ways.count() <= 1 {
        return Err(AppError::conflict(
            "the provider is the only way this account signs in: add a passkey first, or ask an administrator for a \
             password",
        ));
    }
    sqlx::query("DELETE FROM provider_links WHERE user_id = ?").bind(user.id).execute(&mut *tx).await?;
    crate::auth::sign_out_within(&mut tx, user.id, Some(&session)).await?;
    tx.commit().await?;
    state.oauth.forget_user(user.id);
    state.auth.forget_user(user.id);
    state.providers.forget_user(user.id);
    tracing::info!(
        "'{}' unlinked their account from the sign-in provider, and was signed out everywhere else",
        user.username
    );
    Ok(StatusCode::NO_CONTENT)
}
