import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Fingerprint, KeyRound } from "lucide-react";
import { errorMessage, isApiError } from "@/api/client";
import { atPublicAddress, confirmWithProvider, methodOf, useConfirmIdentity, useMySignIn } from "@/api/signIn";
import { useAuth } from "@/auth";
import { Modal } from "@/components/Modal";
import { Button, Field, Spinner, TextInput } from "@/components/ui";
import { getPasskey, passkeysSupported } from "@/lib/passkeys";
import { signInProblem } from "@/lib/signIn";
import { codeKind } from "@/lib/twoStep";
import { AuthDivider } from "./AuthLayout";

/**
 * Asks who is using this session before a change to how the account signs
 * in, in the ways the server says the account confirms with: its password
 * (and a code, with two-step sign-in), one of its passkeys, or signing in
 * again at the provider. The last two work at the server's public addresses
 * only. Back from the provider (`afterProvider`), an account with two-step
 * sign-in has its code left to give.
 */
export function ConfirmIdentity({
  open,
  onClose,
  onConfirmed,
  afterProvider = false,
}: {
  open: boolean;
  onClose: () => void;
  onConfirmed: () => void;
  afterProvider?: boolean;
}) {
  const { t } = useTranslation(["pages", "common"]);
  const user = useAuth();
  const mine = useMySignIn(open);
  const confirm = useConfirmIdentity();
  const [password, setPassword] = useState("");
  const [code, setCode] = useState("");
  const [error, setError] = useState<string | null>(null);
  /** The browser's passkey dialog is open, or the provider's page is loading. */
  const [asking, setAsking] = useState<"passkey" | "provider" | null>(null);

  const kinds = mine.data?.confirm_with ?? [];
  const here = atPublicAddress(mine.data?.public_addresses);
  const provider = methodOf(mine.data?.methods, "provider");
  const withPassword = !afterProvider && kinds.includes("password");
  const withPasskey = !afterProvider && kinds.includes("passkey") && here && passkeysSupported();
  const withProvider = !afterProvider && kinds.includes("provider") && here && !!provider;
  const withCode = afterProvider || (withPassword && user.two_step);
  /** Somewhere else, the account could: say where. */
  const elsewhere = !here && kinds.some((kind) => kind === "passkey" || kind === "provider") ? mine.data?.public_addresses[0] : undefined;
  const name = provider?.name ?? "";

  const done = () => {
    setPassword("");
    setCode("");
    setError(null);
    onConfirmed();
  };

  const onSubmit = (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    const body = afterProvider ? { code: code.trim() } : withCode ? { password, code: code.trim() } : { password };
    confirm.mutate(body, { onSuccess: done, onError: (err) => setError(confirmProblem(err, name)) });
  };

  const confirmWithPasskey = async () => {
    setError(null);
    setAsking("passkey");
    try {
      const answer = await getPasskey();
      if (answer) await confirm.mutateAsync({ passkey: answer }).then(done);
    } catch (err) {
      setError(confirmProblem(err, name));
    } finally {
      setAsking(null);
    }
  };

  /** Confirms at the provider's page, which comes back to Account. */
  const confirmAtProvider = () => {
    setError(null);
    setAsking("provider");
    confirmWithProvider().catch((err: unknown) => {
      setAsking(null);
      setError(confirmProblem(err, name));
    });
  };

  const busy = confirm.isPending || asking !== null;
  /** With a form, the other ways follow it, quiet, as on the sign-in page; without one, the first of them is the filled button. */
  const form = withPassword || afterProvider;
  const others = (
    <>
      {withPasskey ? (
        <Button
          variant={form ? "outline" : "primary"}
          className="w-full"
          icon={<Fingerprint className="size-4" />}
          onClick={() => void confirmWithPasskey()}
          loading={asking === "passkey"}
          disabled={busy}
        >
          {t("signIn.confirm.withPasskey")}
        </Button>
      ) : null}
      {withProvider ? (
        <Button
          variant={form || withPasskey ? "outline" : "primary"}
          className="w-full"
          icon={<KeyRound className="size-4" />}
          onClick={confirmAtProvider}
          loading={asking === "provider"}
          disabled={busy}
        >
          <span className="truncate">{t("signIn.confirm.withProvider", { name })}</span>
        </Button>
      ) : null}
    </>
  );
  const cancel = (
    <Button variant="ghost" onClick={onClose} disabled={busy}>
      {t("common:actions.cancel")}
    </Button>
  );

  return (
    <Modal open={open} onClose={onClose} title={t("signIn.confirm.title")} size="sm" locked={busy}>
      {mine.isPending ? (
        <div className="flex justify-center py-6">
          <Spinner />
        </div>
      ) : form ? (
        <form onSubmit={onSubmit} className="space-y-4">
          {afterProvider ? <p className="text-sm text-muted">{t("signIn.confirm.codeLeft")}</p> : null}
          {withPassword ? (
            <Field label={t("fields.yourPassword")} htmlFor="confirm-password">
              <TextInput
                id="confirm-password"
                type="password"
                autoComplete="current-password"
                data-autofocus
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                required
              />
            </Field>
          ) : null}
          {withCode ? (
            <Field label={t("fields.code")} htmlFor="confirm-code" hint={t("signIn.confirm.codeHint")}>
              <TextInput
                id="confirm-code"
                autoComplete="one-time-code"
                autoCapitalize="off"
                spellCheck={false}
                data-autofocus={afterProvider ? true : undefined}
                value={code}
                onChange={(e) => setCode(e.target.value)}
                required
              />
            </Field>
          ) : null}
          <Problem>{error}</Problem>
          <div className="flex justify-end gap-2">
            {cancel}
            <Button
              type="submit"
              variant="primary"
              loading={confirm.isPending && asking === null}
              disabled={busy || (withPassword && !password) || (withCode && !codeKind(code))}
            >
              {t("signIn.confirm.confirm")}
            </Button>
          </div>
          {withPasskey || withProvider ? (
            <>
              <AuthDivider>{t("login.or")}</AuthDivider>
              <div className="space-y-2">{others}</div>
            </>
          ) : null}
        </form>
      ) : withPasskey || withProvider ? (
        <div className="space-y-4">
          <Problem>{error}</Problem>
          <div className="space-y-2">{others}</div>
          <div className="flex justify-end">{cancel}</div>
        </div>
      ) : (
        <div className="space-y-4">
          {mine.isError ? (
            <Problem>{errorMessage(mine.error)}</Problem>
          ) : (
            <p className="text-sm text-muted">{elsewhere ? t("signIn.confirm.openAt", { address: elsewhere }) : t("signIn.confirm.noWay")}</p>
          )}
          <div className="flex justify-end">
            <Button onClick={onClose}>{t("common:actions.close")}</Button>
          </div>
        </div>
      )}
    </Modal>
  );
}

function Problem({ children }: { children: string | null }) {
  return children ? (
    <p role="alert" className="text-sm text-danger">
      {children}
    </p>
  ) : null;
}

/** What a confirmation that didn't work says: a wrong password is the server's to name. */
function confirmProblem(err: unknown, name: string): string {
  if (isApiError(err, 403) && err.code === "forbidden") return errorMessage(err);
  return signInProblem(err, name);
}

/**
 * Runs a change that takes a recent confirmation ([[ConfirmIdentity]]): when
 * the server asks for one, the dialog opens and the change runs again once
 * the person confirmed.
 */
export function useWithConfirmation() {
  const [pending, setPending] = useState<(() => void) | null>(null);
  const run = (action: () => Promise<unknown>, onError: (err: unknown) => void) => {
    action().catch((err: unknown) => {
      if (isApiError(err, 403) && err.code === "confirm") setPending(() => () => run(action, onError));
      else onError(err);
    });
  };
  const dialog = (
    <ConfirmIdentity
      open={pending !== null}
      onClose={() => setPending(null)}
      onConfirmed={() => {
        const again = pending;
        setPending(null);
        again?.();
      }}
    />
  );
  return { run, dialog };
}
