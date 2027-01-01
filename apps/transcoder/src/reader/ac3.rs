// SPDX-License-Identifier: AGPL-3.0-only
//! The headers of AC-3's and E-AC-3's frames (ATSC A/52, ETSI TS 102 366).

use super::bits::Bits;
use super::layout::{BC, BL, BR, FC, FL, FLC, FR, FRC, LFE, SL, SR, STEREO};

const SYNC: u64 = 0x0B77;
const RATES: [u64; 3] = [48_000, 44_100, 32_000];
/// AC-3's bit rates, in kb/s.
const BIT_RATES: [u64; 19] = [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 576, 640];
/// The speakers of each channel mode, the first of which is two sounds.
const MODES: [u64; 8] =
    [STEREO, FC, STEREO, FL | FC | FR, STEREO | BC, FL | FC | FR | BC, STEREO | SL | SR, FL | FC | FR | SL | SR];

/// What a packet of AC-3 or E-AC-3 says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Packet {
    /// It is E-AC-3.
    pub enhanced: bool,
    pub rate: u64,
    pub speakers: u64,
    pub bit_rate: u64,
    /// What the sound is for: 0 for a main one.
    pub service: u64,
    /// E-AC-3 with Dolby Atmos.
    pub atmos: bool,
    /// How many samples it is.
    pub samples: u64,
}

/// A frame's header.
struct Frame {
    enhanced: bool,
    /// It adds to the frame before it.
    dependent: bool,
    size: usize,
    rate: u64,
    bit_rate: u64,
    blocks: u64,
    speakers: u64,
    /// The speakers a dependent frame's are for.
    added: u64,
    service: u64,
    atmos: bool,
}

impl Packet {
    /// Reads `packet`, which must be frames from its first byte to its last:
    /// one, or an independent one and one that adds channels to it.
    pub fn read(packet: &[u8]) -> Option<Self> {
        let first = Frame::read(packet)?;
        let (frame, rest) = packet.split_at_checked(first.size)?;
        if first.dependent || !intact(frame) {
            return None;
        }
        let whole = Packet {
            enhanced: first.enhanced,
            rate: first.rate,
            speakers: first.speakers,
            bit_rate: first.bit_rate,
            service: first.service,
            atmos: first.atmos,
            samples: first.blocks * 256,
        };
        if rest.is_empty() {
            return Some(whole);
        }
        let second = Frame::read(rest)?;
        let fits = second.dependent
            && first.enhanced
            && second.size == rest.len()
            && (second.rate, second.blocks) == (first.rate, first.blocks);
        if !fits || !intact(rest) {
            return None;
        }
        let speakers = first.speakers | second.added;
        (speakers.count_ones() <= 16).then_some(Packet {
            speakers,
            bit_rate: first.bit_rate + second.bit_rate,
            service: second.service,
            atmos: second.atmos,
            ..whole
        })
    }
}

/// Whether a frame's check sums say it is as it was written.
fn intact(frame: &[u8]) -> bool {
    let sum = frame[2..].iter().fold(0u16, |sum, byte| {
        (0..8).fold(sum ^ u16::from(*byte) << 8, |sum, _| sum << 1 ^ if sum & 0x8000 != 0 { 0x8005 } else { 0 })
    });
    sum == 0
}

impl Frame {
    fn read(data: &[u8]) -> Option<Self> {
        let mut bits = Bits::new(data);
        if bits.bits(16)? != SYNC {
            return None;
        }
        // Where both keep which of them it is.
        let mut ahead = bits.clone();
        ahead.skip(24)?;
        match ahead.bits(5)? {
            0..=10 => Self::plain(bits),
            11..=16 => Self::enhanced(bits),
            _ => None,
        }
    }

