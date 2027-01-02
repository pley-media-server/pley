// SPDX-License-Identifier: AGPL-3.0-only
//! MP3 files. They have no header: what one is comes from its frames', how
//! long it lasts from what its encoder left in the first frame (LAME's and
//! Xing's tag, Fraunhofer's), from iTunes' comment, or from its size.

use super::bits::Window;
use super::dict::Dict;
use super::id3::{self, Id3};
use super::music::{self, Beside, Sound};
use super::{Sure, Unsure, rescale, rivals};
use crate::probe::{RawOutput, RawStream};

/// The ticks in a second, of which every rate has a whole number a sample.
const CLOCK: u64 = 14_112_000;
/// How many frames FFmpeg looks at, and how much it reads at once of them.
const FRAMES: usize = 50;
const PART: u64 = 1024;
/// How many frames in a row make an MP3.
const ENOUGH: usize = 7;
/// Most zeros before the first.
const MOST_ZEROS: usize = 32 * 1024;
/// What is the same of the headers of one stream, for FFmpeg.
const SAME: u32 = 0xFFFE_0CCF;
/// What a decoder adds before the sound, in samples.
const DELAY: i64 = 529;

/// A frame's header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Header {
    bits: u32,
    /// Whether it is MPEG 2's or 2.5's, whose frames are half as long.
    low: bool,
    rate: u64,
    channels: u64,
    /// In bits a second.
    bit_rate: i64,
    /// The whole frame's, in bytes.
    size: u64,
}

