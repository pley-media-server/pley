//! Signing in with an OpenID Connect provider (OpenID Connect Core 1.0 and
//! Discovery 1.0, the authorization code flow with PKCE, RFC 7636), one per
//! server, which an administrator sets up.
//!
//! * **Off until turned on** (`provider_sign_in`), once it is set up.
//! * **Where it answers.** The return address is a public address's
//!   [`CALLBACK_PATH`], picked by the page's `Origin` from the list (see
//!   [`super`]), and kept with the sign-in: the token request sends that
//!   same address. Nothing comes from `Host` or `X-Forwarded-Proto`.
//! * **One browser, once.** A sign-in has a state, a nonce and a PKCE
//!   verifier (32 random bytes each), and is bound to the browser that
//!   started it by a cookie of its own (`__Host-pley_provider`, one use,
//!   10 minutes). The state is taken out before anything else is checked,
//!   so it answers once whatever happens. At most [`MAX_PER_ADDRESS`] wait
//!   from one address (an IPv6 /64), and [`MAX_PENDING`] in all, the oldest
//!   going to make room.
//! * **Fetching.** Discovery, the JWK set and the token request go out as
//!   `oauth/fetch.rs` fetches client documents: no proxy, no redirects, no
//!   compression, timeouts, bounded answers (64 KiB, the JWK set 256 KiB),
//!   and public addresses only, except the issuer's own host, which an
//!   administrator typed. Plain HTTP only for an issuer on a private
//!   address (and every address its name has must be private). Discovery's
//!   `issuer` must be the configured issuer byte for byte; it and the JWK
//!   set are kept an hour, and a key id the set doesn't have fetches it
//!   again at most once a minute.
//! * **The ID token** is checked by [`super::jws`]; the provider's access
//!   token is never kept. Only `openid profile email` is asked for, and
//!   only to show the person whom an account is linked to.
//! * **Linking** is by issuer and subject only, never by an email address
//!   or a name, and only from the account itself (after it confirmed who it
//!   is) or by accepting an invitation. Signing in again as the linked
//!   person confirms who is using a session, as a password does.
//! * **A provider is one factor.** An account with two-step sign-in, or on
//!   a server that requires it, gets a ticket instead of a session (one
//!   use, 5 minutes, in `__Host-pley_pending`) and finishes signing in with
//!   its code.
//! * **The client secret** is sealed with a key derived from `secret.key`,
//!   is never shown again once saved, and never goes to the log.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use dashmap::DashMap;
use parking_lot::Mutex;
use reqwest::StatusCode;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{self, HeaderMap, HeaderValue};
use ring::aead::{self, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::hmac;
use serde_json::Value;
use sha2::{Digest, Sha256};
use url::Url;

use super::jws::{self, Claims, Expected, Jwk};
use crate::auth::Began;
use crate::db::Db;
use crate::error::AppError;
use crate::oauth::fetch::is_public;
use crate::settings::SettingsStore;
use crate::util::now;

/// Where the provider sends people back, under a public address.
pub const CALLBACK_PATH: &str = "/api/auth/provider/callback";
/// How long a sign-in at the provider may take.
pub const STATE_LIFETIME: Duration = Duration::from_secs(10 * 60);
/// How long a sign-in waits for its second step.
pub const TICKET_LIFETIME: Duration = Duration::from_secs(5 * 60);
/// Sign-ins (or tickets) waiting, in all.
pub const MAX_PENDING: usize = 1_000;
/// Sign-ins (or tickets) waiting from one address.
pub const MAX_PER_ADDRESS: usize = 20;
/// Answers to a second step a ticket takes.
const MAX_TICKET_TRIES: u32 = 10;
const MAX_DISCOVERY: usize = 64 * 1024;
const MAX_JWKS: usize = 256 * 1024;
const MAX_TOKEN_ANSWER: usize = 64 * 1024;
/// How long discovery and the JWK set are kept.
const KEPT: Duration = Duration::from_secs(60 * 60);
/// How often an unknown key id may fetch the JWK set again.
const REFETCH_AFTER: Duration = Duration::from_secs(60);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const TIMEOUT: Duration = Duration::from_secs(10);
/// The longest issuer, client id or client secret.
pub const MAX_FIELD: usize = 2048;
/// The longest name shown on the sign-in button.
pub const MAX_NAME: usize = 64;
const SECRET_PURPOSE: &[u8] = b"pley sign-in provider client secret";
const SECRET_AAD: &[u8] = b"pley-oidc-client-secret";

/// The provider as an administrator set it up, its secret opened.
#[derive(Clone, PartialEq, Eq)]
pub struct Provider {
    pub name: String,
    pub issuer: String,
    pub client_id: String,
    pub client_secret: Option<String>,
}

impl std::fmt::Debug for Provider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Provider")
            .field("name", &self.name)
            .field("issuer", &self.issuer)
            .field("client_secret", &self.client_secret.as_ref().map(|_| "…"))
            .finish_non_exhaustive()
    }
}

/// What a sign-in at the provider is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Purpose {
    SignIn,
    /// Linking `user_id`, from the confirmed session whose token hashes to
    /// `session`.
    Link {
        user_id: i64,
        session: String,
    },
    /// Confirming who is using the session `session` of `user_id`, by
    /// signing in again as the person it is linked to.
    Confirm {
        user_id: i64,
        session: String,
    },
    /// Making an account with the invitation `code`.
    Invite {
        code: String,
        username: String,
        display_name: Option<String>,
    },
}

/// A sign-in waiting for the provider's answer.
#[derive(Debug, Clone)]
pub struct Pending {
    pub purpose: Purpose,
    /// The public address it started at.
    pub address: String,
    pub return_to: String,
    binding: [u8; 32],
    /// The provider's issuer when it started, which its ID token is held
    /// to.
    pub issuer: String,
    redirect_uri: String,
    nonce: String,
    verifier: String,
    source: String,
    made: Instant,
}

/// A started sign-in: where to send the browser, and the value of the
/// cookie that binds it.
pub struct Started {
    pub url: String,
    pub binding: String,
}

/// Half a confirmation: the provider said who uses a session, and the
/// account's second step is still to come.
#[derive(Debug, Clone, Copy)]
struct Half {
    user_id: i64,
    /// The provider was reached over plain HTTP.
    plain_http: bool,
    at: Instant,
}

