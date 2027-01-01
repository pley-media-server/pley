// SPDX-License-Identifier: AGPL-3.0-only
//! Reading what a probe says of a file ([`MediaInfo`]) without running
//! ffprobe, which takes a hundred times as long: most of a library's files
//! are written by a few programs in a few ways, whose headers say it all.
//!
//! What it says is what ffprobe's runs would have said ([`crate::probe`]),
//! to the last digit. So it follows FFmpeg's ways where they aren't the
//! format's (what wins where a container and its codec differ, how times are
//! rounded, which packets are looked at), and it is [`Unsure`] of whatever
//! it doesn't know FFmpeg's answer to for certain: a codec or a profile it
//! doesn't read, an element out of place, a track that starts late, damage.
//! ffprobe then answers, as it does for every other file. Being unsure is
//! always right, and only costs time.
//!
//! A container's reader ([`mkv`]) finds the tracks and their packets; what a
//! codec's own data says is read apart from that, for every container.

mod aac;
mod ac3;
mod bits;
mod h264;
mod hevc;
mod layout;
mod mkv;
mod nal;

use std::collections::{HashMap, HashSet};
use std::path::Path;

use pley_transcoder_api::{Capabilities, MediaInfo};
use serde_json::{Value, json};

use crate::probe::{RawOutput, RawStream};
use crate::source::{Source, is_remote};
use bits::Window;
use nal::{Colors, Messages, UNSPECIFIED};

/// The versions of FFmpeg whose ffprobe says what is read here: one answers
/// another way now and then (a profile's name, a track's end), so others are
/// asked themselves. A new one is added once `says_the_same_both_ways` finds
/// no difference with it over the files of every kind in
/// [`crate::probe`]'s tests, and over a real library. Pley's own builds of a
/// version (`9.1-pley`) say the same as FFmpeg's.
const KNOWN_VERSIONS: [&str; 1] = ["9.1"];

/// Why a file is left to ffprobe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unsure(pub &'static str);

pub type Sure<T> = Result<T, Unsure>;

/// Whether the ffprobe of `caps` says what is read here.
pub fn follows(caps: &Capabilities) -> bool {
    let version = caps.ffprobe_version.as_deref().unwrap_or_default();
    KNOWN_VERSIONS.contains(&version.strip_suffix("-pley").unwrap_or(version))
}

/// A file that is read here.
pub struct Reader {
    file: mkv::Mkv,
}

impl Reader {
    /// Opens `path` and reads what its headers and its first packets say, as
    /// ffprobe would print it.
    pub fn open(path: &Path) -> Sure<(Self, RawOutput)> {
        if is_remote(path) {
            return Err(Unsure("an address"));
        }
        let source = Source::open(path).map_err(|_| Unsure("it doesn't open"))?;
        let window = Window::new(source, mkv::MOST_READ).ok_or(Unsure("it has no length"))?;
        let mut file = mkv::Mkv::open(window)?;
        let said = file.streams()?;
        Ok((Self { file }, said))
    }

    /// What its first video frames carry, as ffprobe shows it
    /// (`FRAME_ENTRIES`).
    pub fn first_frames(&mut self) -> Sure<String> {
        self.file.first_frames()
    }

    /// When the last packet of each stream ends, as
    /// [`crate::probe::Prober`] has it.
    pub fn last_packets(&mut self, start: i64, from: i64, part: bool) -> Sure<HashMap<i64, i64>> {
        self.file.last_packets(start, from, part)
    }
}

/// What a container says of a video track.
#[derive(Clone, Debug)]
struct Shown {
    width: u64,
    height: u64,
    /// The pixels' shape.
    shape: Option<(u64, u64)>,
    colors: Colors,
    full_range: bool,
    /// Whether it says that the video is in whole frames.
    progressive: bool,
    /// The mastering display's metadata, and its peak (cd/m²) in it.
    mastering: Option<Option<u32>>,
    /// The content's brightest pixel.
    light: Option<u32>,
    /// Dolby Vision's profile, level and compatibility.
    dovi: Option<[u8; 3]>,
}

/// A video track's own private data.
enum Video {
    H264(h264::Config),
    Hevc(hevc::Config),
}

