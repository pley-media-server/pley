//! Passkeys: the credentials an account keeps, and the challenges their
//! ceremonies answer ([`super::webauthn`] checks the answers).
//!
//! * Off until an administrator turns them on (`passkey_sign_in`). Off,
//!   nothing here answers, and an account's passkeys count for nothing
//!   ([`Passkeys::any`]).
//! * Every passkey is discoverable and user-verified, so one signs in by
//!   itself: no username, no password, and no second step after it. It is
//!   never a second step after something else: an account whose passkey is
//!   all it has beyond a password signs in with the passkey.
//! * A challenge is 32 random bytes, used once, for 5 minutes, at the
//!   public address it was made for. One to add a passkey belongs to the
//!   account and the browser session that asked; one to sign in belongs to
//!   nobody until it is answered. At most [`MAX_PER_ADDRESS`] wait from one
//!   address (an IPv6 /64), and [`MAX_CHALLENGES`] in all, the oldest going
//!   to make room.
//! * Credentials are kept with their RP ID (the public address's host
//!   they were made at), their public key as COSE, their counter and their
//!   backup flags. A credential id is unique across the server, and the
//!   `userHandle` of a sign-in must be the owner's (`users.passkey_handle`,
//!   32 random bytes, never the account's id or name).
//! * A counter that doesn't go up (when it was above 0) refuses the
//!   assertion: the passkey may have been copied. It is checked and moved in
//!   one SQL statement, so two sign-ins with one value can't both pass.

use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use dashmap::DashMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};

use super::webauthn::{self, Expected, Stored};
use crate::accounts::Throttle;
use crate::db::Db;
use crate::error::AppError;
use crate::settings::SettingsStore;
use crate::util::now;

/// How long a challenge waits for its answer (and what browsers are told).
pub const CHALLENGE_LIFETIME: Duration = Duration::from_secs(300);
/// Challenges waiting, in all.
pub const MAX_CHALLENGES: usize = 1_000;
/// Challenges waiting from one address.
pub const MAX_PER_ADDRESS: usize = 20;
/// Passkeys an account keeps at most.
pub const MAX_PER_ACCOUNT: i64 = 20;
/// The longest name a passkey is kept under.
pub const MAX_NAME: usize = 64;

/// What the person is told when a passkey doesn't work, whatever the reason
/// (which goes to the log).
pub const REFUSED: &str = "this passkey didn't work: try again, or another way to sign in";

/// What a challenge is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ceremony {
    /// Signing in, or confirming who one is: an assertion.
    Assert,
    /// Adding a passkey to `user_id`, from the session whose token hashes to
    /// `session`.
    Register { user_id: i64, session: String },
}

#[derive(Debug, Clone)]
struct Challenge {
    ceremony: Ceremony,
    /// The public address it was made at, and its host (the RP ID).
    origin: String,
    rp_id: String,
    source: String,
    made: Instant,
}

/// Passkeys and the challenges waiting for them.
pub struct Passkeys {
    db: Db,
    settings: Arc<SettingsStore>,
    challenges: DashMap<String, Challenge>,
}

