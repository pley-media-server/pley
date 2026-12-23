//! The thread that has the system's player. It opens what the engines load, one at a time, and
//! tells them what became of it.
//!
//! One `MediaPlayer` plays everything, one source after the other: a second start with it takes a
//! tenth of a second where a new player takes half of one, and the last picture stays on screen
//! until the next source's first. Its calls and events come and go on this thread alone, so that
//! none holds up the interface.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use pley_base::{CANVAS, Rect, Waker};
use pley_core::media::{AudioTrack, EngineEvent, EngineStats};
use pley_core::model::DynamicRange;
use pley_demux::{Error, SECOND, Ticks, Track, VideoTrack};
use windows::Foundation::{Size, TimeSpan, TypedEventHandler};
use windows::Media::Core::MediaDecoderStatus;
use windows::Media::Playback::{
    MediaPlaybackItem, MediaPlaybackSession, MediaPlaybackState, MediaPlayer, MediaPlayerError,
    MediaPlayerFailedEventArgs, MediaPlayerSurface,
};
use windows::core::{IInspectable, Result};

use super::clock::Clock;
use super::feed::{Feed, News, Playing};
use super::formats;
use super::source::Source;
use crate::display::{Display, Matched, Range, Wanted};
use crate::stage::Picture;

/// How long the display may take to change modes before the video plays in the one it is in.
const SWITCH_LIMIT: Duration = Duration::from_secs(5);
/// How long a TV shows nothing after a change of modes, as on Android TV.
const SETTLE: Duration = Duration::from_secs(2);
/// How long the display stays as it is after a video, for the next one of a series or of a
/// channel's neighbors.
const LINGER: Duration = Duration::from_secs(4);
/// How often the player is looked at: until its first picture, and after.
const SOON: Duration = Duration::from_millis(15);
const TICK: Duration = Duration::from_millis(100);
/// Waiting shorter than this isn't told: the system gathers now and then without the picture
/// standing.
const NOTICED: Duration = Duration::from_millis(250);
/// How far aside a jump goes that is to where the player is: it finds itself there already, within
/// some 10 ms, and asks for nothing.
const ASIDE: Ticks = SECOND / 20;
const BUFFERED_EVERY: Duration = Duration::from_millis(500);

/// The engine's error codes, as the shared player reads them.
pub mod code {
    pub const NETWORK: i32 = 2;
    pub const DECODE: i32 = 3;
    pub const SOURCE: i32 = 4;
}

/// What an engine and the player's thread share.
pub struct Shared {
    view: Mutex<View>,
    waker: Waker,
}

/// What the engine answers from, without asking anyone.
#[derive(Default)]
pub struct View {
    /// Which load it is of.
    pub serial: u64,
    pub events: Vec<EngineEvent>,
    pub clock: Clock,
    /// The last jump asked for.
    pub jump: u64,
    pub stats: EngineStats,
    pub has_video: Option<bool>,
    /// How many sounds the source has.
    pub sounds: Option<usize>,
}

impl Shared {
    pub fn new(waker: Waker) -> Arc<Shared> {
        Arc::new(Shared { view: Mutex::default(), waker })
    }

    pub fn view(&self) -> MutexGuard<'_, View> {
        self.view.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes the view of the load `serial`, unless another one took its place.
    fn tell(&self, serial: u64, change: impl FnOnce(&mut View)) {
        let mut view = self.view();
        if view.serial != serial {
            return;
        }
        let events = view.events.len();
        change(&mut view);
        let news = view.events.len() > events;
        drop(view);
        if news {
            self.waker.wake();
        }
    }
}

/// A load on its way to the player.
pub struct Load {
    pub serial: u64,
    pub engine: Arc<Shared>,
    pub feed: Arc<Feed>,
    /// The display is to follow its frame rate.
    pub match_rate: bool,
    pub duration_hint: Option<Ticks>,
    pub autoplay: bool,
    pub rate: f64,
    pub delay: Ticks,
}

/// What an engine asks for, about its load numbered `serial`.
pub enum Ask {
    Load(Box<Load>),
    Play(bool),
    /// To this place, by the jump of this number.
    Jump(Ticks, u64),
    Rate(f64),
    Sound(usize),
    Delay(Ticks),
    Rect(Option<Rect>),
    Unload,
    /// The engine is gone.
    Gone,
}

