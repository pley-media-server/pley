//! Watch Together (docs/API.md, "Watch Together"): rooms whose members play
//! one title at the same moment, each on a player of their own.
//!
//! A room is where playback is meant to be: a place in the title and whether
//! it moves on, by this server's clock. Its host's play, pause and seek
//! change it. Every member's player reports how it does and is told the
//! room's place in the answer, which it follows by itself, playing a little
//! faster or slower, or seeking when it is far off. While a player that was
//! in step waits for media, the room waits with it, for [`HOLD_MS`] at most.
//!
//! Rooms live in memory alone: one is gone with its last member, or when
//! the server restarts.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::events::{EventBus, ServerEvent};
use crate::playback::CommandWindow;

/// How long the room waits for a player that waits for media. A transcode
/// that starts at a new place takes several seconds; past this, the others
/// play on and it catches up.
const HOLD_MS: i64 = 20_000;
/// How close to the room's place a player that joined, or fell behind, is
/// to be before the room waits for it as for the others.
const IN_STEP_MS: i64 = 1_500;
/// How far the room goes back to where a player ran out of media, or to
/// where the host paused: what everyone still has at hand, so nobody waits.
const REWIND_MS: i64 = 5_000;
/// A member whose player hasn't reported for this long is gone. A browser
/// runs a hidden page's timers once a minute.
const GONE_MS: i64 = 90_000;
/// The same for one whose page said it is closing: a reload is back sooner.
const LEAVING_MS: i64 = 10_000;
/// How often rooms are looked at for members who are gone or keep the
/// others waiting.
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// The most members a room has.
pub const MAX_MEMBERS: usize = 32;
/// The most rooms one user's players are in at once.
pub const MAX_ROOMS_EACH: usize = 16;

/// A code's characters: none that look alike (I and 1, O and 0).
const CODE_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
/// 40 random bits, for rooms that only signed-in users can try to join and
/// that last an evening.
const CODE_LENGTH: usize = 8;

/// What a member's player does, as the others see it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MemberState {
    /// It joined, and isn't where the room is yet.
    Joining,
    /// It plays along.
    Ready,
    /// It waits for media, and the room waits for it.
    Buffering,
    /// It waits for media, or is far off, and the room plays on.
    Behind,
    /// Paused by its member alone.
    Away,
}

/// What a player says of itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportedState {
    /// It has media to play from where it is, playing or paused as the room is.
    Ready,
    /// It waits for media.
    Buffering,
    /// Its member paused it alone.
    Away,
    /// Its page is closing, or loads again.
    Leaving,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Report {
    pub state: ReportedState,
    pub position_ms: i64,
    /// The last [`RoomState::revision`] it went to: until it has gone where
    /// the host sought, it isn't ready to play from there.
    pub revision: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoomCommand {
    Play,
    Pause,
    Seek,
}

/// Where a room is as an answer or an event is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct RoomState {
    /// Whether the host has it playing…
    pub playing: bool,
    /// …and whether it stands still meanwhile, for a member who waits for
    /// media.
    pub waiting: bool,
    pub position_ms: i64,
    /// Goes up with each seek of the host's: players go to `position_ms` at
    /// once, however near it is.
    pub revision: u64,
    /// When that was so, by the rooms' clock ([`Rooms::now`]): as the answer
    /// or the event is made, never earlier. Players learn from it how that
    /// clock compares with their own, and which of two states is the newer.
    pub at_ms: i64,
}

/// A member as the others see them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RoomMember {
    pub id: String,
    pub name: String,
    pub state: MemberState,
}

/// A room as one of its members sees it.
#[derive(Debug, Clone, Serialize)]
pub struct RoomView {
    pub code: String,
    pub item_id: i64,
    /// Which of `members` the caller's player is.
    pub member_id: String,
    /// Which of them is in charge.
    pub host_id: String,
    /// In the order they joined.
    pub members: Vec<RoomMember>,
    #[serde(flatten)]
    pub state: RoomState,
}

