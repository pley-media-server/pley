import { describe, expect, it, vi } from "vitest";
import { apiError, mockApi } from "@/test/render";

/** A fresh copy of the module (its client id lives in module state). */
async function freshModule() {
  vi.resetModules();
  return import("./progress");
}

describe("where a video that ended is left", () => {
  it("is its end, or where a file cut short stopped", async () => {
    const { endedAt } = await freshModule();
    expect(endedAt(2_699_000, 2_700_000)).toBe(2_700_000);
    expect(endedAt(2_430_000, 2_700_000)).toBe(2_700_000);
    expect(endedAt(2_429_999, 2_700_000)).toBe(2_429_999);
    // A clip of 6 s whose picture ends at 5 s.
    expect(endedAt(5_000, 6_000)).toBe(6_000);
    expect(endedAt(0, 2_700_000)).toBe(2_700_000);
  });
});

describe("a video resumed where nothing is left", () => {
  it("is one that ends at once, far from its end", async () => {
    const { nothingLeft } = await freshModule();
    expect(nothingLeft(1_200_000, 1_200_400, 2_700_000)).toBe(true);
    // The file is shorter than the place.
    expect(nothingLeft(1_200_000, 900_000, 2_700_000)).toBe(true);
    // Played on for a while, or to its end; or from the start.
    expect(nothingLeft(1_200_000, 1_300_000, 2_700_000)).toBe(false);
    expect(nothingLeft(2_690_000, 2_700_000, 2_700_000)).toBe(false);
    expect(nothingLeft(0, 2_000, 2_700_000)).toBe(false);
  });
});

describe("progress reports", () => {
  it("survive page unloads and never fail", async () => {
    const { reportProgress } = await freshModule();
    const requests = mockApi({ "POST /api/items/5/progress": () => apiError(503, "unavailable", "restarting") });

    await expect(reportProgress(5, { position_ms: 1_000, state: "playing" }, true)).resolves.toBeUndefined();
    expect(requests[0]?.init.keepalive).toBe(true);
    expect(requests[0]?.body).toEqual({ position_ms: 1_000, state: "playing" });
  });

  it("tell when the session was stopped on the server", async () => {
    const { reportProgress } = await freshModule();
    mockApi({
      "POST /api/items/5/progress": () => apiError(410, "session_stopped", "Too many streams"),
      "POST /api/items/6/progress": () => apiError(503, "unavailable", "restarting"),
    });
    const onStopped = vi.fn();

    await reportProgress(5, { position_ms: 1_000, state: "playing", session_id: "s1" }, false, onStopped);
    await reportProgress(6, { position_ms: 1_000, state: "playing", session_id: "s2" }, false, onStopped);
    expect(onStopped).toHaveBeenCalledTimes(1);
  });

  it("end a session with its final position, releasing it at the same time", async () => {
    const { endSession } = await freshModule();
    const requests = mockApi({
      "POST /api/items/5/progress": () => undefined,
      "DELETE /api/playback/a%20b": () => undefined,
    });

    await endSession(5, { session_id: "a b", duration_ms: 0 }, -20.4);

    expect(requests.map((r) => `${r.method} ${r.path}`).sort()).toEqual([
      "DELETE /api/playback/a%20b",
      "POST /api/items/5/progress",
    ]);
    expect(requests.find((r) => r.method === "POST")?.body).toEqual({ position_ms: 0, state: "stopped", session_id: "a b" });
  });

  it("start playback as this tab", async () => {
    const { clientId, startPlayback } = await freshModule();
    const requests = mockApi({ "POST /api/playback": () => ({ session_id: "s1" }) });

    await startPlayback({ item_id: 5 } as Parameters<typeof startPlayback>[0]);
    expect(requests[0]?.body).toEqual({ item_id: 5, client_id: clientId() });
  });
});

describe("clientId", () => {
  it("stays the same in a tab, and across reloads", async () => {
    const first = await freshModule();
    const id = first.clientId();
    expect(id).toMatch(/^[0-9a-f]{32}$/);
    expect(first.clientId()).toBe(id);

    // Unloading keeps it for the reload, which takes it back out.
    window.dispatchEvent(new Event("pagehide"));
    const reloaded = await freshModule();
    expect(reloaded.clientId()).toBe(id);
    expect(window.sessionStorage.length).toBe(0);
  });

  it("is new in a duplicated tab", async () => {
    const first = await freshModule();
    const id = first.clientId();
    const duplicate = await freshModule();
    expect(duplicate.clientId()).not.toBe(id);
  });
});
