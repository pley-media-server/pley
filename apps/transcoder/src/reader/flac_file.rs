// SPDX-License-Identifier: AGPL-3.0-only
//! FLAC files (RFC 9639): what the sound is, its tags, chapters and pictures.
//!
//! When the sound starts comes from its first frame, which FFmpeg picks once
//! it has ten of them in a row: those are looked at here too, and a file
//! where they aren't whole, or don't go on from each other, is left to it.

use super::bits::{Bits, Window};
use super::dict::Dict;
use super::id3::Id3;
use super::music::{self, Beside, Mark, Sound};
use super::{Sure, Unsure, layout, once, picture, vorbis};
use crate::probe::{RawOutput, RawStream};

pub const MAGIC: &[u8] = b"fLaC";
/// The tag that says which speakers a sound is for.
const SPEAKERS: &str = "WAVEFORMATEXTENSIBLE_CHANNEL_MASK";
/// Longest header of a frame, with the first byte after it.
const MOST_HEADER: usize = 17;
/// How many frames FFmpeg waits for, and how much it may have read past the
/// last of them.
const FRAMES: usize = 10;
const READ_PAST: u64 = 1100;
/// Longest frame: FFmpeg gives up on what it holds where there are too few
/// frames in it.
const MOST_FRAME: u64 = 150_000;
/// Most frames that look like one and aren't, inside another.
const MOST_FALSE: usize = 2;

/// What the file says of all of its sound.
#[derive(Debug)]
struct Info {
    rate: u64,
    channels: u64,
    depth: u64,
    samples: u64,
    /// The longest block, in samples.
    most: u64,
}

impl Info {
    fn read(block: &[u8]) -> Option<Self> {
        let mut bits = Bits::new(block);
        let (least, most) = (bits.bits(16)?, bits.bits(16)?);
        bits.skip(48)?;
        let (rate, channels, depth) = (bits.bits(20)?, bits.bits(3)? + 1, bits.bits(5)? + 1);
        let samples = bits.bits(36)?;
        let known = least >= 16 && most >= least && (1..=655_350).contains(&rate) && depth >= 4 && samples > 0;
        (known && block.len() == 34).then_some(Self { rate, channels, depth, samples, most })
    }
}

/// Reads the file, in which `fLaC` follows the tags in `id3`.
pub fn open(mut window: Window, mut id3: Id3) -> Sure<RawOutput> {
    let missing = Unsure("a FLAC block that isn't there");
    let mut at = id3.end() + 4;
    let mut beside = Beside::default();
    let mut info: Option<Info> = None;
    let (mut mask, mut comments) = (None, None);
    loop {
        let head = window.bytes(at, 4).ok_or(missing)?;
        let (last, kind) = (head[0] & 0x80 != 0, head[0] & 0x7F);
        let size = u64::from(head[1]) << 16 | u64::from(head[2]) << 8 | u64::from(head[3]);
        at += 4;
        if at + size > window.len() {
            return Err(missing);
        }
        match (kind, &info) {
            (0, None) => {
                let block = window.bytes(at, size as usize).ok_or(missing)?;
                info = Some(Info::read(block).ok_or(Unsure("FLAC's first block"))?);
            }
            (_, None) => return Err(Unsure("FLAC that doesn't start with what it is")),
            (0, Some(_)) => return Err(Unsure("FLAC that says twice what it is")),
            (4, Some(_)) => {
                once(&mut comments, ())?;
                vorbis::read(window.bytes(at, size as usize).ok_or(missing)?, &mut beside)?;
                mask = speakers(&mut beside.tags)?.or(mask);
            }
            (5, Some(info)) => cues(window.bytes(at, size as usize).ok_or(missing)?, info.rate, &mut beside)?,
            (6, Some(_)) => beside.pictures += usize::from(picture::in_flac(&mut window, at, size)?),
            _ => {}
        }
        at += size;
        if last {
            break;
        }
    }
    let info = info.ok_or(missing)?;
    // (Its own tags are taken instead of ID3's.)
    if beside.tags.is_empty() {
        beside.tags = std::mem::take(&mut id3.tags);
    }
    id3.add_to(&mut beside)?;
    let starts = first_time(&mut window, at, &info)?;
    let usual = USUAL[info.channels as usize - 1];
    let speakers = mask.filter(|mask: &u64| u64::from(mask.count_ones()) == info.channels).unwrap_or(usual);
    let sound = Sound {
        stream: RawStream {
            codec_name: Some("flac".into()),
            channels: Some(info.channels as i64),
            channel_layout: Some(layout::name(speakers).ok_or(Unsure("speakers without a name"))?),
            sample_rate: Some(info.rate.to_string()),
            ..Default::default()
        },
        clock: info.rate,
        starts,
        lasts: Some(info.samples as i64),
        bit_rate: 0,
        data: at,
    };
    music::output("flac", window.len(), sound, beside)
}

