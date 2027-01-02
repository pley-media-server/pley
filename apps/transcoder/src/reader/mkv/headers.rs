// SPDX-License-Identifier: AGPL-3.0-only
//! What the lists of a Matroska file say, past what isn't known in them
//! ([`crate::reader::headers`]).

use super::*;
use crate::reader::headers;

/// Most lists looked at.
const MOST_LISTS: usize = 64;

/// The elements in `list`, up to one that can't be read.
fn elements(list: &[u8]) -> impl Iterator<Item = (u32, &[u8])> {
    Elements::of(list).map_while(Result::ok)
}

pub fn read(window: &mut Window) -> Sure<RawOutput> {
    let (id, at, size) = head(window, 0)?;
    if id != EBML {
        return Err(Unsure("not a Matroska file"));
    }
    let start = segment(window, at.saturating_add(size))?;
    let (mut scale, mut lasts, mut title) = (1_000_000, None, None);
    let (mut streams, mut chapters) = (Vec::new(), Vec::new());
    for (id, at, size) in lists(window, start) {
        let Ok(list) = body(window, at, size) else { continue };
        match id {
            INFO => {
                for element in elements(&list) {
                    match element {
                        (TIMESTAMP_SCALE, value) => scale = uint(value).ok().filter(|n| *n > 0).unwrap_or(scale),
                        (DURATION, value) => lasts = float(value).ok(),
                        (0x7BA9, value) => title = text(value).ok(),
                        _ => {}
                    }
                }
            }
            TRACKS if streams.is_empty() => {
                let entries = elements(&list).filter(|(id, _)| *id == TRACK_ENTRY).take(MOST_TRACKS);
                let tracks = entries.filter_map(|(_, entry)| stream(entry));
                // (FFmpeg numbers those that aren't shown too.)
                streams.extend(tracks.zip(0..).map(|(stream, index)| RawStream { index, ..stream }));
            }
            CHAPTERS => chapters = read_chapters(&list).unwrap_or_default(),
            _ => {}
        }
    }
    // (µs, as many as a number holds.)
    let lasts = lasts.map(|lasts| lasts * scale as f64 / 1000.0).filter(|lasts| (1.0..1e15).contains(lasts));
    let mut tags = Tags::default();
    tags.set("title", title);
    Ok(RawOutput {
        streams,
        format: Some(RawFormat {
            format_name: Some("matroska,webm".into()),
            duration: lasts.map(|lasts| seconds(lasts as i64, (1, 1_000_000))),
            bit_rate: lasts.map(|lasts| ((window.len() as f64 * 8e6 / lasts) as i64).to_string()),
            size: Some(window.len().to_string()),
            tags: tags.into_map(),
            ..Default::default()
        }),
        chapters: shown_chapters(chapters, lasts.unwrap_or(0.0) as i64).unwrap_or_default(),
        ..Default::default()
    })
}

/// Where the data of the segment at `at` starts. One being written doesn't
/// say how long it is.
fn segment(window: &mut Window, at: u64) -> Sure<u64> {
    let none = Unsure("no segment");
    let data = window.up_to(at, 12).ok_or(none)?;
    let size = data.strip_prefix(&SEGMENT.to_be_bytes()).and_then(|size| size.first()).ok_or(none)?;
    Ok(at + 4 + u64::from(size.leading_zeros()) + 1)
}

/// The lists before the first cluster, and those a seek head names.
fn lists(window: &mut Window, start: u64) -> Vec<(u32, u64, u64)> {
    let mut found: Vec<(u32, u64, u64)> = Vec::new();
    let mut at = start;
    while let Ok((id, data, size)) = head(window, at) {
        if id == CLUSTER || found.len() == MOST_LISTS {
            break;
        }
        found.push((id, data, size));
        at = data.saturating_add(size);
    }
    let mut next = 0;
    while let Some(&(id, data, size)) = found.get(next) {
        next += 1;
        if id != SEEK_HEAD {
            continue;
        }
        let named = body(window, data, size).and_then(|list| seek_entries(&list)).unwrap_or_default();
        for (named, place) in named.into_iter().filter(|(id, _)| *id != CLUSTER) {
            if let Ok(list) = head(window, start.saturating_add(place))
                && list.0 == named
                && found.len() < MOST_LISTS
                && !found.contains(&list)
            {
                found.push(list);
            }
        }
    }
    found
}

