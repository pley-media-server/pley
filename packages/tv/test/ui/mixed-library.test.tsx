import { render } from "preact";
import { act } from "preact/test-utils";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Collection, FolderContents, ItemSummary, Library, LibraryFolder, Playlist, User } from "../../src/api/types";
import type { KeyValue } from "../../src/auth/tokens";
import type { Platform } from "../../src/platform";
import { AppState } from "../../src/state";
import { UiContext, type Ui } from "../../src/ui/context";
import { FocusManager } from "../../src/ui/focus";
import { Input } from "../../src/ui/input";
import { CollectionScreen } from "../../src/ui/screens/collections";
import { AppContext } from "../../src/ui/screens/common";
import { LibraryScreen } from "../../src/ui/screens/library";
import type { Entry, LibraryTab, PageKey } from "../../src/ui/shell/navigator";

/** A mixed library's page: its tabs and words, its folders and Back from them, its playlists. */

const MIXED = { id: 1, name: "Documentaries", kind: "shows", mixed: true, item_count: 5, scanning: false } as Library;
const SERVER = "http://pley.test";

const title = (id: number, kind: ItemSummary["kind"], extra: Partial<ItemSummary> = {}): ItemSummary =>
  ({ id, kind, title: `Title ${id}`, sort_title: `Title ${id}`, year: 2001, images: {}, user_state: { watched: false, position_ms: 0 }, ...extra }) as unknown as ItemSummary;
const folder = (key: string): LibraryFolder => ({ name: key.split("/").pop()!, key });
const NATURE = [folder("0/Nature/Coasts"), folder("0/Nature/Forests"), folder("0/Nature/Mountains")];
const TREE: Record<string, FolderContents> = {
  "": { folders: [folder("0/History"), folder("0/Nature")], items: [title(41, "movie"), title(42, "episode")], parent: null, more: false },
  "0/Nature": { folders: NATURE, items: [], parent: "", more: false },
  "0/Nature/Mountains": { folders: [], items: [title(43, "movie")], parent: "0/Nature", more: false },
  "0/Nature/Coasts": { folders: [], items: [], parent: "0/Nature", more: false },
};

function memoryStore(): KeyValue {
  const kept = new Map<string, string>();
  return { get: (k) => kept.get(k) ?? null, set: (k, v) => void kept.set(k, v), remove: (k) => void kept.delete(k) };
}

let detach: (() => void) | null = null;
let root: HTMLElement | null = null;

interface Options {
  library?: Library;
  tab?: LibraryTab;
  playlists?: Playlist[];
  collection?: ItemSummary[];
  folders?: (key: string, offset: number) => Promise<FolderContents>;
  entry?: Entry;
}