/// The speakers of one to eight channels, where the file doesn't say.
const USUAL: [u64; 8] = {
    use layout::*;
    const FIVE: u64 = FRONT | SL | SR;
    [FC, STEREO, FRONT, STEREO | BL | BR, FIVE, FIVE | LFE, FIVE | LFE | BC, FIVE | LFE | BL | BR]
};

/// Takes the speakers out of the tags.
fn speakers(tags: &mut Dict) -> Sure<Option<u64>> {
    let Some(said) = tags.get(SPEAKERS) else { return Ok(None) };
    let unread = Unsure("speakers that aren't a plain number");
    let said = std::str::from_utf8(said).map_err(|_| unread)?;
    let mask = match said.strip_prefix("0x").or(said.strip_prefix("0X")) {
        Some(hex) if hex.len() <= 8 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()) => u64::from_str_radix(hex, 16),
        _ => return Err(unread),
    }
    .map_err(|_| unread)?;
    if mask == 0 || mask > 0x3_FFFF {
        return Ok(None);
    }
    tags.remove(SPEAKERS);
    Ok(Some(mask))
}

/// Takes a CD's tracks for chapters, all but the last, which is its end.
fn cues(block: &[u8], rate: u64, beside: &mut Beside) -> Sure<()> {
    let unread = Unsure("a cue sheet that isn't read");
    let tracks = *block.get(395).filter(|tracks| **tracks > 1 && block.len() >= 431).ok_or(unread)?;
    let mut at = 396;
    for _ in 1..tracks {
        let track = block.get(at..at + 36).ok_or(unread)?;
        let starts = track[..8].try_into().map(i64::from_be_bytes).map_err(|_| unread)?;
        let points = usize::from(track[35]);
        // (A time past all times.)
        if points == 0 || !(0..1 << 40).contains(&starts) {
            return Err(unread);
        }
        let mut tags = Dict::default();
        tags.set(b"title", super::dict::until_zero(&track[9..21]))?;
        beside.mark(Mark { id: i64::from(track[8]), clock: rate, starts, ends: None, tags })?;
        at += 36 + points * 12;
    }
    Ok(())
}

/// A frame's header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Frame {
    /// Whether its number is a sample's, as the blocks may differ in length.
    by_sample: bool,
    number: u64,
    /// In samples.
    block: u64,
    rate: u64,
    channels: u64,
    /// 0 where it leaves it to the file.
    depth: u64,
}

