import { useEffect, useLayoutEffect, useState, type RefObject } from "react";
import { isApiError } from "@/api/client";
import { onServerEvent } from "@/api/events";
import { commandRoom, createRoom, joinRoom, leaveRoom, reportToRoom, type RoomReport } from "@/api/rooms";
import type { Id, Room, RoomPlace, ServerEvent } from "@/api/types";
import { catchUpRate, PAUSED_PAST_MS, RoomClock, roomPosition, SEEK_PAST_MS } from "./roomSync";

/** How often the player says where it is, and hears where the room is. */
const REPORT_MS = 2_000;
/** Until it knows the server's clock this well, it reports sooner, a few times at most, and keeps its speed. */
const SURE_MS = 60;
const SOON_MS = 250;
const SOON_TIMES = 6;
/** How often it compares the two. */
const FOLLOW_MS = 500;
/** A wait for media shorter than this holds nobody up. */
const HICCUP_MS = 500;
/** How long a seek gets to settle before another corrects it. */
const SETTLE_MS = 5_000;
const SETTLE_PAUSED_MS = 1_500;
/** The furthest ahead of the room a player that starts slowly aims. */
const MOST_LEAD_MS = 8_000;
/** The arrow keys held down seek once for everyone, where they end up. */
const SEEK_DELAY_MS = 250;

/** What happened in the room, for the player to say. */
export type RoomNews = { kind: "joined" | "left"; name: string } | { kind: "host" } | { kind: "over" };

/** The player a room moves, as it is now. */
export interface TogetherPlayer {
  videoRef: RefObject<HTMLVideoElement | null>;
  itemId: Id;
  /** Whether the element shows the title, rather than a session that starts. */
  shown: () => boolean;
  /** The playhead (s), kept while a session starts. */
  position: () => number;
  /** Moves this player alone (s). */
  goTo: (seconds: number) => void;
  /** The browser wants a click before it plays. */
  needsGesture: boolean;
  onNeedsGesture: () => void;
  /** Nothing plays any more: it failed, or was stopped. */
  halted: boolean;
  onNews: (news: RoomNews) => void;
  /** In another room, or none: the address follows. */
  onRoom: (code: string | null) => void;
}

interface Shown {
  room: Room | null;
  /** Paused by the one who watches here, and not with the room. */
  away: boolean;
}

const running = (room: Room) => room.playing && !room.waiting;
/** Two made in the same millisecond may still differ by a seek. */
const older = (place: RoomPlace, than: RoomPlace) => place.at_ms < than.at_ms || place.revision < than.revision;
const hosts = (room: Room | null) => !!room && room.host_id === room.member_id;

/**
 * Keeps a player to its Watch Together room (docs/API.md): it reports every
 * two seconds, and goes where the answer says the room is. When that was so
 * is by the server's clock, which it reads through {@link RoomClock}: an
 * answer that takes long moves nothing. The host's play, pause and seeks are
 * sent to the room; another member's pause is theirs alone, until they catch
 * up.
 */
class RoomFollower {
  shown: Shown;
  private onShown: (shown: Shown) => void = () => undefined;

  private player: TogetherPlayer | null = null;
  private readonly clock = new RoomClock();
  /** How many more times it reports sooner, for the clock's sake. */
  private soon = SOON_TIMES;
  private soonTimer: number | undefined;
  /** The last seek of the host's this player went to, and when. */
  private followed: number;
  private followedAt = -Infinity;
  /** When an event or a command last had newer to say than a report sent before it. */
  private lastWord = -Infinity;
  private lastSeek = -Infinity;
  /** The last seek hasn't played yet; how long the one before took. */
  private seekPending = false;
  private lead = 0;
  /** Plays and pauses made here to follow the room, whose events aren't anyone's wish. */
  private ours = { play: 0, pause: 0 };
  /** Commands on their way: what the room said before them is out of date. */
  private commands = 0;
  private queue: Promise<void> = Promise.resolve();
  private seekTimer: number | undefined;
  private reporting = false;
  private said: RoomReport["state"] = "buffering";
  private starvedSince: number | null = null;
  private leaving: number | undefined;

  constructor(room: Room | null) {
    this.shown = { room, away: false };
    this.followed = room?.revision ?? 0;
  }

  /** Tells `listener` what to show from now on. */
  tell(listener: (shown: Shown) => void) {
    this.onShown = listener;
  }

  use(player: TogetherPlayer) {
    this.player = player;
  }

