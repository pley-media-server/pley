import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api } from "./client";
import type { Id, Timestamp } from "./types";

/** What a webhook's body is: Pley's own signed JSON, or a service's message. */
export type WebhookFormat = "pley" | "discord" | "slack" | "telegram" | "ntfy" | "gotify";

export type WebhookEvent =
  | "playback.started"
  | "playback.paused"
  | "playback.resumed"
  | "playback.stopped"
  | "playback.watched"
  | "library.added"
  | "request.created"
  | "request.approved"
  | "request.declined"
  | "request.available"
  | "request.failed";

/** The events, by what they are about, in the order the settings list them. */
export const WEBHOOK_EVENT_GROUPS: { group: "playback" | "library" | "requests"; events: WebhookEvent[] }[] = [
  { group: "playback", events: ["playback.started", "playback.paused", "playback.resumed", "playback.stopped", "playback.watched"] },
  { group: "library", events: ["library.added"] },
  { group: "requests", events: ["request.created", "request.approved", "request.declined", "request.available", "request.failed"] },
];

export const WEBHOOK_EVENTS: WebhookEvent[] = WEBHOOK_EVENT_GROUPS.flatMap((g) => g.events);

/** What went wrong with a delivery: what happened, and what came from elsewhere as it came. */
export type DeliveryFailure =
  | { code: "unreachable"; why: string }
  | { code: "timeout" }
  | { code: "forbidden" }
  | { code: "refused"; status: number; message: string | null }
  | { code: "redirected"; status: number }
  | { code: "sealed" }
  | { code: "expired" }
  | { code: "dropped" }
  | { code: "disabled" }
  | { code: "changed" };

/** A webhook as the settings show it: its whole address, its headers' names alone. */
export interface Webhook {
  id: Id;
  name: string;
  format: WebhookFormat;
  /** Its address's scheme, host and port; `null` while the address can't be read with this server's key. */
  origin: string | null;
  /** Its whole address, which may hold the service's key; `null` with `origin`. */
  url: string | null;
  events: WebhookEvent[];
  /** The libraries and accounts it is limited to; `null`: all. */
  library_ids: Id[] | null;
  user_ids: Id[] | null;
  headers: string[];
  enabled: boolean;
  /** What it keeps sealed can be read with this server's key; when it can't, the address is typed again, which makes a new secret. */
  readable: boolean;
  /** The secret before the last rotation signs too until then. */
  previous_secret_until: Timestamp | null;
  created_at: Timestamp;
  updated_at: Timestamp;
  /** Its last delivery tried. */
  last: { delivered: boolean; at: Timestamp; status: number | null; error: DeliveryFailure | null } | null;
  /** Deliveries tried that failed one after another since the last one delivered. */
  failing: number;
  /** Deliveries waiting to be sent. */
  pending: number;
  /** What went wrong with the last attempt at one still waiting, which is tried again. */
  retrying: DeliveryFailure | null;
}

export interface WebhookList {
  webhooks: Webhook[];
  /** Webhooks can be added and sent: the server can use its secret.key. */
  available: boolean;
  max: number;
}

/** A new webhook, or one with a new secret: the secret, shown this once. */
export interface WebhookWithSecret extends Webhook {
  secret: string;
}

/** A webhook changed: with a new secret, shown this once, when the saved one couldn't be read and the address was typed again. */
export interface WebhookUpdated extends Webhook {
  secret?: string;
}

export interface WebhookDelivery {
  id: Id;
  event: WebhookEvent | "webhook.test";
  /** The webhook's format it was made for: one made for another isn't sent again. */
  format: WebhookFormat;
  /** One line saying what happened, in the server's language. */
  summary: string;
  /** What was sent. */
  body: string;
  test: boolean;
  created_at: Timestamp;
  state: "pending" | "delivered" | "failed";
  attempts: number;
  next_at: Timestamp | null;
  status: number | null;
  error: DeliveryFailure | null;
  duration_ms: number | null;
  done_at: Timestamp | null;
}

export interface WebhookTestResult {
  ok: boolean;
  status: number | null;
  ms: number;
  error: DeliveryFailure | null;
}