impl Frame {
    /// The frame that `data` starts with, by FFmpeg's tests of one.
    fn read(data: &[u8]) -> Option<Self> {
        let mut bits = Bits::new(data);
        if bits.bits(15)? != 0x7FFC {
            return None;
        }
        let by_sample = bits.bit()?;
        let (block, rate) = (bits.bits(4)?, bits.bits(4)?);
        let channels = match bits.bits(4)? {
            alone @ 0..8 => alone + 1,
            8..11 => 2,
            _ => return None,
        };
        let depth = [Some(0), Some(8), Some(12), None, Some(16), Some(20), Some(24), Some(32)][bits.bits(3)? as usize]?;
        if bits.bit()? {
            return None;
        }
        let first = bits.bits(8)?;
        let more = match first {
            0..0x80 => 0,
            0xC0..0xFF => (first as u8).leading_ones() - 1,
            _ => return None,
        };
        let mut number = if more == 0 { first } else { first & (0x3F >> more) };
        for _ in 0..more {
            let next = bits.bits(8)?;
            if next >> 6 != 2 {
                return None;
            }
            number = number << 6 | next & 0x3F;
        }
        let block = match block {
            0 => return None,
            1 => 192,
            2..=5 => 576 << (block - 2),
            6 => bits.bits(8)? + 1,
            7 => bits.bits(16)? + 1,
            _ => 256 << (block - 8),
        };
        let rate = match rate {
            12 => bits.bits(8)? * 1000,
            13 => bits.bits(16)?,
            14 => bits.bits(16)? * 10,
            15 => return None,
            _ => [0, 88_200, 176_400, 192_000, 8000, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000, 96_000]
                [rate as usize],
        };
        let size = data.len() - bits.left() / 8;
        bits.skip(8)?;
        let sum = data.get(..=size)?.iter().fold(0u8, |sum, byte| {
            (0..8).fold(sum ^ byte, |sum, _| if sum & 0x80 != 0 { sum << 1 ^ 7 } else { sum << 1 })
        });
        // How its first channel is packed.
        let packed = bits.bits(7)?;
        let known = matches!(packed, 0 | 1 | 8..=12 | 32..=63);
        (sum == 0 && known).then_some(Self { by_sample, number, block, rate, channels, depth })
    }

    /// Whether `next` goes on from it.
    fn goes_on(&self, next: &Self) -> bool {
        let number = self.number + if self.by_sample { self.block } else { 1 };
        let same = Self { number, block: next.block, ..*self };
        *next == same
    }
}

/// When the first frame, which is at `at`, starts, in samples.
fn first_time(window: &mut Window, mut at: u64, info: &Info) -> Sure<i64> {
    let missing = Unsure("no frame of FLAC");
    let head = window.up_to(at, MOST_HEADER).ok_or(missing)?;
    let first = Frame::read(head).ok_or(missing)?;
    if first.rate != info.rate || first.channels != info.channels || !(first.depth == 0 || first.depth == info.depth) {
        return Err(Unsure("a frame that isn't what the file says"));
    }
    let time = |frame: &Frame| frame.number.checked_mul(if frame.by_sample { 1 } else { first.block });
    let starts = time(&first).filter(|time| *time < 1 << 40).ok_or(Unsure("a time past all times"))?;
    let most = (info.most.max(first.block) * info.channels * (info.depth + 1) / 8 + 256).min(MOST_FRAME) as usize;
    let (mut frame, mut count, mut enough) = (first, 1, None);
    while enough.is_none_or(|enough| at <= enough) {
        // The last, which the file ends with.
        if time(&frame).is_some_and(|time| time + frame.block >= starts + info.samples) {
            break;
        }
        let data = window.up_to(at, most + MOST_HEADER).ok_or(missing)?;
        let (size, next) = frame.size(data)?;
        at += size as u64;
        frame = next;
        count += 1;
        if count == FRAMES {
            enough = Some(at + READ_PAST);
        }
    }
    // (One alone is given no time.)
    if count > 1 { Ok(starts as i64) } else { Err(Unsure("a single frame of FLAC")) }
}

impl Frame {
    /// The bytes of this frame, which `data` starts with, and the next one.
    fn size(&self, data: &[u8]) -> Sure<(usize, Frame)> {
        let (mut from, mut sum, mut others) = (0, 0, 0);
        let mut at = 2;
        while let Some(found) = data.get(at..).and_then(|left| left.iter().position(|byte| *byte == 0xFF)) {
            at += found;
            let next = data.get(at + 1).filter(|byte| **byte & 0xFE == 0xF8).and_then(|_| Frame::read(&data[at..]));
            if let Some(next) = next {
                sum = check(sum, &data[from..at]);
                from = at;
                if sum == 0 && self.goes_on(&next) {
                    return Ok((at, next));
                }
                others += 1;
                if others > MOST_FALSE {
                    break;
                }
            }
            at += 1;
        }
        Err(Unsure("a frame of FLAC that isn't whole"))
    }
}