/// A sign-in waiting for its second step.
#[derive(Debug, Clone)]
pub struct Ticket {
    pub user_id: i64,
    pub username: String,
    pub return_to: String,
    /// Whether its cookie is `__Host-`, at an https address.
    pub secure: bool,
    /// How its session begins: at a provider over plain HTTP, or not.
    pub began: Began,
    source: String,
    made: Instant,
    tries: u32,
}

/// Why a sign-in at the provider didn't work. The log has the details; the
/// person gets [`Failure::code`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// No sign-in waits with this state: done already, expired, or never
    /// started here.
    Expired,
    /// The person said no at the provider, or it said no.
    Denied,
    /// Something didn't check out.
    Refused(String),
    /// The provider couldn't be reached, or answered nonsense.
    Unreachable(String),
    /// No provider is set up, or it is off, or it changed meanwhile.
    Off,
}

impl Failure {
    pub fn code(&self) -> &'static str {
        match self {
            Failure::Expired => "expired",
            Failure::Denied => "denied",
            Failure::Refused(_) => "refused",
            Failure::Unreachable(_) => "unavailable",
            Failure::Off => "off",
        }
    }

    /// Whether it counts as a failed attempt for throttling: not what the
    /// provider or its network did.
    pub fn counts(&self) -> bool {
        matches!(self, Failure::Expired | Failure::Refused(_))
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::Expired => f.write_str("no sign-in waits with this state"),
            Failure::Denied => f.write_str("the provider said no"),
            Failure::Refused(why) => write!(f, "refused: {why}"),
            Failure::Unreachable(why) => write!(f, "the provider couldn't be used: {why}"),
            Failure::Off => f.write_str("no provider is on"),
        }
    }
}

fn refused(why: impl Into<String>) -> Failure {
    Failure::Refused(why.into())
}

fn unreachable(why: impl Into<String>) -> Failure {
    Failure::Unreachable(why.into())
}

/// What the provider's discovery document says, checked.
#[derive(Debug, Clone)]
struct Discovery {
    authorization_endpoint: Url,
    token_endpoint: Url,
    jwks_uri: Url,
    /// Whether its answers carry `iss` (RFC 9207), which must then be there.
    iss_parameter: bool,
    /// How it takes the client secret: true for HTTP Basic.
    basic_auth: bool,
}

/// What is kept of one issuer's documents.
struct Kept {
    issuer: String,
    client: reqwest::Client,
    reach: Arc<Reach>,
    discovery: Option<(Discovery, Instant)>,
    keys: Option<(Arc<Vec<Jwk>>, Instant)>,
}

/// The provider, its sign-ins waiting, and the tickets of their second
/// steps.
pub struct Providers {
    db: Db,
    settings: Arc<SettingsStore>,
    key: Option<LessSafeKey>,
    kept: Mutex<Option<Kept>>,
    pending: DashMap<String, Pending>,
    tickets: DashMap<String, Ticket>,
    /// Sessions (by their hash) whose person signed in again at the
    /// provider to confirm who they are, and still owe their account's
    /// second step.
    halves: DashMap<String, Half>,
    /// When the provider's discovery was last fetched for
    /// [`Providers::sign_in_page_origin`] (see [`Providers::warm`]).
    warmed: Mutex<Option<Instant>>,
}