function setup(o: Options = {}) {
  document.body.innerHTML = "";
  root = document.createElement("div");
  document.body.appendChild(root);
  const library = o.library ?? MIXED;
  const platform = { name: "tizen", clientId: "test", storage: memoryStore() } as unknown as Platform;
  const app = new AppState(platform, () => Promise.reject(new Error("no network in tests")));
  const asked: string[] = [];
  const opened: PageKey[] = [];
  const api = {
    server: SERVER,
    libraryItems: () => Promise.resolve({ total: 2, items: [title(1, "movie"), title(2, "show")] }),
    libraryFilters: () => Promise.resolve({ genres: [], years: [] }),
    libraryHubs: () => Promise.resolve({ hubs: [] }),
    libraryFolder: (id: number, key: string, offset: number) => {
      asked.push(`folder ${id} ${key} ${offset}`);
      return o.folders ? o.folders(key, offset) : Promise.resolve(TREE[key]!);
    },
    playlists: (_cancel: unknown, id?: number) => {
      asked.push(`playlists ${id}`);
      return Promise.resolve({ playlists: o.playlists ?? [] });
    },
    collections: () => Promise.resolve({ collections: [] }),
    collectionCategories: () => Promise.resolve({ categories: [] }),
    collection: () => Promise.resolve({ id: 9, library_id: library.id, title: "Coast", item_count: o.collection?.length, poster_url: "", backdrop_url: "", items: o.collection } as unknown as Collection),
    onDeck: (id: number) => Promise.resolve({ item: title(id * 100, "episode") }),
    prefetch: () => Promise.resolve(),
    item: () => Promise.reject(new Error("not asked in tests")),
  };
  (app.api as { value: unknown }).value = api;
  app.server.value = SERVER;
  app.me.value = { id: 1 } as User;
  app.libraries.value = [library];
  const focus = new FocusManager();
  focus.setPage(root);
  const input = new Input(focus);
  detach = input.attach(document);
  /** Back that no part of the page took: the app's own (the rail, or the page before). */
  const left = vi.fn();
  input.push((key, e) => {
    if (key === "back" && e.type === "down") left();
    return key === "back";
  });
  const ui = {
    focus,
    input,
    nav: { open: (k: PageKey) => void opened.push(k), pop: () => true },
    api,
    images: { url: (u: string) => u, ready: () => null, isMissing: () => false, is: () => false, load: () => () => undefined },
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
  const entry: Entry = o.entry ?? { key: { name: "library", id: library.id, tab: o.tab }, id: 1, memory: null, state: {} };
  act(() =>
    render(
      <AppContext.Provider value={app}>
        <UiContext.Provider value={ui}>{o.collection ? <CollectionScreen entry={entry} id={9} /> : <LibraryScreen entry={entry} id={library.id} tab={o.tab} />}</UiContext.Provider>
      </AppContext.Provider>,
      root!,
    ),
  );
  // Twice: a message moves focus a frame after the answer that brought it.
  const settle = async () => {
    for (let n = 0; n < 2; n++) {
      await act(async () => {
        for (let i = 0; i < 12; i++) await Promise.resolve();
        vi.advanceTimersByTime(20);
      });
    }
  };
  const el = (fid: string) => root!.querySelector<HTMLElement>(`[data-fid="${fid}"]`);
  const key = async (name: "ok" | "back") => {
    act(() => input.dispatch(name, "down", false));
    act(() => input.dispatch(name, "up", false));
    await settle();
  };
  const press = async (fid: string) => {
    act(() => void focus.focus(el(fid)!));
    await key("ok");
  };
  const focused = () => (focus.current && focus.current.isConnected ? focus.current.getAttribute("data-fid") : null);
  const tabs = () => Array.from(root!.querySelectorAll(".library-tabs .tab")).map((x) => x.textContent);
  const place = () => root!.querySelector(".folder-place")?.textContent ?? null;
  return { app, entry, asked, opened, left, focus, settle, el, key, press, focused, tabs, place };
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

describe("a mixed library", () => {
  it("has five tabs, its Library tab named for both kinds, and counts titles", async () => {
    const t = setup();
    await t.settle();
    expect(t.tabs()).toEqual(["Folders", "Recommended", "Movies and shows", "Collections", "Playlists"]);
    expect(document.querySelector(".chips-count")?.textContent).toBe("2 titles");
  });

  it("is the kind it was made as on a server that never says it is mixed", async () => {
    const t = setup({ library: { id: 1, name: "TV", kind: "shows", item_count: 5, scanning: false } as Library, tab: "folders" });
    await t.settle();
    expect(t.tabs()).toEqual(["Recommended", "Library", "Collections"]);
    expect(document.querySelector(".tab.shown")?.textContent).toBe("Library");
    expect(document.querySelector(".chips-count")?.textContent).toBe("2 shows");
    expect(t.asked).toEqual([]);
  });

  it("says how collections come to be, as a movie library does", async () => {
    const t = setup({ tab: "collections" });
    await t.settle();
    expect(root!.textContent).toContain("Movies of the same TMDB collection are grouped here");
  });
});

describe("a mixed library's folders", () => {
  it("lists the folders, then the titles, each opening its own page", async () => {
    const t = setup({ tab: "folders" });
    await t.settle();
    expect(Array.from(document.querySelectorAll(".grid-slot [data-f]")).map((x) => x.getAttribute("data-fid"))).toEqual(["folders/folder0", "folders/folder1", "folders/41", "folders/42"]);
    expect(t.focused()).toBe("folders/folder0");
    expect(t.place()).toBeNull();
    await t.press("folders/41");
    await t.press("folders/42");
    expect(t.opened.map((k) => (k as { id: number }).id)).toEqual([41, 42]);
  });

  it("opens a folder in the tab and goes up one at a time, to the folder left; at the top Back is the page's", async () => {
    const t = setup({ tab: "folders" });
    await t.settle();
    await t.press("folders/folder1");
    expect(t.place()).toBe("Nature");
    expect(t.focused()).toBe("folders/folder0");
    await t.press("folders/folder2");
    expect(t.place()).toBe("Nature / Mountains");
    expect(t.focused()).toBe("folders/43");
    await t.key("back");
    expect(t.place()).toBe("Nature");
    expect(t.focused()).toBe("folders/folder2");
    // The way up on the page does the same.
    await t.press("chip/up");
    expect(t.place()).toBeNull();
    expect(t.focused()).toBe("folders/folder1");
    expect(t.left).not.toHaveBeenCalled();
    await t.key("back");
    expect(t.left).toHaveBeenCalledTimes(1);
  });

  it("goes up from an empty folder, where the way up has focus", async () => {
    const t = setup({ tab: "folders" });
    await t.settle();
    await t.press("folders/folder1");
    await t.press("folders/folder0");
    expect(root!.textContent).toContain("Nothing here yet");
    expect(t.focused()).toBe("chip/up");
    await t.key("back");
    expect(t.focused()).toBe("folders/folder0");
  });

  it("comes back from a title to the folder it was in", async () => {
    const t = setup({ tab: "folders" });
    await t.settle();
    await t.press("folders/folder1");
    await t.press("folders/folder2");
    act(() => render(null, root!));
    const back = setup({ tab: "folders", entry: t.entry });
    await back.settle();
    expect(back.place()).toBe("Nature / Mountains");
    expect(back.focused()).toBe("folders/43");
    await back.key("back");
    expect(back.focused()).toBe("folders/folder2");
  });

  it("starts at the top again when the tab is chosen", async () => {
    const t = setup({ tab: "folders" });
    await t.settle();
    await t.press("folders/folder1");
    await t.press("tab/folders");
    expect(t.place()).toBeNull();
    expect(t.focused()).toBe("tab/folders");
    await t.key("back");
    expect(t.left).toHaveBeenCalledTimes(1);
  });

  it("stays where it is when the tab is chosen again at the top", async () => {
    const t = setup({ tab: "folders" });
    await t.settle();
    const cells = () => Array.from(document.querySelectorAll(".grid-slot [data-f]")).map((x) => x.getAttribute("data-fid"));
    const before = cells();
    await t.press("tab/folders");
    expect(cells()).toEqual(before);
    expect(t.focused()).toBe("tab/folders");
  });

  it("reads the folder again when the library changes", async () => {
    const t = setup({ tab: "folders" });
    await t.settle();
    await t.press("folders/folder1");
    const before = t.asked.length;
    act(() => void t.app.changes.value++);
    await t.settle();
    expect(t.asked.slice(before)).toEqual(["folder 1 0/Nature 0"]);
    expect(t.focused()).toBe("folders/folder0");
  });

  it("offers Retry for a folder that didn't come, with the way up", async () => {
    let down = true;
    const t = setup({ tab: "folders", folders: (key) => (key && down ? Promise.reject(new Error("no answer")) : Promise.resolve(TREE[key]!)) });
    await t.settle();
    await t.press("folders/folder1");
    expect(root!.textContent).toContain("Couldn't load this library");
    expect(document.querySelector("[data-focused]")?.textContent).toBe("Retry");
    expect(t.el("chip/up")).not.toBeNull();
    down = false;
    await t.key("ok");
    expect(t.focused()).toBe("folders/folder0");
  });

  it("puts Retry after the titles when a further page didn't come", async () => {
    const page = (from: number, n: number, more: boolean): FolderContents => ({ folders: [], items: Array.from({ length: n }, (_, i) => title(from + i, "movie")), parent: null, more });
    let down = true;
    const t = setup({ tab: "folders", folders: (_key, offset) => (!offset ? Promise.resolve(page(100, 7, true)) : down ? Promise.reject(new Error("no answer")) : Promise.resolve(page(200, 3, false))) });
    await t.settle();
    expect(t.el("folders/more")).not.toBeNull();
    down = false;
    await t.press("folders/more");
    expect(t.el("folders/more")).toBeNull();
    // Focus is on what came in its place.
    expect(t.focused()).toBe("folders/200");
    expect(document.querySelectorAll(".grid-slot").length).toBe(10);
  });
});

describe("a mixed library's playlists", () => {
  it("are those of the library, opening their own page", async () => {
    const list = [{ id: 7, title: "Rainy Sunday", kind: "video", item_count: 3, artwork: [] }] as unknown as Playlist[];
    const t = setup({ tab: "playlists", playlists: list });
    await t.settle();
    expect(t.asked).toEqual(["playlists 1"]);
    expect(t.focused()).toBe("playlist/7");
    await t.press("playlist/7");
    expect(t.opened).toEqual([{ name: "playlist", id: 7 }]);
    expect(t.el("new")).toBeNull();
  });

  it("comes back to a playlist far down the list", async () => {
    const list = Array.from({ length: 40 }, (_, i) => ({ id: 100 + i, title: `Playlist ${i}`, kind: "video", item_count: 3, artwork: [] })) as unknown as Playlist[];
    const t = setup({ tab: "playlists", playlists: list });
    await t.settle();
    act(() => void t.focus.focus(t.el("playlist/110")!));
    act(() => void t.focus.focus(t.el("playlist/125")!));
    await t.press("playlist/135");
    act(() => render(null, root!));
    const back = setup({ tab: "playlists", playlists: list, entry: t.entry });
    await back.settle();
    expect(back.focused()).toBe("playlist/135");
  });

  it("say how one comes to be there", async () => {
    const t = setup({ tab: "playlists" });
    await t.settle();
    expect(root!.textContent).toContain("No playlists yetAdd a movie or episode from this library to a playlist to see it here.");
    expect(t.focused()).toBe("tab/playlists");
  });
});

describe("a mixed library's collection", () => {
  const played = (opened: PageKey[]) => opened.map((k) => (k as { request: { itemId: number; queue?: unknown } }).request);

  it("plays its movies, a show first or not, and counts titles", async () => {
    const t = setup({ collection: [title(1, "show"), title(2, "movie"), title(3, "movie")] });
    await t.settle();
    expect(root!.textContent).toContain("3 titles");
    await t.press("play");
    expect(played(t.opened)).toEqual([{ itemId: 2, queue: { kind: "collection", id: 9 } }]);
  });

  it("never shuffles into a show while it has movies", async () => {
    const random = vi.spyOn(Math, "random");
    const t = setup({ collection: [title(1, "movie"), title(2, "show"), title(3, "movie")] });
    await t.settle();
    for (const r of [0, 0.4, 0.6, 0.99]) {
      random.mockReturnValue(r);
      await t.press("shuffle");
    }
    random.mockRestore();
    expect(played(t.opened).map((r) => r.itemId)).toEqual([1, 1, 3, 3]);
  });

  it("plays a show's next episode when it holds only shows", async () => {
    const t = setup({ collection: [title(4, "show"), title(5, "show")] });
    await t.settle();
    await t.press("play");
    expect(played(t.opened)).toEqual([{ itemId: 400 }]);
  });
});