impl Header {
    fn read(data: &[u8]) -> Option<Self> {
        const BIT_RATES: [[i64; 14]; 2] = [
            [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320],
            [8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
        ];
        let bits = u32::from_be_bytes(data.first_chunk().copied()?);
        let field = |at: u32, size: u32| (bits >> at & ((1 << size) - 1)) as usize;
        // (MPEG 2.5, 2 and 1, and the third layer.)
        let halves = [Some(2), None, Some(1), Some(0)][field(19, 2)]?;
        if field(21, 11) != 0x7FF || field(17, 2) != 1 {
            return None;
        }
        let low = halves > 0;
        let bit_rate = *BIT_RATES[usize::from(low)].get(field(12, 4).checked_sub(1)?)?;
        let rate = *[44_100u64, 48_000, 32_000].get(field(10, 2))? >> halves;
        let size = bit_rate as u64 * if low { 72_000 } else { 144_000 } / rate + field(9, 1) as u64;
        let channels = if field(6, 2) == 3 { 1 } else { 2 };
        Some(Self { bits, low, rate, channels, bit_rate: bit_rate * 1000, size })
    }

    fn samples(&self) -> i64 {
        if self.low { 576 } else { 1152 }
    }

    /// Whether `other` is of the same sound.
    fn is_like(&self, other: &Self) -> bool {
        (self.low, self.rate, self.channels) == (other.low, other.rate, other.channels)
    }
}

/// What the first frame says of all of them.
#[derive(Debug, Default, PartialEq, Eq)]
struct Whole {
    frames: i64,
    /// In bytes.
    size: i64,
    /// Whether every frame has the same bit rate.
    constant: bool,
    /// What the encoder added before the sound and after it, in samples.
    added: Option<(i64, i64)>,
}

pub fn open(mut window: Window, mut id3: Id3) -> Sure<RawOutput> {
    let missing = Unsure("no frame of an MP3");
    let end = id3.end();
    let zeros = window.up_to(end, MOST_ZEROS).ok_or(missing)?.iter().position(|byte| *byte != 0).ok_or(missing)?;
    let start = end + zeros as u64;
    let first = Header::read(window.up_to(start, 4).ok_or(missing)?).ok_or(missing)?;
    let seventh = seventh(&mut window, start)?;
    rivals::is_as_named(&mut window, &id3.places, Some(seventh))?;

    let mut beside = Beside { tags: std::mem::take(&mut id3.tags), ..Default::default() };
    if beside.tags.is_empty() {
        id3::read_last(&mut window, &mut beside.tags)?;
    }
    let whole = if zeros == 0 { Whole::read(&mut window, start, &first)? } else { Whole::default() };
    let gapless = if zeros == 0 && whole.added.is_none() { gapless(&beside.tags, &whole, &first)? } else { None };
    // The frame that says so has no sound.
    let data = if whole.frames > 0 || whole.size > 0 { start + first.size } else { start };
    let (sound, mean) = frames(&mut window, data)?;
    if !sound.is_like(&first) {
        return Err(Unsure("an MP3 whose first frame is unlike the others"));
    }

    let ticks = |samples: i64| rescale(samples, CLOCK, first.rate);
    let all = whole.frames * first.samples();
    let (starts, lasts) = match (whole.added, gapless) {
        (_, Some((before, samples))) => (before, Some(samples)),
        (added, None) => {
            let (before, after) = added.unwrap_or_default();
            let lasts = (whole.frames > 0).then_some(all - before - after);
            (added.map_or(0, |(before, _)| before + DELAY), lasts)
        }
    };
    let bit_rate = match all {
        1.. if !whole.constant => rescale(whole.size, 8 * first.rate, all as u64)?,
        _ => 0,
    };
    let sound = Sound {
        stream: RawStream {
            codec_name: Some("mp3".into()),
            channels: Some(first.channels as i64),
            channel_layout: Some(if first.channels == 1 { "mono" } else { "stereo" }.into()),
            sample_rate: Some(first.rate.to_string()),
            ..Default::default()
        },
        clock: CLOCK,
        starts: ticks(starts)?,
        lasts: lasts.map(ticks).transpose()?,
        bit_rate: if bit_rate > 0 { bit_rate } else { mean },
        data,
    };
    id3.add_to(&mut beside)?;
    music::output("mp3", window.len(), sound, beside)
}

/// Where the seventh frame is, of those that follow each other from `at` on.
fn seventh(window: &mut Window, mut at: u64) -> Sure<u64> {
    let unlike = Unsure("an MP3 that doesn't start with its frames");
    for count in 1.. {
        let header = Header::read(window.up_to(at, 4).ok_or(unlike)?).ok_or(unlike)?;
        // (FFmpeg doubts a frame with more than two other headers in it.)
        let frame = window.up_to(at + 1, header.size as usize + 2).ok_or(unlike)?;
        let others = frame.windows(4).skip(3).filter(|four| {
            four[0] == 0xFF && (u32::from_be_bytes([four[0], four[1], four[2], four[3]]) ^ header.bits) & SAME == 0
        });
        if others.count() > 2 {
            return Err(Unsure("a frame of an MP3 with others in it"));
        }
        if count == ENOUGH {
            break;
        }
        at += header.size;
    }
    Ok(at)
}

/// The first frame from `at` on, and the mean bit rate of those that FFmpeg
/// looks at: fifty, and what it read along with them.
fn frames(window: &mut Window, start: u64) -> Sure<(Header, i64)> {
    let missing = Unsure("an MP3 whose first frames don't follow each other");
    let mut read = |at: u64| window.up_to(at, 4).and_then(Header::read).ok_or(missing);
    let first = read(start)?;
    if (read(start + first.size)?.bits ^ first.bits) & SAME != 0 {
        return Err(missing);
    }
    let (mut at, mut mean, mut count, mut end) = (start, 0, 0, u64::MAX);
    while at + 4 <= end {
        let header = read(at)?;
        if !header.is_like(&first) {
            return Err(Unsure("an MP3 whose frames differ"));
        }
        at += header.size;
        count += 1;
        mean += (header.bit_rate - mean) / count;
        if count == FRAMES as i64 {
            end = start + (at - start).next_multiple_of(PART);
        }
    }
    // (One that ends here may have a tag there.)
    if end > window.len() { Err(Unsure("a short MP3")) } else { Ok((first, mean)) }
}

impl Whole {
    /// What the frame at `at` says, with its `header`.
    fn read(window: &mut Window, at: u64, header: &Header) -> Sure<Self> {
        let mut said = Self::default();
        let at = at + 4;
        let missing = Unsure("an MP3's first frame that isn't whole");
        let data = window.bytes(at, 200).ok_or(missing)?;
        let number =
            |at: usize| -> Option<i64> { Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?).into()) };
        let side = match (header.low, header.channels) {
            (false, 2) => 32,
            (true, 1) => 9,
            _ => 17,
        };
        let name = &data[side..side + 4];
        said.constant = name == b"Info";
        if name == b"Xing" || said.constant {
            let flags = number(side + 4).ok_or(missing)?;
            let mut place = side + 8;
            let mut next = |flag: i64, size: usize| {
                let here = place;
                (flags & flag != 0).then(|| place += size).map(|()| here)
            };
            let [frames, size] = [1, 2].map(|flag| next(flag, 4).and_then(number).unwrap_or_default());
            (said.frames, said.size) = (frames, size);
            next(4, 100);
            next(8, 4);
            // (More than that was added to it since.)
            let left = i64::try_from(window.len() - at).unwrap_or(i64::MAX);
            if size > 0 && left > size && left - size > size >> 4 {
                said.frames = 0;
            }
            let encoder = window.bytes(at + place as u64, 24).ok_or(missing)?;
            if [b"LAME", b"Lavf", b"Lavc"].iter().any(|name| encoder.starts_with(*name)) {
                let (high, middle, low) = (i64::from(encoder[21]), i64::from(encoder[22]), i64::from(encoder[23]));
                said.added = Some((high << 4 | middle >> 4, (middle & 15) << 8 | low));
            }
        }
        // Fraunhofer's.
        let vbri = window.bytes(at + 32, 18).ok_or(missing)?;
        if vbri.starts_with(b"VBRI\0\x01") {
            let number = |at: usize| i64::from(u32::from_be_bytes([0, 1, 2, 3].map(|n| vbri[at + n])));
            (said.size, said.frames) = (number(10), number(14));
        }
        Ok(said)
    }
}