/// An assertion as the browser hands it over
/// (`PublicKeyCredential.toJSON()`), with the challenge it answers.
#[derive(Debug, Clone, Deserialize)]
pub struct Assertion {
    pub challenge: String,
    pub credential: AssertionCredential,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AssertionCredential {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub response: AssertionResponse,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssertionResponse {
    #[serde(rename = "clientDataJSON")]
    pub client_data_json: String,
    pub authenticator_data: String,
    pub signature: String,
    #[serde(default)]
    pub user_handle: Option<String>,
}

/// A new credential as the browser hands it over, with the challenge it
/// answers.
#[derive(Debug, Clone, Deserialize)]
pub struct Registration {
    pub challenge: String,
    pub credential: RegistrationCredential,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RegistrationCredential {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub response: RegistrationResponse,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistrationResponse {
    #[serde(rename = "clientDataJSON")]
    pub client_data_json: String,
    pub attestation_object: String,
}

/// A passkey as its owner sees it.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct PasskeyDto {
    pub id: i64,
    pub name: String,
    /// The host it signs in at.
    pub rp_id: String,
    /// Kept by a password manager or a cloud account, so on the owner's
    /// other devices too.
    pub backed_up: bool,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
}

#[derive(sqlx::FromRow)]
struct CredentialRow {
    id: i64,
    user_id: i64,
    public_key: Vec<u8>,
    rp_id: String,
    backup_eligible: bool,
    handle: Option<Vec<u8>>,
}

/// Who an assertion signed in as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Asserted {
    pub user_id: i64,
    pub passkey_id: i64,
}

impl Passkeys {
    pub fn new(db: Db, settings: Arc<SettingsStore>) -> Self {
        Passkeys { db, settings, challenges: DashMap::new() }
    }

    /// Whether passkeys are turned on.
    pub fn on(&self) -> bool {
        self.settings.get().passkey_sign_in
    }

    /// Refuses every ceremony while passkeys are off.
    fn turned_on(&self) -> Result<(), AppError> {
        if self.on() {
            return Ok(());
        }
        Err(AppError::ForbiddenAs("off", "passkeys are off on this server".into()))
    }

    /// A new challenge for `ceremony` at the public address `origin`, asked
    /// from `source`.
    fn challenge(&self, ceremony: Ceremony, origin: &str, source: Option<IpAddr>) -> Result<String, AppError> {
        self.turned_on()?;
        let rp_id = super::host_of(origin).ok_or_else(|| AppError::forbidden(super::NOT_LISTED))?;
        // A passkey belongs to a name: browsers make none for an address such
        // as http://127.0.0.1, a public address for the provider only.
        if rp_id.parse::<IpAddr>().is_ok() {
            return Err(AppError::bad_request(
                "passkeys need the server's name, not its IP address: open it at http://localhost or its name",
            ));
        }
        let source = super::source_of(source);
        self.challenges.retain(|_, c| c.made.elapsed() < CHALLENGE_LIFETIME);
        if self.challenges.iter().filter(|c| c.source == source).count() >= MAX_PER_ADDRESS {
            return Err(AppError::TooManyRequests("too many passkey requests, try again in a few minutes".into()));
        }
        super::make_room(&self.challenges, MAX_CHALLENGES, |c| c.made);
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).expect("the system's random numbers");
        let key = URL_SAFE_NO_PAD.encode(bytes);
        let made = Instant::now();
        self.challenges.insert(key.clone(), Challenge { ceremony, origin: origin.to_owned(), rp_id, source, made });
        Ok(key)
    }

    /// The challenge `key`, taken out: it answers once, whatever happens.
    fn take(&self, key: &str) -> Option<Challenge> {
        self.challenges.remove(key).map(|(_, c)| c).filter(|c| c.made.elapsed() < CHALLENGE_LIFETIME)
    }

    /// `PublicKeyCredentialRequestOptions` (as JSON) to sign in at `origin`,
    /// or to confirm who one is there: any of the
    /// server's passkeys for that address may answer, so none is named.
    pub fn sign_in_options(&self, origin: &str, source: Option<IpAddr>) -> Result<Json, AppError> {
        let challenge = self.challenge(Ceremony::Assert, origin, source)?;
        Ok(json!({
            "challenge": challenge,
            "rpId": super::host_of(origin),
            "timeout": CHALLENGE_LIFETIME.as_millis() as u64,
            "userVerification": "required",
            "allowCredentials": [],
        }))
    }

    /// `PublicKeyCredentialCreationOptions` (as JSON) for `user_id` to add a
    /// passkey at `origin`, from the session `session`.
    pub async fn registration_options(
        &self,
        user_id: i64,
        session: &str,
        origin: &str,
        server_name: &str,
        source: Option<IpAddr>,
    ) -> Result<Json, AppError> {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM passkeys WHERE user_id = ?")
            .bind(user_id)
            .fetch_one(&self.db.read)
            .await?;
        if count >= MAX_PER_ACCOUNT {
            return Err(AppError::bad_request(format!("an account keeps at most {MAX_PER_ACCOUNT} passkeys")));
        }
        let handle = self.handle(user_id).await?;
        let (username, display_name): (String, Option<String>) =
            sqlx::query_as("SELECT username, display_name FROM users WHERE id = ?")
                .bind(user_id)
                .fetch_one(&self.db.read)
                .await?;
        let rp_id = super::host_of(origin).ok_or_else(|| AppError::forbidden(super::NOT_LISTED))?;
        let existing: Vec<Vec<u8>> =
            sqlx::query_scalar("SELECT credential_id FROM passkeys WHERE user_id = ? AND rp_id = ?")
                .bind(user_id)
                .bind(&rp_id)
                .fetch_all(&self.db.read)
                .await?;
        let ceremony = Ceremony::Register { user_id, session: session.to_owned() };
        let challenge = self.challenge(ceremony, origin, source)?;
        let display = display_name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| username.clone());
        Ok(json!({
            "challenge": challenge,
            "rp": { "id": rp_id, "name": server_name },
            "user": { "id": URL_SAFE_NO_PAD.encode(handle), "name": username, "displayName": display },
            "pubKeyCredParams": webauthn::ALGORITHMS.iter().map(|alg| json!({ "type": "public-key", "alg": alg })).collect::<Vec<_>>(),
            "timeout": CHALLENGE_LIFETIME.as_millis() as u64,
            "attestation": "none",
            "authenticatorSelection": { "residentKey": "required", "requireResidentKey": true, "userVerification": "required" },
            "excludeCredentials": existing.iter().map(|id| json!({ "type": "public-key", "id": URL_SAFE_NO_PAD.encode(id) })).collect::<Vec<_>>(),
        }))
    }

