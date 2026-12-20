//! What to record, and what fits the tuners: [`plan`], a function of the
//! series to record, the guide, the recordings and the sources, with no
//! clock or database of its own. The recorder's one task runs it and
//! applies what it says ([`super::recordings`]).
//!
//! - A series records the airings of its title (on its channel, or any)
//!   from now on, only those the guide marks new while `new_only`, each
//!   episode once for each person: an airing is skipped when its owner has
//!   that episode recorded or to come, told by the guide's program id, else
//!   its season and episode, else its subtitle (none of them known: none
//!   skipped), or has the same airing on a copy of the channel.
//! - Guide changes never cancel: a series' airing the guide moved (the same
//!   title within two hours on that channel) is followed, only while the
//!   guide has programs there; one asked for alone keeps its times.
//! - Each source records no more channels at once than its connections,
//!   and the server no more than [`AT_ONCE`] recordings: those under way
//!   first, then the oldest asked for, one asked for alone before a
//!   series'. The ones that don't fit are conflicts, still scheduled,
//!   looked at again each time.

use std::collections::{HashMap, HashSet};

/// The most recordings under way at once on the server.
pub const AT_ONCE: usize = 8;
/// The most recordings scheduled for one person, and for the server.
pub const PER_USER: usize = 200;
pub const SCHEDULED: usize = 2000;
/// How far an airing the guide moved is followed.
pub const MOVED_WITHIN: i64 = 2 * 3600;

/// `title` folded as series match it: lower case, letters and digits.
pub fn fold(title: &str) -> String {
    title.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// A series to record.
#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub id: i64,
    pub user_id: i64,
    pub title_key: String,
    /// On this channel only; any channel when `None`.
    pub channel_id: Option<i64>,
    pub new_only: bool,
    pub padding_before: i64,
    pub padding_after: i64,
    pub created_at: i64,
}

/// A program in the guide, on a channel shown.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Airing {
    pub channel_id: i64,
    pub start: i64,
    pub stop: i64,
    pub title: String,
    pub title_key: String,
    pub subtitle: Option<String>,
    pub description: Option<String>,
    pub categories: Vec<String>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub program_key: Option<String>,
    pub is_new: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Scheduled,
    Recording,
    Done,
    Failed,
    Canceled,
}

/// Someone a recording is for.
#[derive(Debug, Clone, PartialEq)]
pub struct Owner {
    pub user_id: i64,
    /// The series it came from; `None`: asked for alone.
    pub rule_id: Option<i64>,
    /// They canceled it before it was done.
    pub canceled: bool,
    /// When they asked for it: the oldest asked for fits first.
    pub since: i64,
}

/// A recording, as the database has it.
#[derive(Debug, Clone, PartialEq)]
pub struct Recording {
    pub id: i64,
    /// `None`: the channel is gone.
    pub channel_id: Option<i64>,
    pub start: i64,
    pub stop: i64,
    pub padding_before: i64,
    pub padding_after: i64,
    pub state: State,
    pub conflict: bool,
    pub title_key: String,
    pub subtitle: Option<String>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub program_key: Option<String>,
    pub owners: Vec<Owner>,
}

impl Recording {
    fn active_owners(&self) -> impl Iterator<Item = &Owner> {
        self.owners.iter().filter(|o| !o.canceled)
    }

    /// When it starts and stops recording, padding and all.
    fn window(&self) -> (i64, i64) {
        (self.start - self.padding_before, self.stop + self.padding_after)
    }
}

/// Where a channel can be recorded: its source, then its copies on others
/// ([`super::LiveTv::twins`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Placement {
    /// `(channel_id, source_id)`, the channel itself first.
    pub on: Vec<(i64, i64)>,
}

/// Everything the plan is made of.
pub struct World<'a> {
    pub now: i64,
    /// The series of people who may record now.
    pub rules: &'a [Rule],
    /// The guide from now on, of the channels shown.
    pub airings: &'a [Airing],
    pub recordings: &'a [Recording],
    /// Where each channel can be recorded.
    pub channels: &'a HashMap<i64, Placement>,
    /// Each source's connections (0: no limit).
    pub sources: &'a HashMap<i64, i64>,
}

