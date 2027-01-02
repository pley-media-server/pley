import { render } from "preact";
import { act } from "preact/test-utils";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Hub, ItemSummary, Library, User } from "../../src/api/types";
import type { Platform } from "../../src/platform";
import { AppState } from "../../src/state";
import { UiContext, type Ui } from "../../src/ui/context";
import { FocusManager } from "../../src/ui/focus";
import { ImageLoader } from "../../src/ui/images";
import { Input } from "../../src/ui/input";
import { AppContext } from "../../src/ui/screens/common";
import { HomeScreen } from "../../src/ui/screens/home";
import type { Entry } from "../../src/ui/shell/navigator";

const film = (id: number) =>
  ({
    id,
    library_id: 1,
    kind: "movie",
    title: `Film ${id}`,
    added_at: id,
    backdrop_url: `/api/items/${id}/images/backdrop?v=1`,
    user_state: { watched: false, position_ms: 0, play_count: 0 },
  }) as unknown as ItemSummary;

/** Home with `count` new films, its pictures loaded by the app's own loader. */
function home(count: number) {
  const root = document.createElement("div");
  document.body.appendChild(root);
  const kept = new Map<string, string>();
  const storage = {
    get: (k: string) => kept.get(k) ?? null,
    set: (k: string, v: string) => void kept.set(k, v),
    remove: (k: string) => void kept.delete(k),
  };
  const platform = { name: "tizen", clientId: "test", storage } as unknown as Platform;
  const app = new AppState(platform, () => Promise.reject(new Error("no network")));
  const items = Array.from({ length: count }, (_, i) => film(i + 1));
  const hubs = [{ key: "recently_added:1", title: "Recently Added", library_id: 1, items } as Hub];
  const api = {
    server: "http://pley.test",
    url: (p: string) => p,
    send: () => Promise.resolve({ body: new Blob(["x"]) }),
    item: () => Promise.reject(new Error("no details")),
  };
  (app.api as { value: unknown }).value = api;
  app.server.value = api.server;
  app.me.value = { id: 1 } as User;
  app.libraries.value = [{ id: 1, name: "Movies", kind: "movies" } as Library];
  app.home.value = hubs;
  app.loadHome = () => Promise.resolve();
  app.caps = () => Promise.resolve({}) as never;
  const focus = new FocusManager();
  focus.setPage(root);
  const input = new Input(focus);
  const ui = {
    focus,
    input,
    nav: { open: () => undefined, pop: () => true },
    api,
    images: new ImageLoader(api as never),
    toast: () => undefined,
    claim: () => undefined,
    toRail: () => false,
    scale: 1,
    tier: "high",
    reducedMotion: false,
  } as unknown as Ui;
  const entry = { key: { name: "home" }, id: 1, memory: null, state: {} } as unknown as Entry;
  const draw = (shown: boolean) =>
    act(() =>
      render(
        <AppContext.Provider value={app}>
          <UiContext.Provider value={ui}>{shown ? <HomeScreen entry={entry} /> : null}</UiContext.Provider>
        </AppContext.Provider>,
        root,
      ),
    );
  /** The banner's titles over `seconds`, each once as it comes. */
  const turns = async (seconds: number) => {
    const seen: string[] = [];
    for (let i = 0; i < seconds; i++) {
      await act(async () => {
        await vi.advanceTimersByTimeAsync(1000);
      });
      const title = root.querySelector(".hero-title .t-hero")?.textContent ?? "";
      if (seen[seen.length - 1] !== title) seen.push(title);
    }
    return seen;
  };
  return { draw, turns };
}

describe("Home's banner", () => {
  const before = URL.createObjectURL;
  beforeEach(() => {
    vi.useFakeTimers();
    URL.createObjectURL = () => "blob:x";
    (HTMLImageElement.prototype as { decode?: () => Promise<void> }).decode = () => Promise.resolve();
  });
  afterEach(() => {
    vi.useRealTimers();
    URL.createObjectURL = before;
    document.body.innerHTML = "";
  });

  it("goes on turning after a round, its pictures loaded already", async () => {
    const { draw, turns } = home(2);
    draw(true);
    expect(await turns(40)).toEqual(["Film 1", "Film 2", "Film 1", "Film 2", "Film 1"]);
    draw(false);
  });

  it("turns again when Home is come back to", async () => {
    const { draw, turns } = home(3);
    draw(true);
    await turns(5);
    draw(false);
    draw(true);
    expect((await turns(25)).length).toBe(3);
    draw(false);
  });
});
