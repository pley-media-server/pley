//! Webhooks: Pley tells other services what happens on it (playback, titles
//! added, requests) by posting to addresses administrators give, as Pley's
//! own signed JSON or as a chat or notification service's message
//! (docs/WEBHOOKS.md).
//!
//! * Only administrators see and change them, in the web app: no app's
//!   token reaches them.
//! * The address, the signing secret and extra headers are sealed in the
//!   database with a key derived from `secret.key`, as two-step sign-in's
//!   secrets are (services put their key in the address, some in its host
//!   name). Administrators read a saved address back in the web app; the log
//!   has its host alone, without its first label; the secret is shown once,
//!   and a header's value never; saved values go to the saved address only.
//! * Where they may go is checked as they are saved and at each connection
//!   ([`address`]); redirects aren't followed, and answers are read within
//!   bounds ([`deliver`]).
//! * What waits to be sent is kept in the database, sent a webhook at a time
//!   with backoff while its receiver is down, and given up once too late for
//!   what it tells; each webhook keeps its last deliveries for the settings.

pub mod address;
mod deliver;
pub mod event;
mod example;
pub mod formats;
mod watch;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use base64::Engine;
use parking_lot::{Mutex, RwLock};
use reqwest::header::{HeaderName, HeaderValue};
use ring::aead::{self, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::hmac;
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, Semaphore};
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::db::Db;
use crate::error::AppError;
use crate::settings::SettingsStore;
use crate::util::now;
pub use deliver::Failure;
use deliver::{Message, Outcome, Target};
use event::{Event, EventType};
use formats::Format;

/// What a signing secret starts with, as Standard Webhooks' do.
pub const SECRET_PREFIX: &str = "whsec_";
/// A secret's random bytes.
const SECRET_BYTES: usize = 32;
/// The most webhooks a server keeps.
pub const MAX_WEBHOOKS: usize = 50;
pub const MAX_NAME: usize = 80;
pub const MAX_HEADERS: usize = 8;
const MAX_HEADER_NAME: usize = 64;
const MAX_HEADER_VALUE: usize = 2048;
/// The most libraries and accounts a webhook may be limited to.
const MAX_LIBRARIES: usize = 200;
const MAX_USERS: usize = 500;
/// Deliveries a webhook keeps for the settings, those waiting aside.
pub const KEPT_DELIVERIES: usize = 50;
/// Deliveries that may wait for one webhook: past it, playback events go
/// first (they go stale in minutes), then those of whoever has the most.
const MAX_PENDING: usize = 500;
/// Deliveries waiting that the settings list, the newest: besides those
/// done, and the one being tried.
const WAITING_LISTED: usize = 50;
/// Attempts a delivery gets: the first, and one after each wait of
/// [`RETRY_AFTER_SECS`].
const MAX_ATTEMPTS: i64 = RETRY_AFTER_SECS.len() as i64 + 1;
/// How long a webhook rests after a delivery couldn't be written down, so a
/// database that won't take it isn't asked again and again.
const REST_AFTER_ERROR: i64 = 60;
/// How long the secret before a rotation signs too.
pub const ROTATION_GRACE_SECS: i64 = 24 * 3600;
/// Waits between attempts, from the first; the last attempt follows the
/// last wait. About 11 hours in all, within a day.
const RETRY_AFTER_SECS: [i64; 8] = [5, 30, 120, 600, 1800, 3600, 3 * 3600, 6 * 3600];
/// Deliveries sent at once, of a webhook each.
const AT_ONCE: usize = 8;

/// The webhooks, what waits to be sent to them, and their logs.
pub struct Webhooks {
    db: Db,
    settings: Arc<SettingsStore>,
    server_id: String,
    /// `None` while `secret.key` can't be used (the log says why): webhooks
    /// can't be added then, nor sent.
    sealer: Option<Sealer>,
    http: reqwest::Client,
    /// The enabled webhooks, opened, as events are matched against them.
    hooks: RwLock<Arc<Vec<Hook>>>,
    /// Something may be due to be sent.
    wake: Notify,
    /// Webhooks with a delivery on its way: one at a time each.
    working: Mutex<HashSet<i64>>,
    /// Webhooks whose receiver was down, busy or slow: until when they rest,
    /// and how many attempts in a row failed. All their deliveries wait
    /// meanwhile, so a receiver that is down is asked once at each step of
    /// [`RETRY_AFTER_SECS`], not once for each event.
    resting: Mutex<HashMap<i64, Rest>>,
    /// Webhooks whose last attempt failed, said once in the log.
    failing: Mutex<HashSet<i64>>,
    slots: Semaphore,
    /// What follows the server for the webhooks ([`watch`]).
    watching: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// Held while the enabled webhooks are read again: the last to read
    /// stores what it read last, after every change before it.
    reloading: tokio::sync::Mutex<()>,
    /// They couldn't be read again after a change: the next look at what
    /// is due reads them.
    stale: AtomicBool,
}

/// A webhook's rest after attempts that may go later failed.
#[derive(Debug, Clone, Copy, Default)]
struct Rest {
    until: i64,
    in_a_row: usize,
}

/// An enabled webhook as events are matched against it.
struct Hook {
    id: i64,
    format: Format,
    events: Vec<EventType>,
    libraries: Option<Vec<i64>>,
    users: Option<Vec<i64>>,
}

impl Hook {
    fn of(row: &Row) -> Hook {
        Hook {
            id: row.id,
            format: row.format(),
            events: row.events(),
            libraries: Row::ids(&row.library_ids),
            users: Row::ids(&row.user_ids),
        }
    }

    /// Whether it is sent `event`.
    fn wants(&self, event: &Event) -> bool {
        self.takes(event.kind, event.library_id, event.user_id)
    }

    /// Whether it is sent an event of `kind`, of library `library_id` and
    /// account `user_id`: one of its events, of a library and an account it
    /// is limited to. Live TV and requests aren't in a library, and a
    /// library's titles added aren't anyone's: limits don't hold those back.
    fn takes(&self, kind: EventType, library_id: Option<i64>, user_id: Option<i64>) -> bool {
        let within = |limit: &Option<Vec<i64>>, id: Option<i64>| match (limit, id) {
            (Some(ids), Some(id)) => ids.contains(&id),
            _ => true,
        };
        self.events.contains(&kind) && within(&self.libraries, library_id) && within(&self.users, user_id)
    }
}

