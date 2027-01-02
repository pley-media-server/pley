// SPDX-License-Identifier: AGPL-3.0-only
//! Dolby TrueHD's access units, and the headers with which a stream can
//! start, its major syncs.

use super::bits::Bits;
use super::layout::{BC, BL, BR, FC, FLC, FRC, LFE, SL, SR, STEREO, TC, TFC, TFL, TFR};

/// How much of a unit its headers take at most.
pub const HEAD: u64 = 96;
const SYNC: [u8; 4] = [0xF8, 0x72, 0x6F, 0xBA];
/// The speakers of each bit of a channel assignment, the first ones last.
/// (The others aren't read.)
const SPEAKERS: [u64; 9] = [STEREO, FC, LFE, SL | SR, TFL | TFR, FLC | FRC, BL | BR, BC, TC];
const VERTICAL_CENTER: usize = 11;

/// What a major sync says of the stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    pub rate: u64,
    pub speakers: u64,
    /// Said of one whose units are all as long.
    pub bit_rate: Option<u64>,
    /// It has Dolby Atmos.
    pub atmos: bool,
    /// Samples in a unit.
    pub samples: u64,
    streams: u64,
}

impl Config {
    /// Reads a unit of `size` bytes that `head` starts, which must have a
    /// major sync.
    pub fn read(head: &[u8], size: u64) -> Option<Self> {
        let sync = head.get(4..)?;
        if length(head)? != size || !starts(head) {
            return None;
        }
        let more = if sync.get(25)? & 1 == 1 { 2 + usize::from(sync.get(26)? >> 4) * 2 } else { 0 };
        let sync = sync.get(..28 + more)?;
        if sync.len() as u64 + 4 > size || !intact(sync) {
            return None;
        }
        let mut bits = Bits::new(&sync[4..]);
        let code = bits.bits(4)?;
        let rate = if code & 8 != 0 { 44_100 } else { 48_000 } << (code & 7);
        if code & 7 > 2 {
            return None;
        }
        // (What each of them is mixed down for.)
        bits.skip(8)?;
        let six = speakers(bits.bits(5)?)?;
        bits.skip(2)?;
        let eight = speakers(bits.bits(13)?)?;
        bits.skip(48)?;
        let varies = bits.bit()?;
        let peak = (bits.bits(15)? * rate + 8) >> 4;
        let streams = bits.bits(4)?;
        bits.skip(4)?;
        let atmos = streams == 4 && bits.bit()?;
        // What is decoded is the largest: of one alone, both say the same.
        let fits = match streams {
            1 => six == eight && (six == STEREO || six == FC),
            2 => eight != 0,
            3 | 4 => six != 0,
            _ => false,
        };
        fits.then_some(Self {
            rate,
            speakers: if eight != 0 { eight } else { six },
            bit_rate: (!varies && peak > 0).then_some(peak),
            atmos,
            samples: 40 << (code & 7),
            streams,
        })
    }

    /// Whether the unit of `size` bytes that `head` starts goes on with this
    /// stream: it is whole, and says the same if it has a major sync.
    pub fn goes_on(&self, head: &[u8], size: u64) -> bool {
        if starts(head) {
            return Self::read(head, size) == Some(*self);
        }
        length(head) == Some(size) && self.balanced(head).unwrap_or(false)
    }

    /// Whether the first bits of a unit without a major sync fit the rest of
    /// its headers.
    fn balanced(&self, head: &[u8]) -> Option<bool> {
        let mut sum = head.get(..4)?.iter().fold(0, |sum, byte| sum ^ byte);
        let mut at = 4;
        for _ in 0..self.streams {
            let size = if head.get(at)? & 0x80 != 0 { 4 } else { 2 };
            sum = head.get(at..at + size)?.iter().fold(sum, |sum, byte| sum ^ byte);
            at += size;
        }
        Some((sum >> 4 ^ sum) & 0xF == 0xF)
    }
}

