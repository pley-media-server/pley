// SPDX-License-Identifier: AGPL-3.0-only
//! What a file's headers say of it, for where there is no ffprobe to leave it
//! to: the tracks, their codecs, sizes and languages, and how long it lasts.
//!
//! Unlike the rest of the [reader](super), it needn't say what ffprobe would
//! have: it goes past what it doesn't know, and leaves out what it isn't told.
//! That is enough to choose how a file plays, and a probe with ffprobe says
//! the rest later ([`pley_transcoder_api::MediaInfo::unfinished`]).

use std::path::Path;

use serde_json::{Value, json};

use super::bits::{Bits, Window};
use super::nal::{matrix_name, primaries_name, transfer_name};
use super::{MOST_READ, Shown, Sure, Unsure, Video, aac, mkv, mp4, said};
use crate::probe::{RawOutput, RawStream};
use crate::source::{Source, is_remote};

/// Reads the headers of `path`, a Matroska or an MP4 file.
pub fn read(path: &Path) -> Sure<RawOutput> {
    if is_remote(path) {
        return Err(Unsure("an address"));
    }
    let source = Source::open(path).map_err(|_| Unsure("it doesn't open"))?;
    let mut window = Window::new(source, MOST_READ).ok_or(Unsure("it has no length"))?;
    let said = match window.up_to(0, 8).is_some_and(crate::mp4::sniff) {
        true => mp4::headers::read(&mut window)?,
        false => mkv::headers::read(&mut window)?,
    };
    let plays = |stream: &RawStream| matches!(stream.codec_type.as_deref(), Some("video" | "audio"));
    if said.streams.iter().any(plays) { Ok(said) } else { Err(Unsure("neither video nor sound")) }
}

/// A video of `codec`, as far as its container and its private data say.
pub(super) fn video(codec: Option<&str>, private: &[u8], shown: Option<&Shown>) -> RawStream {
    if let (Some(codec), Some(shown)) = (codec, shown)
        && let Ok(stream) = Video::read(codec, private).and_then(|video| video.stream(shown))
    {
        return stream;
    }
    let (profile, level, pixels) = codec.and_then(|codec| described(codec, private)).unwrap_or_default();
    let color = |number: fn(&Shown) -> u64, name: fn(u64) -> Option<&'static str>| {
        shown.map(number).and_then(|number| said(number, name(number)?))
    };
    RawStream {
        codec_type: Some("video".into()),
        codec_name: codec.map(str::to_owned),
        profile: profile.map(str::to_owned),
        level,
        pix_fmt: pixels.map(str::to_owned),
        width: shown.map(|shown| shown.width as i64),
        height: shown.map(|shown| shown.height as i64),
        color_transfer: color(|shown| shown.colors.transfer, transfer_name),
        color_primaries: color(|shown| shown.colors.primaries, primaries_name),
        color_space: color(|shown| shown.colors.matrix, matrix_name),
        side_data_list: shown.and_then(|shown| shown.dovi).map(dolby_vision).into_iter().collect(),
        ..Default::default()
    }
}

/// Dolby Vision's profile, level and compatibility, as ffprobe shows them.
pub(super) fn dolby_vision([profile, level, compatibility]: [u8; 3]) -> Value {
    json!({
        "side_data_type": "DOVI configuration record",
        "dv_profile": profile,
        "dv_level": level,
        "dv_bl_signal_compatibility_id": compatibility,
    })
}

/// A profile, a level and the pixels' format.
type Description = (Option<&'static str>, Option<i64>, Option<&'static str>);

