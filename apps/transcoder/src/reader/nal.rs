// SPDX-License-Identifier: AGPL-3.0-only
//! What H.264 and HEVC write the same way: the colors and the pixels' shape
//! in a parameter set, and the messages (SEI) that carry captions and HDR's
//! metadata.

use super::bits::Bits;

/// `data` without the bytes that keep a start code from appearing in it
/// (0x000003), as the bits after the unit's header are read. `None` where one
/// does, at which FFmpeg takes the unit to end.
pub fn unescape(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len());
    let mut zeros = 0;
    for &byte in data {
        if zeros >= 2 && byte == 3 {
            zeros = 0;
            continue;
        }
        if zeros >= 2 && (1..=2).contains(&byte) {
            return None;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        out.push(byte);
    }
    Some(out)
}

/// Whether only the end of a unit is left: a one, and zeros to its last bit.
/// Parameters read right end exactly there.
pub fn ends(mut bits: Bits) -> bool {
    bits.bit() == Some(true) && {
        let mut rest = bits.left();
        while rest > 0 && bits.bit() == Some(false) {
            rest -= 1;
        }
        rest == 0
    }
}

/// Whether a picture's head, read up to `bits`, has any of the picture after
/// it: FFmpeg refuses one that only zeros follow.
pub fn goes_on(mut bits: Bits) -> bool {
    bits.skip(bits.left() % 8).is_some() && std::iter::from_fn(|| bits.bits(8)).any(|byte| byte != 0)
}

/// Colors by their numbers in H.273: primaries, transfer and matrix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colors {
    pub primaries: u64,
    pub transfer: u64,
    pub matrix: u64,
}

/// "Unspecified", which says nothing.
pub const UNSPECIFIED: u64 = 2;

impl Colors {
    pub const NONE: Colors = Colors { primaries: UNSPECIFIED, transfer: UNSPECIFIED, matrix: UNSPECIFIED };

    /// These with `other`'s where they say nothing.
    pub fn or(self, other: Colors) -> Colors {
        let pick = |own, other| if own == UNSPECIFIED { other } else { own };
        Colors {
            primaries: pick(self.primaries, other.primaries),
            transfer: pick(self.transfer, other.transfer),
            matrix: pick(self.matrix, other.matrix),
        }
    }
}

/// ffprobe's name of primaries, `None` for a number it has none for.
pub fn primaries_name(primaries: u64) -> Option<&'static str> {
    Some(match primaries {
        1 => "bt709",
        2 => "unknown",
        4 => "bt470m",
        5 => "bt470bg",
        6 => "smpte170m",
        7 => "smpte240m",
        8 => "film",
        9 => "bt2020",
        10 => "smpte428",
        11 => "smpte431",
        12 => "smpte432",
        22 => "ebu3213",
        _ => return None,
    })
}

/// ffprobe's name of a transfer.
pub fn transfer_name(transfer: u64) -> Option<&'static str> {
    Some(match transfer {
        1 => "bt709",
        2 => "unknown",
        4 => "bt470m",
        5 => "bt470bg",
        6 => "smpte170m",
        7 => "smpte240m",
        8 => "linear",
        9 => "log100",
        10 => "log316",
        11 => "iec61966-2-4",
        12 => "bt1361e",
        13 => "iec61966-2-1",
        14 => "bt2020-10",
        15 => "bt2020-12",
        16 => "smpte2084",
        17 => "smpte428",
        18 => "arib-std-b67",
        _ => return None,
    })
}

/// ffprobe's name of a matrix.
pub fn matrix_name(matrix: u64) -> Option<&'static str> {
    Some(match matrix {
        0 => "gbr",
        1 => "bt709",
        2 => "unknown",
        4 => "fcc",
        5 => "bt470bg",
        6 => "smpte170m",
        7 => "smpte240m",
        8 => "ycgco",
        9 => "bt2020nc",
        10 => "bt2020c",
        11 => "smpte2085",
        12 => "chroma-derived-nc",
        13 => "chroma-derived-c",
        14 => "ictcp",
        15 => "ipt-c2",
        16 => "ycgco-re",
        17 => "ycgco-ro",
        _ => return None,
    })
}

/// What the start of the usability information says, which both formats
/// write alike.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Usability {
    /// The pixels' shape, 0:1 where it isn't said.
    pub shape: (u64, u64),
    /// Whether the picture uses the full range, where that is said.
    pub full_range: Option<bool>,
    pub colors: Option<Colors>,
}