/// Whether the unit that `head` starts has a major sync.
pub fn starts(head: &[u8]) -> bool {
    head.get(4..8) == Some(&SYNC)
}

/// How long a unit says it is, in bytes.
fn length(head: &[u8]) -> Option<u64> {
    let &[high, low] = head.first_chunk::<2>()?;
    Some(u64::from(u16::from_be_bytes([high, low]) & 0xFFF) * 2)
}

/// The speakers of a channel assignment.
fn speakers(assigned: u64) -> Option<u64> {
    let mut all = 0;
    for bit in (0..13).filter(|bit| assigned >> bit & 1 == 1) {
        all |= if bit == VERTICAL_CENTER { TFC } else { *SPEAKERS.get(bit)? };
    }
    Some(all)
}

/// Whether a major sync's check sum says it is as it was written.
fn intact(sync: &[u8]) -> bool {
    let (data, sums) = sync.split_at(sync.len() - 4);
    let sum = data.iter().fold(0u16, |sum, byte| {
        (0..8).fold(sum ^ u16::from(*byte) << 8, |sum, _| sum << 1 ^ if sum & 0x8000 != 0 { 0x2D } else { 0 })
    });
    sum ^ u16::from_be_bytes([sums[0], sums[1]]) == u16::from_be_bytes([sums[2], sums[3]])
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::fuzz::{self, Bytes};

    /// A unit of 5.1 at 48 kHz with a major sync, and one that follows it:
    /// their headers, in units of as many bytes.
    pub fn units() -> [Vec<u8>; 2] {
        let mut first = vec![0; 40];
        first[1] = 20;
        first[4..8].copy_from_slice(&SYNC);
        // 5.1, in both channel assignments.
        first[9..12].copy_from_slice(&[0x07, 0x80, 0x0F]);
        first[18..20].copy_from_slice(&[0x83, 0x0A]);
        first[20] = 0x30;
        let sum = first[4..28].iter().fold(0u16, |sum, byte| {
            (0..8).fold(sum ^ u16::from(*byte) << 8, |sum, _| sum << 1 ^ if sum & 0x8000 != 0 { 0x2D } else { 0 })
        });
        first[30..32].copy_from_slice(&sum.to_be_bytes());
        let mut second = vec![0; 20];
        second[..10].copy_from_slice(&[0, 10, 1, 2, 0x40, 1, 0x40, 2, 0x40, 3]);
        let sum = second[..10].iter().fold(0, |sum, byte| sum ^ byte);
        second[0] = ((sum >> 4 ^ sum) & 0xF ^ 0xF) << 4;
        [first, second]
    }

    #[test]
    fn a_stream_is_read() {
        let [first, second] = units();
        let config = Config::read(&first, 40).unwrap();
        assert_eq!((config.rate, config.samples), (48_000, 40));
        assert_eq!(config.speakers, STEREO | FC | LFE | SL | SR);
        assert_eq!((config.bit_rate, config.atmos), (None, false));
        assert!(config.goes_on(&first, 40) && config.goes_on(&second, 20));
        assert!(!config.goes_on(&second, 22), "not as long as it says");
        let mut damaged = second;
        damaged[5] ^= 1;
        assert!(!config.goes_on(&damaged, 20));
        let mut damaged = first;
        damaged[10] ^= 1;
        assert_eq!(Config::read(&damaged, 40), None, "its check sum is another");
    }

    #[test]
    fn hostile_input_is_refused_or_read() {
        let config = Config::read(&units()[0], 40).unwrap();
        fuzz::check(
            "TrueHD's units",
            3000,
            |rng| {
                let valid = rng.pick(&units()).clone();
                Bytes(rng.mutate(&valid))
            },
            |_| 1 << 20,
            move |data| {
                let size = data.0.len() as u64;
                let _ = (Config::read(&data.0, size), config.goes_on(&data.0, size));
            },
        );
    }
}
