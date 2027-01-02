import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { ListPlus, Plus } from "lucide-react";
import { errorMessage } from "@/api/client";
import type { Playlist, usePlaylists } from "@/api/lists";
import { CardSkeleton } from "@/components/cards";
import { PlaylistArt } from "@/components/lists/PlaylistArt";
import { Button, EmptyState } from "@/components/ui";
import { t as translate } from "@/i18n";
import { formatDuration } from "@/lib/format";
import { useElementWidth } from "@/lib/hooks";
import { playlistUrl } from "@/lib/urls";

const CARD_WIDTH = 180;

export function playlistMeta(p: Pick<Playlist, "item_count" | "duration_ms">): string {
  return [translate("counts.items", { ns: "item", count: p.item_count }), formatDuration(p.duration_ms)].filter(Boolean).join(" · ");
}

/** Playlists as cards: those of `list`, as `query` loads them. */
export function PlaylistGrid({
  query,
  list,
  emptyHint,
  onCreate,
}: {
  query: Pick<ReturnType<typeof usePlaylists>, "isPending" | "isError" | "error" | "refetch">;
  list: Playlist[];
  emptyHint: string;
  onCreate: () => void;
}) {
  const { t } = useTranslation(["item", "common"]);
  const [ref, width] = useElementWidth<HTMLDivElement>();
  const gap = width > 0 && width < 640 ? 12 : 18;
  const cols = width > 0 ? Math.max(2, Math.floor((width + gap) / (CARD_WIDTH + gap))) : 6;
  const colWidth = width > 0 ? (width - gap * (cols - 1)) / cols : CARD_WIDTH;

  return (
    <div ref={ref}>
      {query.isPending ? (
        <div
          className="grid"
          style={{ gridTemplateColumns: `repeat(${cols}, minmax(0, 1fr))`, columnGap: gap, rowGap: gap < 18 ? 18 : 26 }}
        >
          {Array.from({ length: cols }, (_, i) => (
            <CardSkeleton key={i} aspect="square" />
          ))}
        </div>
      ) : query.isError ? (
        <EmptyState
          title={t("playlists.loadError")}
          description={errorMessage(query.error)}
          action={<Button onClick={() => void query.refetch()}>{t("common:actions.retry")}</Button>}
        />
      ) : list.length === 0 ? (
        <EmptyState
          icon={<ListPlus />}
          title={t("playlists.empty")}
          description={emptyHint}
          action={
            <Button variant="primary" icon={<Plus className="size-4" />} onClick={onCreate}>
              {t("playlistForm.new")}
            </Button>
          }
        />
      ) : (
        <div
          className="grid"
          style={{ gridTemplateColumns: `repeat(${cols}, minmax(0, 1fr))`, columnGap: gap, rowGap: gap < 18 ? 18 : 26 }}
        >
          {list.map((p) => (
            <Link key={p.id} to={playlistUrl(p.id)} className="group/card min-w-0 outline-none">
              <PlaylistArt
                playlist={p}
                width={colWidth}
                className="w-full transition duration-200 group-hover/card:ring-2 group-hover/card:ring-accent group-focus-visible/card:ring-2 group-focus-visible/card:ring-accent"
              />
              <div className="mt-2 px-0.5">
                <div className="truncate text-sm font-medium text-fg transition-colors group-hover/card:text-accent" title={p.title}>
                  {p.title}
                </div>
                <div className="truncate text-xs text-muted">{playlistMeta(p)}</div>
              </div>
            </Link>
          ))}
        </div>
      )}
    </div>
  );
}
