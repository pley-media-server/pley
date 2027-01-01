import { useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Bell, BellRing, Braces, Check, CircleAlert, CircleCheck, Copy, Hash, House, MessagesSquare, Send, type LucideIcon } from "lucide-react";
import type { DeliveryFailure, WebhookEvent, WebhookFormat, WebhookTestResult } from "@/api/webhooks";
import { useToast } from "@/components/Toast";
import { useTooltip } from "@/components/Tooltip";
import { Button, IconButton, type IconButtonProps } from "@/components/ui";
import { copyText } from "@/lib/clipboard";
import { cn } from "@/lib/cn";

/** Where a webhook starts from: a format, or Home Assistant, which takes Pley's own. */
export type Preset = WebhookFormat | "homeassistant";

interface FormatLook {
  icon: LucideIcon;
  /** The tile's colors, the theme's: Pley's own format in its accent, the services alike, told apart by their icons. */
  tile: string;
  /** What its address looks like. */
  placeholder: string;
  /** What a new one is sent to begin with. */
  events: WebhookEvent[];
}

const SERVICE_TILE = "bg-surface-3 text-fg/85";
const CHAT_EVENTS: WebhookEvent[] = ["library.added", "request.created", "request.available"];
const PHONE_EVENTS: WebhookEvent[] = ["library.added", "request.created", "request.available", "request.failed"];

export const LOOKS: Record<Preset, FormatLook> = {
  pley: {
    icon: Braces,
    tile: "bg-accent/15 text-accent",
    placeholder: "https://example.com/hooks/pley",
    events: ["playback.started", "playback.stopped", "library.added", "request.created"],
  },
  homeassistant: {
    icon: House,
    tile: SERVICE_TILE,
    placeholder: "http://homeassistant.local:8123/api/webhook/…",
    events: ["playback.started", "playback.paused", "playback.resumed", "playback.stopped"],
  },
  discord: { icon: MessagesSquare, tile: SERVICE_TILE, placeholder: "https://discord.com/api/webhooks/…", events: CHAT_EVENTS },
  slack: { icon: Hash, tile: SERVICE_TILE, placeholder: "https://hooks.slack.com/services/…", events: CHAT_EVENTS },
  telegram: {
    icon: Send,
    tile: SERVICE_TILE,
    placeholder: "https://api.telegram.org/bot…/sendMessage?chat_id=…",
    events: CHAT_EVENTS,
  },
  ntfy: { icon: BellRing, tile: SERVICE_TILE, placeholder: "https://ntfy.sh/…", events: PHONE_EVENTS },
  gotify: { icon: Bell, tile: SERVICE_TILE, placeholder: "https://gotify.example.com/message?token=…", events: PHONE_EVENTS },
};

/** The services a new webhook starts from, chat services first; Pley's own format comes after them. */
export const PRESETS: Preset[] = ["discord", "slack", "telegram", "ntfy", "gotify", "homeassistant"];

export function formatOf(preset: Preset): WebhookFormat {
  return preset === "homeassistant" ? "pley" : preset;
}

/** A format's or preset's icon on its tile. */
export function FormatIcon({ preset, size = "md" }: { preset: Preset; size?: "sm" | "md" }) {
  const { icon: Icon, tile } = LOOKS[preset];
  return (
    <span className={cn("flex shrink-0 items-center justify-center rounded-lg", tile, size === "md" ? "size-11" : "size-9")} aria-hidden>
      <Icon className={size === "md" ? "size-5" : "size-4"} />
    </span>
  );
}

/** An icon button whose name shows above it: `tip` where its label, which says what it acts on, is too long to. */
export function TipButton({ label, tip: short, ...rest }: IconButtonProps & { tip?: string }) {
  const { trigger, tip } = useTooltip(short ?? label, { side: "top" });
  return (
    <>
      <IconButton {...rest} {...trigger} label={label} title={undefined} />
      {tip}
    </>
  );
}

/** An icon that says something by itself, its name above it on hover. */
export function TipIcon({ label, className, children }: { label: string; className?: string; children: ReactNode }) {
  const { trigger, tip } = useTooltip(label, { side: "top" });
  return (
    <>
      <span {...trigger} role="img" aria-label={label} className={className}>
        {children}
      </span>
      {tip}
    </>
  );
}

/** What a webhook sends, laid out to read, with a button that copies it. */
export function JsonBody({ body, className }: { body: string; className?: string }) {
  const { t } = useTranslation("common");
  const [copied, setCopied] = useState(false);
  const pretty = (() => {
    try {
      return JSON.stringify(JSON.parse(body), null, 2);
    } catch {
      return body;
    }
  })();
  return (
    <div className="relative">
      <TipButton
        label={copied ? t("actions.copied") : t("actions.copy")}
        size="sm"
        className="absolute -top-1 right-0"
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
      <pre className={cn("max-h-80 overflow-auto whitespace-pre-wrap break-all pr-10 font-mono text-xs leading-relaxed text-fg/90", className)}>{pretty}</pre>
    </div>
  );
}