/// A webhook as the settings show it: its address, which an administrator
/// edits, but never its secret or headers' values.
#[derive(Debug, Clone, Serialize)]
pub struct WebhookView {
    pub id: i64,
    pub name: String,
    pub format: Format,
    /// Its address's scheme, host and port; `null` while the address can't
    /// be read.
    pub origin: Option<String>,
    /// Its whole address, which may hold the service's key: the web app's
    /// administrators alone get it. `null` with `origin`.
    pub url: Option<String>,
    pub events: Vec<EventType>,
    /// The libraries and accounts it is limited to; `null`: all.
    pub library_ids: Option<Vec<i64>>,
    pub user_ids: Option<Vec<i64>>,
    /// The names of the headers it sends.
    pub headers: Vec<String>,
    pub enabled: bool,
    /// Its address, headers and secret can be read with this server's
    /// `secret.key`; when they can't (a database brought over without its
    /// key), the address is typed again, which makes a new secret.
    pub readable: bool,
    /// The secret before the last rotation signs too until then.
    pub previous_secret_until: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    /// Its last delivery tried (delivered or failed), and how.
    pub last: Option<LastDelivery>,
    /// Deliveries tried that failed one after another, since the last one
    /// delivered. Those never tried (dropped, or not sent when it was turned
    /// off) aren't counted: they say nothing of the receiver.
    pub failing: i64,
    /// Deliveries waiting to be sent.
    pub pending: i64,
    /// What went wrong with the last attempt at one still waiting, which is
    /// tried again: the receiver is down, busy or slow.
    pub retrying: Option<Failure>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LastDelivery {
    pub delivered: bool,
    pub at: i64,
    pub status: Option<u16>,
    pub error: Option<Failure>,
}

/// A new webhook, with its secret, shown this once.
#[derive(Debug, Serialize)]
pub struct Created {
    #[serde(flatten)]
    pub webhook: WebhookView,
    pub secret: String,
}

/// A webhook changed: with a new secret, shown this once, when the one
/// saved couldn't be read and the address was typed again.
#[derive(Debug, Serialize)]
pub struct Updated {
    #[serde(flatten)]
    pub webhook: WebhookView,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
}

/// A delivery, as the settings list them.
#[derive(Debug, Clone, Serialize)]
pub struct DeliveryView {
    pub id: i64,
    pub event: String,
    /// The webhook's format it was made for: one made for another isn't
    /// sent again.
    pub format: Format,
    pub summary: String,
    /// What was sent.
    pub body: String,
    pub test: bool,
    pub created_at: i64,
    /// pending, delivered or failed.
    pub state: String,
    pub attempts: i64,
    pub next_at: Option<i64>,
    /// The last attempt's.
    pub status: Option<i64>,
    pub error: Option<Failure>,
    pub duration_ms: Option<i64>,
    pub done_at: Option<i64>,
}

/// A webhook's name and its address, which problem reports leave out.
pub struct Private {
    pub name: String,
    pub address: Option<Url>,
}

/// A delivery waiting, as an attempt reads it.
#[derive(sqlx::FromRow)]
struct Pending {
    webhook_id: i64,
    message_id: String,
    event: String,
    format: String,
    user_id: Option<i64>,
    library_id: Option<i64>,
    body: String,
    created_at: i64,
    attempts: i64,
}

#[derive(sqlx::FromRow)]
struct DeliveryRow {
    id: i64,
    event: String,
    format: String,
    summary: String,
    body: String,
    test: bool,
    created_at: i64,
    state: String,
    attempts: i64,
    next_at: Option<i64>,
    status: Option<i64>,
    error: Option<String>,
    duration_ms: Option<i64>,
    done_at: Option<i64>,
}

impl From<DeliveryRow> for DeliveryView {
    fn from(row: DeliveryRow) -> Self {
        DeliveryView {
            id: row.id,
            event: row.event,
            format: Format::parse(&row.format).unwrap_or(Format::Pley),
            summary: row.summary,
            body: row.body,
            test: row.test,
            created_at: row.created_at,
            state: row.state,
            attempts: row.attempts,
            next_at: row.next_at,
            status: row.status,
            error: row.error.and_then(|e| serde_json::from_str(&e).ok()),
            duration_ms: row.duration_ms,
            done_at: row.done_at,
        }
    }
}

/// A header to send, as the settings send it: `value` left out keeps the
/// saved one, while the address stays the same.
#[derive(Debug, Clone, Deserialize)]
pub struct HeaderInput {
    pub name: String,
    #[serde(default)]
    pub value: Option<String>,
}

/// A new webhook.
#[derive(Debug, Deserialize)]
pub struct Draft {
    pub name: String,
    pub format: String,
    pub url: String,
    #[serde(default)]
    pub events: Vec<String>,
    #[serde(default)]
    pub library_ids: Option<Vec<i64>>,
    #[serde(default)]
    pub user_ids: Option<Vec<i64>>,
    #[serde(default)]
    pub headers: Vec<HeaderInput>,
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

/// Changes to a webhook: what is left out stays. A new `url` takes the
/// headers' values again (`headers`, every value typed): saved ones go to
/// the saved address only.
#[derive(Debug, Default, Deserialize)]
pub struct Patch {
    pub name: Option<String>,
    pub format: Option<String>,
    pub url: Option<String>,
    pub events: Option<Vec<String>>,
    #[serde(default, deserialize_with = "crate::api::nullable")]
    pub library_ids: Option<Option<Vec<i64>>>,
    #[serde(default, deserialize_with = "crate::api::nullable")]
    pub user_ids: Option<Option<Vec<i64>>>,
    pub headers: Option<Vec<HeaderInput>>,
    pub enabled: Option<bool>,
}

/// A test sent by hand, to a saved webhook (with its format, name and
/// headers as the form has them, a header without a value keeping the
/// saved one; no `headers`: the saved ones) or to one not saved yet (every
/// header's value typed).
#[derive(Debug, Default, Deserialize)]
pub struct TestRequest {
    pub name: Option<String>,
    pub format: Option<String>,
    /// Not saved yet: where to send it.
    pub url: Option<String>,
    #[serde(default)]
    pub headers: Option<Vec<HeaderInput>>,
}

/// Which example to make: a format's message about an event.
#[derive(Debug, Deserialize)]
pub struct ExampleRequest {
    pub format: String,
    pub event: String,
}

/// What a webhook would send, made up.
#[derive(Debug, Clone, Serialize)]
pub struct Example {
    pub body: String,
}

/// How a test went.
#[derive(Debug, Clone, Serialize)]
pub struct TestResult {
    pub ok: bool,
    pub status: Option<u16>,
    pub ms: u64,
    pub error: Option<Failure>,
}

#[derive(sqlx::FromRow)]
struct Row {
    id: i64,
    name: String,
    format: String,
    url: String,
    secret: String,
    previous_secret: Option<String>,
    previous_until: Option<i64>,
    headers: Option<String>,
    events: String,
    library_ids: Option<String>,
    user_ids: Option<String>,
    enabled: bool,
    created_at: i64,
    updated_at: i64,
}

impl Row {
    /// Whether what is sent goes where, and as, it does by `other`.
    fn sent_as(&self, other: &Row) -> bool {
        (&self.url, &self.headers, &self.secret, &self.format)
            == (&other.url, &other.headers, &other.secret, &other.format)
    }

    fn format(&self) -> Format {
        Format::parse(&self.format).unwrap_or(Format::Pley)
    }

    fn events(&self) -> Vec<EventType> {
        serde_json::from_str::<Vec<String>>(&self.events)
            .unwrap_or_default()
            .iter()
            .filter_map(|e| EventType::parse(e))
            .collect()
    }

    fn ids(json: &Option<String>) -> Option<Vec<i64>> {
        json.as_deref().and_then(|j| serde_json::from_str(j).ok())
    }
}

/// What a webhook may be limited to.
#[derive(Debug, Clone, Copy)]
enum Limit {
    Libraries,
    Users,
}

/// What a webhook keeps sealed: told apart, so one can't pass for another.
#[derive(Debug, Clone, Copy)]
enum Field {
    Url = 1,
    Secret = 2,
    PreviousSecret = 3,
    Headers = 4,
}

/// Seals what webhooks keep secret (ChaCha20-Poly1305), with a key derived
/// from `secret.key`, each value bound to its webhook and field.
struct Sealer(LessSafeKey);

impl Sealer {
    fn load(data_dir: &Path) -> Option<Sealer> {
        // TwoStep::new says in the log why the key can't be used.
        let secret = crate::two_step::load_key(&data_dir.join(crate::two_step::KEY_FILE)).ok()?;
        let derived = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, &secret), b"pley webhook secrets");
        UnboundKey::new(&aead::CHACHA20_POLY1305, derived.as_ref()).ok().map(|key| Sealer(LessSafeKey::new(key)))
    }

    fn aad(id: i64, field: Field) -> [u8; 16] {
        let mut aad = *b"webhook\0\0\0\0\0\0\0\0\0";
        aad[7] = field as u8;
        aad[8..].copy_from_slice(&id.to_be_bytes());
        aad
    }

    fn seal(&self, id: i64, field: Field, plain: &[u8]) -> String {
        let mut nonce = [0u8; aead::NONCE_LEN];
        getrandom::fill(&mut nonce).expect("the system's random numbers");
        let mut sealed = plain.to_vec();
        self.0
            .seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(Self::aad(id, field)), &mut sealed)
            .expect("sealing fits in memory");
        let mut out = nonce.to_vec();
        out.extend_from_slice(&sealed);
        base64::engine::general_purpose::STANDARD.encode(out)
    }

    fn open(&self, id: i64, field: Field, sealed: &str) -> Option<Vec<u8>> {
        let mut nonce = base64::engine::general_purpose::STANDARD.decode(sealed).ok()?;
        if nonce.len() <= aead::NONCE_LEN {
            return None;
        }
        let mut data = nonce.split_off(aead::NONCE_LEN);
        let nonce = Nonce::try_assume_unique_for_key(&nonce).ok()?;
        self.0.open_in_place(nonce, Aad::from(Self::aad(id, field)), &mut data).ok().map(|plain| plain.to_vec())
    }

    fn open_text(&self, id: i64, field: Field, sealed: &str) -> Option<String> {
        String::from_utf8(self.open(id, field, sealed)?).ok()
    }
}

/// A webhook's saved address and headers, opened.
struct Opened {
    url: Url,
    headers: Vec<(String, String)>,
}

/// A new signing secret: `whsec_` and 32 random bytes in base64.
fn new_secret() -> String {
    let mut bytes = [0u8; SECRET_BYTES];
    getrandom::fill(&mut bytes).expect("the system's random numbers");
    format!("{SECRET_PREFIX}{}", base64::engine::general_purpose::STANDARD.encode(bytes))
}

/// A `webhook-id`: `msg_` and 128 random bits.
fn new_message_id() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("the system's random numbers");
    format!("msg_{}", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes))
}

fn unavailable() -> AppError {
    AppError::Unavailable(format!(
        "webhooks are unavailable: the server can't use its {} (its log says why)",
        crate::two_step::KEY_FILE
    ))
}

fn not_found() -> AppError {
    AppError::not_found("no such webhook")
}

