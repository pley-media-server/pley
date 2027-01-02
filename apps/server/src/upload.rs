//! The upload people away from home share (docs/QUALITY.md, "Away from
//! home"): how much of it each stream may use, as people start, stop and
//! pause, within the server's most, each account's and each stream's.
//!
//! - A play that starts takes its share ([`Upload::room`]): unchanged when it
//!   fits, else at the best quality that does ([`lower`]), and not at all
//!   when less than the lowest is left.
//! - Streams already playing are held to theirs as it changes, every few
//!   seconds and whenever one starts or ends ([`Upload::balance`]). A
//!   conversion changes its bitrate as it is sent; one in several sizes is
//!   sent at its share's pace, and its player moves to the size that fits;
//!   a player that can change streams without a gap is told to ask again
//!   ([`crate::events::ServerEvent::StreamLimitChanged`]). What can do none
//!   of these keeps what it takes, and the others share the rest.
//! - Downloads get what the streams leave.
//!
//! Home is this server's own network ([`crate::setup::is_local_address`]),
//! and the addresses its computer's IPv6 network has on the internet.

pub mod pace;
pub mod share;
pub mod speedtest;

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use axum::body::Body;
use axum::response::Response;
use dashmap::DashMap;
use parking_lot::Mutex;
use pley_transcoder_api::{AudioCodec, AudioMode, AudioRequest, MediaStream, StreamKind, VideoMode};
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::catalog::FileRow;
use crate::db::Db;
use crate::events::{EventBus, ServerEvent};
use crate::playback::{Decision, Method, PlaybackMode, PlaybackRequest, QUALITIES, Session, Sessions, quality_lines};
use crate::settings::{Settings, SettingsStore};
use crate::transcoder::Transcoder;
use crate::util::now_ms;
use pace::{Bucket, Paced};
use share::{Limits, NO_LIMIT, Want};

/// The least a video is played in, in kbps: below it, one more stream is
/// refused rather than everyone's made worse.
pub const LEAST_STREAM: u32 = 1_500;
/// The lowest limit that can be set, in kbps: the lowest quality's.
pub const LEAST_LIMIT: u32 = 2_000;

/// A conversion keeps under its bitrate, so it needs little above it: the
/// container, and room to fill the player's buffer.
const MADE: f64 = 1.1;
/// A file's bitrate is only its average: scenes take far more.
const DIRECT: f64 = 1.25;
/// What [`crate::playback::decide`] takes from a quality for the sound.
const SOUND: u32 = 192;
/// A file whose bitrate nobody knows is taken for this, in kbps.
const UNKNOWN: u32 = 8_000;
/// The lowest bitrate the transcoder changes a stream to.
const LEAST_VIDEO: u32 = 1_000;

/// How often shares are looked at again while nothing starts or ends.
const EVERY: Duration = Duration::from_secs(5);
/// How long there must be room before a stream gets more of it: the next
/// episode starts a moment after the last one ends.
const CALM: Duration = Duration::from_secs(30);
/// A stream paused this long leaves its share to the others.
const PAUSED: Duration = Duration::from_secs(120);
/// How long a player has to ask again before it is told once more.
const ASK_AGAIN: Duration = Duration::from_secs(60);
/// A player told to lower its stream that hasn't after this long can't.
const DEAF: Duration = Duration::from_secs(40);
/// Sent to a stream at once as it starts: some seconds of it, so that the
/// wait for its picture is no longer for its share.
const HEAD_START: u64 = 4 * 1024 * 1024;
/// Over how long what isn't a stream's (Live TV, other apps) is averaged.
const AVERAGED: Duration = Duration::from_secs(20);

/// Where the last speed test is kept, in the settings table.
const TEST_KEY: &str = "upload_test";

// ------------------------------------------------------------------ one stream

/// How a stream goes on with less.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// The transcoder changes its bitrate as it is sent.
    Bitrate,
    /// Its player moves between its sizes by how fast they come.
    Sizes,
    /// It doesn't: direct play, or a remux.
    Fixed,
}

/// The video a stream was decided from, to tell what would fit later.
#[derive(Debug, Clone, Copy, Default)]
struct Source {
    width: Option<i64>,
    height: Option<i64>,
    /// The player's own, above which nothing is offered.
    asked_kbps: Option<u32>,
    asked_lines: Option<u32>,
}

/// A session played away from home ([`Session::upload`]). All in kbps.
#[derive(Debug)]
pub struct Stream {
    way: Way,
    /// The room it takes as it was made.
    takes: u32,
    /// The room it would take with no limit.
    wants: u32,
    /// Its conversion's own video bitrate, and its sound's.
    video: u32,
    sound: u32,
    source: Source,
    /// The quality it was lowered to.
    lowered: Option<u32>,
    /// Its player asks again when told ([`PlaybackRequest::follows_limit`]).
    follows: bool,
    pace: Arc<Bucket>,
    made: Instant,
    state: Mutex<State>,
}

