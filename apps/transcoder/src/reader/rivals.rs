// SPDX-License-Identifier: AGPL-3.0-only
//! What FFmpeg takes a file for that has no mark of its format at its start,
//! as an MP3 hasn't. It asks each of its formats how much the first 2048
//! bytes look like it, then the first 4096 and so on, until one is sure
//! enough of itself and surer than all others.
//!
//! An MP3 is, once there are seven frames in what was read. What is made
//! certain here is that no other format is by then: those that go by more
//! than how a file starts look through it for marks, which are looked for
//! here too, or for a pattern that no sound has by chance (a hundred packets
//! of AC-3 in a row).

use super::bits::Window;
use super::{Sure, Unsure};

/// The first and the last of the stretches looked at.
const FIRST: u64 = 2048;
const LAST: u64 = 1 << 20;

/// How sure another format must be of itself to be taken, or to leave FFmpeg
/// undecided.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Enough {
    /// More than a guess.
    Guess,
    /// As sure as the name's format is, where the tags fill all that is read.
    Name,
    /// As sure as an MP3 of seven frames is.
    Frames,
}

/// Makes sure that FFmpeg takes the file for what its name says. It has ID3
/// tags at `places`, and then an MP3 whose seventh frame is at `seventh`, or
/// a FLAC, which has a mark to be known by.
pub fn is_as_named(window: &mut Window, places: &[(u64, u64)], seventh: Option<u64>) -> Sure<()> {
    let mut size = FIRST;
    loop {
        let end = size.min(window.len());
        // FFmpeg passes over the tags that are all there.
        let mut from = 0;
        let mut inside = None;
        for &(start, until) in places {
            if end > until + 16 {
                from = until;
            } else {
                inside = Some((start, until - start >= LAST));
                break;
            }
        }
        let enough = match (inside, seventh) {
            // It reads on for the rest of a tag, unless that is too long.
            (Some((_, false)), _) => None,
            (Some((start, true)), _) => {
                from = start;
                Some(Enough::Name)
            }
            (None, None) => {
                let data = window.up_to(from, (end - from) as usize).ok_or(Unsure("no start of the file"))?;
                return if may_be_ts(data) { Err(Unsure("a file of packets")) } else { Ok(()) };
            }
            (None, Some(seventh)) if seventh + 4 < end => Some(Enough::Frames),
            (None, Some(_)) => Some(Enough::Guess),
        };
        if let Some(enough) = enough {
            let data = window.up_to(from, (end - from) as usize).ok_or(Unsure("no start of the file"))?;
            if has_rival(data, enough) {
                return Err(Unsure("a file that may be taken for something else"));
            }
            if enough != Enough::Guess {
                return Ok(());
            }
        }
        if size == LAST || end < size {
            return Err(Unsure("a file whose sound starts too far in"));
        }
        size *= 2;
    }
}

/// Whether another format may be sure `enough` of itself by `data`.
fn has_rival(data: &[u8], enough: Enough) -> bool {
    // A program stream is as sure as an MP3 by the starts of its packs and
    // systems, two at least.
    let is_program = |code: u8| matches!(code, 0xBA | 0xBB);
    let may_be_coded = if enough == Enough::Frames {
        codes(data).filter(|(code, _)| is_program(*code)).nth(1).is_some()
    } else {
        // Before that, video with such codes may be surer, each format with a
        // code that starts all of it, and another.
        let is_first = |(code, next): (u8, u8)| match code {
            // MPEG-1 and 2, and China's AVS; MPEG-4's layers; VC-1.
            0xB0 | 0xB3 | 0x20..=0x2F | 0x0F => true,
            // H.264's and HEVC's parameters; and VVC's.
            0x07 | 0x47 | 0x67 | 0x40 => true,
            0x00..=0x3F if next >> 3 == 15 => true,
            // A program stream's parts.
            0xBD | 0xC0..=0xEF | 0xFD => true,
            _ => is_program(code),
        };
        codes(data).nth(1).is_some() && codes(data).any(is_first)
    };
    if may_be_coded || may_be_ts(data) {
        return true;
    }
    enough != Enough::Frames && (may_be_h26x(data) || may_be_gsm(data))
}

/// The two bytes that follow each `00 00 01`.
fn codes(data: &[u8]) -> impl Iterator<Item = (u8, u8)> {
    let mut at = 2;
    std::iter::from_fn(move || {
        while let Some(&byte) = data.get(at) {
            let here = at;
            at += match byte {
                0 => 1,
                1 if data[here - 1] == 0 && data[here - 2] == 0 => {
                    at += 3;
                    let byte = |at: usize| data.get(at).copied().unwrap_or_default();
                    return Some((byte(here + 1), byte(here + 2)));
                }
                _ => 3,
            };
        }
        None
    })
}

/// Whether enough packets of a transport stream may start here with its
/// mark: seven in ten.
fn may_be_ts(data: &[u8]) -> bool {
    const SIZES: [usize; 3] = [188, 192, 204];
    const BLOCK: usize = 100;
    let count = data.len() / SIZES[2];
    if count < 10 {
        return false;
    }
    let mut marked = 0;
    for first in (0..count).step_by(BLOCK) {
        let packets = BLOCK.min(count - first);
        let most = SIZES.iter().map(|&size| {
            let mut places = [0u32; SIZES[2]];
            let block = &data[first * size..][..packets * size];
            for (at, _) in block.iter().enumerate().filter(|(_, byte)| **byte == 0x47) {
                places[at % size] += 1;
            }
            places.into_iter().max().unwrap_or_default()
        });
        marked += most.max().unwrap_or_default();
    }
    marked as usize * 10 / count > 6
}

