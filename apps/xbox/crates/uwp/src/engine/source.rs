//! What the system's player reads from: a stream source whose every question is answered by a
//! [`Feed`], and by the next one once it ended.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use pley_demux::{Ticks, Track};
use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Media::Core::{
    AudioStreamDescriptor, IMediaStreamDescriptor, MediaSource, MediaStreamSample, MediaStreamSource,
    MediaStreamSourceSampleRequest, MediaStreamSourceSampleRequestedEventArgs, MediaStreamSourceStartingEventArgs,
    VideoStreamDescriptor,
};
use windows::Media::Playback::MediaPlaybackItem;
use windows::Storage::Streams::{IBuffer, IBuffer_Impl};
use windows::Win32::System::WinRT::{IBufferByteAccess, IBufferByteAccess_Impl};
use windows::core::{Interface, Ref, Result, implement};

use super::feed::{Feed, Given, Stream};
use super::formats;
use super::queue::Held;

/// How much the system gathers before it plays: enough to start smoothly. Its own 3 s would come
/// before every first picture and hold as much again as the feed does.
const GATHERED: TimeSpan = TimeSpan { Duration: 5_000_000 };
/// The fastest a video plays.
pub const FASTEST: f64 = 2.0;

/// A sample's bytes, read by the system where they are.
#[implement(IBuffer, IBufferByteAccess)]
struct Bytes(Arc<Vec<u8>>);

impl IBuffer_Impl for Bytes_Impl {
    fn Capacity(&self) -> Result<u32> {
        self.Length()
    }

    fn Length(&self) -> Result<u32> {
        Ok(self.0.len() as u32)
    }

    fn SetLength(&self, _: u32) -> Result<()> {
        Ok(())
    }
}

impl IBufferByteAccess_Impl for Bytes_Impl {
    fn Buffer(&self) -> Result<*mut u8> {
        // Only read, as the system does with a sample's.
        Ok(self.0.as_ptr().cast_mut())
    }
}

/// One feed's stretch of the source's own timeline.
struct Part {
    feed: Arc<Feed>,
    /// Where on the source's timeline its 0 is.
    offset: Ticks,
}

struct State {
    parts: Vec<Part>,
    /// Which part each stream is at, by [`Stream`].
    at: [usize; 2],
    /// How much later than the picture the sound plays.
    delay: Ticks,
    /// The sound that is read, by its track's id.
    sound: Option<u32>,
}