impl Usability {
    pub const NONE: Usability = Usability { shape: (0, 1), full_range: None, colors: None };

    pub fn read(bits: &mut Bits) -> Option<Self> {
        let mut said = Self::NONE;
        if bits.bit()? {
            said.shape = match bits.bits(8)? {
                255 => match (bits.bits(16)?, bits.bits(16)?) {
                    (0, _) | (_, 0) => (0, 1),
                    shape => shape,
                },
                known => *SHAPES.get(known as usize).unwrap_or(&(0, 1)),
            };
        }
        // Whether the picture may be overscanned.
        if bits.bit()? {
            bits.skip(1)?;
        }
        if bits.bit()? {
            bits.skip(3)?;
            said.full_range = Some(bits.bit()?);
            if bits.bit()? {
                let (primaries, transfer, matrix) = (bits.bits(8)?, bits.bits(8)?, bits.bits(8)?);
                said.colors = Some(Colors {
                    primaries: primaries_name(primaries).map_or(UNSPECIFIED, |_| primaries),
                    transfer: transfer_name(transfer).map_or(UNSPECIFIED, |_| transfer),
                    matrix: matrix_name(matrix).map_or(UNSPECIFIED, |_| matrix),
                });
            }
        }
        // Where the chroma samples are.
        if bits.bit()? {
            bits.ue_to(5)?;
            bits.ue_to(5)?;
        }
        Some(said)
    }
}

/// The pixels' shapes that have a number.
const SHAPES: [(u64, u64); 17] = [
    (0, 1),
    (1, 1),
    (12, 11),
    (10, 11),
    (16, 11),
    (40, 33),
    (24, 11),
    (20, 11),
    (32, 11),
    (80, 33),
    (18, 11),
    (15, 11),
    (64, 33),
    (160, 99),
    (4, 3),
    (3, 2),
    (2, 1),
];

/// What a packet's messages say that the probe asks for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Messages {
    /// Closed captions (CEA-608/708).
    pub captions: bool,
    pub hdr10plus: bool,
    /// The mastering display's peak in 1/10000 cd/m², where its range makes
    /// sense.
    pub mastering: Option<Option<u32>>,
    /// The content's brightest pixel (cd/m²).
    pub light: Option<u32>,
    /// The transfer to take instead of the parameter set's.
    pub transfer: Option<u8>,
}

/// Which format's messages are read: they stop at a unit's end differently.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Format {
    H264,
    Hevc,
}

impl Messages {
    /// Takes what the messages of a unit say (`body`: what follows its
    /// header, escaped as in the file). `None` where FFmpeg may read it
    /// another way.
    pub fn take(&mut self, body: &[u8], format: Format) -> Option<()> {
        let body = messages(body)?;
        let mut rest = &body[..];
        // Whether FFmpeg may have given up on the unit by now.
        let mut shaky = false;
        while let Some((kind, message)) = next_message(&mut rest, format) {
            match kind {
                4 => match registered(message)? {
                    Registered::Bad => return Some(()),
                    Registered::Captions | Registered::Hdr10Plus if shaky => return None,
                    Registered::Captions => self.captions = true,
                    Registered::Hdr10Plus => self.hdr10plus = true,
                    Registered::Other => {}
                },
                // FFmpeg gives up on a unit with one of these it can't read.
                5 if message.len() < 16 => return Some(()),
                137 | 144 | 147 if shaky => return None,
                137 => {
                    let Some(display) = message.first_chunk::<24>() else { return Some(()) };
                    let most = u32::from_be_bytes([display[16], display[17], display[18], display[19]]);
                    let least = u32::from_be_bytes([display[20], display[21], display[22], display[23]]);
                    let sound = (50_000..=100_000_000).contains(&most) && least <= 50_000 && least < most;
                    self.mastering = Some(sound.then_some(most));
                }
                144 => {
                    let Some(levels) = message.first_chunk::<4>() else { return Some(()) };
                    self.light = Some(u32::from(u16::from_be_bytes([levels[0], levels[1]])));
                }
                147 => self.transfer = Some(*message.first()?),
                5 => {}
                _ if format == Format::H264 && reads_h264(kind, message) => {}
                // FFmpeg reads some of these, and stops at one it can't.
                _ => shaky = true,
            }
        }
        Some(())
    }
}

