import { render } from "preact";
import { act } from "preact/test-utils";
import { afterEach, describe, expect, it } from "vitest";
import type { ItemDetail, User } from "../../src/api/types";
import type { KeyValue } from "../../src/auth/tokens";
import type { Platform } from "../../src/platform";
import { AppState } from "../../src/state";
import { UiContext, type Ui } from "../../src/ui/context";
import { FocusManager } from "../../src/ui/focus";
import { Input } from "../../src/ui/input";
import { AppContext } from "../../src/ui/screens/common";
import { ItemScreen } from "../../src/ui/screens/item";
import type { Entry } from "../../src/ui/shell/navigator";

/** A title's tagline on its page: over the summary, and in Full summary. */

let detach: (() => void) | null = null;
let root: HTMLElement | null = null;

function memoryStore(): KeyValue {
  const kept = new Map<string, string>();
  return { get: (k) => kept.get(k) ?? null, set: (k, v) => void kept.set(k, v), remove: (k) => void kept.delete(k) };
}

async function page(said: Partial<ItemDetail>) {
  const item = { id: 5, kind: "movie", title: "Glasshouse", sort_title: "Glasshouse", images: {}, files: [], genres: [], user_state: { watched: false, position_ms: 0 }, ...said } as unknown as ItemDetail;
  root = document.createElement("div");
  document.body.appendChild(root);
  const platform = { name: "tizen", clientId: "test", storage: memoryStore() } as unknown as Platform;
  const app = new AppState(platform, () => Promise.reject(new Error("no network in tests")));
  app.caps = () => new Promise(() => undefined);
  const api = {
    server: "http://pley.test",
    item: () => Promise.resolve(item),
    related: () => Promise.resolve({ items: [] }),
    itemCollections: () => Promise.resolve({ collections: [] }),
    itemRequest: () => Promise.resolve(null),
    prefetch: () => Promise.resolve(),
  };
  (app.api as { value: unknown }).value = api;
  app.me.value = { id: 1 } as User;
  const focus = new FocusManager();
  focus.setPage(root);
  const input = new Input(focus);
  detach = input.attach(document);
  const ui = {
    focus,
    input,
    nav: { open: () => undefined, pop: () => true, replace: () => undefined },
    api,
    images: { url: (u: string) => u, ready: () => null, isMissing: () => false, is: () => false, load: () => () => undefined },
    toast: () => undefined,
    claim: () => undefined,
    toRail: () => false,
    scale: 1,
    tier: "high",
    reducedMotion: true,
  } as unknown as Ui;
  const entry: Entry = { key: { name: "item", id: 5 }, id: 1, memory: null, state: {} };
  const settle = () =>
    act(async () => {
      for (let i = 0; i < 12; i++) await Promise.resolve();
    });
  act(() =>
    render(
      <AppContext.Provider value={app}>
        <UiContext.Provider value={ui}>
          <ItemScreen entry={entry} id={5} />
        </UiContext.Provider>
      </AppContext.Provider>,
      root!,
    ),
  );
  await settle();
  const more = async () => {
    act(() => void focus.focus(root!.querySelector<HTMLElement>('[data-fid="more"]')!));
    act(() => input.dispatch("ok", "down", false));
    act(() => input.dispatch("ok", "up", false));
    await settle();
    return document.body.textContent ?? "";
  };
  return { more };
}

afterEach(() => {
  detach?.();
  detach = null;
  if (root) act(() => render(null, root!));
  root?.remove();
  root = null;
});

describe("a title's tagline", () => {
  it("is over the summary, on a page that starts higher, and More offers both", async () => {
    const { more } = await page({ tagline: "Look twice.", summary: "Short." });
    const tagline = root!.querySelector(".hero-tagline");
    expect(tagline?.textContent).toBe("Look twice.");
    expect(tagline?.nextElementSibling?.textContent).toBe("Short.");
    expect(root!.querySelector(".item-hero")?.classList.contains("risen")).toBe(true);
    expect(await more()).toContain("Full summary");
  });

  it("leaves the page as it was without one", async () => {
    const { more } = await page({ tagline: null, summary: "Short." });
    expect(root!.querySelector(".hero-tagline")).toBeNull();
    expect(root!.querySelector(".item-hero")?.classList.contains("risen")).toBe(false);
    expect(await more()).not.toContain("Full summary");
  });
});