    /// The account's user handle, made the first time it is needed.
    async fn handle(&self, user_id: i64) -> Result<Vec<u8>, AppError> {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).expect("the system's random numbers");
        sqlx::query("UPDATE users SET passkey_handle = ? WHERE id = ? AND passkey_handle IS NULL")
            .bind(&bytes[..])
            .bind(user_id)
            .execute(&self.db.write)
            .await?;
        let handle: Option<Vec<u8>> = sqlx::query_scalar("SELECT passkey_handle FROM users WHERE id = ?")
            .bind(user_id)
            .fetch_one(&self.db.write)
            .await?;
        handle.ok_or_else(|| AppError::Internal(anyhow::anyhow!("no passkey handle")))
    }

    /// Adds the passkey `answer` makes to `user_id`, from the session
    /// `session`, named after the browser that made it (`user_agent`), as
    /// a signed-in device is.
    pub async fn register(
        &self,
        user_id: i64,
        session: &str,
        answer: &Registration,
        user_agent: Option<&str>,
    ) -> Result<PasskeyDto, AppError> {
        self.turned_on()?;
        let name: String =
            crate::accounts::device_name(user_agent).chars().filter(|c| !c.is_control()).take(MAX_NAME).collect();
        let challenge = self.take(&answer.challenge).ok_or_else(|| refused("no such challenge, or it expired"))?;
        if challenge.ceremony != (Ceremony::Register { user_id, session: session.to_owned() }) {
            return Err(refused("a challenge of another ceremony or session"));
        }
        let credential = &answer.credential;
        if credential.kind != "public-key" {
            return Err(refused("not a public key credential"));
        }
        let decode = |text: &str| webauthn::base64url(text).ok_or_else(|| refused("not base64url"));
        let id = decode(&credential.id)?;
        let challenge_bytes = decode(&answer.challenge)?;
        let expected = Expected { challenge: &challenge_bytes, origin: &challenge.origin, rp_id: &challenge.rp_id };
        let new = webauthn::registration(
            &id,
            &decode(&credential.response.client_data_json)?,
            &decode(&credential.response.attestation_object)?,
            &expected,
        )
        .map_err(|why| refused(why.0))?;
        let now = now();
        let inserted = sqlx::query_scalar::<_, i64>(
            "INSERT INTO passkeys (user_id, credential_id, public_key, algorithm, rp_id, sign_count, backup_eligible,
                 backed_up, name, created_at)
             SELECT ?, ?, ?, ?, ?, ?, ?, ?, ?, ?
             WHERE (SELECT COUNT(*) FROM passkeys WHERE user_id = ?) < ?
             ON CONFLICT (credential_id) DO NOTHING
             RETURNING id",
        )
        .bind(user_id)
        .bind(&new.id)
        .bind(&new.public_key_cose)
        .bind(new.algorithm)
        .bind(&challenge.rp_id)
        .bind(i64::from(new.sign_count))
        .bind(new.backup_eligible)
        .bind(new.backed_up)
        .bind(&name)
        .bind(now)
        .bind(user_id)
        .bind(MAX_PER_ACCOUNT)
        .fetch_optional(&self.db.write)
        .await?;
        let Some(id) = inserted else {
            return Err(AppError::conflict("this passkey is already added, or the account has too many"));
        };
        Ok(PasskeyDto {
            id,
            name,
            rp_id: challenge.rp_id,
            backed_up: new.backed_up,
            created_at: now,
            last_used_at: None,
        })
    }

    /// Checks the assertion `answer` and moves its passkey's counter: whose
    /// passkey it was. `user_id`, for a confirmation, is the account it
    /// must be; signing in, the `userHandle` must name the passkey's
    /// owner. Failures are counted per address (`source`).
    pub async fn assert(
        &self,
        throttle: &Throttle,
        answer: &Assertion,
        user_id: Option<i64>,
        source: Option<IpAddr>,
    ) -> Result<Asserted, AppError> {
        self.turned_on()?;
        let attempt = throttle.begin(&format!("passkey@{}", super::source_of(source)))?;
        match self.check_assertion(answer, user_id).await {
            Ok(asserted) => {
                attempt.succeeded();
                Ok(asserted)
            }
            Err(Check::Refused(why)) => {
                attempt.failed();
                tracing::info!("a passkey was refused: {why}");
                Err(AppError::ForbiddenAs("passkey_refused", REFUSED.into()))
            }
            Err(Check::Failed(err)) => Err(err),
        }
    }

    async fn check_assertion(&self, answer: &Assertion, user_id: Option<i64>) -> Result<Asserted, Check> {
        let challenge = self.take(&answer.challenge).ok_or(Check::Refused("no such challenge, or it expired"))?;
        if challenge.ceremony != Ceremony::Assert {
            return Err(Check::Refused("a challenge of another ceremony"));
        }
        let credential = &answer.credential;
        if credential.kind != "public-key" {
            return Err(Check::Refused("not a public key credential"));
        }
        let decode = |text: &str| webauthn::base64url(text).ok_or(Check::Refused("not base64url"));
        let id = decode(&credential.id)?;
        if id.is_empty() || id.len() > webauthn::MAX_CREDENTIAL_ID {
            return Err(Check::Refused("a credential id of the wrong length"));
        }
        let row: Option<CredentialRow> = sqlx::query_as(
            "SELECT k.id, k.user_id, k.public_key, k.rp_id, k.backup_eligible, u.passkey_handle AS handle
             FROM passkeys k JOIN users u ON u.id = k.user_id WHERE k.credential_id = ?",
        )
        .bind(&id)
        .fetch_optional(&self.db.read)
        .await
        .map_err(|e| Check::Failed(e.into()))?;
        let row = row.ok_or(Check::Refused("an unknown passkey"))?;
        if user_id.is_some_and(|user| user != row.user_id) {
            return Err(Check::Refused("another account's passkey"));
        }
        match credential.response.user_handle.as_deref().filter(|h| !h.is_empty()) {
            Some(handle) => {
                if row.handle.is_none() || decode(handle)? != row.handle.clone().unwrap_or_default() {
                    return Err(Check::Refused("the user handle isn't the passkey owner's"));
                }
            }
            // Discoverable credentials always return it; a second step may
            // leave it out, the account being known.
            None if user_id.is_none() => return Err(Check::Refused("no user handle")),
            None => {}
        }
        let challenge_bytes = decode(&answer.challenge)?;
        let stored =
            Stored { public_key_cose: &row.public_key, rp_id: &row.rp_id, backup_eligible: row.backup_eligible };
        let expected = Expected { challenge: &challenge_bytes, origin: &challenge.origin, rp_id: &challenge.rp_id };
        let asserted = webauthn::assertion(
            &decode(&credential.response.client_data_json)?,
            &decode(&credential.response.authenticator_data)?,
            &decode(&credential.response.signature)?,
            &stored,
            &expected,
        )
        .map_err(|why| Check::Refused(why.0))?;
        let count = i64::from(asserted.sign_count);
        let moved = sqlx::query(
            "UPDATE passkeys SET sign_count = ?, backed_up = ?, last_used_at = ?
             WHERE id = ? AND (sign_count = 0 OR sign_count < ?)",
        )
        .bind(count)
        .bind(asserted.backed_up)
        .bind(now())
        .bind(row.id)
        .bind(count)
        .execute(&self.db.write)
        .await
        .map_err(|e| Check::Failed(e.into()))?;
        if moved.rows_affected() != 1 {
            tracing::warn!(
                "passkey {} of user {} sent a counter that didn't go up: it may be a copy",
                row.id,
                row.user_id
            );
            return Err(Check::Refused("the counter didn't go up"));
        }
        Ok(Asserted { user_id: row.user_id, passkey_id: row.id })
    }

    pub async fn list(&self, user_id: i64) -> sqlx::Result<Vec<PasskeyDto>> {
        sqlx::query_as(
            "SELECT id, name, rp_id, backed_up, created_at, last_used_at FROM passkeys WHERE user_id = ?
             ORDER BY created_at, id",
        )
        .bind(user_id)
        .fetch_all(&self.db.read)
        .await
    }

    /// Whether `user_id` has a passkey that works: one of its own, while
    /// passkeys are on.
    pub async fn any(&self, user_id: i64) -> sqlx::Result<bool> {
        if !self.on() {
            return Ok(false);
        }
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM passkeys WHERE user_id = ?)")
            .bind(user_id)
            .fetch_one(&self.db.read)
            .await
    }

    /// Forgets the challenges an account's sessions asked for (it was
    /// signed out, or deleted).
    pub fn forget_user(&self, user_id: i64) {
        self.challenges.retain(|_, c| !matches!(c.ceremony, Ceremony::Register { user_id: id, .. } if id == user_id));
    }
}

enum Check {
    Refused(&'static str),
    Failed(AppError),
}

fn refused(why: &'static str) -> AppError {
    tracing::info!("a new passkey was refused: {why}");
    AppError::ForbiddenAs("passkey_refused", REFUSED.into())
}
