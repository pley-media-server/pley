// SPDX-License-Identifier: AGPL-3.0-only
//! AAC's private data, and whether its frames add what that doesn't say:
//! HE-AAC's high frequencies (SBR), which double the sample rate and may make
//! a mono sound stereo (ISO/IEC 14496-3).

use super::bits::Bits;
use super::layout::{BC, BL, BR, FC, FRONT, LFE, SL, SR, STEREO};

const RATES: [u64; 13] =
    [96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000, 7_350];
const LOW_COMPLEXITY: u64 = 2;
const SBR: u64 = 5;
const STEREO_FROM_MONO: u64 = 29;

/// A low complexity sound's private data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    pub rate: u64,
    pub speakers: u64,
    /// The elements of a frame that may come after the first channels.
    channels: u64,
    /// It says that the frames have no SBR.
    plain: bool,
}

/// Samples in a frame.
pub const SAMPLES: u64 = 1024;

impl Config {
    /// Reads the private data (an `AudioSpecificConfig`) of AAC LC. `None`
    /// for other kinds, and for channels that it spells out.
    pub fn read(private: &[u8]) -> Option<Self> {
        let mut bits = Bits::new(private);
        if bits.bits(5)? != LOW_COMPLEXITY {
            return None;
        }
        let rate = *RATES.get(bits.bits(4)? as usize)?;
        let channels = bits.bits(4)?;
        let speakers = match channels {
            1 => FC,
            2 => STEREO,
            3 => FRONT,
            4 => FRONT | BC,
            5 => FRONT | BL | BR,
            6 => FRONT | LFE | BL | BR,
            7 => FRONT | LFE | SL | SR | BL | BR,
            _ => return None,
        };
        // Frames of 1024 samples, that no other coder's are needed for, and
        // no extension.
        let mut ahead = bits.clone();
        if ahead.bits(3)? != 0 {
            return None;
        }
        // FFmpeg looks for what was added to the format later from here.
        bits.skip(1)?;
        let mut plain = false;
        while bits.left() > 15 {
            let mut ahead = bits.clone();
            if ahead.bits(11)? != 0x2B7 {
                bits.skip(1)?;
                continue;
            }
            if ahead.bits(5)? != SBR || ahead.bit()? {
                return None;
            }
            plain = true;
            break;
        }
        Some(Config { rate, speakers, channels, plain })
    }

    /// Whether `first`, the first frame, surely has no SBR. (Where the private
    /// data doesn't say, a sound at half the usual rates is likely to have
    /// it: of those, only a decoder is sure.)
    pub fn is_plain(&self, first: &[u8]) -> bool {
        self.plain || (self.rate > 24_000 && !may_have_sbr(first, self.channels))
    }
}

/// The profile, the rate and the channels that AAC's private data says, of
/// any kind, for a player to go by. `None` for what it doesn't say.
pub fn kind(private: &[u8]) -> Option<(Option<&'static str>, u64, Option<u64>)> {
    let mut bits = Bits::new(private);
    let kind = bits.bits(5)?;
    let mut rate = || match bits.bits(4)? {
        15 => bits.bits(24),
        nth => RATES.get(nth as usize).copied(),
    };
    let core = rate()?;
    let channels = match bits.bits(4)? {
        n @ 1..=6 => Some(n),
        7 => Some(8),
        _ => None,
    };
    // HE-AAC says the rate it comes out at next. (LC that doesn't say it has
    // more may have it all the same: only its frames tell.)
    match kind {
        SBR | STEREO_FROM_MONO => {
            let rate = match bits.bits(4)? {
                15 => bits.bits(24)?,
                nth => *RATES.get(nth as usize)?,
            };
            let both = kind == STEREO_FROM_MONO;
            Some((Some(if both { "HE-AACv2" } else { "HE-AAC" }), rate, if both { Some(2) } else { channels }))
        }
        _ => Some((None, core, channels)),
    }
}

// A frame's elements, by the three bits they start with.
const PAIR: u64 = 1;
const LOW: u64 = 3;
const DATA: u64 = 4;
const FILL: u64 = 6;
const END: u64 = 7;

/// Whether `frame` may have SBR: the data of its channels can't be told from
/// other elements without decoding it, so every place in it where an element
/// with SBR fits, with what comes after that, counts for one.
fn may_have_sbr(frame: &[u8], channels: u64) -> bool {
    // (Another format's header, zeros after its end, or too much to look
    // through.)
    let adts = frame.len() > 1 && frame[0] == 0xFF && frame[1] & 0xF6 == 0xF0;
    if frame.len() < 2 || frame.len() > 8192 || frame.last() == Some(&0) || adts {
        return true;
    }
    let peek = |at: usize, n: u32| {
        let mut bits = Bits::new(frame);
        bits.skip(at)?;
        bits.bits(n)
    };
    // It ends with an end element, in the last byte or the one before: what
    // fills that byte up needn't be zeros.
    let size = frame.len() * 8;
    let ends = |at: usize| at + 10 >= size && peek(at, 3) == Some(END);
    if !(size - 10..size).any(ends) {
        return true;
    }
    (0..size).any(|at| {
        peek(at, 3) == Some(FILL)
            && filled(&peek, at).is_some_and(|(payload, after)| {
                // SBR, or how loud it may get, which SBR may follow.
                let kind = peek(payload, 4);
                payload < after && matches!(kind, Some(11 | 13 | 14)) && goes_on(&peek, after, size, channels)
            })
    })
}

