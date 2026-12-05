import { useState } from "react";
import { Trans, useTranslation } from "react-i18next";
import { useNavigate } from "react-router";
import { useMutation } from "@tanstack/react-query";
import { Download, Ellipsis, FastForward, FolderPlus, ListPlus, RefreshCw, Trash2 } from "lucide-react";
import { api, errorMessage } from "@/api/client";
import { useDeleteItem, useRefreshItem } from "@/api/hooks";
import { collectable } from "@/api/lists";
import type { ItemDetail, MediaFile } from "@/api/types";
import { useAuth } from "@/auth";
import { useListMenu } from "@/components/lists/ListMenu";
import { Menu, MenuItem, MenuSeparator } from "@/components/Menu";
import { ConfirmModal } from "@/components/Modal";
import { useToast } from "@/components/Toast";
import { IconButton } from "@/components/ui";
import { downloadName, fileUrl, saveFile } from "@/lib/download";
import { formatBytes } from "@/lib/format";
import { appShell } from "@/lib/shell";
import { itemUrl, libraryUrl } from "@/lib/urls";
import { EditDialogs, editActions, type EditDialog } from "./EditMenu";

/** Kinds whose intro and credits can be detected. */
const ANALYZABLE = new Set(["movie", "show", "season", "episode"]);

/**
 * The "More" menu of an item page: downloading the file, playlists and
 * collections, then (for administrators) editing and maintenance, each
 * with its name, and deleting the title through Radarr or Sonarr. `file` is the version the page plays (the first if not
 * given).
 */
export function MoreActions({ item, file = item.files[0] }: { item: ItemDetail; file?: MediaFile }) {
  const { t } = useTranslation(["item", "common"]);
  const user = useAuth();
  const lists = useListMenu();
  const toast = useToast();
  const refresh = useRefreshItem();
  const analyze = useMutation({ mutationFn: (id: number) => api.post<void>(`/api/items/${id}/analyze`) });
  const [dialog, setDialog] = useState<EditDialog | null>(null);
  const [deleting, setDeleting] = useState(false);

  const admin = user.is_admin;
  const edits = admin ? editActions(item) : [];
  // No playlist holds an audiobook's parts.
  const playlists = item.kind === "audiobook" ? null : lists;
  const canCollect = admin && collectable(item);
  const canAnalyze = admin && ANALYZABLE.has(item.kind);
  // The server says whether this account may (administrators, where Radarr
  // or Sonarr is set up).
  const canDelete = admin && item.deletable === true;
  // The Android app's web view keeps no files (the app downloads on its own).
  const download = file && appShell() !== "android" ? file : null;
  if (!playlists && !admin && !download) return null;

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
            {canDelete ? (
              <>
                <MenuSeparator />
                <MenuItem icon={<Trash2 />} danger onClick={() => (close(), setDeleting(true))}>
                  {t("actions.delete")}
                </MenuItem>
              </>
            ) : null}
          </>
        )}
      </Menu>
      <EditDialogs item={item} dialog={dialog} onClose={() => setDialog(null)} />
      {canDelete ? <DeleteDialog item={item} open={deleting} onClose={() => setDeleting(false)} /> : null}
    </>
  );
}

/** The kinds that can be deleted, and so the words of the dialog. */
type Deletable = "movie" | "season" | "episode";

/**
 * Asks before deleting a title through Radarr or Sonarr, then leaves its
 * page for the one above it: an episode's season, a season's show, a
 * movie's library.
 */
function DeleteDialog({ item, open, onClose }: { item: ItemDetail; open: boolean; onClose: () => void }) {
  const { t } = useTranslation(["item", "common"]);
  const toast = useToast();
  const navigate = useNavigate();
  const remove = useDeleteItem();
  const kind: Deletable = item.kind === "movie" || item.kind === "season" ? item.kind : "episode";
  const above = kind === "movie" || item.parent_id == null ? libraryUrl(item.library_id) : itemUrl(item.parent_id);
  return (
    <ConfirmModal
      open={open}
      onClose={onClose}
      title={t(`actions.deleteTitle.${kind}`)}
      message={
        <Trans
          t={t}
          i18nKey={`actions.deleteMessage.${kind}`}
          values={{ title: item.title, show: item.parent_title ?? "" }}
          components={{ name: <strong className="text-fg" /> }}
        />
      }
      confirmLabel={t("common:actions.delete")}
      danger
      loading={remove.isPending}
      onConfirm={() =>
        remove.mutate(item.id, {
          onSuccess: () => {
            onClose();
            toast.success(t("actions.deleted", { title: item.title }));
            void navigate(above, { replace: true });
          },
          onError: (e) => toast.error(errorMessage(e)),
        })
      }
    />
  );
}
