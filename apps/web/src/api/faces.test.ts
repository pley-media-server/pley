import { describe, expect, it } from "vitest";
import { inThisScene, scanning, SCENE_MAX, type Faces } from "./faces";

const person = (id: number) => ({ id, name: `Person ${id}` });

describe("inThisScene", () => {
  const faces: Pick<Faces, "people" | "spans"> = {
    // Billing order.
    people: [person(1), person(2), person(3), person(4)],
    spans: [
      { start_ms: 0, end_ms: 30_000, person_id: 2, confidence: 0.9 },
      { start_ms: 40_000, end_ms: 50_000, person_id: 1, confidence: 0.8 },
      { start_ms: 100_000, end_ms: 120_000, person_id: 3, confidence: 0.7 },
      { start_ms: 112_000, end_ms: 140_000, person_id: 1, confidence: 0.7 },
    ],
  };

  it("names who is on screen at the moment", () => {
    expect(inThisScene(faces, 10_000).map((p) => p.id)).toEqual([2]);
  });

  it("puts who is on screen first, then the rest of the scene in billing order", () => {
    // At 32 s: Person 2 left 2 s ago (on screen), Person 1 comes 8 s later (in the scene).
    expect(inThisScene(faces, 32_000).map((p) => p.id)).toEqual([2, 1]);
    // At 110 s both 3 and 1 are near; Person 1 is billed first.
    expect(inThisScene(faces, 111_000).map((p) => p.id)).toEqual([1, 3]);
  });

  it("names each person once and nobody far from the moment", () => {
    expect(inThisScene(faces, 75_000)).toEqual([]);
    expect(inThisScene(faces, 130_000).map((p) => p.id)).toEqual([1, 3]);
  });

  it("names a handful at most", () => {
    const many: Pick<Faces, "people" | "spans"> = {
      people: Array.from({ length: 10 }, (_, i) => person(i + 1)),
      spans: Array.from({ length: 10 }, (_, i) => ({ start_ms: 0, end_ms: 10_000, person_id: i + 1, confidence: 0.9 })),
    };
    expect(inThisScene(many, 5_000)).toHaveLength(SCENE_MAX);
    expect(inThisScene(undefined, 5_000)).toEqual([]);
  });
});

describe("scanning", () => {
  it("is true while a scan waits or runs, not once it failed", () => {
    expect(scanning({ state: "queued" })).toBe(true);
    expect(scanning({ state: "scanning", progress: 0.5 })).toBe(true);
    expect(scanning({ state: "failed", reason: "no_cast" })).toBe(false);
    expect(scanning(undefined)).toBe(false);
  });
});