/// A saved address another server's `secret.key` sealed.
fn unreadable() -> AppError {
    AppError::bad_request(format!(
        "type the address again: it can't be read with this server's {}",
        crate::two_step::KEY_FILE
    ))
}

/// The webhook changed between reading it and writing it.
fn changed_meanwhile() -> AppError {
    AppError::conflict("the webhook changed meanwhile: look at it again")
}

/// A signing secret another server's `secret.key` sealed.
fn secret_unreadable() -> AppError {
    AppError::bad_request(format!(
        "make a new signing secret: the saved one can't be read with this server's {}",
        crate::two_step::KEY_FILE
    ))
}

/// The events that go stale in minutes: dropped first when too many wait.
const SHORT_LIVED: &str = "('playback.started', 'playback.paused', 'playback.resumed', 'playback.stopped')";

/// A webhook's name, trimmed: 1 to [`MAX_NAME`] characters, none of them
/// control characters.
fn clean_name(name: &str) -> Result<String, AppError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AppError::bad_request("give the webhook a name"));
    }
    if name.chars().count() > MAX_NAME || name.chars().any(|c| c.is_control() || crate::oauth::clients::is_format(c)) {
        return Err(AppError::bad_request(format!("a name is {MAX_NAME} characters at most, on one line")));
    }
    Ok(name.to_owned())
}

fn format_named(name: &str) -> Result<Format, AppError> {
    Format::parse(name).ok_or_else(|| {
        let known = Format::ALL.map(Format::as_str).join(", ");
        AppError::bad_request(format!("no such format: {name} (one of {known})"))
    })
}

/// The events named, each once, in [`EventType::ALL`]'s order.
fn events_named(names: &[String]) -> Result<Vec<EventType>, AppError> {
    let mut chosen = HashSet::new();
    for name in names {
        match EventType::parse(name).filter(|e| *e != EventType::Test) {
            Some(event) => {
                chosen.insert(event);
            }
            None => return Err(AppError::bad_request(format!("no such event: {name}"))),
        }
    }
    if chosen.is_empty() {
        return Err(AppError::bad_request("choose at least one event to send"));
    }
    Ok(EventType::ALL.into_iter().filter(|e| chosen.contains(e)).collect())
}

/// An address for `format`, checked.
fn url_for(text: &str, format: Format) -> Result<Url, AppError> {
    let url = address::check(text).map_err(|why| AppError::bad_request(why.0))?;
    format.check(&url).map_err(|why| AppError::bad_request(why.0))?;
    Ok(url)
}

/// Headers webhooks never send of their own: what the connection and the
/// body need, and what Pley signs with.
fn reserved_header(name: &str) -> bool {
    matches!(
        name,
        "host"
            | "content-length"
            | "content-type"
            | "transfer-encoding"
            | "connection"
            | "keep-alive"
            | "upgrade"
            | "te"
            | "trailer"
            | "expect"
    ) || name.starts_with("proxy-")
        || name.starts_with("webhook-")
}

/// The headers to send: names checked and each once, values typed or, while
/// the address stays the same (`saved`), kept.
fn headers_of(inputs: &[HeaderInput], saved: Option<&[(String, String)]>) -> Result<Vec<(String, String)>, AppError> {
    if inputs.len() > MAX_HEADERS {
        return Err(AppError::bad_request(format!("a webhook sends {MAX_HEADERS} headers at most")));
    }
    let mut out: Vec<(String, String)> = Vec::new();
    for input in inputs {
        let name = input.name.trim();
        let lower = name.to_ascii_lowercase();
        if name.is_empty() || name.len() > MAX_HEADER_NAME || HeaderName::from_bytes(name.as_bytes()).is_err() {
            return Err(AppError::bad_request(format!("{name:?} isn't a header's name")));
        }
        if reserved_header(&lower) {
            return Err(AppError::bad_request(format!("Pley sets {name} itself")));
        }
        if out.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)) {
            return Err(AppError::bad_request(format!("{name} is given twice")));
        }
        let value = match input.value.as_deref().map(str::trim) {
            Some(value) => {
                let printable = value.bytes().all(|b| b == b'\t' || (0x20..0x7f).contains(&b));
                if value.is_empty() || value.len() > MAX_HEADER_VALUE || !printable {
                    return Err(AppError::bad_request(format!(
                        "{name}'s value is 1 to {MAX_HEADER_VALUE} characters, letters, digits and punctuation"
                    )));
                }
                value.to_owned()
            }
            None => match saved.and_then(|s| s.iter().find(|(n, _)| n.eq_ignore_ascii_case(name))) {
                Some((_, value)) => value.clone(),
                None if saved.is_some() => return Err(AppError::bad_request(format!("type {name}'s value"))),
                None => {
                    return Err(AppError::bad_request(format!(
                        "type {name}'s value again for this address: saved values go to the saved address only"
                    )));
                }
            },
        };
        out.push((name.to_owned(), value));
    }
    Ok(out)
}

fn ids_json(ids: &Option<Vec<i64>>) -> Option<String> {
    ids.as_ref().map(|ids| serde_json::to_string(ids).unwrap_or_default())
}

impl Webhooks {
    pub fn new(db: Db, settings: Arc<SettingsStore>, data_dir: &Path) -> Self {
        Self {
            db,
            settings,
            server_id: crate::identity::load_id(data_dir),
            sealer: Sealer::load(data_dir),
            http: deliver::client(),
            hooks: RwLock::new(Arc::new(Vec::new())),
            wake: Notify::new(),
            working: Mutex::new(HashSet::new()),
            resting: Mutex::new(HashMap::new()),
            failing: Mutex::new(HashSet::new()),
            slots: Semaphore::new(AT_ONCE),
            watching: Mutex::default(),
            reloading: tokio::sync::Mutex::new(()),
            stale: AtomicBool::new(false),
        }
    }

    /// Reads the enabled webhooks again, after one changed.
    pub async fn reload(&self) -> sqlx::Result<()> {
        let _one_at_a_time = self.reloading.lock().await;
        let rows: Vec<Row> =
            sqlx::query_as("SELECT * FROM webhooks WHERE enabled = 1 ORDER BY id").fetch_all(&self.db.read).await?;
        *self.hooks.write() = Arc::new(rows.iter().map(Hook::of).collect());
        Ok(())
    }

    /// [`Self::reload`] after a change that is saved: one that fails is said
    /// in the log and done again by the next look at what is due, rather than
    /// failing what was saved.
    async fn reload_after_change(&self) {
        if let Err(err) = self.reload().await {
            tracing::warn!("webhooks: reading them again failed, and is tried again in a moment: {err}");
            self.stale.store(true, Ordering::SeqCst);
        }
    }

    /// Whether webhooks can be added and sent: the server can use its
    /// `secret.key`.
    pub fn available(&self) -> bool {
        self.sealer.is_some()
    }

    /// Whether any enabled webhook is sent `kind`: what isn't needn't be
    /// looked up.
    pub fn wants(&self, kind: EventType) -> bool {
        self.hooks.read().iter().any(|h| h.events.contains(&kind))
    }

    /// The server as events name it.
    pub fn server(&self) -> event::Server {
        let name = self.settings.get().server_name.trim().to_owned();
        event::Server { id: self.server_id.clone(), name: if name.is_empty() { "Pley".into() } else { name } }
    }

    /// An event of `kind` about `data`, happening now.
    pub fn event(&self, kind: EventType, data: event::Data) -> Event {
        let at = now();
        Event {
            kind,
            timestamp: event::timestamp(at),
            server: self.server(),
            data,
            at,
            library_id: None,
            user_id: None,
        }
    }

