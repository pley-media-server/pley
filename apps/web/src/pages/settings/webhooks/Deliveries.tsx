import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Check, ChevronDown, CircleCheck, CircleX, Clock, Copy, History, RotateCw } from "lucide-react";
import { errorMessage } from "@/api/client";
import { useRedeliver, useWebhookDeliveries, type Webhook, type WebhookDelivery } from "@/api/webhooks";
import { Modal } from "@/components/Modal";
import { useToast } from "@/components/Toast";
import { Badge, Button, EmptyState, PageSpinner } from "@/components/ui";
import { copyText } from "@/lib/clipboard";
import { cn } from "@/lib/cn";
import { formatAgo, formatRelative, formatTimestamp } from "@/lib/format";
import { TipButton, TipIcon, useEventLabel, useFailureText } from "./common";

/** What was sent to `webhook` lately, newest first, and how each went. */
export function DeliveriesModal({ webhook, onClose }: { webhook: Webhook; onClose: () => void }) {
  const { t } = useTranslation(["settings", "common"]);
  const deliveries = useWebhookDeliveries(webhook.id);
  const list = deliveries.data ?? [];
  return (
    <Modal open onClose={onClose} size="xl" align="top" title={t("webhooks.log.title", { name: webhook.name })}>
      <p className="mb-4 text-sm text-muted">{t("webhooks.log.subtitle", { origin: webhook.origin ?? webhook.name })}</p>
      {deliveries.isPending ? (
        <PageSpinner />
      ) : deliveries.isError ? (
        <EmptyState
          title={t("webhooks.log.couldntLoad")}
          description={errorMessage(deliveries.error)}
          action={<Button onClick={() => void deliveries.refetch()}>{t("common:actions.retry")}</Button>}
        />
      ) : list.length === 0 ? (
        <EmptyState icon={<History />} title={t("webhooks.log.empty")} description={t("webhooks.log.emptyHint")} />
      ) : (
        <ul className="divide-y divide-border overflow-hidden rounded-lg border border-border">
          {list.map((d) => (
            <DeliveryRow key={d.id} webhook={webhook} delivery={d} />
          ))}
        </ul>
      )}
    </Modal>
  );
}

function DeliveryRow({ webhook, delivery: d }: { webhook: Webhook; delivery: WebhookDelivery }) {
  const { t } = useTranslation(["settings", "common"]);
  const label = useEventLabel();
  const failureText = useFailureText();
  const toast = useToast();
  const again = useRedeliver();
  const [open, setOpen] = useState(false);
  const [copied, setCopied] = useState(false);
  const Icon = d.state === "delivered" ? CircleCheck : d.state === "failed" ? CircleX : Clock;
  const tone = d.state === "delivered" ? "text-success" : d.state === "failed" ? "text-danger" : "text-warning";
  const details = [
    // A failure says its status itself.
    d.status && !d.error ? `HTTP ${d.status}` : null,
    d.duration_ms !== null && d.state !== "pending" ? t("webhooks.result.ms", { ms: d.duration_ms }) : null,
    d.attempts > 1 || d.state === "pending" ? t("webhooks.log.attempts", { count: d.attempts }) : null,
    d.state === "pending" && d.next_at ? t("webhooks.log.nextTry", { when: formatRelative(d.next_at) }) : null,
  ].filter(Boolean);
  const pretty = (() => {
    try {
      return JSON.stringify(JSON.parse(d.body), null, 2);
    } catch {
      return d.body;
    }
  })();
  return (
    <li className="bg-surface">
      <div className="flex items-start gap-3 px-4 py-3">
        <TipIcon label={t(`webhooks.log.${d.state}`)} className={cn("mt-0.5 shrink-0", tone)}>
          <Icon className={cn("size-5", d.state === "pending" && "animate-pulse")} />
        </TipIcon>
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
            <span className="text-sm font-medium">{label(d.event)}</span>
            {d.test ? <Badge tone="info">{t("webhooks.log.test")}</Badge> : null}
            <span className="text-xs text-subtle" title={formatTimestamp(d.created_at)}>
              {formatAgo(d.created_at)}
            </span>
          </div>
          <p className="mt-0.5 truncate text-sm text-muted" title={d.summary}>
            {d.summary}
          </p>
          {d.error ? <p className={cn("mt-1 break-words text-xs", d.state === "pending" ? "text-fg/80" : "text-danger")}>{failureText(d.error)}</p> : null}
          {details.length ? <p className="mt-1 text-xs tabular-nums text-subtle">{details.join(" · ")}</p> : null}
        </div>
        <div className="flex shrink-0 items-center gap-1">
          {d.state === "failed" && webhook.enabled && d.format === webhook.format ? (
            <Button
              size="sm"
              variant="ghost"
              icon={<RotateCw className="size-3.5" />}
              loading={again.isPending}
              onClick={() =>
                again.mutate(
                  { id: webhook.id, delivery: d.id },
                  { onSuccess: () => toast.success(t("webhooks.log.sentAgain")), onError: (err) => toast.error(errorMessage(err)) },
                )
              }
            >
              {t("webhooks.log.sendAgain")}
            </Button>
          ) : null}
          <TipButton label={open ? t("webhooks.log.hide") : t("webhooks.log.show")} size="sm" aria-expanded={open} onClick={() => setOpen((o) => !o)}>
            <ChevronDown className={cn("size-4 transition-transform", open && "rotate-180")} />
          </TipButton>
        </div>
      </div>
      {open ? (
        <div className="relative border-t border-border bg-surface-2/60 px-4 py-3">
          <TipButton
            label={copied ? t("common:actions.copied") : t("common:actions.copy")}
            size="sm"
            className="absolute right-3 top-2"
            onClick={() =>
              void copyText(pretty).then((ok) => {
                if (!ok) return;
                setCopied(true);
                window.setTimeout(() => setCopied(false), 1500);
              })
            }
          >
            {copied ? <Check className="size-4 text-success" /> : <Copy className="size-4" />}
          </TipButton>
          <pre className="max-h-80 overflow-auto whitespace-pre-wrap break-all pr-10 font-mono text-xs leading-relaxed text-fg/90">{pretty}</pre>
        </div>
      ) : null}
    </li>
  );
}
