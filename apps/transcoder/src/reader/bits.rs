// SPDX-License-Identifier: AGPL-3.0-only
//! Reading a file a stretch at a time ([`Window`]) and a header bit by bit
//! ([`Bits`]). Both say `None` past the end, and never read there.

use std::io::{Read, Seek, SeekFrom};

use crate::source::Source;

/// Least read at once, and most while the reading goes straight on.
const LEAST_READ: usize = 8 * 1024;
const MOST_READ: usize = 256 * 1024;
/// Most that one header may ask for.
const MOST_ASKED: usize = 16 * 1024 * 1024;

/// Most reads for a question: each may take a while where the file is on
/// another computer.
const MOST_READS: usize = 1024;

/// A file, with the last stretch read of it. Its reading stops for good once
/// it took more than it may, or too many reads.
pub struct Window {
    source: Source,
    len: u64,
    buf: Vec<u8>,
    /// Where in the file `buf` starts.
    at: u64,
    /// How much the next read takes, if it goes on from this one.
    step: usize,
    /// What may still be read, and in how many reads.
    left: u64,
    reads: usize,
}

impl Window {
    pub fn new(source: Source, most: u64) -> Option<Self> {
        let len = source.len().ok()?;
        Some(Self { source, len, buf: Vec::new(), at: 0, step: 4 * LEAST_READ, left: most, reads: MOST_READS })
    }

    pub fn len(&self) -> u64 {
        self.len
    }

    /// Lets `more` be read, for another question of the same file.
    pub fn allow(&mut self, more: u64) {
        self.left = more;
        self.reads = MOST_READS;
    }

    /// The `n` bytes from `at` on.
    pub fn bytes(&mut self, at: u64, n: usize) -> Option<&[u8]> {
        let end = at.checked_add(n as u64).filter(|end| *end <= self.len)?;
        if at < self.at || end > self.at + self.buf.len() as u64 {
            self.fill(at, n)?;
        }
        let from = (at - self.at) as usize;
        self.buf.get(from..from + n)
    }

    /// Up to `n` bytes from `at` on: fewer where the file ends before.
    pub fn up_to(&mut self, at: u64, n: usize) -> Option<&[u8]> {
        let left = self.len.checked_sub(at)?;
        self.bytes(at, n.min(usize::try_from(left).unwrap_or(usize::MAX)))
    }

    fn fill(&mut self, at: u64, n: usize) -> Option<()> {
        if n > MOST_ASKED {
            return None;
        }
        let known = self.at + self.buf.len() as u64;
        // On from the last read, or a jump ahead.
        let goes_on = !self.buf.is_empty() && (self.at..=known).contains(&at);
        self.step = if goes_on {
            (self.step * 2).min(MOST_READ)
        } else if self.buf.is_empty() {
            self.step
        } else {
            LEAST_READ
        };
        let most = usize::try_from(self.len - at).unwrap_or(usize::MAX);
        let n = n.max(self.step).min(most);
        self.left = self.left.checked_sub(n as u64)?;
        self.reads = self.reads.checked_sub(1)?;
        self.source.seek(SeekFrom::Start(at)).ok()?;
        self.buf.resize(n, 0);
        self.at = at;
        if self.source.read_exact(&mut self.buf).is_err() {
            self.buf.clear();
            return None;
        }
        Some(())
    }
}

