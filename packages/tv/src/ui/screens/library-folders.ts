import type { FolderContents, LibraryFolder } from "../../api/types";
import { Cancel } from "../../net/transport";

/**
 * A folder of a mixed library as the Folders tab shows it. The tab keeps the
 * folders opened on the way to the one that shows, the library's top first:
 * `packages/tv/test/fixtures/library.json` pins how a folder's pages add up,
 * where Back goes and what names the place, for both Samsung apps.
 */
export interface FolderLevel {
  /** The folder opened; `null` at the library's top. */
  folder: LibraryFolder | null;
  /** What is read of it; `null` before the first answer. */
  contents: FolderContents | null;
  /** The cell focused last: the folders' come first, then the titles'. */
  index: number;
}

export function newLevel(folder: LibraryFolder | null): FolderLevel {
  return { folder, contents: null, index: 0 };
}

/**
 * Where a folder is, for people: "Nature / Mountains". A library of several
 * folders lists them at its top, and their keys have no path in them: the
 * folder's own name says it.
 */
export function folderPlace(folder: LibraryFolder | null): string {
  return folder ? folder.key.split("/").slice(1).join(" / ") || folder.name : "";
}

/** The levels a folder up, on the folder left; `null` at the top, which has none above. */
export function levelsAbove(levels: FolderLevel[]): FolderLevel[] | null {
  const left = levels[levels.length - 1];
  const to = levels[levels.length - 2];
  if (!left || !to) return null;
  const at = (to.contents?.folders ?? []).map((f) => f.key).indexOf(left.folder?.key ?? "");
  return levels.slice(0, -2).concat([at < 0 ? to : { ...to, index: at }]);
}

/** How many folders and titles have come: where the next page starts. */
export function folderSize(c: FolderContents | null): number {
  return c ? c.folders.length + c.items.length : 0;
}

/**
 * `page` after what came before it. The server's list may have shifted between the two: what is
 * here already isn't added again, and a page with nothing new is the last, whatever it says.
 */
export function withPage(before: FolderContents | null, page: FolderContents): FolderContents {
  const folders = before?.folders ?? [];
  const items = before?.items ?? [];
  const keys = new Set(folders.map((f) => f.key));
  const ids = new Set(items.map((i) => i.id));
  const newFolders = page.folders.filter((f) => !keys.has(f.key));
  const newItems = page.items.filter((i) => !ids.has(i.id));
  return {
    folders: folders.concat(newFolders),
    items: items.concat(newItems),
    parent: page.parent,
    more: page.more && newFolders.length + newItems.length > 0,
  };
}

/** The next page is asked for this many cells before the end: ten rows of posters. */
const AHEAD = 70;

type Ask = (folder: string, offset: number, cancel: Cancel) => Promise<FolderContents>;

/** Reads a folder's pages: the first at once, the others as focus comes near the end of what is there. */
export class FolderReader {
  /** Why the page asked for last didn't come. */
  error: unknown = null;
  private reading = false;
  private cancel = new Cancel();
  private readonly level: FolderLevel;
  private readonly ask: Ask;
  private readonly onChange: () => void;

  constructor(level: FolderLevel, ask: Ask, onChange: () => void) {
    this.level = level;
    this.ask = ask;
    this.onChange = onChange;
  }

  /** The folder again from its start, as far as it was read before: what shows stays until all of that is here. */
  start(): Promise<void> {
    this.stop();
    return this.read(null, folderSize(this.level.contents));
  }

  /** Focus is on the cell at `index`: the next page, when the end is near. */
  near(index: number): void {
    const c = this.level.contents;
    if (c?.more && !this.reading && !this.error && index + AHEAD >= folderSize(c)) void this.read(c, folderSize(c) + 1);
  }

  /** The page that failed, again. */
  retry(): Promise<void> {
    const c = this.level.contents;
    this.error = null;
    this.onChange();
    return this.read(c, folderSize(c) + 1);
  }

  stop(): void {
    this.cancel.cancel();
    this.reading = false;
  }

  /** The pages after `read`, until `want` cells are there or the folder ends. */
  private async read(read: FolderContents | null, want: number): Promise<void> {
    const cancel = (this.cancel = new Cancel());
    const again = !read && !!this.level.contents;
    this.reading = true;
    try {
      do {
        const page = await this.ask(this.level.folder?.key ?? "", folderSize(read), cancel);
        if (cancel.cancelled) return;
        read = withPage(read, page);
      } while (read.more && folderSize(read) < want);
      this.level.contents = read;
      this.error = null;
    } catch (e) {
      if (cancel.cancelled) return;
      // Read again without an answer: what shows is still what there is to show.
      if (!again) this.error = e;
    }
    this.reading = false;
    this.onChange();
  }
}
