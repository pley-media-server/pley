// SPDX-License-Identifier: AGPL-3.0-only
//! DTS (ETSI TS 102 114): its core, and the lossless sound of DTS-HD Master
//! Audio in the extension that follows it.

use super::bits::Bits;
use super::layout::{BC, BL, BR, FC, FL, FLC, FR, FRC, LFE, SL, SR, TC, TFC, TFL, TFR};

/// How much of a packet the core's header takes.
pub const HEAD: u64 = 18;
const CORE: u64 = 0x7FFE_8001;
const EXTENSION: [u8; 4] = [0x64, 0x58, 0x20, 0x25];
const LOSSLESS: u64 = 0x41A2_9547;
/// What follows lossless sound of DTS:X, and of its IMAX kind (without the
/// last bit).
const DTS_X: u32 = 0x0200_0850;
const DTS_X_IMAX: u32 = 0xF140_00D0;

const RATES: [u64; 16] =
    [0, 8000, 16_000, 32_000, 0, 0, 11_025, 22_050, 44_100, 0, 0, 12_000, 24_000, 48_000, 96_000, 192_000];
const EXTENSION_RATES: [u64; 16] = [
    8000, 16_000, 32_000, 64_000, 128_000, 22_050, 44_100, 88_200, 176_400, 352_800, 12_000, 24_000, 48_000, 96_000,
    192_000, 384_000,
];
/// The core's bit rates, in 100 bit/s. (The last three codes aren't rates.)
const BIT_RATES: [u64; 29] = [
    320, 560, 640, 960, 1120, 1280, 1920, 2240, 2560, 3200, 3840, 4480, 5120, 5760, 6400, 7680, 8960, 10_240, 11_520,
    12_800, 13_440, 14_080, 14_112, 14_720, 15_360, 19_200, 20_480, 30_720, 38_400,
];

/// DTS's own order of the speakers, and those FFmpeg gives each to. The
/// surround ones are at the back where there are wide ones in front.
const SPEAKERS: [u64; 20] = [FC, FL, FR, SL, SR, LFE, BC, BL, BR, SL, SR, FLC, FRC, TFL, TFC, TFR, LFE, FLC, FRC, TC];
const LOW: u32 = 1 << 5;
const WIDE: u32 = 0b11 << 17;
const FRONTS: u32 = 0b111;
const SURROUNDS: u32 = 0b11 << 3;
const BACK: u32 = 1 << 6;
/// The core's channel arrangements.
const MODES: [u32; 10] =
    [0b001, 0b110, 0b110, 0b110, 0b110, FRONTS, 0b110 | BACK, FRONTS | BACK, 0b110 | SURROUNDS, FRONTS | SURROUNDS];
/// How many channels each mix-down of the first channels has.
const MIXES: [u64; 7] = [1, 2, 2, 3, 3, 4, 4];

/// What a track's first packet says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Packet {
    pub rate: u64,
    pub speakers: u64,
    pub bit_rate: Option<u64>,
    pub profile: &'static str,
    /// How many samples it is.
    pub samples: u64,
}

impl Packet {
    /// Reads `packet`, which must be a core alone, or one with lossless
    /// sound after it.
    pub fn read(packet: &[u8]) -> Option<Self> {
        let core = Core::read(packet)?;
        let after = packet.get(core.size.next_multiple_of(4)..).unwrap_or_default();
        if packet.len() < core.size {
            return None;
        }
        if !after.is_empty() {
            return Self::lossless(&core, after);
        }
        (!core.extended).then_some(Self {
            rate: core.rate,
            speakers: speakers(core.speakers)?,
            bit_rate: core.bit_rate,
            profile: "DTS",
            samples: core.samples,
        })
    }

    /// How many samples a later packet is, of which only the head may be
    /// there.
    pub fn samples(&self, packet: &[u8]) -> Option<u64> {
        let core = Core::read(packet)?;
        let samples = core.samples * self.rate;
        samples.is_multiple_of(core.rate).then_some(samples / core.rate)
    }

