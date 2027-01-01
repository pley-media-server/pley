//! What happens on the server, as webhook events: playback from the
//! sessions' changes (Pley's apps', the compatibility APIs' and Live TV's
//! alike), titles added from the scans, and requests and titles played to
//! their end from the notices (`crate::events::Notice`). An event no
//! webhook is sent isn't looked up.
//!
//! A playback is named by a hash of its first session's id
//! ([`event::playback_id`]) and goes on through a quality or audio switch,
//! which ends a session and starts another: one that ends is told of as
//! stopped only once [`GRACE`] has passed without a session like it (the
//! same account, title or channel, and device) taking it up. And each
//! account's playbacks send so many events a minute ([`BURST`]), so that
//! starting and stopping titles over and over can't flood a chat.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::broadcast::{self, error::RecvError};
use tokio::time::Instant;

use super::event::{self, Data, Device, EventType, Ids, Newest, Playback, RequestInfo};
use crate::discover::pictures::{self, Picture};
use crate::events::{Notice, RequestChange, RequestNotice, ServerEvent};
use crate::playback::Session;
use crate::state::AppState;

/// How long the sessions' changes settle before they are compared: a play
/// request's several changes count once.
const SETTLE: Duration = Duration::from_millis(300);
/// How long an ended playback waits for a session like it to take it up
/// before it is told of as stopped.
const GRACE: Duration = Duration::from_secs(5);
/// The playback events an account may send at once, and how many come back
/// each second (30 a minute). A playback takes one as it starts, and each
/// pause and resume one more; one that started without (the account was
/// past it) is never told of, its stop included.
const BURST: f64 = 30.0;
const REFILL_PER_SEC: f64 = 0.5;
const PLAYBACK: [EventType; 5] = [
    EventType::PlaybackStarted,
    EventType::PlaybackPaused,
    EventType::PlaybackResumed,
    EventType::PlaybackStopped,
    EventType::PlaybackWatched,
];

/// What a session that takes up an ended playback has the same.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Like {
    user_id: i64,
    item_id: Option<i64>,
    channel_id: Option<i64>,
    /// Which device it plays on, as far as can be told.
    device: String,
}

/// A session or a Live TV viewer, as it plays now.
#[derive(Clone)]
struct Playing {
    like: Like,
    /// `None` while it can't be told: buffering, or not reported yet (a
    /// session starts as playing, whatever its player does).
    paused: Option<bool>,
    position_ms: i64,
    duration_ms: i64,
    device: Device,
    /// The session, which says where its player stopped once it is gone
    /// from the sessions (a player ends with its stop report and the
    /// session's end at once).
    session: Option<Arc<Session>>,
}

/// A playback, as it was last seen.
#[derive(Clone)]
struct Seen {
    /// As webhooks name it.
    id: String,
    /// Its start was told of: the account's allowance let it through.
    told: bool,
    /// Paused, as last told.
    paused: bool,
    now: Playing,
}

/// The playback events each account has left ([`BURST`]).
#[derive(Default)]
struct Allowances(HashMap<i64, Allowance>);

/// The playback events an account has left, as of `at`.
struct Allowance {
    left: f64,
    at: Instant,
    /// Said in the log that it ran out, until one is taken again.
    said: bool,
}

impl Allowances {
    /// Takes one of `user_id`'s playback events at `at`, while it has one
    /// left.
    fn take(&mut self, user_id: i64, at: Instant) -> bool {
        let allowance = self.0.entry(user_id).or_insert(Allowance { left: BURST, at, said: false });
        allowance.left = (allowance.left + at.duration_since(allowance.at).as_secs_f64() * REFILL_PER_SEC).min(BURST);
        allowance.at = at;
        if allowance.left >= 1.0 {
            allowance.left -= 1.0;
            allowance.said = false;
            return true;
        }
        if !allowance.said {
            allowance.said = true;
            tracing::warn!(
                "webhooks: account {user_id}'s playback changes come too fast, and some aren't sent for a while"
            );
        }
        false
    }
}