enum Message {
    Ask(u64, Ask),
    News(u64, News),
    /// The display is set up for this load.
    Matched(u64, Matched),
    /// From the system's player, playing its source of this number.
    Player(u64, Event),
}

enum Event {
    Opened,
    Failed(MediaPlayerError, String),
    Ended,
    Jumped,
}

/// What the thread is set up with.
pub struct Setup {
    pub picture: Option<Picture>,
    pub display: Display,
    /// The person turned Dolby Vision off.
    pub without_dolby_vision: Arc<AtomicBool>,
    /// The screen's pixels where the display doesn't say: a computer's window.
    pub screen: (u32, u32),
    /// 1 but in tests: the TV's remote sets how loud it is.
    pub volume: f64,
}

/// The way to the player's thread, which ends with the last of them.
#[derive(Clone)]
pub struct Player {
    asks: Sender<Message>,
}

/// Where a feed tells its news.
pub struct Desk {
    asks: Sender<Message>,
    serial: u64,
}

impl Desk {
    pub fn tell(&self, news: News) {
        let _ = self.asks.send(Message::News(self.serial, news));
    }
}

/// Numbers every load of every engine.
static SERIAL: AtomicU64 = AtomicU64::new(1);

pub fn next_serial() -> u64 {
    SERIAL.fetch_add(1, Ordering::Relaxed)
}

impl Player {
    pub fn start(setup: Setup) -> Player {
        let (asks, inbox) = mpsc::channel();
        let events = asks.clone();
        let started =
            thread::Builder::new().name("pley-player".into()).spawn(move || Room::new(setup, events).run(&inbox));
        if let Err(e) = started {
            log::error!("nothing plays, without a thread: {e}");
        }
        Player { asks }
    }

    pub fn ask(&self, serial: u64, ask: Ask) {
        let _ = self.asks.send(Message::Ask(serial, ask));
    }

    pub fn desk(&self, serial: u64) -> Desk {
        Desk { asks: self.asks.clone(), serial }
    }
}

/// How far a load is.
enum Stage {
    /// Its feed reads what it holds.
    Reading,
    /// The display changes, for this long at most.
    Matching(Instant),
    /// The system's player has it, and opens it.
    Opening,
    Open,
}

/// A load, from its feed's opening to its end.
struct Session {
    load: Load,
    stage: Stage,
    playing: Playing,
    source: Option<Source>,
    matched: Option<Matched>,
    /// The sound asked for before it was known what the source holds.
    sound: Option<usize>,
    /// The person wants it to play.
    wants: bool,
    /// Not before: the TV shows nothing yet.
    from: Option<Instant>,
    /// Its first picture, or sound, came.
    shown: bool,
    told_playing: Option<bool>,
    /// The jump the player makes now, and the one asked for since.
    jumping: Option<(Ticks, u64)>,
    next_jump: Option<(Ticks, u64)>,
    /// Since when it stands for want of data, and whether that was told.
    waits: Option<Instant>,
    told_waiting: bool,
    told_buffered: Option<Instant>,
    /// Where it started, by the player.
    began: Option<Ticks>,
}

impl Session {
    fn new(load: Load) -> Session {
        Session {
            wants: load.autoplay,
            load,
            stage: Stage::Reading,
            playing: Playing::default(),
            source: None,
            matched: None,
            sound: None,
            from: None,
            shown: false,
            told_playing: None,
            jumping: None,
            next_jump: None,
            waits: None,
            told_waiting: false,
            told_buffered: None,
            began: None,
        }
    }

    fn tell(&self, change: impl FnOnce(&mut View)) {
        self.load.engine.tell(self.load.serial, change);
    }

    fn event(&self, event: EngineEvent) {
        self.tell(|view| view.events.push(event));
    }

    fn is_open(&self) -> bool {
        matches!(self.stage, Stage::Open)
    }
}

/// The thread's own.
struct Room {
    setup: Setup,
    events: Sender<Message>,
    player: Option<(MediaPlayer, MediaPlaybackSession)>,
    /// What the player's picture goes on, and its size in pixels.
    surface: Option<MediaPlayerSurface>,
    size: Option<(u32, u32)>,
    rect: Option<Rect>,
    /// Numbers the player's sources, for its events to be told apart.
    source: Arc<AtomicU64>,
    session: Option<Session>,
    /// The player's last source, kept until the next replaces it: with it goes its picture.
    last: Option<Source>,
    /// Which video has the display, and when it is given back.
    holder: Option<u64>,
    give_back: Option<Instant>,
}

