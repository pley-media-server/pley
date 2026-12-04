import { useState } from "react";
import { ArrowDown, ArrowUp, CircleAlert, Pencil, Plus, Server, Trash2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { errorMessage } from "@/api/client";
import {
  inputOf,
  useDeleteTranscoder,
  useOrderTranscoders,
  useRemoteTranscoders,
  useUpdateTranscoder,
  type RemoteTranscoder,
  type TranscoderHealth,
} from "@/api/transcoders";
import { ConfirmModal } from "@/components/Modal";
import { useToast } from "@/components/Toast";
import { Badge, Button, Card, EmptyState, IconButton, Spinner, Toggle } from "@/components/ui";
import { cn } from "@/lib/cn";
import { formatAgo } from "@/lib/format";
import { RemoteTranscoderModal } from "./RemoteTranscoderModal";
import { accelName } from "./transcodeChoices";

/**
 * The transcoders on other computers (Settings → Transcoder): each as it
 * last answered, in the order streams go to them. Changes here are saved
 * as they are made, apart from the page's own form.
 */
export function RemoteTranscoders() {
  const { t } = useTranslation(["settings", "common"]);
  const listed = useRemoteTranscoders();
  const [editing, setEditing] = useState<RemoteTranscoder | null>(null);
  const [adding, setAdding] = useState(false);
  const [removing, setRemoving] = useState<RemoteTranscoder | null>(null);
  const remove = useDeleteTranscoder();
  const order = useOrderTranscoders();
  const toast = useToast();
  const list = listed.data?.transcoders ?? [];
  const full = listed.data ? list.length >= listed.data.most : false;

  const move = (index: number, by: -1 | 1) => {
    const ids = list.map((x) => x.id);
    ids.splice(index + by, 0, ...ids.splice(index, 1));
    order.mutate(ids, { onError: (e) => toast.error(errorMessage(e)) });
  };

  return (
    <Card className="space-y-5">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0 flex-1 basis-64">
          <h3 className="text-base font-semibold">{t("transcoder.remote.title")}</h3>
          <p className="mt-0.5 text-sm text-muted">{t("transcoder.remote.description")}</p>
        </div>
        {list.length ? (
          <Button variant="primary" icon={<Plus className="size-4" />} disabled={full} onClick={() => setAdding(true)}>
            {t("transcoder.remote.add")}
          </Button>
        ) : null}
      </div>

      {listed.isPending ? (
        <div className="flex justify-center py-6">
          <Spinner />
        </div>
      ) : listed.isError ? (
        <EmptyState
          title={t("transcoder.remote.couldntLoad")}
          description={errorMessage(listed.error)}
          action={<Button onClick={() => void listed.refetch()}>{t("common:actions.retry")}</Button>}
        />
      ) : list.length === 0 ? (
        <EmptyState
          icon={<Server />}
          title={t("transcoder.remote.noneTitle")}
          description={t("transcoder.remote.noneHint")}
          action={
            <Button variant="primary" icon={<Plus className="size-4" />} onClick={() => setAdding(true)}>
              {t("transcoder.remote.add")}
            </Button>
          }
        />
      ) : (
        <>
          <ol className="space-y-3">
            {list.map((x, index) => (
              <li key={x.id}>
                <RemoteCard
                  transcoder={x}
                  serverVersion={listed.data.version}
                  onEdit={() => setEditing(x)}
                  onRemove={() => setRemoving(x)}
                  onUp={index > 0 && !order.isPending ? () => move(index, -1) : undefined}
                  onDown={index < list.length - 1 && !order.isPending ? () => move(index, 1) : undefined}
                  ordered={list.length > 1}
                />
              </li>
            ))}
          </ol>
          {full ? <p className="text-xs text-subtle">{t("transcoder.remote.atMost", { most: listed.data.most })}</p> : null}
        </>
      )}

      <RemoteTranscoderModal open={adding || editing !== null} transcoder={editing} onClose={() => (setAdding(false), setEditing(null))} />
      <ConfirmModal
        open={removing !== null}
        onClose={() => setRemoving(null)}
        title={t("transcoder.remote.removeTitle", { name: removing?.name ?? "" })}
        message={t("transcoder.remote.removeMessage")}
        confirmLabel={t("transcoder.remote.remove")}
        danger
        loading={remove.isPending}
        onConfirm={() =>
          removing &&
          remove.mutate(removing.id, {
            onSuccess: () => {
              toast.success(t("transcoder.remote.removed", { name: removing.name }));
              setRemoving(null);
            },
            onError: (e) => toast.error(errorMessage(e)),
          })
        }
      />
    </Card>
  );
}

const TONE: Record<TranscoderHealth, "success" | "danger" | "neutral" | "warning"> = {
  ready: "success",
  checking: "neutral",
  unfit: "warning",
  unreachable: "danger",
  timeout: "danger",
  not_pley: "danger",
  refused: "danger",
  clock: "danger",
  other: "danger",
};

function RemoteCard({
  transcoder: x,
  serverVersion,
  onEdit,
  onRemove,
  onUp,
  onDown,
  ordered,
}: {
  transcoder: RemoteTranscoder;
  serverVersion: string;
  onEdit: () => void;
  onRemove: () => void;
  onUp?: () => void;
  onDown?: () => void;
  ordered: boolean;
}) {
  const { t } = useTranslation(["settings", "common"]);
  const update = useUpdateTranscoder();
  const toast = useToast();
  const answers = x.health === "ready" || x.health === "unfit";
  const problem =
    x.health === "unfit" && x.unfit
      ? t(`transcoder.remote.unfit.${x.unfit}`, { version: serverVersion })
      : x.health !== "ready" && x.health !== "checking" && x.health !== "unfit"
        ? t(`transcoder.remote.why.${x.health}`)
        : null;
  return (
    <div className={cn("rounded-lg border border-border bg-surface-2/40 p-4 transition-opacity", !x.enabled && "opacity-70")}>
      <div className="flex items-start gap-3">
        {ordered ? (
          <div className="flex shrink-0 flex-col">
            <IconButton label={t("transcoder.remote.moveUp", { name: x.name })} size="sm" disabled={!onUp} onClick={onUp}>
              <ArrowUp className="size-4" />
            </IconButton>
            <IconButton label={t("transcoder.remote.moveDown", { name: x.name })} size="sm" disabled={!onDown} onClick={onDown}>
              <ArrowDown className="size-4" />
            </IconButton>
          </div>
        ) : null}
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-2">
            <h4 className="truncate font-semibold">{x.name}</h4>
            <Badge tone={TONE[x.health]}>{t(`transcoder.remote.health.${x.health}`)}</Badge>
            {!x.enabled ? <Badge>{t("transcoder.remote.off")}</Badge> : null}
          </div>
          <div className="mt-0.5 truncate font-mono text-xs text-subtle" title={x.url}>
            {x.url}
          </div>

          {answers ? (
            <dl className="mt-3 grid grid-cols-2 gap-x-6 gap-y-2 text-sm sm:grid-cols-4">
              <Stat
                label={t("transcoder.remote.streams")}
                value={t("transcoder.remote.streamsOf", { now: x.streams, room: x.room })}
                meter={x.room ? x.streams / x.room : undefined}
              />
              <Stat
                label={t("transcoder.remote.version")}
                value={x.version ?? "—"}
                note={x.ffmpeg_version ? t("transcoder.remote.ffmpeg", { version: x.ffmpeg_version }) : undefined}
              />
              <Stat
                label={t("transcoder.remote.encoding")}
                value={x.hwaccel === "auto" ? (x.accels[0] ? accelName(x.accels[0]) : t("transcoder.remote.software")) : accelName(x.hwaccel)}
                note={x.hwaccel === "auto" ? t("choices.automatic") : undefined}
              />
              <Stat label={t("transcoder.remote.hdr")} value={x.keeps_hdr ? t("transcoder.remote.hdrKept") : t("transcoder.remote.hdrToneMapped")} />
            </dl>
          ) : null}

          {problem ? (
            <Problem>
              {problem}
              {x.error ? <span className="block text-subtle">{x.error}</span> : null}
            </Problem>
          ) : null}
          {answers && x.version_differs && x.health === "ready" ? (
            <Problem mild>{t("transcoder.remote.versionDiffers", { theirs: x.version ?? "?", version: serverVersion })}</Problem>
          ) : null}
          {x.trouble ? <Problem mild>{t("transcoder.remote.trouble", { ago: formatAgo(x.trouble.at), message: x.trouble.message })}</Problem> : null}
        </div>
        <div className="flex shrink-0 flex-col items-end gap-2 sm:flex-row sm:items-center">
          <Toggle
            checked={x.enabled}
            disabled={update.isPending}
            label={t(x.enabled ? "transcoder.remote.turnOff" : "transcoder.remote.turnOn", { name: x.name })}
            onChange={(enabled) => update.mutate({ id: x.id, input: inputOf(x, { enabled }) }, { onError: (e) => toast.error(errorMessage(e)) })}
          />
          <div className="flex">
            <IconButton label={t("transcoder.remote.edit", { name: x.name })} size="sm" onClick={onEdit}>
              <Pencil className="size-4" />
            </IconButton>
            <IconButton label={t("transcoder.remote.removeNamed", { name: x.name })} size="sm" onClick={onRemove} className="hover:text-danger">
              <Trash2 className="size-4" />
            </IconButton>
          </div>
        </div>
      </div>
    </div>
  );
}

function Stat({ label, value, note, meter }: { label: string; value: string; note?: string; meter?: number }) {
  return (
    <div className="min-w-0">
      <dt className="text-xs text-subtle">{label}</dt>
      <dd className="truncate font-semibold tabular-nums" title={value}>
        {value}
      </dd>
      {meter !== undefined ? (
        <div className="mt-1 h-1 w-full max-w-24 overflow-hidden rounded-full bg-fg/10">
          <div className={cn("h-full rounded-full", meter >= 1 ? "bg-warning" : "bg-accent")} style={{ width: `${Math.min(1, meter) * 100}%` }} />
        </div>
      ) : null}
      {note ? <div className="truncate text-xs text-subtle">{note}</div> : null}
    </div>
  );
}

function Problem({ mild, children }: { mild?: boolean; children: React.ReactNode }) {
  return (
    <p className={cn("mt-3 flex items-start gap-1.5 text-xs", mild ? "text-muted" : "text-danger")} role={mild ? undefined : "alert"}>
      <CircleAlert className={cn("mt-px size-3.5 shrink-0", mild && "text-warning")} />
      <span className="min-w-0 break-words">{children}</span>
    </p>
  );
}
