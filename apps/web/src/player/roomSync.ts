import type { RoomPlace } from "@/api/types";

/**
 * How a player keeps to its Watch Together room's place: the arithmetic,
 * without the element (watchTogether.ts).
 */

/** Where the room is as its clock shows `at` (ms). */
export function roomPosition(room: RoomPlace, at: number): number {
  return room.playing && !room.waiting ? room.position_ms + Math.max(0, at - room.at_ms) : room.position_ms;
}

/**
 * How far two clocks drift apart, at most: 0.5 ms a second, the fastest that
 * a system commonly runs its clock to set it right.
 */
const DRIFT = 5e-4;
/** Answers that disagree by more than this: one of the clocks stood still, as in a device's sleep. */
const JUMP_MS = 100;

/**
 * The server's clock, as this page knows it from the answers it gets.
 *
 * An answer is made after its request was sent and before it came, so each
 * puts the difference between the two clocks between two bounds. The highest
 * lower bound comes from the answer that came back fastest, the lowest upper
 * one from the request that got there fastest, and the middle of the two is
 * close however uneven the connection is: a slow answer changes nothing.
 */
export class RoomClock {
  private low = -Infinity;
  private high = Infinity;
  /** When they were last tightened, by this page's clock. */
  private at = 0;

  /**
   * Learns from an answer made at `made` by the server's clock; `sent` and
   * `came` are this page's. False: what it knew was wrong, and it starts over.
   */
  hear(sent: number, came: number, made: number): boolean {
    const [low, high] = [made - came, made - sent];
    const loosened = (came - this.at) * DRIFT;
    this.low = Math.max(this.low - loosened, low);
    this.high = Math.min(this.high + loosened, high);
    this.at = came;
    if (this.low - this.high <= JUMP_MS) return true;
    [this.low, this.high] = [low, high];
    return false;
  }

  /** How far apart the bounds are (ms): twice what it may be off by. */
  get spread(): number {
    return this.high - this.low;
  }

  /** What the server's clock shows at `now` by this page's; null before the first answer. */
  read(now: number): number | null {
    return this.spread === Infinity ? null : now + (this.low + this.high) / 2;
  }
}

/** Further off than this, playing faster or slower would take minutes: it seeks. */
export const SEEK_PAST_MS = 3_000;
/** Paused, nothing brings it closer: it goes to the room's picture when it is this far off. */
export const PAUSED_PAST_MS = 500;
/** Off by less than this, nobody in another room hears or sees it. */
const CLOSE_MS = 80;
/** Once it plays faster or slower, it does until it is this close. */
const EVEN_MS = 25;
/** The most it plays faster or slower: voices still sound as they are. */
const MOST = 0.05;
/** How long it takes to make up what is less than the most can. */
const OVER_MS = 4_000;

/** The speed that brings a player `driftMs` behind the room (ahead: negative) back in step, from the one it has. */
export function catchUpRate(driftMs: number, rate: number): number {
  const off = Math.abs(driftMs);
  if (off < (rate === 1 ? CLOSE_MS : EVEN_MS)) return 1;
  return 1 + Math.max(-MOST, Math.min(MOST, driftMs / OVER_MS));
}
