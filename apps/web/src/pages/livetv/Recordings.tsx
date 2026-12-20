import { useState } from "react";
import { Link } from "react-router";
import { CircleDot, Clapperboard, HardDrive, ListVideo, Pin, PinOff, Play, RefreshCw, Repeat, Trash2, TriangleAlert, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { errorMessage } from "@/api/client";
import { currentLocale } from "@/i18n";
import {
  recordingError,
  useDeleteRecording,
  useDeleteRule,
  useKeepRecording,
  useRecordingRules,
  useRecordings,
  useRecordingsSpace,
  useUpdateRule,
  type Recording,
  type RecordingRule,
} from "@/api/livetv";
import { useAuth } from "@/auth";
import { ConfirmModal } from "@/components/Modal";
import { useToast } from "@/components/Toast";
import { Badge, Button, buttonClass, EmptyState, Skeleton, Toggle } from "@/components/ui";
import { cn } from "@/lib/cn";
import { formatBytes, formatDay } from "@/lib/format";
import { itemUrl } from "@/lib/urls";
import { formatGuideDay, formatSpan, useNow } from "./common";

/** Live TV's recordings: under way, to come (conflicts said), series, and those done or failed. */
export function Recordings() {
  const { t } = useTranslation(["livetv", "common"]);
  const user = useAuth();
  const recordings = useRecordings();
  const rules = useRecordingRules();
  if (recordings.isError || rules.isError) {
    const failed = recordings.isError ? recordings : rules;
    return (
      <EmptyState
        icon={<CircleDot />}
        title={t("recordings.didntLoad")}
        description={errorMessage(failed.error)}
        action={
          <Button icon={<RefreshCw className="size-4" />} onClick={() => void failed.refetch()}>
            {t("common:actions.tryAgain")}
          </Button>
        }
      />
    );
  }
  if (!recordings.data || !rules.data) return <Skeleton className="h-80 w-full rounded-lg" />;
  const list = recordings.data;
  const now = list.filter((r) => r.state === "recording");
  const coming = list.filter((r) => r.state === "scheduled");
  const done = list.filter((r) => r.state !== "recording" && r.state !== "scheduled");
  if (!list.length && !rules.data.length) {
    return <EmptyState icon={<CircleDot />} title={t("recordings.emptyTitle")} description={t("recordings.emptyHint")} />;
  }
  return (
    <div className="space-y-8">
      <Failing recordings={list} admin={user.is_admin} />
      {user.is_admin ? <Space /> : null}
      {now.length ? (
        <Section title={t("recordings.now")}>
          {now.map((r) => (
            <RecordingRow key={r.id} recording={r} />
          ))}
        </Section>
      ) : null}
      <Section title={t("recordings.coming")} empty={t("recordings.nothingComing")}>
        {coming.map((r) => (
          <RecordingRow key={r.id} recording={r} />
        ))}
      </Section>
      {rules.data.length ? (
        <Section title={t("recordings.series")}>
          {rules.data.map((rule) => (
            <RuleRow key={rule.id} rule={rule} />
          ))}
        </Section>
      ) : null}
      {done.length ? (
        <Section title={t("recordings.recorded")}>
          {done.map((r) => (
            <RecordingRow key={r.id} recording={r} />
          ))}
        </Section>
      ) : null}
    </div>
  );
}

/** For administrators: what recordings take, against the most they may, and the free space where they go. */
function Space() {
  const { t } = useTranslation("livetv");
  const space = useRecordingsSpace().data;
  if (!space || (!space.recordings && !space.folders.length)) return null;
  const known = space.folders.filter((f): f is typeof f & { free_bytes: number } => f.free_bytes != null);
  const least = known.length ? Math.min(...known.map((f) => f.free_bytes)) : null;
  // Within 10 GB of what a disk keeps free, recordings are about to stop.
  const low = known.some((f) => f.free_bytes < f.min_free_bytes + 10 * 2 ** 30);
  const full = space.max_bytes != null && space.used_bytes >= space.max_bytes * 0.9;
  return (
    <p className={cn("flex items-start gap-2 text-xs tabular-nums", low || full || space.folders.some((f) => !f.found) ? "text-warning" : "text-muted")}>
      <HardDrive className="mt-px size-3.5 shrink-0" />
      <span>
        {[
          space.max_bytes
            ? t("settings.options.usedOf", { used: formatBytes(space.used_bytes), most: formatBytes(space.max_bytes) })
            : t("settings.options.used", { used: formatBytes(space.used_bytes) }),
          space.folders.some((f) => !f.found)
            ? t("settings.options.folderAway")
            : space.folders.length
              ? least != null
                ? t("settings.options.freeOnly", { free: formatBytes(least) })
                : t("settings.options.freeUnknown")
              : null,
          space.keep_days ? t("recordings.keptDays", { count: space.keep_days }) : null,
        ]
          .filter(Boolean)
          .join(" · ")}
      </span>
    </p>
  );
}

/** The reasons new recordings keep failing for until someone changes something. */
const FAILING = ["disk_full", "over_limit", "no_library", "no_folder"] as const;

/**
 * Says so when the last recording to end failed for want of room or a
 * library, or one couldn't be put into its library: administrators get to
 * the settings, others are told whom to ask.
 */
function Failing({ recordings, admin }: { recordings: Recording[]; admin: boolean }) {
  const { t } = useTranslation("livetv");
  // Administrators see the folders: one back since is no longer said to be away.
  const space = useRecordingsSpace(admin).data;
  const ended = recordings.filter((r) => r.state === "done" || r.state === "failed").sort((a, b) => b.stop - a.stop);
  const last = ended[0];
  const why = recordings.some((r) => r.state === "failed" && r.reason === "not_moved")
    ? "not_moved"
    : last?.state === "failed"
      ? FAILING.find((reason) => reason === last.reason)
      : undefined;
  if (!why || (why === "no_folder" && space && space.folders.every((f) => f.found))) return null;
  return (
    <div role="alert" className="flex flex-wrap items-center gap-x-3 gap-y-2 rounded-lg border border-warning/40 bg-warning/10 px-4 py-3 text-sm">
      <TriangleAlert className="size-4 shrink-0 text-warning" />
      <span className="min-w-0 flex-1">{t(`recordings.banner.${why}`)}</span>
      {admin ? (
        <Link to="/settings/livetv?tab=recording" className={buttonClass("outline", "sm")}>
          {t("recordings.settingsLink")}
        </Link>
      ) : (
        <span className="text-muted">{t("recordings.ask")}</span>
      )}
    </div>
  );
}

function Section({ title, empty, children }: { title: string; empty?: string; children: React.ReactNode[] }) {
  return (
    <section>
      <h2 className="mb-2 text-xs font-semibold uppercase tracking-wider text-subtle">{title}</h2>
      {children.length ? (
        <ul className="divide-y divide-border/60 overflow-hidden rounded-lg border border-border bg-surface/40">{children}</ul>
      ) : (
        <p className="rounded-lg border border-dashed border-border px-4 py-6 text-center text-sm text-subtle">{empty}</p>
      )}
    </section>
  );
}

function RecordingRow({ recording: r }: { recording: Recording }) {
  const { t } = useTranslation(["livetv", "common"]);
  const user = useAuth();
  const now = useNow(30_000);
  const toast = useToast();
  const remove = useDeleteRecording();
  const keep = useKeepRecording();
  const [deleting, setDeleting] = useState(false);
  const [canceling, setCanceling] = useState(false);
  const episode =
    r.season != null && r.episode != null
      ? t("program.episode", { season: r.season, episode: r.episode })
      : r.episode != null
        ? t("program.episodeOnly", { episode: r.episode })
        : null;
  const owners = r.owners?.filter((o) => o.username).map((o) => o.username) ?? [];
  const failed = r.state === "failed";
  const under = r.state === "recording" || r.state === "scheduled";
  // An administrator who didn't ask for it cancels, stops or removes it for
  // everyone who did.
  const forEveryone = user.is_admin && !r.mine && owners.length > 0;
  const kept = r.keep || (r.owners?.some((o) => o.keep) ?? false);
  // Kept or let go by the asker; an administrator lets go for everyone what others keep.
  const keepTo = r.state !== "done" ? null : r.mine ? !r.keep : user.is_admin && kept ? false : null;
  const onDone = { onError: (err: unknown) => toast.error(recordingError(err)) };
  const removeLabel =
    r.state === "recording"
      ? t("recordings.stop")
      : r.state === "scheduled"
        ? t("recordings.cancel")
        : r.mine
          ? t("recordings.removeFromList")
          : t("recordings.remove");
  return (
    <li className="flex flex-col gap-3 px-4 py-3 sm:flex-row sm:items-center">
      <div className="min-w-0 flex-1">
        <div className="flex min-w-0 flex-wrap items-center gap-2">
          {r.state === "recording" ? (
            <Badge tone="danger">
              <CircleDot className="size-3" /> {t("recordings.recordingNow")}
            </Badge>
          ) : null}
          {r.conflict && r.state === "scheduled" ? (
            <Badge tone="warning">
              <TriangleAlert className="size-3" /> {t("recordings.conflict")}
            </Badge>
          ) : null}
          {failed ? <Badge tone="danger">{t("recordings.failed")}</Badge> : null}
          {r.state === "deleted" ? <Badge>{t("recordings.deleted")}</Badge> : null}
          {r.state === "missing" ? <Badge tone="warning">{t("recordings.missing")}</Badge> : null}
          {kept && r.state === "done" ? (
            <Badge tone="accent">
              <Pin className="size-3" /> {t("recordings.kept")}
            </Badge>
          ) : null}
          {r.series ? (
            <Badge>
              <Repeat className="size-3" /> {t("recordings.seriesBadge")}
            </Badge>
          ) : null}
          <span className="truncate font-medium">{r.title}</span>
        </div>
        <div className="mt-0.5 truncate text-sm text-muted">
          {[episode, r.subtitle].filter(Boolean).join(" · ")}
          {episode || r.subtitle ? " · " : ""}
          <span className="tabular-nums">
            {formatGuideDay(r.start, now)} · {formatSpan(r)}
          </span>
          {" · "}
          {r.channel_name}
        </div>
        {r.conflict && r.state === "scheduled" ? <p className="mt-1 text-xs text-subtle">{t("recordings.conflictHint")}</p> : null}
        {r.reason ? <p className="mt-1 text-xs text-subtle">{t(`recordings.reasons.${r.reason}`)}</p> : null}
        {r.state === "missing" ? <p className="mt-1 text-xs text-subtle">{t("recordings.missingHint")}</p> : null}
        {r.state === "done" && (r.bytes || r.expires_at) ? (
          <p className="mt-1 text-xs tabular-nums text-subtle">
            {[r.bytes ? formatBytes(r.bytes) : null, r.expires_at ? t("recordings.expires", { date: formatDay(r.expires_at) }) : null]
              .filter(Boolean)
              .join(" · ")}
          </p>
        ) : null}
        {owners.length && user.is_admin ? <p className="mt-1 text-xs text-subtle">{t("recordings.askedBy", { names: new Intl.ListFormat(currentLocale(), { type: "conjunction" }).format(owners) })}</p> : null}
      </div>
      <div className="flex shrink-0 items-center gap-2">
        {r.state === "done" && r.item_id != null ? (
          <Link to={itemUrl(r.item_id)} className={buttonClass("primary", "sm")}>
            <Play className="size-4 fill-current" /> {t("recordings.play")}
          </Link>
        ) : null}
        {keepTo != null ? (
          <Button
            variant="ghost"
            size="sm"
            icon={keepTo ? <Pin className="size-4" /> : <PinOff className="size-4" />}
            loading={keep.isPending}
            onClick={() => keep.mutate({ id: r.id, keep: keepTo }, onDone)}
            title={
              keepTo
                ? t("recordings.keepHint")
                : !r.mine
                  ? t("recordings.letGoForEveryoneHint")
                  : (r.owners?.some((o) => o.keep && o.user_id !== user.id) ?? false)
                    ? undefined
                    : t("recordings.letGoHint")
            }
          >
            {keepTo ? t("recordings.keep") : t("recordings.letGo")}
          </Button>
        ) : null}
        <Button
          variant="ghost"
          size="sm"
          icon={<X className="size-4" />}
          loading={remove.isPending && !remove.variables?.file}
          onClick={() => (forEveryone ? setCanceling(true) : remove.mutate({ id: r.id }, onDone))}
        >
          {removeLabel}
        </Button>
        {r.state === "done" && user.is_admin ? (
          <Button variant="ghost" size="sm" icon={<Trash2 className="size-4" />} onClick={() => setDeleting(true)} aria-label={t("recordings.deleteFile")} title={t("recordings.deleteFile")} />
        ) : null}
      </div>
      <ConfirmModal
        open={deleting}
        onClose={() => setDeleting(false)}
        onConfirm={() =>
          remove.mutate(
            { id: r.id, file: true },
            {
              onSuccess: () => setDeleting(false),
              onError: (err) => toast.error(recordingError(err)),
            },
          )
        }
        title={t("recordings.deleteFileTitle")}
        message={t("recordings.deleteFileMessage", { title: r.title })}
        confirmLabel={t("recordings.deleteFile")}
        danger
        loading={remove.isPending}
      />
      <ConfirmModal
        open={canceling}
        onClose={() => setCanceling(false)}
        onConfirm={() => remove.mutate({ id: r.id }, { onSuccess: () => setCanceling(false), onError: (err) => toast.error(recordingError(err)) })}
        title={
          r.state === "recording"
            ? t("recordings.stopForEveryoneTitle")
            : r.state === "scheduled"
              ? t("recordings.cancelForEveryoneTitle")
              : t("recordings.removeForEveryoneTitle")
        }
        message={t(under ? "recordings.forEveryoneMessage" : "recordings.removeForEveryoneMessage", {
          title: r.title,
          names: new Intl.ListFormat(currentLocale(), { type: "conjunction" }).format(owners),
        })}
        confirmLabel={
          r.state === "recording" ? t("recordings.stopRecording") : r.state === "scheduled" ? t("recordings.cancelRecording") : t("recordings.remove")
        }
        danger
        loading={remove.isPending}
      />
    </li>
  );
}

function RuleRow({ rule }: { rule: RecordingRule }) {
  const { t } = useTranslation(["livetv", "common"]);
  const toast = useToast();
  const update = useUpdateRule();
  const remove = useDeleteRule();
  const onError = { onError: (err: unknown) => toast.error(recordingError(err)) };
  return (
    <li className="flex flex-col gap-3 px-4 py-3 sm:flex-row sm:items-center">
      <div className="flex min-w-0 flex-1 items-center gap-3">
        <span className="flex size-9 shrink-0 items-center justify-center rounded-md bg-surface-2 text-accent">
          {rule.channel_id == null ? <ListVideo className="size-4" /> : <Clapperboard className="size-4" />}
        </span>
        <div className="min-w-0">
          <div className="truncate font-medium">{rule.title}</div>
          <div className="truncate text-sm text-muted">
            {rule.channel_name ?? t("recordings.anyChannel")} · {t("recordings.toCome", { count: rule.scheduled })}
          </div>
        </div>
      </div>
      <div className="flex shrink-0 items-center gap-3">
        <label className="flex items-center gap-2 text-sm text-muted">
          <Toggle checked={rule.new_only} onChange={(v) => update.mutate({ id: rule.id, new_only: v }, onError)} label={t("recordings.newOnly")} />
          <span aria-hidden>{t("recordings.newOnly")}</span>
        </label>
        <Button variant="ghost" size="sm" icon={<X className="size-4" />} loading={remove.isPending} onClick={() => remove.mutate(rule.id, onError)}>
          {t("recordings.stopSeries")}
        </Button>
      </div>
    </li>
  );
}