    fn plain(mut bits: Bits) -> Option<Self> {
        bits.skip(16)?;
        let rate = *RATES.get(bits.bits(2)? as usize)?;
        let size_code = bits.bits(6)?;
        let bit_rate = *BIT_RATES.get(size_code as usize / 2)?;
        let version = bits.bits(5)?;
        // An alternate syntax that only changes what is skipped here, and
        // half and quarter rates.
        let halved = version.max(8) - 8;
        let service = bits.bits(3)?;
        let mode = bits.bits(3)?;
        if mode & 1 != 0 && mode != 1 {
            bits.skip(2)?;
        }
        if mode & 4 != 0 {
            bits.skip(2)?;
        }
        if mode == 2 {
            bits.skip(2)?;
        }
        let low = bits.bit()?;
        // In words of 16 bits; 44.1 kHz's don't come out whole.
        let words = bit_rate * 96_000 / rate + if rate == 44_100 { size_code & 1 } else { 0 };
        Some(Frame {
            enhanced: false,
            dependent: false,
            size: words as usize * 2,
            rate: rate >> halved,
            bit_rate: (bit_rate * 1000) >> halved,
            blocks: 6,
            speakers: MODES[mode as usize] | if low { LFE } else { 0 },
            added: 0,
            service,
            atmos: false,
        })
    }

    fn enhanced(mut bits: Bits) -> Option<Self> {
        let kind = bits.bits(2)?;
        // Other programs, which aren't decoded, and a reserved kind.
        if kind == 3 || bits.bits(3)? != 0 {
            return None;
        }
        let size = (bits.bits(11)? + 1) * 2;
        // (Half rates aren't decoded.)
        let rate = *RATES.get(bits.bits(2)? as usize)?;
        let blocks = [1, 2, 3, 6][bits.bits(2)? as usize];
        let mode = bits.bits(3)?;
        let low = bits.bit()?;
        bits.skip(5)?;
        let sounds = if mode == 0 { 2 } else { 1 };
        let skip_if = |bits: &mut Bits, n: usize| -> Option<()> { if bits.bit()? { bits.skip(n) } else { Some(()) } };
        for _ in 0..sounds {
            bits.skip(5)?;
            skip_if(&mut bits, 8)?;
        }
        let dependent = kind == 1;
        let mut added = 0;
        if dependent && bits.bit()? {
            let map = bits.bits(16)?;
            for (place, speakers) in ADDED.iter().enumerate() {
                if map >> (15 - place) & 1 == 1 {
                    added |= speakers;
                }
            }
        }
        // How to mix it.
        if bits.bit()? {
            if mode > 2 {
                bits.skip(2)?;
                bits.skip(if mode & 1 != 0 { 6 } else { 0 })?;
                bits.skip(if mode & 4 != 0 { 6 } else { 0 })?;
            }
            if low {
                skip_if(&mut bits, 5)?;
            }
            if kind == 0 {
                for _ in 0..=sounds {
                    skip_if(&mut bits, 6)?;
                }
                match bits.bits(2)? {
                    1 => bits.skip(5)?,
                    2 => bits.skip(12)?,
                    3 => {
                        let bytes = bits.bits(5)? as usize + 2;
                        bits.skip(bytes * 8)?;
                    }
                    _ => {}
                }
                if mode < 2 {
                    for _ in 0..sounds {
                        skip_if(&mut bits, 14)?;
                    }
                }
                if bits.bit()? {
                    for _ in 0..blocks {
                        if blocks == 1 || bits.bit()? {
                            bits.skip(5)?;
                        }
                    }
                }
            }
        }
        // What it is.
        let mut service = 0;
        if bits.bit()? {
            service = bits.bits(3)?;
            bits.skip(2)?;
            bits.skip(if mode == 2 { 4 } else { 0 })?;
            bits.skip(if mode >= 6 { 2 } else { 0 })?;
            for _ in 0..sounds {
                skip_if(&mut bits, 8)?;
            }
            bits.skip(1)?;
        }
        if kind == 0 && blocks != 6 {
            bits.skip(1)?;
        }
        if kind == 2 && (blocks == 6 || bits.bit()?) {
            bits.skip(6)?;
        }
        let mut atmos = false;
        if bits.bit()? {
            let bytes = bits.bits(6)? as usize + 1;
            let mut more = bits.clone();
            bits.skip(bytes * 8)?;
            more.skip(7)?;
            atmos = more.bit()?;
        }
        Some(Frame {
            enhanced: true,
            dependent,
            size: size as usize,
            rate,
            bit_rate: 8 * size * rate / (blocks * 256),
            blocks,
            speakers: MODES[mode as usize] | if low { LFE } else { 0 },
            added,
            service,
            atmos,
        })
    }
}

