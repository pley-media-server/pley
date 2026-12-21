import { useState } from "react";
import { Trans, useTranslation } from "react-i18next";
import { CircleAlert, CircleCheck, Info } from "lucide-react";
import { errorMessage } from "@/api/client";
import { useSaveSettings, useSettings, useTailscale } from "@/api/hooks";
import type { TailscaleStatus } from "@/api/types";
import { useToast } from "@/components/Toast";
import { Badge, Button, Card, TextInput, Toggle } from "@/components/ui";
import { Row } from "./SettingsForm";

/** What Tailscale on the server's computer is doing, as the card says it. */
function stateLine(status: TailscaleStatus): "running" | "noName" | "needsLogin" | "stopped" | "unavailable" | "nowhere" {
  if (status.state === "running") return status.name ? "running" : "noName";
  if (status.state === "needs_login") return "needsLogin";
  if (status.state === "stopped") return "stopped";
  return status.socket ? "unavailable" : "nowhere";
}

/**
 * The server on its owner's tailnet (Settings → Network): what Tailscale on
 * this computer says, the addresses Pley's apps are told (they move to one
 * when the server's saved address stops answering), whether they are told
 * the tailnet's at all, and an address Pley can't see for itself. Pley only
 * reads Tailscale's settings, so HTTPS on the tailnet is a command to run.
 */
export function TailscaleNetwork() {
  const { t } = useTranslation(["settings", "common"]);
  const settings = useSettings();
  const status = useTailscale();
  const save = useSaveSettings();
  const toast = useToast();
  const [draft, setDraft] = useState<string | null>(null);
  const on = settings.data?.tailscale;
  // A server from before the setting.
  if (on === undefined || !status.data) return null;

  const saved = settings.data?.tailscale_address ?? "";
  const address = draft ?? saved;
  const saveSettings = (body: { tailscale?: boolean; tailscale_address?: string }, done?: () => void) =>
    save.mutate(body, {
      onSuccess: () => {
        toast.success(t("common:states.saved"));
        void status.refetch();
        done?.();
      },
      onError: (e) => toast.error(errorMessage(e)),
    });
  const s = status.data;
  const line = stateLine(s);
  const tailnet = s.addresses.filter((a) => a.network === "tailscale");

  return (
    <Card className="space-y-4">
      <div>
        <h3 className="text-base font-semibold">{t("tailnet.title")}</h3>
        <p className="mt-0.5 text-sm text-muted">{t("tailnet.description")}</p>
      </div>

      <p className="flex items-start gap-2 text-sm">
        {line === "running" ? <CircleCheck className="mt-0.5 size-4 shrink-0 text-success" /> : <Info className="mt-0.5 size-4 shrink-0 text-muted" />}
        <span>
          <Trans
            t={t}
            i18nKey={`tailnet.state.${line}`}
            values={{ name: s.name ?? "", socket: s.socket ?? "" }}
            components={{ code: <code className="font-mono text-xs" /> }}
          />
        </span>
      </p>

      <Row label={t("tailnet.tell.label")} hint={t("tailnet.tell.hint")}>
        <Toggle checked={on} disabled={save.isPending} onChange={(v) => saveSettings({ tailscale: v })} label={t("tailnet.tell.label")} />
      </Row>

      <div className="space-y-1.5">
        <h4 className="text-sm font-medium">{t("tailnet.told.title")}</h4>
        {s.addresses.length ? (
          <ul className="space-y-1 text-sm">
            {s.addresses.map((a) => (
              <li key={a.url} className="flex flex-wrap items-center gap-x-2 gap-y-0.5">
                <span className="font-mono text-xs">{a.url}</span>
                <Badge tone={a.network === "tailscale" ? "info" : "neutral"}>{t(`tailnet.network.${a.network}`)}</Badge>
              </li>
            ))}
          </ul>
        ) : (
          <p className="text-xs text-subtle">{t("tailnet.told.none")}</p>
        )}
        {on && !tailnet.length ? (
          <p className="flex items-start gap-2 text-xs text-danger">
            <CircleAlert className="mt-px size-3.5 shrink-0" />
            <span>{t("tailnet.told.noTailnet")}</span>
          </p>
        ) : null}
      </div>

      {s.serve_url ? (
        <p className="text-xs text-muted">
          <Trans t={t} i18nKey="tailnet.https.served" values={{ url: s.serve_url }} components={{ address: <span className="font-mono" /> }} />
        </p>
      ) : s.state === "running" && s.serve_port !== null ? (
        <p className="text-xs text-muted">
          <Trans
            t={t}
            i18nKey={s.https ? "tailnet.https.command" : "tailnet.https.certificates"}
            values={{ port: s.serve_port }}
            components={{ code: <code className="font-mono" /> }}
          />
        </p>
      ) : null}

      <Row label={t("tailnet.address.label")} htmlFor="tailnet-address" hint={t("tailnet.address.hint")}>
        <div className="flex gap-2">
          <TextInput
            id="tailnet-address"
            value={address}
            placeholder="https://nas.tail1234.ts.net"
            disabled={!on}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => {
              // Its own: the network settings' form isn't saved by it.
              if (e.key === "Enter") {
                e.preventDefault();
                saveSettings({ tailscale_address: address.trim() }, () => setDraft(null));
              }
            }}
            autoCapitalize="none"
            autoCorrect="off"
            spellCheck={false}
            className="min-w-0 flex-1 font-mono text-xs"
          />
          <Button
            size="sm"
            disabled={!on || save.isPending || address.trim() === saved}
            onClick={() => saveSettings({ tailscale_address: address.trim() }, () => setDraft(null))}
          >
            {t("common:actions.save")}
          </Button>
        </div>
      </Row>
    </Card>
  );
}