#[derive(Debug)]
struct State {
    share: u32,
    /// Since when it could have more, and the least it was offered since.
    rising: Option<(Instant, u32)>,
    paused: Option<Instant>,
    /// When its player was last told to ask again, and whether for less.
    told: Option<(Instant, bool)>,
    /// It was told, and went on as before.
    deaf: bool,
    /// The most its conversion's video may take, when less than its own.
    most_video: Option<u32>,
}

impl Stream {
    fn want(&self, user: i64, now: Instant) -> Want {
        let state = self.state.lock();
        if state.paused.is_some_and(|since| now.duration_since(since) >= PAUSED) {
            return Want { user, least: 0, most: 0 };
        }
        let follows = self.follows && !state.deaf;
        match self.way {
            Way::Fixed if !follows => Want { user, least: self.takes, most: self.takes },
            _ => Want {
                user,
                least: LEAST_STREAM.min(self.takes),
                most: if follows { self.wants.max(self.takes) } else { self.takes },
            },
        }
    }

    /// Holds it to `share` from now on: less at once, more once there has
    /// been room for that much for a while. What it is held to.
    fn settle(&self, share: u32, now: Instant) -> u32 {
        let mut state = self.state.lock();
        if share <= state.share {
            (state.share, state.rising) = (share, None);
            return share;
        }
        let (since, least) = state.rising.unwrap_or((now, share));
        let least = least.min(share);
        if now.duration_since(since) >= CALM {
            // What came on top in the meantime waits its own while.
            (state.share, state.rising) = (least, (share > least).then_some((now, share)));
        } else {
            state.rising = Some((since, least));
        }
        state.share
    }

    /// The bitrate its conversion's video goes on at within `share`, when
    /// that is another than now.
    fn bitrate_within(&self, share: u32) -> Option<Option<u32>> {
        let room = ((f64::from(share) / MADE) as u32).saturating_sub(self.sound).max(LEAST_VIDEO);
        let most = (room < self.video).then_some(room);
        let before = self.state.lock().most_video;
        let (was, is) = (before.unwrap_or(self.video), most.unwrap_or(self.video));
        // Each change makes segments again: none for a little.
        (is != was && (most.is_none() || is.abs_diff(was) * 12 > was)).then_some(most)
    }

    /// Whether its player should ask again, given `share`: for less when it
    /// can't be lowered where it plays, for more when a better quality fits.
    fn asks_again(&self, share: u32, now: Instant) -> bool {
        let mut state = self.state.lock();
        if !self.follows || state.deaf {
            return false;
        }
        // A little over is no reason to start again.
        let less = self.way == Way::Fixed && f64::from(share) < f64::from(self.takes) * 0.9;
        if let Some((at, for_less)) = state.told {
            if less && for_less && now.duration_since(at) >= DEAF {
                state.deaf = true;
                return false;
            }
            if now.duration_since(at) < ASK_AGAIN {
                return false;
            }
        }
        let more = !less
            && self.lowered.is_some_and(|kbps| {
                share >= self.wants
                    || best_within(quality_room(share, self.sound), &self.source)
                        .is_some_and(|best| best.1 > kbps + kbps / 10)
            });
        if less || more {
            state.told = Some((now, less));
        }
        less || more
    }

    /// `asked` by its player, within what its share allows (kbps of video).
    pub fn within(&self, asked: u32) -> u32 {
        self.state.lock().most_video.map_or(asked, |most| asked.min(most))
    }
}

/// The bitrate session `session`'s conversion goes on at: its player's
/// pick, within its share of the upload. `None`: its own.
pub fn bitrate_of(session: &Session) -> Option<u32> {
    let asked = *session.bitrate.lock();
    match &session.upload {
        Some(stream) => match asked {
            Some(asked) => Some(stream.within(asked)),
            None => stream.state.lock().most_video,
        },
        None => asked,
    }
}

// ------------------------------------------------------------------ what a play takes

/// The upload `decision` takes as it plays, in kbps.
pub fn takes(decision: &Decision, file: &FileRow, streams: &[MediaStream]) -> u32 {
    let converted = match &decision.video {
        Some(video) => video.mode == VideoMode::Transcode,
        None => decision.audio.as_ref().is_some_and(|audio| audio.mode == AudioMode::Transcode),
    };
    if decision.method == Method::Direct || !converted {
        return room_for(file_kbps(file), DIRECT);
    }
    room_for(video_kbps(decision) + sound_kbps(decision.audio.as_ref(), streams), MADE)
}

fn room_for(kbps: u32, times: f64) -> u32 {
    (f64::from(kbps) * times) as u32
}

/// The average bitrate of `file`.
fn file_kbps(file: &FileRow) -> u32 {
    let measured = || {
        let ms = file.duration_ms.filter(|ms| *ms > 0)?;
        (file.size > 0).then(|| file.size.saturating_mul(8) / ms)
    };
    let kbps = file.bitrate.filter(|bits| *bits > 0).map(|bits| bits / 1000).or_else(measured);
    kbps.and_then(|kbps| u32::try_from(kbps).ok()).unwrap_or(UNKNOWN).min(NO_LIMIT)
}