impl Providers {
    /// `secret` is the server's key (`secret.key`), when it can use it:
    /// without it, a client secret can't be saved or opened.
    pub fn new(db: Db, settings: Arc<SettingsStore>, secret: Option<&[u8; 32]>) -> Self {
        let key = secret.map(|secret| {
            let derived = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, secret), SECRET_PURPOSE);
            LessSafeKey::new(UnboundKey::new(&aead::CHACHA20_POLY1305, derived.as_ref()).expect("a 32-byte key"))
        });
        Providers {
            db,
            settings,
            key,
            kept: Mutex::new(None),
            pending: DashMap::new(),
            tickets: DashMap::new(),
            halves: DashMap::new(),
            warmed: Mutex::new(None),
        }
    }

    /// The provider as set up, its secret opened (`Ok(None)`: none is).
    pub async fn get(&self) -> Result<Option<Provider>, AppError> {
        let row: Option<(String, String, String, Option<String>)> =
            sqlx::query_as("SELECT name, issuer, client_id, client_secret FROM sign_in_provider WHERE id = 1")
                .fetch_optional(&self.db.read)
                .await?;
        let Some((name, issuer, client_id, sealed)) = row else { return Ok(None) };
        let client_secret = match sealed {
            None => None,
            Some(sealed) => Some(self.open(&sealed).ok_or_else(|| {
                AppError::Unavailable(format!(
                    "the sign-in provider's client secret can't be opened (the server's {} changed or can't be \
                     used): an administrator enters it again",
                    crate::two_step::KEY_FILE
                ))
            })?),
        };
        Ok(Some(Provider { name, issuer, client_id, client_secret }))
    }

    /// Whether signing in with the provider is turned on.
    pub fn on(&self) -> bool {
        self.settings.get().provider_sign_in
    }

    /// The provider people may sign in with now: set up, and turned on.
    pub async fn active(&self) -> Result<Provider, Failure> {
        if !self.on() {
            return Err(Failure::Off);
        }
        match self.get().await {
            Ok(Some(provider)) => Ok(provider),
            Ok(None) => Err(Failure::Off),
            Err(err) => Err(unreachable(err.to_string())),
        }
    }

    /// The name people see on its button, when the provider is on.
    pub async fn shown_name(&self) -> Option<String> {
        if !self.on() {
            return None;
        }
        self.name().await
    }

    /// The provider's name, set up or not turned on yet.
    pub async fn name(&self) -> Option<String> {
        sqlx::query_scalar("SELECT name FROM sign_in_provider WHERE id = 1")
            .fetch_optional(&self.db.read)
            .await
            .ok()
            .flatten()
    }

    /// The origin of the provider's sign-in page (its authorization
    /// endpoint), as its discovery document said when it was last fetched,
    /// which starting a sign-in does: the desktop app shows that site, and
    /// only it, in its window during a sign-in.
    pub fn sign_in_page_origin(&self) -> Option<String> {
        let kept = self.kept.lock();
        let (discovery, _) = kept.as_ref()?.discovery.as_ref()?;
        Some(discovery.authorization_endpoint.origin().ascii_serialization())
    }

    /// Fetches the discovery of the provider as set up, turned on or not
    /// yet, which saving it and the first sign-in also do, so
    /// [`Providers::sign_in_page_origin`] knows it before anyone signs in:
    /// at most once a minute unless `now`.
    pub async fn warm(&self, now: bool) {
        {
            let mut warmed = self.warmed.lock();
            if !now && warmed.is_some_and(|at| at.elapsed() < Duration::from_secs(60)) {
                return;
            }
            *warmed = Some(Instant::now());
        }
        if let Ok(Some(provider)) = self.get().await
            && let Err(failure) = self.discovery(&provider.issuer).await
        {
            tracing::debug!("the sign-in provider's discovery: {failure}");
        }
    }

    /// Saves `provider` (its secret sealed), after checking that its issuer
    /// answers discovery as it should.
    pub async fn save(&self, conn: &mut sqlx::SqliteConnection, provider: &Provider) -> Result<(), AppError> {
        let sealed = provider.client_secret.as_deref().map(|secret| self.seal(secret)).transpose()?;
        sqlx::query(
            "INSERT INTO sign_in_provider (id, name, issuer, client_id, client_secret)
             VALUES (1, ?, ?, ?, ?)
             ON CONFLICT (id) DO UPDATE SET name = excluded.name, issuer = excluded.issuer,
                 client_id = excluded.client_id, client_secret = excluded.client_secret",
        )
        .bind(&provider.name)
        .bind(&provider.issuer)
        .bind(&provider.client_id)
        .bind(sealed)
        .execute(conn)
        .await?;
        Ok(())
    }

    /// Forgets what was kept of the provider and every sign-in waiting:
    /// after it changed or went.
    pub fn forget(&self) {
        *self.kept.lock() = None;
        self.pending.clear();
        self.tickets.clear();
        self.halves.clear();
    }

    /// Whether `issuer` answers discovery as a provider should: what an
    /// administrator is told when saving it.
    pub async fn check(&self, issuer: &str) -> Result<(), String> {
        let kept = new_kept(issuer).map_err(|f| f.to_string())?;
        discover(&kept.client, &kept.reach, issuer).await.map(|_| ()).map_err(|failure| match failure {
            Failure::Refused(why) | Failure::Unreachable(why) => why,
            other => other.to_string(),
        })
    }

    /// Starts a sign-in at the provider for `purpose`, from the public
    /// address `address`, by someone at `source`: where to send the browser.
    pub async fn start(
        &self,
        address: &str,
        purpose: Purpose,
        return_to: String,
        source: Option<IpAddr>,
    ) -> Result<Started, AppError> {
        let provider = self.active().await.map_err(|failure| match failure {
            Failure::Off => AppError::not_found("no sign-in provider is set up"),
            other => AppError::Unavailable(format!("the sign-in provider can't be used: {other}")),
        })?;
        let discovery = self.discovery(&provider.issuer).await.map_err(|failure| {
            tracing::warn!("signing in with the provider: {failure}");
            AppError::Unavailable("the sign-in provider can't be reached: try again later".into())
        })?;
        let source = super::source_of(source);
        self.pending.retain(|_, p| p.made.elapsed() < STATE_LIFETIME);
        if self.pending.iter().filter(|p| p.source == source).count() >= MAX_PER_ADDRESS {
            return Err(AppError::TooManyRequests("too many sign-ins waiting, try again in a few minutes".into()));
        }
        super::make_room(&self.pending, MAX_PENDING, |p| p.made);
        let state = random();
        let nonce = random();
        let verifier = random();
        let binding = random();
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let redirect_uri = format!("{address}{CALLBACK_PATH}");
        let mut url = discovery.authorization_endpoint.clone();
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &provider.client_id)
            .append_pair("redirect_uri", &redirect_uri)
            .append_pair("scope", "openid profile email")
            .append_pair("state", &state)
            .append_pair("nonce", &nonce)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("response_mode", "query");
        // Linking or confirming, the provider asks which of its accounts,
        // rather than going on as whoever the browser is signed in as there.
        if matches!(purpose, Purpose::Link { .. } | Purpose::Confirm { .. }) {
            url.query_pairs_mut().append_pair("prompt", "select_account");
        }
        self.pending.insert(
            state,
            Pending {
                purpose,
                address: address.to_owned(),
                return_to,
                binding: Sha256::digest(binding.as_bytes()).into(),
                issuer: provider.issuer,
                redirect_uri,
                nonce,
                verifier,
                source,
                made: Instant::now(),
            },
        );
        Ok(Started { url: url.into(), binding })
    }

    /// The provider's answer: the sign-in it finishes (when one waits with
    /// its state), and who the person is there, or why not. `binding` gives
    /// the browser's cookie, by whether the sign-in's address is https.
    pub async fn finish(
        &self,
        answer: &Answer,
        binding: impl Fn(bool) -> Option<String>,
    ) -> (Option<Pending>, Result<Claims, Failure>) {
        let Some(state) = answer.state.as_deref() else { return (None, Err(Failure::Expired)) };
        // Taken out first: a state answers once, whatever happens next.
        let Some((_, pending)) = self.pending.remove(state) else { return (None, Err(Failure::Expired)) };
        if pending.made.elapsed() >= STATE_LIFETIME {
            return (None, Err(Failure::Expired));
        }
        let binding = binding(pending.address.starts_with("https://"));
        let outcome = self.check_answer(&pending, answer, binding.as_deref()).await;
        (Some(pending), outcome)
    }

    async fn check_answer(&self, pending: &Pending, answer: &Answer, binding: Option<&str>) -> Result<Claims, Failure> {
        let bound = binding.is_some_and(|b| jws::same(&Sha256::digest(b.as_bytes()), &pending.binding));
        if !bound {
            return Err(refused("the answer came to another browser than the one that started"));
        }
        if answer.error.is_some() {
            return Err(Failure::Denied);
        }
        let provider = self.active().await?;
        if provider.issuer != pending.issuer {
            return Err(Failure::Off);
        }
        let discovery = self.discovery(&provider.issuer).await?;
        // RFC 9207: an answer that says who sent it must say the issuer.
        match answer.iss.as_deref() {
            Some(iss) if iss != provider.issuer => return Err(refused("the answer names another issuer")),
            None if discovery.iss_parameter => return Err(refused("the answer doesn't name its issuer")),
            _ => {}
        }
        let code = answer.code.as_deref().filter(|c| !c.is_empty()).ok_or_else(|| refused("no code"))?;
        let id_token = self.exchange(&provider, &discovery, pending, code).await?;
        let parsed = jws::parse(&id_token).map_err(|why| refused(why.0))?;
        let expected =
            Expected { issuer: &provider.issuer, client_id: &provider.client_id, nonce: &pending.nonce, now: now() };
        let keys = self.keys(&provider.issuer, &discovery, false).await?;
        let keys = match jws::key_for(&keys, &parsed.header) {
            Some(_) => keys,
            // A key the set didn't have when it was fetched: it may have
            // rotated since.
            None => self.keys(&provider.issuer, &discovery, true).await?,
        };
        let key = jws::key_for(&keys, &parsed.header).ok_or_else(|| refused("no key of the provider's signed it"))?;
        jws::verify(&parsed, key, &expected).map_err(|why| refused(why.0))
    }

    /// The ID token for `code`, from the token endpoint.
    async fn exchange(
        &self,
        provider: &Provider,
        discovery: &Discovery,
        pending: &Pending,
        code: &str,
    ) -> Result<String, Failure> {
        let (client, reach) = self.client(&provider.issuer)?;
        reach.allows(&discovery.token_endpoint)?;
        let mut authorization = None;
        let body = {
            let mut form = url::form_urlencoded::Serializer::new(String::new());
            form.append_pair("grant_type", "authorization_code")
                .append_pair("code", code)
                .append_pair("redirect_uri", &pending.redirect_uri)
                .append_pair("code_verifier", &pending.verifier);
            match &provider.client_secret {
                // RFC 6749 §2.3.1: each form-encoded, then Basic.
                Some(secret) if discovery.basic_auth => {
                    let pair = format!("{}:{}", form_encoded(&provider.client_id), form_encoded(secret));
                    authorization = Some(format!("Basic {}", STANDARD.encode(pair)));
                }
                Some(secret) => {
                    form.append_pair("client_id", &provider.client_id).append_pair("client_secret", secret);
                }
                None => {
                    form.append_pair("client_id", &provider.client_id);
                }
            }
            form.finish()
        };
        let mut request = client.post(discovery.token_endpoint.clone());
        if let Some(authorization) = authorization {
            request = request.header(header::AUTHORIZATION, authorization);
        }
        let response = request
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(body)
            .send()
            .await
            .map_err(|e| unreachable(format!("its token endpoint: {}", plain_error(&e))))?;
        if response.status() != StatusCode::OK {
            let status = response.status().as_u16();
            // Its error code says what went wrong (never its description,
            // which could carry anything).
            let error = read_json(response, MAX_TOKEN_ANSWER)
                .await
                .ok()
                .and_then(|v| v.get("error").and_then(Value::as_str).map(short));
            return Err(refused(format!("its token endpoint answered {status} {}", error.unwrap_or_default())));
        }
        let answer = read_json(response, MAX_TOKEN_ANSWER).await?;
        answer.get("id_token").and_then(Value::as_str).map(str::to_owned).ok_or_else(|| refused("no ID token"))
    }

    /// The HTTP client for `issuer`'s fetches.
    fn client(&self, issuer: &str) -> Result<(reqwest::Client, Arc<Reach>), Failure> {
        let mut kept = self.kept.lock();
        if kept.as_ref().is_none_or(|k| k.issuer != issuer) {
            *kept = Some(new_kept(issuer)?);
        }
        let kept = kept.as_ref().expect("just kept");
        Ok((kept.client.clone(), kept.reach.clone()))
    }

    /// `issuer`'s discovery document, kept for an hour.
    async fn discovery(&self, issuer: &str) -> Result<Discovery, Failure> {
        let (client, reach) = self.client(issuer)?;
        if let Some(kept) = self.kept.lock().as_ref().filter(|k| k.issuer == issuer)
            && let Some((discovery, at)) = &kept.discovery
            && at.elapsed() < KEPT
        {
            return Ok(discovery.clone());
        }
        let discovery = discover(&client, &reach, issuer).await?;
        if let Some(kept) = self.kept.lock().as_mut().filter(|k| k.issuer == issuer) {
            kept.discovery = Some((discovery.clone(), Instant::now()));
        }
        Ok(discovery)
    }

    /// `issuer`'s signing keys, kept for an hour; `again`: fetched again
    /// unless they were within the last minute.
    async fn keys(&self, issuer: &str, discovery: &Discovery, again: bool) -> Result<Arc<Vec<Jwk>>, Failure> {
        let (client, reach) = self.client(issuer)?;
        if let Some(kept) = self.kept.lock().as_ref().filter(|k| k.issuer == issuer)
            && let Some((keys, at)) = &kept.keys
            && at.elapsed() < if again { REFETCH_AFTER } else { KEPT }
        {
            return Ok(keys.clone());
        }
        reach.allows(&discovery.jwks_uri)?;
        let response = client
            .get(discovery.jwks_uri.clone())
            .send()
            .await
            .map_err(|e| unreachable(format!("its keys: {}", plain_error(&e))))?;
        if response.status() != StatusCode::OK {
            return Err(unreachable(format!("its keys answered {}", response.status().as_u16())));
        }
        let body = read_body(response, MAX_JWKS).await?;
        let keys = Arc::new(jws::jwk_set(&body).map_err(|why| unreachable(format!("its keys: {}", why.0)))?);
        if let Some(kept) = self.kept.lock().as_mut().filter(|k| k.issuer == issuer) {
            kept.keys = Some((keys.clone(), Instant::now()));
        }
        Ok(keys)
    }

    /// Makes what is kept of the provider's documents `by` older, as if
    /// fetched that long ago (tests of refetching).
    #[doc(hidden)]
    pub fn age_kept(&self, by: Duration) {
        if let Some(kept) = self.kept.lock().as_mut() {
            for at in kept.discovery.iter_mut().map(|(_, at)| at).chain(kept.keys.iter_mut().map(|(_, at)| at)) {
                *at = at.checked_sub(by).unwrap_or(*at);
            }
        }
    }

    /// A ticket for `user_id`'s second step, by someone at `source`: the
    /// value of its cookie (`secure`: a `__Host-` one).
    pub fn ticket(
        &self,
        user_id: i64,
        username: &str,
        return_to: String,
        secure: bool,
        began: Began,
        source: Option<IpAddr>,
    ) -> Result<String, AppError> {
        let source = super::source_of(source);
        self.tickets.retain(|_, t| t.made.elapsed() < TICKET_LIFETIME);
        if self.tickets.iter().filter(|t| t.source == source).count() >= MAX_PER_ADDRESS {
            return Err(AppError::TooManyRequests("too many sign-ins waiting, try again in a few minutes".into()));
        }
        super::make_room(&self.tickets, MAX_PENDING, |t| t.made);
        let value = random();
        let ticket = Ticket {
            user_id,
            username: username.to_owned(),
            return_to,
            secure,
            began,
            source,
            made: Instant::now(),
            tries: 0,
        };
        self.tickets.insert(ticket_key(&value), ticket);
        Ok(value)
    }

    /// The ticket of the cookie `value`, for one more answer.
    pub fn ticket_of(&self, value: &str) -> Option<Ticket> {
        let key = ticket_key(value);
        let mut ticket = self.tickets.get_mut(&key)?;
        if ticket.made.elapsed() >= TICKET_LIFETIME || ticket.tries >= MAX_TICKET_TRIES {
            drop(ticket);
            self.tickets.remove(&key);
            return None;
        }
        ticket.tries += 1;
        Some(ticket.clone())
    }

    /// Spends the ticket of the cookie `value`: its sign-in is done.
    pub fn spend(&self, value: &str) {
        self.tickets.remove(&ticket_key(value));
    }

    /// Remembers that the person using the session `session` of `user_id`
    /// signed in again at the provider as the one the account is linked to:
    /// half a confirmation, which the account's second step finishes within
    /// [`TICKET_LIFETIME`] ([`Self::half_confirmed`]). `plain_http`: the
    /// provider was reached over plain HTTP.
    pub fn half_confirm(&self, session: &str, user_id: i64, plain_http: bool) {
        self.halves.retain(|_, half| half.at.elapsed() < TICKET_LIFETIME);
        super::make_room(&self.halves, MAX_PENDING, |half| half.at);
        self.halves.insert(session.to_owned(), Half { user_id, plain_http, at: Instant::now() });
    }

    /// Whether the session `session` of `user_id` is half confirmed by the
    /// provider, waiting for its second step: `Some`, with whether the
    /// provider was reached over plain HTTP.
    pub fn half_confirmed(&self, session: &str, user_id: i64) -> Option<bool> {
        let half = self.halves.get(session)?;
        (half.user_id == user_id && half.at.elapsed() < TICKET_LIFETIME).then_some(half.plain_http)
    }

    /// Forgets the half confirmation of `session`: it was finished.
    pub fn finish_half(&self, session: &str) {
        self.halves.remove(session);
    }

    /// Forgets the tickets of `user_id`: it was signed out everywhere.
    pub fn forget_user(&self, user_id: i64) {
        self.tickets.retain(|_, t| t.user_id != user_id);
        self.halves.retain(|_, half| half.user_id != user_id);
        self.pending.retain(|_, p| {
            !matches!(p.purpose, Purpose::Link { user_id: id, .. } | Purpose::Confirm { user_id: id, .. } if id == user_id)
        });
    }

    fn seal(&self, secret: &str) -> Result<String, AppError> {
        let key = self.key.as_ref().ok_or_else(|| {
            AppError::Unavailable(format!(
                "a client secret can't be saved: the server can't use its {} (its log says why)",
                crate::two_step::KEY_FILE
            ))
        })?;
        let mut nonce = [0u8; aead::NONCE_LEN];
        getrandom::fill(&mut nonce).expect("the system's random numbers");
        let mut sealed = secret.as_bytes().to_vec();
        key.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(SECRET_AAD), &mut sealed)
            .map_err(|_| AppError::Internal(anyhow::anyhow!("sealing the client secret failed")))?;
        let mut out = nonce.to_vec();
        out.extend_from_slice(&sealed);
        Ok(STANDARD.encode(out))
    }

    fn open(&self, sealed: &str) -> Option<String> {
        let key = self.key.as_ref()?;
        let mut nonce = STANDARD.decode(sealed).ok()?;
        if nonce.len() <= aead::NONCE_LEN {
            return None;
        }
        let mut data = nonce.split_off(aead::NONCE_LEN);
        let nonce = Nonce::try_assume_unique_for_key(&nonce).ok()?;
        let plain = key.open_in_place(nonce, Aad::from(SECRET_AAD), &mut data).ok()?;
        String::from_utf8(plain.to_vec()).ok()
    }
}

