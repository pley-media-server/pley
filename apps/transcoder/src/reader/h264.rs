// SPDX-License-Identifier: AGPL-3.0-only
//! H.264's parameter sets and the start of its pictures, as far as they say
//! what ffprobe does of a stream (ITU-T H.264).

use super::bits::Bits;
use super::nal::{Colors, Format, Usability, ends, goes_on, matrix_name, messages, next_message, unescape};

const PICTURE: u8 = 1;
const KEY_PICTURE: u8 = 5;
const MESSAGES: u8 = 6;
const SEQUENCE: u8 = 7;
const PARAMETERS: u8 = 8;

/// A sequence parameter set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sequence {
    id: u64,
    pub profile: &'static str,
    pub level: i64,
    /// The picture without what is cut off it, and whether that is off its
    /// left or top.
    pub width: u64,
    pub height: u64,
    cut_before: bool,
    chroma: u64,
    depth: u64,
    /// How many bits a picture's number has, and what its place is said with.
    number_bits: usize,
    order: Order,
    /// How much later its second field is shown than its first, as far as the
    /// pictures don't say it.
    apart: i64,
    blocks: u64,
    /// Where its pictures' messages may say how each is shown, and after how
    /// many bits.
    pub timed: Option<usize>,
    /// Whether every picture is a whole frame of whole macroblocks.
    pub progressive: bool,
    pub usability: Usability,
    /// How many pictures may come before one they're shown after, where that
    /// is said.
    pub reorder: Option<u64>,
}

/// How pictures say where in the order shown they are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Order {
    /// In so many bits.
    Bits(usize),
    /// By how far they are from where they would be.
    Differences,
    Nothing,
}

/// A picture parameter set.
#[derive(Clone, Copy, Debug)]
struct Parameters {
    id: u64,
    /// Whether a picture's place has a second part, its first quantizer,
    /// whether it says how its blocks' edges are smoothed, and whether it may
    /// be there twice.
    two_orders: bool,
    quantizer: i64,
    smooths: bool,
    repeats: bool,
    /// What only pictures that need others have: whether they are coded with
    /// probabilities and say how to weigh the others, and how many of those
    /// there are unless they say it.
    cabac: bool,
    weighted: bool,
    others: u64,
}

/// Everything a stream's private data says.
#[derive(Clone, Debug)]
pub struct Config {
    pub sequence: Sequence,
    /// The parameter sets as they are written, and the pictures'.
    written: Vec<Vec<u8>>,
    pictures: Vec<Parameters>,
    pub length_size: usize,
}

/// What the head of a packet says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Picture {
    /// Nothing before it is needed to show it or what follows.
    pub key: bool,
    /// It may be shown before pictures that come before it.
    pub both_ways: bool,
}

/// What a unit in a packet is to the probe.
pub enum Unit {
    Picture(Picture),
    Messages,
    /// Nothing that changes what is known.
    Nothing,
}

impl Config {
    /// Reads the private data (`avcC`), with one sequence in it. `None` where
    /// anything in it is out of the ordinary.
    pub fn read(private: &[u8]) -> Option<Self> {
        let (head, mut rest) = private.split_at_checked(6)?;
        if head[0] != 1 || head[5] & 0x1F != 1 {
            return None;
        }
        let length_size = usize::from(head[4] & 3) + 1;
        let set = take_set(&mut rest)?;
        let (header, body) = set.split_first()?;
        let sequence = Sequence::read(&unescape(body)?).filter(|_| header & 0x9F == SEQUENCE)?;
        let mut config = Config { sequence, written: vec![set.to_vec()], pictures: Vec::new(), length_size };
        let (count, after) = rest.split_first()?;
        rest = after;
        for _ in 0..*count {
            let set = take_set(&mut rest)?;
            let (header, body) = set.split_first()?;
            let parameters = Parameters::read(&unescape(body)?, config.sequence.id)?;
            if header & 0x9F != PARAMETERS || config.pictures.iter().any(|known| known.id == parameters.id) {
                return None;
            }
            config.pictures.push(parameters);
            config.written.push(set.to_vec());
        }
        Some(config).filter(|c| !c.pictures.is_empty())
    }

