// SPDX-License-Identifier: AGPL-3.0-only
//! What a file says of itself at its start, read before ffprobe is asked
//! about it (`probe.rs`), to run ffprobe once where three runs would say no
//! more:
//!
//! - when it starts and how long it lasts, which tells where its last
//!   packets are looked for. It's only a guess: ffprobe's own answer says
//!   whether it was right;
//! - what its video's first frames, which ffprobe would decode, say beside
//!   the picture: HDR10's brightness, and that there are no closed captions,
//!   no HDR10+ and no Dolby Vision, all of which come in messages of their
//!   own between the pictures. For whatever isn't certain, and for what those
//!   captions, HDR10+ or Dolby Vision say, ffprobe decodes them.
//!
//! The first is read of Matroska and MP4, the second of those, MPEG-TS and
//! FLV; of AVI, only whether its first picture is enough to tell.
//!
//! Only a file's headers and its video's first packets are looked at, the
//! pictures in them passed over. Every size and count is the file's word
//! for it, and bounded.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use tokio::sync::Semaphore;

use crate::dovi::{NAL_DV_RPU, NAL_PREFIX_SEI, SEI_T35, SeiMessage, nal_type, sei_messages};
use crate::probe::PROBE_WAIT;
use crate::sets::{Sets, data_of};

/// How many of the video's first packets a probe has decoded.
pub const FIRST_PACKETS: usize = 12;
/// Longest a file is looked at: it takes milliseconds, a second or so more
/// where a disk has to start turning.
const LONGEST_LOOK: Duration = Duration::from_secs(10);
/// How much of a file's start tells its kind: two packets of MPEG-TS.
const HEAD: usize = 200;
/// How much is read at a time: what is looked at is small and far apart.
const READ: usize = 16 * 1024;
/// Most NAL units of a packet, and the largest message or parameter set.
const MAX_NALS: usize = 1_000;
const MAX_MESSAGE: u64 = 64 * 1024;
/// How much of a picture's NAL unit is read: the start of its header.
const PICTURE_HEAD: u64 = 32;
/// The same of the first picture, whose header is read in full: HEVC's says
/// where each row of its blocks starts.
const FIRST_HEAD: u64 = 1024;

/// What is known of a file before ffprobe is asked.
#[derive(Debug, Default)]
pub struct Opening {
    /// Whether it starts like an MP4 or MOV file.
    pub mp4: bool,
    pub tail: Option<Tail>,
    /// What its video's first frames say, decoded.
    pub first: Option<FirstFrames>,
    /// Whether its first packet is a picture that shows by itself whether its
    /// video has frames.
    pub picture_first: bool,
}

/// What ffprobe would show of a video's first frames.
#[derive(Debug, PartialEq)]
pub struct FirstFrames {
    /// The video's stream (`None` for the only video), and codec.
    pub stream: Option<i64>,
    pub codec: &'static str,
    /// Whether they have Dolby Vision's metadata, which isn't read here.
    pub dolby_vision: bool,
    /// The container says how bright the picture is, where they may not: they
    /// then show what it says.
    pub light_untold: bool,
    /// Whether the first has ten bits, or eight.
    pub ten_bits: bool,
    /// The frames, as ffprobe's JSON has them.
    pub json: String,
}

/// Where a file's last packets are looked for, as far as it says itself.
#[derive(Debug, PartialEq)]
pub struct Tail {
    /// From when on (ms), if ffprobe says it starts and lasts as it seems to.
    pub from_ms: i64,
    /// The keyframe of its video before that, from which they are read.
    pub keyframe_ms: i64,
    /// What ffprobe must say of its sounds once it has read them.
    pub sounds: Vec<Said>,
}

impl Tail {
    /// Where that is in a file that starts at `start_us` and lasts
    /// `duration_us`, each rounded as the probe rounds ffprobe's seconds.
    pub fn place(start_us: i64, duration_us: i64) -> Option<i64> {
        let ms = |us: i64| (us as f64 / 1000.0).round() as i64;
        (duration_us > 0).then(|| crate::probe::tail_from(ms(start_us), ms(duration_us)))
    }
}

/// What a container's reader finds of it.
pub struct Start {
    pub tail: Option<Tail>,
    pub first: Option<FirstPackets>,
}

/// A video's first packets, [`FIRST_PACKETS`] unless it has fewer.
pub struct FirstPackets {
    /// FFmpeg's index of the stream (`None` for the only video), and its name
    /// of the codec.
    pub stream: Option<i64>,
    pub codec: &'static str,
    /// The codec's configuration, as the container holds it.
    pub private: Vec<u8>,
    /// Where each packet is in the file.
    pub packets: Vec<Range<u64>>,
    /// Whether the container says how bright the picture is, itself.
    pub says_light: bool,
}

/// What ffprobe says of a sound whose every frame says so too. Its parser
/// takes the sound for what the last frame read says, which is another than
/// the first where a film goes from stereo to 5.1.
#[derive(Debug, PartialEq)]
pub struct Said {
    pub stream: i64,
    pub codec: &'static str,
    pub sample_rate: u32,
    /// The layout and channels, and the bitrate, where its parser says them.
    pub layout: Option<(&'static str, i64)>,
    pub bit_rate: Option<u32>,
}

impl Opening {
    /// Looks at the file at `path` with one of `permits`; an address is only
    /// told apart, each look at one being a request. Where that takes too
    /// long, as on a share that doesn't answer, nothing is known, and as
    /// little where others that do have all the permits: what they wait for
    /// holds up no file elsewhere.
    pub async fn of(path: &Path, permits: Arc<Semaphore>) -> anyhow::Result<Self> {
        let Ok(permit) = permits.try_acquire_owned() else { return Self::told_apart(path).await };
        let file = path.to_owned();
        // (Held by the look, which goes on when nobody waits for it.)
        let look = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            look(&file)
        });
        match tokio::time::timeout(LONGEST_LOOK, look).await {
            Ok(Ok(opening)) => Ok(opening),
            _ => Self::told_apart(path).await,
        }
    }

    /// Only whether the file at `path` starts like an MP4 or MOV file. Fails
    /// where a share takes longer to say than ffprobe may.
    pub async fn told_apart(path: &Path) -> anyhow::Result<Self> {
        let path = path.to_owned();
        let look = tokio::task::spawn_blocking(move || is_mp4(&path));
        let mp4 = tokio::time::timeout(PROBE_WAIT, look).await.context("reading the file timed out")?;
        Ok(Self { mp4: mp4.unwrap_or_default(), ..Self::default() })
    }
}

