import { render } from "preact";
import { act } from "preact/test-utils";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ItemSummary } from "../../src/api/types";
import { UiContext, type Ui } from "../../src/ui/context";
import { forgetFailedLogos, logoAddress, logoArrival, logoAskWidth, logoBox, TitleLogo } from "../../src/ui/kit/title-logo";
import logos from "../fixtures/title-logo.json";

// The native app runs the same cases (TitleLogoTests).
describe("a title logo's rules", () => {
  for (const c of logos.box) {
    it(`sizes it: ${c.name}`, () => {
      const [maxW, maxH] = c.max as [number, number];
      const box = logoBox(c.aspect, maxW, maxH);
      expect([box.w, box.h]).toEqual(c.out);
      expect(logoAskWidth(c.aspect, maxW, maxH)).toBe(c.ask);
    });
  }
  for (const c of logos.address) {
    it(`asks for it: ${c.name}`, () => {
      expect(logoAddress(c.logo_url, c.px, c.dark)).toBe(c.out);
    });
  }
  for (const c of logos.arrival) {
    it(`brings it in: ${c.name}`, () => {
      const a = logoArrival(c.cached, c.ms, c.reduced);
      expect({ fade_ms: a.fadeMs, from_text: a.fromText }).toEqual(c.out);
    });
  }
});

type Done = (objectUrl: string | null) => void;

/** TitleLogo in a UI whose pictures load when the test says: `ready` ones are in memory already. */
function show(item: Partial<ItemSummary>, opts: { ready?: string[]; dark?: boolean; onSwap?: () => void } = {}) {
  const asked: { url: string; done: Done }[] = [];
  const ui = {
    api: { url: (p: string) => p },
    images: {
      cap: 1920,
      ready: (u: string) => ((opts.ready ?? []).indexOf(u) >= 0 ? `blob:${u}` : null),
      isMissing: () => false,
      load: (url: string, done: Done) => {
        asked.push({ url, done });
        return () => undefined;
      },
    },
    scale: 2,
    tier: "high",
    reducedMotion: false,
  } as unknown as Ui;
  const root = document.createElement("div");
  const draw = (it: Partial<ItemSummary>) =>
    act(() =>
      render(
        <UiContext.Provider value={ui}>
          <TitleLogo item={it} title="The Lantern House" textClass="t-hero" box={{ w: 464, h: 72 }} dark={opts.dark ?? true} onSwap={opts.onSwap} />
        </UiContext.Provider>,
        root,
      ),
    );
  draw(item);
  return { root, asked, draw };
}

const text = (root: HTMLElement) => root.querySelector(".title-logo-text");
const logo = (root: HTMLElement) => root.querySelector<HTMLImageElement>("img.title-logo-img");

describe("a title's logo", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    forgetFailedLogos();
    (HTMLImageElement.prototype as { decode?: () => Promise<void> }).decode = () => Promise.resolve();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("is the title's text without one", () => {
    const { root, asked } = show({});
    expect(text(root)?.textContent).toBe("The Lantern House");
    expect(text(root)?.classList.contains("behind")).toBe(false);
    expect(asked).toEqual([]);
  });

  it("asks for it at its drawn width, twice over, on the theme's tone", () => {
    const { asked } = show({ logo_url: "/api/items/5/images/logo?v=2", logo_aspect: 3.2 }, { dark: false });
    expect(asked.map((a) => a.url)).toEqual(["/api/items/5/images/logo?v=2&w=480&on=light"]);
  });

  it("keeps its slot empty while it loads, then fades it in", async () => {
    const { root, asked } = show({ logo_url: "/api/items/5/images/logo?v=2", logo_aspect: 8 });
    expect(root.querySelector<HTMLElement>(".title-logo")?.style.height).toBe("46px");
    expect(text(root)?.classList.contains("behind")).toBe(true);
    await act(async () => {
      asked[0]!.done("blob:logo");
      await Promise.resolve();
    });
    const img = logo(root)!;
    expect(img.getAttribute("src")).toBe("blob:logo");
    expect(img.style.width).toBe("366px");
    expect(img.classList.contains("title-logo-in")).toBe(true);
    expect(img.getAttribute("alt")).toBe("");
    // The name stays under it, for screen readers.
    expect(text(root)?.textContent).toBe("The Lantern House");
    expect(text(root)?.classList.contains("title-logo-out")).toBe(false);
  });

  it("shows the text after 400 ms, then cross-fades to a logo that comes later", async () => {
    const { root, asked } = show({ logo_url: "/api/items/5/images/logo?v=2", logo_aspect: 3 });
    act(() => void vi.advanceTimersByTime(400));
    expect(text(root)?.classList.contains("behind")).toBe(false);
    expect(logo(root)).toBeNull();
    // The slot stays, with the name at its foot, so nothing below moves.
    const slot = text(root)?.parentElement;
    expect(slot?.classList.contains("title-logo-late")).toBe(true);
    expect(slot?.style.minHeight).toBe("72px");
    await act(async () => {
      asked[0]!.done("blob:logo");
      await Promise.resolve();
    });
    expect(logo(root)).not.toBeNull();
    expect(text(root)?.classList.contains("title-logo-out")).toBe(true);
  });

  it("says when the name and the logo swap, for the page to be measured again", async () => {
    const onSwap = vi.fn();
    const { asked } = show({ logo_url: "/api/items/5/images/logo?v=2", logo_aspect: 3 }, { onSwap });
    onSwap.mockClear();
    act(() => void vi.advanceTimersByTime(400));
    expect(onSwap).toHaveBeenCalledTimes(1);
    await act(async () => {
      asked[0]!.done(null);
      await Promise.resolve();
    });
    expect(onSwap).toHaveBeenCalledTimes(2);
  });

  it("draws one in memory at once", () => {
    const url = "/api/items/5/images/logo?v=2&w=480&on=dark";
    const { root } = show({ logo_url: "/api/items/5/images/logo?v=2", logo_aspect: 3.2 }, { ready: [url] });
    expect(logo(root)?.getAttribute("src")).toBe(`blob:${url}`);
    expect(logo(root)?.classList.contains("title-logo-in")).toBe(false);
  });

  it("shows the text at once for one that fails, and doesn't ask again", async () => {
    const item = { logo_url: "/api/items/5/images/logo?v=2", logo_aspect: 3 };
    const first = show(item);
    await act(async () => {
      first.asked[0]!.done(null);
      await Promise.resolve();
    });
    expect(text(first.root)?.classList.contains("behind")).toBe(false);
    const again = show(item);
    expect(text(again.root)?.classList.contains("behind")).toBe(false);
    expect(again.asked).toEqual([]);
  });

  it("never shows the last title's logo with the next title", async () => {
    const { root, asked, draw } = show({ logo_url: "/api/items/5/images/logo?v=2", logo_aspect: 3 });
    await act(async () => {
      asked[0]!.done("blob:five");
      await Promise.resolve();
    });
    expect(logo(root)).not.toBeNull();
    draw({ logo_url: "/api/items/6/images/logo?v=1", logo_aspect: 3 });
    expect(logo(root)).toBeNull();
    expect(text(root)?.classList.contains("behind")).toBe(true);
  });
});