/// The frames' checksum (CRC-16, 0x8005) by every byte, for eight at a time.
const CHECKS: [[u16; 256]; 8] = {
    let mut tables = [[0u16; 256]; 8];
    let mut byte = 0;
    while byte < 256 {
        let mut sum = (byte as u16) << 8;
        let mut bit = 0;
        while bit < 8 {
            sum = if sum & 0x8000 != 0 { sum << 1 ^ 0x8005 } else { sum << 1 };
            bit += 1;
        }
        tables[0][byte] = sum;
        byte += 1;
    }
    let mut table = 1;
    while table < 8 {
        let mut byte = 0;
        while byte < 256 {
            let before = tables[table - 1][byte];
            tables[table][byte] = before << 8 ^ tables[0][(before >> 8) as usize];
            byte += 1;
        }
        table += 1;
    }
    tables
};

/// The checksum of what had `sum`, followed by `data`.
fn check(mut sum: u16, data: &[u8]) -> u16 {
    let (eights, rest) = data.as_chunks::<8>();
    for eight in eights {
        let first = u16::from_be_bytes([eight[0], eight[1]]) ^ sum;
        sum = CHECKS[7][usize::from(first >> 8)] ^ CHECKS[6][usize::from(first & 0xFF)];
        for (byte, table) in eight[2..].iter().zip(CHECKS[..6].iter().rev()) {
            sum ^= table[usize::from(*byte)];
        }
    }
    rest.iter().fold(sum, |sum, byte| sum << 8 ^ CHECKS[0][usize::from(sum >> 8 ^ u16::from(*byte))])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame of `block` samples of silence in two channels.
    fn frame(number: u8, filler: usize) -> Vec<u8> {
        let mut data = vec![0xFF, 0xF8, 0xC9, 0x18, number];
        let sum = data.iter().fold(0u8, |sum, byte| {
            (0..8).fold(sum ^ byte, |sum, _| if sum & 0x80 != 0 { sum << 1 ^ 7 } else { sum << 1 })
        });
        data.push(sum);
        data.extend(std::iter::repeat_n(0, filler));
        let sum = check(0, &data);
        data.extend(sum.to_be_bytes());
        data
    }

    #[test]
    fn frames_are_followed_by_their_checksums() {
        let (one, two) = (frame(0, 20), frame(1, 20));
        let read = Frame::read(&one).unwrap();
        assert_eq!((read.block, read.rate, read.channels, read.depth, read.number), (4096, 44_100, 2, 16, 0));
        let both = [one.clone(), two.clone()].concat();
        assert_eq!(read.size(&both), Ok((28, Frame { number: 1, ..read })));
        let mut damaged = both.clone();
        damaged[20] = 1;
        assert!(read.size(&damaged).is_err());
        assert!(read.size(&[one.clone(), frame(2, 20)].concat()).is_err(), "one is missing");
        assert!(read.size(&one).is_err());
        for end in 0..one.len().min(7) {
            assert_eq!(Frame::read(&one[..end]), None, "{end}");
        }
        for (at, byte) in [(1, 0xFA), (2, 0x09), (2, 0xCF), (3, 0xB8), (3, 0x16), (3, 0x19), (5, 0), (6, 4)] {
            let mut wrong = one.clone();
            wrong[at] = byte;
            assert_eq!(Frame::read(&wrong), None, "{at}");
        }
    }

    #[test]
    fn the_checksum_is_the_same_by_eights() {
        let data: Vec<u8> = (0..100u32).map(|n| (n * 37 % 251) as u8).collect();
        let slow = |data: &[u8]| data.iter().fold(0, |sum, byte| check(sum, &[*byte]));
        assert_eq!(check(0, b"123456789"), 0xFEE8);
        for end in 0..data.len() {
            assert_eq!(check(0, &data[..end]), slow(&data[..end]));
        }
    }

    #[test]
    fn speakers_are_taken_out_of_the_tags() {
        let said = |value: &[u8]| {
            let mut tags = Dict::default();
            tags.set(SPEAKERS.as_bytes(), value).unwrap();
            (speakers(&mut tags), tags.is_empty())
        };
        assert_eq!(said(b"0x60F"), (Ok(Some(0x60F)), true));
        assert_eq!(said(b"0x0"), (Ok(None), false));
        assert!(said(b"63").0.is_err() && said(b"0x").0.is_err() && said(b"0x1F ").0.is_err());
    }
}