/// Why a room can't be made or joined.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// No such room, or its member isn't the caller's.
    Unknown,
    /// It has [`MAX_MEMBERS`].
    Full,
    /// The user is in [`MAX_ROOMS_EACH`] already.
    TooMany,
    /// Only the host does that.
    NotHost,
    /// Too many commands at once ([`CommandWindow`]).
    TooFast,
}

/// Who joins, and from which player.
#[derive(Debug, Clone)]
pub struct Joiner {
    pub user_id: i64,
    pub name: String,
    /// The player's own id for itself, as in its play requests
    /// ([`crate::playback::PlaybackRequest::client_id`]).
    pub client_id: String,
}

struct Member {
    id: String,
    who: Joiner,
    state: MemberState,
    /// When it began to wait for media, while [`MemberState::Buffering`].
    since: i64,
    seen: i64,
    leaving: bool,
}

struct Room {
    code: String,
    item_id: i64,
    /// 0 when not known.
    duration_ms: i64,
    host_id: String,
    members: Vec<Member>,
    playing: bool,
    /// Its place as of `at`, which it moves on from while it runs.
    position_ms: i64,
    at: i64,
    revision: u64,
    commands: CommandWindow,
}

impl Room {
    fn waiting(&self) -> bool {
        self.members.iter().any(|m| m.state == MemberState::Buffering)
    }

    fn position(&self, now: i64) -> i64 {
        let running = self.playing && !self.waiting();
        let moved = if running { self.position_ms.saturating_add((now - self.at).max(0)) } else { self.position_ms };
        if self.duration_ms > 0 { moved.min(self.duration_ms) } else { moved }
    }

    fn state(&self, now: i64) -> RoomState {
        RoomState {
            playing: self.playing,
            waiting: self.waiting(),
            position_ms: self.position(now),
            revision: self.revision,
            at_ms: now,
        }
    }

    /// Before anything that may start or stop it: its place counts from now.
    fn anchor(&mut self, now: i64) {
        self.position_ms = self.position(now);
        self.at = now;
    }

    fn listed(&self) -> Vec<RoomMember> {
        let shown = |m: &Member| RoomMember { id: m.id.clone(), name: m.who.name.clone(), state: m.state };
        self.members.iter().map(shown).collect()
    }

    fn view(&self, member_id: &str, now: i64) -> RoomView {
        RoomView {
            code: self.code.clone(),
            item_id: self.item_id,
            member_id: member_id.to_owned(),
            host_id: self.host_id.clone(),
            members: self.listed(),
            state: self.state(now),
        }
    }

    /// The member `id`, when it is `user_id`'s.
    fn member(&mut self, id: &str, user_id: i64) -> Option<&mut Member> {
        self.members.iter_mut().find(|m| m.id == id && m.who.user_id == user_id)
    }

    fn report(&mut self, id: &str, report: Report, now: i64) {
        self.anchor(now);
        let (here, revision) = (self.position_ms, self.revision);
        let Some(member) = self.members.iter_mut().find(|m| m.id == id) else { return };
        member.seen = now;
        member.leaving = report.state == ReportedState::Leaving;
        let was = member.state;
        let followed = matches!(was, MemberState::Ready | MemberState::Buffering);
        member.state = match report.state {
            ReportedState::Away => MemberState::Away,
            // The others don't wait for a page that is closing.
            ReportedState::Leaving => MemberState::Behind,
            ReportedState::Buffering if followed => MemberState::Buffering,
            ReportedState::Ready
                if report.revision == revision && (followed || (report.position_ms - here).abs() <= IN_STEP_MS) =>
            {
                MemberState::Ready
            }
            _ if was == MemberState::Away => MemberState::Behind,
            _ => was,
        };
        if member.state == MemberState::Buffering && was != MemberState::Buffering {
            member.since = now;
            // Back to where it ran out: the others have that at hand still,
            // while it would have to fetch what it missed.
            if report.revision == revision && (0..=REWIND_MS).contains(&(here - report.position_ms)) {
                self.position_ms = report.position_ms.max(0);
            }
        }
    }