/// The bitrate `decision` converts the video to: the most of its size's
/// qualities when it names none, as the transcoder picks no more.
fn video_kbps(decision: &Decision) -> u32 {
    let Some(video) = &decision.video else { return 0 };
    video.max_bitrate_kbps.unwrap_or_else(|| {
        let lines = video.max_height.unwrap_or(1080);
        QUALITIES.iter().filter(|q| q.2 <= lines.max(480)).map(|q| q.1).max().unwrap_or(UNKNOWN)
    })
}

/// The bitrate of the sound `audio` asks for.
fn sound_kbps(audio: Option<&AudioRequest>, streams: &[MediaStream]) -> u32 {
    let Some(audio) = audio else { return 0 };
    let source = audio.stream_index.and_then(|index| streams.iter().find(|s| s.index == index));
    if audio.mode == AudioMode::Copy {
        return source.map_or(SOUND, copied_sound_kbps);
    }
    // As the transcoder makes it: never more channels than the source has.
    let has = source.and_then(|s| s.channels).and_then(|c| u32::try_from(c).ok()).unwrap_or(2).max(1);
    match (audio.channels.unwrap_or(2).min(has), audio.codec) {
        (..=2, _) => SOUND,
        (channels, AudioCodec::Aac) => 64 * channels,
        _ => 640,
    }
}

/// The bitrate of the track `source` as it is; lossless ones rarely say.
pub fn copied_sound_kbps(source: &MediaStream) -> u32 {
    if let Some(kbps) = source.bitrate.filter(|b| *b > 0).and_then(|b| u32::try_from(b / 1000).ok()) {
        return kbps;
    }
    match source.codec.as_str() {
        "truehd" | "mlp" => 4_000,
        "dts" | "flac" | "alac" => 1_500,
        codec if codec.starts_with("pcm") => 768 * source.channels.and_then(|c| u32::try_from(c).ok()).unwrap_or(2),
        _ if source.channels.unwrap_or(2) > 2 => 640,
        _ => SOUND,
    }
}

/// The highest bitrate a quality may have to fit in `room` with `sound`.
fn quality_room(room: u32, sound: u32) -> u32 {
    ((f64::from(room) / MADE).round() as u32).saturating_sub(sound.saturating_sub(SOUND))
}

/// The best quality of at most `kbps` players offer for `source`.
fn best_within(kbps: u32, source: &Source) -> Option<(&'static str, u32, u32)> {
    let lines = quality_lines(source.width, source.height).min(source.asked_lines.unwrap_or(u32::MAX).max(480));
    let most = kbps.min(source.asked_kbps.unwrap_or(u32::MAX));
    QUALITIES.into_iter().filter(|q| q.1 <= most && q.2 <= lines).max_by_key(|q| q.1)
}

/// The quality that makes the most of `kbps` for `source`: the best within
/// it, or the next one up at a little less than its own bitrate. Three
/// streams of 10 Mbps are 3 Mbps at 720p each, rather than 2 at 480p.
fn made_within(kbps: u32, source: &Source) -> (&'static str, u32, u32) {
    let best = best_within(kbps, source);
    // 4K needs all of its own.
    let most = Source { asked_lines: Some(source.asked_lines.unwrap_or(u32::MAX).min(1080)), ..*source };
    let next = QUALITIES
        .into_iter()
        .rev()
        .filter(|q| q.1 > kbps && q.1 * 3 / 4 <= kbps)
        .find(|q| best_within(q.1, &most).is_some_and(|fits| fits.0 == q.0));
    match (next, best) {
        (Some((id, _, lines)), _) => (id, kbps, lines),
        (None, Some(best)) => best,
        (None, None) => ("2m", kbps, 480),
    }
}

/// Lowers `req`, a play that `decision` would make of `file`, to what fits
/// in `room` kbps. An error says why nothing does.
pub fn lower(
    req: &mut PlaybackRequest,
    decision: &Decision,
    file: &FileRow,
    streams: &[MediaStream],
    room: u32,
) -> Result<(), String> {
    let mbps = |kbps: u32| format!("{} Mbps", f64::from(kbps / 100) / 10.0);
    let has_video = decision.video.is_some() || streams.iter().any(|s| s.kind == StreamKind::Video);
    if req.copy_video_only && has_video {
        return Err(format!(
            "playing this away from home takes {}, and {} of the server's upload is free for it",
            mbps(takes(decision, file, streams)),
            mbps(room)
        ));
    }
    if room < LEAST_STREAM {
        return Err("the server's upload is full: too much is being watched away from home right now".into());
    }
    // The sound of a direct play is converted from now on, or
    // copied when it is small: no more than surround takes.
    let sound = match &decision.audio {
        Some(audio) => sound_kbps(Some(audio), streams).min(640),
        None => decision
            .audio_index
            .and_then(|index| streams.iter().find(|s| s.index == index))
            .map_or(SOUND, |s| copied_sound_kbps(s).clamp(SOUND, 640)),
    };
    let kbps = quality_room(room, sound);
    let source = Source::of(file, req);
    let (id, kbps, lines) = made_within(kbps, &source);
    req.max_bitrate = Some(req.max_bitrate.map_or(kbps, |asked| asked.min(kbps)));
    req.max_height = Some(req.max_height.map_or(lines, |asked| asked.min(lines)));
    // Direct play was asked for whatever the server makes of it: not any more.
    if req.mode == PlaybackMode::Direct {
        req.mode = PlaybackMode::Auto;
    }
    req.lowered = Some(id);
    Ok(())
}