/// The messages in the `body` of a unit, without its end.
pub fn messages(body: &[u8]) -> Option<Vec<u8>> {
    let mut body = unescape(body)?;
    let last = body.iter().rposition(|byte| *byte != 0)?;
    // The last one is the unit's end.
    body.truncate((last * 8 + 7 - body[last].trailing_zeros() as usize) / 8);
    Some(body)
}

/// The type of the next of the messages, and what it says.
pub fn next_message<'a>(rest: &mut &'a [u8], format: Format) -> Option<(usize, &'a [u8])> {
    let more = match format {
        Format::H264 => rest.len() > 2 && rest[..2] != [0, 0],
        Format::Hevc => !rest.is_empty(),
    };
    if !more {
        return None;
    }
    let (kind, size) = (number(rest)?, number(rest)?);
    let (message, after) = rest.split_at_checked(size)?;
    *rest = after;
    Some((kind, message))
}

/// Whether FFmpeg goes on past a message of H.264's own: a buffering period,
/// the picture's timing, or a point to start from.
fn reads_h264(kind: usize, message: &[u8]) -> bool {
    match kind {
        0 => Bits::new(message).ue_to(31).is_some(),
        1 => message.len() <= 40,
        6 => Bits::new(message).ue_to((1 << 16) - 1).is_some(),
        _ => false,
    }
}

/// A message's type or size: 255s, and a last byte that isn't one.
fn number(rest: &mut &[u8]) -> Option<usize> {
    let mut number = 0;
    loop {
        let (byte, after) = rest.split_first()?;
        *rest = after;
        number += usize::from(*byte);
        if *byte != 255 {
            return Some(number);
        }
    }
}

enum Registered {
    Captions,
    Hdr10Plus,
    /// Nothing the probe asks for.
    Other,
    /// One FFmpeg refuses, and the rest of its unit with it.
    Bad,
}

/// What a message registered under ITU-T T.35 holds. `None` for kinds whose
/// reading isn't followed here.
fn registered(message: &[u8]) -> Option<Registered> {
    // Of the United States, which all of these are. (Another country's
    // are HDR Vivid and LCEVC.)
    let Some(rest) = message.strip_prefix(&[0xB5]) else {
        return (!matches!(message.first(), None | Some(0x26 | 0xB4 | 0xFF))).then_some(Registered::Other);
    };
    let (provider, rest) = rest.split_at_checked(2)?;
    match provider {
        // The ATSC's.
        [0x00, 0x31] => match rest {
            [b'G', b'A', b'9', b'4', captions @ ..] => Some(match captions {
                [] | [_] | [_, _] => Registered::Bad,
                [3, flags, _, data @ ..] if flags & 0x40 != 0 && flags & 0x1F != 0 => {
                    if usize::from(flags & 0x1F) * 3 >= data.len() { Registered::Bad } else { Registered::Captions }
                }
                _ => Registered::Other,
            }),
            [b'D', b'T', b'G', b'1', ..] => None,
            [_, _, _, _, ..] => Some(Registered::Other),
            _ => Some(Registered::Bad),
        },
        // Samsung's.
        [0x00, 0x3C] => match rest {
            [0, 1, 4, metadata @ ..] if metadata.len() <= MOST_HDR10PLUS => {
                Some(if hdr10plus(metadata).is_some() { Registered::Hdr10Plus } else { Registered::Bad })
            }
            [0, 1, 4, ..] => None,
            [_, _, _, ..] => Some(Registered::Other),
            _ => Some(Registered::Bad),
        },
        // Dolby's, AOM's and SMPTE's.
        [0x00, 0x3B] | [0x58, 0x90] | [0x00, 0x90] => None,
        _ => Some(Registered::Other),
    }
}

/// Longest HDR10+ metadata there can be (SMPTE ST 2094-40).
const MOST_HDR10PLUS: usize = 907;