/// How many samples come before the sound and how many it has, by iTunes'
/// comment: `00000000 00000210 00000726 0000000000ADD4CA` and more.
fn gapless(tags: &Dict, whole: &Whole, header: &Header) -> Sure<Option<(i64, i64)>> {
    const NAME: &str = "comment-iTunSMPB";
    let in_comment = tags.starting(NAME).find(|(name, _)| match &name[NAME.len()..] {
        [] => true,
        [b'-', language @ ..] => language.len() == 3,
        _ => false,
    });
    let Some(said) = in_comment.map(|(_, said)| said).or_else(|| tags.get("iTunSMPB")) else { return Ok(None) };
    let unread = Unsure("an iTunes comment that isn't read");
    let said = std::str::from_utf8(said).map_err(|_| unread)?;
    let mut numbers = said.split_ascii_whitespace().map(|number| {
        let is_plain = number.len() <= 16 && number.bytes().all(|byte| byte.is_ascii_hexdigit());
        u64::from_str_radix(number, 16).ok().filter(|number| is_plain && *number <= 1 << 40).ok_or(unread)
    });
    let mut next = || numbers.next().unwrap_or(Err(unread)).map(|number| number as i64);
    let (_, before, after, samples) = (next()?, next()?, next()?, next()?);
    let fits = whole.frames == 0 || before + samples + after == whole.frames * header.samples();
    Ok((before <= 16_384 && samples > 0 && fits).then_some((before, samples)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Source;

    /// A frame of 128 kbit/s at 44.1 kHz in stereo, 417 bytes long.
    const FRAME: [u8; 4] = [0xFF, 0xFB, 0x90, 0x44];

    fn with<T>(data: &[u8], read: impl FnOnce(Window) -> T) -> T {
        let dir = crate::testing::tempdir();
        let path = dir.path().join("sound.mp3");
        std::fs::write(&path, data).unwrap();
        read(Window::new(Source::open(&path).unwrap(), 1 << 20).unwrap())
    }

    fn frame(starts: &[u8]) -> Vec<u8> {
        let mut data = [&FRAME[..], &[0; 32], starts].concat();
        data.resize(417, 0x55);
        data
    }

    /// `count` frames, after one that `says` what they are.
    fn sound(says: &[u8], count: usize) -> Vec<u8> {
        [frame(says), frame(&[]).repeat(count)].concat()
    }

    fn said(data: &[u8]) -> Sure<(String, String, String)> {
        let raw = with(data, |mut window| {
            let id3 = Id3::read(&mut window)?;
            open(window, id3)
        })?;
        let format = raw.format.unwrap();
        Ok((format.start_time.unwrap(), format.duration.unwrap(), raw.streams[0].bit_rate.clone().unwrap()))
    }

    fn lame(name: &[u8; 4], frames: u32, size: u32) -> Vec<u8> {
        let numbers = [&3u32.to_be_bytes()[..], &frames.to_be_bytes(), &size.to_be_bytes()].concat();
        // 576 samples added before the sound, and 1000 after it.
        [&name[..], &numbers, b"LAME3.100", &[0; 12], &[0x24, 0x03, 0xE8]].concat()
    }

    #[test]
    fn headers_say_what_a_frame_is() {
        let header = Header::read(&FRAME).unwrap();
        assert_eq!((header.size, header.rate, header.channels, header.bit_rate), (417, 44_100, 2, 128_000));
        // MPEG 2 and 2.5, padded, in mono.
        let low = Header::read(&[0xFF, 0xF3, 0x82, 0xC4]).unwrap();
        assert_eq!((low.size, low.rate, low.channels, low.bit_rate, low.samples()), (209, 22_050, 1, 64_000, 576));
        assert_eq!(Header::read(&[0xFF, 0xE3, 0x18, 0xC4]).map(|h| (h.size, h.rate)), Some((72, 8000)));
        for (at, byte) in [(0, 0xFE), (1, 0xEB), (1, 0xFD), (1, 0xF9), (2, 0x00), (2, 0xF0), (2, 0x9C)] {
            let mut wrong = FRAME;
            wrong[at] = byte;
            assert_eq!(Header::read(&wrong), None, "{at} {byte:x}");
        }
        assert_eq!(Header::read(&FRAME[..3]), None);
    }

    #[test]
    fn a_file_lasts_as_its_first_frame_says() {
        let text = |starts: &str, lasts: &str, rate: &str| Ok((starts.to_owned(), lasts.to_owned(), rate.to_owned()));
        // By its size, all of it sound.
        assert_eq!(said(&sound(b"", 99)), text("0.000000", "2.606250", "128000"));
        // (99 * 1152 - 1576) / 44100 seconds.
        let size = 100 * 417;
        assert_eq!(said(&sound(&lame(b"Info", 99, size), 99)), text("0.025057", "2.550385", "128000"));
        assert_eq!(said(&sound(&lame(b"Xing", 99, size), 99)), text("0.025057", "2.550385", "128996"));
        let other = [b"Xing\0\0\0\x01\0\0\0\x63", &b"GOGO"[..]].concat();
        assert_eq!(said(&sound(&other, 99)), text("0.000000", "2.586122", "128000"), "no delay that FFmpeg knows");
        // One that had far more added to it.
        assert_eq!(said(&sound(&lame(b"Info", 20, 21 * 417), 99)), text("0.025057", "2.580188", "128000"));
        let vbri = [b"VBRI\0\x01\0\0\0\0", &size.to_be_bytes()[..], &99u32.to_be_bytes()].concat();
        assert_eq!(said(&sound(&vbri, 99)), text("0.000000", "2.586122", "128996"));
    }

    #[test]
    fn itunes_says_it_in_a_comment() {
        let gapless = |name: &str, said: &[u8], frames: i64| {
            let mut tags = Dict::default();
            tags.set(name.as_bytes(), said).unwrap();
            gapless(&tags, &Whole { frames, ..Default::default() }, &Header::read(&FRAME).unwrap())
        };
        let said = b" 00000000 00000210 00000170 0000000000001B80 00000000";
        assert_eq!(gapless("comment-iTunSMPB-eng", said, 0), Ok(Some((528, 7040))));
        assert_eq!(gapless("comment-iTunSMPB", said, 7), Ok(None), "not as many as the frames have");
        assert_eq!(gapless("iTunSMPB", b"0 210 1f0 1B80", 7), Ok(Some((528, 7040))));
        assert_eq!(gapless("comment-iTunSMPBs", said, 0), Ok(None));
        assert_eq!(gapless("iTunSMPB", b"0 4001 0 1", 0), Ok(None));
        assert!(gapless("iTunSMPB", b"0 210 +5 1", 0).is_err() && gapless("iTunSMPB", b"0 210", 0).is_err());
    }

    #[test]
    fn what_isnt_certain_is_left() {
        let whole = sound(&lame(b"Info", 99, 41_700), 99);
        assert!(said(&whole).is_ok());
        assert!(said(&[&[0; 300][..], &whole].concat()).is_ok(), "zeros before it");
        assert!(said(&[&[1; 300][..], &whole].concat()).is_err(), "anything else");
        assert!(said(&whole[..30 * 417]).is_err(), "a short one");
        for at in [417, 20 * 417, 50 * 417] {
            let mut data = whole.clone();
            data[at + 2] = 0xB0;
            assert!(said(&data).is_err(), "{at}: another bit rate, and so no next frame");
            data[at + 1] = 0;
            assert!(said(&data).is_err(), "{at}");
        }
        for end in (0..2000).chain([5000, 21_000]) {
            assert!(said(&whole[..end]).is_err(), "{end}");
        }
        for at in 0..700 {
            let mut data = whole.clone();
            data[at] ^= 0xFF;
            let _ = said(&data);
        }
    }
}