/// Follows the server for the webhooks until it stops: listening from
/// before this returns.
pub(super) async fn start(state: &AppState) {
    let events = state.events.subscribe();
    let notices = state.events.notices();
    // Titles added from here on are told of: what scans added before is the
    // libraries' already. Not known, each library's first scan is where its
    // titles start being told of.
    let newest = "SELECT (SELECT last FROM item_ids) AS item, (SELECT last FROM file_ids) AS file";
    let start = match sqlx::query_as(newest).fetch_one(&state.db.read).await {
        Ok(last) => Some(last),
        Err(err) => {
            tracing::warn!(
                "webhooks: the newest title couldn't be read, so each library's next scan tells none: {err}"
            );
            None
        }
    };
    // What plays already is followed, not told of as started.
    let seen = playing(state)
        .into_iter()
        .map(|(id, now)| {
            let seen = Seen { id: event::playback_id(&id), told: true, paused: now.paused.unwrap_or(false), now };
            (id, seen)
        })
        .collect();
    let watcher = Watcher {
        state: state.clone(),
        seen,
        ended: HashMap::new(),
        allowances: Allowances::default(),
        marks: HashMap::new(),
        start,
    };
    tokio::spawn(watcher.run(events, notices));
}

/// The device a session plays on, as webhooks name it.
fn device_of(session: &Session) -> Device {
    Device { name: session.device.clone(), kind: session.device_kind, player: crate::api::activity::player_of(session) }
}

/// Which device something plays on, as far as can be told: the player's id
/// (Pley's apps give one), the device's once known, else its name.
fn device_key(client_id: Option<&str>, device_id: &str, device: &Device) -> String {
    match client_id {
        Some(client) => format!("client {client}"),
        None if !device_id.starts_with("session-") => format!("device {device_id}"),
        None => format!("named {:?} {:?} {}", device.name, device.kind, device.player),
    }
}

/// What plays now, by session id: the sessions "Now playing" lists, and
/// Live TV's viewers.
fn playing(state: &AppState) -> HashMap<String, Playing> {
    let now_ms = crate::util::now_ms();
    let mut out = HashMap::new();
    for session in state.sessions.listed() {
        let play = session.play.lock().clone();
        let device = device_of(&session);
        let like = Like {
            user_id: session.user_id,
            item_id: Some(session.item_id),
            channel_id: None,
            device: device_key(session.client_id.as_deref(), &session.device_id, &device),
        };
        let paused = match play.state.as_str() {
            _ if play.reported_at_ms.is_none() => None,
            "buffering" | "loading" => None,
            state => Some(state == "paused"),
        };
        out.insert(
            session.id.clone(),
            Playing {
                like,
                paused,
                position_ms: play.position_now(now_ms),
                duration_ms: session.duration_ms,
                device,
                session: Some(session.clone()),
            },
        );
    }
    for viewer in state.live.tuners.playing_all() {
        // A channel cast to a device plays on Google Cast's or AirPlay's.
        let player = crate::nearby::Protocol::of(&viewer.device_id).map_or("pley", |p| p.word());
        let device = Device { name: viewer.device.clone(), kind: viewer.device_kind, player };
        let like = Like {
            user_id: viewer.user_id,
            item_id: None,
            channel_id: Some(viewer.channel_id),
            device: device_key(None, &viewer.device_id, &device),
        };
        let live = Playing { like, paused: Some(false), position_ms: 0, duration_ms: 0, device, session: None };
        out.insert(viewer.session_id.clone(), live);
    }
    out
}

struct Watcher {
    state: AppState,
    /// What plays, by session id.
    seen: HashMap<String, Seen>,
    /// Playbacks whose session ended, by its id, with when: told of as
    /// stopped after [`GRACE`], unless a session like it takes them up.
    ended: HashMap<String, (Instant, Seen)>,
    allowances: Allowances,
    /// What each library had when its titles were last told of.
    marks: HashMap<i64, Newest>,
    /// What the server had as it started, when it could be read.
    start: Option<Newest>,
}