    /// What a unit is, from its first bytes (`whole`: all of it is there).
    pub fn unit(&self, unit: &[u8], whole: bool) -> Option<Unit> {
        let (header, body) = unit.split_first()?;
        if header & 0x80 != 0 {
            return None;
        }
        Some(match header & 0x1F {
            kind @ (PICTURE | KEY_PICTURE) => {
                let body = unescape(body)?;
                let mut bits = Bits::new(&body);
                let block = bits.ue()?;
                let shape = bits.ue_to(9)? % 5;
                let id = bits.ue()?;
                let parameters = self.pictures.iter().find(|set| set.id == id)?;
                // Extended's kinds of picture aren't decoded.
                if block >= self.sequence.blocks || shape > 2 {
                    return None;
                }
                let key = kind == KEY_PICTURE;
                if key && (shape != 2 || header & 0x60 == 0) {
                    return None;
                }
                // FFmpeg has to decode several pictures to know when a video
                // that shows them in their own order starts.
                if key || (shape != 1 && self.sequence.reorder == Some(0)) {
                    self.head(&mut bits, parameters, *header, shape == 0)?;
                }
                Unit::Picture(Picture { key, both_ways: shape == 1 })
            }
            MESSAGES => Unit::Messages,
            // Sets the private data has too; others could change anything.
            SEQUENCE | PARAMETERS => {
                if !whole || !self.written.iter().any(|set| set == unit) {
                    return None;
                }
                Unit::Nothing
            }
            // A picture's delimiter, the end of a sequence or the stream, and
            // filling.
            9..=12 => Unit::Nothing,
            _ => return None,
        })
    }

    /// Reads the rest of a picture's head, where FFmpeg turns down what is out
    /// of reach: of a key picture's, or one that `needs` only those before it.
    fn head(&self, bits: &mut Bits, parameters: &Parameters, header: u8, needs: bool) -> Option<()> {
        let sequence = &self.sequence;
        bits.skip(sequence.number_bits)?;
        // (A field's head has more, but isn't read.)
        if !sequence.progressive {
            return Some(());
        }
        let key = header & 0x1F == KEY_PICTURE;
        if key {
            bits.ue_to(65_535)?;
        }
        let second = match sequence.order {
            Order::Bits(size) => bits.skip(size).map(|()| parameters.two_orders)?,
            Order::Differences => bits.se().map(|_| parameters.two_orders)?,
            Order::Nothing => false,
        };
        // FFmpeg takes one for interlaced whose fields are shown apart.
        if sequence.apart + if second { bits.se()? } else { 0 } != 0 {
            return None;
        }
        if parameters.repeats {
            bits.ue_to(0)?;
        }
        if needs {
            let others = if bits.bit()? { bits.ue()? + 1 } else { parameters.others };
            if others > 16 {
                return None;
            }
            self.others(bits, others, parameters.weighted)?;
        }
        if key {
            // Whether the pictures before it are shown, and how long it is
            // kept.
            bits.skip(2)?;
        } else if header & 0x60 != 0 && bits.bit()? {
            // Which others aren't kept any longer, or for long.
            let mut steps = 0;
            loop {
                match bits.ue_to(6)? {
                    0 => break,
                    3 => bits.ue().and_then(|_| bits.ue_to(15))?,
                    1 => bits.ue()?,
                    2 | 6 => bits.ue_to(15)?,
                    4 => bits.ue_to(16)?,
                    _ => 0,
                };
                steps += 1;
                if steps > 64 {
                    return None;
                }
            }
        }
        if needs && parameters.cabac {
            bits.ue_to(2)?;
        }
        let deeper = 6 * (sequence.depth as i64 - 8);
        if !(-deeper..=51).contains(&(parameters.quantizer + bits.se()?)) {
            return None;
        }
        if parameters.smooths && bits.ue_to(2)? != 1 {
            bits.se().filter(|offset| (-6..=6).contains(offset))?;
            bits.se().filter(|offset| (-6..=6).contains(offset))?;
        }
        goes_on(bits.clone()).then_some(())
    }

    /// Reads which others a picture needs, in another order than usual, and how
    /// to weigh them.
    fn others(&self, bits: &mut Bits, count: u64, weighted: bool) -> Option<()> {
        if bits.bit()? {
            for nth in 0.. {
                if bits.ue_to(3)? == 3 {
                    break;
                }
                bits.ue().filter(|_| nth < count)?;
            }
        }
        if weighted {
            // (None of the videos that are read is without color.)
            bits.ue_to(7)?;
            bits.ue_to(7)?;
            let weight = |bits: &mut Bits| bits.se().filter(|weight| (-128..=127).contains(weight)).map(|_| ());
            for _ in 0..count {
                for weights in [2, 4] {
                    if bits.bit()? {
                        for _ in 0..weights {
                            weight(bits)?;
                        }
                    }
                }
            }
        }
        Some(())
    }

