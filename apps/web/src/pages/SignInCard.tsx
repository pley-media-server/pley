import { useEffect, useState, type FormEvent, type ReactNode } from "react";
import { useSearchParams } from "react-router";
import { useTranslation } from "react-i18next";
import { useQueryClient } from "@tanstack/react-query";
import { Fingerprint, KeyRound, LockKeyhole, Network, ShieldCheck, type LucideIcon } from "lucide-react";
import { appKeys } from "@/api/apps";
import { errorMessage } from "@/api/client";
import { compatibilityTokenKeys } from "@/api/compatibilityTokens";
import { useChangePassword, useTwoStep } from "@/api/hooks";
import {
  atPublicAddress,
  linkProvider,
  useAddPasskey,
  useLinkTailscale,
  useMySignIn,
  useRemovePasskey,
  useUnlinkProvider,
  useUnlinkTailscale,
  type MyMethod,
  type Passkey,
} from "@/api/signIn";
import { useAuth } from "@/auth";
import { ConfirmModal, Modal } from "@/components/Modal";
import { useToast } from "@/components/Toast";
import { Badge, Button, Card, CardTitle, Field, Skeleton, TextInput, touchTarget } from "@/components/ui";
import { formatAgo } from "@/lib/format";
import { passkeysSupported } from "@/lib/passkeys";
import { passwordProblem } from "@/lib/passwords";
import { signInProblem } from "@/lib/signIn";
import { ConfirmIdentity, useWithConfirmation } from "./ConfirmIdentity";
import { TwoStepDialog } from "./TwoStepDialog";

/** One way to sign in: what it is, where the account stands with it, and the one thing to do about it. */
function MethodRow({
  icon: Icon,
  title,
  status,
  action,
  children,
}: {
  icon: LucideIcon;
  title: string;
  status: ReactNode;
  action?: ReactNode;
  /** What the account has of it, under the row (its passkeys). */
  children?: ReactNode;
}) {
  return (
    <li className="px-3 py-2.5">
      <div className="flex items-center gap-3">
        <Icon className="size-5 shrink-0 text-subtle" aria-hidden />
        <div className="min-w-0 flex-1">
          <div className="truncate text-sm font-medium">{title}</div>
          <div className="text-xs text-subtle">{status}</div>
        </div>
        {action}
      </div>
      {children}
    </li>
  );
}

/** A row while the list loads, as tall as the rows that take its place. */
function LoadingRow() {
  return (
    <li className="flex items-center gap-3 px-3 py-2.5">
      <Skeleton className="size-5 shrink-0" />
      <div className="flex-1 space-y-1.5 py-0.5">
        <Skeleton className="h-3.5 w-28" />
        <Skeleton className="h-3 w-16" />
      </div>
      <Skeleton className="h-8 w-20" />
    </li>
  );
}

/** What the card asks before doing it: removing a passkey, or unlinking. */
type Asking = { kind: "passkey"; passkey: Passkey } | { kind: "provider"; name: string } | { kind: "tailscale" };

/**
 * How the account signs in, in one list: its password, two-step sign-in,
 * and the other ways the server has on (passkeys, the sign-in provider,
 * Tailscale), each with what the account has of it and one thing to do.
 * Adding or removing a way asks who is using the session first.
 */