impl Source {
    fn of(file: &FileRow, req: &PlaybackRequest) -> Self {
        Self { width: file.width, height: file.height, asked_kbps: req.max_bitrate, asked_lines: req.max_height }
    }
}

// ------------------------------------------------------------------ everyone's

/// What a response is, for its place in the upload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sends {
    /// Something played that no [`Stream`] is for (Live TV, a file another
    /// app reads): sent as it comes, and the streams share what is left.
    Playing,
    /// A file to keep: it gets what is left.
    Download,
}

/// The last speed test.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tested {
    pub kbps: u32,
    /// Unix ms.
    pub at: i64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Test {
    pub running: bool,
    /// The last one that worked.
    pub last: Option<Tested>,
    /// Why the last one didn't, when it didn't.
    pub error: Option<String>,
}

/// How the upload is used now, for administrators.
#[derive(Debug, Clone, Serialize)]
pub struct Status {
    /// Streams playing away from home.
    pub streams: usize,
    /// What is sent away from home, in kbps.
    pub used_kbps: u32,
    pub test: Test,
}

pub struct Upload {
    db: Db,
    settings: Arc<SettingsStore>,
    sessions: Arc<Sessions>,
    transcoder: Arc<Transcoder>,
    events: EventBus,
    /// What everything sent away from home counts in, and downloads wait for.
    total: Arc<Bucket>,
    /// The same for each account with a limit of its own.
    accounts: DashMap<i64, Arc<Bucket>>,
    /// Accounts' limits, in kbps.
    limits: Mutex<std::collections::BTreeMap<i64, u32>>,
    /// Plays on their way to a session: whose, by a number.
    starting: Mutex<HashMap<u64, i64>>,
    next: AtomicU64,
    /// Bytes sent away from home, and those of [`Sends::Playing`] in them.
    sent: Arc<AtomicU64>,
    playing: Arc<AtomicU64>,
    /// What both come to now, in kbps.
    rates: Mutex<Rates>,
    /// The networks (an IPv6 /64) this computer has on the internet.
    home: Mutex<Vec<[u16; 4]>>,
    test: Mutex<Test>,
    test_url: Option<String>,
    poke: Notify,
}

#[derive(Debug, Default)]
struct Rates {
    last: Option<(Instant, u64, u64)>,
    sent: f64,
    playing: f64,
}

impl Upload {
    #[allow(clippy::too_many_arguments)]
    pub async fn load(
        db: Db,
        settings: Arc<SettingsStore>,
        sessions: Arc<Sessions>,
        transcoder: Arc<Transcoder>,
        events: EventBus,
        test_url: Option<String>,
    ) -> sqlx::Result<Arc<Self>> {
        let last: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
            .bind(TEST_KEY)
            .fetch_optional(&db.read)
            .await?;
        let last = last.and_then(|json| serde_json::from_str(&json).ok());
        let upload = Arc::new(Self {
            db,
            settings,
            sessions,
            transcoder,
            events,
            total: Arc::new(Bucket::new(None, 0)),
            accounts: DashMap::new(),
            limits: Mutex::default(),
            starting: Mutex::default(),
            next: AtomicU64::new(0),
            sent: Arc::default(),
            playing: Arc::default(),
            rates: Mutex::default(),
            home: Mutex::new(own_networks()),
            test: Mutex::new(Test { last, ..Test::default() }),
            test_url,
            poke: Notify::new(),
        });
        upload.reload_accounts().await?;
        Ok(upload)
    }

    /// Reads the accounts' limits again: one was changed.
    pub async fn reload_accounts(&self) -> sqlx::Result<()> {
        let limits: Vec<(i64, i64)> =
            sqlx::query_as("SELECT id, remote_limit_kbps FROM users WHERE remote_limit_kbps IS NOT NULL")
                .fetch_all(&self.db.read)
                .await?;
        *self.limits.lock() =
            limits.into_iter().filter_map(|(id, kbps)| Some((id, u32::try_from(kbps).ok()?))).collect();
        self.poke.notify_one();
        Ok(())
    }