/// What the first bytes of a video's private data say of it, whatever
/// follows them.
fn described(codec: &str, private: &[u8]) -> Option<Description> {
    Some(match codec {
        "h264" => {
            let (profile, pixels) = match *private.get(1)? {
                66 => ("Baseline", "yuv420p"),
                77 => ("Main", "yuv420p"),
                100 => ("High", "yuv420p"),
                110 => ("High 10", "yuv420p10le"),
                122 => ("High 4:2:2", "yuv422p10le"),
                _ => return None,
            };
            (Some(profile), private.get(3).copied().map(i64::from), Some(pixels))
        }
        "hevc" => {
            let profile = match private.get(1)? & 0x1F {
                1 => Some("Main"),
                2 => Some("Main 10"),
                4 => Some("Rext"),
                _ => None,
            };
            let pixels = match (private.get(16)? & 3, private.get(17)? & 7) {
                (1, 0) => Some("yuv420p"),
                (1, 2) => Some("yuv420p10le"),
                (1, 4) => Some("yuv420p12le"),
                (2, 2) => Some("yuv422p10le"),
                _ => None,
            };
            (profile, private.get(12).copied().map(i64::from), pixels)
        }
        "av1" => {
            let profile = ["Main", "High", "Professional"].get(usize::from(private.get(1)? >> 5)).copied();
            let pixels = match (profile, private.get(2)? & 0x60) {
                (Some("Main"), 0) => Some("yuv420p"),
                (Some("Main"), 0x40) => Some("yuv420p10le"),
                _ => None,
            };
            (profile, Some(i64::from(private[1] & 0x1F)), pixels)
        }
        _ => return None,
    })
}

/// A sound of `codec`, whose container says its rate and its channels.
/// AAC's private data says them better.
pub(super) fn sound(codec: Option<&str>, private: &[u8], rate: Option<u64>, channels: Option<u64>) -> RawStream {
    let own = (codec == Some("aac")).then(|| aac::kind(private)).flatten();
    let (profile, own_rate, own_channels) = own.map_or((None, None, None), |(profile, rate, channels)| {
        // (A rate that is the container's half is that of HE-AAC.)
        (profile, Some(rate), channels)
    });
    RawStream {
        codec_type: Some("audio".into()),
        codec_name: codec.map(str::to_owned),
        profile: profile.map(str::to_owned),
        sample_rate: rate.max(own_rate).filter(|rate| *rate > 0).map(|rate| rate.to_string()),
        channels: own_channels.or(channels).filter(|n| (1..=64).contains(n)).map(|n| n as i64),
        ..Default::default()
    }
}

/// How many channels AC-3 or E-AC-3 has, from its box in an MP4 file.
pub(super) fn dolby_channels(kind: &[u8; 4], body: &[u8]) -> Option<u64> {
    let mut bits = Bits::new(body);
    // Up to its speakers: its rate, its version and what it is for.
    bits.skip(if kind == b"dec3" { 16 + 2 + 5 + 1 + 1 + 3 } else { 2 + 5 + 3 })?;
    let speakers = [2, 1, 2, 3, 3, 4, 4, 5][bits.bits(3)? as usize];
    Some(speakers + bits.bits(1)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_data_says_what_it_can() {
        let hevc = |profile: u8, depth: u8| {
            let mut private = [0; 23];
            (private[1], private[12], private[16], private[17]) = (profile, 153, 0xFD, 0xF8 | depth);
            described("hevc", &private)
        };
        assert_eq!(hevc(2, 2), Some((Some("Main 10"), Some(153), Some("yuv420p10le"))));
        assert_eq!(hevc(1, 0), Some((Some("Main"), Some(153), Some("yuv420p"))));
        assert_eq!(described("h264", &[1, 110, 0, 41]), Some((Some("High 10"), Some(41), Some("yuv420p10le"))));
        assert_eq!(described("av1", &[0x81, 0x0D, 0x4C, 0]), Some((Some("Main"), Some(13), Some("yuv420p10le"))));
        for codec in ["h264", "hevc", "av1", "vp9"] {
            assert_eq!(described(codec, &[1]), None, "{codec}");
        }
    }

    #[test]
    fn dolby_channels_are_counted() {
        assert_eq!(dolby_channels(b"dac3", &[0x10, 0x3D, 0xC0]), Some(6));
        assert_eq!(dolby_channels(b"dec3", &[0x07, 0xC0, 0x20, 0x0F, 0]), Some(6));
        assert_eq!(dolby_channels(b"dec3", &[7]), None);
    }
}