/** What went wrong, in the reader's language; what came from elsewhere as it came. */
export function useFailureText() {
  const { t } = useTranslation("settings");
  return (failure: DeliveryFailure): string => {
    switch (failure.code) {
      case "unreachable":
        return t("webhooks.failure.unreachable", { why: failure.why });
      case "refused":
        return failure.message
          ? t("webhooks.failure.refusedSaid", { status: failure.status, message: failure.message })
          : t("webhooks.failure.refused", { status: failure.status });
      case "redirected":
        return t("webhooks.failure.redirected", { status: failure.status });
      default:
        return t(`webhooks.failure.${failure.code}`);
    }
  };
}

/** An event's name: "Playback starts", or a short one for chips ("Starts"). */
export function useEventLabel() {
  const { t } = useTranslation("settings");
  return (event: WebhookEvent | "webhook.test", short = false) => t(`webhooks.events.${event}.${short ? "short" : "label"}`);
}

/**
 * Whether `url` goes over plain http to what may be the internet: not this
 * computer, a private or link-local address, nor a name of the home network
 * (`.local`, `.lan`, `.home.arpa`, `.internal`, or one without a dot).
 */
export function plainHttpBeyondHome(url: string): boolean {
  let parsed: URL;
  try {
    parsed = new URL(url.trim());
  } catch {
    return false;
  }
  if (parsed.protocol !== "http:") return false;
  const host = parsed.hostname.toLowerCase().replace(/^\[|\]$/g, "");
  if (!host.includes(".") && !host.includes(":")) return false;
  if (/\.(local|lan|home|home\.arpa|internal|localdomain)$/.test(host) || host === "localhost") return false;
  const v4 = host.match(/^(\d+)\.(\d+)\.(\d+)\.(\d+)$/);
  if (v4) {
    const [a, b] = [Number(v4[1]), Number(v4[2])];
    return !(a === 10 || a === 127 || (a === 172 && b >= 16 && b <= 31) || (a === 192 && b === 168) || (a === 169 && b === 254) || (a === 100 && b >= 64 && b <= 127));
  }
  if (host.includes(":")) return !(host === "::1" || /^f[cd]/.test(host) || /^fe[89ab]/.test(host));
  return true;
}

/** How a test went, on one line. */
export function TestResultLine({ result, error }: { result?: WebhookTestResult; error?: string | null }) {
  const { t } = useTranslation("settings");
  const failureText = useFailureText();
  if (error) {
    return (
      <span className="flex items-start gap-1.5 text-danger">
        <CircleAlert className="mt-px size-3.5 shrink-0" />
        <span className="break-words">{error}</span>
      </span>
    );
  }
  if (!result) return null;
  if (result.ok) {
    return (
      <span className="flex items-start gap-1.5 text-success">
        <CircleCheck className="mt-px size-3.5 shrink-0" />
        <span>
          {t("webhooks.result.delivered")}
          <span className="text-subtle">
            {" "}
            {result.status ? `HTTP ${result.status} · ` : ""}
            {t("webhooks.result.ms", { ms: result.ms })}
          </span>
        </span>
      </span>
    );
  }
  return (
    <span className="flex items-start gap-1.5 text-danger">
      <CircleAlert className="mt-px size-3.5 shrink-0" />
      <span className="break-words">{result.error ? failureText(result.error) : t("webhooks.result.failed")}</span>
    </span>
  );
}

/** A signing secret, shown this once, with how a receiver checks it. */
export function SecretPanel({ secret }: { secret: string }) {
  const { t } = useTranslation(["settings", "common"]);
  const toast = useToast();
  const [copied, setCopied] = useState(false);
  const copy = () =>
    void copyText(secret).then((ok) => {
      if (!ok) return toast.error(t("webhooks.secretShown.notCopied"));
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1500);
    });
  return (
    <div className="space-y-3 rounded-lg border border-accent/40 bg-accent/5 p-4">
      <div>
        <h4 className="text-sm font-semibold">{t("webhooks.secretShown.title")}</h4>
        <p className="mt-0.5 text-sm text-muted">{t("webhooks.secretShown.text")}</p>
      </div>
      <div className="flex items-center gap-2 rounded-md border border-border bg-surface-2 py-1 pl-3 pr-1">
        <input
          readOnly
          value={secret}
          aria-label={t("webhooks.form.secret")}
          onFocus={(e) => e.target.select()}
          className="min-w-0 flex-1 bg-transparent font-mono text-xs text-fg outline-none"
        />
        <Button size="sm" variant="ghost" icon={copied ? <Check className="size-4 text-success" /> : <Copy className="size-4" />} onClick={copy}>
          {copied ? t("common:actions.copied") : t("common:actions.copy")}
        </Button>
      </div>
      <pre className="overflow-x-auto rounded-md bg-surface-2 px-3 py-2 font-mono text-xs leading-relaxed text-muted">
        <span className="text-subtle">{"// npm install standardwebhooks"}</span>
        {"\nimport { Webhook } from \"standardwebhooks\";\nconst event = new Webhook(secret).verify(body, headers);"}
      </pre>
    </div>
  );
}