    fn language(&self) -> &'static str {
        crate::i18n::server_language(&self.settings.get().language)
    }

    fn open(&self, row: &Row) -> Option<Opened> {
        let sealer = self.sealer.as_ref()?;
        let url = sealer.open_text(row.id, Field::Url, &row.url)?.parse().ok()?;
        let headers = match &row.headers {
            Some(sealed) => serde_json::from_str(&sealer.open_text(row.id, Field::Headers, sealed)?).ok()?,
            None => Vec::new(),
        };
        Some(Opened { url, headers })
    }

    /// `, to <host>` for the log, as [`address::host_for_log`] names it;
    /// nothing while the address can't be read.
    fn to_host(&self, row: &Row) -> String {
        self.open(row).map(|o| format!(", to {}", address::host_for_log(&o.url))).unwrap_or_default()
    }

    fn secret_readable(&self, row: &Row) -> bool {
        self.sealer.as_ref().is_some_and(|sealer| sealer.open(row.id, Field::Secret, &row.secret).is_some())
    }

    /// The secrets a delivery of `row` is signed with now.
    fn secrets(&self, row: &Row) -> Option<Vec<String>> {
        let sealer = self.sealer.as_ref()?;
        let mut secrets = vec![sealer.open_text(row.id, Field::Secret, &row.secret)?];
        if let (Some(previous), Some(until)) = (&row.previous_secret, row.previous_until)
            && until > now()
            && let Some(previous) = sealer.open_text(row.id, Field::PreviousSecret, previous)
        {
            secrets.push(previous);
        }
        Some(secrets)
    }

    async fn row(&self, id: i64) -> Result<Row, AppError> {
        sqlx::query_as("SELECT * FROM webhooks WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.db.read)
            .await?
            .ok_or_else(not_found)
    }

    async fn view(&self, row: &Row) -> sqlx::Result<WebhookView> {
        let last: Option<(String, i64, Option<i64>, Option<String>)> = sqlx::query_as(
            "SELECT state, COALESCE(done_at, created_at), status, error FROM webhook_deliveries
             WHERE webhook_id = ? AND state != 'pending' AND attempts > 0
               AND COALESCE(json_extract(error, '$.code'), '') NOT IN ('dropped', 'disabled', 'changed')
             ORDER BY id DESC LIMIT 1",
        )
        .bind(row.id)
        .fetch_optional(&self.db.read)
        .await?;
        let failing: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM webhook_deliveries
             WHERE webhook_id = ?1 AND state = 'failed' AND attempts > 0
               AND COALESCE(json_extract(error, '$.code'), '') NOT IN ('dropped', 'disabled', 'changed')
               AND id > COALESCE((SELECT MAX(id) FROM webhook_deliveries WHERE webhook_id = ?1 AND state = 'delivered'), 0)",
        )
        .bind(row.id)
        .fetch_one(&self.db.read)
        .await?;
        let pending: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM webhook_deliveries WHERE webhook_id = ? AND state = 'pending'")
                .bind(row.id)
                .fetch_one(&self.db.read)
                .await?;
        let retrying: Option<String> = sqlx::query_scalar(
            "SELECT error FROM webhook_deliveries
             WHERE webhook_id = ? AND state = 'pending' AND attempts > 0 AND error IS NOT NULL
             ORDER BY id DESC LIMIT 1",
        )
        .bind(row.id)
        .fetch_optional(&self.db.read)
        .await?;
        let opened = self.open(row);
        Ok(WebhookView {
            id: row.id,
            name: row.name.clone(),
            format: row.format(),
            origin: opened.as_ref().map(|o| address::origin(&o.url)),
            url: opened.as_ref().map(|o| o.url.to_string()),
            events: row.events(),
            library_ids: Row::ids(&row.library_ids),
            user_ids: Row::ids(&row.user_ids),
            headers: opened.as_ref().map(|o| o.headers.iter().map(|(n, _)| n.clone()).collect()).unwrap_or_default(),
            enabled: row.enabled,
            readable: opened.is_some() && self.secret_readable(row),
            previous_secret_until: row.previous_until.filter(|until| *until > now()),
            created_at: row.created_at,
            updated_at: row.updated_at,
            last: last.map(|(state, at, status, error)| LastDelivery {
                delivered: state == "delivered",
                at,
                status: status.and_then(|s| u16::try_from(s).ok()),
                error: error.and_then(|e| serde_json::from_str(&e).ok()),
            }),
            failing,
            pending,
            retrying: retrying.and_then(|e| serde_json::from_str(&e).ok()),
        })
    }

    /// What is private about each webhook.
    pub async fn private(&self) -> sqlx::Result<Vec<Private>> {
        let rows: Vec<Row> = sqlx::query_as("SELECT * FROM webhooks").fetch_all(&self.db.read).await?;
        Ok(rows
            .into_iter()
            .map(|row| Private { address: self.open(&row).map(|opened| opened.url), name: row.name })
            .collect())
    }

    /// Every webhook, oldest first.
    pub async fn list(&self) -> Result<Vec<WebhookView>, AppError> {
        let rows: Vec<Row> = sqlx::query_as("SELECT * FROM webhooks ORDER BY id").fetch_all(&self.db.read).await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            out.push(self.view(row).await?);
        }
        Ok(out)
    }

    /// Checks that `ids` name libraries (`Limit::Libraries`) or accounts,
    /// each once.
    async fn existing(&self, limit: Limit, ids: Option<Vec<i64>>) -> Result<Option<Vec<i64>>, AppError> {
        let Some(mut ids) = ids else { return Ok(None) };
        ids.sort_unstable();
        ids.dedup();
        let (what, max, query) = match limit {
            Limit::Libraries => ("library", MAX_LIBRARIES, "SELECT EXISTS (SELECT 1 FROM libraries WHERE id = ?)"),
            Limit::Users => ("account", MAX_USERS, "SELECT EXISTS (SELECT 1 FROM users WHERE id = ?)"),
        };
        if ids.is_empty() {
            return Err(AppError::bad_request(format!("choose at least one {what}, or all of them")));
        }
        if ids.len() > max {
            return Err(AppError::bad_request(format!("choose {max} at most, or all of them")));
        }
        for &id in &ids {
            let found: bool = sqlx::query_scalar(query).bind(id).fetch_one(&self.db.read).await?;
            if !found {
                return Err(AppError::bad_request(format!("no such {what}: {id}")));
            }
        }
        Ok(Some(ids))
    }

    /// Adds a webhook: its secret comes back this once.
    pub async fn create(&self, draft: Draft, by: &str) -> Result<Created, AppError> {
        let sealer = self.sealer.as_ref().ok_or_else(unavailable)?;
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM webhooks").fetch_one(&self.db.read).await?;
        if count as usize >= MAX_WEBHOOKS {
            return Err(AppError::bad_request(format!("a server keeps {MAX_WEBHOOKS} webhooks at most")));
        }
        let name = clean_name(&draft.name)?;
        let format = format_named(&draft.format)?;
        let url = url_for(&draft.url, format)?;
        let events = events_named(&draft.events)?;
        let libraries = self.existing(Limit::Libraries, draft.library_ids).await?;
        let users = self.existing(Limit::Users, draft.user_ids).await?;
        let headers = headers_of(&draft.headers, Some(&[]))?;
        let secret = new_secret();
        let at = now();
        let mut tx = self.db.write.begin().await?;
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO webhooks (name, format, url, secret, events, library_ids, user_ids, enabled, created_at,
                                   updated_at)
             VALUES (?, ?, '', '', ?, ?, ?, ?, ?, ?) RETURNING id",
        )
        .bind(&name)
        .bind(format.as_str())
        .bind(serde_json::to_string(&events.iter().map(|e| e.as_str()).collect::<Vec<_>>()).unwrap_or_default())
        .bind(ids_json(&libraries))
        .bind(ids_json(&users))
        .bind(draft.enabled)
        .bind(at)
        .bind(at)
        .fetch_one(&mut *tx)
        .await?;
        let sealed_headers = (!headers.is_empty())
            .then(|| sealer.seal(id, Field::Headers, serde_json::to_string(&headers).unwrap_or_default().as_bytes()));
        sqlx::query("UPDATE webhooks SET url = ?, secret = ?, headers = ? WHERE id = ?")
            .bind(sealer.seal(id, Field::Url, url.as_str().as_bytes()))
            .bind(sealer.seal(id, Field::Secret, secret.as_bytes()))
            .bind(sealed_headers)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        tracing::info!("{by} added webhook {id} ({name}), to {}", address::host_for_log(&url));
        self.reload_after_change().await;
        let row = self.row(id).await?;
        Ok(Created { webhook: self.view(&row).await?, secret })
    }

    /// Changes webhook `id`. What waits for it goes at once: a webhook is
    /// usually changed to fix it.
    pub async fn update(&self, id: i64, patch: Patch, by: &str) -> Result<Updated, AppError> {
        let row = self.row(id).await?;
        // Needed only to seal: without a usable key a webhook is still
        // renamed, turned off, and its events and limits changed.
        let sealer = || self.sealer.as_ref().ok_or_else(unavailable);
        let saved = self.open(&row);
        let format = match &patch.format {
            Some(name) => format_named(name)?,
            None => row.format(),
        };
        let url = match patch.url.as_deref() {
            Some(text) => Some(url_for(text, format)?),
            // Another format must suit the saved address.
            None if patch.format.is_some() => {
                let saved =
                    saved.as_ref().ok_or_else(|| if self.sealer.is_none() { unavailable() } else { unreadable() })?;
                format.check(&saved.url).map_err(|why| AppError::bad_request(why.0))?;
                None
            }
            None => None,
        };
        // The saved headers' values stay only with the saved address.
        let same_address = match (&url, &saved) {
            (Some(new), Some(saved)) => *new == saved.url,
            (None, _) => true,
            (Some(_), None) => false,
        };
        let kept = saved.as_ref().filter(|_| same_address).map(|s| s.headers.as_slice());
        let headers = match &patch.headers {
            Some(inputs) => Some(headers_of(inputs, kept)?),
            None if same_address => None,
            None => {
                let inputs: Vec<HeaderInput> = saved
                    .iter()
                    .flat_map(|s| &s.headers)
                    .map(|(name, _)| HeaderInput { name: name.clone(), value: None })
                    .collect();
                Some(headers_of(&inputs, None)?)
            }
        };
        let name = patch.name.as_deref().map(clean_name).transpose()?;
        let events = patch.events.as_deref().map(events_named).transpose()?;
        let libraries = match patch.library_ids {
            Some(ids) => Some(self.existing(Limit::Libraries, ids).await?),
            None => None,
        };
        let users = match patch.user_ids {
            Some(ids) => Some(self.existing(Limit::Users, ids).await?),
            None => None,
        };
        let mut tx = self.db.write.begin().await?;
        // Only on the webhook as it was read: a change made meanwhile (a new
        // address, say) mustn't meet the headers' values kept for the one
        // before. Once this has written, the transaction holds the row.
        let written = sqlx::query(
            "UPDATE webhooks SET name = COALESCE(?, name), format = ?, events = COALESCE(?, events),
                                 enabled = COALESCE(?, enabled), updated_at = ?
             WHERE id = ? AND url = ? AND secret = ? AND headers IS ? AND format = ?",
        )
        .bind(&name)
        .bind(format.as_str())
        .bind(
            events
                .map(|e| serde_json::to_string(&e.iter().map(|e| e.as_str()).collect::<Vec<_>>()).unwrap_or_default()),
        )
        .bind(patch.enabled)
        .bind(now())
        .bind(id)
        .bind(&row.url)
        .bind(&row.secret)
        .bind(&row.headers)
        .bind(&row.format)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if written == 0 {
            return Err(changed_meanwhile());
        }
        if let Some(libraries) = libraries {
            sqlx::query("UPDATE webhooks SET library_ids = ? WHERE id = ?")
                .bind(ids_json(&libraries))
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        if let Some(users) = users {
            sqlx::query("UPDATE webhooks SET user_ids = ? WHERE id = ?")
                .bind(ids_json(&users))
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        if let Some(url) = &url {
            sqlx::query("UPDATE webhooks SET url = ? WHERE id = ?")
                .bind(sealer()?.seal(id, Field::Url, url.as_str().as_bytes()))
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        if let Some(headers) = &headers {
            let sealed = match headers.is_empty() {
                true => None,
                false => Some(sealer()?.seal(
                    id,
                    Field::Headers,
                    serde_json::to_string(headers).unwrap_or_default().as_bytes(),
                )),
            };
            sqlx::query("UPDATE webhooks SET headers = ? WHERE id = ?").bind(sealed).bind(id).execute(&mut *tx).await?;
        }
        // A new secret, shown once: for a webhook given Pley's own format,
        // whose secret was never shown, and for one whose secret can't be
        // read any more once the address is typed again, so it works again.
        let secret = ((format.signed() && !row.format().signed()) || (url.is_some() && !self.secret_readable(&row)))
            .then(new_secret);
        if let Some(secret) = &secret {
            sqlx::query("UPDATE webhooks SET secret = ?, previous_secret = NULL, previous_until = NULL WHERE id = ?")
                .bind(sealer()?.seal(id, Field::Secret, secret.as_bytes()))
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        if patch.enabled == Some(false) {
            drop_pending(&mut tx, id, &Failure::Disabled).await?;
        } else if format != row.format() {
            // What waits was made for the format before.
            drop_pending(&mut tx, id, &Failure::Changed).await?;
        }
        tx.commit().await?;
        let host = |url: &Url| address::host_for_log(url);
        match (&url, &saved) {
            (Some(url), Some(saved)) if !same_address => {
                tracing::info!("{by} moved webhook {id} ({}) from {} to {}", row.name, host(&saved.url), host(url));
            }
            (Some(url), None) => tracing::info!("{by} moved webhook {id} ({}) to {}", row.name, host(url)),
            _ => tracing::info!("{by} changed webhook {id} ({})", row.name),
        }
        self.reload_after_change().await;
        // What waits and the webhook no longer takes isn't sent (`attempt`).
        self.ready_again(id).await?;
        // Shown only where it signs; kept either way, so all is readable again.
        let secret = secret.filter(|_| format.signed());
        Ok(Updated { webhook: self.view(&self.row(id).await?).await?, secret })
    }

    /// Webhook `id` may take deliveries again (it was changed, or a test
    /// got through): it rests no more, and what waits for it goes, with its
    /// attempts ahead of it again.
    async fn ready_again(&self, id: i64) -> sqlx::Result<()> {
        self.resting.lock().remove(&id);
        sqlx::query(
            "UPDATE webhook_deliveries SET next_at = MIN(next_at, ?1), attempts = MIN(attempts, 1)
             WHERE webhook_id = ?2 AND state = 'pending'",
        )
        .bind(now())
        .bind(id)
        .execute(&self.db.write)
        .await?;
        self.wake.notify_one();
        Ok(())
    }

    /// Removes webhook `id`, with its deliveries.
    pub async fn delete(&self, id: i64, by: &str) -> Result<(), AppError> {
        let row = self.row(id).await?;
        sqlx::query("DELETE FROM webhooks WHERE id = ?").bind(id).execute(&self.db.write).await?;
        tracing::info!("{by} removed webhook {id} ({}{})", row.name, self.to_host(&row));
        self.resting.lock().remove(&id);
        self.failing.lock().remove(&id);
        self.reload_after_change().await;
        Ok(())
    }

    /// A new signing secret for webhook `id`, shown this once. The one
    /// before goes on signing for [`ROTATION_GRACE_SECS`], beside it.
    pub async fn rotate_secret(&self, id: i64, by: &str) -> Result<Created, AppError> {
        let row = self.row(id).await?;
        let sealer = self.sealer.as_ref().ok_or_else(unavailable)?;
        let secret = new_secret();
        let previous = sealer
            .open_text(id, Field::Secret, &row.secret)
            .map(|old| sealer.seal(id, Field::PreviousSecret, old.as_bytes()));
        let until = previous.as_ref().map(|_| now() + ROTATION_GRACE_SECS);
        // Over the secret read: another made meanwhile isn't lost unseen.
        let written = sqlx::query(
            "UPDATE webhooks SET secret = ?, previous_secret = ?, previous_until = ?, updated_at = ?
             WHERE id = ? AND secret = ?",
        )
        .bind(sealer.seal(id, Field::Secret, secret.as_bytes()))
        .bind(previous)
        .bind(until)
        .bind(now())
        .bind(id)
        .bind(&row.secret)
        .execute(&self.db.write)
        .await?
        .rows_affected();
        if written == 0 {
            return Err(changed_meanwhile());
        }
        tracing::info!("{by} made a new signing secret for webhook {id} ({}{})", row.name, self.to_host(&row));
        Ok(Created { webhook: self.view(&self.row(id).await?).await?, secret })
    }

    /// Webhook `id`'s last deliveries, newest first: those done (the last
    /// [`KEPT_DELIVERIES`]), and of those waiting the one being tried and
    /// the newest [`WAITING_LISTED`].
    pub async fn deliveries(&self, id: i64) -> Result<Vec<DeliveryView>, AppError> {
        self.row(id).await?;
        let rows: Vec<DeliveryRow> = sqlx::query_as(
            "SELECT id, event, format, summary, body, test, created_at, state, attempts, next_at, status, error,
                    duration_ms, done_at
             FROM webhook_deliveries
             WHERE webhook_id = ?1 AND (state != 'pending' OR attempts > 0 OR id IN (
                 SELECT id FROM webhook_deliveries WHERE webhook_id = ?1 AND state = 'pending' ORDER BY id DESC LIMIT ?2))
             ORDER BY id DESC",
        )
        .bind(id)
        .bind(WAITING_LISTED as i64)
        .fetch_all(&self.db.read)
        .await?;
        Ok(rows.into_iter().map(DeliveryView::from).collect())
    }

    /// Sends a failed delivery again, as a new one with its `webhook-id`:
    /// one made for the webhook's format now.
    pub async fn redeliver(&self, id: i64, delivery: i64) -> Result<(), AppError> {
        let row = self.row(id).await?;
        if !row.enabled {
            return Err(AppError::conflict("turn the webhook on first"));
        }
        let made_for: Option<String> = sqlx::query_scalar(
            "SELECT format FROM webhook_deliveries WHERE id = ? AND webhook_id = ? AND state = 'failed'",
        )
        .bind(delivery)
        .bind(id)
        .fetch_optional(&self.db.read)
        .await?;
        match made_for {
            None => return Err(AppError::not_found("no such failed delivery")),
            Some(format) if format != row.format().as_str() => {
                return Err(AppError::conflict("it was made for the format the webhook had before"));
            }
            Some(_) => {}
        }
        let copied = sqlx::query(
            "INSERT INTO webhook_deliveries (webhook_id, message_id, event, format, user_id, library_id, summary, body,
                                             test, created_at, state, next_at)
             SELECT webhook_id, message_id, event, format, user_id, library_id, summary, body, test, ?1, 'pending', ?1
             FROM webhook_deliveries WHERE id = ?2 AND webhook_id = ?3 AND state = 'failed' AND format = ?4",
        )
        .bind(now())
        .bind(delivery)
        .bind(id)
        .bind(row.format().as_str())
        .execute(&self.db.write)
        .await?
        .rows_affected();
        if copied == 0 {
            return Err(AppError::not_found("no such failed delivery"));
        }
        self.cap_pending(id).await?;
        self.ready_again(id).await?;
        Ok(())
    }

    /// Sends a test to webhook `id` now (with the format and name the form
    /// has), and keeps it in its log.
    pub async fn test_saved(&self, id: i64, req: TestRequest) -> Result<TestResult, AppError> {
        let row = self.row(id).await?;
        let opened = self.open(&row).ok_or_else(unreadable)?;
        let format = match req.format.as_deref() {
            Some(name) => format_named(name)?,
            None => row.format(),
        };
        format.check(&opened.url).map_err(|why| AppError::bad_request(why.0))?;
        let name = match req.name.as_deref() {
            Some(name) => clean_name(name)?,
            None => row.name.clone(),
        };
        // The headers the form has: those it doesn't type keep their saved
        // values, which go to the saved address only, as this test does.
        let headers = match &req.headers {
            Some(inputs) => headers_of(inputs, Some(&opened.headers))?,
            None => opened.headers.clone(),
        };
        let secrets = if format.signed() { self.secrets(&row).ok_or_else(secret_unreadable)? } else { Vec::new() };
        let event = self.event(EventType::Test, test_data(Some(id), name));
        let rendered = formats::render(format, &event, self.language());
        let message_id = new_message_id();
        let target = target(format, &opened.url, &headers, secrets)
            .map_err(|failure| AppError::bad_request(failure.describe()))?;
        let attempt = deliver::send(
            &self.http,
            &target,
            &Message { id: &message_id, body: &formats::ready_to_send(format, &opened.url, &rendered.body) },
        )
        .await;
        let delivered = attempt.outcome == Outcome::Delivered;
        sqlx::query(
            "INSERT INTO webhook_deliveries (webhook_id, message_id, event, format, summary, body, test, created_at,
                                             state, attempts, status, error, duration_ms, done_at)
             VALUES (?, ?, ?, ?, ?, ?, 1, ?, ?, 1, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(&message_id)
        .bind(EventType::Test.as_str())
        .bind(format.as_str())
        .bind(&rendered.summary)
        .bind(&rendered.body)
        .bind(event.at)
        .bind(if delivered { "delivered" } else { "failed" })
        .bind(attempt.status)
        .bind(attempt.failure().map(|f| serde_json::to_string(f).unwrap_or_default()))
        .bind(attempt.ms as i64)
        .bind(now())
        .execute(&self.db.write)
        .await?;
        self.prune(id).await?;
        // The receiver takes deliveries again: what waits needn't wait on.
        if delivered && row.enabled && format == row.format() {
            self.ready_again(id).await?;
        }
        Ok(result_of(&attempt))
    }

    /// Sends a test to an address not saved yet, with the headers typed.
    pub async fn test_draft(&self, req: TestRequest) -> Result<TestResult, AppError> {
        let format = format_named(req.format.as_deref().unwrap_or("pley"))?;
        let url = url_for(req.url.as_deref().unwrap_or_default(), format)?;
        let headers = headers_of(req.headers.as_deref().unwrap_or_default(), None)?;
        let name = clean_name(req.name.as_deref().unwrap_or("Pley"))?;
        // Unsigned: the webhook's secret is made as it is saved, and one made
        // for this test alone would check nothing.
        let event = self.event(EventType::Test, test_data(None, name));
        let rendered = formats::render(format, &event, self.language());
        let target =
            target(format, &url, &headers, Vec::new()).map_err(|failure| AppError::bad_request(failure.describe()))?;
        let attempt = deliver::send(
            &self.http,
            &target,
            &Message { id: &new_message_id(), body: &formats::ready_to_send(format, &url, &rendered.body) },
        )
        .await;
        Ok(result_of(&attempt))
    }

    /// The body a webhook would send about something made up ([`example`]),
    /// worded as a real one.
    pub fn example(&self, req: &ExampleRequest) -> Result<Example, AppError> {
        let format = format_named(&req.format)?;
        let kind = events_named(std::slice::from_ref(&req.event))?[0];
        let language = self.language();
        let rendered = formats::render(format, &self.event(kind, example::data(kind, language)), language);
        let address = Url::parse(example::ADDRESS).map_err(anyhow::Error::from)?;
        let body = formats::ready_to_send(format, &address, &rendered.body);
        Ok(Example { body: String::from_utf8_lossy(&body).into_owned() })
    }

    /// Queues `event` for every enabled webhook it is for.
    pub async fn emit(&self, event: Event) {
        let hooks = self.hooks.read().clone();
        let language = self.language();
        let mut queued = Vec::new();
        for hook in hooks.iter().filter(|h| h.wants(&event)) {
            let rendered = formats::render(hook.format, &event, language);
            let inserted = sqlx::query(
                "INSERT INTO webhook_deliveries (webhook_id, message_id, event, format, user_id, library_id, summary,
                                                 body, created_at, state, next_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 'pending', ?)",
            )
            .bind(hook.id)
            .bind(new_message_id())
            .bind(event.kind.as_str())
            .bind(hook.format.as_str())
            .bind(event.user_id)
            .bind(event.library_id)
            .bind(&rendered.summary)
            .bind(&rendered.body)
            .bind(event.at)
            .bind(now())
            .execute(&self.db.write)
            .await;
            match inserted {
                Ok(_) => queued.push(hook.id),
                Err(err) => tracing::warn!("queueing {} for webhook {} failed: {err}", event.kind.as_str(), hook.id),
            }
        }
        for id in queued {
            if let Err(err) = self.cap_pending(id).await {
                tracing::warn!("webhook {id}: dropping what waits too long failed: {err}");
            }
        }
        self.wake.notify_one();
    }

    /// Drops what waits for webhook `id` past [`MAX_PENDING`]: playback
    /// events first, which go stale in minutes anyway, then those of the
    /// account with the most, the oldest first. So no one can push out what
    /// others did, or the titles added, by starting and stopping a film or
    /// asking for titles over and over.
    async fn cap_pending(&self, id: i64) -> sqlx::Result<()> {
        let dropped = sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE webhook_deliveries SET state = 'failed', next_at = NULL, error = ?1, done_at = ?2
             WHERE id IN (
                 SELECT id FROM (
                     SELECT id, event,
                            CASE WHEN user_id IS NULL THEN 0 ELSE COUNT(*) OVER (PARTITION BY user_id) END AS theirs
                     FROM webhook_deliveries WHERE webhook_id = ?3 AND state = 'pending')
                 ORDER BY event IN {SHORT_LIVED} DESC, theirs DESC, id
                 LIMIT MAX(0, (SELECT COUNT(*) FROM webhook_deliveries WHERE webhook_id = ?3 AND state = 'pending') - ?4))"
        )))
        .bind(serde_json::to_string(&Failure::Dropped).unwrap_or_default())
        .bind(now())
        .bind(id)
        .bind(MAX_PENDING as i64)
        .execute(&self.db.write)
        .await?
        .rows_affected();
        if dropped > 0 {
            tracing::warn!("webhook {id}: {dropped} deliveries waited too long behind others and were dropped");
            self.prune(id).await?;
        }
        Ok(())
    }

    /// Forgets webhook `id`'s deliveries done past the last [`KEPT_DELIVERIES`].
    async fn prune(&self, id: i64) -> sqlx::Result<()> {
        sqlx::query(
            "DELETE FROM webhook_deliveries WHERE webhook_id = ?1 AND state != 'pending' AND id < (
                 SELECT id FROM webhook_deliveries WHERE webhook_id = ?1 AND state != 'pending'
                 ORDER BY id DESC LIMIT 1 OFFSET ?2)",
        )
        .bind(id)
        .bind(KEPT_DELIVERIES as i64 - 1)
        .execute(&self.db.write)
        .await?;
        Ok(())
    }

    /// Sends what is due until the server stops, and follows what happens
    /// on it for the webhooks ([`watch`]), from before this returns.
    pub async fn start(self: &Arc<Self>, state: &crate::state::AppState, stopping: CancellationToken) {
        let watching = watch::start(state).await;
        *self.watching.lock() = Some(watching);
        let this = self.clone();
        tokio::spawn(async move {
            loop {
                let next = match this.dispatch().await {
                    Ok(next) => next,
                    Err(err) => {
                        tracing::warn!("sending webhooks failed: {err}");
                        Some(now() + 60)
                    }
                };
                let wait = next.map_or(60, |at| (at - now()).clamp(1, 60)) as u64;
                tokio::select! {
                    () = this.wake.notified() => {}
                    () = tokio::time::sleep(Duration::from_secs(wait)) => {}
                    () = stopping.cancelled() => break,
                }
            }
        });
    }

    /// Waits, as the server stops, until what stopped with it was told of.
    pub async fn stopped(&self) {
        let watching = self.watching.lock().take();
        if let Some(watching) = watching {
            let _ = watching.await;
        }
    }

    /// Sends what is due, for `within` at most.
    async fn send_now(self: &Arc<Self>, within: Duration) {
        let sending = async {
            // Again while something is on its way: what a webhook was sent
            // meanwhile may have come just after its worker looked.
            while self.dispatch().await.is_ok() && !self.working.lock().is_empty() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        let _ = tokio::time::timeout(within, sending).await;
    }

    /// Starts a worker for each webhook whose oldest waiting delivery is due,
    /// that isn't resting or being sent to already; when the next one is due.
    pub async fn dispatch(self: &Arc<Self>) -> sqlx::Result<Option<i64>> {
        if self.stale.swap(false, Ordering::SeqCst) {
            self.reload_after_change().await;
        }
        let waiting: Vec<(i64, i64)> = sqlx::query_as(
            "SELECT webhook_id, next_at FROM webhook_deliveries
             WHERE id IN (SELECT MIN(id) FROM webhook_deliveries WHERE state = 'pending' GROUP BY webhook_id)",
        )
        .fetch_all(&self.db.read)
        .await?;
        let at = now();
        let mut next: Option<i64> = None;
        for (webhook, due) in waiting {
            let due = due.max(self.resting.lock().get(&webhook).map_or(0, |rest| rest.until));
            if due > at {
                next = Some(next.map_or(due, |n| n.min(due)));
                continue;
            }
            if self.working.lock().insert(webhook) {
                let this = self.clone();
                tokio::spawn(async move { this.work(webhook).await });
            }
        }
        Ok(next)
    }

    /// Sends webhook `webhook_id`'s deliveries in the order they came, one at
    /// a time, while the oldest is due and the webhook doesn't rest. One to
    /// be tried again later holds back those after it: they arrive in order,
    /// and its wait, kept in the database, outlasts a restart. A slot is
    /// taken for each, so slow receivers take turns with the others.
    async fn work(self: Arc<Self>, webhook_id: i64) {
        loop {
            if self.resting.lock().get(&webhook_id).is_some_and(|rest| rest.until > now()) {
                break;
            }
            let oldest: Option<(i64, i64)> = sqlx::query_as(
                "SELECT id, next_at FROM webhook_deliveries WHERE webhook_id = ? AND state = 'pending'
                 ORDER BY id LIMIT 1",
            )
            .bind(webhook_id)
            .fetch_optional(&self.db.read)
            .await
            .unwrap_or_default();
            let Some(delivery) = oldest.filter(|(_, next_at)| *next_at <= now()).map(|(id, _)| id) else { break };
            let _slot = self.slots.acquire().await;
            if let Err(err) = self.attempt(delivery).await {
                tracing::warn!("webhook {webhook_id}: sending delivery {delivery} failed: {err}");
                self.resting.lock().entry(webhook_id).or_default().until = now() + REST_AFTER_ERROR;
                break;
            }
        }
        self.working.lock().remove(&webhook_id);
        // What came while it was being sent to.
        self.wake.notify_one();
    }

    /// One attempt at delivery `id`.
    async fn attempt(&self, id: i64) -> Result<(), AppError> {
        let Some(Pending {
            webhook_id,
            message_id,
            event,
            format: made_for,
            user_id,
            library_id,
            body,
            created_at,
            attempts,
        }) = sqlx::query_as(
            "SELECT webhook_id, message_id, event, format, user_id, library_id, body, created_at, attempts
                 FROM webhook_deliveries WHERE id = ? AND state = 'pending'",
        )
        .bind(id)
        .fetch_optional(&self.db.read)
        .await?
        else {
            return Ok(());
        };
        let Ok(row) = self.row(webhook_id).await else { return Ok(()) };
        let kind = EventType::parse(&event).unwrap_or(EventType::Test);
        let at = now();
        if !row.enabled {
            return self.finish(id, attempts, None, &Failure::Disabled, 0).await;
        }
        if at - created_at > kind.max_age_secs() {
            return self.finish(id, attempts, None, &Failure::Expired, 0).await;
        }
        let format = row.format();
        // Made for the format before, or of events, a library or an account
        // the webhook was changed not to take since.
        let unwanted = kind != EventType::Test && !Hook::of(&row).takes(kind, library_id, user_id);
        if made_for != format.as_str() || unwanted {
            return self.finish(id, attempts, None, &Failure::Changed, 0).await;
        }
        let opened = self.open(&row);
        let secrets = if format.signed() { self.secrets(&row) } else { Some(Vec::new()) };
        let (Some(opened), Some(secrets)) = (opened, secrets) else {
            return self.finish(id, attempts, None, &Failure::Sealed, 0).await;
        };
        let target = match target(format, &opened.url, &opened.headers, secrets) {
            Ok(target) => target,
            Err(failure) => return self.finish(id, attempts, None, &failure, 0).await,
        };
        let host = address::host_for_log(&opened.url);
        let attempt = deliver::send(
            &self.http,
            &target,
            &Message { id: &message_id, body: &formats::ready_to_send(format, &opened.url, &body) },
        )
        .await;
        let tries = attempts + 1;
        let (status, ms) = (attempt.status, attempt.ms);
        // Where and how it was sent was changed meanwhile, to fix it, say:
        // what the old address answered doesn't count, and it goes again.
        if attempt.outcome != Outcome::Delivered {
            match self.row(webhook_id).await {
                Ok(now) if now.sent_as(&row) => {}
                Ok(_) | Err(AppError::NotFound(_)) => return Ok(()),
                Err(err) => return Err(err),
            }
        }
        match attempt.outcome {
            Outcome::Delivered => {
                self.resting.lock().remove(&webhook_id);
                if self.failing.lock().remove(&webhook_id) {
                    tracing::info!("webhook {webhook_id} ({}) delivers again", row.name);
                }
                // Also when the webhook was turned off or changed, or too many
                // waited, while it was on its way: it got there.
                sqlx::query(
                    "UPDATE webhook_deliveries SET state = 'delivered', attempts = ?, next_at = NULL, status = ?,
                                                   error = NULL, duration_ms = ?, done_at = ?
                     WHERE id = ? AND (state = 'pending'
                                       OR json_extract(error, '$.code') IN ('dropped', 'disabled', 'changed'))",
                )
                .bind(tries)
                .bind(status)
                .bind(ms as i64)
                .bind(now())
                .bind(id)
                .execute(&self.db.write)
                .await?;
                self.prune(webhook_id).await?;
            }
            Outcome::Retry { failure, after } => {
                self.say_failing(&row, &host, &failure);
                // The webhook rests, longer at each failure in a row,
                // whichever delivery failed: the receiver is what's down. A
                // restart forgets how many, but not this one's attempts. A
                // receiver may ask for a longer wait, never a shorter one,
                // which would use the attempts up before it is back.
                let next = {
                    let mut resting = self.resting.lock();
                    let rest = resting.entry(webhook_id).or_default();
                    rest.in_a_row += 1;
                    let failed = rest.in_a_row.max(tries as usize);
                    let step = RETRY_AFTER_SECS[(failed - 1).min(RETRY_AFTER_SECS.len() - 1)];
                    rest.until = now() + after.map_or(step, |a| step.max(a.as_secs() as i64));
                    rest.until
                };
                if tries >= MAX_ATTEMPTS || next - created_at > kind.max_age_secs() {
                    return self.finish(id, tries, status, &failure, ms).await;
                }
                sqlx::query(
                    "UPDATE webhook_deliveries SET attempts = ?, next_at = ?, status = ?, error = ?, duration_ms = ?
                     WHERE id = ? AND state = 'pending'",
                )
                .bind(tries)
                .bind(next)
                .bind(status)
                .bind(serde_json::to_string(&failure).unwrap_or_default())
                .bind(ms as i64)
                .bind(id)
                .execute(&self.db.write)
                .await?;
            }
            Outcome::Failed(failure) => {
                self.say_failing(&row, &host, &failure);
                return self.finish(id, tries, status, &failure, ms).await;
            }
        }
        Ok(())
    }

    /// Says in the log, once until it delivers again, that a webhook fails.
    fn say_failing(&self, row: &Row, host: &str, failure: &Failure) {
        if self.failing.lock().insert(row.id) {
            tracing::warn!(
                "webhook {} ({}, to {host}) couldn't deliver: {}. Settings → Webhooks lists each attempt",
                row.id,
                row.name,
                failure.describe()
            );
        }
    }

    /// Delivery `id` failed for good, after `attempts`.
    async fn finish(
        &self,
        id: i64,
        attempts: i64,
        status: Option<u16>,
        failure: &Failure,
        ms: u64,
    ) -> Result<(), AppError> {
        let webhook: Option<i64> = sqlx::query_scalar(
            "UPDATE webhook_deliveries SET state = 'failed', attempts = ?, next_at = NULL, status = ?, error = ?,
                                           duration_ms = ?, done_at = ?
             WHERE id = ? AND state = 'pending' RETURNING webhook_id",
        )
        .bind(attempts)
        .bind(status)
        .bind(serde_json::to_string(failure).unwrap_or_default())
        .bind((ms > 0).then_some(ms as i64))
        .bind(now())
        .bind(id)
        .fetch_optional(&self.db.write)
        .await?;
        if let Some(webhook) = webhook {
            self.prune(webhook).await?;
        }
        Ok(())
    }

    /// Sends what is due now, as the background task would (a webhook at a
    /// time, minding its rest), and returns once nothing more is due: for
    /// tests, which don't start the background tasks.
    pub async fn deliver_due(self: &Arc<Self>) {
        let due: Vec<i64> = sqlx::query_scalar(
            "SELECT DISTINCT webhook_id FROM webhook_deliveries WHERE state = 'pending' AND next_at <= ?",
        )
        .bind(now())
        .fetch_all(&self.db.read)
        .await
        .unwrap_or_default();
        for webhook in due {
            if self.working.lock().insert(webhook) {
                self.clone().work(webhook).await;
            }
        }
    }
}