export function SignInCard() {
  const { t } = useTranslation(["pages", "common"]);
  const user = useAuth();
  const toast = useToast();
  const mine = useMySignIn(!user.managed);
  const twoStep = useTwoStep(!user.managed);
  const addPasskey = useAddPasskey();
  const removePasskey = useRemovePasskey();
  const unlinkProvider = useUnlinkProvider();
  const linkTailscale = useLinkTailscale();
  const unlinkTailscale = useUnlinkTailscale();
  const { run, dialog } = useWithConfirmation();
  const [params, setParams] = useSearchParams();
  const [error, setError] = useState<string | null>(null);
  const [asking, setAsking] = useState<Asking | null>(null);
  const [dialogOpen, setDialogOpen] = useState<"password" | "two-step" | "two-step-setup" | null>(null);
  /** Going to the provider's page to link. */
  const [leaving, setLeaving] = useState(false);
  // Back from the provider's page: what it was for, said once.
  const outcome = params.get("provider");
  /** Why it didn't work there, said until the next change. */
  const [failure, setFailure] = useState(() => params.get("provider_error"));
  /** Back from confirming at the provider, with the account's code still to give. */
  const [finishing, setFinishing] = useState(() => outcome === "second_step");

  const methods = mine.data?.methods;
  const providerName = methods?.find((method) => method.kind === "provider")?.name;
  const returned = outcome !== null || params.has("provider_error");
  useEffect(() => {
    if (!returned) return;
    if (outcome === "linked") toast.success(t("signIn.justLinked"));
    else if (outcome === "confirmed") toast.success(t("signIn.confirm.done"));
    setParams(
      (current) => {
        current.delete("provider");
        current.delete("provider_error");
        return current;
      },
      { replace: true },
    );
  }, [returned, outcome, setParams, toast, t]);

  if (user.managed) return null;

  const here = atPublicAddress(mine.data?.public_addresses);
  const address = mine.data?.public_addresses[0];
  /** Does `action` once the person confirmed who they are; `name` is in what a failure says. */
  const change = (action: () => Promise<unknown>, name?: string) => {
    setError(null);
    setFailure(null);
    setAsking(null);
    run(action, (err) => setError(signInProblem(err, name)));
  };

  const row = (method: MyMethod): ReactNode => {
    switch (method.kind) {
      case "password":
        return (
          <MethodRow
            key="password"
            icon={LockKeyhole}
            title={t("fields.password")}
            status={method.set ? t("signIn.password.set") : t("signIn.password.none")}
            action={
              method.set ? (
                <Button size="sm" variant="outline" className={touchTarget} aria-label={t("signIn.password.title")} onClick={() => setDialogOpen("password")}>
                  {t("signIn.change")}
                </Button>
              ) : null
            }
          />
        );
      case "passkey": {
        const supported = passkeysSupported();
        return (
          <MethodRow
            key="passkey"
            icon={Fingerprint}
            title={t("signIn.passkeys.title")}
            status={
              !here && address
                ? t("signIn.passkeys.openAt", { address })
                : !supported
                  ? t("signIn.passkeys.unsupported")
                  : method.passkeys.length
                    ? t("signIn.passkeys.count", { count: method.passkeys.length })
                    : t("signIn.passkeys.none")
            }
            action={
              here && supported ? (
                <Button
                  size="sm"
                  variant="outline"
                  className={touchTarget}
                  // A word, as the other rows' buttons: the row says what it adds, and stays whole on a phone.
                  aria-label={t("signIn.passkeys.add")}
                  loading={addPasskey.isPending}
                  onClick={() => change(() => addPasskey.mutateAsync().then((added) => added && toast.success(t("signIn.passkeys.added"))))}
                >
                  {t("common:actions.add")}
                </Button>
              ) : null
            }
          >
            {method.passkeys.length ? (
              <ul className="mt-2 space-y-1 pl-8">
                {method.passkeys.map((passkey) => (
                  <li key={passkey.id} className="flex items-center gap-2">
                    <div className="flex min-w-0 flex-1 flex-wrap items-center gap-x-2 text-sm">
                      <span className="truncate">{passkey.name}</span>
                      {passkey.backed_up ? <Badge>{t("signIn.passkeys.synced")}</Badge> : null}
                      <span className="text-xs text-subtle">
                        {passkey.last_used_at
                          ? t("signIn.lastUsed", { when: formatAgo(passkey.last_used_at) })
                          : t("signIn.neverUsed")}
                      </span>
                    </div>
                    <Button
                      size="sm"
                      variant="ghost"
                      className={touchTarget}
                      aria-label={t("signIn.passkeys.removeNamed", { name: passkey.name })}
                      loading={removePasskey.isPending && removePasskey.variables === passkey.id}
                      onClick={() => setAsking({ kind: "passkey", passkey })}
                    >
                      {t("common:actions.remove")}
                    </Button>
                  </li>
                ))}
              </ul>
            ) : null}
          </MethodRow>
        );
      }
      case "provider": {
        const { name, link } = method;
        return (
          <MethodRow
            key="provider"
            icon={KeyRound}
            title={name}
            status={
              link
                ? [link.shown_as ?? t("signIn.linked"), link.last_used_at ? t("signIn.lastUsed", { when: formatAgo(link.last_used_at) }) : null]
                    .filter(Boolean)
                    .join(" · ")
                : !here && address
                  ? t("signIn.openAtToLink", { address })
                  : t("signIn.notLinked")
            }
            action={
              link ? (
                <Button
                  size="sm"
                  variant="outline"
                  className={touchTarget}
                  aria-label={t("signIn.unlinkNamed", { name })}
                  loading={unlinkProvider.isPending}
                  onClick={() => setAsking({ kind: "provider", name })}
                >
                  {t("signIn.unlink")}
                </Button>
              ) : here ? (
                <Button
                  size="sm"
                  variant="outline"
                  className={touchTarget}
                  aria-label={t("signIn.linkNamed", { name })}
                  loading={leaving}
                  onClick={() =>
                    change(() => {
                      setLeaving(true);
                      return linkProvider().catch((err: unknown) => {
                        setLeaving(false);
                        throw err;
                      });
                    }, name)
                  }
                >
                  {t("signIn.link")}
                </Button>
              ) : null
            }
          />
        );
      }
      case "tailscale": {
        const { link, here: device } = method;
        return (
          <MethodRow
            key="tailscale"
            icon={Network}
            title="Tailscale"
            status={
              link
                ? [
                    link.login_name ?? t("signIn.linked"),
                    link.here ? t("signIn.tailscale.thisDevice") : null,
                    link.last_used_at ? t("signIn.lastUsed", { when: formatAgo(link.last_used_at) }) : null,
                  ]
                    .filter(Boolean)
                    .join(" · ")
                : device
                  ? t("signIn.tailscale.here", { who: device })
                  : t("signIn.tailscale.openAt")
            }
            action={
              link ? (
                <Button
                  size="sm"
                  variant="outline"
                  className={touchTarget}
                  aria-label={t("signIn.unlinkNamed", { name: "Tailscale" })}
                  loading={unlinkTailscale.isPending}
                  onClick={() => setAsking({ kind: "tailscale" })}
                >
                  {t("signIn.unlink")}
                </Button>
              ) : device ? (
                <Button
                  size="sm"
                  variant="outline"
                  className={touchTarget}
                  aria-label={t("signIn.linkNamed", { name: "Tailscale" })}
                  loading={linkTailscale.isPending}
                  onClick={() => change(() => linkTailscale.mutateAsync().then(() => toast.success(t("signIn.justLinked"))), "Tailscale")}
                >
                  {t("signIn.link")}
                </Button>
              ) : null
            }
          />
        );
      }
    }
  };

  const on = !!twoStep.data?.enabled;
  const twoStepRow = (
    <MethodRow
      key="two-step"
      icon={ShieldCheck}
      title={t("twoStep.title")}
      status={
        // As tall as the words that take its place.
        twoStep.isPending ? (
          <Skeleton className="my-0.5 h-3 w-16" />
        ) : on ? (
          t("signIn.twoStep.on", { count: twoStep.data?.recovery_codes_left ?? 0 })
        ) : (
          t("signIn.twoStep.off")
        )
      }
      action={
        <Button
          size="sm"
          variant="outline"
          className={touchTarget}
          aria-label={on ? t("signIn.twoStep.manage") : t("twoStepSetup.setUpTitle")}
          onClick={() => setDialogOpen(on ? "two-step" : "two-step-setup")}
        >
          {on ? t("signIn.manage") : t("twoStep.setUp")}
        </Button>
      }
    />
  );

  const confirming =
    asking?.kind === "passkey"
      ? {
          title: t("signIn.passkeys.removeTitle", { name: asking.passkey.name }),
          label: t("common:actions.remove"),
          onConfirm: () => {
            const { id } = asking.passkey;
            change(() => removePasskey.mutateAsync(id).then(() => toast.success(t("signIn.passkeys.removed"))));
          },
        }
      : asking?.kind === "provider"
        ? {
            title: t("signIn.unlinkTitle", { name: asking.name }),
            label: t("signIn.unlink"),
            onConfirm: () => change(() => unlinkProvider.mutateAsync().then(() => toast.success(t("signIn.unlinked"))), asking.name),
          }
        : asking?.kind === "tailscale"
          ? {
              title: t("signIn.unlinkTitle", { name: "Tailscale" }),
              label: t("signIn.unlink"),
              onConfirm: () => change(() => unlinkTailscale.mutateAsync().then(() => toast.success(t("signIn.unlinked"))), "Tailscale"),
            }
          : null;

  // The provider's name is in what a failure there says: it waits for the list.
  const problem = error ?? (failure && methods ? signInProblem(failure, providerName) : null);

  return (
    <Card>
      <CardTitle icon={<KeyRound />}>{t("signIn.title")}</CardTitle>
      {mine.isPending ? (
        // The password and two-step sign-in, which every account has rows for.
        <ul className="divide-y divide-fg/[0.05] rounded-md border border-border" aria-busy="true" aria-label={t("common:states.loading")}>
          <LoadingRow />
          <LoadingRow />
        </ul>
      ) : mine.isError ? (
        <p className="text-sm text-danger">{errorMessage(mine.error)}</p>
      ) : (
        <ul className="divide-y divide-fg/[0.05] rounded-md border border-border">
          {/* Two-step sign-in follows the password, which it most often comes after. */}
          {mine.data.methods.flatMap((method) => (method.kind === "password" ? [row(method), twoStepRow] : [row(method)]))}
        </ul>
      )}
      {problem ? (
        <p role="alert" className="mt-3 text-sm text-danger">
          {problem}
        </p>
      ) : null}
      <ConfirmModal
        open={confirming !== null}
        onClose={() => setAsking(null)}
        onConfirm={() => confirming?.onConfirm()}
        title={confirming?.title ?? ""}
        message={t("signIn.signsOutElsewhere")}
        confirmLabel={confirming?.label}
        danger
      />
      <PasswordDialog open={dialogOpen === "password"} onClose={() => setDialogOpen(null)} />
      <TwoStepDialog
        open={dialogOpen === "two-step" || dialogOpen === "two-step-setup"}
        start={dialogOpen === "two-step-setup" ? "setup" : undefined}
        onClose={() => setDialogOpen(null)}
      />
      {dialog}
      <ConfirmIdentity
        open={finishing}
        afterProvider
        onClose={() => setFinishing(false)}
        onConfirmed={() => {
          setFinishing(false);
          toast.success(t("signIn.confirm.done"));
        }}
      />
    </Card>
  );
}