    /// Whether `address` is outside this server's home; one nobody knows
    /// (the server's own plays, on a Cast device say) isn't.
    pub fn is_away(&self, address: Option<IpAddr>) -> bool {
        let Some(address) = address.map(|ip| ip.to_canonical()) else { return false };
        if crate::setup::is_local_address(address) {
            return false;
        }
        match address {
            IpAddr::V6(v6) => !self.home.lock().contains(&network_of(v6)),
            IpAddr::V4(_) => true,
        }
    }

    fn limits(&self, settings: &Settings) -> Limits {
        // What plays outside any stream comes first: it can't be lowered.
        let playing = self.rates.lock().playing as u32;
        Limits {
            total: settings.upload_management.then(|| {
                settings.max_upload_kbps.saturating_sub(playing).max(LEAST_STREAM.min(settings.max_upload_kbps))
            }),
            stream: Some(settings.max_remote_stream_kbps).filter(|kbps| *kbps > 0),
            users: self.limits.lock().clone(),
        }
    }

    /// The streams playing away from home, but those of `user`'s player
    /// `replaced`, which a new play there takes the place of. A player that
    /// moves to another stream has both for a moment: only the new one counts.
    fn streams(&self, replaced: Option<(i64, &str)>) -> Vec<Arc<Session>> {
        let mut active = self.sessions.active();
        active.retain(|s| {
            s.upload.is_some()
                && !replaced.is_some_and(|(user, client)| s.user_id == user && s.client_id.as_deref() == Some(client))
        });
        let made = |s: &Session| s.upload.as_ref().map(|stream| stream.made);
        let mut newest: HashMap<(i64, String), Instant> = HashMap::new();
        for session in &active {
            if let (Some(client), Some(made)) = (&session.client_id, made(session)) {
                let last = newest.entry((session.user_id, client.clone())).or_insert(made);
                *last = made.max(*last);
            }
        }
        active.retain(|s| match &s.client_id {
            Some(client) => made(s) == newest.get(&(s.user_id, client.clone())).copied(),
            None => true,
        });
        active
    }

    /// The room a play of `user` starting from `address` gets, its player
    /// being `client`; `None` at home, where nothing is held back.
    pub fn room(self: &Arc<Self>, user: i64, address: Option<IpAddr>, client: Option<&str>) -> Option<Room> {
        if !self.is_away(address) {
            return None;
        }
        let limits = self.limits(&self.settings.get());
        let now = Instant::now();
        let any = |user| Want { user, least: LEAST_STREAM, most: NO_LIMIT };
        let mut wants = vec![any(user)];
        for session in self.streams(client.map(|client| (user, client))) {
            wants.extend(session.upload.as_ref().map(|stream| stream.want(session.user_id, now)));
        }
        // Others starting at the same moment: each gets its share too.
        let mut starting = self.starting.lock();
        wants.extend(starting.values().map(|user| any(*user)));
        let number = self.next.fetch_add(1, Ordering::Relaxed);
        starting.insert(number, user);
        drop(starting);
        let shares = share::share(&wants, &limits);
        // What is really left, when that is less than anyone's least.
        let over = |most: Option<u32>, whose: &dyn Fn(&Want) -> bool| {
            let taken: u64 =
                wants.iter().zip(&shares).skip(1).filter(|(w, _)| whose(w)).map(|(_, s)| u64::from(*s)).sum();
            most.map_or(NO_LIMIT, |most| u64::from(most).saturating_sub(taken) as u32)
        };
        let left = over(limits.total, &|_| true).min(over(limits.users.get(&user).copied(), &|w| w.user == user));
        Some(Room { upload: self.clone(), number, kbps: shares[0].min(left) })
    }

    /// `response`, a part of what `session` plays, sent at its pace.
    pub fn send_stream(&self, session: &Session, response: Response) -> Response {
        let Some(stream) = &session.upload else { return response };
        let counts = vec![self.total.clone(), self.account(session.user_id)];
        let paced = |body| Body::new(Paced::new(body, vec![stream.pace.clone()], counts, vec![self.sent.clone()]));
        response.map(paced)
    }

    /// `response`, media sent to `user` at `address` outside any stream.
    pub fn send(&self, user: i64, address: Option<IpAddr>, what: Sends, response: Response) -> Response {
        if !self.is_away(address) {
            return response;
        }
        let (total, account, sent) = (self.total.clone(), self.account(user), self.sent.clone());
        response.map(|body| {
            Body::new(match what {
                Sends::Playing => Paced::new(body, vec![account], vec![total], vec![sent, self.playing.clone()]),
                Sends::Download => Paced::new(body, vec![total, account], vec![], vec![sent]),
            })
        })
    }

    fn account(&self, user: i64) -> Arc<Bucket> {
        let limit = || Arc::new(Bucket::new(self.limits.lock().get(&user).copied(), 0));
        self.accounts.entry(user).or_insert_with(limit).clone()
    }