/// Marks what waits for webhook `id` as not sent, for `why`.
async fn drop_pending(conn: &mut sqlx::SqliteConnection, id: i64, why: &Failure) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE webhook_deliveries SET state = 'failed', next_at = NULL, error = ?, done_at = ?
         WHERE webhook_id = ? AND state = 'pending'",
    )
    .bind(serde_json::to_string(why).unwrap_or_default())
    .bind(now())
    .bind(id)
    .execute(conn)
    .await?;
    Ok(())
}

fn test_data(id: Option<i64>, name: String) -> event::Data {
    event::Data::Test(event::Test { webhook: event::TestWebhook { id, name } })
}

/// Where a delivery of `format` goes, with its headers and secrets.
fn target(format: Format, url: &Url, headers: &[(String, String)], secrets: Vec<String>) -> Result<Target, Failure> {
    // Checked again before each delivery: an address saved under other rules
    // goes nowhere it may not.
    let url = address::check(url.as_str()).map_err(|_| Failure::Forbidden)?;
    let headers = headers
        .iter()
        .map(|(name, value)| {
            let name = HeaderName::from_bytes(name.as_bytes()).map_err(|_| Failure::Sealed)?;
            let mut value = HeaderValue::from_str(value).map_err(|_| Failure::Sealed)?;
            value.set_sensitive(true);
            Ok((name, value))
        })
        .collect::<Result<Vec<_>, Failure>>()?;
    Ok(Target { url: format.endpoint(&url), address: url, headers, secrets })
}