/// A source made for the system's player.
pub struct Source {
    state: Arc<Mutex<State>>,
    item: MediaPlaybackItem,
    /// The sounds in the order the system lists them, by their place in the file.
    sounds: Vec<usize>,
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Source {
    /// A source that plays `feed`, its picture shown in Dolby Vision or not.
    pub fn new(feed: Arc<Feed>, dolby_vision: bool, delay: Ticks) -> Result<Source> {
        let (info, playing) = (feed.info(), feed.playing());
        let mut streams: Vec<IMediaStreamDescriptor> = Vec::new();
        let mut sounds = Vec::new();
        if let Some((id, video)) = &playing.video {
            let stream = VideoStreamDescriptor::Create(&formats::video(video, dolby_vision)?)?;
            streams.push(named(&stream, *id)?);
        }
        // The one that plays first: the system starts with it.
        let first = playing.audio.as_ref().map(|(id, _)| *id);
        let others = info.tracks.iter().filter(|(id, _)| Some(*id) != first);
        for (id, track) in info.tracks.iter().filter(|(id, _)| Some(*id) == first).chain(others) {
            let Track::Audio(audio) = track else { continue };
            let stream = AudioStreamDescriptor::Create(&formats::audio(audio)?)?;
            if let Some(language) = &audio.language {
                stream.SetLanguage(&language.as_str().into())?;
            }
            streams.push(named(&stream, *id)?);
            sounds.push(audio.ordinal);
        }
        let mut streams = streams.iter();
        let Some(one) = streams.next() else { return Err(windows::Win32::Foundation::E_INVALIDARG.into()) };
        let source = MediaStreamSource::CreateFromDescriptor(one)?;
        streams.try_for_each(|stream| source.AddStreamDescriptor(stream))?;
        if let Some(duration) = info.duration {
            source.SetDuration(span(duration))?;
        }
        source.SetCanSeek(feed.can_jump())?;
        source.SetIsLive(feed.is_live())?;
        source.SetBufferTime(GATHERED)?;
        let fastest = windows::Foundation::PropertyValue::CreateDouble(FASTEST)?;
        source.SetMaxSupportedPlaybackRate(&fastest.cast::<windows::Foundation::IReference<f64>>()?)?;
        let state =
            Arc::new(Mutex::new(State { parts: vec![Part { feed, offset: 0 }], at: [0, 0], delay, sound: first }));
        let picture = playing.video.map(|(id, _)| id);
        answer(&source, &state, picture)?;
        let item = MediaPlaybackItem::Create(&MediaSource::CreateFromMediaStreamSource(&source)?)?;
        Ok(Source { state, item, sounds })
    }

    pub fn item(&self) -> &MediaPlaybackItem {
        &self.item
    }

    /// Where the system lists the file's sound number `ordinal`.
    pub fn sound(&self, ordinal: usize) -> Option<usize> {
        self.sounds.iter().position(|o| *o == ordinal)
    }

    /// Which track's sound is read from here on.
    pub fn listen(&self, id: Option<u32>) {
        lock(&self.state).sound = id;
    }

    /// Plays the sound this much later than the picture, from the next jump on.
    pub fn delay(&self, by: Ticks) {
        lock(&self.state).delay = by;
    }
}

fn span(ticks: Ticks) -> TimeSpan {
    TimeSpan { Duration: ticks }
}

/// Gives a stream its track's id for a name, by which it is known when it is asked for.
fn named(stream: &impl Interface, id: u32) -> Result<IMediaStreamDescriptor> {
    let stream: IMediaStreamDescriptor = stream.cast()?;
    stream.SetName(&id.to_string().into())?;
    Ok(stream)
}

fn answer(source: &MediaStreamSource, state: &Arc<Mutex<State>>, picture: Option<u32>) -> Result<()> {
    let starting = state.clone();
    source.Starting(&TypedEventHandler::new(move |_, args: Ref<MediaStreamSourceStartingEventArgs>| {
        let request = args.ok()?.Request()?;
        let at = request.StartPosition().ok().and_then(|p| p.Value().ok()).map(|t| t.Duration);
        let mut state = lock(&starting);
        let part =
            at.map_or(state.at[0].max(state.at[1]), |at| state.parts.iter().rposition(|p| p.offset <= at).unwrap_or(0));
        state.at = [part, part];
        let (feed, offset) = (state.parts[part].feed.clone(), state.parts[part].offset);
        drop(state);
        let start = feed.starting(at.map(|at| at - offset));
        log::debug!("the player starts at {at:?}, from {start}");
        if at.is_some() {
            request.SetActualStartPosition(span(start + offset))?;
        }
        Ok(())
    }))?;
    let asked = state.clone();
    source.SampleRequested(&TypedEventHandler::new(
        move |_, args: Ref<MediaStreamSourceSampleRequestedEventArgs>| {
            let request = args.ok()?.Request()?;
            let id: Option<u32> = request.StreamDescriptor()?.Name()?.to_string().parse().ok();
            let stream = if id == picture { Stream::Video } else { Stream::Audio };
            // While another sound is switched to, the one before is still asked for.
            if stream == Stream::Audio && lock(&asked).sound != id {
                return Ok(());
            }
            ask(&asked, stream, request)
        },
    ))?;
    Ok(())
}

/// Answers one request, once the feed has what it is for.
fn ask(state: &Arc<Mutex<State>>, stream: Stream, request: MediaStreamSourceSampleRequest) -> Result<()> {
    let later = request.GetDeferral()?;
    let (feed, offset) = {
        let state = lock(state);
        let part = &state.parts[state.at[stream as usize]];
        (part.feed.clone(), part.offset)
    };
    let mine = state.clone();
    feed.ask(
        stream,
        Box::new(move |given| {
            let answered = match given {
                Given::Sample(held) => {
                    let delay = if stream == Stream::Audio { lock(&mine).delay } else { 0 };
                    sample(&held, offset + delay).and_then(|sample| request.SetSample(&sample))
                }
                Given::End => {
                    let mut state = lock(&mine);
                    if state.at[stream as usize] + 1 < state.parts.len() {
                        state.at[stream as usize] += 1;
                        drop(state);
                        ask(&mine, stream, request).ok();
                    }
                    // Nothing given says that the stream ended.
                    Ok(())
                }
            };
            if let Err(e) = answered.and_then(|()| later.Complete()) {
                log::debug!("a sample came too late: {e}");
            }
        }),
    );
    Ok(())
}

fn sample(held: &Held, offset: Ticks) -> Result<MediaStreamSample> {
    let bytes: IBuffer = Bytes(held.data.clone()).into();
    let sample = MediaStreamSample::CreateFromBuffer(&bytes, span(held.pts + offset))?;
    if let Some(duration) = held.duration {
        sample.SetDuration(span(duration))?;
    }
    if let Some(dts) = held.dts {
        sample.SetDecodeTimestamp(span(dts + offset))?;
    }
    sample.SetKeyFrame(held.keyframe)?;
    if held.discontinuity {
        sample.SetDiscontinuous(true)?;
    }
    Ok(sample)
}