    fn command(&mut self, command: RoomCommand, position_ms: Option<i64>, now: i64) {
        self.anchor(now);
        match command {
            RoomCommand::Play => self.playing = true,
            RoomCommand::Pause => {
                self.playing = false;
                // The picture the host paused on, rather than where the room
                // got to while the command was on its way.
                if let Some(at) = position_ms.filter(|at| (at - self.position_ms).abs() <= REWIND_MS) {
                    self.position_ms = at.max(0);
                }
            }
            RoomCommand::Seek => {
                let Some(at) = position_ms else { return };
                self.position_ms = at.max(0);
                self.revision += 1;
                // Everyone starts together from there: the room waits until
                // each has said it is there with media to play.
                for member in self.members.iter_mut() {
                    if matches!(member.state, MemberState::Ready | MemberState::Buffering) {
                        member.state = MemberState::Buffering;
                        member.since = now;
                    }
                }
            }
        }
    }

    /// Takes out the members `gone` picks. The room's place stays right, and
    /// when the host is one of them, the member there longest takes over.
    fn remove(&mut self, now: i64, gone: impl Fn(&Member) -> bool) {
        self.anchor(now);
        self.members.retain(|m| !gone(m));
        if !self.members.iter().any(|m| m.id == self.host_id)
            && let Some(next) = self.members.iter().find(|m| !m.leaving).or(self.members.first())
        {
            self.host_id = next.id.clone();
        }
    }

    /// Lets go of members not heard from, and of waits that took too long.
    fn look(&mut self, now: i64) {
        self.remove(now, |m| now - m.seen > if m.leaving { LEAVING_MS } else { GONE_MS });
        for member in self.members.iter_mut() {
            if member.state == MemberState::Buffering && now - member.since > HOLD_MS {
                member.state = MemberState::Behind;
            }
        }
    }
}

/// Every room, by its code.
pub struct Rooms {
    rooms: Mutex<HashMap<String, Room>>,
    /// What the rooms' times count from: a clock that is never set.
    started: Instant,
    /// What that clock shows then (ms): any number, so that `at_ms` tells
    /// nobody how long the server has been running.
    start_ms: i64,
    events: EventBus,
}

impl Rooms {
    pub fn new(events: EventBus) -> Arc<Self> {
        let mut start = [0u8; 8];
        getrandom::fill(&mut start[..5]).expect("the system's random numbers");
        let start_ms = i64::from_le_bytes(start);
        Arc::new(Self { rooms: Mutex::default(), started: Instant::now(), start_ms, events })
    }

    /// The rooms' clock. Read it with the rooms locked, so that of two states
    /// the newer never has the earlier time.
    fn now(&self) -> i64 {
        self.start_ms.saturating_add(i64::try_from(self.started.elapsed().as_millis()).unwrap_or(i64::MAX))
    }

    /// Runs `act` on `room`, and tells its members what it changed.
    fn changing<T>(&self, room: &mut Room, now: i64, act: impl FnOnce(&mut Room) -> T) -> T {
        let shown = |room: &Room| (room.host_id.clone(), room.listed());
        let moves = |room: &Room| (room.playing, room.waiting(), room.revision);
        let (shown_before, moves_before) = (shown(room), moves(room));
        let answer = act(room);
        let users: BTreeSet<i64> = room.members.iter().map(|m| m.who.user_id).collect();
        if shown(room) != shown_before {
            for user_id in &users {
                self.events.send(ServerEvent::RoomChanged {
                    user_id: *user_id,
                    code: room.code.clone(),
                    host_id: room.host_id.clone(),
                    members: room.listed(),
                });
            }
        }
        if moves(room) != moves_before {
            for user_id in &users {
                self.events.send(ServerEvent::RoomState {
                    user_id: *user_id,
                    code: room.code.clone(),
                    state: room.state(now),
                });
            }
        }
        answer
    }