/// The speakers each bit of a dependent frame's map is for, first to last.
/// Surround direct, wide and a second low one are past those named here.
const ADDED: [u64; 16] = [
    FL,
    FC,
    FR,
    SL,
    SR,
    FLC | FRC,
    BL | BR,
    BC,
    1 << 11,
    1 << 33 | 1 << 34,
    1 << 31 | 1 << 32,
    1 << 12 | 1 << 14,
    1 << 13,
    1 << 15 | 1 << 17,
    1 << 35,
    LFE,
];

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::fuzz::{self, Bytes};

    /// A frame of `size` bytes that starts with `head`, whole.
    pub fn frame(head: &[u8], size: usize) -> Vec<u8> {
        let mut frame = head.to_vec();
        frame.resize(size, 0);
        // Its last two bytes make the checksum come out as 0.
        for last in 0..=u16::MAX {
            frame[size - 2..].copy_from_slice(&last.to_be_bytes());
            if intact(&frame) {
                return frame;
            }
        }
        unreachable!("one of them does")
    }

    /// AC-3 in 5.1 at 224 kb/s, in stereo for the visually impaired at
    /// 64 kb/s, and E-AC-3 in 5.1 at 192 kb/s.
    pub const FILM: &[u8] = b"\x0b\x77\x00\x00\x16\x40\xeb\xf8\x40";
    const DESCRIBED: &[u8] = b"\x0b\x77\x00\x00\x08\x42\x40\x00\x00";
    const ENHANCED: &[u8] = b"\x0b\x77\x01\x7f\x3f\x87\xc0\x00\x20";

    #[test]
    fn packets_are_read() {
        let film = frame(FILM, 896);
        let packet = Packet::read(&film).unwrap();
        let speakers = FL | FC | FR | SL | SR | LFE;
        let whole = Packet {
            enhanced: false,
            rate: 48_000,
            speakers,
            bit_rate: 224_000,
            service: 0,
            atmos: false,
            samples: 1536,
        };
        assert_eq!(packet, whole);
        let described = Packet::read(&frame(DESCRIBED, 256)).unwrap();
        assert_eq!((described.service, described.speakers, described.bit_rate), (2, STEREO, 64_000));
        let enhanced = Packet::read(&frame(ENHANCED, 768)).unwrap();
        assert_eq!(enhanced, Packet { enhanced: true, bit_rate: 192_000, ..whole });
        // Two at once, one cut short, one with something after it, one that
        // was damaged.
        assert_eq!(Packet::read(&[&film[..], &film].concat()), None);
        assert_eq!(Packet::read(&film[..895]), None);
        assert_eq!(Packet::read(&[&film[..], &[0]].concat()), None);
        let mut damaged = film;
        damaged[500] = 1;
        assert_eq!(Packet::read(&damaged), None);
    }

    #[test]
    fn hostile_packets_are_refused_or_read() {
        let film = frame(FILM, 896);
        fuzz::check(
            "AC-3's packets",
            3000,
            move |rng| Bytes(rng.mutate(&film)),
            |_| 1 << 20,
            |data| {
                let _ = Packet::read(&data.0);
                let _ = Frame::read(&data.0);
            },
        );
    }
}
