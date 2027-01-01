// SPDX-License-Identifier: AGPL-3.0-only
//! Tags as FFmpeg keeps them while it reads a music file ([`Dict`]). What
//! becomes of a name that is there twice, or that two formats spell
//! differently, depends on the order it keeps them in, so that is kept too.

use std::collections::HashMap;

use super::{Sure, Unsure};

/// Most tags of one file, and most bytes in them all.
const MOST: usize = 1000;
const MOST_SAID: usize = 4 * 1024 * 1024;

/// Names and values, in FFmpeg's order. They are C's strings: bytes of any
/// kind, up to the first zero.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dict(Vec<(Vec<u8>, Vec<u8>)>);

/// `bytes` as C reads them: up to the first zero.
pub fn until_zero(bytes: &[u8]) -> &[u8] {
    bytes.iter().position(|byte| *byte == 0).map_or(bytes, |end| &bytes[..end])
}

impl Dict {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn find(&self, name: &[u8]) -> Option<usize> {
        self.0.iter().position(|(known, _)| known.eq_ignore_ascii_case(name))
    }

    pub fn get(&self, name: &str) -> Option<&[u8]> {
        self.find(name.as_bytes()).map(|at| &*self.0[at].1)
    }

    /// The first whose name is `name`, in this very case.
    pub fn get_exactly(&self, name: &str) -> Option<&[u8]> {
        self.0.iter().find(|(known, _)| known == name.as_bytes()).map(|(_, value)| &**value)
    }

    /// The tags whose names start with `start`, whatever its case.
    pub fn starting(&self, start: &str) -> impl Iterator<Item = (&[u8], &[u8])> {
        let starts = |name: &[u8]| name.get(..start.len()).is_some_and(|n| n.eq_ignore_ascii_case(start.as_bytes()));
        self.0.iter().filter(move |(name, _)| starts(name)).map(|(name, value)| (&**name, &**value))
    }

    fn push(&mut self, name: &[u8], value: Vec<u8>) -> Sure<()> {
        if self.0.len() == MOST {
            return Err(Unsure("a great many tags"));
        }
        let said: usize = self.0.iter().map(|(name, value)| name.len() + value.len()).sum();
        if said + name.len() + value.len() > MOST_SAID {
            return Err(Unsure("tags that say a great deal"));
        }
        self.0.push((name.to_vec(), value));
        Ok(())
    }

    /// Takes the first of this name out. (The last then has its place.)
    pub fn remove(&mut self, name: &str) -> Option<Vec<u8>> {
        self.find(name.as_bytes()).map(|at| self.0.swap_remove(at).1)
    }

    /// Sets a tag, in place of the first of its name.
    pub fn set(&mut self, name: &[u8], value: &[u8]) -> Sure<()> {
        if let Some(at) = self.find(name) {
            self.0.swap_remove(at);
        }
        self.push(name, value.to_vec())
    }

    /// Sets a tag where there is none of its name.
    pub fn set_first(&mut self, name: &[u8], value: &[u8]) -> Sure<()> {
        if self.find(name).is_some() {
            return Ok(());
        }
        self.push(name, value.to_vec())
    }

    /// Sets a tag, after what is there of its name and a semicolon. (FFmpeg
    /// adds the two one after the other, and where there are two of the name,
    /// one to each.)
    pub fn join(&mut self, name: &[u8], value: &[u8]) -> Sure<()> {
        if self.find(name).is_some() {
            self.append(name, b";")?;
        }
        self.append(name, value)
    }

    /// Adds `more` to the first of this name, or sets it.
    fn append(&mut self, name: &[u8], more: &[u8]) -> Sure<()> {
        let mut whole = self.find(name).map(|at| self.0.swap_remove(at).1).unwrap_or_default();
        whole.extend_from_slice(more);
        self.push(name, whole)
    }

    /// Gives the tags that `names` has another name for that name. Two of a
    /// name stay, unless they say the same.
    pub fn rename(&mut self, names: &[(&str, &str)]) -> Sure<()> {
        let mut renamed = Dict::default();
        for (name, value) in std::mem::take(&mut self.0) {
            let other = names.iter().find(|(from, _)| name.eq_ignore_ascii_case(from.as_bytes()));
            let name = other.map_or(&*name, |(_, to)| to.as_bytes());
            if !renamed.0.iter().any(|(known, said)| known.eq_ignore_ascii_case(name) && *said == value) {
                renamed.push(name, value)?;
            }
        }
        *self = renamed;
        Ok(())
    }

    /// The tags as the probe takes them from ffprobe: of two of a name, the
    /// later. Two names that only differ in case are in no order there.
    pub fn into_map(self) -> Sure<HashMap<String, String>> {
        let mut cases: HashMap<String, String> = HashMap::new();
        let mut map = HashMap::new();
        for (name, value) in self.0 {
            let name = shown(&name);
            let known = cases.entry(name.to_ascii_lowercase()).or_insert_with(|| name.clone());
            if *known != name {
                return Err(Unsure("a tag that is there in two cases"));
            }
            map.insert(name, shown(&value));
        }
        Ok(map)
    }
}