/// What to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// Record `airing` for `user_id` (by series `rule_id`): a new
    /// recording, or the one of that airing with another owner.
    Schedule { airing: Airing, user_id: i64, rule_id: i64, padding_before: i64, padding_after: i64, conflict: bool },
    /// The guide moved recording `id`'s airing to `to`.
    Move { id: i64, to: Airing },
    /// Recording `id` doesn't fit the tuners at its time, or fits again.
    Conflict { id: i64, conflict: bool },
}

/// What tells an episode apart, for a series to record it once.
struct Episode<'a> {
    title_key: &'a str,
    program_key: Option<&'a str>,
    numbers: Option<(i64, i64)>,
    subtitle: Option<String>,
}

impl<'a> Episode<'a> {
    fn of_airing(a: &'a Airing) -> Self {
        Episode {
            title_key: &a.title_key,
            program_key: a.program_key.as_deref(),
            numbers: a.season.zip(a.episode),
            subtitle: a.subtitle.as_deref().map(fold).filter(|s| !s.is_empty()),
        }
    }

    fn of_recording(r: &'a Recording) -> Self {
        Episode {
            title_key: &r.title_key,
            program_key: r.program_key.as_deref(),
            numbers: r.season.zip(r.episode),
            subtitle: r.subtitle.as_deref().map(fold).filter(|s| !s.is_empty()),
        }
    }

    /// The same episode: by the guide's id when both have one, else by
    /// season and episode, else by subtitle; never when nothing tells.
    fn same(&self, other: &Episode<'_>) -> bool {
        if self.title_key != other.title_key {
            return false;
        }
        if let (Some(a), Some(b)) = (self.program_key, other.program_key) {
            return a == b;
        }
        if let (Some(a), Some(b)) = (self.numbers, other.numbers) {
            return a == b;
        }
        matches!((&self.subtitle, &other.subtitle), (Some(a), Some(b)) if a == b)
    }
}

/// A recording to place on the tuners: one there, or one to schedule.
struct Wanted {
    /// The recording's id; `None` for the `n`th schedule.
    id: Option<i64>,
    schedule: Option<usize>,
    channel_id: Option<i64>,
    window: (i64, i64),
    under_way: bool,
    since: i64,
    alone: bool,
    conflict: bool,
}

