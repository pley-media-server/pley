//! Finding a time in a file without an index, by reading here and there in it.

use std::ops::Range;

use crate::{Result, Ticks};

/// How close two places of a video are to go on from the first one by reading.
pub(crate) const NEAR: u64 = 2 << 20;

/// The start of the last unit (a cluster, a fragment, a packet with a time) that starts at or
/// before `to`, within `places`, whose first unit starts at its start. `first` finds the first
/// unit from a place on, before another, and its time. `duration` helps guessing. Two places as
/// close as `near` are gone through one unit after another.
pub(crate) fn last_before(
    places: Range<u64>,
    near: u64,
    duration: Option<Ticks>,
    to: Ticks,
    mut first: impl FnMut(u64, u64) -> Result<Option<(u64, Ticks)>>,
) -> Result<u64> {
    let (mut low, mut high) = (places.start, places.end);
    let mut low_time = 0;
    let mut high_time = duration;
    for round in 0..48 {
        if high.saturating_sub(low) <= near {
            break;
        }
        let wide = high - low;
        // Where the time would be if the bitrate were even, a little before; every other time the
        // middle, which halves whatever the bitrate.
        let guess = high_time.filter(|t| round % 2 == 0 && *t > low_time && to >= low_time).map(|high_time| {
            let share = (to - low_time) as f64 / (high_time - low_time) as f64;
            low + (wide as f64 * (share - 0.02).clamp(0.0, 0.98)) as u64
        });
        let from = guess.unwrap_or(low + wide / 2).max(low + 1);
        match first(from, high)? {
            Some((at, time)) if time <= to => {
                if at == low {
                    break;
                }
                (low, low_time) = (at, time);
            }
            Some((_, time)) => {
                high = from;
                high_time = Some(time);
            }
            None => high = from,
        }
    }
    // The rest one by one: there are few left.
    for _ in 0..10_000 {
        match first(low + 1, high)? {
            Some((at, time)) if time <= to && at > low => low = at,
            _ => break,
        }
    }
    Ok(low)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Units at uneven places: how many reads it takes to find each time.
    #[test]
    fn the_last_unit_before_a_time_is_found_in_few_reads() {
        let mut units = Vec::new();
        let mut at = 100;
        for n in 0..5000u64 {
            units.push((at, n as Ticks * 10));
            at += 1_000 + n * n % 7_919 * 300;
        }
        let end = at;
        for to in [0, 5, 10, 14_999, 25_000, 49_990, 60_000] {
            let mut reads = 0;
            let found = last_before(100..end, 2 << 20, Some(50_000), to, |from, before| {
                reads += 1;
                Ok(units.iter().find(|(at, _)| *at >= from && *at < before).copied())
            });
            let expected = units.iter().rev().find(|(_, time)| *time <= to).unwrap().0;
            assert_eq!(found, Ok(expected), "{to}");
            assert!(reads < 40, "{reads} reads");
        }
    }
}
