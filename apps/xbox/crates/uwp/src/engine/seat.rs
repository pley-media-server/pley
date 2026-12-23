//! One of the system's players, and the surface its pictures go on.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use pley_demux::Ticks;
use windows::Foundation::{Size, TimeSpan, TypedEventHandler};
use windows::Media::Playback::{
    MediaPlaybackItem, MediaPlaybackSession, MediaPlaybackState, MediaPlayer, MediaPlayerError,
    MediaPlayerFailedEventArgs, MediaPlayerSurface,
};
use windows::UI::Composition::{Compositor, ICompositionSurface};
use windows::core::{HRESULT, IInspectable, Result};

/// What the system's player tells.
#[derive(Debug)]
pub enum Event {
    Opened,
    Failed(MediaPlayerError, HRESULT, String),
    Ended,
    Jumped,
}

/// Numbers the sources of all players.
static SOURCE: AtomicU64 = AtomicU64::new(1);

pub struct Seat {
    pub player: MediaPlayer,
    pub playing: MediaPlaybackSession,
    surface: Option<MediaPlayerSurface>,
    /// In what size its pictures are made, in pixels.
    size: Option<(u32, u32)>,
    /// Its source's number, for its events to be told from those of the last one.
    source: Arc<AtomicU64>,
}

impl Seat {
    /// A player as loud as `volume`, whose events go to `tell` with their source's number.
    pub fn new(volume: f64, tell: impl Fn(u64, Event) + Clone + Send + 'static) -> Result<Seat> {
        let player = MediaPlayer::new()?;
        // The app answers the controller's media keys and the system's own controls itself.
        player.CommandManager()?.SetIsEnabled(false)?;
        player.SetAutoPlay(false)?;
        player.SetVolume(volume)?;
        let playing = player.PlaybackSession()?;
        let source = Arc::<AtomicU64>::default();
        let told = source.clone();
        let tell = move |event| tell(told.load(Ordering::SeqCst), event);
        let (opened, ended, jumped) = (tell.clone(), tell.clone(), tell.clone());
        player.MediaOpened(&TypedEventHandler::<MediaPlayer, IInspectable>::new(move |_, _| {
            opened(Event::Opened);
            Ok(())
        }))?;
        player.MediaEnded(&TypedEventHandler::<MediaPlayer, IInspectable>::new(move |_, _| {
            ended(Event::Ended);
            Ok(())
        }))?;
        playing.SeekCompleted(&TypedEventHandler::<MediaPlaybackSession, IInspectable>::new(move |_, _| {
            jumped(Event::Jumped);
            Ok(())
        }))?;
        player.MediaFailed(&TypedEventHandler::<MediaPlayer, MediaPlayerFailedEventArgs>::new(move |_, args| {
            let args = args.ok()?;
            let code = args.ExtendedErrorCode().unwrap_or_default();
            tell(Event::Failed(args.Error()?, code, format!("{} ({code:?})", args.ErrorMessage().unwrap_or_default())));
            Ok(())
        }))?;
        Ok(Seat { player, playing, surface: None, size: None, source })
    }

    /// Opens `item`, the picture of the last one staying until its first.
    pub fn open(&self, item: &MediaPlaybackItem) -> Result<()> {
        self.source.store(SOURCE.fetch_add(1, Ordering::SeqCst), Ordering::SeqCst);
        self.player.SetSource(item)
    }

    /// Whether the source numbered `source` is the one it has.
    pub fn has(&self, source: u64) -> bool {
        self.source.load(Ordering::SeqCst) == source
    }

    /// Stops, the picture staying. Its events are nobody's any more.
    pub fn leave(&self) {
        self.source.store(0, Ordering::SeqCst);
        let _ = self.player.Pause();
    }

    /// Lets go of its source, and with it of the decoder and the picture.
    pub fn clear(&self) {
        self.leave();
        if let Err(e) = self.player.SetSource(None) {
            log::warn!("the last video isn't let go: {e}");
        }
    }

    pub fn close(self) {
        self.leave();
        let _ = self.player.Close();
    }

    /// Where it is, and whether it runs.
    pub fn place(&self) -> Option<(Ticks, bool)> {
        let state = self.playing.PlaybackState().ok()?;
        Some((self.playing.Position().ok()?.Duration, state == MediaPlaybackState::Playing))
    }

    pub fn jump(&self, to: Ticks) {
        if let Err(e) = self.playing.SetPosition(TimeSpan { Duration: to }) {
            log::warn!("the player doesn't jump: {e}");
        }
    }

    /// What its pictures are drawn on.
    pub fn surface(&mut self, compositor: &Compositor) -> Result<ICompositionSurface> {
        let surface = match self.surface.take() {
            Some(surface) => surface,
            None => self.player.GetSurface(compositor)?,
        };
        self.surface.insert(surface).CompositionSurface()
    }

    /// Makes its pictures in this many pixels.
    pub fn fit(&mut self, size: (u32, u32)) {
        if self.size.replace(size) != Some(size)
            && let Err(e) = self.player.SetSurfaceSize(Size { Width: size.0 as f32, Height: size.1 as f32 })
        {
            log::warn!("the picture's size isn't set: {e}");
        }
    }
}