fn is_mp4(path: &Path) -> bool {
    let mut head = Vec::with_capacity(12);
    if let Ok(source) = crate::source::Source::open(path) {
        let _ = source.take(12).read_to_end(&mut head);
    }
    crate::mp4::sniff(&head)
}

fn look(path: &Path) -> Opening {
    if crate::source::is_remote(path) {
        return Opening { mp4: is_mp4(path), ..Opening::default() };
    }
    let Ok(file) = File::open(path) else { return Opening::default() };
    let len = file.metadata().map_or(0, |metadata| metadata.len());
    look_at(BufReader::with_capacity(READ, file), len)
}

fn look_at<R: Read + Seek>(mut file: R, len: u64) -> Opening {
    let mut opening = Opening::default();
    let mut head = Vec::with_capacity(HEAD);
    let _ = file.by_ref().take(HEAD as u64).read_to_end(&mut head);
    opening.mp4 = crate::mp4::sniff(&head);
    if file.rewind().is_err() {
        return opening;
    }
    if let Some(before) = crate::ts::sniff(&head) {
        opening.first = crate::ts::pictures(&mut file, before).and_then(|(codec, pictures)| {
            let told = whole_pictures_tell(&pictures, if codec == "h264" { H264 } else { HEVC })?;
            FirstFrames::of(None, codec, false, &told)
        });
    } else if head.starts_with(b"RIFF") {
        opening.picture_first = crate::avi::starts_with_a_picture(&mut file).is_some();
    } else if head.starts_with(b"FLV") {
        opening.first = crate::ts::flv_packets(&mut file).and_then(|first| first.tell(&mut file));
    } else {
        let start =
            if opening.mp4 { crate::mp4::opening(&mut file, len).ok() } else { crate::matroska::opening(&mut file) };
        let Some(start) = start else { return opening };
        opening.tail = start.tail;
        opening.first = start.first.and_then(|first| first.tell(&mut file));
    }
    opening
}

impl FirstFrames {
    fn of(stream: Option<i64>, codec: &'static str, says_light: bool, told: &Told) -> Option<Self> {
        Some(Self {
            stream,
            codec,
            dolby_vision: told.dolby_vision,
            light_untold: says_light && (told.mastering.is_none() || told.levels.is_none()),
            ten_bits: told.ten_bits?,
            json: told.json(),
        })
    }
}

impl FirstPackets {
    /// What the frames of these packets of `file` say, where that is certain.
    fn tell<R: Read + Seek>(&self, file: &mut R) -> Option<FirstFrames> {
        let told = pictures_tell(file, self, if self.codec == "h264" { H264 } else { HEVC })?;
        FirstFrames::of(self.stream, self.codec, self.says_light, &told)
    }
}

/// A file read forward in small parts, with what is between them passed
/// over, without losing what was read ahead.
pub(crate) struct Spot<R> {
    file: R,
    at: u64,
}

impl<R: Read + Seek> Spot<R> {
    /// `file`, which is `at` there.
    pub(crate) fn new(file: R, at: u64) -> Self {
        Self { file, at }
    }

    pub(crate) fn place(&self) -> u64 {
        self.at
    }

    pub(crate) fn go(&mut self, to: u64) -> Option<()> {
        let by = i64::try_from(i128::from(to) - i128::from(self.at)).ok()?;
        self.file.seek_relative(by).ok()?;
        self.at = to;
        Some(())
    }

    pub(crate) fn fill(&mut self, bytes: &mut [u8]) -> Option<()> {
        self.read_exact(bytes).ok()
    }

    pub(crate) fn next_bytes(&mut self, count: usize) -> Option<Vec<u8>> {
        let mut bytes = vec![0; count];
        self.fill(&mut bytes)?;
        Some(bytes)
    }

    /// Whether this is the file's end.
    pub(crate) fn ended(&mut self) -> bool {
        let here = self.at;
        self.len().is_some_and(|len| len == here)
    }

    fn len(&mut self) -> Option<u64> {
        let len = self.file.seek(SeekFrom::End(0)).ok()?;
        self.at = len;
        Some(len)
    }
}

impl<R: Read> Read for Spot<R> {
    fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
        let read = self.file.read(bytes)?;
        self.at += read as u64;
        Ok(read)
    }
}

// -------------------------------------------------------------------- sounds

/// How much ffprobe reads at most to learn what a file's streams are: bytes of
/// packets, and seconds of any one sound or video.
pub(crate) const ANALYZED: u64 = 5_000_000;
/// How many frames of a sound are in those seconds (5), and some more: each
/// lasts 32 ms or more in AC-3, 24 ms or more in MP3.
pub(crate) const ANALYZED_FRAMES: usize = 230;
pub(crate) const FRAME_MS: u64 = 23;
/// How long after the file one may start to be heard in them for certain.
pub(crate) const MAX_LATE_US: i64 = 3_000_000;

/// A codec whose parser says what a sound is by each of its frames.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Spoken {
    Ac3,
    Eac3,
    Mp3,
    Mp2,
}

