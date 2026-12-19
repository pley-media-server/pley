import { render } from "preact";
import { act } from "preact/test-utils";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ItemSummary, Library, User } from "../../src/api/types";
import type { KeyValue } from "../../src/auth/tokens";
import type { Platform } from "../../src/platform";
import { AppState } from "../../src/state";
import { UiContext, type Ui } from "../../src/ui/context";
import { FocusManager } from "../../src/ui/focus";
import { Input } from "../../src/ui/input";
import type { Key } from "../../src/ui/keys";
import { AppContext } from "../../src/ui/screens/common";
import { LibraryScreen } from "../../src/ui/screens/library";
import { ParamsStore } from "../../src/ui/screens/library-data";
import type { Entry } from "../../src/ui/shell/navigator";

/** A music library's Library tab: its artists, or its albums, chosen by the chips before Sort. */

function memoryStore(): KeyValue {
  const kept = new Map<string, string>();
  return {
    get: (k) => kept.get(k) ?? null,
    set: (k, v) => void kept.set(k, v),
    remove: (k) => void kept.delete(k),
  };
}

const MUSIC = { id: 2, name: "Music", kind: "music", item_count: 4, scanning: false } as Library;
const SERVER = "http://pley.test";
const ARTISTS = ["Northbound", "Paper Lanterns", "Quiet Harbor", "Velvet Static"];

const state = { watched: false, position_ms: 0, play_count: 0 };
const artist = (i: number): ItemSummary => ({ id: 10 + i, library_id: 2, kind: "artist", title: ARTISTS[i]!, sort_title: ARTISTS[i]!, user_state: state }) as ItemSummary;
const album = (i: number): ItemSummary =>
  ({ id: 100 + i, library_id: 2, kind: "album", title: `Album ${i + 1}`, sort_title: `Album ${i + 1}`, parent_title: ARTISTS[i % 4], year: 1990 + i, user_state: state }) as ItemSummary;

let detach: (() => void) | null = null;
let root: HTMLElement | null = null;

function setup(store: KeyValue = memoryStore()) {
  document.body.innerHTML = "";
  root = document.createElement("div");
  document.body.appendChild(root);
  const platform = { name: "tizen", clientId: "test", storage: store } as unknown as Platform;
  const app = new AppState(platform, () => Promise.reject(new Error("no network in tests")));
  const asked: Record<string, unknown>[] = [];
  const api = {
    server: SERVER,
    // As the server answers: its 8 albums with kind=album, its 4 artists without.
    libraryItems: (_id: number, q: Record<string, unknown>) => {
      asked.push(q);
      const items = q.kind === "album" ? [0, 1, 2, 3, 4, 5, 6, 7].map(album) : [0, 1, 2, 3].map(artist);
      return Promise.resolve({ total: items.length, items });
    },
    libraryFilters: () => Promise.reject(new Error("music has no filters")),
    libraryHubs: () => Promise.resolve({ hubs: [] }),
    collections: () => Promise.resolve({ collections: [] }),
    prefetch: () => Promise.resolve(),
    item: () => Promise.reject(new Error("not here")),
  };
  (app.api as { value: unknown }).value = api;
  app.server.value = SERVER;
  app.me.value = { id: 1 } as User;
  app.libraries.value = [MUSIC];
  const focus = new FocusManager();
  focus.setPage(root);
  const input = new Input(focus);
  detach = input.attach(document);
  const images = { url: (u: string) => u, ready: () => null, isMissing: () => false, is: () => false, load: () => () => undefined };
  const opened: unknown[] = [];
  const ui = {
    focus,
    input,
    nav: { open: (key: unknown) => void opened.push(key), pop: () => true },
    api,
    images,
    toast: () => undefined,
    claim: (el: HTMLElement, _fid: string | null, initial: boolean) => {
      const current = focus.current;
      if (initial && focus.inScope(el) && !(current && current.isConnected && focus.inScope(current))) focus.focus(el);
    },
    toRail: () => false,
    scale: 1,
    tier: "high",
    reducedMotion: false,
  } as unknown as Ui;
  const entry: Entry = { key: { name: "library", id: 2, tab: "library" }, id: 2, memory: null, state: {} };
  act(() =>
    render(
      <AppContext.Provider value={app}>
        <UiContext.Provider value={ui}>
          <LibraryScreen entry={entry} id={2} tab="library" />
        </UiContext.Provider>
      </AppContext.Provider>,
      root!,
    ),
  );
  const settle = () =>
    act(async () => {
      for (let i = 0; i < 10; i++) await Promise.resolve();
    });
  const el = (fid: string) => root!.querySelector<HTMLElement>(`[data-fid="${fid}"]`);
  const press = (target: HTMLElement) => {
    act(() => void focus.focus(target));
    act(() => input.dispatch("ok", "down", false));
    act(() => input.dispatch("ok", "up", false));
  };
  const key = (k: Key) => {
    act(() => input.dispatch(k, "down", false));
    act(() => input.dispatch(k, "up", false));
  };
  /** The chips in their order, a chosen one with its check. */
  const chips = () =>
    Array.from(root!.querySelectorAll<HTMLElement>(".library-chips .chip")).map((c) => `${c.querySelector(".chip-check") ? "✓ " : ""}${c.textContent ?? ""}`);
  const count = () => root!.querySelector(".chips-count")?.textContent ?? null;
  /** The grid's tiles as a screen reader names them: title, then the line under it. */
  const tiles = () => Array.from(root!.querySelectorAll<HTMLElement>('.tile[data-fid^="grid/"]')).map((t) => t.getAttribute("aria-label"));
  const focused = () => {
    const f = focus.current;
    return f && f.isConnected ? (f.getAttribute("data-fid") ?? f.getAttribute("aria-label")) : null;
  };
  const rows = () => Array.from(root!.querySelectorAll<HTMLElement>(".side-panel .panel-row")).map((r) => r.querySelector(".t-body")?.textContent ?? "");
  return { asked, focus, settle, el, press, key, chips, count, tiles, focused, rows, store, opened };
}

beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  detach?.();
  detach = null;
  if (root) act(() => render(null, root!));
  root = null;
  vi.useRealTimers();
});

describe("a music library's artists and albums", () => {
  it("are chips before Sort, the one listed checked, and Down from the tabs lands on the first", async () => {
    // jsdom lays nothing out: the tabs above the chips, as a browser lays them out.
    const original = Element.prototype.getBoundingClientRect;
    const at = (x: number, y: number, w: number, h: number) => ({ x, y, width: w, height: h, left: x, top: y, right: x + w, bottom: y + h, toJSON: () => ({}) }) as DOMRect;
    const chipsAt = ["chip/artists", "chip/albums", "chip/sort"];
    Element.prototype.getBoundingClientRect = function (this: Element) {
      const fid = this.getAttribute("data-fid") ?? "";
      const cls = this.getAttribute("class") ?? "";
      if (cls.indexOf("library-tabs") >= 0) return at(589, 29, 323, 40);
      if (fid.indexOf("tab/") === 0) return at(fid === "tab/collections" ? 806 : fid === "tab/library" ? 724 : 589, 29, 100, 40);
      if (cls.indexOf("library-chips") >= 0) return at(96, 80, 816, 40);
      if (chipsAt.indexOf(fid) >= 0) return at(96 + 110 * chipsAt.indexOf(fid), 80, 100, 40);
      return at(0, 0, 0, 0);
    };
    try {
      const t = setup();
      await t.settle();
      expect(t.chips()).toEqual(["✓ Artists", "Albums", "Title"]);
      expect(t.count()).toBe("4 artists");
      expect(t.asked[0]?.kind).toBeUndefined();
      act(() => void t.focus.focus(t.el("tab/library")!));
      t.key("down");
      expect(t.focused()).toBe("chip/artists");
      t.key("right");
      expect(t.focused()).toBe("chip/albums");
      t.key("right");
      expect(t.focused()).toBe("chip/sort");
    } finally {
      Element.prototype.getBoundingClientRect = original;
    }
  });

  it("list the albums from the top, by title, counted as listed, each opening its album, and are kept", async () => {
    const store = memoryStore();
    new ParamsStore(store, SERVER, 1).set(2, { sort: "added", order: "desc", watched: null, genre: null, year: null, resolution: null, dynamicRange: null });
    const t = setup(store);
    await t.settle();
    expect(t.chips()).toEqual(["✓ Artists", "Albums", "Date added"]);
    t.press(t.el("chip/albums")!);
    await t.settle();
    expect(t.asked.at(-1)).toMatchObject({ kind: "album", sort: "title", order: "asc", offset: 0 });
    expect(t.chips()).toEqual(["Artists", "✓ Albums", "Title"]);
    // Focus stays on the chip pressed.
    expect(t.focused()).toBe("chip/albums");
    // The library's own count is of its artists: never "8 of 4".
    expect(t.count()).toBe("8 albums");
    expect(t.tiles().slice(0, 2)).toEqual(["Album 1, Northbound · 1990", "Album 2, Paper Lanterns · 1991"]);
    t.press(t.el("grid/101")!);
    expect(t.opened.at(-1)).toEqual({ name: "album", id: 101 });
    expect(new ParamsStore(store, SERVER, 1).get(2, "music")).toMatchObject({ list: "albums", sort: "title", order: "asc" });

    // The one listed changes nothing.
    const asked = t.asked.length;
    t.press(t.el("chip/albums")!);
    await t.settle();
    expect(t.asked.length).toBe(asked);

    // Albums sort by year too.
    t.press(t.el("chip/sort")!);
    expect(t.rows()).toEqual(["Title", "Year", "Date added", "Your rating", "Last played", "Ascending", "Descending"]);

    // A library opened again lists what it was left on.
    const again = setup(store);
    await again.settle();
    expect(again.chips()).toEqual(["Artists", "✓ Albums", "Title"]);
    expect(again.asked[0]).toMatchObject({ kind: "album" });
  });

  it("back to the artists, start from the top by title and leave the view without albums", async () => {
    const store = memoryStore();
    new ParamsStore(store, SERVER, 1).set(2, { list: "albums", sort: "year", order: "desc", watched: null, genre: null, year: null, resolution: null, dynamicRange: null });
    const t = setup(store);
    await t.settle();
    expect(t.chips()).toEqual(["Artists", "✓ Albums", "Year"]);
    t.press(t.el("chip/artists")!);
    await t.settle();
    expect(t.asked.at(-1)?.kind).toBeUndefined();
    expect(t.asked.at(-1)).toMatchObject({ sort: "title", order: "asc" });
    expect(t.chips()).toEqual(["✓ Artists", "Albums", "Title"]);
    expect(t.count()).toBe("4 artists");
    expect(t.tiles()[0]).toBe("Northbound");
    t.press(t.el("grid/10")!);
    expect(t.opened.at(-1)).toEqual({ name: "artist", id: 10 });
    expect(store.get("pley.library.http://pley.test.1.2")).not.toContain("list");
  });
});
