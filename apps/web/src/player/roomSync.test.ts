import { describe, expect, it } from "vitest";
import { catchUpRate, RoomClock, roomPosition } from "./roomSync";

describe("roomPosition", () => {
  const room = { position_ms: 60_000, playing: true, waiting: false, revision: 0, at_ms: 1_000 };

  it("moves on while the room runs, and stands still while it doesn't", () => {
    expect(roomPosition(room, 3_500)).toBe(62_500);
    expect(roomPosition({ ...room, playing: false }, 3_500)).toBe(60_000);
    expect(roomPosition({ ...room, waiting: true }, 3_500)).toBe(60_000);
  });
});

describe("RoomClock", () => {
  /** A request sent at `sent` that takes `there` and `back` ms, to a server whose clock is `ahead`. */
  const ask = (clock: RoomClock, sent: number, there: number, back: number, ahead = 5_000) =>
    clock.hear(sent, sent + there + back, sent + there + ahead);

  it("knows nothing before the first answer", () => {
    const clock = new RoomClock();
    expect(clock.read(0)).toBeNull();
    ask(clock, 0, 20, 20);
    expect(clock.read(1_000)).toBe(6_000);
  });

  it("takes the fastest way there and the fastest back, from different answers", () => {
    const clock = new RoomClock();
    ask(clock, 0, 10, 400);
    ask(clock, 2_000, 400, 10);
    expect(clock.spread).toBeLessThan(22);
    expect(Math.abs((clock.read(3_000) ?? 0) - 8_000)).toBeLessThan(1);
  });

  it("isn't moved by a slow answer", () => {
    const clock = new RoomClock();
    ask(clock, 0, 10, 10);
    ask(clock, 2_000, 10, 900);
    ask(clock, 4_000, 900, 10);
    expect(Math.abs((clock.read(5_000) ?? 0) - 10_000)).toBeLessThan(1);
  });

  it("follows a clock that is being set right, and runs faster than this page's", () => {
    const clock = new RoomClock();
    for (let at = 0; at < 3_600_000; at += 2_000) {
      const uneven = (at / 2_000) % 3 ? 300 : 10;
      expect(ask(clock, at, uneven, 310 - uneven, 5_000 + at * 5e-4)).toBe(true);
    }
    expect(Math.abs((clock.read(3_600_000) ?? 0) - 3_606_800)).toBeLessThan(10);
  });

  it("starts over once one of the clocks stood still, whichever it was", () => {
    for (const ahead of [65_000, -55_000]) {
      const clock = new RoomClock();
      ask(clock, 0, 10, 10);
      expect(ask(clock, 2_000, 30, 30, ahead)).toBe(false);
      expect(clock.read(3_000)).toBe(3_000 + ahead);
    }
  });
});

describe("catchUpRate", () => {
  it("plays faster behind the room and slower ahead of it, by 5 % at most", () => {
    expect(catchUpRate(120, 1)).toBeCloseTo(1.03);
    expect(catchUpRate(-120, 1)).toBeCloseTo(0.97);
    expect(catchUpRate(2_500, 1)).toBe(1.05);
    expect(catchUpRate(-2_500, 1)).toBe(0.95);
  });

  it("starts only when it is worth it, and then goes on until it is even", () => {
    expect(catchUpRate(60, 1)).toBe(1);
    expect(catchUpRate(60, 1.03)).toBeGreaterThan(1);
    expect(catchUpRate(20, 1.03)).toBe(1);
  });
});