/// Such a sound's frames, heard from the first on.
#[derive(Default)]
pub(crate) struct Sound {
    codec: Option<Spoken>,
    /// The sample rate its container says.
    rate: u32,
    said: Option<SoundFrame>,
    frames: usize,
    /// A frame said another thing, or nothing that is understood.
    unsure: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct SoundFrame {
    codec: Spoken,
    /// Of AC-3 and E-AC-3.
    size: usize,
    sample_rate: u32,
    layout: Option<(&'static str, i64)>,
    bit_rate: Option<u32>,
}

impl Sound {
    pub(crate) fn new(codec: Spoken, rate: u32) -> Self {
        Self { codec: Some(codec), rate, ..Self::default() }
    }

    /// Takes the sound's next packet: a frame, or those of E-AC-3 that are
    /// heard together.
    pub(crate) fn hear(&mut self, mut packet: &[u8]) {
        let first = self.frames == 0;
        self.frames += 1;
        while !self.unsure {
            let frame = match self.codec {
                Some(Spoken::Mp3 | Spoken::Mp2) => mpeg_frame(packet, packet.len()),
                _ => ac3_frame(packet),
            };
            let enhanced = self.codec == Some(Spoken::Eac3);
            let frame = frame.filter(|frame| {
                Some(frame.codec) == self.codec
                    && frame.sample_rate == self.rate
                    && frame.size <= packet.len()
                    && (enhanced || (frame.size == packet.len() && frame.layout.is_some()))
            });
            // FFmpeg passes over a frame of AC-3 whose checksum is wrong: the
            // first has to be one it takes.
            let checked = |frame: &SoundFrame| {
                matches!(frame.codec, Spoken::Mp3 | Spoken::Mp2) || crc16(&packet[2..frame.size]) == 0
            };
            let Some(frame) = frame.filter(|frame| !first || checked(frame)) else {
                self.unsure = true;
                return;
            };
            // Of E-AC-3, only the rate is taken from each frame.
            let said = self.said.get_or_insert(frame);
            self.unsure = !enhanced && (said.layout, said.bit_rate) != (frame.layout, frame.bit_rate);
            packet = &packet[frame.size..];
            if packet.is_empty() {
                return;
            }
        }
    }

    pub(crate) fn heard(&self) -> bool {
        self.frames > 0
    }

    /// Whether nothing more needs to be heard.
    pub(crate) fn enough(&self) -> bool {
        self.unsure || self.frames >= ANALYZED_FRAMES
    }

    /// What ffprobe must say of it, as the stream numbered so.
    pub(crate) fn said(&self, stream: usize) -> Option<Said> {
        let said = self.said.filter(|_| !self.unsure)?;
        let codec = match said.codec {
            Spoken::Ac3 => "ac3",
            Spoken::Eac3 => "eac3",
            Spoken::Mp3 => "mp3",
            Spoken::Mp2 => "mp2",
        };
        Some(Said {
            stream: stream as i64,
            codec,
            sample_rate: said.sample_rate,
            layout: said.layout,
            bit_rate: said.bit_rate,
        })
    }
}

/// The header of a packet of MPEG-1 or 2 Audio (ISO/IEC 11172-3), a frame of
/// layer II or III at a bitrate it says.
fn mpeg_frame(data: &[u8], size: usize) -> Option<SoundFrame> {
    let &[0xFF, b1, b2, b3, ..] = data else { return None };
    // MPEG-1 (3) or 2 (2); MPEG-2.5 and what is reserved are left out.
    let halved = match b1 >> 3 & 0x1F {
        0x1F => 0,
        0x1E => 1,
        _ => return None,
    };
    let codec = match b1 >> 1 & 3 {
        1 => Spoken::Mp3,
        2 => Spoken::Mp2,
        _ => return None,
    };
    let sample_rate = *[44_100, 48_000, 32_000].get(usize::from(b2 >> 2 & 3))? >> halved;
    let layout = if b3 >> 6 == 3 { ("mono", 1) } else { ("stereo", 2) };
    // The bitrate ffprobe says is the first frames', whatever the last say.
    (1..15).contains(&(b2 >> 4)).then_some(SoundFrame {
        codec,
        size,
        sample_rate,
        layout: Some(layout),
        bit_rate: None,
    })
}

/// The frame of AC-3 or E-AC-3 that `data` starts with, by its header (ETSI
/// TS 102 366). Only the ordinary: 6 blocks a frame, and AC-3 as it was first
/// defined.
fn ac3_frame(data: &[u8]) -> Option<SoundFrame> {
    let &[0x0B, 0x77, b2, b3, b4, b5, b6, ..] = data else { return None };
    let sample_rate = *[48_000, 44_100, 32_000].get(usize::from(b4 >> 6))?;
    match b5 >> 3 {
        0..=8 => {
            let code = b4 & 0x3F;
            let kbits = *[32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 576, 640]
                .get(usize::from(code >> 1))?;
            // 1536 samples' worth, in words of 16 bits; at 44.1 kHz, where
            // that isn't whole, some frames have one more.
            let words = kbits * 96_000 / sample_rate + if sample_rate == 44_100 { u32::from(code & 1) } else { 0 };
            // What comes before the bit for the low frequencies: how loud the
            // center and the surrounds are mixed, or how stereo is encoded.
            let (layout, lfe) = match b6 >> 5 {
                1 => (Some(("mono", 1)), b6 >> 4 & 1),
                2 => (Some(("stereo", 2)), b6 >> 2 & 1),
                7 => (Some(("5.0(side)", 5)), b6 & 1),
                _ => (None, 0),
            };
            let layout = match (layout, lfe) {
                (layout, 0) => layout,
                (Some((_, 5)), _) => Some(("5.1(side)", 6)),
                _ => None,
            };
            Some(SoundFrame {
                codec: Spoken::Ac3,
                size: words as usize * 2,
                sample_rate,
                layout,
                bit_rate: Some(kbits * 1000),
            })
        }
        11..=16 if b4 >> 4 & 3 == 3 && b2 >> 6 != 3 => {
            let size = (usize::from(b2 & 7) << 8 | usize::from(b3)) * 2 + 2;
            (size > 7).then_some(SoundFrame { codec: Spoken::Eac3, size, sample_rate, layout: None, bit_rate: None })
        }
        _ => None,
    }
}

/// The checksum of AC-3's frames (x^16 + x^15 + x^2 + 1), 0 over a whole one.
fn crc16(data: &[u8]) -> u16 {
    data.iter().fold(0, |crc, byte| {
        (0..8).fold(crc ^ u16::from(*byte) << 8, |crc, _| if crc & 0x8000 != 0 { crc << 1 ^ 0x8005 } else { crc << 1 })
    })
}

// ------------------------------------------------------------------ pictures

/// What a NAL unit is, for what its pictures' frames say.
#[derive(Debug, PartialEq)]
enum Nal {
    /// A picture others don't have to come before, or one they may.
    Keyframe,
    Picture,
    ParameterSet,
    Message,
    /// Dolby Vision's metadata.
    DolbyVision,
    /// Nothing a frame would say.
    Other,
}

/// How long the lengths before NAL units are, and the units a track's
/// configuration has.
type Configuration<'a> = (usize, Vec<&'a [u8]>);

/// How a codec's NAL units are told apart and read.
struct Codec {
    /// The length of a NAL unit's header.
    header: usize,
    kind: fn(&[u8]) -> Option<Nal>,
    /// The size of the NAL units' lengths and the parameter sets and
    /// messages in the container's configuration.
    configuration: fn(&[u8]) -> Option<Configuration>,
    /// Takes a parameter set.
    take: fn(&mut Sets, &[u8]) -> Option<()>,
    /// Whether FFmpeg starts a picture with a keyframe's first slice, and if
    /// so whether it has ten bits.
    starts: fn(&Sets, &[u8]) -> Option<bool>,
    /// What a slice after the first picture's first must be for FFmpeg not to
    /// drop that one: in the same packet, and in those after it.
    goes_on: fn(&[u8], bool) -> Option<()>,
}

/// The messages of HDR10: the display a film was mastered on, and how bright
/// it gets.
const SEI_MASTERING: u64 = 137;
const SEI_LEVELS: u64 = 144;

/// What the messages between a video's first pictures tell.
#[derive(Default)]
struct Told {
    /// Whether the first picture has ten bits, if FFmpeg starts it.
    ten_bits: Option<bool>,
    dolby_vision: bool,
    /// HDR10's, each as long as FFmpeg reads it.
    mastering: Option<[u8; 24]>,
    levels: Option<[u8; 4]>,
}

impl Told {
    /// Takes what the messages of a NAL unit, `data`, tell, `before` the first
    /// picture or after it. HDR10's hold until another says otherwise. `None`
    /// where one does, as frames would then differ, and for one registered
    /// with ITU-T T.35, which isn't read here.
    fn take(&mut self, data: &[u8], before: bool) -> Option<()> {
        let messages = sei_messages(data)?;
        if messages.iter().any(|message| message.kind == SEI_T35) {
            return None;
        }
        let light = |message: &&SeiMessage| matches!(message.kind, SEI_MASTERING | SEI_LEVELS);
        let count = messages.iter().filter(light).count();
        // FFmpeg stops at a message it can't read: one among others may not
        // be read.
        if count != 0 && count != messages.len() {
            return None;
        }
        for message in messages.iter().filter(light) {
            let said = data.get(message.payload.clone())?;
            if message.kind == SEI_MASTERING {
                hold(&mut self.mastering, *said.first_chunk()?, before)?;
            } else {
                hold(&mut self.levels, *said.first_chunk()?, before)?;
            }
        }
        Some(())
    }