impl Watcher {
    async fn run(mut self, mut events: broadcast::Receiver<ServerEvent>, mut notices: broadcast::Receiver<Notice>) {
        let stopping = self.state.stopping.clone();
        let mut changed: Option<Instant> = None;
        loop {
            let wake = [changed.map(|at| at + SETTLE), self.next_over()].into_iter().flatten().min();
            let woken = async move {
                match wake {
                    Some(at) => tokio::time::sleep_until(at).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                event = events.recv() => match event {
                    Ok(ServerEvent::SessionsChanged { .. } | ServerEvent::LiveTunersChanged) | Err(RecvError::Lagged(_)) => {
                        changed.get_or_insert_with(Instant::now);
                    }
                    Ok(ServerEvent::ScanFinished { library_id, .. }) => {
                        if let Err(err) = self.added(library_id).await {
                            tracing::warn!("webhooks: what library {library_id}'s scan added: {err}");
                        }
                    }
                    Ok(_) => {}
                    Err(RecvError::Closed) => break,
                },
                notice = notices.recv() => match notice {
                    Ok(notice) => {
                        if let Err(err) = self.noticed(notice).await {
                            tracing::warn!("webhooks: telling of a notice failed: {err}");
                        }
                    }
                    Err(RecvError::Lagged(missed)) => tracing::warn!("webhooks missed {missed} requests' and plays' changes"),
                    Err(RecvError::Closed) => break,
                },
                () = woken => {
                    changed = None;
                    self.compare().await;
                }
                () = stopping.cancelled() => break,
            }
        }
    }

    /// When the next ended playback's grace runs out.
    fn next_over(&self) -> Option<Instant> {
        self.ended.values().map(|(when, _)| *when + GRACE).min()
    }

    /// Takes one of `user_id`'s playback events, while it has one left.
    fn allow(&mut self, user_id: i64) -> bool {
        // Nothing is sent: nothing to count.
        if !PLAYBACK.iter().any(|kind| self.state.webhooks.wants(*kind)) {
            return true;
        }
        self.allowances.take(user_id, Instant::now())
    }

    /// What started, paused, resumed and stopped since the last look.
    async fn compare(&mut self) {
        let now = playing(&self.state);
        let at = Instant::now();
        let gone: Vec<String> = self.seen.keys().filter(|id| !now.contains_key(*id)).cloned().collect();
        for id in gone {
            let Some(mut last) = self.seen.remove(&id) else { continue };
            // Where it stopped: its player's last report.
            if let Some(session) = &last.now.session {
                last.now.position_ms = session.position_ms();
            }
            self.ended.insert(id, (at, last));
        }
        for (id, playing) in now {
            if let Some(seen) = self.seen.get_mut(&id) {
                seen.now = playing;
                // Buffering, it is as it was.
                if let Some(paused) = seen.now.paused
                    && paused != seen.paused
                {
                    seen.paused = paused;
                    let seen = seen.clone();
                    self.paused_or_resumed(&seen).await;
                }
                continue;
            }
            // A session like one that ended takes its playback up: the
            // latest to end, should there be several.
            let taken = self
                .ended
                .iter()
                .filter(|(_, (_, ended))| ended.now.like == playing.like)
                .max_by_key(|(_, (when, _))| *when)
                .map(|(id, _)| id.clone());
            let seen = match taken.and_then(|taken| self.ended.remove(&taken)) {
                Some((_, ended)) => {
                    // Before its player reports, as it was.
                    let paused = playing.paused.unwrap_or(ended.paused);
                    let seen = Seen { id: ended.id, told: ended.told, paused, now: playing };
                    if paused != ended.paused {
                        self.paused_or_resumed(&seen).await;
                    }
                    seen
                }
                None => {
                    // What the device played before stopped before this
                    // started (the next episode, another channel).
                    self.stop_before(&playing.like).await;
                    let told = self.allow(playing.like.user_id);
                    let paused = playing.paused.unwrap_or(false);
                    let seen = Seen { id: event::playback_id(&id), told, paused, now: playing };
                    if told {
                        self.playback(EventType::PlaybackStarted, &seen).await;
                    }
                    seen
                }
            };
            self.seen.insert(id, seen);
        }
        let over: Vec<String> = self
            .ended
            .iter()
            .filter(|(_, (when, _))| at.duration_since(*when) >= GRACE)
            .map(|(id, _)| id.clone())
            .collect();
        for id in over {
            if let Some((_, last)) = self.ended.remove(&id)
                && last.told
            {
                self.playback(EventType::PlaybackStopped, &last).await;
            }
        }
    }

    /// Tells now that what ended on `like`'s account and device stopped,
    /// rather than once its grace is over: something else plays there.
    async fn stop_before(&mut self, like: &Like) {
        let there: Vec<String> = self
            .ended
            .iter()
            .filter(|(_, (_, ended))| ended.now.like.user_id == like.user_id && ended.now.like.device == like.device)
            .map(|(id, _)| id.clone())
            .collect();
        for id in there {
            if let Some((_, last)) = self.ended.remove(&id)
                && last.told
            {
                self.playback(EventType::PlaybackStopped, &last).await;
            }
        }
    }

    async fn paused_or_resumed(&mut self, seen: &Seen) {
        let kind = if seen.paused { EventType::PlaybackPaused } else { EventType::PlaybackResumed };
        if seen.told && self.state.webhooks.wants(kind) && self.allow(seen.now.like.user_id) {
            self.playback(kind, seen).await;
        }
    }

    async fn playback(&self, kind: EventType, seen: &Seen) {
        let state = &self.state;
        if !state.webhooks.wants(kind) {
            return;
        }
        let now = &seen.now;
        let looked_up = async {
            let user = event::person(&state.db, now.like.user_id).await?;
            let item = match now.like.item_id {
                Some(id) => event::item(&state.db, id).await?,
                None => None,
            };
            let channel = match now.like.channel_id {
                Some(id) => event::channel(&state.db, id).await?,
                None => None,
            };
            Ok::<_, sqlx::Error>((user, item, channel))
        };
        let (user, item, channel) = match looked_up.await {
            Ok((user, item, channel)) if item.is_some() || channel.is_some() => (user, item, channel),
            // Gone since.
            Ok(_) => return,
            Err(err) => {
                tracing::warn!("webhooks: looking up a playback failed: {err}");
                return;
            }
        };
        // The file's length, else the title's (a file not read yet has none).
        let duration = match item.as_ref() {
            Some(_) if now.duration_ms > 0 => now.duration_ms,
            Some(item) => item.duration_ms.unwrap_or(0),
            None => 0,
        };
        let progress = (duration > 0)
            .then(|| ((now.position_ms as f64 / duration as f64).clamp(0.0, 1.0) * 1000.0).round() / 1000.0);
        let library_id = item.as_ref().map(|i| i.library.id);
        let mut event = state.webhooks.event(
            kind,
            Data::Playback(Box::new(Playback {
                playback_id: Some(seen.id.clone()),
                user,
                device: Some(now.device.clone()),
                position_ms: item.as_ref().map(|_| now.position_ms.max(0)),
                item,
                channel,
                progress,
            })),
        );
        (event.library_id, event.user_id) = (library_id, Some(now.like.user_id));
        state.webhooks.emit(event).await;
    }

    /// The titles library `library_id`'s scan added since the last ones told of.
    async fn added(&mut self, library_id: i64) -> sqlx::Result<()> {
        let state = &self.state;
        let newest: Newest = sqlx::query_as(
            "SELECT (SELECT COALESCE(MAX(id), 0) FROM items WHERE library_id = ?1) AS item,
                    (SELECT COALESCE(MAX(id), 0) FROM media_files WHERE library_id = ?1) AS file",
        )
        .bind(library_id)
        .fetch_one(&state.db.read)
        .await?;
        // Where what the server had as it started couldn't be read, a
        // library's first scan only marks where to tell from.
        let Some(after) = self.marks.get(&library_id).copied().or(self.start) else {
            self.marks.insert(library_id, newest);
            return Ok(());
        };
        let mark = Newest { item: newest.item.max(after.item), file: newest.file.max(after.file) };
        self.marks.insert(library_id, mark);
        if newest.item <= after.item || newest.file <= after.file || !state.webhooks.wants(EventType::LibraryAdded) {
            return Ok(());
        }
        let (count, items) = event::added_since(&state.db, library_id, after, newest).await?;
        let Some(library) = event::library(&state.db, library_id).await?.filter(|_| count > 0) else { return Ok(()) };
        let mut event =
            state.webhooks.event(EventType::LibraryAdded, Data::Added(event::Added { library, count, items }));
        event.library_id = Some(library_id);
        state.webhooks.emit(event).await;
        Ok(())
    }

    /// Session `id`'s playback, as webhooks name it.
    fn named(&self, id: &str) -> String {
        match self.seen.get(id).or_else(|| self.ended.get(id).map(|(_, seen)| seen)) {
            Some(seen) => seen.id.clone(),
            None => event::playback_id(id),
        }
    }

    async fn noticed(&mut self, notice: Notice) -> sqlx::Result<()> {
        let state = self.state.clone();
        match notice {
            Notice::Watched { user_id, item_id } => {
                if !state.webhooks.wants(EventType::PlaybackWatched) {
                    return Ok(());
                }
                let Some(item) = event::item(&state.db, item_id).await? else { return Ok(()) };
                // A book in parts is finished once every part is.
                if let Some(book) = item.book.as_ref().filter(|_| item.kind == "part") {
                    let finished: bool = sqlx::query_scalar(
                        "SELECT NOT EXISTS (
                             SELECT 1 FROM items p
                             LEFT JOIN user_item_state s ON s.item_id = p.id AND s.user_id = ?1
                             WHERE p.parent_id = ?2 AND p.kind = 'part' AND COALESCE(s.watched, 0) = 0)",
                    )
                    .bind(user_id)
                    .bind(book.id)
                    .fetch_one(&state.db.read)
                    .await?;
                    if !finished {
                        return Ok(());
                    }
                }
                if !self.allow(user_id) {
                    return Ok(());
                }
                // The device is the session's that played it, while it is
                // kept: the one last heard from, should there be several.
                let session = state
                    .sessions
                    .list()
                    .into_iter()
                    .filter(|s| s.user_id == user_id && s.item_id == item_id)
                    .max_by_key(|s| s.play.lock().updated_at);
                let library_id = item.library.id;
                let mut event = state.webhooks.event(
                    EventType::PlaybackWatched,
                    Data::Playback(Box::new(Playback {
                        playback_id: session.as_ref().map(|s| self.named(&s.id)),
                        user: event::person(&state.db, user_id).await?,
                        device: session.as_deref().map(device_of),
                        position_ms: None,
                        item: Some(item),
                        channel: None,
                        progress: Some(1.0),
                    })),
                );
                (event.library_id, event.user_id) = (Some(library_id), Some(user_id));
                state.webhooks.emit(event).await;
            }
            Notice::Request(request) => {
                let kind = match request.change {
                    RequestChange::Created => EventType::RequestCreated,
                    RequestChange::Approved => EventType::RequestApproved,
                    RequestChange::Declined => EventType::RequestDeclined,
                    RequestChange::Available => EventType::RequestAvailable,
                    RequestChange::Failed => EventType::RequestFailed,
                };
                if !state.webhooks.wants(kind) {
                    return Ok(());
                }
                let user_id = request.user_id;
                let data = request_data(&state, *request).await?;
                let mut event = state.webhooks.event(kind, data);
                event.user_id = Some(user_id);
                state.webhooks.emit(event).await;
            }
        }
        Ok(())
    }
}