  private get room() {
    return this.shown.room;
  }
  private get video() {
    return this.player?.videoRef.current ?? null;
  }

  private show(change: Partial<Shown>) {
    this.shown = { ...this.shown, ...change };
    this.onShown(this.shown);
  }

  /** Whether the server's clock isn't known well yet, and soon will be. */
  private get unsure() {
    return this.clock.spread > SURE_MS && this.soon > 0;
  }

  private setRate(rate: number) {
    const v = this.video;
    if (v && v.playbackRate !== rate) v.playbackRate = rate;
  }

  private positionMs() {
    return Math.max(0, Math.round((this.player?.position() ?? 0) * 1000));
  }

  private seek(ms: number, now: number) {
    this.lastSeek = now;
    this.seekPending = true;
    this.player?.goTo(ms / 1000);
  }

  /** Plays, pauses, seeks or changes speed for this player to be where the room is. */
  private follow() {
    const { video: v, player, room } = this;
    const now = performance.now();
    const at = this.clock.read(now);
    if (!v || !room || at === null || !player || player.halted || !player.shown()) return;
    if (this.shown.away || player.needsGesture) {
      this.setRate(1);
      return;
    }
    if (this.commands > 0 || this.seekTimer !== undefined) return;
    const moves = running(room);
    const target = roomPosition(room, at);
    const drift = target - v.currentTime * 1000;
    if (room.revision !== this.followed) {
      this.followed = room.revision;
      this.followedAt = now;
      if (Math.abs(drift) > PAUSED_PAST_MS) this.seek(target, now);
    } else if (v.ended) {
      return;
    } else if (!v.seeking) {
      const since = now - this.lastSeek;
      if (moves && Math.abs(drift) > SEEK_PAST_MS && since > SETTLE_MS) {
        // The room doesn't wait for one that isn't in step: it aims for
        // where the room will be by the time it plays.
        const alone = room.members.find((m) => m.id === room.member_id)?.state !== "ready";
        this.seek(target + (alone ? this.lead : 0), now);
      } else if (!moves && Math.abs(drift) > PAUSED_PAST_MS && since > SETTLE_PAUSED_MS) {
        this.seek(target, now);
      }
    }
    if (moves && v.paused) {
      this.ours.play += 1;
      v.play().catch((err: unknown) => {
        if (!(err instanceof DOMException) || err.name !== "NotAllowedError") return;
        // It never began: no event comes.
        this.ours.play = 0;
        this.player?.onNeedsGesture();
      });
    } else if (!moves && !v.paused) {
      this.ours.pause += 1;
      v.pause();
    }
    this.setRate(moves && !v.seeking && !this.unsure ? catchUpRate(drift, v.playbackRate) : 1);
  }

  /** Runs a request that answers with the room, and learns the server's clock from it. */
  private async timed(request: () => Promise<Room>): Promise<Room> {
    const sent = performance.now();
    const room = await request();
    if (!this.clock.hear(sent, performance.now(), room.at_ms)) this.soon = SOON_TIMES;
    return room;
  }

  private over(news: boolean) {
    if (!this.room) return;
    this.show({ room: null, away: false });
    window.clearTimeout(this.seekTimer);
    this.seekTimer = undefined;
    this.setRate(1);
    this.player?.onRoom(null);
    if (news) this.player?.onNews({ kind: "over" });
  }

  /** Runs a request that answers with the room; a report's answer counts unless something newer came meanwhile. */
  private async ask(request: () => Promise<Room>, command: boolean): Promise<void> {
    const sent = performance.now();
    const code = this.room?.code;
    const answered = () => {
      if (!command) return;
      this.commands -= 1;
      this.lastWord = performance.now();
    };
    try {
      const next = await this.timed(request);
      answered();
      if (!code || this.room?.code !== code) return;
      if (!command && (this.commands > 0 || this.lastWord > sent)) return;
      // An event made after it may have overtaken it, and not been followed
      // while the command was on its way.
      if (!older(next, this.room)) this.show({ room: next });
      this.follow();
    } catch (err) {
      answered();
      if (isApiError(err, 404) && code && this.room?.code === code) this.over(true);
    }
  }