/// How many of a video's first packets are looked at for what only its
/// frames say, as the probe has ffprobe do.
const FIRST_PACKETS: usize = 12;
/// Most units in a packet, and most bytes of one that carries messages.
const MOST_UNITS: usize = 4096;
const MOST_MESSAGE: usize = 64 * 1024;

impl Video {
    fn read(codec: &str, private: &[u8]) -> Sure<Self> {
        match codec {
            "h264" => h264::Config::read(private).map(Video::H264),
            "hevc" => hevc::Config::read(private).map(Video::Hevc),
            _ => return Err(Unsure("a video codec that isn't read")),
        }
        .ok_or(Unsure("a video's private data"))
    }

    fn length_size(&self) -> usize {
        match self {
            Video::H264(config) => config.length_size,
            Video::Hevc(config) => config.length_size,
        }
    }

    /// How many packets may come before one shown after them.
    fn reorder(&self) -> Sure<u64> {
        match self {
            Video::H264(config) => config.sequence.reorder.ok_or(Unsure("H.264 that doesn't say if it reorders")),
            Video::Hevc(config) => Ok(config.sequence.reorder),
        }
    }

    /// The stream as ffprobe prints it, all but what the container says of it.
    fn stream(&self, shown: &Shown) -> Sure<RawStream> {
        // (HEVC's own word for it isn't asked for.)
        let progressive = shown.progressive || matches!(self, Video::H264(_));
        let (codec, profile, level, pixels, (width, height), shape, own) = match self {
            Video::H264(config) => {
                let sequence = &config.sequence;
                if !sequence.progressive {
                    return Err(Unsure("interlaced H.264"));
                }
                let pixels = config.pixels(shown.full_range).ok_or(Unsure("H.264's pixel format"))?;
                let size = config.size(shown.width, shown.height);
                let profile = Some(sequence.profile);
                ("h264", profile, sequence.level, pixels, size, sequence.usability.shape, config.colors())
            }
            Video::Hevc(config) => {
                let sequence = &config.sequence;
                let size = (sequence.width, sequence.height);
                if size != (shown.width, shown.height) {
                    return Err(Unsure("a size that isn't the container's"));
                }
                let (shape, colors) = (sequence.usability.shape, config.colors());
                ("hevc", sequence.profile, sequence.level, sequence.pixels, size, shape, colors)
            }
        };
        let colors = shown.colors.or(own);
        let unnamed = Unsure("colors without a name");
        let (across, down) = shown.shape.filter(|(across, _)| *across > 0).unwrap_or(shape);
        let (across, down) = reduce(across, down, i32::MAX as u64);
        Ok(RawStream {
            codec_type: Some("video".into()),
            codec_name: Some(codec.into()),
            profile: profile.map(str::to_owned),
            width: Some(width as i64),
            height: Some(height as i64),
            pix_fmt: Some(pixels.to_owned()),
            sample_aspect_ratio: (across > 0).then(|| format!("{across}:{down}")),
            level: Some(level),
            field_order: progressive.then(|| "progressive".into()),
            has_b_frames: Some(self.reorder()? as i64),
            color_transfer: said(colors.transfer, nal::transfer_name(colors.transfer).ok_or(unnamed)?),
            color_primaries: said(colors.primaries, nal::primaries_name(colors.primaries).ok_or(unnamed)?),
            color_space: said(colors.matrix, nal::matrix_name(colors.matrix).ok_or(unnamed)?),
            side_data_list: shown
                .dovi
                .map(|[profile, level, compatibility]| {
                    json!({
                        "side_data_type": "DOVI configuration record",
                        "dv_profile": profile,
                        "dv_level": level,
                        "dv_bl_signal_compatibility_id": compatibility,
                    })
                })
                .into_iter()
                .collect(),
            ..Default::default()
        })
    }

    /// The units of the packet at `at`, where in the file they are.
    fn units(&self, window: &mut Window, (at, size): (u64, u64)) -> Sure<Vec<(u64, u64)>> {
        let (mut at, end) = (at, at + size);
        let length_size = self.length_size();
        let mut units = Vec::new();
        while at < end {
            let length = window.bytes(at, length_size).ok_or(Unsure("a packet that isn't there"))?;
            let length = length.iter().fold(0u64, |n, byte| n << 8 | u64::from(*byte));
            at += length_size as u64;
            if length == 0 || at + length > end || units.len() == MOST_UNITS {
                return Err(Unsure("a packet that isn't whole units"));
            }
            units.push((at, length));
            at += length;
        }
        Ok(units)
    }