    /// Takes the player `who` out of every room but `keep`: it plays one
    /// thing at a time.
    fn leave_others(&self, rooms: &mut HashMap<String, Room>, who: &Joiner, keep: Option<&str>, now: i64) {
        let is = |m: &Member| m.who.user_id == who.user_id && m.who.client_id == who.client_id;
        for room in rooms.values_mut().filter(|r| Some(r.code.as_str()) != keep && r.members.iter().any(is)) {
            self.changing(room, now, |room| room.remove(now, is));
        }
        rooms.retain(|_, room| !room.members.is_empty());
    }

    fn full_for(rooms: &HashMap<String, Room>, user_id: i64) -> bool {
        rooms.values().flat_map(|r| &r.members).filter(|m| m.who.user_id == user_id).count() >= MAX_ROOMS_EACH
    }

    /// A room for `item_id` with `who` as its host, where their player is.
    pub fn create(
        &self,
        who: Joiner,
        item_id: i64,
        duration_ms: i64,
        position_ms: i64,
        playing: bool,
    ) -> Result<RoomView, Refused> {
        let mut rooms = self.rooms.lock();
        let now = self.now();
        self.leave_others(&mut rooms, &who, None, now);
        if Self::full_for(&rooms, who.user_id) {
            return Err(Refused::TooMany);
        }
        let code = loop {
            let code = new_code();
            if !rooms.contains_key(&code) {
                break code;
            }
        };
        let host = Member { id: new_id(), who, state: MemberState::Ready, since: now, seen: now, leaving: false };
        let room = Room {
            code: code.clone(),
            item_id,
            duration_ms,
            host_id: host.id.clone(),
            members: vec![host],
            playing,
            position_ms: position_ms.max(0),
            at: now,
            revision: 0,
            commands: CommandWindow::default(),
        };
        let view = room.view(&room.host_id, now);
        rooms.insert(code, room);
        Ok(view)
    }

    /// What the room `code` plays, for the check that whoever joins may see it.
    pub fn item_of(&self, code: &str) -> Option<i64> {
        self.rooms.lock().get(&tidy(code)).map(|r| r.item_id)
    }

    /// Adds `who` to the room `code`. A player that is in it already (its
    /// page loaded again) stays the member it was.
    pub fn join(&self, code: &str, who: Joiner) -> Result<RoomView, Refused> {
        let code = tidy(code);
        let mut rooms = self.rooms.lock();
        let now = self.now();
        if !rooms.contains_key(&code) {
            return Err(Refused::Unknown);
        }
        self.leave_others(&mut rooms, &who, Some(&code), now);
        let full = Self::full_for(&rooms, who.user_id);
        let room = rooms.get_mut(&code).ok_or(Refused::Unknown)?;
        let known = room.members.iter().position(|m| m.who.user_id == who.user_id && m.who.client_id == who.client_id);
        if known.is_none() && full {
            return Err(Refused::TooMany);
        }
        if known.is_none() && room.members.len() >= MAX_MEMBERS {
            return Err(Refused::Full);
        }
        let id = self.changing(room, now, |room| {
            room.anchor(now);
            if let Some(member) = known.and_then(|at| room.members.get_mut(at)) {
                (member.who, member.state) = (who, MemberState::Joining);
                (member.seen, member.leaving) = (now, false);
                return member.id.clone();
            }
            let member =
                Member { id: new_id(), who, state: MemberState::Joining, since: now, seen: now, leaving: false };
            let id = member.id.clone();
            room.members.push(member);
            id
        });
        Ok(room.view(&id, now))
    }

    /// A player's report: the room as it is now, for the player to follow.
    pub fn report(&self, code: &str, member: &str, user_id: i64, report: Report) -> Result<RoomView, Refused> {
        let mut rooms = self.rooms.lock();
        let now = self.now();
        let room = rooms.get_mut(&tidy(code)).ok_or(Refused::Unknown)?;
        room.member(member, user_id).ok_or(Refused::Unknown)?;
        self.changing(room, now, |room| room.report(member, report, now));
        Ok(room.view(member, now))
    }