/// The stream FFmpeg makes of a track, if it makes one.
fn stream(entry: &[u8]) -> Option<RawStream> {
    let (mut kind, mut codec, mut private) = (0, String::new(), &[][..]);
    let (mut name, mut language, mut lasts) = (None, Some("eng".to_owned()), 0);
    let (mut default, mut forced) = (1, 0);
    let (mut picture, mut audio, mut dovi) = (&[][..], &[][..], None);
    for element in elements(entry) {
        match element {
            (TRACK_TYPE, value) => kind = uint(value).ok()?,
            (CODEC_ID, value) => codec = text(value).ok()?,
            (CODEC_PRIVATE, value) => private = value,
            (0x536E, value) => name = text(value).ok(),
            (0x22_B59C, value) => language = text(value).ok(),
            (DEFAULT_DURATION, value) => lasts = uint(value).unwrap_or(0),
            (0x88, value) => default = uint(value).unwrap_or(1),
            (0x55AA, value) => forced = uint(value).unwrap_or(0),
            (VIDEO, value) => picture = value,
            (AUDIO, value) => audio = value,
            (0x41E4, value) => dovi = read_mapping(value).ok().flatten().or(dovi),
            _ => {}
        }
    }
    if codec.is_empty() {
        return None;
    }
    let mut stream = match kind {
        1 => {
            let (shown, interlaced) = shown(picture);
            let shown = shown.map(|shown| Shown { dovi, ..shown });
            let mut stream = headers::video(video_codec(&codec, private), private, shown.as_ref());
            if interlaced {
                stream.field_order = Some("tt".into());
            }
            stream.avg_frame_rate = (lasts > 0).then(|| format!("1000000000/{lasts}"));
            stream
        }
        2 => {
            let (mut rate, mut channels, mut depth) = (8000.0, 1, 0);
            for element in elements(audio) {
                match element {
                    (SAMPLING_FREQUENCY, value) => rate = float(value).unwrap_or(rate).max(rate),
                    // (Twice the other, of HE-AAC.)
                    (OUTPUT_SAMPLING_FREQUENCY, value) => rate = float(value).unwrap_or(rate).max(rate),
                    (0x9F, value) => channels = uint(value).unwrap_or(channels),
                    (0x6264, value) => depth = uint(value).unwrap_or(depth),
                    _ => {}
                }
            }
            let codec = sound_codec(&codec).or_else(|| pcm(&codec, Some(Sound { rate, channels, depth })));
            headers::sound(codec, private, Some(rate as u64), Some(channels))
        }
        0x11 => RawStream {
            codec_type: Some("subtitle".into()),
            codec_name: subtitle_codec_name(codec.as_bytes()).map(str::to_owned),
            ..Default::default()
        },
        0x21 => RawStream { codec_type: Some("data".into()), ..Default::default() },
        _ => return None,
    };
    let mut tags = Tags::default();
    tags.set("language", language.filter(|language| language != "und"));
    tags.set("title", name);
    stream.tags = tags.into_map();
    stream.disposition =
        [("default", default), ("forced", forced)].map(|(k, on)| (k.into(), i64::from(on == 1))).into();
    Some(stream)
}

/// How a picture is shown, and whether it is surely in fields.
fn shown(list: &[u8]) -> (Option<Shown>, bool) {
    if let Ok(shown) = read_video(list) {
        return (Some(shown), false);
    }
    let of = |wanted: u32| elements(list).find(|(id, _)| *id == wanted).and_then(|(_, value)| uint(value).ok());
    let size = |id: u32| of(id).filter(|n| (1..=16_384).contains(n));
    let color = elements(list).find(|(id, _)| *id == COLOUR).and_then(|(_, list)| Color::read(list).ok());
    let none = Colors { primaries: UNSPECIFIED, transfer: UNSPECIFIED, matrix: UNSPECIFIED };
    let shown = size(0xB0).zip(size(0xBA)).map(|(width, height)| Shown {
        width,
        height,
        shape: None,
        colors: color.and_then(|color| color.colors().ok()).unwrap_or(none),
        full_range: false,
        progressive: false,
        mastering: None,
        light: None,
        dovi: None,
    });
    (shown, of(0x9A) == Some(1))
}

/// FFmpeg's name for a video's codec.
fn video_codec(codec: &str, private: &[u8]) -> Option<&'static str> {
    Some(match codec {
        "V_MPEG4/ISO/AVC" => "h264",
        "V_MPEGH/ISO/HEVC" => "hevc",
        "V_AV1" => "av1",
        "V_VP8" => "vp8",
        "V_VP9" => "vp9",
        "V_MPEG1" => "mpeg1video",
        "V_MPEG2" => "mpeg2video",
        "V_MPEG4/ISO/SP" | "V_MPEG4/ISO/ASP" | "V_MPEG4/ISO/AP" => "mpeg4",
        "V_THEORA" => "theora",
        "V_MJPEG" => "mjpeg",
        // Windows' description of a picture names it.
        "V_MS/VFW/FOURCC" => match &private.get(16..20)?.to_ascii_uppercase()[..] {
            b"H264" | b"X264" | b"AVC1" => "h264",
            b"XVID" | b"DIVX" | b"DX50" | b"FMP4" | b"MP4V" => "mpeg4",
            b"WVC1" => "vc1",
            _ => return None,
        },
        _ => return None,
    })
}

/// FFmpeg's name for a sound's codec, if it isn't PCM.
fn sound_codec(codec: &str) -> Option<&'static str> {
    const NAMES: [(&str, &str); 11] = [
        ("A_AAC", "aac"),
        ("A_AC3", "ac3"),
        ("A_EAC3", "eac3"),
        ("A_DTS", "dts"),
        ("A_TRUEHD", "truehd"),
        ("A_FLAC", "flac"),
        ("A_OPUS", "opus"),
        ("A_VORBIS", "vorbis"),
        ("A_MPEG/L3", "mp3"),
        ("A_MPEG/L2", "mp2"),
        ("A_ALAC", "alac"),
    ];
    NAMES.iter().find(|(id, _)| codec.starts_with(id)).map(|(_, name)| *name)
}
