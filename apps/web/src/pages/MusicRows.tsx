import { useState } from "react";
import { Link } from "react-router";
import { useTranslation } from "react-i18next";
import { Play, Shuffle } from "lucide-react";
import { markGlyph } from "pley-placeholder";
import type { Hub, ItemSummary } from "@/api/types";
import { Artwork } from "@/components/Artwork";
import { ArrowButton, hubLink } from "@/components/HubRow";
import { useListMenu } from "@/components/lists/ListMenu";
import { Button } from "@/components/ui";
import { cn } from "@/lib/cn";
import { formatMonth } from "@/lib/format";
import { posterCandidates } from "@/lib/images";
import { itemUrl } from "@/lib/urls";
import { usePlayItem } from "@/lib/usePlayItem";

/** How many albums and artists Jump Back In shows; See all has the rest. */
const JUMP_BACK_COUNT = 8;

/** Jump Back In: what was last played, as small tiles that leave room for the rows below. */
export function JumpBackIn({ hub }: { hub: Hub }) {
  const { t } = useTranslation("components");
  const link = hubLink(hub);
  return (
    <section className="px-4 sm:px-8">
      <div className="mb-3 flex items-center justify-between gap-4">
        <h2 className="truncate text-lg font-semibold tracking-tight">{hub.title}</h2>
        {link ? (
          <Link to={link} className="shrink-0 text-xs font-medium text-muted transition-colors hover:text-accent">
            {t("hubRow.seeAll")}
          </Link>
        ) : null}
      </div>
      <ul className="grid grid-cols-2 gap-2 sm:gap-3 lg:grid-cols-4">
        {hub.items.slice(0, JUMP_BACK_COUNT).map((item) => (
          <JumpBackTile key={item.id} item={item} />
        ))}
      </ul>
    </section>
  );
}

function JumpBackTile({ item }: { item: ItemSummary }) {
  const { t } = useTranslation(["item", "components", "common"]);
  const play = usePlayItem();
  const lists = useListMenu();
  const artist = item.kind === "artist";
  return (
    <li
      className="group/tile relative flex min-w-0 items-center rounded-md bg-surface-2 ring-1 ring-fg/5 transition-colors hover:bg-surface-3"
      onContextMenu={
        lists
          ? (e) => {
              e.preventDefault();
              lists.openMenu(item, e.clientX, e.clientY, {});
            }
          : undefined
      }
    >
      <Link
        to={itemUrl(item.id)}
        className="flex min-w-0 flex-1 items-center gap-3 rounded-md pr-3 outline-none focus-visible:ring-2 focus-visible:ring-accent"
      >
        <span className={cn("size-14 shrink-0 overflow-hidden sm:size-16", artist ? "rounded-full p-1" : "rounded-l-md")}>
          <Artwork
            candidates={posterCandidates(item)}
            width={64}
            alt=""
            title={item.title}
            mark={markGlyph(item.kind)}
            className={cn("aspect-square w-full", artist && "overflow-hidden rounded-full")}
          />
        </span>
        <span className="min-w-0">
          <span className="block truncate text-sm font-medium text-fg" title={item.title}>
            {item.title}
          </span>
          <span className="block truncate text-xs text-muted">{artist ? t("music.artist") : item.parent_title}</span>
        </span>
      </Link>
      <button
        type="button"
        aria-label={t("components:cards.playTitle", { title: item.title })}
        title={t("common:actions.play")}
        onClick={() => void play(item)}
        className="absolute right-3 hidden size-10 items-center justify-center rounded-full bg-accent text-accent-fg opacity-0 shadow-lg shadow-shade/50 transition-opacity hover:bg-accent-hover focus-visible:opacity-100 group-hover/tile:opacity-100 sm:flex"
      >
        <Play className="ml-0.5 size-4 fill-current" />
      </button>
    </li>
  );
}

/** Rediscover: an album played a lot, then not for months, one at a time. */
export function Rediscover({ hub }: { hub: Hub }) {
  const { t } = useTranslation(["pages", "item", "common"]);
  const play = usePlayItem();
  const [chosen, setChosen] = useState(0);
  // The row may come back shorter, when one of its albums was played.
  const at = Math.min(chosen, hub.items.length - 1);
  const album = hub.items[at];
  if (!album) return null;
  const last = album.user_state.last_played_at;
  return (
    <section className="px-4 sm:px-8" aria-label={hub.title}>
      <div className="flex items-center gap-4 rounded-xl border border-border bg-surface p-4 sm:gap-6 sm:p-5">
        <Link to={itemUrl(album.id)} tabIndex={-1} aria-hidden className="w-24 shrink-0 overflow-hidden rounded-md sm:w-40">
          <Artwork
            candidates={posterCandidates(album)}
            width={160}
            alt=""
            title={album.title}
            mark={markGlyph(album.kind)}
            className="aspect-square w-full"
          />
        </Link>
        <div className="min-w-0 flex-1">
          <div className="flex items-center justify-between gap-3">
            <h2 className="truncate text-sm font-medium text-accent">{hub.title}</h2>
            {hub.items.length > 1 ? (
              <div className="flex shrink-0">
                <ArrowButton side="left" enabled={at > 0} onClick={() => setChosen(at - 1)} />
                <ArrowButton side="right" enabled={at < hub.items.length - 1} onClick={() => setChosen(at + 1)} />
              </div>
            ) : null}
          </div>
          <div aria-live="polite">
            <Link
              to={itemUrl(album.id)}
              className="block truncate text-xl font-bold tracking-tight transition-colors hover:text-accent sm:text-3xl"
              title={album.title}
            >
              {album.title}
            </Link>
            <div className="truncate text-sm text-muted">{album.parent_title}</div>
            {last ? (
              <p className="mt-1 text-sm text-muted">
                {t("library.rediscover", { count: album.user_state.play_count, month: formatMonth(last) })}
              </p>
            ) : null}
          </div>
          <div className="mt-3 flex flex-wrap gap-2 sm:mt-4">
            <Button variant="primary" icon={<Play className="size-4 fill-current" />} onClick={() => void play(album)}>
              {t("common:actions.play")}
            </Button>
            <Button icon={<Shuffle className="size-4" />} onClick={() => void play(album, { shuffle: true })}>
              {t("item:shuffle")}
            </Button>
          </div>
        </div>
      </div>
    </section>
  );
}
