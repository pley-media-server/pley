import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Network } from "lucide-react";
import { errorMessage, isApiError } from "@/api/client";
import { useLinkTailscale, useMyTailscale, useUnlinkTailscale } from "@/api/tailscale";
import { useAuth } from "@/auth";
import { t } from "@/i18n";
import { Modal } from "@/components/Modal";
import { useToast } from "@/components/Toast";
import { Button, Card, CardTitle } from "@/components/ui";
import { formatAgo, formatDay } from "@/lib/format";
import { useWithConfirmation } from "./PasskeysCard";

/** What a sign-in or a link with Tailscale that didn't work says. */
export function tailscaleProblem(err: unknown): string {
  if (isApiError(err, 503)) return t("pages:tailscale.errors.unavailable");
  if (isApiError(err, 403)) {
    switch (err.code) {
      case "not_linked":
        return t("pages:tailscale.errors.notLinked");
      case "tailscale_not_here":
        return t("pages:tailscale.errors.notHere");
      case "tailscale_no_person":
        return t("pages:tailscale.errors.noPerson");
      case "tailscale_relays":
        return t("pages:tailscale.errors.relays");
      case "off":
        return t("pages:tailscale.errors.off");
    }
  }
  if (isApiError(err, 409)) {
    switch (err.code) {
      case "linked_elsewhere":
        return t("pages:tailscale.errors.linkedElsewhere");
      case "already_linked":
        return t("pages:tailscale.errors.alreadyLinked");
    }
  }
  return errorMessage(err);
}

/**
 * The account's link to a person on the server's tailnet: linked from one
 * of their devices there (after confirming who one is); unlinking signs out
 * everywhere else. Not for administrators, whom Tailscale doesn't sign in.
 */
export function TailscaleCard() {
  const { t } = useTranslation(["pages", "common"]);
  const user = useAuth();
  const toast = useToast();
  const mine = useMyTailscale(!user.managed);
  const link = useLinkTailscale();
  const unlink = useUnlinkTailscale();
  const { run, dialog } = useWithConfirmation();
  const [asking, setAsking] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const data = mine.data;
  if (user.managed || !data || (!data.enabled && !data.link)) return null;
  const linked = data.link;

  const onLink = () => {
    setError(null);
    run(
      () => link.mutateAsync().then(() => toast.success(t("tailscale.justLinked"))),
      (err) => setError(tailscaleProblem(err)),
    );
  };

  const onUnlink = () => {
    setAsking(false);
    setError(null);
    run(
      () => unlink.mutateAsync().then(() => toast.success(t("tailscale.unlinked"))),
      (err) => setError(errorMessage(err)),
    );
  };

  return (
    <Card>
      <CardTitle icon={<Network />}>{t("tailscale.title")}</CardTitle>
      {linked ? (
        <div className="flex flex-wrap items-center gap-3">
          <div className="min-w-0 flex-1">
            <p className="text-sm">{linked.login_name ? t("tailscale.linkedAs", { who: linked.login_name }) : t("tailscale.linked")}</p>
            <p className="text-xs text-subtle">
              {!data.enabled
                ? t("tailscale.off")
                : linked.last_used_at
                  ? t("tailscale.usedWhen", { when: formatAgo(linked.last_used_at) })
                  : t("tailscale.linkedOn", { date: formatDay(linked.created_at) })}
            </p>
          </div>
          <Button variant="outline" onClick={() => setAsking(true)} loading={unlink.isPending}>
            {t("tailscale.unlink")}
          </Button>
        </div>
      ) : data.here ? (
        <div className="flex flex-wrap items-center gap-3">
          <p className="min-w-0 flex-1 text-sm text-muted">{t("tailscale.intro", { who: data.here })}</p>
          <Button variant="primary" onClick={onLink} loading={link.isPending}>
            {t("tailscale.link")}
          </Button>
        </div>
      ) : (
        <p className="text-sm text-muted">{t("tailscale.notHere")}</p>
      )}
      {error ? (
        <p role="alert" className="mt-3 text-sm text-danger">
          {error}
        </p>
      ) : null}
      <Modal
        open={asking}
        onClose={() => setAsking(false)}
        title={t("tailscale.unlinkTitle")}
        size="sm"
        footer={
          <>
            <Button variant="ghost" onClick={() => setAsking(false)}>
              {t("common:actions.cancel")}
            </Button>
            <Button variant="danger" onClick={onUnlink}>
              {t("tailscale.unlink")}
            </Button>
          </>
        }
      >
        <p className="text-sm text-muted">{t("tailscale.unlinkHint")}</p>
      </Modal>
      {dialog}
    </Card>
  );
}
