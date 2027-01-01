import { useState } from "react";
import { useTranslation } from "react-i18next";
import { CircleAlert, History, Pencil, Plus, Send, Trash2, Webhook as WebhookIcon } from "lucide-react";
import { errorMessage } from "@/api/client";
import { useLibraries, useUsers } from "@/api/hooks";
import {
  useDeleteWebhook,
  useTestWebhook,
  useUpdateWebhook,
  useWebhooks,
  WEBHOOK_EVENT_GROUPS,
  type Webhook,
} from "@/api/webhooks";
import { ConfirmModal } from "@/components/Modal";
import { useToast } from "@/components/Toast";
import { Badge, Button, Card, EmptyState, PageSpinner, Toggle } from "@/components/ui";
import { cn } from "@/lib/cn";
import { formatAgo } from "@/lib/format";
import { useDocumentTitle } from "@/lib/hooks";
import { FormatIcon, PRESETS, TestResultLine, TipButton, useEventLabel, useFailureText, type Preset } from "./webhooks/common";
import { DeliveriesModal } from "./webhooks/Deliveries";
import { WebhookFormModal } from "./webhooks/WebhookForm";

/** Settings → Webhooks: what other services are told of what happens on Pley. */
export function WebhooksSettings() {
  const { t } = useTranslation(["settings", "common"]);
  useDocumentTitle(t("webhooks.title"));
  const webhooks = useWebhooks();
  const remove = useDeleteWebhook();
  const toast = useToast();
  const [form, setForm] = useState<{ webhook: Webhook | null; preset: Preset } | null>(null);
  const [log, setLog] = useState<Webhook | null>(null);
  const [removing, setRemoving] = useState<Webhook | null>(null);

  if (webhooks.isPending) return <PageSpinner />;
  // Only while there is nothing to show: a poll that fails mustn't close the form, or a secret shown once.
  if (webhooks.isLoadingError) {
    return (
      <EmptyState
        title={t("webhooks.couldntLoad")}
        description={errorMessage(webhooks.error)}
        action={<Button onClick={() => void webhooks.refetch()}>{t("common:actions.retry")}</Button>}
      />
    );
  }
  const { webhooks: list, available, max } = webhooks.data;
  const full = list.length >= max;

  return (
    <div className="space-y-5 pb-20">
      <div className="flex flex-wrap items-end justify-between gap-3">
        <div className="max-w-2xl">
          <h2 className="flex items-center gap-2 text-lg font-semibold">
            {t("webhooks.title")}
            <Badge tone="info">{t("webhooks.beta")}</Badge>
          </h2>
          <p className="text-sm text-muted">{t("webhooks.description")}</p>
        </div>
        {list.length ? (
          <Button
            variant="primary"
            icon={<Plus className="size-4" />}
            disabled={!available || full}
            title={full ? t("webhooks.atMost", { max }) : undefined}
            onClick={() => setForm({ webhook: null, preset: "discord" })}
          >
            {t("webhooks.add")}
          </Button>
        ) : null}
      </div>

      {!available ? (
        <Card className="flex items-start gap-3 border-danger/40 bg-danger/5">
          <CircleAlert className="mt-0.5 size-5 shrink-0 text-danger" />
          <p className="text-sm">{t("webhooks.unavailable")}</p>
        </Card>
      ) : null}

      {list.length === 0 ? (
        <Card className="px-5 py-8 sm:px-8">
          <div className="mx-auto max-w-2xl text-center">
            <span className="mx-auto mb-3 flex size-12 items-center justify-center rounded-full bg-accent/10 text-accent">
              <WebhookIcon className="size-6" />
            </span>
            <h3 className="text-lg font-semibold">{t("webhooks.empty.title")}</h3>
            <p className="mx-auto mt-1 max-w-md text-sm text-muted">{t("webhooks.empty.description")}</p>
          </div>
          <ul className="mx-auto mt-6 grid max-w-3xl gap-2 sm:grid-cols-2 lg:grid-cols-3">
            {[...PRESETS, "pley" as const].map((preset) => (
              <li key={preset} className={cn(preset === "pley" && "sm:col-span-2 lg:col-span-3")}>
                <button
                  type="button"
                  disabled={!available}
                  onClick={() => setForm({ webhook: null, preset })}
                  className={cn(
                    "flex h-full w-full items-center gap-3 rounded-lg border bg-surface p-3 text-left transition-colors hover:border-accent/60 hover:bg-accent/5 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent disabled:opacity-50",
                    preset === "pley" ? "border-dashed border-border-strong" : "border-border",
                  )}
                >
                  <FormatIcon preset={preset} size="sm" />
                  <span className="min-w-0">
                    <span className="block text-sm font-medium">{t(`webhooks.formats.${preset}.name`)}</span>
                    <span className="line-clamp-2 block text-xs text-subtle">{t(`webhooks.formats.${preset}.hint`)}</span>
                  </span>
                </button>
              </li>
            ))}
          </ul>
        </Card>
      ) : (
        <ul className="space-y-3">
          {list.map((w) => (
            <li key={w.id}>
              <WebhookCard webhook={w} onEdit={() => setForm({ webhook: w, preset: w.format })} onLog={() => setLog(w)} onRemove={() => setRemoving(w)} />
            </li>
          ))}
        </ul>
      )}
      {full ? <p className="text-xs text-subtle">{t("webhooks.atMost", { max })}</p> : null}

      {form ? (
        <WebhookFormModal key={form.webhook?.id ?? form.preset} webhook={list.find((w) => w.id === form.webhook?.id) ?? form.webhook} preset={form.preset} onClose={() => setForm(null)} />
      ) : null}
      {log ? <DeliveriesModal webhook={list.find((w) => w.id === log.id) ?? log} onClose={() => setLog(null)} /> : null}
      <ConfirmModal
        open={removing !== null}
        onClose={() => setRemoving(null)}
        title={t("webhooks.list.removeTitle", { name: removing?.name ?? "" })}
        message={t("webhooks.list.removeMessage")}
        confirmLabel={t("common:actions.remove")}
        danger
        loading={remove.isPending}
        onConfirm={() =>
          removing &&
          remove.mutate(removing.id, {
            onSuccess: () => {
              toast.success(t("webhooks.list.removed", { name: removing.name }));
              setRemoving(null);
            },
            onError: (err) => toast.error(errorMessage(err)),
          })
        }
      />
    </div>
  );
}