    fn lossless(core: &Core, data: &[u8]) -> Option<Self> {
        let sound = Extension::read(data)?;
        let frame = Frame::read(sound.data, sound.one_to_one)?;
        // What is only the difference to the core needs one that fits, at
        // twice its rate where that is so.
        let doubled = frame.rate == 96_000 && core.rate == 48_000;
        let (rate, samples) = if doubled { (96_000, core.samples * 2) } else { (core.rate, core.samples) };
        // (Its surround speakers may be the core's under another name.)
        let sides = (frame.differences >> 6 & SURROUNDS) & core.speakers;
        let there = frame.differences & !(core.speakers | sides << 6) == 0;
        let fits = frame.differences == 0 || (there && (frame.rate, frame.samples) == (rate, samples));
        let speakers = speakers(frame.speakers).filter(|_| fits)?;
        let rate = frame.rate * frame.bands;
        let samples = core.samples * rate;
        samples.is_multiple_of(core.rate).then_some(Self {
            rate,
            speakers,
            bit_rate: None,
            profile: frame.profile,
            samples: samples / core.rate,
        })
    }
}

/// The header of a core.
struct Core {
    size: usize,
    samples: u64,
    rate: u64,
    bit_rate: Option<u64>,
    speakers: u32,
    /// There is more in it, such as another channel.
    extended: bool,
}

impl Core {
    fn read(data: &[u8]) -> Option<Self> {
        let mut bits = Bits::new(data.get(..HEAD as usize)?);
        if bits.bits(32)? != CORE {
            return None;
        }
        bits.skip(1)?;
        // A block is never short.
        if bits.bits(5)? != 31 {
            return None;
        }
        let checked = bits.bit()?;
        let blocks = bits.bits(7)? + 1;
        let size = bits.bits(14)? as usize + 1;
        let mode = bits.bits(6)? as usize;
        let rate = *RATES.get(bits.bits(4)? as usize)?;
        let bit_rate = BIT_RATES.get(bits.bits(5)? as usize).map(|rate| rate * 100);
        if !blocks.is_multiple_of(8) || size < 96 || rate == 0 || bits.bit()? {
            return None;
        }
        bits.skip(7)?;
        let extended = bits.bit()?;
        bits.skip(1)?;
        let low = bits.bits(2)?;
        bits.skip(1)?;
        if checked {
            bits.skip(16)?;
        }
        bits.skip(7)?;
        let depth = bits.bits(3)?;
        bits.skip(6)?;
        // Then the header of its channels starts.
        bits.skip(4)?;
        let channels = bits.bits(3)? + 1;
        let mut speakers = *MODES.get(mode)?;
        if low == 3 || matches!(depth, 4 | 7) || u64::from(speakers.count_ones()) != channels {
            return None;
        }
        if low != 0 {
            speakers |= LOW;
        }
        Some(Self { size, samples: blocks * 32, rate, bit_rate, speakers, extended })
    }
}

/// An extension that holds lossless sound, and nothing else.
struct Extension<'a> {
    data: &'a [u8],
    /// Each channel is a speaker's.
    one_to_one: bool,
}

impl<'a> Extension<'a> {
    fn read(data: &'a [u8]) -> Option<Self> {
        data.strip_prefix(&EXTENSION)?;
        let mut bits = Bits::new(data);
        bits.skip(40)?;
        let index = bits.bits(2)? as u32;
        let wide = bits.bit()?;
        let (head, size_bits) = if wide { (bits.bits(12)?, 20) } else { (bits.bits(8)?, 16) };
        let head = head as usize + 1;
        if sum(data.get(5..head)?) != 0 || bits.bits(size_bits)? as usize >= data.len() {
            return None;
        }
        // What stays the same must be said: the clock, how long a frame is,
        // a time, one presentation of one asset.
        if !bits.bit()? {
            return None;
        }
        bits.skip(5)?;
        if bits.bit()? {
            bits.skip(36)?;
        }
        if bits.bits(6)? != 0 {
            return None;
        }
        let active = bits.bits(index + 1)?.count_ones() as usize;
        bits.skip(active * 8)?;
        // How to mix it with others.
        let mut mixes = Vec::new();
        let mixed = bits.bit()?;
        if mixed {
            bits.skip(2)?;
            let mask = (bits.bits(2)? as u32 + 1) * 4;
            for _ in 0..=bits.bits(2)? {
                mixes.push(channels(bits.bits(mask)?));
            }
        }
        let size = bits.bits(size_bits)? as usize + 1;
        let asset = data.get(head..)?.get(..size)?;
        Asset { size_bits, mixed, mixes }.read(&mut bits, asset)
    }
}