    /// What one of H.264's packets says that matters before it is decoded:
    /// whether nothing before it is needed, and whether any of it is shown
    /// before pictures it follows. Unsure where its parameters aren't the
    /// private data's. (Of HEVC, FFmpeg only asks its private data.)
    fn picture(&self, window: &mut Window, packet: (u64, u64)) -> Sure<h264::Picture> {
        let mut whole = h264::Picture { key: true, both_ways: false };
        let Video::H264(config) = self else { return Ok(whole) };
        let mut any = false;
        for (at, size) in self.units(window, packet)? {
            let head = window.bytes(at, size.min(MOST_HEAD) as usize).ok_or(Unsure("a unit that isn't there"))?;
            match config.unit(head, size <= MOST_HEAD).ok_or(Unsure("a unit of H.264 that isn't read"))? {
                h264::Unit::Picture(part) => {
                    any = true;
                    whole.key &= part.key;
                    whole.both_ways |= part.both_ways;
                }
                h264::Unit::Messages | h264::Unit::Nothing => {}
            }
        }
        if any { Ok(whole) } else { Err(Unsure("a packet without a picture")) }
    }

    /// What the frames of `packets`, a video's first, carry, as ffprobe shows
    /// it (`FRAME_ENTRIES`).
    fn first_frames(&self, window: &mut Window, packets: &[(u64, u64)], shown: &Shown) -> Sure<String> {
        let mut first: Option<Messages> = None;
        for &packet in packets {
            let mut messages = Messages::default();
            let mut picture = None;
            for (at, size) in self.units(window, packet)? {
                let missing = Unsure("a unit that isn't there");
                let head = window.bytes(at, size.min(MOST_HEAD) as usize).ok_or(missing)?;
                let whole = size <= MOST_HEAD;
                let (is_message, its_picture) = match self {
                    Video::H264(config) => match config.unit(head, whole).ok_or(Unsure("a unit of H.264"))? {
                        h264::Unit::Picture(h264::Picture { key, .. }) => (false, Some((key, false))),
                        h264::Unit::Messages => (true, None),
                        h264::Unit::Nothing => (false, None),
                    },
                    Video::Hevc(config) => match config.unit(head, whole).ok_or(Unsure("a unit of HEVC"))? {
                        hevc::Unit::Picture { key, skipped } => (false, Some((key, skipped))),
                        hevc::Unit::Messages => (true, None),
                        hevc::Unit::DolbyVision if shown.dovi.is_none() => {
                            return Err(Unsure("Dolby Vision the container doesn't name"));
                        }
                        hevc::Unit::DolbyVision | hevc::Unit::Nothing => (false, None),
                    },
                };
                picture = picture.or(its_picture);
                if is_message {
                    if size > MOST_MESSAGE as u64 {
                        return Err(Unsure("a long message"));
                    }
                    let unit = window.bytes(at, size as usize).ok_or(missing)?;
                    let (header, format) = match self {
                        Video::H264(_) => (1, nal::Format::H264),
                        Video::Hevc(_) => (2, nal::Format::Hevc),
                    };
                    let body = unit.get(header..).ok_or(missing)?;
                    messages.take(body, format).ok_or(Unsure("messages that aren't read"))?;
                }
            }
            let Some((key, skipped)) = picture else { return Err(Unsure("a packet without a picture")) };
            match &first {
                // Shown for certain: nothing before it is needed.
                None if key => {
                    if let Video::Hevc(config) = self {
                        messages.after(&config.messages);
                    }
                    first = Some(messages);
                }
                None => return Err(Unsure("a video that doesn't start with a key frame")),
                Some(_) if skipped => {}
                Some(first) if first.covers(&messages) => {}
                Some(_) => return Err(Unsure("frames that say more than the first")),
            }
        }
        let first = first.ok_or(Unsure("no video"))?;
        // (Only what HDR needs is asked of its metadata.)
        if matches!(self, Video::H264(_)) && self.stream(shown)?.color_transfer.as_deref() == Some("smpte2084") {
            return Err(Unsure("HDR10 in H.264"));
        }
        if shown.dovi.is_some_and(|[profile, ..]| profile == 7) {
            return Err(Unsure("Dolby Vision's enhancement layer"));
        }
        if first.transfer.is_some() {
            return Err(Unsure("a transfer that replaces the stream's"));
        }
        let mut side_data: Vec<Value> = Vec::new();
        if first.captions {
            side_data.push(json!({ "side_data_type": "ATSC A53 Part 4 Closed Captions" }));
        }
        if first.hdr10plus {
            side_data.push(json!({ "side_data_type": "HDR Dynamic Metadata SMPTE2094-40 (HDR10+)" }));
        }
        let mastering = match (first.mastering, shown.mastering) {
            (Some(own), None) => Some(own.map(|most| format!("{most}/10000"))),
            (None, Some(containers)) => Some(containers.map(|most| format!("{most}/1"))),
            (Some(own), Some(containers)) if own == containers.map(|most| most.saturating_mul(10_000)) => {
                Some(own.map(|most| format!("{most}/10000")))
            }
            (None, None) => None,
            _ => return Err(Unsure("two mastering displays")),
        };
        if let Some(most) = mastering {
            let mut metadata = json!({ "side_data_type": "Mastering display metadata" });
            if let Some(most) = most {
                metadata["max_luminance"] = most.into();
            }
            side_data.push(metadata);
        }
        let light = match (first.light, shown.light) {
            (Some(own), Some(containers)) if own != containers => return Err(Unsure("two content light levels")),
            (own, containers) => own.or(containers),
        };
        if let Some(most) = light {
            side_data.push(json!({ "side_data_type": "Content light level metadata", "max_content": most }));
        }
        Ok(json!({ "frames": [{ "key_frame": 1, "side_data_list": side_data }] }).to_string())
    }
}