pub fn plan(world: &World<'_>) -> Vec<Change> {
    let now = world.now;
    let mut changes = Vec::new();
    // The airings taken, moved recordings' new times among them.
    let mut taken: HashSet<(i64, i64)> =
        world.recordings.iter().filter_map(|r| r.channel_id.map(|c| (c, r.start))).collect();
    let by_airing: HashMap<(i64, i64), &Recording> =
        world.recordings.iter().filter_map(|r| r.channel_id.map(|c| ((c, r.start), r))).collect();
    let mut on_channel: HashMap<i64, Vec<&Airing>> = HashMap::new();
    for a in world.airings {
        on_channel.entry(a.channel_id).or_default().push(a);
    }

    // Airings the guide moved, followed while it has programs there.
    let mut moved: HashMap<i64, &Airing> = HashMap::new();
    for r in world.recordings {
        let Some(channel) = r.channel_id else { continue };
        let series_only = r.active_owners().next().is_some() && r.active_owners().all(|o| o.rule_id.is_some());
        if r.state != State::Scheduled || !series_only || r.start - r.padding_before <= now {
            continue;
        }
        let airings = on_channel.get(&channel).map(Vec::as_slice).unwrap_or_default();
        let around = |a: &&&Airing| a.stop > r.start - MOVED_WITHIN && a.start < r.stop + MOVED_WITHIN;
        if !airings.iter().any(|a| around(&a))
            || airings.iter().any(|a| a.start == r.start && a.title_key == r.title_key)
        {
            continue;
        }
        let nearest = airings
            .iter()
            .filter(|a| a.title_key == r.title_key && a.start > now && (a.start - r.start).abs() <= MOVED_WITHIN)
            .filter(|a| !taken.contains(&(channel, a.start)))
            .min_by_key(|a| ((a.start - r.start).abs(), a.start));
        if let Some(to) = nearest {
            taken.insert((channel, to.start));
            moved.insert(r.id, to);
            changes.push(Change::Move { id: r.id, to: (*to).clone() });
        }
    }

    // Each person's recordings, to tell the episodes they have apart.
    let mut theirs: HashMap<i64, Vec<&Recording>> = HashMap::new();
    for r in world.recordings {
        if matches!(r.state, State::Failed | State::Canceled) {
            continue;
        }
        for o in r.active_owners() {
            theirs.entry(o.user_id).or_default().push(r);
        }
    }
    let mut declined: HashMap<i64, Vec<&Recording>> = HashMap::new();
    for r in world.recordings {
        for o in r.owners.iter().filter(|o| o.canceled) {
            declined.entry(o.user_id).or_default().push(r);
        }
    }
    let to_come = |r: &Recording| matches!(r.state, State::Scheduled | State::Recording);
    let mut scheduled_by: HashMap<i64, usize> = HashMap::new();
    for (user, list) in &theirs {
        scheduled_by.insert(*user, list.iter().filter(|r| r.state == State::Scheduled).count());
    }
    let mut scheduled =
        world.recordings.iter().filter(|r| r.state == State::Scheduled && r.active_owners().next().is_some()).count();

    // The series' airings, oldest series first, each airing in time order.
    let mut rules: Vec<&Rule> = world.rules.iter().collect();
    rules.sort_by_key(|r| (r.created_at, r.id));
    let mut airings: Vec<&Airing> = world.airings.iter().filter(|a| a.stop > now + 60).collect();
    airings.sort_by_key(|a| (a.start, a.channel_id));
    // What each person gets in this plan: `(user, airing)`.
    let mut planned: Vec<(i64, &Airing, &Rule)> = Vec::new();
    for rule in rules {
        for a in &airings {
            if a.title_key != rule.title_key
                || rule.channel_id.is_some_and(|c| c != a.channel_id)
                || (rule.new_only && !a.is_new)
                || !world.channels.contains_key(&a.channel_id)
            {
                continue;
            }
            // The airing has a recording already: theirs, canceled by them, or one done or failed.
            if let Some(r) = by_airing.get(&(a.channel_id, a.start)) {
                let mine = r.owners.iter().any(|o| o.user_id == rule.user_id);
                if mine || !matches!(r.state, State::Scheduled | State::Canceled) {
                    continue;
                }
            }
            let episode = Episode::of_airing(a);
            let copies = &world.channels[&a.channel_id].on;
            // An episode they canceled isn't scheduled again at another time either.
            let declined =
                declined.get(&rule.user_id).into_iter().flatten().any(|r| Episode::of_recording(r).same(&episode));
            let have = declined
                || theirs.get(&rule.user_id).into_iter().flatten().any(|r| {
                    Episode::of_recording(r).same(&episode)
                        || (to_come(r)
                            && r.start == a.start
                            && r.channel_id.is_some_and(|c| copies.iter().any(|(id, _)| *id == c)))
                });
            let planned_now = planned.iter().any(|(user, b, _)| {
                *user == rule.user_id
                    && (Episode::of_airing(b).same(&episode)
                        || (b.start == a.start && copies.iter().any(|(id, _)| *id == b.channel_id)))
            });
            if have || planned_now {
                continue;
            }
            let count = scheduled_by.entry(rule.user_id).or_insert(0);
            if *count >= PER_USER || scheduled >= SCHEDULED {
                break;
            }
            *count += 1;
            // Another person's of the same airing gains an owner: not a recording more.
            if !by_airing.get(&(a.channel_id, a.start)).is_some_and(|r| r.state == State::Scheduled) {
                scheduled += 1;
            }
            planned.push((rule.user_id, a, rule));
        }
    }

    // What fits the tuners: those under way first, then the oldest asked
    // for, one asked for alone before a series'.
    let mut wanted: Vec<Wanted> = Vec::new();
    for r in world.recordings {
        let active = r.active_owners().next().is_some();
        if !active || !to_come(r) {
            continue;
        }
        let (start, stop) = match moved.get(&r.id) {
            Some(to) => (to.start - r.padding_before, to.stop + r.padding_after),
            None => r.window(),
        };
        if stop <= now {
            continue;
        }
        let first = r.active_owners().min_by_key(|o| (o.since, o.rule_id.is_some()));
        wanted.push(Wanted {
            id: Some(r.id),
            schedule: None,
            channel_id: r.channel_id,
            window: (start, stop),
            under_way: r.state == State::Recording,
            since: first.map_or(i64::MAX, |o| o.since),
            alone: first.is_some_and(|o| o.rule_id.is_none()),
            conflict: r.conflict,
        });
    }
    let mut schedules: Vec<(Airing, i64, &Rule, bool)> = Vec::new();
    for (user, a, rule) in &planned {
        let existing = by_airing.get(&(a.channel_id, a.start)).filter(|r| r.state == State::Scheduled);
        if existing.is_some_and(|r| r.active_owners().next().is_some()) {
            // Placed as the recording it joins.
            schedules.push(((*a).clone(), *user, rule, existing.unwrap().conflict));
            continue;
        }
        wanted.push(Wanted {
            id: existing.map(|r| r.id),
            schedule: Some(schedules.len()),
            channel_id: Some(a.channel_id),
            window: (a.start - rule.padding_before, a.stop + rule.padding_after),
            under_way: false,
            since: rule.created_at,
            alone: false,
            conflict: false,
        });
        schedules.push(((*a).clone(), *user, rule, false));
    }
    wanted.sort_by_key(|w| (!w.under_way, w.since, !w.alone, w.window.0));
    let mut placed: HashMap<i64, Vec<Placed>> = HashMap::new();
    let mut all: Vec<(i64, i64)> = Vec::new();
    for w in &wanted {
        let fits = w.channel_id.and_then(|c| world.channels.get(&c)).is_none_or(|placement| {
            overlapping(&all, w.window) < AT_ONCE
                && placement.on.iter().any(|(channel, source)| {
                    let max = world.sources.get(source).copied().unwrap_or(1);
                    let ok = max <= 0 || channels_at_once(placed.get(source), *channel, w.window) <= max as usize;
                    if ok {
                        placed.entry(*source).or_default().push((*channel, w.window));
                    }
                    ok
                })
        });
        if fits && w.channel_id.is_some() {
            all.push(w.window);
        }
        let conflict = !fits;
        match (w.schedule, w.id) {
            (Some(n), _) => schedules[n].3 = conflict,
            (None, Some(id)) if conflict != w.conflict => changes.push(Change::Conflict { id, conflict }),
            _ => {}
        }
    }
    for (airing, user_id, rule, conflict) in schedules {
        changes.push(Change::Schedule {
            airing,
            user_id,
            rule_id: rule.id,
            padding_before: rule.padding_before,
            padding_after: rule.padding_after,
            conflict,
        });
    }
    changes
}