    /// Looks at the shares again as streams start and end, settings change,
    /// and every [`EVERY`].
    pub fn start(self: &Arc<Self>, stopping: CancellationToken) {
        let upload = self.clone();
        tokio::spawn(async move {
            let mut settings = upload.settings.subscribe();
            let mut networks = Instant::now();
            loop {
                tokio::select! {
                    () = stopping.cancelled() => break,
                    () = upload.sessions.changed() => {}
                    () = upload.poke.notified() => {}
                    changed = settings.changed() => if changed.is_err() { break },
                    () = tokio::time::sleep(EVERY) => {}
                }
                if networks.elapsed() > Duration::from_secs(60) {
                    networks = Instant::now();
                    if let Ok(own) = tokio::task::spawn_blocking(own_networks).await {
                        *upload.home.lock() = own;
                    }
                }
                upload.balance().await;
            }
        });
    }

    /// Gives every stream its share as things are now.
    async fn balance(&self) {
        let now = Instant::now();
        self.measure(now);
        let settings = self.settings.get();
        let limits = self.limits(&settings);
        // Downloads and the rest keep to the whole: streams count in it.
        self.total.set(settings.upload_management.then_some(settings.max_upload_kbps));
        for account in &self.accounts {
            account.set(limits.users.get(account.key()).copied());
        }
        let sessions = self.streams(None);
        let streams: Vec<(&Arc<Session>, &Stream)> =
            sessions.iter().filter_map(|session| Some((session, session.upload.as_ref()?))).collect();
        for (session, stream) in &streams {
            let paused = session.play.lock().state == "paused";
            let mut state = stream.state.lock();
            state.paused = paused.then(|| state.paused.unwrap_or(now));
        }
        let wants: Vec<Want> = streams.iter().map(|(session, stream)| stream.want(session.user_id, now)).collect();
        let held: Vec<u32> = share::share(&wants, &limits)
            .into_iter()
            .zip(&streams)
            .zip(&wants)
            // One paused for long takes up again where it was.
            .map(|((share, (_, stream)), want)| if want.most == 0 { 0 } else { stream.settle(share, now) })
            .collect();
        // What nobody has a use for lets their players fill up sooner.
        let spare: Vec<Want> = wants
            .iter()
            .zip(&held)
            .map(|(want, held)| Want { user: want.user, least: *held, most: NO_LIMIT })
            .collect();
        let paces = share::share(&spare, &limits);
        for (((session, stream), share), pace) in streams.into_iter().zip(held).zip(paces) {
            let limited = limits.any_for(session.user_id);
            // One paused for long still has to fill its buffer as it goes on.
            stream.pace.set(limited.then_some(pace.max(LEAST_STREAM)));
            if stream.state.lock().paused.is_some_and(|since| now.duration_since(since) >= PAUSED) {
                continue;
            }
            if stream.asks_again(share, now) {
                tracing::debug!("a stream's share of the upload is {share} kbps now: its player asks again");
                self.events
                    .send(ServerEvent::StreamLimitChanged { user_id: session.user_id, session_id: session.id.clone() });
            } else if stream.way == Way::Bitrate
                && let Some(most) = stream.bitrate_within(share)
            {
                self.change_bitrate(session, stream, most).await;
            }
        }
    }

    async fn change_bitrate(&self, session: &Session, stream: &Stream, most: Option<u32>) {
        let Some(job) = session.job_id() else { return };
        let before = std::mem::replace(&mut stream.state.lock().most_video, most);
        let goes_on_at = bitrate_of(session).unwrap_or(stream.video);
        if let Err(err) = self.transcoder.set_bitrate(&job, goes_on_at).await {
            // Tried again at the next look.
            tracing::debug!("a stream's bitrate can't follow its share of the upload: {err}");
            stream.state.lock().most_video = before;
        }
    }

    /// Takes what was sent since the last look into the rates.
    fn measure(&self, now: Instant) {
        let (sent, playing) = (self.sent.load(Ordering::Relaxed), self.playing.load(Ordering::Relaxed));
        let mut rates = self.rates.lock();
        let Some((at, sent_then, playing_then)) = rates.last else {
            rates.last = Some((now, sent, playing));
            return;
        };
        let seconds = now.duration_since(at).as_secs_f64();
        // Looks come close together as streams start.
        if seconds < 1.0 {
            return;
        }
        let weight = 1.0 - (-seconds / AVERAGED.as_secs_f64()).exp();
        let kbps = |now: u64, then: u64| now.saturating_sub(then) as f64 * 8.0 / 1000.0 / seconds;
        rates.sent += (kbps(sent, sent_then) - rates.sent) * weight;
        rates.playing += (kbps(playing, playing_then) - rates.playing) * weight;
        rates.last = Some((now, sent, playing));
    }

    pub fn status(&self) -> Status {
        Status {
            streams: self.streams(None).len(),
            used_kbps: self.rates.lock().sent.round() as u32,
            test: self.test.lock().clone(),
        }
    }

