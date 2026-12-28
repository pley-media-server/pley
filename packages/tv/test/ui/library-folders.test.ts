import { describe, expect, it } from "vitest";
import type { Collection, FolderContents, ItemSummary, LibraryFolder, LibraryKind } from "../../src/api/types";
import { t } from "../../src/i18n";
import { collectionCount, openingTab, tabLabel } from "../../src/ui/screens/library";
import { categoryOf, countLabel, libraryIcon, tabsFor } from "../../src/ui/screens/library-data";
import { folderPlace, FolderReader, folderSize, levelsAbove, newLevel, type FolderLevel } from "../../src/ui/screens/library-folders";
import type { LibraryTab } from "../../src/ui/shell/navigator";
import fixture from "../fixtures/library.json";

type LibraryCase = { kind: LibraryKind; mixed?: boolean };

/** `before`: how many titles came on the pages before it. */
const contents = (folders: LibraryFolder[], items: number, more = false, before = 0): FolderContents => ({
  folders,
  items: Array.from({ length: items }, (_, i) => ({ id: before + i + 1 }) as ItemSummary),
  parent: null,
  more,
});
/** A case's pages: each holds new folders and titles, after the last `again` of what came before it. */
function pagesOf(answers: { folders: number; items: number; again?: number; more: boolean }[]): FolderContents[] {
  const all = contents([], 0);
  return answers.map((a) => {
    const items = all.items.length - Math.min(a.again ?? 0, all.items.length);
    const folders = all.folders.length - Math.max((a.again ?? 0) - all.items.length, 0);
    all.folders = someFolders(folders + a.folders);
    all.items = contents([], items + a.items).items;
    return { ...all, folders: all.folders.slice(folders), items: all.items.slice(items), more: a.more };
  });
}
const someFolders = (n: number): LibraryFolder[] => Array.from({ length: n }, (_, i) => ({ name: `Folder ${i}`, key: `0/Folder ${i}` }));

describe("a library's category, words and tabs", () => {
  for (const c of fixture.libraries) {
    it(`${c.kind}, mixed ${c.mixed}`, () => {
      const library = c as LibraryCase;
      const category = categoryOf(library);
      expect(category).toBe(c.category);
      expect(libraryIcon(library)).toBe(c.icon);
      expect(tabsFor(category)).toEqual(c.tabs);
      expect(tabLabel("library", category)).toBe(t(`browse.library.tabs.${c.library_words as "library"}`));
      expect(countLabel(12, category)).toBe(t(`format.counts.${c.titles as "titles"}`, { count: 12 }));
      if (c.collection) expect(collectionCount({ item_count: 3 } as Collection, category)).toBe(t(`format.counts.${c.collection as "titles"}`, { count: 3 }));
    });
  }

  for (const c of fixture.opening) {
    it(`opens on ${c.opens}: ${c.kind}, mixed ${c.mixed}, shown ${c.shown}, asked ${c.asked}, kept ${c.kept}`, () => {
      const tab = (v: string | null) => (v ?? undefined) as LibraryTab | undefined;
      expect(openingTab(tabsFor(categoryOf(c as LibraryCase)), tab(c.shown), tab(c.asked), tab(c.kept) ?? null)).toBe(c.opens);
    });
  }
});

describe("a folder's pages", () => {
  for (const c of fixture.pages) {
    it(c.name, async () => {
      const asked: number[] = [];
      const pages = pagesOf(c.answers);
      const level = newLevel(null);
      const reader = new FolderReader(
        level,
        (_folder, offset) => {
          asked.push(offset);
          return Promise.resolve(pages[asked.length - 1]!);
        },
        // Focus at the end of what there is, as after each page.
        () => reader.near(folderSize(level.contents)),
      );
      await reader.start();
      for (let i = 0; i < 20; i++) await Promise.resolve();
      expect(asked).toEqual(c.asked);
      const got = level.contents!;
      expect([got.folders.length, got.items.length, got.more]).toEqual([c.folders, c.items, c.more]);
      expect([new Set(got.folders.map((f) => f.key)).size, new Set(got.items.map((i) => i.id)).size]).toEqual([c.folders, c.items]);
    });
  }

  it("asks for the next page only as focus comes near the end, and once", async () => {
    const asked: number[] = [];
    const level = newLevel(null);
    const reader = new FolderReader(level, (_folder, offset) => (asked.push(offset), Promise.resolve(contents([], 200, true))), () => undefined);
    await reader.start();
    reader.near(0);
    reader.near(100);
    expect(asked).toEqual([0]);
    reader.near(150);
    reader.near(151);
    expect(asked).toEqual([0, 200]);
  });

  it("reads again as far as it was read, what shows staying meanwhile, or when no answer comes", async () => {
    const asked: number[] = [];
    let down = false;
    const level: FolderLevel = { ...newLevel(null), contents: contents([], 230) };
    const before = level.contents;
    const reader = new FolderReader(
      level,
      (_folder, offset) => {
        asked.push(offset);
        return down ? Promise.reject(new Error("no answer")) : Promise.resolve(contents([], offset ? 31 : 200, !offset, offset));
      },
      () => undefined,
    );
    down = true;
    await reader.start();
    expect(level.contents).toBe(before);
    expect(reader.error).toBeNull();
    down = false;
    const reading = reader.start();
    expect(level.contents).toBe(before);
    await reading;
    expect(asked).toEqual([0, 0, 200]);
    expect(folderSize(level.contents)).toBe(231);
  });

  it("asks again for the page that failed, and not until Retry", async () => {
    const asked: number[] = [];
    let down = false;
    const level = newLevel(null);
    const reader = new FolderReader(
      level,
      (_folder, offset) => {
        asked.push(offset);
        return down ? Promise.reject(new Error("no answer")) : Promise.resolve(contents([], offset ? 30 : 200, !offset, offset));
      },
      () => undefined,
    );
    await reader.start();
    down = true;
    reader.near(199);
    for (let i = 0; i < 5; i++) await Promise.resolve();
    expect(reader.error).not.toBeNull();
    reader.near(199);
    expect(asked).toEqual([0, 200]);
    down = false;
    await reader.retry();
    expect(reader.error).toBeNull();
    expect(asked).toEqual([0, 200, 200]);
    expect(folderSize(level.contents)).toBe(230);
  });

  it("drops what comes after it stopped", async () => {
    const level = newLevel(null);
    const reader = new FolderReader(level, () => Promise.resolve(contents([], 3)), () => undefined);
    const reading = reader.start();
    reader.stop();
    await reading;
    expect(level.contents).toBeNull();
  });
});

describe("a folder's place, and Back from it", () => {
  for (const c of fixture.places) {
    it(c.name, () => {
      const tree = c.tree as unknown as Record<string, LibraryFolder[]>;
      const read = (folder: LibraryFolder | null): FolderLevel => ({ ...newLevel(folder), contents: contents(tree[folder?.key ?? ""]!, 0) });
      let levels = [read(null)];
      for (const s of c.steps) {
        const at = levels[levels.length - 1]!;
        if (s.open !== undefined) {
          levels = levels.concat([read(at.contents!.folders.filter((f) => f.key === s.open)[0]!)]);
        } else {
          const above = levelsAbove(levels);
          expect(above !== null).toBe(s.taken);
          levels = above ?? levels;
        }
        const now = levels[levels.length - 1]!;
        expect([now.folder?.key ?? "", folderPlace(now.folder), now.index]).toEqual([s.folder, s.place, s.lands]);
      }
    });
  }
});