    /// The host's play, pause or seek.
    pub fn command(
        &self,
        code: &str,
        member: &str,
        user_id: i64,
        command: RoomCommand,
        position_ms: Option<i64>,
    ) -> Result<RoomView, Refused> {
        let mut rooms = self.rooms.lock();
        let now = self.now();
        let room = rooms.get_mut(&tidy(code)).ok_or(Refused::Unknown)?;
        room.member(member, user_id).ok_or(Refused::Unknown)?;
        if room.host_id != member {
            return Err(Refused::NotHost);
        }
        if !room.commands.take() {
            return Err(Refused::TooFast);
        }
        self.changing(room, now, |room| room.command(command, position_ms, now));
        Ok(room.view(member, now))
    }

    /// Takes a member out, when it is `user_id`'s. One already gone is no error.
    pub fn leave(&self, code: &str, member: &str, user_id: i64) {
        let mut rooms = self.rooms.lock();
        let now = self.now();
        if let Some(room) = rooms.get_mut(&tidy(code)) {
            self.changing(room, now, |room| room.remove(now, |m| m.id == member && m.who.user_id == user_id));
        }
        rooms.retain(|_, room| !room.members.is_empty());
    }

    fn look(&self) {
        let mut rooms = self.rooms.lock();
        let now = self.now();
        for room in rooms.values_mut() {
            self.changing(room, now, |room| room.look(now));
        }
        rooms.retain(|_, room| !room.members.is_empty());
    }

    /// Looks at the rooms every [`LOOK_EVERY`] for as long as the server runs.
    pub fn start(self: &Arc<Self>) {
        let rooms = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(LOOK_EVERY);
            loop {
                tick.tick().await;
                let Some(rooms) = rooms.upgrade() else { break };
                rooms.look();
            }
        });
    }
}

fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn new_code() -> String {
    let mut bytes = [0u8; CODE_LENGTH];
    getrandom::fill(&mut bytes).expect("the system's random numbers");
    bytes.iter().map(|b| char::from(CODE_ALPHABET[usize::from(b % 32)])).collect()
}