    /// The frames that tell so, as ffprobe shows them: the first stands for
    /// all.
    fn json(&self) -> String {
        let mut side_data = Vec::new();
        if let Some(said) = &self.mastering {
            let nits = |at: usize| u32::from_be_bytes([said[at], said[at + 1], said[at + 2], said[at + 3]]);
            let (most, least) = (nits(16), nits(20));
            let mut mastering = serde_json::json!({ "side_data_type": "Mastering display metadata" });
            // FFmpeg keeps only a brightness that can be (Rec. ITU-T H.265).
            if (50_000..=100_000_000).contains(&most) && least <= 50_000 && least < most {
                mastering["max_luminance"] = format!("{most}/10000").into();
            }
            side_data.push(mastering);
        }
        if let Some([high, low, ..]) = self.levels {
            side_data.push(serde_json::json!({
                "side_data_type": "Content light level metadata",
                "max_content": u16::from_be_bytes([high, low]),
            }));
        }
        serde_json::json!({ "frames": [{ "side_data_list": side_data }] }).to_string()
    }
}

/// Holds what a message `said` unless another was `told`, or came too late to
/// be told of every frame.
fn hold<T: PartialEq>(told: &mut Option<T>, said: T, before: bool) -> Option<()> {
    match told {
        Some(told) => (*told == said).then_some(()),
        None if before => {
            *told = Some(said);
            Some(())
        }
        None => None,
    }
}

const H264: Codec = Codec {
    header: 1,
    // FFmpeg passes over one whose first bit is set.
    kind: |nal| match nal.first()? & 0x9F {
        1 => Some(Nal::Picture),
        5 => Some(Nal::Keyframe),
        6 => Some(Nal::Message),
        7 | 8 => Some(Nal::ParameterSet),
        // The access unit's start, filler.
        9 | 12 => Some(Nal::Other),
        // Partitions, more views or layers, a sequence's end, and what isn't
        // known.
        _ => None,
    },
    configuration: |avcc| {
        let (&[1, _, _, _, size, count], mut rest) = avcc.split_first_chunk()? else { return None };
        let mut sets = Vec::new();
        for _ in 0..count & 0x1F {
            sets.push(set_of(&mut rest)?);
        }
        let (count, mut rest) = rest.split_first()?;
        for _ in 0..*count {
            sets.push(set_of(&mut rest)?);
        }
        Some((usize::from(size & 3) + 1, sets))
    },
    take: Sets::take264,
    starts: Sets::starts264,
    goes_on: |nal, same_packet| if same_packet { Sets::goes_on264(nal) } else { Some(()) },
};

const HEVC: Codec = Codec {
    header: 2,
    kind: |nal| {
        // Another layer's (a second view, or an enhancement layer), or one
        // FFmpeg passes over.
        if nal.first()? & 0x81 != 0 || !(1..=7).contains(nal.get(1)?) {
            return None;
        }
        match nal_type(nal)? {
            0..=9 => Some(Nal::Picture),
            16..=21 => Some(Nal::Keyframe),
            32..=34 => Some(Nal::ParameterSet),
            // The access unit's start, filler.
            35 | 38 => Some(Nal::Other),
            NAL_PREFIX_SEI => Some(Nal::Message),
            // Those after a picture only check it.
            40 => Some(Nal::Other),
            NAL_DV_RPU => Some(Nal::DolbyVision),
            // Dolby Vision's second layer, a sequence's end, and what isn't
            // known.
            _ => None,
        }
    },
    configuration: |hvcc| {
        let (head, mut rest) = hvcc.split_first_chunk::<23>()?;
        if head[0] != 1 {
            return None;
        }
        let mut sets = Vec::new();
        for _ in 0..head[22] {
            let (&[_, high, low], after) = rest.split_first_chunk()?;
            rest = after;
            for _ in 0..u16::from_be_bytes([high, low]) {
                sets.push(set_of(&mut rest)?);
            }
        }
        Some((usize::from(head[21] & 3) + 1, sets))
    },
    take: Sets::take265,
    starts: Sets::starts265,
    // One that starts a sequence may say that those not shown yet won't be.
    goes_on: |nal, _| (!matches!(nal_type(nal)?, 16..=23) || nal.get(2)? & 0x40 == 0).then_some(()),
};

/// Takes a parameter set or message, its length before it, off `data`.
fn set_of<'a>(data: &mut &'a [u8]) -> Option<&'a [u8]> {
    let (&[high, low], rest) = data.split_first_chunk()?;
    let (set, rest) = rest.split_at_checked(usize::from(u16::from_be_bytes([high, low])))?;
    *data = rest;
    Some(set)
}

