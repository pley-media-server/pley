import { useState } from "react";
import { useTranslation } from "react-i18next";
import { useMutation } from "@tanstack/react-query";
import { Download, Ellipsis, FastForward, FolderPlus, ListPlus, RefreshCw } from "lucide-react";
import { api, errorMessage } from "@/api/client";
import { useHideSpoilers, useRefreshItem, useSettings, useSpoilerTitles } from "@/api/hooks";
import { collectable } from "@/api/lists";
import type { ItemDetail, ItemSummary, MediaFile } from "@/api/types";
import { useAuth } from "@/auth";
import { useListMenu } from "@/components/lists/ListMenu";
import { Menu, MenuItem, MenuSeparator } from "@/components/Menu";
import { useToast } from "@/components/Toast";
import { ShushIcon } from "@/components/ShushIcon";
import { IconButton } from "@/components/ui";
import { downloadName, fileUrl, saveFile } from "@/lib/download";
import { formatBytes } from "@/lib/format";
import { appShell } from "@/lib/shell";
import { EditDialogs, editActions, type EditDialog } from "./EditMenu";

/** Kinds whose intro and credits can be detected. */
const ANALYZABLE = new Set(["movie", "show", "season", "episode"]);

/**
 * Whether a show's or movie's spoilers are hidden by hand, not by its
 * library's choice or a new title's days: listed in Settings → Spoilers
 * (the show's label, or one on a season or episode, which Kometa or a Plex
 * import may have put there), or, until that list comes, its own label.
 */
function spoilersHiddenByHand(item: ItemDetail, listed: ItemSummary[] | undefined): boolean {
  if (listed) return listed.some((i) => i.id === item.id);
  return !!item.labels?.some((l) => l.toLowerCase() === "no-spoilers");
}

/**
 * The "More" menu of an item page: downloading the file, playlists and
 * collections, then (for administrators) editing and maintenance, each
 * with its name. `file` is the version the page plays (the first if not
 * given).
 */
export function MoreActions({ item, file = item.files[0] }: { item: ItemDetail; file?: MediaFile }) {
  const { t } = useTranslation(["item", "common"]);
  const user = useAuth();
  const lists = useListMenu();
  const toast = useToast();
  const refresh = useRefreshItem();
  const analyze = useMutation({ mutationFn: (id: number) => api.post<void>(`/api/items/${id}/analyze`) });
  const hideSpoilers = useHideSpoilers();
  const [dialog, setDialog] = useState<EditDialog | null>(null);

  const admin = user.is_admin;
  // Spoilers are hidden by show or movie, while Settings → Spoilers has them on.
  const settings = useSettings(admin && (item.kind === "show" || item.kind === "movie"));
  const spoilers = admin && settings.data?.spoilers === true && (item.kind === "show" || item.kind === "movie");
  const listed = useSpoilerTitles(spoilers);
  const spoilersHidden = spoilersHiddenByHand(item, listed.data);
  const edits = admin ? editActions(item) : [];
  // No playlist holds an audiobook's parts.
  const playlists = item.kind === "audiobook" ? null : lists;
  const canCollect = admin && collectable(item);
  const canAnalyze = admin && ANALYZABLE.has(item.kind);
  // The Android app's web view keeps no files (the app downloads on its own).
  const download = file && appShell() !== "android" ? file : null;
  if (!playlists && !admin && !download) return null;

  const toggleSpoilers = () =>
    hideSpoilers.mutate(
      { id: item.id, hidden: !spoilersHidden },
      {
        onSuccess: () => toast.success(t(spoilersHidden ? "spoilers.shownFor" : "spoilers.hiddenFor", { title: item.title })),
        onError: (e) => toast.error(errorMessage(e)),
      },
    );

  const findMarkers = () => {
    const scope = item.kind === "episode" ? "season" : item.kind === "show" ? "show" : "item";
    analyze.mutate(item.id, {
      onSuccess: () => toast.success(t(`actions.findingMarkers.${scope}`)),
      onError: (e) => toast.error(errorMessage(e)),
    });
  };

  return (
    <>
      <Menu
        // Opens leftwards: the button sits at the end of the row (near the edge on phones).
        trigger={({ open, toggle }) => (
          <IconButton
            label={t("actions.more")}
            size="lg"
            aria-haspopup="menu"
            aria-expanded={open}
            active={open}
            className="bg-surface-3/80 hover:bg-border max-sm:size-11"
            onClick={toggle}
          >
            <Ellipsis className="size-5" />
          </IconButton>
        )}
      >
        {(close) => (
          <>
            {download ? (
              <MenuItem icon={<Download />} onClick={() => (close(), saveFile(fileUrl(download, item), downloadName(item, download)))}>
                {t("common:actions.download")}
                <span className="ml-auto whitespace-nowrap pl-6 text-xs tabular-nums text-subtle">{formatBytes(download.size)}</span>
              </MenuItem>
            ) : null}
            {download && playlists ? <MenuSeparator /> : null}
            {playlists ? (
              <MenuItem icon={<ListPlus />} onClick={() => (close(), playlists.addToPlaylist(item))}>
                {t("actions.addToPlaylist")}
              </MenuItem>
            ) : null}
            {playlists && canCollect ? (
              <MenuItem icon={<FolderPlus />} onClick={() => (close(), playlists.addToCollection(item))}>
                {t("actions.addToCollection")}
              </MenuItem>
            ) : null}
            {edits.length && (download || playlists) ? <MenuSeparator /> : null}
            {edits.map((edit) => (
              <MenuItem key={edit.dialog} icon={edit.icon} onClick={() => (close(), setDialog(edit.dialog))}>
                {edit.label}
              </MenuItem>
            ))}
            {spoilers ? (
              <MenuItem icon={<ShushIcon />} disabled={hideSpoilers.isPending} onClick={() => (close(), toggleSpoilers())}>
                {t(spoilersHidden ? "spoilers.show" : "spoilers.hide")}
              </MenuItem>
            ) : null}
            {admin ? (
              <>
                <MenuSeparator />
                <MenuItem
                  icon={<RefreshCw />}
                  disabled={refresh.isPending}
                  onClick={() => {
                    close();
                    refresh.mutate(item.id, {
                      onSuccess: () => toast.success(t("actions.refreshing")),
                      onError: (e) => toast.error(errorMessage(e)),
                    });
                  }}
                >
                  {t("actions.refreshMetadata")}
                </MenuItem>
              </>
            ) : null}
            {canAnalyze ? (
              <MenuItem icon={<FastForward />} disabled={analyze.isPending} onClick={() => (close(), findMarkers())}>
                {t("actions.findMarkers")}
              </MenuItem>
            ) : null}
          </>
        )}
      </Menu>
      <EditDialogs item={item} dialog={dialog} onClose={() => setDialog(null)} />
    </>
  );
}