impl IntoIterator for Dict {
    type Item = (Vec<u8>, Vec<u8>);
    type IntoIter = std::vec::IntoIter<Self::Item>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

/// `bytes` as ffprobe prints them: a mark in place of what isn't UTF-8. (One
/// for a character that is well made and isn't one, and one for every byte
/// that starts none, or whose character is cut short.)
fn shown(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&first) = bytes.get(at) {
        at += 1;
        let more = match first {
            0..0x80 => {
                text.push(char::from(first));
                continue;
            }
            0xC0..0xFE => first.leading_ones() as usize - 1,
            _ => {
                text.push(char::REPLACEMENT_CHARACTER);
                continue;
            }
        };
        let rest = bytes.get(at..at + more).filter(|rest| rest.iter().all(|byte| byte & 0xC0 == 0x80));
        let known = rest.and_then(|rest| {
            at += more;
            let first = u32::from(first) & (0x3F >> more);
            let code = rest.iter().fold(first, |code, byte| code << 6 | u32::from(byte & 0x3F));
            let least = [0, 0x80, 0x800, 0x1_0000, 0x20_0000, 0x400_0000][more];
            char::from_u32(code).filter(|_| code >= least && !matches!(code, 0xFFFE | 0xFFFF))
        });
        text.push(known.unwrap_or(char::REPLACEMENT_CHARACTER));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(dict: &Dict) -> Vec<String> {
        dict.0.iter().map(|(name, value)| format!("{}={}", name.escape_ascii(), value.escape_ascii())).collect()
    }

    #[test]
    fn the_last_takes_the_place_of_one_that_is_set_again() {
        let mut dict = Dict::default();
        for (name, value) in [("a", "1"), ("b", "2"), ("c", "3"), ("A", "4")] {
            dict.set(name.as_bytes(), value.as_bytes()).unwrap();
        }
        assert_eq!(names(&dict), ["c=3", "b=2", "A=4"]);
        dict.set_first(b"B", b"5").unwrap();
        assert_eq!((dict.get("B"), dict.get_exactly("B")), (Some(&b"2"[..]), None));
        assert_eq!(dict.remove("C"), Some(b"3".to_vec()));
        assert_eq!(names(&dict), ["A=4", "b=2"]);
        assert_eq!((dict.starting("a").count(), dict.starting("ab").count()), (1, 0));
    }

    #[test]
    fn repeated_tags_are_joined_or_kept_apart() {
        let mut dict = Dict::default();
        for (name, value) in [("ARTIST", "One"), ("TRACKNUMBER", "1"), ("artist", "Two"), ("track", "2")] {
            dict.join(name.as_bytes(), value.as_bytes()).unwrap();
        }
        assert_eq!(names(&dict), ["TRACKNUMBER=1", "artist=One;Two", "track=2"]);
        dict.rename(&[("TRACKNUMBER", "track")]).unwrap();
        assert_eq!(names(&dict), ["track=1", "artist=One;Two", "track=2"]);
        dict.join(b"track", b"3").unwrap();
        assert_eq!(names(&dict), ["track=1;", "artist=One;Two", "track=23"]);
        assert_eq!(dict.into_map().unwrap()["track"], "23", "the later");

        let mut same = Dict(vec![(b"TDRC".to_vec(), b"1999".to_vec()), (b"TDRL".to_vec(), b"1999".to_vec())]);
        same.rename(&[("TDRC", "date"), ("TDRL", "date")]).unwrap();
        assert_eq!(names(&same), ["date=1999"]);
    }

    #[test]
    fn what_ffprobe_has_in_no_order_is_left_to_it() {
        let two = |one: &[u8], other: &[u8]| Dict(vec![(one.to_vec(), b"1".to_vec()), (other.to_vec(), b"2".to_vec())]);
        assert!(two(b"track", b"TRACK").into_map().is_err());
        assert_eq!(two(b"track", b"track").into_map().unwrap().len(), 1);
        assert_eq!((until_zero(b"ab\0c"), until_zero(b"ab")), (&b"ab"[..], &b"ab"[..]));
    }

    #[test]
    fn only_so_many_tags_are_kept_and_only_so_much_of_them() {
        let mut dict = Dict::default();
        for name in 0..MOST {
            dict.set(name.to_string().as_bytes(), b"a").unwrap();
        }
        dict.set(b"0", b"b").unwrap();
        assert!(dict.set(b"one more", b"a").is_err());
        let mut dict = Dict::default();
        for _ in 0..8 {
            dict.join(b"", &[b'a'; MOST_SAID / 8 - 1]).unwrap();
        }
        assert!(dict.clone().join(b"a", b"").is_ok() && dict.clone().join(b"a", b"b").is_err());
        assert!(dict.join(b"", b"b").is_err());
    }

    #[test]
    fn what_isnt_utf_8_is_marked() {
        assert_eq!(shown("Björk 日本 🎵".as_bytes()), "Björk 日本 🎵");
        assert_eq!(shown(b"Bj\xF6rk"), "Bj\u{FFFD}rk", "Latin-1");
        assert_eq!(shown(b"a\xC3"), "a\u{FFFD}", "cut short");
        assert_eq!(shown(b"a\xE6\x97b"), "a\u{FFFD}\u{FFFD}b", "each of its bytes");
        assert_eq!(
            shown(b"\xED\xA0\x80b\xC0\x80c\xFEd"),
            "\u{FFFD}b\u{FFFD}c\u{FFFD}d",
            "half a pair, one too long, no start"
        );
        assert_eq!(shown(b"\xEF\xBF\xBE\xF8\x88\x80\x80\x80!"), "\u{FFFD}\u{FFFD}!", "no character, and five bytes");
    }
}