/// What the frames of a video's first packets tell, where that is certain:
/// none has a message registered with ITU-T T.35 (closed captions, HDR10+),
/// and the first is a keyframe FFmpeg gives a frame for whatever is wrong in
/// the picture itself (`sets.rs`), so that there are frames to say so.
struct Telling {
    codec: Codec,
    sets: Sets,
    told: Told,
}

impl Telling {
    fn new(codec: Codec) -> Self {
        Self { codec, sets: Sets::default(), told: Told::default() }
    }

    /// Takes the next NAL unit, of the `first` packet or a later one: whole if
    /// it is a parameter set or message, else its start.
    fn take(&mut self, nal: &[u8], first: bool) -> Option<()> {
        let started = self.told.ten_bits.is_some();
        match (self.codec.kind)(nal).filter(|_| nal.len() > self.codec.header)? {
            // Another later would have FFmpeg start over.
            Nal::ParameterSet if started => self.sets.has(nal).then_some(())?,
            Nal::ParameterSet => (self.codec.take)(&mut self.sets, nal)?,
            Nal::Message => self.told.take(&data_of(nal, self.codec.header)?, !started)?,
            Nal::DolbyVision => self.told.dolby_vision = true,
            Nal::Keyframe if !started => self.told.ten_bits = Some((self.codec.starts)(&self.sets, nal)?),
            Nal::Keyframe | Nal::Picture if started => (self.codec.goes_on)(nal, first)?,
            Nal::Keyframe | Nal::Picture => return None,
            Nal::Other => {}
        }
        Some(())
    }

    fn told(self) -> Option<Told> {
        self.told.ten_bits.is_some().then_some(self.told)
    }
}

/// What the packets of a file whose NAL units have their length before them
/// tell.
fn pictures_tell(file: &mut (impl Read + Seek), first: &FirstPackets, codec: Codec) -> Option<Told> {
    let (size, configured) = (codec.configuration)(&first.private)?;
    let (kind, mut telling) = (codec.kind, Telling::new(codec));
    for set in configured {
        if !matches!(kind(set)?, Nal::ParameterSet | Nal::Message | Nal::Other) {
            return None;
        }
        telling.take(set, true)?;
    }
    let mut file = Spot::new(file, 0);
    let end = file.len()?;
    for (place, packet) in first.packets.iter().enumerate() {
        if packet.end > end {
            return None;
        }
        file.go(packet.start)?;
        // Every byte of it is a NAL unit's.
        for count in 0.. {
            if count == MAX_NALS {
                return None;
            }
            let mut length = [0; 4];
            file.fill(&mut length[4 - size..])?;
            let length = u64::from(u32::from_be_bytes(length));
            let after = file.place().checked_add(length).filter(|after| *after <= packet.end)?;
            let head = if telling.told.ten_bits.is_none() { FIRST_HEAD } else { PICTURE_HEAD };
            let mut nal = file.next_bytes(length.min(head) as usize)?;
            if matches!(kind(&nal)?, Nal::ParameterSet | Nal::Message) {
                if length > MAX_MESSAGE {
                    return None;
                }
                nal.extend(file.next_bytes(length as usize - nal.len())?);
            }
            telling.take(&nal, place == 0)?;
            file.go(after)?;
            if after == packet.end {
                break;
            }
        }
        // The first packet has the first picture.
        telling.told.ten_bits?;
    }
    telling.told()
}

/// What pictures with start codes between their NAL units tell, each as the
/// container has it. FFmpeg puts such a stream together and takes it apart
/// again at each picture's start: here every one has to be one of its own, so
/// that the packets it shows are these.
fn whole_pictures_tell(pictures: &[Vec<u8>], codec: Codec) -> Option<Told> {
    let avc = codec.header == 1;
    let (kind, mut telling) = (codec.kind, Telling::new(codec));
    for (place, picture) in pictures.iter().enumerate() {
        let mut begun = false;
        for (count, nal) in units(picture)?.into_iter().enumerate() {
            let is = if avc { nal.first()? & 0x1F } else { nal_type(nal)? };
            let picture = match kind(nal)? {
                Nal::Keyframe | Nal::Picture => true,
                // What can come after a slice of the picture: filler, and
                // HEVC's checksums and Dolby Vision's metadata.
                _ if begun && !matches!((avc, is), (true, 12) | (false, 38 | 40 | NAL_DV_RPU)) => return None,
                _ => false,
            };
            // A delimiter starts each, and only there.
            if count == MAX_NALS || (count == 0) != (is == if avc { 9 } else { 35 }) {
                return None;
            }
            if picture {
                let head = &nal[..nal.len().min(PICTURE_HEAD as usize)];
                let first = if avc { Sets::goes_on264(head).is_none() } else { nal.get(2)? & 0x80 != 0 };
                if first == begun {
                    return None;
                }
                begun = true;
            }
            let whole = matches!(kind(nal)?, Nal::ParameterSet | Nal::Message);
            telling.take(if whole { nal } else { &nal[..nal.len().min(FIRST_HEAD as usize)] }, place == 0)?;
        }
        if !begun {
            return None;
        }
    }
    telling.told()
}