    /// The size ffprobe gives: the container's where that only cuts off the
    /// rest of the last macroblocks.
    pub fn size(&self, width: u64, height: u64) -> (u64, u64) {
        let own = (self.sequence.width, self.sequence.height);
        let same = |container: u64, own: u64| {
            container > 0 && container <= own && container.next_multiple_of(16) == own.next_multiple_of(16)
        };
        let containers = !self.sequence.cut_before && same(width, own.0) && same(height, own.1);
        if containers { (width, height) } else { own }
    }

    /// The pixels' format, of a stream whose container says it uses the
    /// `full_range`.
    pub fn pixels(&self, full_range: bool) -> Option<&'static str> {
        let Sequence { usability, chroma, depth, .. } = &self.sequence;
        let full = usability.full_range.unwrap_or(full_range);
        Some(match (depth, chroma, full) {
            (8, 1, false) => "yuv420p",
            (8, 1, true) => "yuvj420p",
            (8, 2, false) => "yuv422p",
            (8, 2, true) => "yuvj422p",
            (10, 1, _) => "yuv420p10le",
            (10, 2, _) => "yuv422p10le",
            _ => return None,
        })
    }

    pub fn colors(&self) -> Colors {
        self.sequence.usability.colors.unwrap_or(Colors::NONE)
    }
}

/// The next parameter set of a private data, after its length.
pub fn take_set<'a>(rest: &mut &'a [u8]) -> Option<&'a [u8]> {
    let (length, after) = rest.split_first_chunk::<2>()?;
    let (set, after) = after.split_at_checked(usize::from(u16::from_be_bytes(*length)))?;
    *rest = after;
    Some(set)
}

impl Sequence {
    fn read(body: &[u8]) -> Option<Self> {
        let mut bits = Bits::new(body);
        let profile_number = bits.bits(8)?;
        let constraints = bits.bits(8)?;
        let constraint = |n: u32| constraints >> (7 - n) & 1 == 1;
        let level = bits.bits(8)? as i64;
        let id = bits.ue_to(31)?;
        let profile = match profile_number {
            66 if constraint(1) => "Constrained Baseline",
            66 => "Baseline",
            77 => "Main",
            100 => "High",
            110 if constraint(3) => "High 10 Intra",
            110 => "High 10",
            122 if constraint(3) => "High 4:2:2 Intra",
            122 => "High 4:2:2",
            _ => return None,
        };
        let (mut chroma, mut depth) = (1, 8);
        if profile_number >= 100 {
            chroma = bits.ue_to(2).filter(|chroma| *chroma > 0)?;
            depth = bits.ue_to(2)? + 8;
            if depth == 9 || bits.ue()? + 8 != depth || bits.bit()? {
                return None;
            }
            if bits.bit()? {
                scaling_lists(&mut bits, 8)?;
            }
        }
        let number_bits = bits.ue_to(12)? as usize + 4;
        let mut apart = 0;
        let order = match bits.ue_to(2)? {
            0 => Order::Bits(bits.ue_to(12)? as usize + 4),
            1 => {
                let always_as_said = bits.bit()?;
                bits.se()?;
                apart = bits.se()?;
                for _ in 0..bits.ue_to(254)? {
                    bits.se()?;
                }
                if always_as_said { Order::Nothing } else { Order::Differences }
            }
            _ => Order::Nothing,
        };
        let references = bits.ue_to(16)?;
        bits.skip(1)?;
        let across = bits.ue_to(1023)? + 1;
        let down = bits.ue_to(1023)? + 1;
        let progressive = bits.bit()?;
        if !progressive {
            bits.skip(1)?;
        }
        bits.skip(1)?;
        let (width, height) = (across * 16, down * 16 * if progressive { 1 } else { 2 });
        let mut cut = [0; 4];
        if bits.bit()? {
            let step_down = if chroma == 1 { 2 } else { 1 } * if progressive { 1 } else { 2 };
            for (side, step) in cut.iter_mut().zip([2, 2, step_down, step_down]) {
                *side = bits.ue_to(16_384)? * step;
            }
        }
        let [left, right, top, bottom] = cut;
        let (width, height) = (width.checked_sub(left + right)?, height.checked_sub(top + bottom)?);
        let mut sequence = Sequence {
            id,
            profile,
            level,
            width,
            height,
            cut_before: left > 0 || top > 0,
            chroma,
            depth,
            number_bits,
            order,
            apart,
            timed: None,
            blocks: across * down * if progressive { 1 } else { 2 },
            progressive,
            usability: Usability::NONE,
            reorder: None,
        };
        if bits.bit()? {
            sequence.usability(&mut bits)?;
        }
        // No references at all, and no word of the order: FFmpeg takes it
        // for one that reorders nothing.
        let sound = width > 0 && height > 0 && references > 0;
        let named = sequence.usability.colors.is_none_or(|c| matrix_name(c.matrix) != Some("gbr"));
        (sound && named && ends(bits)).then_some(sequence)
    }