impl Room {
    fn new(setup: Setup, events: Sender<Message>) -> Room {
        Room {
            setup,
            events,
            player: None,
            surface: None,
            size: None,
            rect: None,
            source: Arc::default(),
            session: None,
            last: None,
            holder: None,
            give_back: None,
        }
    }

    fn run(mut self, inbox: &Receiver<Message>) {
        loop {
            let wait = match &self.session {
                Some(s) if s.source.is_some() && !s.shown => SOON,
                Some(_) => TICK,
                None => self.give_back.map_or(Duration::MAX, |at| at.saturating_duration_since(Instant::now())),
            };
            let message = if wait == Duration::MAX {
                inbox.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                inbox.recv_timeout(wait)
            };
            match message {
                Ok(message) => self.take(message),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return self.close(),
            }
            while let Ok(message) = inbox.try_recv() {
                self.take(message);
            }
            self.tick(Instant::now());
        }
    }

    /// The load `serial`, when it is the one that is on.
    fn session(&mut self, serial: u64) -> Option<&mut Session> {
        self.session.as_mut().filter(|s| s.load.serial == serial)
    }

    fn take(&mut self, message: Message) {
        match message {
            Message::Ask(_, Ask::Load(load)) => self.load(*load),
            Message::Ask(serial, ask) => {
                if let Ask::Rect(rect) = ask {
                    self.rect = rect;
                    self.place();
                } else if self.session(serial).is_some() {
                    self.asked(ask);
                } else if matches!(ask, Ask::Gone) && self.session.is_none() {
                    self.free_display();
                }
            }
            Message::News(serial, news) if self.session(serial).is_some() => match news {
                News::Opened => self.opened(),
                News::Failed(e) => self.unread(&e),
            },
            Message::Matched(serial, matched) if self.session(serial).is_some() => self.matched(matched),
            Message::Player(source, event) if source == self.source.load(Ordering::SeqCst) => self.happened(event),
            Message::News(..) | Message::Matched(..) | Message::Player(..) => {}
        }
    }

    fn load(&mut self, load: Load) {
        self.leave();
        self.give_back = None;
        self.session = Some(Session::new(load));
    }

    /// Stops what plays, its last picture staying on screen.
    fn leave(&mut self) {
        let Some(session) = self.session.take() else { return };
        session.load.feed.close();
        if session.source.is_some() {
            // Its events are nobody's any more.
            self.source.fetch_add(1, Ordering::SeqCst);
            if let Some((player, _)) = &self.player {
                let _ = player.Pause();
            }
            self.last = session.source;
        }
    }

    /// Closes what plays, and shows nothing.
    fn unload(&mut self) {
        self.leave();
        if self.last.take().is_some()
            && let Some((player, _)) = &self.player
            && let Err(e) = player.SetSource(None)
        {
            log::warn!("the last video isn't let go: {e}");
        }
        if let Some(picture) = &self.setup.picture {
            let _ = picture.show(false);
        }
        self.give_back = self.holder.map(|_| Instant::now() + LINGER);
    }

    fn free_display(&mut self) {
        self.give_back = None;
        if let Some(holder) = self.holder.take() {
            self.setup.display.release(holder);
        }
    }

    fn close(mut self) {
        self.unload();
        self.free_display();
        self.surface = None;
        if let Some((player, _)) = self.player.take() {
            let _ = player.Close();
        }
    }

    fn asked(&mut self, ask: Ask) {
        let Some(session) = &mut self.session else { return };
        let system = self.player.as_ref().filter(|_| session.is_open());
        let done = match ask {
            Ask::Play(on) => {
                session.wants = on;
                match system {
                    Some((player, _)) if !on => player.Pause(),
                    Some((player, _)) if session.from.is_none() => player.Play(),
                    _ => Ok(()),
                }
            }
            Ask::Jump(to, number) => return self.jump(to, number),
            Ask::Rate(rate) => {
                session.load.rate = rate;
                system.map_or(Ok(()), |(_, playing)| playing.SetPlaybackRate(rate))
            }
            Ask::Sound(ordinal) => return self.listen(ordinal),
            Ask::Delay(delay) => {
                session.load.delay = delay;
                if let Some(source) = &session.source {
                    source.delay(delay);
                    if session.playing.video.is_some() {
                        // What was given already plays as it was: it is given again.
                        return self.again();
                    }
                }
                Ok(())
            }
            Ask::Unload => return self.unload(),
            Ask::Gone => {
                self.unload();
                return self.free_display();
            }
            Ask::Load(_) | Ask::Rect(_) => Ok(()),
        };
        if let Err(e) = done {
            log::warn!("the player refused: {e}");
        }
    }

