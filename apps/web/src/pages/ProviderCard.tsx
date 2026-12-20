import { useEffect, useState } from "react";
import { useSearchParams } from "react-router";
import { useTranslation } from "react-i18next";
import { KeyRound } from "lucide-react";
import { errorMessage } from "@/api/client";
import { linkProvider, useMyProvider, useUnlinkProvider } from "@/api/provider";
import { useAuth } from "@/auth";
import { t } from "@/i18n";
import { Modal } from "@/components/Modal";
import { useToast } from "@/components/Toast";
import { Button, Card, CardTitle } from "@/components/ui";
import { formatAgo, formatDay } from "@/lib/format";
import { ConfirmIdentity, providerCallProblem, useWithConfirmation } from "./PasskeysCard";

/** What a sign-in at the provider that didn't work says, by the `provider_error` the server sent back. */
export function providerProblem(code: string): string {
  switch (code) {
    case "expired":
      return t("pages:provider.errors.expired");
    case "denied":
      return t("pages:provider.errors.denied");
    case "unavailable":
      return t("pages:provider.errors.unavailable");
    case "off":
      return t("pages:provider.errors.off");
    case "busy":
      return t("pages:provider.errors.busy");
    case "not_linked":
      return t("pages:provider.errors.notLinked");
    case "disabled":
      return t("pages:provider.errors.disabled");
    case "signed_out":
      return t("pages:provider.errors.signedOut");
    case "linked_elsewhere":
      return t("pages:provider.errors.linkedElsewhere");
    case "already_linked":
      return t("pages:provider.errors.alreadyLinked");
    case "taken":
      return t("pages:provider.errors.taken");
    case "invite":
      return t("pages:provider.errors.invite");
    case "not_for_administrators":
      return t("pages:provider.errors.notForAdministrators");
    default:
      return t("pages:provider.errors.refused");
  }
}

/**
 * The account's link to the server's sign-in provider: linking it (after
 * confirming who one is) goes to the provider's page and back here, as
 * confirming with it does; unlinking signs out everywhere else.
 */
export function ProviderCard() {
  const { t } = useTranslation(["pages", "common"]);
  const user = useAuth();
  const toast = useToast();
  const mine = useMyProvider();
  const unlink = useUnlinkProvider();
  const { run, dialog } = useWithConfirmation();
  const [params, setParams] = useSearchParams();
  const [going, setGoing] = useState(false);
  const [asking, setAsking] = useState(false);
  // Back from the provider's page: what it was for, said once.
  const outcome = params.get("provider");
  /** Back from confirming at the provider, with the account's second step still to give. */
  const [finishing, setFinishing] = useState(() => outcome === "second_step");
  const failure = params.get("provider_error");
  const [error, setError] = useState<string | null>(() => (failure ? providerProblem(failure) : null));
  const name = mine.data?.provider?.name ?? "";

  useEffect(() => {
    if (!outcome && !failure) return;
    if (outcome === "linked") toast.success(t("provider.justLinked"));
    else if (outcome === "confirmed") toast.success(t("provider.confirmed"));
    setParams(
      (current) => {
        current.delete("provider");
        current.delete("provider_error");
        return current;
      },
      { replace: true },
    );
  }, [outcome, failure, setParams, toast, t]);

  if (user.managed || !mine.data?.provider) return null;
  const link = mine.data.link;

  const onLink = () => {
    setError(null);
    run(
      () => {
        setGoing(true);
        return linkProvider().catch((err: unknown) => {
          setGoing(false);
          throw err;
        });
      },
      (err) => setError(providerCallProblem(err)),
    );
  };

  const onUnlink = () => {
    setAsking(false);
    setError(null);
    run(
      () => unlink.mutateAsync().then(() => toast.success(t("provider.unlinked"))),
      (err) => setError(errorMessage(err)),
    );
  };

  return (
    <Card>
      <CardTitle icon={<KeyRound />}>{t("provider.title")}</CardTitle>
      {link ? (
        <div className="flex flex-wrap items-center gap-3">
          <div className="min-w-0 flex-1">
            <p className="text-sm">
              {link.shown_as ? t("provider.linkedAs", { name, who: link.shown_as }) : t("provider.linked", { name })}
            </p>
            <p className="text-xs text-subtle">
              {link.last_used_at
                ? t("provider.usedWhen", { when: formatAgo(link.last_used_at) })
                : t("provider.linkedOn", { date: formatDay(link.created_at) })}
            </p>
          </div>
          <Button variant="outline" onClick={() => setAsking(true)} loading={unlink.isPending}>
            {t("provider.unlink")}
          </Button>
        </div>
      ) : (
        <div className="flex flex-wrap items-center gap-3">
          <p className="min-w-0 flex-1 text-sm text-muted">{t("provider.intro", { name })}</p>
          <Button variant="primary" onClick={onLink} loading={going}>
            {t("provider.link")}
          </Button>
        </div>
      )}
      {error ? (
        <p role="alert" className="mt-3 text-sm text-danger">
          {error}
        </p>
      ) : null}
      <Modal
        open={asking}
        onClose={() => setAsking(false)}
        title={t("provider.unlinkTitle", { name })}
        size="sm"
        footer={
          <>
            <Button variant="ghost" onClick={() => setAsking(false)}>
              {t("common:actions.cancel")}
            </Button>
            <Button variant="danger" onClick={onUnlink}>
              {t("provider.unlink")}
            </Button>
          </>
        }
      >
        <p className="text-sm text-muted">{t("provider.unlinkHint", { name })}</p>
      </Modal>
      {dialog}
      <ConfirmIdentity
        open={finishing}
        afterProvider
        onClose={() => setFinishing(false)}
        onConfirmed={() => {
          setFinishing(false);
          toast.success(t("provider.confirmed"));
        }}
      />
    </Card>
  );
}