    /// Whether the `body` of a unit of messages says of its picture that it is a
    /// whole frame, shown once, or nothing. FFmpeg takes a video for interlaced
    /// by it, such as a film marked for the fields of a television, even where
    /// every picture is coded whole.
    pub fn whole_frame(&self, body: &[u8]) -> bool {
        const TIMING: usize = 1;
        let Some(delays) = self.timed else { return true };
        let Some(body) = messages(body) else { return false };
        let mut rest = &body[..];
        while let Some((kind, message)) = next_message(&mut rest, Format::H264) {
            let mut bits = Bits::new(message);
            if kind == TIMING && bits.skip(delays).and_then(|()| bits.bits(4)) != Some(0) {
                return false;
            }
        }
        true
    }

    fn usability(&mut self, bits: &mut Bits) -> Option<()> {
        self.usability = Usability::read(bits)?;
        // How long a tick is.
        if bits.bit()? {
            bits.skip(65)?;
        }
        let mut delays = None;
        for _ in 0..2 {
            if bits.bit()? {
                let count = bits.ue_to(31)? + 1;
                bits.skip(8)?;
                for _ in 0..count {
                    bits.ue()?;
                    bits.ue()?;
                    bits.skip(1)?;
                }
                bits.skip(5)?;
                // (FFmpeg goes by the last that are said.)
                delays = Some((bits.bits(5)? + bits.bits(5)?) as usize + 2);
                bits.skip(5)?;
            }
        }
        if delays.is_some() {
            bits.skip(1)?;
        }
        self.timed = bits.bit()?.then_some(delays.unwrap_or(0));
        if bits.bit()? {
            bits.skip(1)?;
            for _ in 0..4 {
                bits.ue_to(16)?;
            }
            self.reorder = Some(bits.ue_to(16)?);
            bits.ue_to(16)?;
        }
        Some(())
    }
}

/// Reads past the weights of a transform's coefficients.
fn scaling_lists(bits: &mut Bits, lists: usize) -> Option<()> {
    for list in 0..lists {
        if !bits.bit()? {
            continue;
        }
        let (mut last, mut next) = (8i64, 8i64);
        for _ in 0..if list < 6 { 16 } else { 64 } {
            if next != 0 {
                next = (last + bits.se().filter(|d| (-128..=127).contains(d))? + 256) % 256;
            }
            if next != 0 {
                last = next;
            }
        }
    }
    Some(())
}