/// How an asset is described.
struct Asset {
    size_bits: u32,
    mixed: bool,
    /// How many channels each way to mix it has.
    mixes: Vec<u32>,
}

impl Asset {
    fn read<'a>(&self, bits: &mut Bits, data: &'a [u8]) -> Option<Extension<'a>> {
        // (Its size and its index.)
        bits.skip(12)?;
        // Its kind, its language and a text.
        if bits.bit()? {
            bits.skip(4)?;
        }
        if bits.bit()? {
            bits.skip(24)?;
        }
        if bits.bit()? {
            let size = bits.bits(10)? as usize + 1;
            bits.skip(size * 8)?;
        }
        bits.skip(9)?;
        let channels = bits.bits(8)? as usize + 1;
        let one_to_one = bits.bit()?;
        let (mut stereo, mut six) = (false, false);
        if one_to_one {
            stereo = channels > 2 && bits.bit()?;
            six = channels > 6 && bits.bit()?;
            let mask = if bits.bit()? { (bits.bits(2)? as u32 + 1) * 4 } else { 0 };
            bits.skip(mask as usize)?;
            // How to give its channels to other speakers.
            let ways = bits.bits(3)?;
            if ways > 0 && mask == 0 {
                return None;
            }
            let speakers: Vec<u32> = (0..ways).map(|_| bits.bits(mask).map(self::channels)).collect::<Option<_>>()?;
            for count in speakers {
                let channels = bits.bits(5)? as u32 + 1;
                for _ in 0..count {
                    let given = bits.bits(channels)?.count_ones();
                    bits.skip(given as usize * 5)?;
                }
            }
        } else {
            bits.skip(3)?;
        }
        // How loud it is.
        let ranged = bits.bit()?;
        bits.skip(if ranged { 8 } else { 0 })?;
        if bits.bit()? {
            bits.skip(5)?;
        }
        bits.skip(if ranged && stereo { 8 } else { 0 })?;
        if self.mixed && bits.bit()? {
            bits.skip(7)?;
            let custom = bits.bits(2)? == 3;
            bits.skip(if custom { 8 } else { 3 })?;
            let each = bits.bit()?;
            for mix in &self.mixes {
                bits.skip(if each { 6 * *mix as usize } else { 6 })?;
            }
            for mix in &self.mixes {
                if *mix == 0 {
                    return None;
                }
                for _ in 0..channels + if six { 6 } else { 0 } + if stereo { 2 } else { 0 } {
                    let given = bits.bits(*mix)?.count_ones();
                    bits.skip(given as usize * 6)?;
                }
            }
        }
        // Only lossless sound, which starts here. (The mask's last bits are
        // for what is in the core.)
        match bits.bits(2)? {
            0 if bits.bits(12)? & 0xFF0 == 0x200 => {}
            1 => {}
            _ => return None,
        }
        let size = bits.bits(self.size_bits)? as usize + 1;
        if !bits.bit()? {
            return None;
        }
        bits.skip(4)?;
        let delay = bits.bits(5)? as u32 + 1;
        if bits.bits(delay)? != 0 || bits.bits(self.size_bits)? != 0 {
            return None;
        }
        Some(Extension { data: data.get(..size)?, one_to_one })
    }
}

/// A frame of lossless sound.
struct Frame {
    /// Of one of its bands.
    rate: u64,
    samples: u64,
    bands: u64,
    speakers: u32,
    /// The speakers of which it only has the difference to the core.
    differences: u32,
    profile: &'static str,
}