/// A link to someone at the provider, about to be made.
#[derive(Debug, Clone, Copy)]
pub struct NewLink<'a> {
    pub issuer: &'a str,
    pub subject: &'a str,
    pub shown_as: Option<&'a str>,
}

/// Links `user_id` to someone at the provider, within `conn`'s
/// transaction: refused when that someone is linked to another account, or
/// the account to someone else there.
pub async fn add_link(conn: &mut sqlx::SqliteConnection, user_id: i64, link: NewLink<'_>) -> Result<(), AppError> {
    let elsewhere: Option<i64> =
        sqlx::query_scalar("SELECT user_id FROM provider_links WHERE issuer = ? AND subject = ?")
            .bind(link.issuer)
            .bind(link.subject)
            .fetch_optional(&mut *conn)
            .await?;
    match elsewhere {
        Some(id) if id == user_id => return Ok(()),
        Some(_) => {
            return Err(AppError::ConflictAs(
                "linked_elsewhere",
                "this account at the provider is linked to another Pley account".into(),
            ));
        }
        None => {}
    }
    let inserted = sqlx::query(
        "INSERT INTO provider_links (user_id, issuer, subject, shown_as, created_at) VALUES (?, ?, ?, ?, ?)
         ON CONFLICT DO NOTHING",
    )
    .bind(user_id)
    .bind(link.issuer)
    .bind(link.subject)
    .bind(link.shown_as)
    .bind(now())
    .execute(&mut *conn)
    .await?;
    if inserted.rows_affected() == 0 {
        return Err(AppError::ConflictAs(
            "already_linked",
            "this Pley account is linked to someone else at the provider: unlink it first".into(),
        ));
    }
    Ok(())
}