/// Whether there may be enough of H.263's or H.261's pictures.
fn may_be_h26x(data: &[u8]) -> bool {
    let mut h263 = 0;
    // H.261's groups of blocks, by whether each is the one that follows, with
    // every number (1 to 12) or every other (1, 3, 5), after the picture's 0.
    let (mut right, mut wrong, mut next, mut every) = (0, 0, Some(0), false);
    for (at, pair) in data.windows(2).enumerate().filter(|(_, pair)| pair[0] == 0) {
        if pair[1] == 0 {
            h263 += usize::from(data.get(at + 2).is_some_and(|byte| byte >> 2 == 0x20));
            continue;
        }
        // Fifteen zeros and a one, at any bit, and the four bits after them.
        let start = at.saturating_sub(1);
        let bits = (start..start + 8).fold(0u64, |bits, at| bits << 8 | u64::from(data.get(at).copied().unwrap_or(0)));
        let code = (bits >> (24 + pair[1].ilog2())) as u32;
        if code >> 16 == 1 {
            let group = code >> 12 & 15;
            if next == Some(group) {
                right += 1
            } else {
                wrong += 1
            }
            if group == 0 {
                every = code & 8 != 0;
            }
            next = match (every, group) {
                (true, 12) | (false, 5) => Some(0),
                (true, 0..12) | (false, 0) => Some(group + 1),
                (false, 1 | 3) => Some(group + 2),
                _ => None,
            };
        }
    }
    h263 > 3 || right > 2 * wrong + 6
}

/// Whether nearly all of every 33 bytes start as GSM's do.
fn may_be_gsm(data: &[u8]) -> bool {
    let all = data.len().div_ceil(33);
    let marked = data.iter().step_by(33).filter(|byte| **byte >> 4 == 0xD).count();
    marked / 32 >= (all - marked).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(data: &[u8]) -> [bool; 3] {
        [Enough::Guess, Enough::Name, Enough::Frames].map(|enough| has_rival(data, enough))
    }

    #[test]
    fn start_codes_make_a_rival() {
        let with = |code: &[u8]| [&[0xFF, 0xFB, 0x90][..], code, &[0x55; 50]].concat();
        assert_eq!(all(&with(&[])), [false; 3]);
        assert_eq!(all(&with(&[0, 0, 1, 0xBA])), [false; 3], "one may be by chance");
        assert_eq!(all(&with(&[0, 0, 1, 0xBA, 0, 0, 1, 0xBB])), [true; 3]);
        assert_eq!(all(&with(&[0, 0, 0, 0, 1, 0xB0, 0, 0, 1, 0xB6])), [true, true, false]);
        assert_eq!(all(&with(&[0, 0, 1, 0, 0, 1, 0xA4].repeat(20))), [false; 3], "LAME's silent frames");
        assert_eq!(all(&with(&[0, 0, 1, 0xFF, 0, 0, 1, 0xFF])), [false; 3], "text in UTF-16");
        let codes = |data: &[u8]| codes(data).map(|(code, _)| code).collect::<Vec<_>>();
        assert_eq!(codes(&[0, 0, 1, 2, 0, 0, 1, 0, 0, 1, 7, 1, 0, 0, 1]), [2, 0, 7, 0]);
    }

    #[test]
    fn packets_make_a_rival() {
        let stream = |size: usize, count: usize, every: usize| {
            let mut data = vec![0x55; size * count];
            (0..count).filter(|n| n % every == 0).for_each(|n| data[n * size + 7] = 0x47);
            data
        };
        assert_eq!(all(&stream(188, 300, 1)), [true; 3]);
        assert_eq!(all(&stream(204, 300, 1)), [true; 3]);
        assert_eq!(all(&stream(188, 300, 3)), [false; 3]);
        assert_eq!(all(&vec![0x47; 4000]), [true; 3]);
        assert_eq!(all(&stream(188, 9, 1)), [false; 3], "too few");
    }

    #[test]
    fn pictures_make_a_rival() {
        assert!(may_be_h26x(&[0, 0, 0x80, 2].repeat(4)) && !may_be_h26x(&[0, 0, 0x80, 2].repeat(3)));
        // H.261's groups one after the other, and the ends of silent frames.
        let groups = |numbers: &[u8]| numbers.iter().flat_map(|n| [0, 0, 1, n << 4 | 5]).collect::<Vec<_>>();
        assert!(may_be_h26x(&groups(&[0, 1, 3, 5, 0, 1, 3, 5])));
        assert!(!may_be_h26x(&groups(&[0, 1, 3, 5, 10, 1, 3, 5])) && !may_be_h26x(&groups(&[0, 10].repeat(20))));
        assert!(!may_be_h26x(&[0, 0, 0, 0xFF, 0xFB, 0x90, 0x64].repeat(40)));
        assert!(may_be_gsm(&[0xD5].repeat(3000)) && !may_be_gsm(&[0x55].repeat(3000)) && !may_be_gsm(&[0xD5]));
    }
}