    /// Jumps to where it is.
    fn again(&mut self) {
        let Some(session) = &self.session else { return };
        let (at, number) = {
            let view = session.load.engine.view();
            (view.clock.now(Instant::now()), view.jump)
        };
        if session.jumping.is_none() && session.is_open() {
            self.jump(at, number);
        }
    }

    fn jump(&mut self, to: Ticks, number: u64) {
        let Some(session) = &mut self.session else { return };
        if !session.load.feed.can_jump() {
            return;
        }
        let Some((_, playing)) = self.player.as_ref().filter(|_| session.is_open()) else {
            // The player isn't there yet: what it starts with is read from there.
            if matches!(session.stage, Stage::Opening) {
                session.next_jump = Some((to, number));
            }
            return session.load.feed.go(to);
        };
        if session.jumping.is_some() {
            // The player ends one jump before it makes another, and needs samples for that: it
            // gets those of the next.
            session.next_jump = Some((to, number));
            return session.load.feed.go(to);
        }
        session.load.feed.hold();
        session.load.feed.go(to);
        session.jumping = Some((to, number));
        if let Err(e) = playing.SetPosition(TimeSpan { Duration: to }) {
            log::warn!("the player doesn't jump: {e}");
        }
    }

    /// Plays the file's sound number `ordinal`.
    fn listen(&mut self, ordinal: usize) {
        let Some(session) = &mut self.session else { return };
        if matches!(session.stage, Stage::Reading) {
            session.sound = Some(ordinal);
            return;
        }
        if session.playing.audio.as_ref().is_some_and(|(_, a)| a.ordinal == ordinal) {
            return;
        }
        let at = session.load.engine.view().clock.now(Instant::now());
        let at = session.next_jump.or(session.jumping).map_or(at, |(to, _)| to);
        if session.source.is_some() {
            session.load.feed.hold();
        }
        if !session.load.feed.select(ordinal, at) {
            return;
        }
        session.playing = session.load.feed.playing();
        let Some(source) = &session.source else { return };
        source.listen(session.playing.audio.as_ref().map(|(id, _)| *id));
        let Some(place) = source.sound(ordinal) else { return };
        let chosen = source.item().AudioTracks().and_then(|tracks| tracks.SetSelectedIndex(place as i32));
        if let Err(e) = chosen {
            log::warn!("the sound isn't switched: {e}");
        }
        self.describe();
    }

    /// The feed knows what the source holds.
    fn opened(&mut self) {
        let Some(session) = &mut self.session else { return };
        if let Some(sound) = session.sound.take()
            && session.load.feed.playing().audio.is_some_and(|(_, a)| a.ordinal != sound)
        {
            session.load.feed.select(sound, session.load.feed.start());
        }
        session.playing = session.load.feed.playing();
        self.introduce();
        let Some(session) = &mut self.session else { return };
        let Some((_, video)) = &session.playing.video else {
            // Sound has no use for the display, which goes back once nothing needs it.
            return self.matched(Matched::default());
        };
        let info = session.load.feed.info();
        let duration = info.duration.or(session.load.duration_hint).filter(|_| !session.load.feed.is_live());
        let range = range_of(video, &self.setup);
        let wanted = Wanted {
            fps: video.fps.filter(|_| session.load.match_rate).map(|(n, d)| f64::from(n) / f64::from(d.max(1))),
            duration_ms: duration.map(|d| (d / (SECOND / 1000)) as u64),
            range,
        };
        session.stage = Stage::Matching(Instant::now() + SWITCH_LIMIT);
        let (events, serial) = (self.events.clone(), session.load.serial);
        self.setup.display.match_to(&wanted, video.hdr10.as_ref(), move |matched| {
            let _ = events.send(Message::Matched(serial, matched));
        });
    }