/// The provider's answer at [`CALLBACK_PATH`] (`response_mode=query`).
#[derive(Debug, Default, serde::Deserialize)]
pub struct Answer {
    pub state: Option<String>,
    pub code: Option<String>,
    pub iss: Option<String>,
    pub error: Option<String>,
}

/// 32 random bytes, as base64url.
fn random() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("the system's random numbers");
    URL_SAFE_NO_PAD.encode(bytes)
}

fn ticket_key(value: &str) -> String {
    hex::encode(Sha256::digest(value.as_bytes()))
}

fn form_encoded(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

/// At most 64 printable ASCII characters of a provider's word, for the log.
fn short(value: &str) -> String {
    value.chars().filter(|c| c.is_ascii_graphic()).take(64).collect()
}

/// An HTTP error without the URL (which could carry a code).
fn plain_error(err: &reqwest::Error) -> String {
    if err.is_timeout() {
        "it took too long".into()
    } else if err.is_connect() {
        let mut source: Option<&dyn std::error::Error> = Some(err);
        while let Some(e) = source {
            if e.is::<NotAllowed>() {
                return e.to_string();
            }
            source = e.source();
        }
        "it can't be reached".into()
    } else {
        "it didn't answer".into()
    }
}

/// `value` as an issuer, or why it can't be one: an https address (plain
/// HTTP only on this computer or the local network), with no query,
/// fragment or user name. Kept as typed, since discovery's `issuer` and the
/// ID token's `iss` must be the same bytes.
pub fn issuer(value: &str) -> Result<String, String> {
    let value = value.trim();
    let wrong = || format!("{value} isn't an issuer address like https://id.example.com");
    if value.is_empty() || value.len() > MAX_FIELD {
        return Err(wrong());
    }
    let url = Url::parse(value).map_err(|_| wrong())?;
    let plain = url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && !value.contains('#')
        && !value.contains('?');
    if !plain {
        return Err(wrong());
    }
    // The scheme as typed is what tells a plain-HTTP issuer apart from
    // then on, so it is written the one way everything writes it: a parser
    // also reads `HTTP://` and a scheme with a tab in it as `http`.
    if !value.starts_with(&format!("{}://", url.scheme())) {
        return Err(wrong());
    }
    match url.scheme() {
        "https" => Ok(value.to_owned()),
        "http" if private_host(&url) => Ok(value.to_owned()),
        "http" => Err(format!(
            "{value} is plain HTTP: a provider on the internet must use HTTPS (plain HTTP only for one on your own \
             network)"
        )),
        _ => Err(wrong()),
    }
}

/// Whether `url`'s host is on this computer or the local network by its
/// address or its name: plain HTTP may go there. Every address the name
/// has must be private too ([`Reach`]).
fn private_host(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Ipv4(ip)) => !is_public(IpAddr::V4(ip)),
        Some(url::Host::Ipv6(ip)) => !is_public(IpAddr::V6(ip)),
        Some(url::Host::Domain(name)) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            !name.contains('.')
                || [".local", ".lan", ".internal", ".home.arpa", ".localhost"].iter().any(|end| name.ends_with(end))
        }
        None => false,
    }
}

