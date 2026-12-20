import { useState } from "react";
import { Link } from "react-router";
import { CircleDot, Clapperboard, ListVideo, Play, RefreshCw, Repeat, Trash2, TriangleAlert, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { errorMessage } from "@/api/client";
import { currentLocale } from "@/i18n";
import {
  recordingError,
  useDeleteRecording,
  useDeleteRule,
  useRecordingRules,
  useRecordings,
  useUpdateRule,
  type Recording,
  type RecordingRule,
} from "@/api/livetv";
import { useAuth } from "@/auth";
import { ConfirmModal } from "@/components/Modal";
import { useToast } from "@/components/Toast";
import { Badge, Button, buttonClass, EmptyState, Skeleton, Toggle } from "@/components/ui";
import { formatBytes } from "@/lib/format";
import { itemUrl } from "@/lib/urls";
import { formatGuideDay, formatSpan, useNow } from "./common";

/** Live TV's recordings: under way, to come (conflicts said), series, and those done or failed. */
export function Recordings() {
  const { t } = useTranslation(["livetv", "common"]);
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
  const done = list.filter((r) => r.state === "done" || r.state === "failed");
  if (!list.length && !rules.data.length) {
    return <EmptyState icon={<CircleDot />} title={t("recordings.emptyTitle")} description={t("recordings.emptyHint")} />;
  }
  return (
    <div className="space-y-8">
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
  const [deleting, setDeleting] = useState(false);
  const episode =
    r.season != null && r.episode != null
      ? t("program.episode", { season: r.season, episode: r.episode })
      : r.episode != null
        ? t("program.episodeOnly", { episode: r.episode })
        : null;
  const owners = r.owners?.filter((o) => o.username).map((o) => o.username) ?? [];
  const failed = r.state === "failed";
  const onDone = { onError: (err: unknown) => toast.error(recordingError(err)) };
  const removeLabel =
    r.state === "recording" ? t("recordings.stop") : r.state === "scheduled" ? t("recordings.cancel") : t("recordings.remove");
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
        {r.state === "done" && r.bytes ? <p className="mt-1 text-xs tabular-nums text-subtle">{formatBytes(r.bytes)}</p> : null}
        {owners.length && user.is_admin ? <p className="mt-1 text-xs text-subtle">{t("recordings.askedBy", { names: new Intl.ListFormat(currentLocale(), { type: "conjunction" }).format(owners) })}</p> : null}
      </div>
      <div className="flex shrink-0 items-center gap-2">
        {r.state === "done" && r.item_id != null ? (
          <Link to={itemUrl(r.item_id)} className={buttonClass("primary", "sm")}>
            <Play className="size-4 fill-current" /> {t("recordings.play")}
          </Link>
        ) : null}
        <Button
          variant="ghost"
          size="sm"
          icon={<X className="size-4" />}
          loading={remove.isPending && !remove.variables?.file}
          onClick={() => remove.mutate({ id: r.id }, onDone)}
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
        <Toggle checked={rule.new_only} onChange={(v) => update.mutate({ id: rule.id, new_only: v }, onError)} label={t("recordings.newOnly")} />
        <Button variant="ghost" size="sm" icon={<X className="size-4" />} loading={remove.isPending} onClick={() => remove.mutate(rule.id, onError)}>
          {t("recordings.stopSeries")}
        </Button>
      </div>
    </li>
  );
}