    /// Tells the engine what the source holds.
    fn introduce(&mut self) {
        let Some(session) = &self.session else { return };
        let (info, playing) = (session.load.feed.info(), &session.playing);
        let live = session.load.feed.is_live();
        let duration = info.duration.or(session.load.duration_hint).filter(|_| !live);
        let start = session.load.feed.start();
        let mut events =
            vec![EngineEvent::Loaded { duration_ms: duration.map(|d| (d / (SECOND / 1000)).max(0) as u64) }];
        let sounds: Vec<AudioTrack> = info
            .tracks
            .iter()
            .filter_map(|(_, track)| match track {
                Track::Audio(a) => Some(AudioTrack {
                    ordinal: a.ordinal,
                    language: a.language.clone(),
                    codec: Some(formats::audio_name(a.codec).into()),
                    channels: Some(a.channels),
                }),
                Track::Video(_) => None,
            })
            .collect();
        events.push(EngineEvent::AudioTracks(sounds));
        if let Some((_, v)) = &playing.video {
            events.push(EngineEvent::VideoInfo {
                width: v.width,
                height: v.height,
                fps: v.fps.map(|(n, d)| n as f32 / d.max(1) as f32),
                dynamic_range: held_range(v),
            });
        }
        let has_video = playing.video.is_some();
        let sounds = info.tracks.iter().filter(|(_, track)| matches!(track, Track::Audio(_))).count();
        session.tell(|view| {
            (view.has_video, view.sounds) = (Some(has_video), Some(sounds));
            view.clock.ends_at(duration);
            // A file starts at the picture before the place asked for, unless a jump is on.
            if view.jump == 0 {
                view.clock.go(start);
            }
            view.events.append(&mut events);
        });
        self.describe();
    }

    /// What Playback details shows of what plays.
    fn describe(&self) {
        let Some(session) = &self.session else { return };
        let (video, audio) = (session.playing.video.as_ref(), session.playing.audio.as_ref());
        let shown = session.matched.map(|m| m.range);
        session.tell(|view| {
            let stats = &mut view.stats;
            stats.player = "Media Foundation".into();
            stats.width = video.map(|(_, v)| v.width);
            stats.height = video.map(|(_, v)| v.height);
            stats.video_codec = video.map(|(_, v)| formats::video_name(v.codec).into());
            stats.fps = video.and_then(|(_, v)| v.fps).map(|(n, d)| n as f32 / d.max(1) as f32);
            stats.dynamic_range = video.and(shown).map(|range| range_name(range).into());
            stats.audio_codec = audio.map(|(_, a)| formats::audio_name(a.codec).into());
            stats.audio_channels = audio.map(|(_, a)| a.channels);
        });
    }

    /// The display is as the video needs it, or as near as it gets.
    fn matched(&mut self, matched: Matched) {
        let Some(session) = &mut self.session else { return };
        if session.source.is_some() {
            return;
        }
        if session.playing.video.is_some() {
            self.holder = Some(matched.holder);
        }
        session.from = matched.switched.then(|| Instant::now() + SETTLE);
        session.matched = Some(matched);
        self.describe();
        if let Err(e) = self.open() {
            self.fail(code::SOURCE, &format!("the source isn't taken: {e}"));
        }
    }

    /// Hands the system's player its source.
    fn open(&mut self) -> Result<()> {
        if self.player.is_none() {
            self.player = Some(self.new_player()?);
        }
        let Some((player, _)) = self.player.clone() else { return Ok(()) };
        let Some(session) = &mut self.session else { return Ok(()) };
        let shown = session.matched.unwrap_or_default().range;
        if let Some((_, video)) = &session.playing.video {
            let dolby_vision = shown == Range::DolbyVision;
            if !dolby_vision && video.dovi.is_some_and(|d| d.profile == 5) {
                // Its colors mean nothing to a decoder that isn't told: green and purple.
                self.fail(code::DECODE, "video: Dolby Vision profile 5 needs a display in Dolby Vision");
                return Ok(());
            }
        }
        let source = Source::new(session.load.feed.clone(), shown == Range::DolbyVision, session.load.delay)?;
        self.source.fetch_add(1, Ordering::SeqCst);
        player.SetSource(source.item())?;
        session.source = Some(source);
        session.stage = Stage::Opening;
        let pictures = session.playing.video.is_some();
        self.last = None;
        if pictures {
            self.show()?;
        }
        Ok(())
    }