    /// Starts measuring the server's upload; `false` while it is being
    /// measured already.
    pub fn start_test(self: &Arc<Self>) -> bool {
        if std::mem::replace(&mut self.test.lock().running, true) {
            return false;
        }
        let upload = self.clone();
        tokio::spawn(async move {
            let measured = match &upload.test_url {
                Some(url) => speedtest::measure(url, speedtest::LENGTH, &upload.sent).await,
                None => Err("this server has no speed test".to_owned()),
            };
            let tested = measured.map(|kbps| Tested { kbps, at: now_ms() });
            match &tested {
                Ok(tested) => {
                    tracing::info!("the speed test measured an upload of {} kbps", tested.kbps);
                    upload.keep(tested).await;
                }
                Err(err) => tracing::warn!("the upload's speed test failed: {err}"),
            }
            let mut test = upload.test.lock();
            test.running = false;
            test.error = tested.as_ref().err().cloned();
            test.last = tested.ok().or(test.last);
        });
        true
    }

    async fn keep(&self, tested: &Tested) {
        let Ok(json) = serde_json::to_string(tested) else { return };
        let kept = sqlx::query(
            "INSERT INTO settings (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )
        .bind(TEST_KEY)
        .bind(json)
        .execute(&self.db.write)
        .await;
        if let Err(err) = kept {
            tracing::warn!("the speed test's result wasn't kept: {err}");
        }
    }
}

/// The room a play that is starting has ([`Upload::room`]), counted as one
/// more stream until this is dropped.
pub struct Room {
    upload: Arc<Upload>,
    number: u64,
    pub kbps: u32,
}

impl Drop for Room {
    fn drop(&mut self) {
        self.upload.starting.lock().remove(&self.number);
    }
}

/// How the session of a play that started plays ([`Room::stream`]).
pub struct Made<'a> {
    /// The play as decided in the end, and the room it would have taken
    /// with no limit.
    pub decision: &'a Decision,
    pub wants: u32,
    pub way: Way,
    /// What the player asked for, before it was lowered.
    pub asked: &'a PlaybackRequest,
}

impl Room {
    /// What [`Session::upload`] keeps of `made`, a play of `file`.
    pub fn stream(&self, made: &Made<'_>, file: &FileRow, streams: &[MediaStream]) -> Stream {
        let takes = takes(made.decision, file, streams);
        let lowered = made.decision.lowered.then(|| {
            let sound = sound_kbps(made.decision.audio.as_ref(), streams);
            video_kbps(made.decision) + sound.min(SOUND)
        });
        let limited = self.kbps < NO_LIMIT;
        Stream {
            way: made.way,
            takes,
            wants: made.wants,
            video: video_kbps(made.decision),
            sound: sound_kbps(made.decision.audio.as_ref(), streams),
            source: Source::of(file, made.asked),
            lowered,
            follows: made.asked.follows_limit,
            pace: Arc::new(Bucket::new(limited.then_some(self.kbps.max(LEAST_STREAM)), HEAD_START)),
            made: Instant::now(),
            state: Mutex::new(State {
                share: self.kbps,
                rising: None,
                paused: None,
                told: None,
                deaf: false,
                most_video: None,
            }),
        }
    }
}

/// The networks this computer's own addresses on the internet are in: IPv6
/// gives a home's devices such addresses, which they reach each other by.
fn own_networks() -> Vec<[u16; 4]> {
    let addresses = if_addrs::get_if_addrs().unwrap_or_default();
    let mut own: Vec<[u16; 4]> = addresses
        .iter()
        .filter_map(|interface| match interface.ip() {
            IpAddr::V6(v6) if !crate::setup::is_local_address(IpAddr::V6(v6)) => Some(network_of(v6)),
            _ => None,
        })
        .collect();
    own.sort_unstable();
    own.dedup();
    own
}