  /** How this player does, as its report says it. */
  private state(): RoomReport["state"] {
    const { video: v, player } = this;
    if (!player || this.shown.away || player.needsGesture || player.halted) return "away";
    if (v && player.shown() && (v.ended || (!v.seeking && v.readyState >= HTMLMediaElement.HAVE_FUTURE_DATA))) {
      this.starvedSince = null;
      return "ready";
    }
    const now = performance.now();
    this.starvedSince ??= now;
    // After the host's seek everyone waits to hear that it is there: it says how it is.
    const brief = now - this.starvedSince < HICCUP_MS && now - this.followedAt > SETTLE_MS;
    return brief ? this.said : "buffering";
  }

  private async report(): Promise<void> {
    const room = this.room;
    if (!room || this.reporting) return;
    this.reporting = true;
    const state = this.state();
    this.said = state;
    if (state === "ready" && this.seekPending) {
      this.seekPending = false;
      this.lead = Math.min(MOST_LEAD_MS, performance.now() - this.lastSeek);
    }
    const report = { state, position_ms: this.positionMs(), revision: this.followed };
    await this.ask(() => reportToRoom(room, report), false);
    this.reporting = false;
    // It got ready, or ran out, or went elsewhere while that was on its way.
    if (this.room && (this.state() !== state || this.followed !== report.revision)) void this.report();
    else if (this.unsure) {
      this.soon -= 1;
      window.clearTimeout(this.soonTimer);
      this.soonTimer = window.setTimeout(() => void this.report(), SOON_MS);
    }
  }

  /** Says what changed at once, rather than at the next report. */
  private changed() {
    if (this.room && (this.state() !== this.said || this.seekPending)) void this.report();
  }

  private command(what: "play" | "pause" | "seek", ms: number) {
    const room = this.room;
    if (!room) return;
    this.commands += 1;
    this.lastWord = performance.now();
    this.queue = this.queue.then(() => this.ask(() => commandRoom(room, what, ms), true));
  }

  private sendSeek() {
    if (this.seekTimer === undefined) return;
    window.clearTimeout(this.seekTimer);
    this.seekTimer = undefined;
    this.command("seek", this.positionMs());
  }

  private onPlay() {
    if (this.ours.play > 0) {
      this.ours.play -= 1;
      return;
    }
    if (!this.room || !this.player?.shown()) return;
    const back = this.shown.away;
    if (back) this.show({ away: false });
    if (hosts(this.room) && !back) this.command("play", this.positionMs());
    else this.follow();
    void this.report();
  }

  private onPause() {
    if (this.ours.pause > 0) {
      this.ours.pause -= 1;
      return;
    }
    if (!this.room || !this.player?.shown() || this.video?.ended) return;
    if (hosts(this.room)) {
      this.sendSeek();
      this.command("pause", this.positionMs());
    } else if (running(this.room)) {
      this.show({ away: true });
      void this.report();
    }
  }

  onEvent(ev: ServerEvent) {
    const room = this.room;
    if (!room || (ev.type !== "room_changed" && ev.type !== "room_state") || ev.code !== room.code) return;
    const now = performance.now();
    if (ev.type === "room_state") {
      // Older than what an answer said since.
      if (older(ev, room)) return;
      this.lastWord = now;
      const { playing, waiting, position_ms, revision, at_ms } = ev;
      this.show({ room: { ...room, playing, waiting, position_ms, revision, at_ms } });
      this.follow();
      return;
    }
    const { host_id, members } = ev;
    // Itself among them no longer: it went unheard for too long, as its next report says.
    if (!members.some((m) => m.id === room.member_id)) return;
    this.lastWord = now;
    this.show({ room: { ...room, host_id, members } });
    const missing = (list: Room["members"], from: Room["members"]) => list.filter((m) => !from.some((o) => o.id === m.id));
    for (const m of missing(members, room.members)) this.player?.onNews({ kind: "joined", name: m.name });
    for (const m of missing(room.members, members)) this.player?.onNews({ kind: "left", name: m.name });
    if (host_id === room.member_id && room.host_id !== host_id) this.player?.onNews({ kind: "host" });
  }

  /** The page closes, or loads again: the room keeps its place for a moment. */
  private goodbye() {
    const room = this.room;
    if (!room) return;
    const report = { state: "leaving" as const, position_ms: this.positionMs(), revision: this.followed };
    void reportToRoom(room, report, true).catch(() => undefined);
  }

  private rejoin() {
    const room = this.room;
    if (!room) return;
    this.commands += 1;
    void this.ask(() => joinRoom(room.code), true);
  }