    fn new_player(&self) -> Result<(MediaPlayer, MediaPlaybackSession)> {
        let player = MediaPlayer::new()?;
        // The app answers the controller's media keys and the system's own controls itself.
        player.CommandManager()?.SetIsEnabled(false)?;
        player.SetAutoPlay(false)?;
        player.SetVolume(self.setup.volume)?;
        let session = player.PlaybackSession()?;
        let tell = |event: fn() -> Event| {
            let (events, source) = (self.events.clone(), self.source.clone());
            move || {
                let _ = events.send(Message::Player(source.load(Ordering::SeqCst), event()));
            }
        };
        let (opened, ended, jumped) = (tell(|| Event::Opened), tell(|| Event::Ended), tell(|| Event::Jumped));
        player.MediaOpened(&TypedEventHandler::<MediaPlayer, IInspectable>::new(move |_, _| {
            opened();
            Ok(())
        }))?;
        player.MediaEnded(&TypedEventHandler::<MediaPlayer, IInspectable>::new(move |_, _| {
            ended();
            Ok(())
        }))?;
        session.SeekCompleted(&TypedEventHandler::<MediaPlaybackSession, IInspectable>::new(move |_, _| {
            jumped();
            Ok(())
        }))?;
        let (events, source) = (self.events.clone(), self.source.clone());
        player.MediaFailed(&TypedEventHandler::<MediaPlayer, MediaPlayerFailedEventArgs>::new(move |_, args| {
            let args = args.ok()?;
            let why = format!("{} ({:?})", args.ErrorMessage().unwrap_or_default(), args.ExtendedErrorCode());
            let failed = Event::Failed(args.Error()?, why);
            let _ = events.send(Message::Player(source.load(Ordering::SeqCst), failed));
            Ok(())
        }))?;
        Ok((player, session))
    }

    /// Shows the player's picture on its layer.
    fn show(&mut self) -> Result<()> {
        let (Some(picture), Some((player, _))) = (&self.setup.picture, &self.player) else { return Ok(()) };
        if self.surface.is_none() {
            let surface = player.GetSurface(picture.compositor())?;
            picture.draw(&surface.CompositionSurface()?)?;
            self.surface = Some(surface);
        }
        picture.show(true)?;
        self.size = None;
        self.place();
        Ok(())
    }

    /// Puts the picture where it goes, whole and in its own proportions.
    fn place(&mut self) {
        let Some(picture) = &self.setup.picture else { return };
        let video = self.session.as_ref().and_then(|s| s.playing.video.as_ref());
        let (Some((_, video)), Some((player, _))) = (video, &self.player) else { return };
        let into = self.rect.unwrap_or(Rect { x: 0.0, y: 0.0, w: CANVAS.w, h: CANVAS.h });
        let at = fitted(video, into);
        if let Err(e) = picture.place(at) {
            log::warn!("the picture isn't placed: {e}");
        }
        // Drawn for the whole screen even while it is aside: only its place changes then.
        let screen = self.setup.display.modes().now.map_or(self.setup.screen, |m| (m.width, m.height));
        let whole = fitted(video, Rect { x: 0.0, y: 0.0, w: screen.0 as f32, h: screen.1 as f32 });
        let size = (whole.w.round() as u32, whole.h.round() as u32);
        if self.size.replace(size) != Some(size)
            && let Err(e) = player.SetSurfaceSize(Size { Width: size.0 as f32, Height: size.1 as f32 })
        {
            log::warn!("the picture's size isn't set: {e}");
        }
    }

    fn happened(&mut self, event: Event) {
        match event {
            Event::Opened => self.ready(),
            Event::Failed(error, why) => {
                let audio = if self.undecoded() == Some("audio") { "audio: " } else { "" };
                let code = match error {
                    MediaPlayerError::NetworkError => code::NETWORK,
                    MediaPlayerError::SourceNotSupported => code::SOURCE,
                    _ => code::DECODE,
                };
                self.fail(code, &format!("{audio}{why}"));
            }
            Event::Ended => self.ended(),
            Event::Jumped => self.jumped(),
        }
    }