/// Reads HDR10+ metadata through, after its identifier: `None` where it
/// isn't whole.
fn hdr10plus(metadata: &[u8]) -> Option<()> {
    let mut bits = Bits::new(metadata);
    let peaks = |bits: &mut Bits| -> Option<()> {
        if bits.bit()? {
            let (rows, columns) = (bits.bits(5)?, bits.bits(5)?);
            if !(2..=25).contains(&rows) || !(2..=25).contains(&columns) {
                return None;
            }
            bits.skip((rows * columns * 4) as usize)?;
        }
        Some(())
    };
    bits.skip(8)?;
    let windows = bits.bits(2).filter(|n| *n >= 1)?;
    bits.skip((windows as usize - 1) * (19 * 8 + 1))?;
    bits.skip(27)?;
    peaks(&mut bits)?;
    for _ in 0..windows {
        bits.skip(4 * 17)?;
        let percentiles = bits.bits(4)?;
        bits.skip(percentiles as usize * 24 + 10)?;
    }
    peaks(&mut bits)?;
    for _ in 0..windows {
        if bits.bit()? {
            bits.skip(24)?;
            let anchors = bits.bits(4)?;
            bits.skip(anchors as usize * 10)?;
        }
        if bits.bit()? {
            bits.skip(6)?;
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_unit_ends_with_a_one_and_zeros() {
        assert!(ends(Bits::new(&[0x80])));
        assert!(ends(Bits::new(&[0x80, 0, 0])));
        assert!(!ends(Bits::new(&[0x81])));
        assert!(!ends(Bits::new(&[0])));
        assert!(!ends(Bits::new(&[])));
    }

    #[test]
    fn a_unit_with_another_start_in_it_isnt_read() {
        assert_eq!(unescape(&[1, 0, 0, 3, 1, 0, 0, 3, 3]).as_deref(), Some(&[1, 0, 0, 1, 0, 0, 3][..]));
        assert_eq!(unescape(&[0, 0, 0, 3]).as_deref(), Some(&[0; 3][..]));
        assert_eq!((unescape(&[1, 0, 0, 1, 7]), unescape(&[0, 0, 0, 2])), (None, None));
    }

    /// A unit's body of `messages`.
    fn body(messages: &[(u8, &[u8])]) -> Vec<u8> {
        let mut body = Vec::new();
        for (kind, message) in messages {
            body.extend([*kind, u8::try_from(message.len()).unwrap()]);
            body.extend(*message);
        }
        body.push(0x80);
        crate::dovi::escape(&body)
    }

    fn said(messages: &[(u8, &[u8])]) -> Option<Messages> {
        let mut said = Messages::default();
        said.take(&body(messages), Format::Hevc)?;
        Some(said)
    }

    #[test]
    fn hdr10s_metadata_and_captions_are_found() {
        let mut display = vec![1; 16];
        display.extend(10_000_000u32.to_be_bytes());
        display.extend(50u32.to_be_bytes());
        let found = said(&[(137, &display), (144, &[3, 232, 1, 144])]).unwrap();
        assert_eq!((found.mastering, found.light), (Some(Some(10_000_000)), Some(1000)));
        // A range that can't be: there is metadata, but no peak.
        display[16..20].fill(0);
        assert_eq!(said(&[(137, &display)]).unwrap().mastering, Some(None));
        let captions = [0xB5, 0, 0x31, b'G', b'A', b'9', b'4', 3, 0x41, 0xFF, 0xFC, 1, 2, 0xFF];
        assert!(said(&[(4, &captions)]).unwrap().captions);
        // No captions in it, and too few bytes for those it says it has.
        let mut none = captions;
        none[8] = 0x40;
        assert!(!said(&[(4, &none)]).unwrap().captions);
        none[8] = 0x42;
        assert_eq!(said(&[(4, &none), (144, &[3, 232, 1, 144])]).unwrap(), Messages::default());
    }

    #[test]
    fn what_ffmpeg_may_not_come_to_isnt_certain() {
        assert_eq!(said(&[(1, &[0]), (144, &[3, 232, 1, 144])]), None);
        assert!(said(&[(144, &[3, 232, 1, 144]), (1, &[0])]).unwrap().light.is_some());
        assert_eq!(said(&[(4, &[0xB5, 0, 0x3B, 0, 0, 8, 0, 1])]), None, "Dolby's");
    }

    #[test]
    fn hdr10plus_is_read_through() {
        // One window, no peaks, one percentile, no curve.
        let mut bits = vec![false; 8];
        bits.extend([false, true]);
        bits.extend([false; 28]);
        bits.extend([false; 68]);
        bits.extend([false, false, false, true]);
        bits.extend([false; 34]);
        bits.extend([false; 3]);
        bits.resize(bits.len().next_multiple_of(8), false);
        let bytes: Vec<u8> = bits.chunks(8).map(|b| b.iter().fold(0, |n, bit| n << 1 | u8::from(*bit))).collect();
        assert_eq!(hdr10plus(&bytes), Some(()));
        for cut in 0..bytes.len() - 1 {
            assert_eq!(hdr10plus(&bytes[..cut]), None, "{cut} bytes");
        }
    }
}