/** A header to send: its value left out keeps the saved one, while the address stays. */
export interface WebhookHeaderInput {
  name: string;
  value?: string;
}

export interface WebhookInput {
  name: string;
  format: WebhookFormat;
  url: string;
  events: WebhookEvent[];
  library_ids: Id[] | null;
  user_ids: Id[] | null;
  headers: WebhookHeaderInput[];
  enabled?: boolean;
}

/** What changes: a new `url` takes every header's value again. */
export type WebhookPatch = Partial<WebhookInput>;

export const webhookKeys = {
  all: ["webhooks"] as const,
  list: () => ["webhooks", "list"] as const,
  deliveries: (id: Id) => ["webhooks", id, "deliveries"] as const,
  // Apart from the others: nothing that changes a webhook changes it.
  example: (format: WebhookFormat, event: WebhookEvent) => ["webhook-example", format, event] as const,
};

/** The webhooks; asked again every few seconds while deliveries wait, to see them go, and now and then otherwise. */
export function useWebhooks() {
  return useQuery({
    queryKey: webhookKeys.list(),
    queryFn: () => api.get<WebhookList>("/api/webhooks"),
    refetchInterval: (query) => (query.state.data?.webhooks.some((w) => w.enabled && w.pending > 0) ? 5000 : 15000),
  });
}

export function useCreateWebhook() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (input: WebhookInput) => api.post<WebhookWithSecret>("/api/webhooks", input),
    onSuccess: () => qc.invalidateQueries({ queryKey: webhookKeys.all }),
  });
}

export function useUpdateWebhook() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({ id, patch }: { id: Id; patch: WebhookPatch }) => api.patch<WebhookUpdated>(`/api/webhooks/${id}`, patch),
    onSuccess: () => qc.invalidateQueries({ queryKey: webhookKeys.all }),
  });
}

export function useDeleteWebhook() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (id: Id) => api.del<void>(`/api/webhooks/${id}`),
    onSuccess: () => qc.invalidateQueries({ queryKey: webhookKeys.all }),
  });
}

export function useRotateWebhookSecret() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (id: Id) => api.post<WebhookWithSecret>(`/api/webhooks/${id}/secret`),
    onSuccess: () => qc.invalidateQueries({ queryKey: webhookKeys.all }),
  });
}

/**
 * A test sent now: to a saved webhook (`id`, with the format, name and
 * headers the form has; a header without a value keeps the saved one, and
 * no `headers` sends the saved ones), or, without `id`, to the address and
 * headers typed, unsigned.
 */
export function useTestWebhook() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({ id, ...body }: { id?: Id; name?: string; format?: WebhookFormat; url?: string; headers?: WebhookHeaderInput[] }) =>
      api.post<WebhookTestResult>(id ? `/api/webhooks/${id}/test` : "/api/webhooks/test", body),
    onSuccess: (_, { id }) => {
      if (id) void qc.invalidateQueries({ queryKey: webhookKeys.all });
    },
  });
}

/** What a webhook of `format` would send about `event`, with made-up titles. */
export function useWebhookExample(format: WebhookFormat, event: WebhookEvent) {
  return useQuery({
    queryKey: webhookKeys.example(format, event),
    queryFn: () => api.get<{ body: string }>(`/api/webhooks/example?format=${format}&event=${event}`),
    // The one before stays until the next is here, or the form would jump.
    placeholderData: keepPreviousData,
  });
}

/** Webhook `id`'s last deliveries, newest first; asked again every few seconds while something waits. */
export function useWebhookDeliveries(id: Id | null) {
  return useQuery({
    queryKey: webhookKeys.deliveries(id ?? 0),
    queryFn: () => api.get<WebhookDelivery[]>(`/api/webhooks/${id}/deliveries`),
    enabled: id !== null,
    refetchInterval: (query) => (query.state.data?.some((d) => d.state === "pending") ? 5000 : 30000),
  });
}

export function useRedeliver() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({ id, delivery }: { id: Id; delivery: Id }) => api.post<void>(`/api/webhooks/${id}/deliveries/${delivery}/retry`),
    onSuccess: () => qc.invalidateQueries({ queryKey: webhookKeys.all }),
  });
}