/// A few of the channels of lossless sound.
#[derive(PartialEq, Eq)]
struct Set {
    rate: u64,
    bands: u64,
    /// A sample's bits, used and stored.
    depth: (u64, u64),
}

impl Frame {
    fn read(data: &[u8], one_to_one: bool) -> Option<Self> {
        let mut bits = Bits::new(data);
        if bits.bits(32)? != LOSSLESS || bits.bits(4)? != 0 {
            return None;
        }
        let head = bits.bits(8)? as usize + 1;
        if sum(data.get(4..head)?) != 0 {
            return None;
        }
        let size = bits.bits(5)? as u32 + 1;
        let size = bits.bits(size)? as usize + 1;
        let count = bits.bits(4)? + 1;
        let (segments, samples) = (bits.bits(4)?, bits.bits(4)?);
        let segment_size = bits.bits(5)? as u32 + 1;
        bits.skip(3)?;
        let mask = bits.bits(5)? as u32 + 1;
        if size > data.len() || count > 3 || segments > 10 || !(1..=9).contains(&samples) || segments + samples > 16 {
            return None;
        }

        // Its sets of channels, each with a header of its own.
        let mut at = head;
        let (mut speakers, mut differences) = (0, 0);
        let mut before = 0;
        let mut first: Option<Set> = None;
        for nth in 0..count {
            let rest = data.get(at..)?;
            let mut bits = Bits::new(rest);
            let head = bits.bits(10)? as usize + 1;
            if sum(rest.get(..head)?) != 0 {
                return None;
            }
            at += head;
            let channels = bits.bits(4)? + 1;
            if channels > 8 {
                return None;
            }
            let whole = bits.bits(channels as u32)?;
            let depth = (bits.bits(5)? + 1, bits.bits(5)? + 1);
            let rate = EXTENSION_RATES[bits.bits(4)? as usize];
            if !matches!(depth.1, 16 | 20 | 24) || depth.0 > depth.1 || rate > 192_000 || bits.bits(4)? != 0 {
                return None;
            }
            let its = if one_to_one {
                let primary = bits.bit()?;
                let mixed = bits.bit()?;
                if mixed {
                    bits.skip(1)?;
                }
                let mix = if mixed && primary { *MIXES.get(bits.bits(3)? as usize)? } else { before };
                let in_order = bits.bit()?;
                if primary != (nth == 0) || (!in_order && count != 1) {
                    return None;
                }
                if mixed {
                    let each = channels * 9 + if primary { 0 } else { 9 };
                    bits.skip((mix * each) as usize)?;
                }
                if !bits.bit()? {
                    return None;
                }
                before += if in_order { channels } else { 0 };
                let its = bits.bits(mask)? as u32;
                if u64::from(its.count_ones()) != channels {
                    return None;
                }
                its
            } else {
                if channels != 2 || count != 1 || bits.bit()? {
                    return None;
                }
                0b110
            };
            let bands = if rate > 96_000 { 2 } else { 1 };
            if bands == 2 && bits.bit()? {
                return None;
            }
            let set = Set { rate: rate / bands, bands, depth };
            if first.get_or_insert(Set { ..set }) != &set {
                return None;
            }
            // (The first channel is the first speaker's, and the last bit.)
            let places = (0..32).filter(|place| its >> place & 1 == 1);
            differences |= places.zip(0..).filter(|(_, nth)| whole >> nth & 1 == 0).fold(0, |all, (p, _)| all | 1 << p);
            speakers |= its;
        }
        let Set { rate, bands, .. } = first?;

        // How long each part of the sound is, then the sound.
        let rest = data.get(at..size)?;
        let mut bits = Bits::new(rest);
        let parts = (bands * count) << segments;
        if parts > 1024 {
            return None;
        }
        let mut sound = 0;
        for _ in 0..parts {
            sound += bits.bits(segment_size)? as usize + 1;
        }
        let head = (parts as usize * segment_size as usize).div_ceil(8) + 2;
        if sum(rest.get(..head)?) != 0 {
            return None;
        }
        let end = at.checked_add(head)?.checked_add(sound)?;
        if end > size {
            return None;
        }
        let end = end.next_multiple_of(4);
        let profile = match data.get(end..end + 4).filter(|_| end < size) {
            None if end < size => return None,
            Some(more) => match u32::from_be_bytes(more.try_into().ok()?) {
                DTS_X => "DTS-HD MA + DTS:X",
                more if more >> 1 == DTS_X_IMAX >> 1 => "DTS-HD MA + DTS:X IMAX",
                _ => "DTS-HD MA",
            },
            None => "DTS-HD MA",
        };
        Some(Self { rate, samples: 1 << (segments + samples), bands, speakers, differences, profile })
    }
}

