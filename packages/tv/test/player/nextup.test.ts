import { describe, expect, it } from "vitest";
import type { Api } from "../../src/api/client";
import type { ItemSummary } from "../../src/api/types";
import { canShuffle, CountdownFill, hasNext, nextAfter, nextIdIn, shuffleFrom, startOf } from "../../src/player/nextup";
import type { PlayQueue } from "../../src/player/plan";
import { offersShuffle } from "../../src/ui/screens/item-actions";
// Shared with the native Samsung app's tests, which must answer the same.
import countdown from "../fixtures/countdown-fill.json";
import shuffle from "../fixtures/shuffle.json";

const item = (id: number, kind: ItemSummary["kind"] = "movie") => ({ id, kind }) as ItemSummary;

/** A step of the fixture: the countdown shows `set` at `ms`, or the fill there is `fill` (and moving or not). */
type CountdownStep = { ms: number; set?: number; fill?: number; moving?: boolean };

describe("what plays next through a merged collection", () => {
  it("is the next movie in the row's order, across its libraries", async () => {
    const asked: number[][] = [];
    const api = {
      mergedCollection: (ids: number[]) => {
        asked.push(ids);
        return Promise.resolve({ title: "Award Winners", collections: [], items: [item(1), item(9, "show"), item(2), item(3)] });
      },
    } as unknown as Api;
    const queue = { kind: "merged" as const, ids: [12, 31] };
    expect(hasNext("movie", queue)).toBe(true);
    expect((await nextAfter(api, 1, "movie", queue))?.id).toBe(2);
    expect(await nextAfter(api, 3, "movie", queue)).toBeNull();
    expect(asked).toEqual([
      [12, 31],
      [12, 31],
    ]);
  });
});

describe("a show's or a season's episodes shuffled, as the shared fixture has it", () => {
  it("is offered on a show's or a season's page with more than one episode", () => {
    for (const c of shuffle.offered) {
      expect([c.in, offersShuffle({ kind: c.in.kind as ItemSummary["kind"], leaf_count: c.in.leaf_count })]).toEqual([c.in, c.out.shuffle]);
    }
  });

  it("plays each episode once, in the shuffle's order, and nothing after the last", () => {
    for (const c of shuffle.next) expect([c.in, nextIdIn(c.in.ids, c.in.item_id)]).toEqual([c.in, c.out.next]);
  });

  it("is offered in the player for an episode of a show, not one played through a playlist or a collection", () => {
    const queues: Record<string, PlayQueue> = {
      shuffle: { kind: "shuffle", id: 2, ids: [1, 2] },
      playlist: { kind: "playlist", id: 4 },
      collection: { kind: "collection", id: 5 },
    };
    for (const c of shuffle.in_player) {
      const queue = c.in.queue === null ? null : queues[c.in.queue]!;
      expect([c.in, canShuffle(c.in.kind as ItemSummary["kind"], c.in.show_id, queue)]).toEqual([c.in, c.out.shuffle]);
    }
  });

  it("turned on in the player, plays the episode on, then the show's others in the server's random order", () => {
    for (const c of shuffle.turned_on) {
      const queue = shuffleFrom(c.in.show_id, c.in.episode_id, c.in.shuffled);
      expect([c.in, queue && { id: queue.kind === "shuffle" ? queue.id : null, ids: queue.kind === "shuffle" ? queue.ids : null }]).toEqual([c.in, c.out.queue]);
    }
  });

  it("asks for each next episode afresh, its watch state today's", async () => {
    const asked: number[] = [];
    const api = {
      item: (id: number) => {
        asked.push(id);
        return Promise.resolve(item(id, "episode"));
      },
    } as unknown as Api;
    const queue: PlayQueue = { kind: "shuffle", id: 2, ids: [14, 3, 9] };
    expect(hasNext("episode", queue)).toBe(true);
    expect((await nextAfter(api, 14, "episode", queue))?.id).toBe(3);
    expect(await nextAfter(api, 9, "episode", queue)).toBeNull();
    expect(asked).toEqual([3]);
  });
});

describe("where the next episode starts", () => {
  it("is its place, a rewatch's too", () => {
    const at = (position_ms: number, watched: boolean) => startOf({ ...item(2, "episode"), user_state: { position_ms, watched, play_count: 1 } });
    expect(at(0, true)).toBe(0);
    expect(at(90_000, false)).toBe(90_000);
    expect(at(90_000, true)).toBe(90_000);
  });
});

describe("how full Up Next's countdown is between its whole seconds, as the shared fixture has it", () => {
  for (const c of countdown.cases as { name: string; smooth?: boolean; steps: CountdownStep[] }[]) {
    it(c.name, () => {
      const fill = new CountdownFill(countdown.total);
      for (const step of c.steps) {
        if (step.set !== undefined) {
          fill.set(step.set, step.ms, c.smooth ?? true);
          continue;
        }
        expect([step.ms, Number(fill.at(step.ms).toFixed(3))]).toEqual([step.ms, step.fill]);
        if (step.moving !== undefined) expect([step.ms, fill.moving(step.ms)]).toEqual([step.ms, step.moving]);
      }
    });
  }

  it("is empty again once the countdown stops", () => {
    const fill = new CountdownFill(countdown.total);
    fill.set(4, 0);
    fill.reset();
    expect([fill.at(100), fill.moving(100)]).toEqual([0, false]);
  });
});