/// Where fetches for one issuer may go: public addresses, and the issuer's
/// own host, which an administrator typed (only private addresses when it
/// is plain HTTP).
#[derive(Debug)]
struct Reach {
    issuer_host: String,
    plain: bool,
}

/// A fetch [`Reach`] refused.
#[derive(Debug)]
struct NotAllowed(String);

impl std::fmt::Display for NotAllowed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NotAllowed {}

impl Reach {
    fn of(issuer: &Url) -> Self {
        Reach {
            issuer_host: issuer.host_str().unwrap_or_default().to_ascii_lowercase(),
            plain: issuer.scheme() == "http",
        }
    }

    fn is_issuer_host(&self, host: &str) -> bool {
        host.eq_ignore_ascii_case(&self.issuer_host)
    }

    /// Whether a fetch for `host` may connect to `ip`.
    fn may_connect(&self, host: &str, ip: IpAddr) -> bool {
        if self.is_issuer_host(host) { !self.plain || !is_public(ip) } else { is_public(ip) }
    }

    /// Whether `url` may be fetched: https (plain HTTP only at a plain
    /// issuer's host), no user name, and an address allowed when it is one.
    fn allows(&self, url: &Url) -> Result<(), Failure> {
        let host = url.host_str().unwrap_or_default();
        let scheme_ok = url.scheme() == "https" || (url.scheme() == "http" && self.plain && self.is_issuer_host(host));
        if !scheme_ok || host.is_empty() || !url.username().is_empty() || url.password().is_some() {
            return Err(refused(format!("{} isn't an address Pley fetches from", url.origin().ascii_serialization())));
        }
        let literal = match url.host() {
            Some(url::Host::Ipv4(ip)) => Some(IpAddr::V4(ip)),
            Some(url::Host::Ipv6(ip)) => Some(IpAddr::V6(ip)),
            _ => None,
        };
        if let Some(ip) = literal
            && !self.may_connect(host, ip)
        {
            return Err(refused(format!("{ip} isn't an address Pley fetches from")));
        }
        Ok(())
    }
}

/// A resolver that gives only the addresses [`Reach`] allows: the address
/// checked is the address connected to.
struct Resolver(Arc<Reach>);

impl Resolve for Resolver {
    fn resolve(&self, name: Name) -> Resolving {
        let reach = self.0.clone();
        let name = name.as_str().to_owned();
        Box::pin(async move {
            let allowed: Vec<SocketAddr> = tokio::net::lookup_host((name.as_str(), 0))
                .await?
                .filter(|a| reach.may_connect(&name, a.ip()))
                .collect();
            if allowed.is_empty() {
                let why = format!("{name} has no address Pley fetches from");
                return Err(Box::new(NotAllowed(why)) as Box<dyn std::error::Error + Send + Sync>);
            }
            Ok(Box::new(allowed.into_iter()) as Addrs)
        })
    }
}