    /// Which stream of what plays the system has no decoder for: it leaves it out, and plays the
    /// other without a word.
    fn undecoded(&self) -> Option<&'static str> {
        let session = self.session.as_ref()?;
        let item = session.source.as_ref()?.item();
        let missing = |status: Result<MediaDecoderStatus>| {
            matches!(
                status,
                Ok(MediaDecoderStatus::UnsupportedSubtype | MediaDecoderStatus::UnsupportedEncoderProperties)
            )
        };
        let picture = |item: &MediaPlaybackItem| item.VideoTracks()?.GetAt(0)?.SupportInfo()?.DecoderStatus();
        if session.playing.video.is_some() && missing(picture(item)) {
            return Some("video");
        }
        let (_, sound) = session.playing.audio.as_ref()?;
        let place = session.source.as_ref()?.sound(sound.ordinal)? as u32;
        let status = || item.AudioTracks()?.GetAt(place)?.SupportInfo()?.DecoderStatus();
        missing(status()).then_some("audio")
    }

    /// The system's player opened the source: it can be told how to play it.
    fn ready(&mut self) {
        if let Some(stream) = self.undecoded() {
            return self.fail(code::DECODE, &format!("{stream}: this device has no decoder for it"));
        }
        let (Some(session), Some((player, playing))) = (&mut self.session, &self.player) else { return };
        session.stage = Stage::Open;
        let mut told = Ok(());
        if (session.load.rate - 1.0).abs() > f64::EPSILON {
            told = playing.SetPlaybackRate(session.load.rate);
        }
        if session.wants && session.from.is_none() {
            told = told.and(player.Play());
        }
        if let Err(e) = told {
            log::warn!("the player refused: {e}");
        }
        if let Some((to, number)) = session.next_jump.take() {
            self.jump(to, number);
        }
    }

    /// The player is where a jump went.
    fn jumped(&mut self) {
        let Some(session) = &mut self.session else { return };
        let done = session.jumping.take();
        if session.load.feed.is_held()
            && let Some((to, number)) = session.next_jump.take().or(done)
        {
            // It didn't move, and what comes next is to be of the new place.
            let here = self.player.as_ref().and_then(|(_, playing)| playing.Position().ok()).map_or(to, |p| p.Duration);
            let aside = if here > ASIDE { here - ASIDE } else { here + ASIDE };
            return self.jump(if (to - here).abs() < ASIDE { aside } else { to }, number);
        }
        if let Some((to, number)) = session.next_jump.take() {
            if session.load.feed.started() == Some(to) {
                // It was sent there on its way.
                return self.arrived(number);
            }
            return self.jump(to, number);
        }
        if let Some((_, number)) = done {
            self.arrived(number);
        }
    }

    fn arrived(&mut self, number: u64) {
        let (Some(session), Some((_, playing))) = (&mut self.session, &self.player) else { return };
        let Ok(position) = playing.Position() else { return };
        session.tell(|view| {
            if view.jump == number {
                view.clock.read(position.Duration, 0.0, Instant::now());
                view.clock.arrived();
            }
        });
    }

    fn ended(&mut self) {
        let Some(session) = &mut self.session else { return };
        if session.load.feed.renew() {
            // A channel goes on in another format, which needs a source of its own.
            session.playing = session.load.feed.playing();
            session.source = None;
            self.introduce();
            if let Err(e) = self.open() {
                self.fail(code::SOURCE, &format!("the source isn't taken: {e}"));
            }
            return;
        }
        session.told_playing = Some(false);
        session.wants = false;
        session.event(EngineEvent::Ended);
    }

    /// The feed gives no more.
    fn unread(&mut self, e: &Error) {
        match e {
            Error::Network(why) => self.fail(code::NETWORK, why),
            Error::Status(status) => self.fail(i32::from(*status), &e.to_string()),
            Error::Format(_) | Error::Unsupported(_) => self.fail(code::SOURCE, &format!("container: {e}")),
            Error::Canceled => {}
        }
    }

    fn fail(&mut self, code: i32, message: &str) {
        let Some(session) = &self.session else { return };
        log::warn!("playback failed ({code}): {message}");
        let error = EngineEvent::Error { code, message: message.to_owned(), before_first_picture: !session.shown };
        session.event(error);
        self.unload();
    }

    fn tick(&mut self, now: Instant) {
        if self.give_back.is_some_and(|at| at <= now) && self.session.is_none() {
            self.free_display();
        }
        let Some(session) = &mut self.session else { return };
        if matches!(session.stage, Stage::Matching(until) if until <= now) {
            log::warn!("the display doesn't say it changed");
            return self.matched(Matched { switched: true, ..Matched::default() });
        }
        let Some((player, playing)) = self.player.as_ref().filter(|_| session.is_open()) else { return };
        if session.from.is_some_and(|at| at <= now) {
            session.from = None;
            if session.wants
                && let Err(e) = player.Play()
            {
                log::warn!("the player refused: {e}");
            }
        }
        let (Ok(state), Ok(position)) = (playing.PlaybackState(), playing.Position()) else { return };
        let position = position.Duration;
        let runs = state == MediaPlaybackState::Playing;
        let began = *session.began.get_or_insert(position);
        // A picture is there once the clock runs, or once the player stands ready with it.
        let first = !session.shown
            && (runs && position > began
                || !session.wants && state == MediaPlaybackState::Paused && session.load.feed.gave());
        session.shown |= first;
        let ahead = if session.jumping.is_none() { session.load.feed.at(position) } else { 0 };
        // Standing without being told to: the network, or a decoder that isn't fast enough.
        let stands = session.shown && session.wants && !runs && session.from.is_none() && session.jumping.is_none();
        session.waits = session.waits.filter(|_| stands).or(stands.then_some(now));
        let waiting = session.waits.is_some_and(|since| now - since >= NOTICED);
        let wait_changed = std::mem::replace(&mut session.told_waiting, waiting) != waiting;
        let plays = session.wants && session.shown;
        let play_changed = session.shown && session.told_playing.replace(plays) != Some(plays);
        let buffered = session.told_buffered.is_none_or(|at| now - at >= BUFFERED_EVERY);
        if buffered {
            session.told_buffered = Some(now);
        }
        let counts = session.load.feed.counts();
        let rate = if runs { session.load.rate } else { 0.0 };
        let (jumping, has_video) = (session.jumping.is_some(), session.playing.video.is_some());
        session.tell(|view| {
            if !jumping {
                view.clock.read(position, rate, now);
                if first {
                    view.clock.arrived();
                }
            }
            if play_changed {
                view.events.push(if plays { EngineEvent::Playing } else { EngineEvent::Paused });
            }
            if first {
                view.events.push(EngineEvent::FirstPicture);
            }
            if wait_changed {
                view.events.push(EngineEvent::Waiting(waiting));
            }
            let ahead_ms = (ahead / (SECOND / 1000)) as u64;
            view.stats.buffered_ahead_ms = Some(ahead_ms);
            if has_video {
                view.stats.total_frames = Some(counts.given);
                view.stats.dropped_frames = Some(counts.late);
                view.stats.longest_drop = Some(counts.most_in_a_row);
            }
            if buffered {
                view.events.push(EngineEvent::Buffered { ahead_ms });
            }
        });
    }
}