  /** While in a room: reports, follows it, and hears what is done to the player. */
  attach(): () => void {
    const v = this.video;
    if (!v) return () => undefined;
    void this.report();
    const reports = window.setInterval(() => void this.report(), REPORT_MS);
    const follows = window.setInterval(() => this.follow(), FOLLOW_MS);
    let hiccup: number | undefined;
    const starved = () => {
      window.clearTimeout(hiccup);
      this.changed();
      hiccup = window.setTimeout(() => this.changed(), HICCUP_MS + 20);
    };
    const settled = () => this.changed();
    const on: [string, () => void][] = [
      ["waiting", starved],
      ["seeking", starved],
      [
        "emptied",
        () => {
          this.ours = { play: 0, pause: 0 };
          starved();
        },
      ],
      ["canplay", settled],
      ["seeked", settled],
      ["playing", settled],
      ["play", () => this.onPlay()],
      ["pause", () => this.onPause()],
    ];
    const hide = () => this.goodbye();
    const back = (e: PageTransitionEvent) => {
      if (e.persisted) this.rejoin();
    };
    for (const [name, heard] of on) v.addEventListener(name, heard);
    window.addEventListener("pagehide", hide);
    window.addEventListener("pageshow", back);
    return () => {
      window.clearInterval(reports);
      window.clearInterval(follows);
      window.clearTimeout(hiccup);
      window.clearTimeout(this.soonTimer);
      for (const [name, heard] of on) v.removeEventListener(name, heard);
      window.removeEventListener("pagehide", hide);
      window.removeEventListener("pageshow", back);
    };
  }

  /**
   * The player is there until the returned function is called: then it leaves
   * the room. A moment later, as React mounts everything twice while the app
   * is developed.
   */
  open(): () => void {
    window.clearTimeout(this.leaving);
    return () => {
      window.clearTimeout(this.seekTimer);
      this.seekTimer = undefined;
      this.leaving = window.setTimeout(() => {
        if (this.room) void leaveRoom(this.room);
        this.shown = { room: null, away: false };
      }, 0);
    };
  }

  /** Makes a room of what plays here; rejects with why it can't. */
  async start(): Promise<void> {
    const { player, video: v } = this;
    if (!player) return;
    const room = await this.timed(() => createRoom(player.itemId, this.positionMs(), !!v && !v.paused));
    this.followed = room.revision;
    this.show({ room, away: false });
    player.onRoom(room.code);
    this.follow();
  }

  leave() {
    if (!this.room) return;
    void leaveRoom(this.room);
    this.over(false);
  }

  catchUp() {
    this.show({ away: false });
    this.lastSeek = -Infinity;
    this.follow();
    void this.report();
  }

  /** The host sought here, and is there already: everyone goes there. */
  sought() {
    if (!hosts(this.room)) return;
    window.clearTimeout(this.seekTimer);
    this.seekTimer = window.setTimeout(() => this.sendSeek(), SEEK_DELAY_MS);
  }

  /** Whether whoever watches here may seek: the host, or one who isn't with the room now. */
  maySeek(): boolean {
    return !this.room || hosts(this.room) || this.shown.away;
  }

  /**
   * Play or pause while the room stands still for someone: the host's wish
   * for once it goes on. False: the player plays or pauses as ever.
   */
  toggleWaiting(): boolean {
    const room = this.room;
    if (!room?.waiting || !hosts(room)) return false;
    this.command(room.playing ? "pause" : "play", room.position_ms);
    return true;
  }
}

/** Watch Together in this player; `initial`: the room its page joined as it opened (PlayerPage). */
export function useWatchTogether(player: TogetherPlayer, initial: Room | null) {
  const [follower] = useState(() => new RoomFollower(initial));
  const [{ room, away }, setShown] = useState<Shown>(follower.shown);
  useLayoutEffect(() => {
    follower.use(player);
  });
  useEffect(() => follower.tell(setShown), [follower]);
  const code = room?.code;
  useEffect(() => (code ? follower.attach() : undefined), [follower, code]);
  useEffect(() => onServerEvent((ev) => follower.onEvent(ev)), [follower]);
  useEffect(() => follower.open(), [follower]);
  const isHost = hosts(room);
  /** Play does nothing here: with the room, which its host paused, or which waits. */
  const held = !!room && !isHost && !away && !player.needsGesture && (!room.playing || room.waiting);
  return { room, away, isHost, held, follower };
}

export type Together = ReturnType<typeof useWatchTogether>;