impl Parameters {
    /// Reads the picture parameter set `body`, which is of the `sequence`.
    fn read(body: &[u8], sequence: u64) -> Option<Self> {
        let mut bits = Bits::new(body);
        let id = bits.ue_to(255)?;
        if bits.ue()? != sequence {
            return None;
        }
        let (cabac, two_orders) = (bits.bit()?, bits.bit()?);
        // More than one group of slices (FMO) isn't decoded.
        bits.ue_to(0)?;
        let others = bits.ue_to(31)? + 1;
        bits.ue_to(31)?;
        let weighted = bits.bit()?;
        bits.skip(2)?;
        let quantizer = bits.se()? + 26;
        bits.se()?;
        bits.se().filter(|offset| (-12..=12).contains(offset))?;
        let smooths = bits.bit()?;
        bits.skip(1)?;
        let repeats = bits.bit()?;
        if !ends(bits.clone()) {
            let large = bits.bit()?;
            if bits.bit()? {
                scaling_lists(&mut bits, if large { 8 } else { 6 })?;
            }
            bits.se().filter(|offset| (-12..=12).contains(offset))?;
        }
        ends(bits).then_some(Self { id, two_orders, quantizer, smooths, repeats, cabac, weighted, others })
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::fuzz::{self, Bytes};

    /// x264's, of 320x180 pixels in 320x192, two frames of which come before
    /// one they're shown after.
    pub const PRIVATE: &[u8; 44] =
        b"\x01\x64\x00\x0c\xff\xe1\x00\x18\x67\x64\x00\x0c\xac\xd9\x41\x41\x9f\x9f\x01\x10\x00\x00\
        \x3e\x90\x00\x0b\xb8\x00\xf1\x42\x99\x60\x01\x00\x05\x68\xef\x82\x5c\xb0\xfd\xf8\xf8\x00";
    /// The same encoder's, interlaced.
    const INTERLACED: &[u8; 45] =
        b"\x01\x64\x00\x15\xff\xe1\x00\x19\x67\x64\x00\x15\xac\xd9\x41\x43\x3f\x26\x02\x20\x00\x00\
        \x03\x00\x20\x00\x00\x06\x43\xe2\x85\x32\xc0\x01\x00\x05\x68\xfe\x82\x5c\xb0\xfd\xf8\xf8\
        \x00";

    /// The start of its first picture.
    const PICTURE: &[u8] = b"\x65\x88\x84\x00\x47\x0D\x64\x09\xD5\xE4";

    #[test]
    fn private_data_is_read() {
        let config = Config::read(PRIVATE).unwrap();
        let sequence = &config.sequence;
        assert_eq!((sequence.profile, sequence.level, sequence.reorder), ("High", 12, Some(2)));
        assert_eq!((config.size(320, 180), config.pixels(false), config.length_size), ((320, 180), Some("yuv420p"), 4));
        // The container only says how much of the last macroblocks is cut off.
        assert_eq!((config.size(310, 178), config.size(640, 360)), ((310, 178), (320, 180)));
        assert!(sequence.progressive && !Config::read(INTERLACED).unwrap().sequence.progressive);
        for length in 0..PRIVATE.len() - 4 {
            assert!(Config::read(&PRIVATE[..length]).is_none(), "{length} bytes");
        }
    }

    #[test]
    fn units_are_told_apart() {
        let config = Config::read(PRIVATE).unwrap();
        let picture = |unit: &[u8]| match config.unit(unit, false) {
            Some(Unit::Picture(Picture { key, both_ways })) => Some((key, both_ways)),
            _ => None,
        };
        assert_eq!(picture(PICTURE), Some((true, false)));
        assert_eq!(picture(b"\x41\x9A\x00"), Some((false, false)));
        assert_eq!(picture(b"\x01\x9E\x00"), Some((false, true)));
        // A quantizer, and a way to smooth edges, that are out of reach.
        assert_eq!(picture(b"\x65\x88\x80\x00\x47\x0D\x64\x09\xD5\xE4"), None);
        assert_eq!(picture(b"\x65\x88\x84\x02\x47\x0D\x64\x09\xD5\xE4"), None);
        // A head without a picture after it.
        let end = (2..PICTURE.len()).find(|end| picture(&PICTURE[..=*end]).is_some()).unwrap();
        assert!(picture(&[&PICTURE[..end], &[0, 1]].concat()).is_some());
        assert_eq!(picture(&[&PICTURE[..end], &[0; 2]].concat()), None);
        // A key picture that needs others, parameters that aren't there.
        assert_eq!(picture(b"\x65\x9A\x00"), None);
        assert_eq!(picture(b"\x41\x99\x00"), None);
        let (sequence, other) = (&PRIVATE[8..32], &INTERLACED[8..33]);
        assert!(matches!(config.unit(sequence, true), Some(Unit::Nothing)));
        assert!(config.unit(sequence, false).is_none() && config.unit(other, true).is_none());
        assert!(config.unit(&[], true).is_none());
    }

    /// Films that x264 marks for a television's fields, each picture of which
    /// is a whole frame (`--pulldown 32`, and with `--nal-hrd vbr` as well).
    pub const MARKED: &[u8; 45] =
        b"\x01\x64\x00\x0C\xFF\xE1\x00\x18\x67\x64\x00\x0C\xAC\xD9\x41\x41\x9F\x9F\x01\x10\x00\x00\
        \x3E\x90\x00\x0E\xA6\x09\xF1\x42\x99\x60\x01\x00\x06\x68\xEB\xE3\xCB\x22\xC0\xFD\xF8\xF8\x00";
    const BUFFERED: &[u8; 54] =
        b"\x01\x64\x00\x0D\xFF\xE1\x00\x21\x67\x64\x00\x0D\xAC\xD9\x41\x41\x9F\x9F\x01\x10\x00\x00\
        \x3E\x90\x00\x0E\xA6\x0E\x48\x00\x30\xD4\x00\x61\xAA\x4C\x30\x0F\x8A\x14\xCB\x01\x00\x06\x68\xEB\
        \xE3\xCB\x22\xC0\xFD\xF8\xF8\x00";

    #[test]
    fn pictures_marked_as_fields_are_told_from_whole_frames() {
        let whole = |private: &[u8], body: &[u8]| Config::read(private).unwrap().sequence.whole_frame(body);
        assert!(whole(MARKED, b"\x01\x01\x04\x80") && !whole(MARKED, b"\x01\x01\x51\x80"));
        // After how long the decoder's buffer keeps it.
        assert!(whole(BUFFERED, b"\x01\x04\x00\x00\x40\x40\x80") && !whole(BUFFERED, b"\x01\x04\x00\x00\x45\x10\x80"));
        // After another message, and one that is cut short.
        assert!(!whole(MARKED, b"\x05\x01\x07\x01\x01\x30\x80") && !whole(BUFFERED, b"\x01\x02\x00\x00\x80"));
        // Where the sets don't say that there is such a word, it isn't one.
        assert!(whole(PRIVATE, b"\x01\x01\x51\x80"));
    }

    /// FFmpeg takes a picture for two fields by when each of them is shown,
    /// even where it is coded whole.
    #[test]
    fn a_picture_whose_fields_are_shown_apart_isnt_taken() {
        let mut private = *PRIVATE;
        assert_eq!(private[35..37], [0x68, 0xEF]);
        // Its pictures say how far apart they are.
        private[36] = 0xFF;
        let mut config = Config::read(&private).unwrap();
        let Order::Bits(order) = config.sequence.order else { panic!("{:?}", config.sequence.order) };
        let bits: String = PICTURE[1..].iter().map(|byte| format!("{byte:08b}")).collect();
        let (before, after) = bits.split_at(1 + 7 + 1 + config.sequence.number_bits + 1 + order);
        let picture = |apart: &str| {
            let bits = format!("{before}{apart}{after}");
            let bytes = (0..bits.len() / 8).map(|at| u8::from_str_radix(&bits[at * 8..][..8], 2).unwrap());
            [0x65].into_iter().chain(bytes).collect::<Vec<u8>>()
        };
        let (together, later, sooner) = (picture("1"), picture("010"), picture("011"));
        let takes = |config: &Config, unit: &[u8]| config.unit(unit, false).is_some();
        assert!(takes(&config, &together) && !takes(&config, &later) && !takes(&config, &sooner));
        config.sequence.apart = -1;
        assert!(!takes(&config, &together) && takes(&config, &later) && !takes(&config, &sooner));
    }

    /// A video that shows its pictures in their own order, whose start FFmpeg
    /// knows once it decoded seven.
    #[test]
    fn parameters_that_no_picture_is_written_with_arent_taken() {
        let private = b"\x01\x64\x00\x0C\xFF\xE1\x00\x18\x67\x64\x00\x0C\xAC\xB4\x0A\x0C\xFC\xF8\x08\x80\x00\x00\
            \x03\x00\x80\x00\x00\x19\x07\x8A\x15\x50\x01\x00\x05\x68\xEF\x02\x5C\xB0\xFD\xF8\xF8\x00";
        let second = b"\x41\x9A\x26\x22\x3F\xE1\x6D\x5E\xCA\xF1\x50\x9C\xCD\x87\x71";
        let reads = |with: u8| {
            let mut private = *private;
            assert_eq!(private[36], 0xEF);
            private[36] ^= with;
            Config::read(&private).unwrap().unit(second, false).is_some()
        };
        assert!(reads(0));
        // Coded without probabilities, with other pictures, or not weighed.
        assert!(!reads(0x20) && !reads(0x02) && !reads(0x01));
    }

    #[test]
    fn hostile_private_data_is_refused_or_read() {
        let input = |rng: &mut fuzz::Rng| Bytes(rng.mutate(PRIVATE));
        fuzz::check(
            "H.264's private data",
            3000,
            input,
            |_| 1 << 20,
            |data| {
                if let Some(config) = Config::read(&data.0) {
                    let _ = (config.size(320, 180), config.pixels(true), config.colors());
                    let _ = config.unit(&data.0, true);
                }
            },
        );
    }
}