/// The NAL units of `stream`, which starts with a start code.
fn units(stream: &[u8]) -> Option<Vec<&[u8]>> {
    // Where each start code is, and nothing else with two zeros before a one.
    let (mut starts, mut at) = (Vec::new(), 0);
    while let Some(&[first, second, third]) = stream.get(at..at + 3) {
        if third == 1 && first == 0 && second == 0 {
            starts.push(at);
        }
        at += if third > 0 { 3 } else { 1 };
    }
    if stream[..*starts.first()?].iter().any(|byte| *byte != 0) {
        return None;
    }
    starts.push(stream.len());
    let unit = |ends: &[usize]| {
        let unit = &stream[ends[0] + 3..ends[1]];
        Some(&unit[..unit.iter().rposition(|byte| *byte != 0)? + 1])
    };
    starts.windows(2).map(unit).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::fuzz::{self, Bytes};

    /// An AC-3 frame: stereo at 192 kbit/s or 5.1 at 448, its checksum right.
    pub fn ac3(surround: bool) -> Vec<u8> {
        let (code, mode, size) = if surround { (30, 0b1110_0001, 1792) } else { (20, 0b0100_0000, 768) };
        let mut frame = vec![0x0B, 0x77, 0, 0, code, 8 << 3, mode];
        frame.resize(size - 2, 0x55);
        let sum = crc16(&frame[2..]);
        frame.extend(sum.to_be_bytes());
        frame
    }

    fn eac3(size: usize, rate: u8) -> Vec<u8> {
        let words = (size / 2 - 1) as u16;
        let mut frame = vec![0x0B, 0x77, (words >> 8) as u8, words as u8, rate << 6 | 0x3F, 16 << 3, 0];
        frame.resize(size - 2, 0x55);
        let sum = crc16(&frame[2..]);
        frame.extend(sum.to_be_bytes());
        frame
    }

    fn heard(codec: Spoken, rate: u32, packets: &[Vec<u8>]) -> Option<Said> {
        let mut sound = Sound::new(codec, rate);
        packets.iter().for_each(|packet| sound.hear(packet));
        sound.said(1)
    }

    #[test]
    fn a_sound_is_what_all_its_frames_say() {
        let said = |codec, layout, bit_rate| Some(Said { stream: 1, codec, sample_rate: 48_000, layout, bit_rate });
        let (stereo, surround) = (Some(("stereo", 2)), Some(("5.1(side)", 6)));
        assert_eq!(heard(Spoken::Ac3, 48_000, &[ac3(false), ac3(false)]), said("ac3", stereo, Some(192_000)));
        assert_eq!(heard(Spoken::Ac3, 48_000, &[ac3(true), ac3(true)]), said("ac3", surround, Some(448_000)));
        // Of E-AC-3, whose channels its decoder says, the rate; frames heard
        // together come in one packet.
        let together = [eac3(768, 0), eac3(512, 0)].concat();
        assert_eq!(heard(Spoken::Eac3, 48_000, &[eac3(768, 0), together]), said("eac3", None, None));
        let mp3 = |mode: u8| vec![0xFF, 0xFB, 0x94, mode, 0, 0];
        assert_eq!(heard(Spoken::Mp3, 48_000, &[mp3(0x40), mp3(0)]), said("mp3", stereo, None));

        // A change, another rate than the container's, and what isn't read.
        let damaged = [ac3(false)[..700].to_vec(), vec![1; 68]].concat();
        for packets in [vec![ac3(false), ac3(true)], vec![damaged], vec![vec![]], vec![vec![0; 768]], vec![]] {
            assert_eq!(heard(Spoken::Ac3, 48_000, &packets), None);
        }
        assert_eq!(heard(Spoken::Ac3, 44_100, &[ac3(false)]), None);
        assert_eq!(heard(Spoken::Ac3, 48_000, &[[ac3(false), ac3(false)].concat()]), None, "two frames in one");
        assert_eq!(heard(Spoken::Eac3, 48_000, &[eac3(768, 0), eac3(768, 1)]), None);
        assert_eq!(heard(Spoken::Eac3, 48_000, &[ac3(false)]), None);
        assert_eq!(heard(Spoken::Mp3, 48_000, &[mp3(0), mp3(0xC0)]), None, "mono later");
    }

    // x264's and x265's, of a film 160 by 96.
    const SPS: &[u8] = b"\x67\x64\0\x09\xac\xd9\x42\x8d\xb0\x11\0\0\x03\0\x01\0\0\x03\0\x30\x0f\x12\x25\x96";
    const PPS: &[u8] = b"\x68\xeb\xec\xb2\x2c";
    const IDR: &[u8] = b"\x65\x88\x84\0\x25\xff\xd9\xfb\xba\x8c";
    const SLICE: &[u8] = b"\x41\x9a\x24\x6c\x42\x5f\xdc\x19";
    const CAPTIONS: &[u8] = &[6, 4, 5, 0xB5, 0, 0x31, b'G', b'A', 0x80];

    const VPS_265: &[u8] = b"\x40\x01\x0c\x01\xff\xff\x02\x20\0\0\x03\0\x90\0\0\x03\0\0\x03\0\x1e\x95\x98\x09";
    const SPS_265: &[u8] =
        b"\x42\x01\x01\x02\x20\0\0\x03\0\x90\0\0\x03\0\0\x03\0\x1e\xa0\x14\x20\x61\x36\x59\x59\xa4\x93\
        \x2b\xc0\x5a\x84\x88\x04\x82\0\0\x03\0\x02\0\0\x03\0\x30\x10";
    const PPS_265: &[u8] = b"\x44\x01\xc1\x72\xb4\x62\x40";
    const IDR_265: &[u8] = b"\x28\x01\xaf\x0b\x50\xb9\x4b\xcf\xf4\x9f";
    const SLICE_265: &[u8] = b"\x02\x01\xd0\x21\x49\xe1\x0c\x60";
    const RPU: &[u8] = &[0x7C, 1, 0x19, 8];

    fn hevc_levels(most: u16) -> Vec<u8> {
        let message = [&[144, 4][..], &most.to_be_bytes(), &[1, 0, 0x80]].concat();
        [&[0x4E, 1][..], &crate::dovi::escape(&message)].concat()
    }

    fn hevc_mastering(most: u32) -> Vec<u8> {
        let message = [&[137, 24][..], &[7; 16], &most.to_be_bytes(), &[0, 0, 0, 1], &[0x80]].concat();
        [&[0x4E, 1][..], &crate::dovi::escape(&message)].concat()
    }

    fn avcc(sps: &[u8], pps: &[u8]) -> Vec<u8> {
        let set = |set: &[u8]| [&(set.len() as u16).to_be_bytes()[..], set].concat();
        [&[1, 66, 0, 30, 0xFF, 0xE1][..], &set(sps), &[1], &set(pps)].concat()
    }

    fn hvcc(sets: &[&[u8]]) -> Vec<u8> {
        let mut hvcc = vec![1; 21];
        hvcc.extend([0xFF, sets.len() as u8]);
        for set in sets {
            hvcc.extend([set[0] >> 1, 0, 1]);
            hvcc.extend((set.len() as u16).to_be_bytes());
            hvcc.extend(*set);
        }
        hvcc
    }

    /// An H.264 track's configuration, and a packet of it.
    pub fn avc_configuration() -> Vec<u8> {
        avcc(SPS, PPS)
    }

    pub fn avc_packet(keyframe: bool) -> Vec<u8> {
        let slice = if keyframe { IDR } else { SLICE };
        [&(slice.len() as u32).to_be_bytes()[..], slice].concat()
    }

    /// The same with start codes, after its configuration and a delimiter.
    pub fn avc_picture(keyframe: bool) -> Vec<u8> {
        let sets: &[&[u8]] = if keyframe { &[&[9, 0xF0], SPS, PPS, IDR] } else { &[&[9, 0xF0], SLICE] };
        sets.iter().flat_map(|nal| [&[0, 0, 0, 1], *nal].concat()).collect()
    }

    /// What packets of these units, each after its length, tell.
    fn told(codec: &'static str, private: Vec<u8>, packets: &[&[&[u8]]]) -> Option<FirstFrames> {
        let (mut file, mut places) = (vec![0; 9], Vec::new());
        for units in packets {
            let start = file.len() as u64;
            for unit in *units {
                if matches!(codec, "h264" | "hevc") {
                    file.extend((unit.len() as u32).to_be_bytes());
                }
                file.extend(*unit);
            }
            places.push(start..file.len() as u64);
        }
        let first = FirstPackets { stream: Some(0), codec, private, packets: places, says_light: false };
        first.tell(&mut Cursor::new(file))
    }

    #[test]
    fn pictures_without_captions_say_so() {
        let avc = |packets: &[&[&[u8]]]| told("h264", avcc(SPS, PPS), packets);
        let nothing = avc(&[&[IDR], &[SLICE]]).unwrap();
        assert_eq!((nothing.codec, nothing.dolby_vision, nothing.light_untold), ("h264", false, false));
        assert_eq!(crate::probe::captions_in_frames(nothing.json.as_bytes()), Some(false));
        assert!(avc(&[&[&[9, 0xF0], SPS, PPS, &[6, 5, 2, 1, 2, 0x80], IDR], &[SLICE]]).is_some());

        assert!(avc(&[&[CAPTIONS, IDR]]).is_none());
        assert!(avc(&[&[IDR], &[CAPTIONS, SLICE]]).is_none());
        assert!(avc(&[&[SLICE], &[IDR]]).is_none(), "the first isn't a keyframe");
        assert!(avc(&[&[&[9, 0xF0]], &[IDR]]).is_none(), "the first has no picture");
        assert!(avc(&[&[IDR, &[0x6F, 1, 2]]]).is_none(), "another view");
        assert!(avc(&[&[IDR, &[]]]).is_none(), "an empty unit");
        assert!(told("h264", avcc(SPS, &[0x68, 0b1010_1000]), &[&[IDR]]).is_none(), "another sequence's");
        assert!(told("h264", avcc(SPS, &[0x68, 0b1100_0101]), &[&[IDR]]).is_none(), "slices in groups");
        assert!(told("h264", vec![], &[&[IDR]]).is_none());
        assert!(avc(&[]).is_none());
    }

    #[test]
    fn hdr10_is_told_by_its_messages() {
        use crate::probe::{hdr10_metadata_in_frames, hdr10_peak_in_frames, hdr10plus_in_frames};
        let sets = || hvcc(&[VPS_265, SPS_265, PPS_265]);
        let light = |packets: &[&[&[u8]]], private| {
            let json = told("hevc", private, packets)?.json;
            assert_eq!(hdr10plus_in_frames(json.as_bytes()), Some(false));
            Some((hdr10_metadata_in_frames(json.as_bytes())?, hdr10_peak_in_frames(json.as_bytes())))
        };
        let (mastering, levels) = (&hevc_mastering(40_000_000)[..], &hevc_levels(1200)[..]);
        assert_eq!(light(&[&[IDR_265], &[SLICE_265]], sets()), Some((false, None)));
        assert_eq!(light(&[&[mastering, levels, IDR_265]], sets()), Some((true, Some(1200))));
        assert_eq!(light(&[&[mastering, IDR_265]], sets()), Some((true, Some(4000))));
        assert_eq!(light(&[&[mastering, &hevc_levels(0), IDR_265]], sets()), Some((true, Some(4000))));
        assert_eq!(light(&[&[&hevc_mastering(4), IDR_265]], sets()), Some((true, None)), "darker than can be");
        // The track's configuration has them too, and they may come again.
        let configured = hvcc(&[VPS_265, SPS_265, PPS_265, mastering]);
        assert_eq!(light(&[&[IDR_265], &[mastering, SLICE_265]], configured), Some((true, Some(4000))));
        // Others later, or only later: frames say one thing and another.
        assert_eq!(light(&[&[levels, IDR_265], &[&hevc_levels(7), SLICE_265]], sets()), None);
        assert_eq!(light(&[&[IDR_265], &[levels, SLICE_265]], sets()), None);
        assert_eq!(light(&[&[levels, &hevc_levels(7), IDR_265]], sets()), None);
        // Cut short, or after a message that may stop FFmpeg.
        assert_eq!(light(&[&[&[0x4E, 1, 137, 4, 1, 2, 3, 4, 0x80], IDR_265]], sets()), None);
        assert_eq!(light(&[&[&[&[0x4E, 1, 5, 1, 9], &levels[2..]].concat(), IDR_265]], sets()), None);

        let rpu = |packets: &[&[&[u8]]]| told("hevc", sets(), packets).map(|told| told.dolby_vision);
        assert_eq!(rpu(&[&[IDR_265, RPU]]), Some(true));
        assert_eq!(rpu(&[&[IDR_265]]), Some(false));
        assert_eq!(rpu(&[&[IDR_265, &[0x7E, 1, 1]]]), None, "its second layer");
    }

    #[test]
    fn a_frame_is_certain_only_where_the_first_picture_starts() {
        let ten_bits = |told: Option<FirstFrames>| told.map(|told| told.ten_bits);
        let avc = |sps: &[u8], pps: &[u8], idr: &[u8]| ten_bits(told("h264", avcc(sps, pps), &[&[idr]]));
        assert_eq!(avc(SPS, PPS, IDR), Some(false));
        // Cut in its header, or where its slice has nothing else.
        assert_eq!(avc(SPS, PPS, &IDR[..4]), None);
        let hevc =
            |vps: &[u8], sps: &[u8], pps: &[u8], idr: &[u8]| ten_bits(told("hevc", hvcc(&[vps, sps, pps]), &[&[idr]]));
        assert_eq!(hevc(VPS_265, SPS_265, PPS_265, IDR_265), Some(true));
        assert_eq!(hevc(VPS_265, SPS_265, PPS_265, &IDR_265[..4]), None);
        // A parameter set that ends early or late was damaged.
        let longer = |set: &[u8]| [set, &[0x80]].concat();
        for (sps, pps) in [(&SPS[..23], PPS), (SPS, &PPS[..3]), (&longer(SPS)[..], PPS), (SPS, &longer(PPS))] {
            assert_eq!(avc(sps, pps, IDR), None);
        }
        for sets in [[&longer(VPS_265)[..], SPS_265, PPS_265], [VPS_265, &longer(SPS_265), PPS_265]] {
            assert_eq!(hevc(sets[0], sets[1], sets[2], IDR_265), None);
        }
        assert_eq!(hevc(VPS_265, SPS_265, &longer(PPS_265), IDR_265), None);
        // Another later has FFmpeg start over, as may a keyframe of HEVC's.
        let avc = |later: &[u8]| told("h264", avcc(SPS, PPS), &[&[IDR], &[later, SLICE]]).is_some();
        assert!(avc(SPS) && !avc(&longer(SPS)));
        let hevc = |later: &[u8]| told("hevc", hvcc(&[VPS_265, SPS_265, PPS_265]), &[&[IDR_265], &[later]]).is_some();
        assert!(hevc(IDR_265) && !hevc(b"\x28\x01\xef\x0b"));
    }

    #[test]
    fn pictures_with_start_codes_are_told_apart() {
        let stream = |nals: &[&[u8]]| nals.iter().flat_map(|nal| [&[0, 0, 1], *nal].concat()).collect::<Vec<u8>>();
        let (start, later) = (&[9, 0xF0][..], stream(&[&[9, 0xF0], SLICE]));
        let tell = |first: &[&[u8]], later: &[u8]| whole_pictures_tell(&[stream(first), later.to_vec()], H264);
        assert_eq!(tell(&[start, SPS, PPS, IDR], &later).unwrap().ten_bits, Some(false));
        assert!(tell(&[start, SPS, PPS, IDR, &[12, 0xFF, 0x80]], &later).is_some(), "filler");
        assert!(tell(&[start, SPS, PPS, IDR, IDR], &later).is_none(), "two pictures in one");
        assert!(tell(&[start, SPS, PPS, IDR, PPS], &later).is_none(), "the next one's");
        assert!(tell(&[SPS, PPS, IDR], &later).is_none(), "no delimiter");
        assert!(tell(&[start, SPS, PPS, IDR], &later[5..]).is_none());
        assert!(tell(&[start, SPS, PPS, IDR], &[&[1], &later[..]].concat()).is_none(), "not a start code");
        assert!(tell(&[start, SPS, PPS, IDR], &stream(&[start, CAPTIONS, SLICE])).is_none());
        assert!(tell(&[start, SPS, PPS, IDR], &[]).is_none());
        assert_eq!(units(&[0, 0, 0, 1, 7, 0, 0, 1, 8, 0, 0]), Some(vec![&[7][..], &[8]]));
        assert_eq!(units(&[0, 0, 1, 0, 0, 1, 8]), None, "an empty one");
    }

    #[tokio::test]
    async fn a_file_that_doesnt_answer_is_only_told_apart() {
        let dir = tempfile::tempdir().unwrap();
        let film = dir.path().join("film.mp4");
        std::fs::write(&film, crate::mp4::tests::opening_file()).unwrap();
        let permits = Arc::new(Semaphore::new(1));
        assert!(Opening::of(&film, permits.clone()).await.unwrap().tail.is_some());
        // Others that hang hold every permit.
        let _hung = permits.clone().acquire_owned().await.unwrap();
        tokio::time::pause();
        let started = tokio::time::Instant::now();
        let opening = Opening::of(&film, permits).await.unwrap();
        assert!(started.elapsed() < Duration::from_secs(1), "it waited for them: {:?}", started.elapsed());
        assert!(opening.mp4 && opening.tail.is_none() && opening.first.is_none());
    }

    /// Files of every kind read, damaged: nothing panics, hangs or takes
    /// memory without bound.
    #[test]
    fn any_file_is_looked_at() {
        let seeds = [
            crate::matroska::tests::opening_file(),
            crate::mp4::tests::opening_file(),
            crate::ts::tests::film(0, &[(0x1B, 0x100)]),
            crate::ts::tests::film(4, &[(0x1B, 0x100)]),
            crate::ts::tests::flv_film(),
            crate::avi::tests::film(),
        ];
        for (n, seed) in seeds.iter().enumerate() {
            let opening = look_at(Cursor::new(seed), seed.len() as u64);
            let known = (opening.tail.is_some(), opening.first.is_some(), opening.picture_first);
            assert_eq!(known, (n < 2, n < 5, n == 5), "{opening:?}");
        }
        let input = move |rng: &mut fuzz::Rng| {
            let seed = &seeds[rng.below(seeds.len())];
            Bytes(if rng.one_in(8) { rng.bytes(2048) } else { rng.mutate(seed) })
        };
        let limit = |file: &Bytes| (16 << 20) + 64 * file.0.len();
        fuzz::check("files looked at before a probe", 2000, input, limit, |file| {
            look_at(Cursor::new(&file.0), file.0.len() as u64);
        });
    }
}