/// The payload and the end of the fill element at `at`.
fn filled(peek: &impl Fn(usize, u32) -> Option<u64>, at: usize) -> Option<(usize, usize)> {
    let count = peek(at + 3, 4)? as usize;
    let (payload, count) = if count == 15 { (at + 15, peek(at + 7, 8)? as usize + 14) } else { (at + 7, count) };
    Some((payload, payload + count * 8))
}

/// Whether a frame of `size` bits may go on at `at` to its end: with more
/// channels, or with fill and data elements up to there.
fn goes_on(peek: &impl Fn(usize, u32) -> Option<u64>, mut at: usize, size: usize, channels: u64) -> bool {
    for _ in 0..32 {
        if peek(at, 3) == Some(END) {
            return at + 10 >= size;
        }
        let Some(head) = peek(at, 7) else { return false };
        let (kind, place) = (head >> 4, head & 15);
        at = match kind {
            FILL => match filled(peek, at) {
                Some((_, after)) => after,
                None => return false,
            },
            DATA => {
                let Some(aligned) = peek(at + 7, 1) else { return false };
                let Some(mut count) = peek(at + 8, 8) else { return false };
                let mut data = at + 16;
                if count == 255 {
                    let Some(more) = peek(at + 16, 8) else { return false };
                    count += more;
                    data += 8;
                }
                if aligned == 1 {
                    data = data.next_multiple_of(8);
                }
                data + count as usize * 8
            }
            // Channels after those before it, which a mono sound has none
            // of, and a stereo one only as two single ones.
            PAIR => return channels > 2 && place <= 2,
            0 => return channels > 1 && place <= 1,
            LOW => return channels > 5 && place == 0,
            // (Nobody writes channels coupled to others, or a layout within
            // the frame, which the private data would have.)
            _ => return false,
        };
    }
    // (As good as endless.)
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fuzz::{self, Bytes};

    fn bytes(bits: &str) -> Vec<u8> {
        let mut bits: String = bits.chars().filter(|c| *c != ' ').collect();
        while !bits.len().is_multiple_of(8) {
            bits.push('0');
        }
        bits.as_bytes().chunks(8).map(|b| b.iter().fold(0, |n, c| n << 1 | (c - b'0'))).collect()
    }

    #[test]
    fn private_data_is_read() {
        let config = Config::read(&[0x11, 0x90]).unwrap();
        assert_eq!((config.rate, config.speakers, config.plain), (48_000, STEREO, false));
        // FFmpeg's own says that there is no SBR.
        assert!(Config::read(&[0x11, 0x90, 0x56, 0xE5, 0x00]).unwrap().plain);
        // One that says there is, HE-AAC, and a layout spelled out.
        assert_eq!(Config::read(&[0x11, 0x90, 0x56, 0xE5, 0x80]), None);
        assert_eq!(Config::read(&[0x2B, 0x11, 0x88, 0x00]), None);
        assert_eq!(Config::read(&[0x11, 0x80]), None);
        for length in 0..2 {
            assert_eq!(Config::read(&[0x11, 0x90][..length]), None);
        }
    }

    #[test]
    fn sbr_in_the_first_frame_is_found() {
        let stereo = Config::read(&[0x11, 0x90]).unwrap();
        let channels = "001 0000 0101010101010101";
        let sbr = "110 0010 1101 000000000000";
        let silence = "110 0010 0000 000000000000";
        assert!(stereo.is_plain(&bytes(&format!("{channels} 111"))));
        assert!(stereo.is_plain(&bytes(&format!("{channels} {silence} 111"))));
        assert!(!stereo.is_plain(&bytes(&format!("{channels} {sbr} 111"))));
        assert!(!stereo.is_plain(&bytes(&format!("{channels} {sbr} {silence} 111"))));
        // What fills the last byte up may be anything.
        assert!(!stereo.is_plain(&bytes(&format!("{channels} {sbr} 111 11"))));
        // One that doesn't end as it should isn't certain, nor one of none.
        assert!(!stereo.is_plain(&bytes(channels)));
        assert!(!stereo.is_plain(&[]));
        assert!(!stereo.is_plain(&[0, 0, 0]));
        // At half the usual rate only the private data can say so.
        let low = Config::read(&[0x13, 0x88]).unwrap();
        assert!(!low.is_plain(&bytes(&format!("{channels} 111"))));
        assert!(Config::read(&[0x13, 0x88, 0x56, 0xE5, 0x00]).unwrap().is_plain(&[]));
    }

    #[test]
    fn hostile_frames_end() {
        for byte in [0xFF, 0xDB, 0x6D, 0xB6, 0x92, 0xC0, 0xC1] {
            let _ = may_have_sbr(&vec![byte; 8192], 2);
        }
        let limit = |_: &Bytes| 1 << 20;
        fuzz::check(
            "AAC's private data and frames",
            3000,
            |rng| Bytes(rng.bytes(2000)),
            limit,
            |data| {
                let _ = Config::read(&data.0);
                let _ = may_have_sbr(&data.0, 2);
            },
        );
    }
}