/// A recording placed on a source: its channel, and when it records.
type Placed = (i64, (i64, i64));

/// How many of `windows` overlap `window` at its busiest moment.
fn overlapping(windows: &[(i64, i64)], window: (i64, i64)) -> usize {
    let mut busiest = 0;
    for at in std::iter::once(window.0).chain(windows.iter().map(|w| w.0)).filter(|t| *t >= window.0 && *t < window.1) {
        busiest = busiest.max(windows.iter().filter(|w| w.0 <= at && at < w.1).count());
    }
    busiest
}

/// How many channels a source would pull at once, at the busiest moment of
/// `window`, with `channel` recorded then: recordings of one channel share
/// its tuner.
fn channels_at_once(placed: Option<&Vec<Placed>>, channel: i64, window: (i64, i64)) -> usize {
    let placed = placed.map(Vec::as_slice).unwrap_or_default();
    let starts = std::iter::once(window.0).chain(placed.iter().map(|(_, w)| w.0));
    let mut busiest = 0;
    for at in starts.filter(|t| *t >= window.0 && *t < window.1) {
        let mut on: HashSet<i64> = placed.iter().filter(|(_, w)| w.0 <= at && at < w.1).map(|(c, _)| *c).collect();
        on.insert(channel);
        busiest = busiest.max(on.len());
    }
    busiest
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_000_000;

    fn airing(channel_id: i64, start: i64, title: &str) -> Airing {
        Airing {
            channel_id,
            start: NOW + start,
            stop: NOW + start + 1800,
            title: title.to_owned(),
            title_key: fold(title),
            is_new: true,
            ..Default::default()
        }
    }

    fn rule(id: i64, user_id: i64, title: &str) -> Rule {
        Rule {
            id,
            user_id,
            title_key: fold(title),
            channel_id: None,
            new_only: true,
            padding_before: 60,
            padding_after: 180,
            created_at: id,
        }
    }

    fn recording(id: i64, a: &Airing, state: State, owners: &[(i64, Option<i64>)]) -> Recording {
        Recording {
            id,
            channel_id: Some(a.channel_id),
            start: a.start,
            stop: a.stop,
            padding_before: 60,
            padding_after: 180,
            state,
            conflict: false,
            title_key: a.title_key.clone(),
            subtitle: a.subtitle.clone(),
            season: a.season,
            episode: a.episode,
            program_key: a.program_key.clone(),
            owners: owners
                .iter()
                .map(|(user_id, rule_id)| Owner { user_id: *user_id, rule_id: *rule_id, canceled: false, since: id })
                .collect(),
        }
    }

    /// Channels 1 to 10 on source 1, 11 to 20 on source 2.
    fn channels() -> HashMap<i64, Placement> {
        (1..=10)
            .map(|c| (c, Placement { on: vec![(c, 1)] }))
            .chain((11..=20).map(|c| (c, Placement { on: vec![(c, 2)] })))
            .collect()
    }

    fn sources(one: i64, two: i64) -> HashMap<i64, i64> {
        HashMap::from([(1, one), (2, two)])
    }

    fn run(rules: &[Rule], airings: &[Airing], recordings: &[Recording], sources: &HashMap<i64, i64>) -> Vec<Change> {
        let channels = channels();
        plan(&World { now: NOW, rules, airings, recordings, channels: &channels, sources })
    }

    /// `(channel_id, start - NOW, user_id, conflict)` of each schedule.
    fn scheduled(changes: &[Change]) -> Vec<(i64, i64, i64, bool)> {
        changes
            .iter()
            .filter_map(|c| match c {
                Change::Schedule { airing, user_id, conflict, .. } => {
                    Some((airing.channel_id, airing.start - NOW, *user_id, *conflict))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn titles_are_folded_to_letters_and_digits() {
        assert_eq!(fold("The Great British Bake Off!"), "thegreatbritishbakeoff");
        assert_eq!(fold("Señor  Ávila: 24/7"), "señorávila247");
        assert_eq!(fold("  "), "");
    }

    #[test]
    fn a_series_records_its_new_airings_on_its_channel_or_any() {
        let mut old = airing(2, 7200, "News at Ten");
        old.is_new = false;
        let airings = [
            airing(1, 600, "News at Ten"),
            old,
            airing(3, 3600, "news AT ten"),
            airing(1, 1200, "Weather"),
            // Over within the minute: too late.
            Airing { stop: NOW + 30, ..airing(4, -1770, "News at Ten") },
        ];
        let changes = run(&[rule(1, 7, "News at Ten")], &airings, &[], &sources(4, 4));
        assert_eq!(scheduled(&changes), [(1, 600, 7, false), (3, 3600, 7, false)]);
        // Repeats too, on its channel only.
        let r = Rule { new_only: false, channel_id: Some(2), ..rule(1, 7, "News at Ten") };
        assert_eq!(scheduled(&run(&[r], &airings, &[], &sources(4, 4))), [(2, 7200, 7, false)]);
    }

    #[test]
    fn an_episode_is_recorded_once_by_its_id_numbers_or_subtitle() {
        let ep = |channel, start, key: Option<&str>, se: Option<(i64, i64)>, sub: Option<&str>| Airing {
            program_key: key.map(str::to_owned),
            season: se.map(|(s, _)| s),
            episode: se.map(|(_, e)| e),
            subtitle: sub.map(str::to_owned),
            ..airing(channel, start, "Show")
        };
        let airings = [
            // The guide's id tells first: these two are one episode, whatever their numbers.
            ep(1, 0, Some("EP1.0001"), Some((1, 1)), None),
            ep(2, 3600, Some("EP1.0001"), Some((9, 9)), None),
            // Then season and episode.
            ep(1, 7200, None, Some((1, 2)), Some("A")),
            ep(2, 10800, None, Some((1, 2)), Some("B")),
            // Then the subtitle, folded.
            ep(1, 14400, None, None, Some("The Pilot")),
            ep(2, 18000, None, None, Some("the pilot!")),
            // Nothing tells: each recorded.
            ep(1, 21600, None, None, None),
            ep(2, 25200, None, None, None),
        ];
        let changes = run(&[rule(1, 7, "Show")], &airings, &[], &sources(4, 4));
        let starts: Vec<i64> = scheduled(&changes).iter().map(|s| s.1).collect();
        assert_eq!(starts, [0, 7200, 14400, 21600, 25200]);
        // One recorded already, by its owner: not again; another's doesn't count.
        let done = recording(9, &airings[0], State::Done, &[(7, None)]);
        let changes = run(&[rule(1, 7, "Show"), rule(2, 8, "Show")], &airings[..2], &[done], &sources(4, 4));
        assert_eq!(scheduled(&changes), [(2, 3600, 8, false)]);
        // A failed one is recorded again.
        let failed = recording(9, &airings[0], State::Failed, &[(7, None)]);
        let changes = run(&[rule(1, 7, "Show")], &airings[1..2], &[failed], &sources(4, 4));
        assert_eq!(scheduled(&changes), [(2, 3600, 7, false)]);
    }

    #[test]
    fn an_airing_on_a_copy_of_the_channel_at_the_same_time_is_one() {
        let channels: HashMap<i64, Placement> = HashMap::from([
            (1, Placement { on: vec![(1, 1), (11, 2)] }),
            (11, Placement { on: vec![(11, 2), (1, 1)] }),
        ]);
        let airings = [airing(1, 600, "Show"), airing(11, 600, "Show")];
        let rules = [rule(1, 7, "Show")];
        let srcs = sources(1, 1);
        let world =
            World { now: NOW, rules: &rules, airings: &airings, recordings: &[], channels: &channels, sources: &srcs };
        assert_eq!(scheduled(&plan(&world)), [(1, 600, 7, false)]);
    }

    #[test]
    fn a_canceled_airing_isnt_scheduled_again_and_another_person_joins_one() {
        let a = Airing { program_key: Some("EP0001".into()), ..airing(1, 600, "Show") };
        let mut canceled = recording(5, &a, State::Canceled, &[(7, Some(1))]);
        canceled.owners[0].canceled = true;
        assert!(
            scheduled(&run(&[rule(1, 7, "Show")], std::slice::from_ref(&a), &[canceled.clone()], &sources(1, 1)))
                .is_empty()
        );
        // Nor the same episode at another time.
        let rerun = Airing { channel_id: 2, start: NOW + 7200, stop: NOW + 9000, ..a.clone() };
        let again = run(&[rule(1, 7, "Show")], &[a.clone(), rerun], std::slice::from_ref(&canceled), &sources(1, 2));
        assert!(scheduled(&again).is_empty(), "{again:?}");
        // Someone else's series takes it up again.
        assert_eq!(
            scheduled(&run(&[rule(2, 8, "Show")], std::slice::from_ref(&a), &[canceled], &sources(1, 1))),
            [(1, 600, 8, false)]
        );
        // Scheduled for one, it gains the other as an owner.
        let theirs = recording(5, &a, State::Scheduled, &[(7, Some(1))]);
        let changes = run(&[rule(1, 7, "Show"), rule(2, 8, "Show")], &[a], &[theirs], &sources(1, 1));
        assert_eq!(scheduled(&changes), [(1, 600, 8, false)]);
    }

    #[test]
    fn recordings_beyond_a_sources_connections_are_conflicts() {
        // One connection: two channels at once don't fit; the same channel twice does.
        let airings = [airing(1, 600, "A"), airing(2, 900, "B"), airing(1, 2400, "C")];
        let rules = [rule(1, 7, "A"), rule(2, 7, "B"), rule(3, 7, "C")];
        assert_eq!(
            scheduled(&run(&rules, &airings, &[], &sources(1, 1))),
            [(1, 600, 7, false), (2, 900, 7, true), (1, 2400, 7, false)]
        );
        // Under way comes first, then the oldest asked for, one alone before a series'.
        let under_way = recording(9, &airings[1], State::Recording, &[(8, Some(5))]);
        let changes = run(&rules[..1], &airings[..1], std::slice::from_ref(&under_way), &sources(1, 1));
        assert_eq!(scheduled(&changes), [(1, 600, 7, true)]);
        let mut alone = recording(10, &airings[1], State::Scheduled, &[(8, None)]);
        alone.owners[0].since = 1;
        let mut series = recording(11, &airings[0], State::Scheduled, &[(7, Some(3))]);
        series.owners[0].since = 1;
        let changes = run(&[], &[], &[series, alone], &sources(1, 1));
        assert_eq!(changes, [Change::Conflict { id: 11, conflict: true }]);
        // No limit: everything fits; a conflict that fits again says so.
        let mut was = recording(12, &airings[0], State::Scheduled, &[(7, None)]);
        was.conflict = true;
        assert_eq!(run(&[], &[], &[was], &sources(0, 0)), [Change::Conflict { id: 12, conflict: false }]);
    }

    #[test]
    fn a_copy_on_another_source_takes_what_the_first_cant() {
        let channels: HashMap<i64, Placement> =
            HashMap::from([(1, Placement { on: vec![(1, 1)] }), (2, Placement { on: vec![(2, 1), (12, 2)] })]);
        let airings = [airing(1, 600, "A"), airing(2, 600, "B")];
        let rules = [rule(1, 7, "A"), rule(2, 7, "B")];
        let srcs = sources(1, 1);
        let world =
            World { now: NOW, rules: &rules, airings: &airings, recordings: &[], channels: &channels, sources: &srcs };
        assert_eq!(scheduled(&plan(&world)), [(1, 600, 7, false), (2, 600, 7, false)]);
    }

    #[test]
    fn no_more_than_eight_record_at_once() {
        let airings: Vec<Airing> = (0..10).map(|n| airing(n + 1, 600, &format!("S{n}"))).collect();
        let rules: Vec<Rule> = (0..10).map(|n| rule(n + 1, 7, &format!("S{n}"))).collect();
        let conflicts = scheduled(&run(&rules, &airings, &[], &sources(0, 0))).iter().filter(|s| s.3).count();
        assert_eq!(conflicts, 2);
    }

    #[test]
    fn a_moved_airing_is_followed_only_while_the_guide_has_programs_there() {
        let a = airing(1, 3600, "Show");
        let r = recording(5, &a, State::Scheduled, &[(7, Some(1))]);
        let later = airing(1, 5400, "Show");
        let changes = run(&[], &[airing(1, 3600, "Other"), later.clone()], std::slice::from_ref(&r), &sources(1, 1));
        assert_eq!(changes, [Change::Move { id: 5, to: later.clone() }]);
        // Nothing there (a guide failed or stale): kept as it is.
        assert!(run(&[], &[], std::slice::from_ref(&r), &sources(1, 1)).is_empty());
        // Too far: kept.
        let far = airing(1, 3600 + MOVED_WITHIN + 60, "Show");
        assert!(run(&[], &[airing(1, 3600, "Other"), far], std::slice::from_ref(&r), &sources(1, 1)).is_empty());
        // One asked for alone keeps its times.
        let alone = recording(5, &a, State::Scheduled, &[(7, None)]);
        assert!(run(&[], &[airing(1, 3600, "Other"), later], &[alone], &sources(1, 1)).is_empty());
    }

    #[test]
    fn a_person_has_no_more_than_their_share_scheduled() {
        let airings: Vec<Airing> = (0..PER_USER as i64 + 5).map(|n| airing(1, 600 + n * 1800, "Daily")).collect();
        let changes = run(&[rule(1, 7, "Daily")], &airings, &[], &sources(0, 0));
        assert_eq!(scheduled(&changes).len(), PER_USER);
    }
}