/// How much of a unit is read for what it is: all of a parameter set.
const MOST_HEAD: u64 = 1024;

/// A color's name, which ffprobe leaves out where there is none to say.
fn said(number: u64, name: &str) -> Option<String> {
    (number != UNSPECIFIED).then(|| name.to_owned())
}

impl Messages {
    /// Takes what `before`, messages that came before these, say where these
    /// say nothing.
    fn after(&mut self, before: &Messages) {
        self.captions |= before.captions;
        self.hdr10plus |= before.hdr10plus;
        self.mastering = self.mastering.or(before.mastering);
        self.light = self.light.or(before.light);
        self.transfer = self.transfer.or(before.transfer);
    }

    /// Whether `later`, a later frame's messages, add nothing to these.
    fn covers(&self, later: &Messages) -> bool {
        self.captions >= later.captions
            && self.hdr10plus >= later.hdr10plus
            && later.mastering.is_none_or(|_| later.mastering == self.mastering)
            && later.light.is_none_or(|_| later.light == self.light)
            && later.transfer.is_none_or(|_| later.transfer == self.transfer)
    }
}

/// A sound track's own data: what its private data says, or its first packet.
enum Audio {
    Aac(aac::Config),
    Ac3(ac3::Packet),
}

/// Longest packet of sound that is looked at.
const MOST_SOUND: u64 = 16 * 1024;

impl Audio {
    /// Reads a track of `codec` from its private data and its `first` packet.
    fn read(codec: &str, private: &[u8], first: &[u8]) -> Sure<Self> {
        match codec {
            "aac" => {
                let config = aac::Config::read(private).ok_or(Unsure("AAC other than LC"))?;
                if !config.is_plain(first) {
                    return Err(Unsure("AAC that may be HE-AAC"));
                }
                Ok(Audio::Aac(config))
            }
            "ac3" | "eac3" => {
                let packet = ac3::Packet::read(first).ok_or(Unsure("AC-3's first packet"))?;
                if packet.enhanced != (codec == "eac3") {
                    return Err(Unsure("AC-3 that is E-AC-3, or the other way around"));
                }
                Ok(Audio::Ac3(packet))
            }
            _ => Err(Unsure("a sound codec that isn't read")),
        }
    }