fn result_of(attempt: &deliver::Attempt) -> TestResult {
    TestResult {
        ok: attempt.outcome == Outcome::Delivered,
        status: attempt.status,
        ms: attempt.ms,
        error: attempt.failure().cloned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_values_open_only_where_they_were_sealed() {
        let dir = crate::testing::tempdir();
        let sealer = Sealer::load(dir.path()).unwrap();
        let sealed = sealer.seal(4, Field::Url, b"https://discord.com/api/webhooks/1/secret");
        assert!(!sealed.contains("discord"), "{sealed}");
        assert_eq!(
            sealer.open_text(4, Field::Url, &sealed).as_deref(),
            Some("https://discord.com/api/webhooks/1/secret")
        );
        assert_eq!(sealer.open(5, Field::Url, &sealed), None, "another webhook's");
        assert_eq!(sealer.open(4, Field::Secret, &sealed), None, "another field's");
        assert_eq!(sealer.open(4, Field::Url, "bm90IHNlYWxlZA=="), None);
        // Another server's key opens nothing.
        let other = Sealer::load(crate::testing::tempdir().path()).unwrap();
        assert_eq!(other.open(4, Field::Url, &sealed), None);
    }

    #[test]
    fn secrets_are_standard_webhooks_ones() {
        let secret = new_secret();
        let key =
            base64::engine::general_purpose::STANDARD.decode(secret.strip_prefix(SECRET_PREFIX).unwrap()).unwrap();
        assert_eq!(key.len(), SECRET_BYTES);
        assert_ne!(new_secret(), secret);
        assert!(new_message_id().starts_with("msg_") && new_message_id().len() == 26);
    }

    #[test]
    fn headers_are_checked_and_saved_values_stay_with_their_address() {
        let input = |name: &str, value: Option<&str>| HeaderInput { name: name.into(), value: value.map(Into::into) };
        let typed = headers_of(&[input("Authorization", Some(" Bearer tk_1 "))], None).unwrap();
        assert_eq!(typed, vec![("Authorization".to_owned(), "Bearer tk_1".to_owned())]);
        let saved = vec![("Authorization".to_owned(), "Bearer tk_1".to_owned())];
        let kept = headers_of(&[input("authorization", None)], Some(&saved)).unwrap();
        assert_eq!(kept[0].1, "Bearer tk_1", "kept with the same address");
        let moved = headers_of(&[input("Authorization", None)], None).unwrap_err().to_string();
        assert!(moved.contains("saved address only"), "{moved}");
        for (name, value) in [
            ("Host", "x"),
            ("Content-Type", "text/plain"),
            ("Webhook-Signature", "v1,x"),
            ("Proxy-Authorization", "x"),
            ("Bad Name", "x"),
            ("X-A", "line\r\nInjected: yes"),
            ("X-A", "caf\u{e9}"),
            ("X-A", ""),
        ] {
            assert!(headers_of(&[input(name, Some(value))], None).is_err(), "{name}: {value:?}");
        }
        assert!(headers_of(&[input("X-A", Some("1")), input("x-a", Some("2"))], None).is_err(), "twice");
        let many: Vec<HeaderInput> = (0..=MAX_HEADERS).map(|n| input(&format!("X-{n}"), Some("v"))).collect();
        assert!(headers_of(&many, None).is_err());
    }

    #[test]
    fn names_and_events_are_checked() {
        assert_eq!(clean_name("  Family chat ").unwrap(), "Family chat");
        assert!(
            clean_name(" ").is_err() && clean_name("a\nb").is_err() && clean_name(&"x".repeat(MAX_NAME + 1)).is_err()
        );
        let events =
            events_named(&["request.created".into(), "playback.started".into(), "playback.started".into()]).unwrap();
        assert_eq!(events, vec![EventType::PlaybackStarted, EventType::RequestCreated], "once each, in order");
        assert!(events_named(&[]).is_err());
        assert!(events_named(&["webhook.test".into()]).is_err(), "never sent by what happens");
        assert!(events_named(&["playback.exploded".into()]).is_err());
    }

    #[test]
    fn a_webhook_hears_what_it_is_limited_to() {
        let hook = Hook {
            id: 1,
            format: Format::Pley,
            events: vec![EventType::PlaybackStarted, EventType::LibraryAdded],
            libraries: Some(vec![3]),
            users: Some(vec![7]),
        };
        let event = |kind, library_id, user_id| Event {
            kind,
            timestamp: String::new(),
            server: event::Server { id: String::new(), name: String::new() },
            data: test_data(None, String::new()),
            at: 0,
            library_id,
            user_id,
        };
        assert!(hook.wants(&event(EventType::PlaybackStarted, Some(3), Some(7))));
        assert!(!hook.wants(&event(EventType::PlaybackStarted, Some(4), Some(7))), "another library");
        assert!(!hook.wants(&event(EventType::PlaybackStarted, Some(3), Some(8))), "someone else");
        assert!(hook.wants(&event(EventType::PlaybackStarted, None, Some(7))), "Live TV is in no library");
        assert!(hook.wants(&event(EventType::LibraryAdded, Some(3), None)), "titles added are nobody's");
        assert!(!hook.wants(&event(EventType::PlaybackPaused, Some(3), Some(7))), "not one of its events");
    }
}
