//! How the upload is divided between the streams that leave the house: an
//! even share each, where a stream that needs less than its share leaves the
//! rest to the others (max-min fairness), within what each account may use
//! and what one stream may.

use std::collections::BTreeMap;

/// The most any stream is given, in kbps: no limit at all (10 Gbps).
pub const NO_LIMIT: u32 = 10_000_000;

/// What one stream asks for, in kbps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Want {
    pub user: i64,
    /// What it can't go below: a stream that can't change needs all it takes.
    pub least: u32,
    /// What it has no use beyond.
    pub most: u32,
}

/// The limits, in kbps; `None`: none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Limits {
    /// Everything that leaves the house.
    pub total: Option<u32>,
    /// Each stream.
    pub stream: Option<u32>,
    /// Everything one account plays, by account.
    pub users: BTreeMap<i64, u32>,
}

impl Limits {
    /// Whether anything holds back `user`'s streams.
    pub fn any_for(&self, user: i64) -> bool {
        self.total.is_some() || self.stream.is_some() || self.users.contains_key(&user)
    }
}

/// Each of `wants`' share of the upload, in kbps, in their order. What can't
/// be lowered is given even past a limit: it plays already, and cutting it
/// short would only stop it.
pub fn share(wants: &[Want], limits: &Limits) -> Vec<u32> {
    let mut wants = wants.to_vec();
    if let Some(stream) = limits.stream {
        for want in &mut wants {
            want.most = want.most.min(stream).max(want.least);
        }
    }
    for (user, most) in &limits.users {
        let theirs: Vec<usize> = (0..wants.len()).filter(|i| wants[*i].user == *user).collect();
        let level = level(theirs.iter().map(|i| &wants[*i]), *most);
        for i in theirs {
            wants[i].most = at(&wants[i], level);
        }
    }
    let level = limits.total.map_or(NO_LIMIT, |total| level(wants.iter(), total));
    wants.iter().map(|want| at(want, level)).collect()
}

/// What `want` gets when everyone is offered `level`.
fn at(want: &Want, level: u32) -> u32 {
    level.min(want.most).max(want.least)
}

/// The highest level that `wants` can all be offered within `most`.
fn level<'a>(wants: impl Iterator<Item = &'a Want> + Clone, most: u32) -> u32 {
    let (mut low, mut high) = (0, NO_LIMIT);
    while low < high {
        let middle = low + (high - low).div_ceil(2);
        let taken: u64 = wants.clone().map(|want| u64::from(at(want, middle))).sum();
        if taken <= u64::from(most) { low = middle } else { high = middle - 1 }
    }
    low
}

#[cfg(test)]
mod tests {
    use super::*;

    fn want(user: i64, least: u32, most: u32) -> Want {
        Want { user, least, most }
    }

    fn total(kbps: u32) -> Limits {
        Limits { total: Some(kbps), ..Limits::default() }
    }

    #[test]
    fn streams_get_an_even_share_as_people_join() {
        let wants: Vec<Want> = (1..=4).map(|user| want(user, 1_500, 40_000)).collect();
        assert_eq!(share(&wants[..1], &total(10_000)), [10_000]);
        assert_eq!(share(&wants[..2], &total(10_000)), [5_000, 5_000]);
        assert_eq!(share(&wants, &total(10_000)), [2_500; 4]);
        assert_eq!(share(&[], &total(10_000)), [0; 0]);
    }

    #[test]
    fn what_one_stream_has_no_use_for_goes_to_the_others() {
        let wants = [want(1, 400, 400), want(2, 1_500, 4_000), want(3, 1_500, 40_000)];
        assert_eq!(share(&wants, &total(12_000)), [400, 4_000, 7_600]);
        assert_eq!(share(&wants, &total(6_000)), [400, 2_800, 2_800]);
    }

    #[test]
    fn a_stream_that_cant_change_keeps_what_it_takes() {
        let wants = [want(1, 7_000, 7_000), want(2, 1_500, 40_000)];
        assert_eq!(share(&wants, &total(10_000)), [7_000, 3_000]);
        // Nothing is left: the other is still offered its least.
        assert_eq!(share(&wants, &total(6_000)), [7_000, 1_500]);
    }

    #[test]
    fn an_account_shares_its_own_limit_between_its_streams() {
        let limits = Limits { total: Some(30_000), users: [(1, 6_000)].into(), ..Limits::default() };
        let wants = [want(1, 1_500, 40_000), want(1, 1_500, 40_000), want(2, 1_500, 40_000)];
        assert_eq!(share(&wants, &limits), [3_000, 3_000, 24_000]);
        // An account's limit is no promise: the total comes first.
        let limits = Limits { total: Some(6_000), ..limits };
        assert_eq!(share(&wants, &limits), [2_000; 3]);
        // Alone, without a total.
        let limits = Limits { total: None, ..limits };
        assert_eq!(share(&wants, &limits), [3_000, 3_000, 40_000]);
    }

    #[test]
    fn one_stream_takes_no_more_than_its_limit() {
        let limits = Limits { stream: Some(8_000), ..total(20_000) };
        assert_eq!(share(&[want(1, 1_500, NO_LIMIT)], &limits), [8_000]);
        assert_eq!(share(&[want(1, 1_500, NO_LIMIT); 4], &limits), [5_000; 4]);
        assert!(limits.any_for(1));
        assert!(!Limits { users: [(2, 1)].into(), ..Limits::default() }.any_for(1));
    }

    #[test]
    fn nothing_is_held_back_without_a_limit() {
        assert_eq!(share(&[want(1, 1_500, 40_000), want(2, 9, NO_LIMIT)], &Limits::default()), [40_000, NO_LIMIT]);
    }
}