/// The speakers that FFmpeg gives DTS's to. `None` for others of those above
/// the head.
fn speakers(of: u32) -> Option<u64> {
    let wide = of & !LOW == FRONTS | SURROUNDS | WIDE;
    let its = |place: usize| match place {
        3 if wide => BL,
        4 if wide => BR,
        place => SPEAKERS[place],
    };
    let places = (0..SPEAKERS.len()).filter(|place| of >> place & 1 == 1);
    (of >> SPEAKERS.len() == 0).then(|| places.fold(0, |all, place| all | its(place)))
}

/// How many channels a mask of pairs and single speakers is for.
fn channels(mask: u64) -> u32 {
    (mask & 0xFFFF | (mask & 0xAE66) << 16).count_ones()
}

/// A header's check sum, 0 with its own at the end.
fn sum(data: &[u8]) -> u16 {
    data.iter().fold(0xFFFF, |sum, byte| {
        (0..8).fold(sum ^ u16::from(*byte) << 8, |sum: u16, _| sum << 1 ^ if sum & 0x8000 != 0 { 0x1021 } else { 0 })
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::fuzz::{self, Bytes};
    use crate::reader::bits::tests::written;
    use crate::reader::layout;

    const SEVEN: u64 = 0b110_0110_0111;

    /// A core of 5.1 at 48 kHz and 768 kb/s, in `size` bytes.
    pub fn core(size: usize) -> Vec<u8> {
        let head = [
            (CORE, 32),
            (1, 1),
            (31, 5),
            (0, 1),
            (15, 7),
            (size as u64 - 1, 14),
            (9, 6),
            (13, 4),
            (15, 5),
            (0, 10),
            (0b10, 2),
            (0, 8),
            (6, 3),
            (0, 10),
            (4, 3),
        ];
        let mut core = written(&head);
        core.resize(size, 0);
        core
    }

    /// A header that says how long it is, with its check sum, of what follows
    /// its first `from` bytes.
    fn sealed(from: usize, fields: impl Fn(u64) -> Vec<(u64, u32)>) -> Vec<u8> {
        let size = written(&fields(0)).len() as u64 + 2;
        let mut head = written(&fields(size - 1));
        head.extend(sum(&head[from..]).to_be_bytes());
        head
    }

    /// Lossless sound at 48 kHz in two sets of channels, 5.1 as the difference
    /// to a core and two more, and what follows it.
    fn lossless(speakers: [u64; 2], after: &[u8]) -> Vec<u8> {
        let set = |nth: usize, whole: u64| {
            let channels = speakers[nth].count_ones();
            sealed(0, |size| {
                let (first, all) = (u64::from(nth == 0), u64::from(channels) - 1);
                let head = [(size, 10), (all, 4), (whole, channels), (23, 5), (23, 5), (12, 4), (0, 4), (first, 1)];
                [&head[..], &[(0b011, 3), (speakers[nth], 16)]].concat()
            })
        };
        let mut parts = written(&[(7, 16), (3, 16)]);
        parts.extend(sum(&parts).to_be_bytes());
        let sound = [set(0, 0), set(1, 0b11), parts, vec![0; 12]].concat();
        let frame = |size: u64| {
            let head = |its| {
                let head = [(LOSSLESS, 32), (0, 4), (its, 8), (15, 5), (size, 16), (1, 4), (0, 4), (9, 4), (15, 5)];
                [&head[..], &[(0, 3), (15, 5)]].concat()
            };
            let mut frame = [sealed(4, head), sound.clone()].concat();
            frame.resize(frame.len().next_multiple_of(4), 0);
            [&frame[..], after].concat()
        };
        frame(frame(0).len() as u64 - 1)
    }

    /// An extension with `sound`, and the packet of a core and it.
    fn packet(sound: &[u8]) -> Vec<u8> {
        let size = (sound.len() as u64).saturating_sub(1);
        let head = |whole: u64| {
            sealed(5, |its| {
                let start = [(u64::from(u32::from_be_bytes(EXTENSION)), 32), (0, 11), (its, 8), (whole, 16)];
                let stream = [(1, 1), (0, 12), (1, 1), (0xFF, 8), (0, 1), (size, 16)];
                let asset = [(0, 12), (0, 3), (0, 9), (7, 8), (1, 1), (0, 2), (1, 1), (3, 2), (SEVEN, 16), (0, 3)];
                let ways = [(0, 2), (0, 2), (0x200, 12), (size, 16), (1, 1), (0, 4), (0, 5), (0, 1), (0, 16)];
                [&start[..], &stream, &asset, &ways].concat()
            })
        };
        let whole = (head(0).len() + sound.len()) as u64 - 1;
        [core(1024), head(whole), sound.to_vec()].concat()
    }

    #[test]
    fn a_core_is_read() {
        let read = Packet::read(&core(1024)).unwrap();
        assert_eq!((read.profile, read.rate, read.bit_rate, read.samples), ("DTS", 48_000, Some(768_000), 512));
        assert_eq!(layout::name(read.speakers).as_deref(), Some("5.1(side)"));
        assert_eq!(read.samples(&core(1024)[..HEAD as usize]), Some(512));
        assert_eq!(Packet::read(&core(1024)[..1000]), None, "cut short");
        assert_eq!(Packet::read(&[core(1024), core(1024)].concat()), None, "two at once");
    }

    #[test]
    fn lossless_sound_is_read() {
        // The core's surround speakers, and two at the back.
        let sets = [0b110_0010_0111, 0b1_1000_0000];
        let read = |after: &[u8]| Packet::read(&packet(&lossless(sets, after))).unwrap();
        let plain = read(&[]);
        assert_eq!((plain.profile, plain.rate, plain.bit_rate, plain.samples), ("DTS-HD MA", 48_000, None, 512));
        assert_eq!(layout::name(plain.speakers).as_deref(), Some("7.1"));
        assert_eq!(read(&[2, 0, 8, 0x50, 9, 9]).profile, "DTS-HD MA + DTS:X");
        assert_eq!(read(&[0xF1, 0x40, 0, 0xD1]).profile, "DTS-HD MA + DTS:X IMAX");
        assert_eq!(read(&[9; 8]).profile, "DTS-HD MA");
        // The difference to a speaker that the core doesn't have.
        assert_eq!(Packet::read(&packet(&lossless([0b110_0110_0110, 1 << 7 | 1 << 8], &[]))), None);
        // Every header is checked, but for a byte that is anyone's.
        let whole = packet(&lossless(sets, &[]));
        for at in 1029..whole.len() - 14 {
            let mut damaged = whole.clone();
            damaged[at] ^= 0x10;
            assert_eq!(Packet::read(&damaged), None, "byte {at}");
        }
    }

    #[test]
    fn hostile_packets_are_refused_or_read() {
        let sets = [0b110_0010_0111, 0b1_1000_0000];
        let sound = lossless(sets, &[2, 0, 8, 0x50]);
        fuzz::check(
            "DTS's packets",
            3000,
            move |rng| Bytes(if rng.one_in(2) { rng.mutate(&packet(&sound)) } else { packet(&rng.mutate(&sound)) }),
            |_| 1 << 20,
            |data| {
                let _ = Packet::read(&data.0);
                let _ = Extension::read(&data.0);
                let _ = Frame::read(&data.0, true);
                let _ = Frame::read(&data.0, false);
            },
        );
    }
}