async fn request_data(state: &AppState, n: RequestNotice) -> sqlx::Result<Data> {
    // TMDB's own address for its poster, which anyone may fetch (Pley's
    // copy takes a sign-in): only a file name TMDB gives.
    let poster_url = n
        .poster_path
        .as_deref()
        .filter(|path| pictures::url(Picture::Poster, Some(path)).is_some())
        .map(|path| format!("{}/w342{path}", crate::metadata::IMAGES));
    Ok(Data::Request(Box::new(event::Request {
        request: RequestInfo {
            id: n.id,
            kind: n.kind.as_str(),
            title: n.title,
            year: n.year,
            seasons: n.seasons,
            seasons_ready: n.seasons_ready,
            complete: n.complete,
            status: n.status.as_str(),
            requested_by: event::person(&state.db, n.user_id).await?,
            reason: n.reason,
            poster_url,
            ids: Ids { tmdb: Some(n.tmdb_id), imdb: n.imdb_id, tvdb: n.tvdb_id },
        },
        item_id: n.item_id,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_account_sends_so_many_playback_events_a_minute() {
        let mut allowances = Allowances::default();
        let at = Instant::now();
        for n in 0..30 {
            assert!(allowances.take(1, at), "the {n}th at once");
        }
        assert!(!allowances.take(1, at), "past the burst");
        assert!(allowances.take(2, at), "another account has its own");
        assert!(!allowances.take(1, at + Duration::from_millis(1500)));
        assert!(allowances.take(1, at + Duration::from_secs(2)), "one comes back every 2 seconds");
        assert!(!allowances.take(1, at + Duration::from_secs(2)));
        // A quiet minute fills it again, not beyond.
        let later = at + Duration::from_secs(600);
        assert!((0..30).all(|_| allowances.take(1, later)));
        assert!(!allowances.take(1, later));
    }

    #[test]
    fn a_device_is_known_by_its_player_then_its_id_then_its_name() {
        let device = Device { name: Some("Living room".into()), kind: crate::playback::DeviceKind::Tv, player: "pley" };
        assert_eq!(device_key(Some("c1"), "app-4", &device), "client c1");
        assert_eq!(device_key(None, "app-4", &device), "device app-4");
        let named = device_key(None, "session-9f", &device);
        assert_eq!(named, device_key(None, "session-77", &device), "the session's own id says nothing of the device");
        let other = Device { name: Some("Bedroom".into()), ..device.clone() };
        assert_ne!(named, device_key(None, "session-9f", &other));
    }
}
