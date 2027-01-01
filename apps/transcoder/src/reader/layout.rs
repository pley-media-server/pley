// SPDX-License-Identifier: AGPL-3.0-only
//! Which speakers a sound is for, and ffprobe's names of the sets of them.

/// A speaker's bit in a set of them, and its name, in order.
pub const SPEAKERS: [(u64, &str); 18] = [
    (1, "FL"),
    (1 << 1, "FR"),
    (1 << 2, "FC"),
    (1 << 3, "LFE"),
    (1 << 4, "BL"),
    (1 << 5, "BR"),
    (1 << 6, "FLC"),
    (1 << 7, "FRC"),
    (1 << 8, "BC"),
    (1 << 9, "SL"),
    (1 << 10, "SR"),
    (1 << 11, "TC"),
    (1 << 12, "TFL"),
    (1 << 13, "TFC"),
    (1 << 14, "TFR"),
    (1 << 15, "TBL"),
    (1 << 16, "TBC"),
    (1 << 17, "TBR"),
];

pub const FL: u64 = 1;
pub const FR: u64 = 1 << 1;
pub const FC: u64 = 1 << 2;
pub const LFE: u64 = 1 << 3;
pub const BL: u64 = 1 << 4;
pub const BR: u64 = 1 << 5;
pub const FLC: u64 = 1 << 6;
pub const FRC: u64 = 1 << 7;
pub const BC: u64 = 1 << 8;
pub const SL: u64 = 1 << 9;
pub const SR: u64 = 1 << 10;
pub const TC: u64 = 1 << 11;
pub const TFL: u64 = 1 << 12;
pub const TFC: u64 = 1 << 13;
pub const TFR: u64 = 1 << 14;
pub const STEREO: u64 = FL | FR;
pub const FRONT: u64 = STEREO | FC;

/// The sets that have a name of their own.
const NAMED: [(u64, &str); 28] = [
    (FC, "mono"),
    (STEREO, "stereo"),
    (STEREO | LFE, "2.1"),
    (FRONT, "3.0"),
    (STEREO | BC, "3.0(back)"),
    (FRONT | BC, "4.0"),
    (STEREO | BL | BR, "quad"),
    (STEREO | SL | SR, "quad(side)"),
    (FRONT | LFE, "3.1"),
    (FRONT | BL | BR, "5.0"),
    (FRONT | SL | SR, "5.0(side)"),
    (FRONT | BC | LFE, "4.1"),
    (FRONT | LFE | BL | BR, "5.1"),
    (FRONT | LFE | SL | SR, "5.1(side)"),
    (FRONT | SL | SR | BC, "6.0"),
    (STEREO | SL | SR | FLC | FRC, "6.0(front)"),
    (FRONT | LFE | TFL | TFR, "3.1.2"),
    (FRONT | BL | BR | BC, "hexagonal"),
    (FRONT | LFE | SL | SR | BC, "6.1"),
    (FRONT | LFE | BL | BR | BC, "6.1(back)"),
    (STEREO | SL | SR | FLC | FRC | LFE, "6.1(front)"),
    (FRONT | SL | SR | BL | BR, "7.0"),
    (FRONT | SL | SR | FLC | FRC, "7.0(front)"),
    (FRONT | LFE | SL | SR | BL | BR, "7.1"),
    (FRONT | LFE | BL | BR | FLC | FRC, "7.1(wide)"),
    (FRONT | LFE | SL | SR | FLC | FRC, "7.1(wide-side)"),
    (FRONT | LFE | SL | SR | TFL | TFR, "5.1.2"),
    (FRONT | LFE | BL | BR | TFL | TFR, "5.1.2(back)"),
];

/// ffprobe's name of the speakers in `set`. `None` for one with speakers
/// that aren't in [`SPEAKERS`], or whose name isn't known here.
pub fn name(set: u64) -> Option<String> {
    if let Some((_, name)) = NAMED.iter().find(|(named, _)| *named == set) {
        return Some((*name).to_owned());
    }
    // (Those with more than eight have names too: 7.1.4 and so on.)
    let known = SPEAKERS.iter().fold(0, |all, (bit, _)| all | bit);
    if set & !known != 0 || !(1..=8).contains(&set.count_ones()) {
        return None;
    }
    let speakers: Vec<&str> = SPEAKERS.iter().filter(|(bit, _)| set & bit != 0).map(|(_, name)| *name).collect();
    // (A cube and an octagon are named.)
    let octagon = FRONT | SL | SR | BL | BR | BC;
    let cube = STEREO | BL | BR | TFL | TFR | 1 << 15 | 1 << 17;
    (set != octagon && set != cube).then(|| format!("{} channels ({})", speakers.len(), speakers.join("+")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sets_of_speakers_are_named_as_ffprobe_does() {
        assert_eq!(name(FRONT | LFE | SL | SR).as_deref(), Some("5.1(side)"));
        assert_eq!(name(FC | LFE).as_deref(), Some("2 channels (FC+LFE)"));
        assert_eq!(name(0), None);
        assert_eq!(name(1 << 40), None);
        assert_eq!(name(FRONT | SL | SR | BL | BR | BC), None, "an octagon");
    }
}