/// The range a video is sent to the TV in.
fn range_of(video: &VideoTrack, setup: &Setup) -> Range {
    let shows = |test: fn(&crate::display::Mode) -> bool| setup.display.modes().all.iter().any(test);
    let dolby_vision = video.dovi.as_ref().is_some_and(|d| formats::dolby_vision_name(d).is_some())
        && !setup.without_dolby_vision.load(Ordering::Relaxed);
    if dolby_vision && shows(|m| m.dolby_vision) {
        Range::DolbyVision
    } else if video.color.transfer == 16 && shows(|m| m.hdr10) {
        Range::Hdr10
    } else {
        Range::Sdr
    }
}

/// The range a video holds.
fn held_range(v: &VideoTrack) -> DynamicRange {
    match v.color.transfer {
        _ if v.dovi.is_some() => DynamicRange::DolbyVision,
        16 if v.hdr10plus => DynamicRange::Hdr10Plus,
        16 => DynamicRange::Hdr10,
        18 => DynamicRange::Hlg,
        _ => DynamicRange::Sdr,
    }
}

/// The range the TV gets, for Playback details.
fn range_name(shown: Range) -> &'static str {
    match shown {
        Range::DolbyVision => "Dolby Vision",
        Range::Hdr10 => "HDR10",
        Range::Sdr => "SDR",
    }
}

/// Where a video goes in `into`: as large as it fits, in the middle.
fn fitted(video: &VideoTrack, into: Rect) -> Rect {
    let wide = f64::from(video.width.max(1)) * f64::from(video.par.0.max(1)) / f64::from(video.par.1.max(1));
    let tall = f64::from(video.height.max(1));
    let aspect = if video.rotation.is_multiple_of(180) { wide / tall } else { tall / wide } as f32;
    let (w, h) = if into.w / into.h > aspect { (into.h * aspect, into.h) } else { (into.w, into.w / aspect) };
    // A picture that almost fills the screen fills it: a line of black at its side is seen.
    let (w, h) =
        (if into.w - w < into.w / 500.0 { into.w } else { w }, if into.h - h < into.h / 500.0 { into.h } else { h });
    Rect { x: into.x + (into.w - w) / 2.0, y: into.y + (into.h - h) / 2.0, w, h }
}