/** A new password, with the current one. It signs the account out everywhere else. */
function PasswordDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
  const { t } = useTranslation(["pages", "common"]);
  const toast = useToast();
  const qc = useQueryClient();
  const change = useChangePassword();
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [confirm, setConfirm] = useState("");
  const [error, setError] = useState<string | null>(null);

  const close = () => {
    setCurrent("");
    setNext("");
    setConfirm("");
    setError(null);
    onClose();
  };

  const onSubmit = (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    const problem = passwordProblem(next);
    if (problem) return setError(problem);
    if (next !== confirm) return setError(t("account.password.noMatch"));
    change.mutate(
      { current_password: current, new_password: next },
      {
        onSuccess: () => {
          toast.success(t("account.password.changed"));
          // A new password signs the account's apps out, and ends its tokens for other apps.
          void qc.invalidateQueries({ queryKey: appKeys.mine });
          void qc.invalidateQueries({ queryKey: compatibilityTokenKeys.mine });
          close();
        },
        // The server says which: the current password, or the new one.
        onError: (err) => setError(errorMessage(err)),
      },
    );
  };

  return (
    <Modal open={open} onClose={close} title={t("signIn.password.title")} size="sm" locked={change.isPending}>
      <form onSubmit={onSubmit} className="space-y-4">
        <Field label={t("account.password.current")} htmlFor="pw-current">
          <TextInput
            id="pw-current"
            type="password"
            autoComplete="current-password"
            data-autofocus
            value={current}
            onChange={(e) => setCurrent(e.target.value)}
            required
          />
        </Field>
        <Field label={t("account.password.new")} htmlFor="pw-new">
          <TextInput id="pw-new" type="password" autoComplete="new-password" value={next} onChange={(e) => setNext(e.target.value)} required />
        </Field>
        <Field label={t("account.password.confirm")} htmlFor="pw-confirm">
          <TextInput
            id="pw-confirm"
            type="password"
            autoComplete="new-password"
            value={confirm}
            onChange={(e) => setConfirm(e.target.value)}
            required
          />
        </Field>
        {/* What changing it does, by the button that does it. */}
        <p className="text-xs text-subtle">{t("signIn.signsOutElsewhere")}</p>
        {error ? (
          <p role="alert" className="text-sm text-danger">
            {error}
          </p>
        ) : null}
        <div className="flex justify-end gap-2">
          <Button variant="ghost" onClick={close} disabled={change.isPending}>
            {t("common:actions.cancel")}
          </Button>
          <Button type="submit" variant="primary" loading={change.isPending} disabled={!current || !next || !confirm}>
            {t("signIn.password.title")}
          </Button>
        </div>
      </form>
    </Modal>
  );
}
