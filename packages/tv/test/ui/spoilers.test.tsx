import { render, type ComponentChild } from "preact";
import { act } from "preact/test-utils";
import { afterEach, describe, expect, it } from "vitest";
import type { ItemDetail, ItemKind, ItemSummary, MediaFile } from "../../src/api/types";
import { setLanguage } from "../../src/i18n";
import { UiContext, type Ui } from "../../src/ui/context";
import { Tile, tileModel, type TileKind } from "../../src/ui/kit/tile";
import { ItemMeta } from "../../src/ui/screens/item";

/** A title whose spoilers are hidden: the shh mark on a show's tiles, and "Spoilers hidden" beside the quality on its pages. */

const item = (kind: ItemKind, extra: Partial<ItemDetail> = {}): ItemDetail =>
  ({
    id: 7,
    library_id: 1,
    kind,
    title: "Northern Lights",
    sort_title: "Northern Lights",
    added_at: 0,
    user_state: { watched: false, position_ms: 0, play_count: 0 },
    original_title: null,
    tagline: null,
    genres: [],
    studio: null,
    content_rating: null,
    files: [],
    ...extra,
  }) as ItemDetail;

const UHD = { width: 3840, height: 2160, video_codec: "hevc", dynamic_range: "dolby_vision", bitrate: 1, size: 1 } as const;

const FILE = {
  id: 1,
  path: "a.mkv",
  size: 1,
  width: 3840,
  height: 2160,
  streams: [{ index: 0, kind: "video", codec: "hevc", width: 3840, height: 2160, default: true, forced: false }],
} as unknown as MediaFile;

let root: HTMLElement | null = null;

function show(node: ComponentChild): HTMLElement {
  root = document.createElement("div");
  const ui = {
    images: { url: (u: string) => u, ready: () => null, isMissing: () => false, is: () => false, load: () => () => undefined },
    claim: () => undefined,
    scale: 1,
    tier: "high",
  } as unknown as Ui;
  act(() => render(<UiContext.Provider value={ui}>{node}</UiContext.Provider>, root!));
  return root;
}

function tile(i: ItemSummary, kind: TileKind = "poster", badges = false): HTMLElement {
  return show(<Tile item={i} kind={kind} badges={badges} />);
}

afterEach(() => {
  if (root) act(() => render(null, root!));
  root = null;
  setLanguage("en");
});

describe("a show whose spoilers are hidden", () => {
  it("is marked on its tiles, and only a show is", () => {
    expect(tileModel(item("show", { spoilers_hidden: true }), "poster").spoilers).toBe(true);
    expect(tileModel(item("show"), "poster").spoilers).toBe(false);
    // Its seasons and episodes carry it too, and look it already; a movie hidden while new isn't marked.
    expect(tileModel(item("season", { spoilers_hidden: true }), "poster").spoilers).toBe(false);
    expect(tileModel(item("episode", { spoilers_hidden: true }), "episode").spoilers).toBe(false);
    expect(tileModel(item("movie", { spoilers_hidden: true }), "poster").spoilers).toBe(false);
  });

  it("has the shh mark after the quality badges, an icon alone in a badge, named for screen readers", () => {
    const root = tile(item("show", { spoilers_hidden: true, media: UHD }), "grid", true);
    const badges = [...root.querySelectorAll(".tile-badges > .tile-badge")];
    expect(badges.map((b) => b.textContent)).toEqual(["4K", "DV", ""]);
    const mark = badges[2]!;
    expect(mark.classList.contains("tile-spoilers")).toBe(true);
    expect(mark.getAttribute("aria-label")).toBe("Spoilers hidden");
    expect(mark.querySelectorAll("svg path")).toHaveLength(5);
    expect(root.querySelector("[data-f]")!.getAttribute("aria-label")).toBe("Northern Lights, Spoilers hidden");
  });

  it("has the mark on a tile without quality badges", () => {
    const root = tile(item("show", { spoilers_hidden: true, media: UHD }));
    expect([...root.querySelectorAll(".tile-badges > .tile-badge")].map((b) => b.className)).toEqual(["tile-badge tile-spoilers"]);
  });

  it("leaves other tiles as they were", () => {
    expect(tile(item("show")).querySelector(".tile-badges")).toBeNull();
    expect(tile(item("episode", { spoilers_hidden: true }), "episode").querySelector(".tile-spoilers")).toBeNull();
  });
});

describe("a page whose spoilers are hidden", () => {
  const meta = (i: ItemDetail, file: MediaFile | null = null) => show(<ItemMeta item={i} file={file} />);
  const tags = (root: HTMLElement) => [...root.querySelectorAll(".meta-badges > *")].map((b) => b.textContent);

  it("says so after a movie's or episode's quality badges, with the shh icon", () => {
    const root = meta(item("movie", { year: 2021, spoilers_hidden: true }), FILE);
    expect(tags(root)).toEqual(["4K", "Spoilers hidden"]);
    const badge = root.querySelector(".meta-badges > .spoilers-badge")!;
    expect(badge.classList.contains("page-badge")).toBe(true);
    expect(badge.querySelectorAll("svg path")).toHaveLength(5);
    expect(tags(meta(item("episode", { release_date: "2024-03-12", spoilers_hidden: true }), FILE))).toEqual(["4K", "Spoilers hidden"]);
  });

  it("says so where a show's or season's would be, as they have none", () => {
    const shown = meta(item("show", { child_count: 3, year: 2021, spoilers_hidden: true }));
    expect(tags(shown)).toEqual(["Spoilers hidden"]);
    expect(shown.querySelector(".meta-line")!.textContent).toBe("3 seasons · 2021·Spoilers hidden");
    expect(tags(meta(item("season", { leaf_count: 8, spoilers_hidden: true })))).toEqual(["Spoilers hidden"]);
  });

  it("says nothing of it otherwise", () => {
    expect(tags(meta(item("movie", { year: 2021 }), FILE))).toEqual(["4K"]);
    expect(meta(item("show", { child_count: 3 })).querySelector(".meta-badges")).toBeNull();
  });

  it("says it in the language shown", () => {
    setLanguage("fr");
    expect(tags(meta(item("show", { spoilers_hidden: true })))).toEqual(["Spoilers masqués"]);
    setLanguage("zh-TW");
    expect(tags(meta(item("show", { spoilers_hidden: true })))).toEqual(["已隱藏劇透"]);
  });
});