    /// Whether every packet says what it is, and may say it differently.
    fn says_in_packets(&self) -> bool {
        matches!(self, Audio::Ac3(_))
    }

    /// Whether `packet`, a later one, says the same.
    fn goes_on(&self, packet: &[u8]) -> bool {
        match self {
            Audio::Aac(_) => true,
            Audio::Ac3(first) => ac3::Packet::read(packet).as_ref() == Some(first),
        }
    }

    /// Samples in a packet, and how many of them are a second.
    fn samples(&self) -> (u64, u64) {
        match self {
            Audio::Aac(config) => (aac::SAMPLES, config.rate),
            Audio::Ac3(packet) => (packet.samples, packet.rate),
        }
    }

    fn rate(&self) -> u64 {
        self.samples().1
    }

    /// Whether the sound says itself what it is for, which FFmpeg takes
    /// instead of everything the container says of that, its being the
    /// default one included.
    fn has_purpose(&self) -> bool {
        match self {
            Audio::Aac(_) => false,
            // Effects, for the blind, for the deaf, comments and karaoke.
            Audio::Ac3(packet) => match packet.service {
                1 | 2 | 3 | 5 => true,
                7 => packet.speakers.count_ones() > 1,
                _ => false,
            },
        }
    }

    /// The stream as ffprobe prints it, all but what the container says of it.
    fn stream(&self) -> Sure<RawStream> {
        let (codec, profile, rate, speakers, bit_rate) = match self {
            Audio::Aac(config) => ("aac", Some("LC"), config.rate, config.speakers, None),
            Audio::Ac3(packet) => {
                let codec = if packet.enhanced { "eac3" } else { "ac3" };
                let profile = packet.atmos.then_some("Dolby Digital Plus + Dolby Atmos");
                (codec, profile, packet.rate, packet.speakers, Some(packet.bit_rate))
            }
        };
        Ok(RawStream {
            codec_type: Some("audio".into()),
            codec_name: Some(codec.into()),
            profile: profile.map(str::to_owned),
            channels: Some(i64::from(speakers.count_ones())),
            channel_layout: Some(layout::name(speakers).ok_or(Unsure("speakers without a name"))?),
            sample_rate: Some(rate.to_string()),
            bit_rate: bit_rate.map(|rate| rate.to_string()),
            ..Default::default()
        })
    }
}

/// `num / den` in its lowest terms, or the closest fraction to it with
/// neither above `most`.
fn reduce(num: u64, den: u64, most: u64) -> (u64, u64) {
    let (mut a, mut b) = (num, den);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    let (mut num, mut den) = (num / a.max(1), den / a.max(1));
    if num <= most && den <= most {
        return (num, den);
    }
    // The continued fraction's terms, up to the last that fits.
    let (mut before, mut last) = ((0u64, 1u64), (1u64, 0u64));
    while den != 0 {
        let mut times = num / den;
        let fits = |times: u64| {
            let next =
                (times.checked_mul(last.0)?.checked_add(before.0)?, times.checked_mul(last.1)?.checked_add(before.1)?);
            (next.0 <= most && next.1 <= most).then_some(next)
        };
        if let Some(next) = fits(times) {
            (before, last) = (last, next);
            (num, den) = (den, num - den * times);
            continue;
        }
        // Part of the way to the next, where that is closer.
        times = (most - before.0).checked_div(last.0).unwrap_or(times);
        times = times.min((most - before.1).checked_div(last.1).unwrap_or(times));
        let (whole, part) = (u128::from(num) * u128::from(last.1), 2 * times * last.1 + before.1);
        if u128::from(den) * u128::from(part) > whole {
            last = (times * last.0 + before.0, times * last.1 + before.1);
        }
        break;
    }
    last
}

/// `a * b / c` to the nearest, halves away from zero.
fn rescale(a: i64, b: u64, c: u64) -> Sure<i64> {
    let (product, c) = (i128::from(a) * i128::from(b), i128::from(c.max(1)));
    let half = c / 2;
    let scaled = if product < 0 { (product - half) / c } else { (product + half) / c };
    i64::try_from(scaled).map_err(|_| Unsure("a time past all times"))
}