/** A webhook: where it goes, what it's sent, how its deliveries go, and what can be done with it. */
function WebhookCard({ webhook: w, onEdit, onLog, onRemove }: { webhook: Webhook; onEdit: () => void; onLog: () => void; onRemove: () => void }) {
  const { t } = useTranslation(["settings", "common"]);
  const label = useEventLabel();
  const failureText = useFailureText();
  const libraries = useLibraries();
  const users = useUsers();
  const update = useUpdateWebhook();
  const test = useTestWebhook();
  // How a test went is said until the webhook changes: it was of the webhook as it was.
  const [testedAt, setTestedAt] = useState(w.updated_at);
  const toast = useToast();

  // A whole group by its name, else its events one by one.
  const chips = WEBHOOK_EVENT_GROUPS.flatMap(({ group, events }) => {
    const chosen = events.filter((e) => w.events.includes(e));
    if (chosen.length === events.length && events.length > 1) return [t(`webhooks.groups.${group}`)];
    return chosen.map((e) => label(e, true));
  });
  // What it is limited to, by name; those removed since, counted, as it hears nothing of them.
  const named = (ids: number[], names: { id: number; name: string }[] | undefined, gone: "librariesGone" | "usersGone") => {
    if (!names) return "";
    const found = ids.map((id) => names.find((n) => n.id === id)?.name).filter((n): n is string => !!n);
    const shown = found.length > 2 ? [`${found.slice(0, 2).join(", ")} ${t("webhooks.list.more", { count: found.length - 2 })}`] : found;
    const missing = ids.length - found.length;
    return [...shown, ...(missing > 0 ? [t(`webhooks.list.${gone}`, { count: missing })] : [])].join(", ");
  };
  const limits = [
    w.library_ids !== null ? named(w.library_ids, libraries.data, "librariesGone") : null,
    w.user_ids !== null ? named(w.user_ids, users.data, "usersGone") : null,
  ].filter(Boolean);

  let health: { tone: "success" | "danger" | "warning" | "neutral"; text: string; pulse?: boolean };
  if (!w.readable) health = { tone: "danger", text: t("webhooks.list.unreadable") };
  else if (!w.enabled) health = { tone: "neutral", text: t("webhooks.list.off") };
  else if (w.pending > 0 && w.retrying)
    health = { tone: "warning", text: `${failureText(w.retrying)} · ${t("webhooks.list.waiting", { count: w.pending })}`, pulse: true };
  else if (w.failing > 0 && w.last?.error)
    health = { tone: "danger", text: `${failureText(w.last.error)} · ${t("webhooks.list.failedInARow", { count: w.failing })}` };
  else if (w.pending > 0) health = { tone: "warning", text: t("webhooks.list.waiting", { count: w.pending }), pulse: true };
  else if (w.last?.delivered) health = { tone: "success", text: t("webhooks.list.delivered", { when: formatAgo(w.last.at) }) };
  else health = { tone: "neutral", text: t("webhooks.list.nothingYet") };

  return (
    <Card className={cn("p-4 transition-opacity sm:p-5", !w.enabled && "opacity-70")}>
      {/* On a phone the switch and actions get a row of their own, under what the webhook is. */}
      <div className="flex flex-wrap items-start gap-x-4 gap-y-3">
        <span className="hidden sm:block">
          <FormatIcon preset={w.format} />
        </span>
        <div className="min-w-0 flex-1 basis-60">
          <div className="flex flex-wrap items-center gap-2">
            <h3 className="truncate font-semibold">{w.name}</h3>
            <Badge>{t(`webhooks.formats.${w.format}.name`)}</Badge>
          </div>
          {w.origin ? (
            <div className="mt-0.5 truncate font-mono text-xs text-subtle" title={w.origin}>
              {w.origin}
            </div>
          ) : null}
          <div className="mt-3 flex flex-wrap items-center gap-1.5">
            {chips.map((chip) => (
              <span key={chip} className="rounded-full bg-fg/[0.06] px-2 py-0.5 text-xs text-fg/80">
                {chip}
              </span>
            ))}
            {limits.length ? <span className="text-xs text-subtle">· {limits.join(" · ")}</span> : null}
          </div>
          <p
            className={cn(
              "mt-3 flex items-start gap-2 text-xs",
              health.tone === "danger" ? "text-danger" : health.tone === "success" ? "text-muted" : "text-subtle",
            )}
          >
            <span
              className={cn(
                "mt-1 size-2 shrink-0 rounded-full",
                health.tone === "success" && "bg-success",
                health.tone === "danger" && "bg-danger",
                health.tone === "warning" && "bg-warning",
                health.tone === "neutral" && "bg-fg/25",
                health.pulse && "animate-pulse",
              )}
            />
            <span className="min-w-0 break-words">{health.text}</span>
          </p>
          {testedAt === w.updated_at && (test.data || test.isError) ? (
            <div role="status" className="mt-2 text-xs">
              <TestResultLine result={test.data} error={test.isError ? errorMessage(test.error) : null} />
            </div>
          ) : null}
        </div>
        <div className="flex w-full items-center justify-between gap-2 border-t border-border pt-3 sm:w-auto sm:justify-end sm:border-0 sm:pt-0">
          <Toggle
            checked={w.enabled}
            disabled={update.isPending}
            label={t(w.enabled ? "webhooks.list.turnOff" : "webhooks.list.turnOn", { name: w.name })}
            onChange={(enabled) => update.mutate({ id: w.id, patch: { enabled } }, { onError: (err) => toast.error(errorMessage(err)) })}
          />
          <div className="flex">
            <TipButton
              label={t("webhooks.list.test", { name: w.name })}
              tip={t("webhooks.form.test")}
              size="sm"
              disabled={!w.readable || test.isPending}
              onClick={() => {
                setTestedAt(w.updated_at);
                test.mutate({ id: w.id });
              }}
            >
              <Send className={cn("size-4", test.isPending && "animate-pulse")} />
            </TipButton>
            <TipButton label={t("webhooks.list.deliveries", { name: w.name })} tip={t("webhooks.list.deliveriesTip")} size="sm" onClick={onLog}>
              <History className="size-4" />
            </TipButton>
            <TipButton label={t("webhooks.list.edit", { name: w.name })} tip={t("common:actions.edit")} size="sm" onClick={onEdit}>
              <Pencil className="size-4" />
            </TipButton>
            <TipButton
              label={t("webhooks.list.remove", { name: w.name })}
              tip={t("common:actions.remove")}
              size="sm"
              onClick={onRemove}
              className="hover:text-danger"
            >
              <Trash2 className="size-4" />
            </TipButton>
          </div>
        </div>
      </div>
    </Card>
  );
}