/// A code as someone typed it: in either case, with spaces or dashes.
fn tidy(code: &str) -> String {
    code.chars().filter(char::is_ascii_alphanumeric).take(CODE_LENGTH + 1).map(|c| c.to_ascii_uppercase()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3_600_000;

    fn who(user_id: i64, name: &str) -> Joiner {
        Joiner { user_id, name: name.into(), client_id: format!("tab-{name}") }
    }

    /// A room at 10:00 (600 s), playing at time 0, with `names` in step, the first its host.
    fn room(names: &[&str]) -> Room {
        let members = names.iter().zip(1..).map(|(name, user_id)| Member {
            id: (*name).to_owned(),
            who: who(user_id, name),
            state: MemberState::Ready,
            since: 0,
            seen: 0,
            leaving: false,
        });
        Room {
            code: "ABCDEFGH".into(),
            item_id: 1,
            duration_ms: HOUR,
            host_id: names[0].into(),
            members: members.collect(),
            playing: true,
            position_ms: 600_000,
            at: 0,
            revision: 0,
            commands: CommandWindow::default(),
        }
    }

    fn says(state: ReportedState, position_ms: i64, revision: u64) -> Report {
        Report { state, position_ms, revision }
    }

    fn state_of(room: &Room, id: &str) -> MemberState {
        room.members.iter().find(|m| m.id == id).unwrap().state
    }

    #[test]
    fn a_room_moves_on_while_it_plays_and_stops_at_the_end() {
        let mut room = room(&["ann"]);
        assert_eq!(room.position(2_500), 602_500);
        room.command(RoomCommand::Pause, None, 3_000);
        assert_eq!(room.position(9_000), 603_000);
        room.command(RoomCommand::Play, None, 10_000);
        assert_eq!(room.position(11_000), 604_000);
        assert_eq!(room.position(2 * HOUR), HOUR);
    }

    #[test]
    fn a_pause_is_where_the_host_saw_it() {
        let mut room = room(&["ann"]);
        room.command(RoomCommand::Pause, Some(599_800), 100);
        assert_eq!(room.position(5_000), 599_800);
        // Far from the room: a player that isn't in step says nothing of its place.
        room.command(RoomCommand::Play, None, 5_000);
        room.command(RoomCommand::Pause, Some(1_000), 5_000);
        assert_eq!(room.position(5_000), 599_800);
    }

    #[test]
    fn the_room_waits_for_a_player_that_runs_out_of_media() {
        let mut room = room(&["ann", "ben"]);
        room.report("ben", says(ReportedState::Buffering, 601_000, 0), 1_600);
        assert!(room.waiting());
        assert_eq!(room.position(1_600), 601_000, "back to where it ran out");
        assert_eq!(room.position(8_000), 601_000, "and still until it is back");
        room.report("ben", says(ReportedState::Ready, 601_000, 0), 8_000);
        assert!(!room.waiting());
        assert_eq!(room.position(9_000), 602_000);
    }

    #[test]
    fn the_room_goes_on_without_one_that_takes_too_long() {
        let mut room = room(&["ann", "ben"]);
        room.members[0].seen = 20_000;
        room.report("ben", says(ReportedState::Buffering, 600_000, 0), 0);
        room.look(HOLD_MS);
        assert!(room.waiting());
        room.look(HOLD_MS + 1);
        assert!(!room.waiting());
        assert_eq!(state_of(&room, "ben"), MemberState::Behind);
        assert_eq!(room.position(HOLD_MS + 1_001), 601_000);
        // Still waiting, or back but far off: nobody waits for it again.
        room.report("ben", says(ReportedState::Buffering, 600_000, 0), HOLD_MS + 5_001);
        room.report("ben", says(ReportedState::Ready, 600_000, 0), HOLD_MS + 5_001);
        assert_eq!(state_of(&room, "ben"), MemberState::Behind);
        room.report("ben", says(ReportedState::Ready, 604_500, 0), HOLD_MS + 5_001);
        assert_eq!(state_of(&room, "ben"), MemberState::Ready);
    }

    #[test]
    fn after_a_seek_everyone_starts_together() {
        let mut room = room(&["ann", "ben", "cat"]);
        room.report("cat", says(ReportedState::Away, 600_000, 0), 0);
        room.command(RoomCommand::Seek, Some(1_200_000), 1_000);
        assert_eq!(room.revision, 1);
        assert!(room.waiting());
        room.report("ann", says(ReportedState::Ready, 1_200_000, 1), 1_200);
        // Sent before Ben's player heard of the seek.
        room.report("ben", says(ReportedState::Ready, 601_200, 0), 1_250);
        assert!(room.waiting());
        room.report("ben", says(ReportedState::Buffering, 1_200_000, 1), 1_300);
        room.report("ben", says(ReportedState::Ready, 1_200_000, 1), 4_000);
        assert!(!room.waiting(), "nor for Cat, who paused alone");
        assert_eq!(room.position(5_000), 1_201_000);
    }

    #[test]
    fn a_seek_while_paused_stays_paused() {
        let mut room = room(&["ann"]);
        room.command(RoomCommand::Pause, None, 0);
        room.command(RoomCommand::Seek, Some(5_000), 0);
        room.report("ann", says(ReportedState::Ready, 5_000, 1), 100);
        assert!(!room.playing && !room.waiting());
        assert_eq!(room.position(9_000), 5_000);
    }

    #[test]
    fn nobody_waits_for_a_newcomer_until_it_is_in_step() {
        let mut room = room(&["ann", "ben"]);
        room.members[1].state = MemberState::Joining;
        room.report("ben", says(ReportedState::Buffering, 0, 0), 1_000);
        assert!(!room.waiting());
        room.report("ben", says(ReportedState::Ready, 0, 0), 2_000);
        assert_eq!(state_of(&room, "ben"), MemberState::Joining);
        room.report("ben", says(ReportedState::Ready, 603_000, 0), 3_100);
        assert_eq!(state_of(&room, "ben"), MemberState::Ready);
    }

    #[test]
    fn the_longest_there_takes_over_from_a_host_who_goes() {
        let mut room = room(&["ann", "ben", "cat"]);
        room.remove(1_000, |m| m.id == "ann");
        assert_eq!(room.host_id, "ben");
        assert_eq!(room.position(2_000), 602_000);
        // Ben's page closes; Cat is heard from all along.
        room.report("ben", says(ReportedState::Leaving, 601_000, 0), 2_000);
        room.members[1].seen = 12_000;
        room.look(2_000 + LEAVING_MS);
        assert_eq!(room.host_id, "ben", "a reload would be back by now");
        room.look(2_001 + LEAVING_MS);
        assert_eq!(room.host_id, "cat");
        room.look(12_001 + GONE_MS);
        assert!(room.members.is_empty());
    }

    #[test]
    fn a_wait_ends_with_the_member_it_was_for() {
        let mut room = room(&["ann", "ben"]);
        room.report("ben", says(ReportedState::Buffering, 600_000, 0), 0);
        room.remove(4_000, |m| m.id == "ben");
        assert_eq!(room.position(4_000), 600_000);
        assert_eq!(room.position(5_000), 601_000);
    }

    #[test]
    fn a_player_is_in_one_room_and_a_member_once() {
        let rooms = Rooms::new(EventBus::new());
        let first = rooms.create(who(1, "ann"), 7, HOUR, 0, true).unwrap();
        let joined = rooms.join(&first.code, who(2, "ben")).unwrap();
        let typed = format!("{}-{}", &first.code[..4], first.code[4..].to_lowercase());
        let again = rooms.join(&typed, who(2, "ben")).unwrap();
        assert_eq!((again.member_id, again.members.len()), (joined.member_id, 2));
        // Ann starts another: the first goes on with Ben in charge.
        let second = rooms.create(who(1, "ann"), 8, HOUR, 0, true).unwrap();
        assert_ne!(second.code, first.code);
        let left = rooms.join(&first.code, who(2, "ben")).unwrap();
        assert_eq!((left.members.len(), left.host_id), (1, left.member_id.clone()));
        rooms.leave(&first.code, &left.member_id, 1);
        assert!(rooms.item_of(&first.code).is_some(), "only Ben takes Ben out");
        rooms.leave(&first.code, &left.member_id, 2);
        assert_eq!(rooms.item_of(&first.code), None);
    }

    #[test]
    fn rooms_and_members_are_bounded() {
        let rooms = Rooms::new(EventBus::new());
        let tab = |user_id: i64, n: usize| Joiner { user_id, name: "x".into(), client_id: n.to_string() };
        let room = rooms.create(tab(1, 0), 7, HOUR, 0, true).unwrap();
        for n in 1..MAX_MEMBERS {
            rooms.join(&room.code, tab(1 + n as i64, 0)).unwrap();
        }
        assert_eq!(rooms.join(&room.code, tab(100, 0)).unwrap_err(), Refused::Full);
        for n in 1..MAX_ROOMS_EACH {
            rooms.create(tab(1, n), 7, HOUR, 0, true).unwrap();
        }
        assert_eq!(rooms.create(tab(1, MAX_ROOMS_EACH), 7, HOUR, 0, true).unwrap_err(), Refused::TooMany);
    }

    #[test]
    fn codes_have_only_characters_people_can_tell_apart() {
        for _ in 0..50 {
            let code = new_code();
            assert_eq!(code.len(), CODE_LENGTH);
            assert!(code.bytes().all(|b| CODE_ALPHABET.contains(&b)), "{code}");
            assert_eq!(tidy(&code), code);
        }
    }
}