/// A time as ffprobe prints it: `ticks` of `num / den` seconds.
fn seconds(ticks: i64, (num, den): (u64, u64)) -> String {
    format!("{:.6}", num as f64 / den as f64 * ticks as f64)
}

/// Tags as FFmpeg keeps them: one of each name, whatever its case.
#[derive(Clone, Debug, Default)]
struct Tags(Vec<(String, String)>);

impl Tags {
    fn set(&mut self, name: &str, value: Option<String>) {
        self.0.retain(|(known, _)| !known.eq_ignore_ascii_case(name));
        if let Some(value) = value {
            self.0.push((name.to_owned(), value));
        }
    }

    fn has(&self, name: &str) -> bool {
        self.0.iter().any(|(known, _)| known.eq_ignore_ascii_case(name))
    }

    fn into_map(self) -> HashMap<String, String> {
        self.0.into_iter().collect()
    }
}

/// Puts `value` in `slot`, which must be empty: what FFmpeg makes of an
/// element that is there twice isn't followed.
fn once<T>(slot: &mut Option<T>, value: T) -> Sure<()> {
    match slot.replace(value) {
        Some(_) => Err(Unsure("an element that is there twice")),
        None => Ok(()),
    }
}

/// Whether no two of `ids` are the same.
fn all_differ(ids: impl IntoIterator<Item = u64>) -> bool {
    let mut seen = HashSet::new();
    ids.into_iter().all(|id| seen.insert(id))
}

/// Reads `path` whole, as a probe does: what is known of it but where its
/// tracks end, whether its first frames were read, and the file, to read
/// where they end from.
pub fn read(path: &Path) -> Sure<(Reader, MediaInfo, bool)> {
    let (mut reader, said) = Reader::open(path)?;
    let mut info = crate::probe::media_info(said, path);
    let mut frames_read = false;
    if let Some(video) = info.streams.iter_mut().find(|s| s.kind == pley_transcoder_api::StreamKind::Video) {
        match reader.first_frames() {
            Ok(frames) => {
                crate::probe::take_first_frames(video, frames.as_bytes());
                frames_read = true;
            }
            Err(Unsure(why)) => tracing::debug!("{}: its first frames are left to ffprobe: {why}", path.display()),
        }
    }
    Ok((reader, info, frames_read))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_come_out_as_ffmpegs() {
        assert_eq!(reduce(1_000_000_000, 41_708_333, 30_000), (24_000, 1001));
        assert_eq!(reduce(1_000_000_000, 40_000_000, 30_000), (25, 1));
        assert_eq!(reduce(1_000_000_000, 33_366_667, 30_000), (30_000, 1001));
        assert_eq!((reduce(16 * 180, 9 * 320, 1 << 31), reduce(0, 5, 10), reduce(5, 0, 10)), ((1, 1), (0, 1), (1, 0)));
        assert_eq!((rescale(5, 1, 2), rescale(-5, 1, 2), rescale(4, 1, 3)), (Ok(3), Ok(-3), Ok(1)));
        assert!(rescale(i64::MAX, 1000, 1).is_err());
        assert_eq!(
            (seconds(1_234_567, (1, 1_000_000)), seconds(-40, (1, 1000))),
            ("1.234567".into(), "-0.040000".into())
        );
    }

    #[test]
    fn only_versions_it_was_compared_with_are_followed() {
        let follows = |version: Option<&str>| {
            follows(&Capabilities { ffprobe_version: version.map(str::to_owned), ..Default::default() })
        };
        assert!(follows(Some("9.1")) && follows(Some("9.1-pley")));
        assert!(!follows(None) && !follows(Some("9.1.1")) && !follows(Some("8.0")) && !follows(Some("N-1-g9.1")));
    }

    #[test]
    fn tags_are_kept_by_name_whatever_its_case() {
        let mut tags = Tags::default();
        tags.set("title", Some("One".into()));
        tags.set("TITLE", Some("Two".into()));
        assert!(tags.has("Title"));
        assert_eq!(tags.clone().into_map(), HashMap::from([("TITLE".into(), "Two".into())]));
        tags.set("Title", None);
        assert!(tags.into_map().is_empty());
    }
}