/// A header's bits, first to last.
#[derive(Clone)]
pub struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Bits<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    /// How many bits are left.
    pub fn left(&self) -> usize {
        self.data.len() * 8 - self.at
    }

    pub fn bit(&mut self) -> Option<bool> {
        let byte = *self.data.get(self.at / 8)?;
        let bit = byte >> (7 - self.at % 8) & 1;
        self.at += 1;
        Some(bit == 1)
    }

    /// The next `n` bits, 64 at most.
    pub fn bits(&mut self, n: u32) -> Option<u64> {
        if n as usize > self.left() {
            return None;
        }
        let mut value = 0;
        for _ in 0..n {
            value = value << 1 | u64::from(self.bit()?);
        }
        Some(value)
    }

    pub fn skip(&mut self, n: usize) -> Option<()> {
        self.at = self.at.checked_add(n).filter(|at| *at <= self.data.len() * 8)?;
        Some(())
    }

    /// An Exp-Golomb number (H.264's and HEVC's `ue(v)`).
    pub fn ue(&mut self) -> Option<u64> {
        let mut zeros = 0;
        while !self.bit()? {
            zeros += 1;
            if zeros > 32 {
                return None;
            }
        }
        Some((1u64 << zeros) - 1 + self.bits(zeros)?)
    }

    /// [`Self::ue`], no more than `most`.
    pub fn ue_to(&mut self, most: u64) -> Option<u64> {
        self.ue().filter(|n| *n <= most)
    }

    /// A signed one (`se(v)`).
    pub fn se(&mut self) -> Option<i64> {
        let n = self.ue()? as i64;
        Some(if n & 1 == 1 { (n + 1) / 2 } else { -(n / 2) })
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// `fields`, each a number and how many bits it takes, and zeros up to a
    /// whole byte.
    pub fn written(fields: &[(u64, u32)]) -> Vec<u8> {
        let bits: Vec<bool> =
            fields.iter().flat_map(|(value, size)| (0..*size).rev().map(move |bit| value >> bit & 1 == 1)).collect();
        bits.chunks(8).map(|byte| (0..).zip(byte).fold(0, |all, (at, bit)| all | u8::from(*bit) << (7 - at))).collect()
    }

    #[test]
    fn bits_are_read_to_the_last_and_no_further() {
        let mut bits = Bits::new(&[0b1010_0110, 0xFF]);
        assert_eq!(bits.bits(3), Some(0b101));
        assert_eq!(bits.bits(5), Some(0b00110));
        assert_eq!(bits.bits(9), None, "one too many");
        assert_eq!(bits.bits(8), Some(0xFF));
        assert_eq!((bits.bit(), bits.bits(1), bits.skip(1), bits.left()), (None, None, None, 0));
    }

    #[test]
    fn exp_golomb_numbers_are_read_and_endless_ones_refused() {
        // 1, 010, 011, 00100, 00101.
        let mut bits = Bits::new(&[0b1010_0110, 0b0100_0010, 0b1000_0000]);
        assert_eq!([bits.ue(), bits.ue(), bits.ue(), bits.ue()], [Some(0), Some(1), Some(2), Some(3)]);
        assert_eq!(bits.se(), Some(-2));
        assert_eq!(Bits::new(&[0; 40]).ue(), None);
        assert_eq!(Bits::new(&[]).ue(), None);
    }

    #[test]
    fn a_window_reads_so_often_and_no_more() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file");
        std::fs::write(&path, vec![0; 200_000]).unwrap();
        let mut window = Window::new(Source::open(&path).unwrap(), u64::MAX).unwrap();
        // Each a jump ahead or back.
        let reads = (0..2 * MOST_READS).take_while(|nth| window.bytes(*nth as u64 % 2 * 100_000, 1).is_some()).count();
        assert_eq!(reads, MOST_READS);
        window.allow(u64::MAX);
        assert!(window.bytes(0, 1).is_some());
    }

    #[test]
    fn a_window_reads_within_the_file_and_its_allowance() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file");
        let data: Vec<u8> = (0..200_000u32).map(|n| (n % 251) as u8).collect();
        std::fs::write(&path, &data).unwrap();
        let mut window = Window::new(Source::open(&path).unwrap(), 400_000).unwrap();
        assert_eq!(window.bytes(0, 4), Some(&data[..4]));
        assert_eq!(window.bytes(150_000, 40_000), Some(&data[150_000..190_000]));
        assert_eq!(window.bytes(199_999, 1), Some(&data[199_999..]));
        assert_eq!(window.bytes(199_999, 2), None, "past the end");
        assert_eq!(window.bytes(u64::MAX, 2), None);
        assert_eq!(window.up_to(199_990, 100), Some(&data[199_990..]));
        for at in (0..20).map(|n| n * 9_000) {
            if window.bytes(at, 30_000).is_none() {
                return;
            }
        }
        panic!("read more than it may");
    }
}