fn network_of(address: std::net::Ipv6Addr) -> [u16; 4] {
    let [a, b, c, d, ..] = address.segments();
    [a, b, c, d]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(way: Way, takes: u32, wants: u32, follows: bool) -> Stream {
        Stream {
            way,
            takes,
            wants,
            video: 7_808,
            sound: 192,
            source: Source { width: Some(1920), height: Some(1080), asked_kbps: None, asked_lines: None },
            lowered: (takes < wants).then_some(8_000),
            follows,
            pace: Arc::new(Bucket::new(None, 0)),
            made: Instant::now(),
            state: Mutex::new(State {
                share: takes,
                rising: None,
                paused: None,
                told: None,
                deaf: false,
                most_video: None,
            }),
        }
    }

    fn after(from: Instant, seconds: u64) -> Instant {
        from + Duration::from_secs(seconds)
    }

    #[test]
    fn the_best_quality_within_a_share() {
        let hd = Source { width: Some(1920), height: Some(800), ..Source::default() };
        let id = |kbps, source: &Source| best_within(kbps, source).map(|q| q.0);
        assert_eq!(id(9_090, &hd), Some("8m"));
        assert_eq!(id(4_545, &hd), Some("4m"));
        assert_eq!(id(25_000, &hd), Some("20m"), "never above its own lines");
        assert_eq!(id(1_363, &hd), None);
        let uhd = Source { width: Some(3840), height: Some(2160), ..Source::default() };
        assert_eq!(id(16_000, &uhd), Some("15m"));
        // Never above what the player asked for.
        assert_eq!(id(16_000, &Source { asked_kbps: Some(4_000), asked_lines: Some(720), ..uhd }), Some("4m"));
        // Most of the next step is better than the one below.
        assert_eq!(made_within(3_030, &hd), ("4m", 3_030, 720));
        assert_eq!(made_within(2_900, &hd), ("2m", 2_000, 480));
        assert_eq!(made_within(1_400, &hd), ("2m", 1_400, 480));
        assert_eq!(made_within(13_000, &uhd), ("12m", 12_000, 1080), "4K not below its own");
        assert_eq!(made_within(25_000, &hd), ("20m", 20_000, 1080));
        assert_eq!(made_within(3_500, &Source { asked_lines: Some(480), ..hd }), ("2m", 2_000, 480));
        // Surround takes more than a quality sets aside for the sound.
        assert_eq!(quality_room(8_800, 192), 8_000);
        assert_eq!(quality_room(8_800, 640), 7_552);
    }

    #[test]
    fn a_stream_gets_less_at_once_and_more_after_a_while() {
        let (now, s) = (Instant::now(), stream(Way::Bitrate, 8_800, 8_800, false));
        assert_eq!(s.settle(4_000, now), 4_000);
        assert_eq!(s.settle(8_800, now), 4_000);
        assert_eq!(s.settle(8_800, after(now, 29)), 4_000);
        // Someone came back meanwhile: the wait starts over.
        assert_eq!(s.settle(4_000, after(now, 30)), 4_000);
        assert_eq!(s.settle(8_800, after(now, 31)), 4_000);
        assert_eq!(s.settle(8_800, after(now, 61)), 8_800);
        // A little more for long isn't much more for long.
        let s = stream(Way::Bitrate, 4_000, 8_800, false);
        assert_eq!(s.settle(4_100, now), 4_000);
        assert_eq!(s.settle(8_800, after(now, 31)), 4_100);
        assert_eq!(s.settle(8_800, after(now, 60)), 4_100);
        assert_eq!(s.settle(8_800, after(now, 61)), 8_800);
    }

    #[test]
    fn a_conversion_follows_its_share() {
        let s = stream(Way::Bitrate, 8_800, 8_800, false);
        assert_eq!(s.bitrate_within(8_800), None, "its own");
        assert_eq!(s.bitrate_within(5_000), Some(Some(4_353)));
        s.state.lock().most_video = Some(4_353);
        assert_eq!(s.bitrate_within(5_100), None, "too little to start the encoder again");
        assert_eq!(s.within(8_000), 4_353);
        assert_eq!(s.within(2_000), 2_000, "the player's own pick is lower");
        assert_eq!(s.bitrate_within(100), Some(Some(LEAST_VIDEO)));
        assert_eq!(s.bitrate_within(20_000), Some(None));
    }

    #[test]
    fn a_player_that_follows_asks_again_for_less_and_for_more() {
        let now = Instant::now();
        // A direct play, which no longer fits.
        let s = stream(Way::Fixed, 15_000, 15_000, true);
        assert_eq!(s.want(1, now), Want { user: 1, least: LEAST_STREAM, most: 15_000 });
        assert!(!s.asks_again(14_000, now), "nearly");
        assert!(s.asks_again(7_500, now));
        assert!(!s.asks_again(7_500, after(now, 5)), "told already");
        // It never did: it is left alone, and keeps what it takes.
        assert!(!s.asks_again(7_500, after(now, 41)));
        assert!(!s.asks_again(7_500, after(now, 500)));
        assert_eq!(s.want(1, now), Want { user: 1, least: 15_000, most: 15_000 });

        // Lowered to 8 Mbps, with room for the whole again.
        let s = stream(Way::Sizes, 8_800, 15_000, true);
        assert!(!s.asks_again(5_000, now), "its player moves to a smaller size");
        assert!(!s.asks_again(12_000, now), "no better quality fits");
        assert!(s.asks_again(13_200, now), "12 Mbps does");
        assert!(s.asks_again(15_000, after(now, 60)));

        assert!(!stream(Way::Fixed, 15_000, 15_000, false).asks_again(5_000, now));
    }

    #[test]
    fn one_paused_for_long_leaves_its_share() {
        let (now, s) = (Instant::now(), stream(Way::Sizes, 8_800, 8_800, false));
        s.state.lock().paused = Some(now);
        assert_eq!(s.want(1, after(now, 60)).most, 8_800);
        assert_eq!(s.want(1, after(now, 120)), Want { user: 1, least: 0, most: 0 });
    }
}