fn new_kept(issuer: &str) -> Result<Kept, Failure> {
    let url = Url::parse(issuer).map_err(|_| refused("the issuer isn't an address"))?;
    let reach = Arc::new(Reach::of(&url));
    let mut headers = HeaderMap::new();
    headers.insert(header::ACCEPT, HeaderValue::from_static("application/json"));
    headers.insert(header::ACCEPT_ENCODING, HeaderValue::from_static("identity"));
    let client = reqwest::Client::builder()
        // A proxy would resolve names itself, around the resolver.
        .no_proxy()
        .https_only(!reach.plain)
        .redirect(reqwest::redirect::Policy::none())
        .dns_resolver(Arc::new(Resolver(reach.clone())))
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(TIMEOUT)
        .no_gzip()
        .default_headers(headers)
        .user_agent(concat!("pley/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| unreachable(e.to_string()))?;
    Ok(Kept { issuer: issuer.to_owned(), client, reach, discovery: None, keys: None })
}

/// Fetches and checks `issuer`'s discovery document (OpenID Connect
/// Discovery 1.0, §4).
async fn discover(client: &reqwest::Client, reach: &Reach, issuer: &str) -> Result<Discovery, Failure> {
    let url = Url::parse(&format!("{}/.well-known/openid-configuration", issuer.trim_end_matches('/')))
        .map_err(|_| refused("the issuer isn't an address"))?;
    reach.allows(&url)?;
    let response = client.get(url).send().await.map_err(|e| unreachable(format!("{issuer}: {}", plain_error(&e))))?;
    if response.status() != StatusCode::OK {
        return Err(unreachable(format!(
            "{issuer} answered {} for its discovery document",
            response.status().as_u16()
        )));
    }
    let document = read_json(response, MAX_DISCOVERY).await?;
    read_discovery(&document, issuer, reach)
}

fn read_discovery(document: &Value, issuer: &str, reach: &Reach) -> Result<Discovery, Failure> {
    let text = |name: &str| document.get(name).and_then(Value::as_str);
    let list = |name: &str| -> Option<Vec<&str>> {
        document.get(name).and_then(Value::as_array).map(|items| items.iter().filter_map(Value::as_str).collect())
    };
    if text("issuer") != Some(issuer) {
        return Err(unreachable(format!(
            "its discovery document names another issuer than {issuer} (it must be the same, to the last slash)"
        )));
    }
    let endpoint = |name: &str| -> Result<Url, Failure> {
        let url = text(name)
            .and_then(|v| Url::parse(v).ok())
            .ok_or_else(|| unreachable(format!("its discovery document has no {name}")))?;
        reach.allows(&url).map_err(|_| unreachable(format!("its {name} isn't an address Pley uses")))?;
        Ok(url)
    };
    let authorization_endpoint = endpoint("authorization_endpoint")?;
    let token_endpoint = endpoint("token_endpoint")?;
    let jwks_uri = endpoint("jwks_uri")?;
    if list("response_types_supported").is_some_and(|types| !types.contains(&"code")) {
        return Err(unreachable("it doesn't offer the authorization code flow"));
    }
    if list("code_challenge_methods_supported").is_some_and(|methods| !methods.contains(&"S256")) {
        return Err(unreachable("it doesn't offer PKCE with S256"));
    }
    if list("response_modes_supported").is_some_and(|modes| !modes.contains(&"query")) {
        return Err(unreachable("it doesn't answer in the query"));
    }
    let methods = list("token_endpoint_auth_methods_supported");
    // Discovery §3: client_secret_basic when it says nothing.
    let basic_auth = methods.as_ref().is_none_or(|m| m.contains(&"client_secret_basic"));
    let iss_parameter = document.get("authorization_response_iss_parameter_supported") == Some(&Value::Bool(true));
    Ok(Discovery { authorization_endpoint, token_endpoint, jwks_uri, iss_parameter, basic_auth })
}

/// A JSON answer of at most `max` bytes.
async fn read_json(response: reqwest::Response, max: usize) -> Result<Value, Failure> {
    let content_type = response.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("");
    let essence = content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    if !(essence == "application/json" || (essence.starts_with("application/") && essence.ends_with("+json"))) {
        return Err(unreachable("it didn't answer with JSON"));
    }
    let body = read_body(response, max).await?;
    jws::strict_json(&body).map_err(|why| unreachable(why.0))
}

/// The body of `response`, at most `max` bytes, whatever Content-Length
/// says or doesn't say.
async fn read_body(mut response: reqwest::Response, max: usize) -> Result<Vec<u8>, Failure> {
    let too_large = || unreachable(format!("its answer is larger than {} KiB", max / 1024));
    if response.content_length().is_some_and(|length| length > max as u64) {
        return Err(too_large());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| unreachable(plain_error(&e)))? {
        if body.len() + chunk.len() > max {
            return Err(too_large());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn issuers_are_https_or_on_the_local_network() {
        for good in [
            "https://id.example.com",
            "https://id.example.com/",
            "https://id.example.com/realms/home",
            "http://192.168.1.20:9000/application/o/pley/",
            "http://localhost:8080",
            "http://auth.home.arpa",
            "http://nas:9000",
            "http://[fd00::5]:8080",
        ] {
            assert_eq!(issuer(&format!(" {good} ")).as_deref(), Ok(good), "{good}");
        }
        for bad in [
            "http://id.example.com",
            "http://8.8.8.8",
            "https://id.example.com/?a=b",
            "https://id.example.com/#x",
            "https://user@id.example.com",
            "ftp://id.example.com",
            "id.example.com",
            "",
            // A scheme a parser reads as http or https, written another way.
            "HTTP://192.168.1.20:9000",
            "Http://localhost:8080",
            "ht\ttp://192.168.1.20:9000",
            "http:/\n/192.168.1.20:9000",
            "http:\\\\192.168.1.20:9000",
            "http:192.168.1.20:9000",
            "HTTPS://id.example.com",
        ] {
            assert!(issuer(bad).is_err(), "{bad}");
        }
        assert!(issuer(&format!("https://id.example.com/{}", "a".repeat(MAX_FIELD))).is_err());
    }

    #[test]
    fn fetches_go_only_where_they_may() {
        let public = Reach::of(&Url::parse("https://id.example.com").unwrap());
        let allows = |reach: &Reach, url: &str| reach.allows(&Url::parse(url).unwrap()).is_ok();
        assert!(allows(&public, "https://id.example.com/token"));
        assert!(allows(&public, "https://keys.example.net/jwks"));
        assert!(!allows(&public, "http://id.example.com/token"));
        assert!(!allows(&public, "https://127.0.0.1/jwks"));
        assert!(!allows(&public, "https://169.254.169.254/latest"));
        assert!(!allows(&public, "https://user:pass@id.example.com/token"));
        // Names are checked as they resolve: a public issuer's host may
        // have any address, other hosts only public ones.
        assert!(public.may_connect("id.example.com", "10.0.0.5".parse().unwrap()));
        assert!(!public.may_connect("keys.example.net", "10.0.0.5".parse().unwrap()));
        assert!(public.may_connect("keys.example.net", "93.184.215.14".parse().unwrap()));

        // A plain HTTP issuer on the local network: plain HTTP only to it,
        // and only to its private addresses.
        let local = Reach::of(&Url::parse("http://192.168.1.20:9000/").unwrap());
        assert!(allows(&local, "http://192.168.1.20:9000/token"));
        assert!(!allows(&local, "http://192.168.1.21:9000/token"));
        assert!(!allows(&local, "https://10.0.0.1/jwks"));
        let named = Reach::of(&Url::parse("http://nas:9000").unwrap());
        assert!(named.may_connect("nas", "192.168.1.20".parse().unwrap()));
        assert!(!named.may_connect("nas", "93.184.215.14".parse().unwrap()));
    }

    #[test]
    fn discovery_is_checked() {
        let reach = Reach::of(&Url::parse("https://id.example.com").unwrap());
        let good = json!({
            "issuer": "https://id.example.com",
            "authorization_endpoint": "https://id.example.com/authorize",
            "token_endpoint": "https://id.example.com/token",
            "jwks_uri": "https://id.example.com/jwks",
            "response_types_supported": ["code", "id_token"],
            "code_challenge_methods_supported": ["S256"],
            "token_endpoint_auth_methods_supported": ["client_secret_post"],
            "authorization_response_iss_parameter_supported": true,
        });
        let discovery = read_discovery(&good, "https://id.example.com", &reach).unwrap();
        assert!(!discovery.basic_auth);
        assert!(discovery.iss_parameter);
        let with = |change: &dyn Fn(&mut Value)| {
            let mut document = good.clone();
            change(&mut document);
            read_discovery(&document, "https://id.example.com", &reach).err()
        };
        assert!(with(&|d| d["issuer"] = json!("https://id.example.com/")).is_some());
        assert!(with(&|d| d["issuer"] = json!("https://evil.example")).is_some());
        assert!(with(&|d| d["token_endpoint"] = json!("http://id.example.com/token")).is_some());
        assert!(with(&|d| d["jwks_uri"] = json!("https://10.0.0.1/jwks")).is_some());
        assert!(with(&|d| drop(d.as_object_mut().unwrap().remove("jwks_uri"))).is_some());
        assert!(with(&|d| d["response_types_supported"] = json!(["id_token"])).is_some());
        assert!(with(&|d| d["code_challenge_methods_supported"] = json!(["plain"])).is_some());
        assert!(with(&|d| d["response_modes_supported"] = json!(["fragment", "form_post"])).is_some());
        assert!(with(&|d| drop(d.as_object_mut().unwrap().remove("token_endpoint_auth_methods_supported"))).is_none());
    }

    async fn test_db() -> (Db, tempfile::TempDir) {
        let dir = crate::testing::tempdir();
        (Db::open(&dir.path().join("pley.db")).await.unwrap(), dir)
    }

    #[tokio::test]
    async fn the_client_secret_is_sealed_with_a_key_of_its_own() {
        let (db, _dir) = test_db().await;
        let settings = Arc::new(SettingsStore::load(&db).await.unwrap());
        let providers = Providers::new(db.clone(), settings.clone(), Some(&[7u8; 32]));
        let sealed = providers.seal("s3cret").unwrap();
        assert!(!sealed.contains("s3cret"));
        assert_ne!(providers.seal("s3cret").unwrap(), sealed);
        assert_eq!(providers.open(&sealed).as_deref(), Some("s3cret"));
        // Another server's key opens nothing, and neither does a key made
        // for another purpose from the same secret.
        assert_eq!(Providers::new(db.clone(), settings.clone(), Some(&[8u8; 32])).open(&sealed), None);
        let other = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, &[7u8; 32]), b"pley server proofs");
        let other = LessSafeKey::new(UnboundKey::new(&aead::CHACHA20_POLY1305, other.as_ref()).unwrap());
        let mut data = STANDARD.decode(&sealed).unwrap();
        let mut rest = data.split_off(aead::NONCE_LEN);
        let nonce = Nonce::try_assume_unique_for_key(&data).unwrap();
        assert!(other.open_in_place(nonce, Aad::from(SECRET_AAD), &mut rest).is_err());
        assert!(Providers::new(db, settings, None).seal("s3cret").is_err());
        assert!(
            !format!(
                "{:?}",
                Provider {
                    name: "Home".into(),
                    issuer: "https://id.example.com".into(),
                    client_id: "pley".into(),
                    client_secret: Some("s3cret".into()),
                }
            )
            .contains("s3cret")
        );
    }

    #[tokio::test]
    async fn tickets_are_capped_and_tried_a_few_times() {
        let (db, _dir) = test_db().await;
        let settings = Arc::new(SettingsStore::load(&db).await.unwrap());
        let providers = Providers::new(db, settings, None);
        let source: Option<IpAddr> = Some("192.0.2.1".parse().unwrap());
        let value = providers.ticket(1, "sam", "/".into(), true, Began::Otherwise, source).unwrap();
        for _ in 0..MAX_TICKET_TRIES {
            assert_eq!(providers.ticket_of(&value).map(|t| t.user_id), Some(1));
        }
        assert!(providers.ticket_of(&value).is_none());
        assert!(providers.ticket_of("another").is_none());
        for _ in 0..MAX_PER_ADDRESS {
            providers.ticket(1, "sam", "/".into(), true, Began::Otherwise, source).unwrap();
        }
        assert!(providers.ticket(1, "sam", "/".into(), true, Began::Otherwise, source).is_err());
        assert!(
            providers.ticket(1, "sam", "/".into(), true, Began::Otherwise, Some("192.0.2.2".parse().unwrap())).is_ok()
        );
        // An IPv6 /64 is one address.
        for n in 0..MAX_PER_ADDRESS {
            let ip = format!("2001:db8:1:2::{:x}", n + 1).parse().unwrap();
            providers.ticket(1, "sam", "/".into(), true, Began::Otherwise, Some(ip)).unwrap();
        }
        assert!(
            providers
                .ticket(1, "sam", "/".into(), true, Began::Otherwise, Some("2001:db8:1:2:ffff::1".parse().unwrap()))
                .is_err()
        );

        // A flood from many addresses makes the oldest go, never refusing
        // someone new.
        let first = providers
            .ticket(3, "joe", "/".into(), true, Began::Otherwise, Some("198.51.100.1".parse().unwrap()))
            .unwrap();
        for n in 0..MAX_PENDING {
            let ip = IpAddr::V4(std::net::Ipv4Addr::from(0x0a00_0000 + n as u32));
            providers.ticket(1, "sam", "/".into(), true, Began::Otherwise, Some(ip)).unwrap();
        }
        assert!(providers.ticket_of(&first).is_none());
        assert!(providers.tickets.len() <= MAX_PENDING);
        let late = providers
            .ticket(4, "kim", "/".into(), true, Began::Otherwise, Some("198.51.100.2".parse().unwrap()))
            .unwrap();
        assert_eq!(providers.ticket_of(&late).map(|t| t.user_id), Some(4));
        let spent = providers.ticket(2, "ann", "/".into(), true, Began::Otherwise, None).unwrap();
        providers.spend(&spent);
        assert!(providers.ticket_of(&spent).is_none());
    }
}
