import { type ReactNode, useId, useState } from "react";
import { Trans, useTranslation } from "react-i18next";
import { useNavigate } from "react-router";
import { useMutation } from "@tanstack/react-query";
import { CircleAlert, Download, Ellipsis, FastForward, FolderPlus, HardDrive, ListPlus, RefreshCw, Trash2, Undo2 } from "lucide-react";
import { api, ApiError, errorMessage } from "@/api/client";
import { useDeleteItem, useDeletePlan, useRefreshItem } from "@/api/hooks";
import { collectable } from "@/api/lists";
import type { DeleteBy, DeleteInArr, DeletePlan, ItemDetail, MediaFile } from "@/api/types";
import { useAuth } from "@/auth";
import { useListMenu } from "@/components/lists/ListMenu";
import { Menu, MenuItem, MenuSeparator } from "@/components/Menu";
import { Modal } from "@/components/Modal";
import { useToast } from "@/components/Toast";
import { Button, IconButton, Select, Skeleton } from "@/components/ui";
import { downloadName, fileUrl, saveFile } from "@/lib/download";
import { formatBytes } from "@/lib/format";
import { cn } from "@/lib/cn";
import { appShell } from "@/lib/shell";
import { itemUrl, libraryUrl } from "@/lib/urls";
import { EditDialogs, editActions, type EditDialog } from "./EditMenu";

/** Kinds whose intro and credits can be detected. */
const ANALYZABLE = new Set(["movie", "show", "season", "episode"]);

/**
 * The "More" menu of an item page: downloading the file, playlists and
 * collections, then (for administrators) editing and maintenance, each
 * with its name, and deleting the title. `file` is the version the page
 * plays (the first if not given).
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
  // The server says whether this account may: administrators, where the
  // server's settings let them.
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
type Deletable = "movie" | "show" | "season" | "episode";

/** The services a title may be deleted by, or kept, unmonitored or removed in, by name. */
const SERVICE_NAMES = { radarr: "Radarr", sonarr: "Sonarr" } as const;

/** Codes of a refused delete that changed nothing: the dialog stays, to choose otherwise. */
const NOTHING_DELETED = new Set(["arr_not_set", "not_in_arr", "file_not_in_arr", "no_files", "not_in_library", "no_write", "deleting", "arr_failed"]);

/** The first able way of a plan, the server's default first. */
function firstAble(plan: DeletePlan | undefined): DeleteBy | null {
  return plan?.ways.find((way) => way.able)?.by ?? null;
}

/**
 * Asks before a title's files are deleted. As it opens it asks the server
 * what would happen: how many files and how much goes, who may delete them
 * (Radarr or Sonarr, Pley, or a choice of the two) and whether they can, and
 * whether the service has the title, to unmonitor (the default), remove or
 * keep it there. A refusal that changed nothing stays in the dialog; once
 * the title is gone, or partly, it leaves its page for the one above it: an
 * episode's season, a season's show, a movie's or a show's library.
 */
function DeleteDialog({ item, open, onClose }: { item: ItemDetail; open: boolean; onClose: () => void }) {
  const { t } = useTranslation(["item", "common"]);
  const toast = useToast();
  const navigate = useNavigate();
  const remove = useDeleteItem();
  const plan = useDeletePlan(item.id, open);
  const [chosen, setChosen] = useState<DeleteBy | null>(null);
  const [inArr, setInArr] = useState<DeleteInArr>("unmonitor");
  const [refusal, setRefusal] = useState<string | null>(null);
  const inArrId = useId();
  const kind: Deletable = item.kind === "movie" || item.kind === "show" || item.kind === "season" ? item.kind : "episode";
  const above =
    kind === "movie" || kind === "show" || item.parent_id == null ? libraryUrl(item.library_id) : itemUrl(item.parent_id);
  const data = plan.data;
  const ways = data?.ways ?? [];
  const by = chosen ?? firstAble(data);
  const way = ways.find((w) => w.by === by);
  const service = data?.service ? SERVICE_NAMES[data.service] : null;
  const close = () => {
    setChosen(null);
    setInArr("unmonitor");
    setRefusal(null);
    remove.reset();
    onClose();
  };
  const confirm = () => {
    if (!by) return;
    setRefusal(null);
    remove.mutate(
      { id: item.id, by, arr: data?.in_service ? inArr : "keep" },
      {
        onSuccess: () => {
          close();
          toast.success(t("actions.deleted", { title: item.title }));
          void navigate(above, { replace: true });
        },
        onError: (e) => {
          if (e instanceof ApiError && NOTHING_DELETED.has(e.code)) {
            setRefusal(e.message);
            void plan.refetch();
            return;
          }
          toast.error(errorMessage(e));
          // Some or all of the files went: the page may show a title that's gone.
          if (e instanceof ApiError && (e.code === "partly_deleted" || e.code === "arr_failed_after")) {
            close();
            void navigate(above, { replace: true });
          }
        },
      },
    );
  };
  return (
    <Modal
      open={open}
      onClose={close}
      title={t(`actions.deleteTitle.${kind}`)}
      size="sm"
      locked={remove.isPending}
      footer={
        <>
          <Button variant="ghost" onClick={close} disabled={remove.isPending}>
            {t("common:actions.cancel")}
          </Button>
          <Button variant="danger" onClick={confirm} loading={remove.isPending} disabled={!way?.able} data-autofocus>
            {t("common:actions.delete")}
          </Button>
        </>
      }
    >
      <div className="space-y-4 text-sm text-muted">
        <p>
          <strong className="text-fg">{item.title}</strong>
          {data ? (
            <span> · {t("actions.deleteSize", { count: data.files, size: formatBytes(data.bytes) })}</span>
          ) : null}
        </p>
        {plan.isPending ? (
          <div className="space-y-2" aria-busy>
            <Skeleton className="h-4 w-3/4" />
            <Skeleton className="h-14 w-full" />
          </div>
        ) : plan.isError ? (
          <Notice>{errorMessage(plan.error)}</Notice>
        ) : (
          <>
            {ways.length > 1 ? (
              <div className="space-y-1.5">
                <span className="block font-medium text-fg">{t("actions.deleteWith")}</span>
                <div className="grid gap-2" role="radiogroup" aria-label={t("actions.deleteWith")}>
                  {ways.map((w) => {
                    const Icon = w.by === "arr" ? Undo2 : HardDrive;
                    return (
                      <button
                        key={w.by}
                        type="button"
                        role="radio"
                        aria-checked={by === w.by}
                        disabled={!w.able || remove.isPending}
                        onClick={() => setChosen(w.by)}
                        className={cn(
                          "flex items-start gap-3 rounded-md border px-3 py-2.5 text-left transition-colors disabled:cursor-not-allowed",
                          by === w.by ? "border-accent bg-accent/10" : "border-border enabled:hover:border-border-strong",
                        )}
                      >
                        <Icon className={cn("mt-0.5 size-4 shrink-0", w.able ? "text-accent" : "text-muted")} />
                        <span className="min-w-0">
                          <span className={cn("block font-medium", w.able ? "text-fg" : "text-muted")}>
                            {w.by === "arr" ? service : "Pley"}
                          </span>
                          <span className="block text-xs first-letter:uppercase">{w.able ? t(`actions.deleteByHint.${w.by}`) : w.why}</span>
                        </span>
                      </button>
                    );
                  })}
                </div>
              </div>
            ) : way?.able ? (
              <p>{way.by === "arr" ? t("actions.deleteOnly.arr", { service }) : t("actions.deleteOnly.pley")}</p>
            ) : null}
            {!ways.some((w) => w.able) ? (
              <Notice>
                {ways.length === 1 ? <span className="block first-letter:uppercase">{ways[0]?.why}</span> : t("actions.deleteNoWay")}
              </Notice>
            ) : null}
            {service && data?.in_service ? (
              <div className="space-y-1.5">
                <label htmlFor={inArrId} className="block font-medium text-fg">
                  {t("actions.deleteInService", { service })}
                </label>
                <Select id={inArrId} value={inArr} disabled={remove.isPending} onChange={(e) => setInArr(e.target.value as DeleteInArr)}>
                  {(["unmonitor", "remove", "keep"] as const).map((choice) => (
                    <option key={choice} value={choice}>
                      {t(`actions.deleteThen.${choice}`)}
                    </option>
                  ))}
                </Select>
                <p className="text-xs">
                  {inArr === "remove"
                    ? t(`actions.deleteThenHint.remove.${data.service ?? "radarr"}`)
                    : t(`actions.deleteThenHint.${inArr}`, { service })}
                </p>
              </div>
            ) : // Said once: where the service is a way, its card says why already.
            service && data?.service_why && ways.some((w) => w.able) && !ways.some((w) => w.by === "arr") ? (
              <p className="text-xs first-letter:uppercase">{data.service_why}</p>
            ) : null}
          </>
        )}
        {refusal ? (
          <Notice>
            <Trans t={t} i18nKey="actions.deleteNothing" values={{ why: refusal }} components={{ why: <span className="first-letter:uppercase" /> }} />
          </Notice>
        ) : null}
      </div>
    </Modal>
  );
}

/** A warning in the dialog, in the theme's danger color. */
function Notice({ children }: { children: ReactNode }) {
  return (
    <div role="alert" className="flex items-start gap-2 rounded-md border border-danger/40 bg-danger/10 px-3 py-2 text-fg">
      <CircleAlert className="mt-0.5 size-4 shrink-0 text-danger" />
      <div className="min-w-0">{children}</div>
    </div>
  );
}
