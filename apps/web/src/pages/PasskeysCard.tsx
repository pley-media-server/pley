import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Fingerprint, Trash2 } from "lucide-react";
import { errorMessage, isApiError } from "@/api/client";
import { useAddPasskey, usePasskeys, useRemovePasskey, useConfirmIdentity, type Passkey } from "@/api/passkeys";
import { confirmWithProvider, useMyProvider } from "@/api/provider";
import { useAuth } from "@/auth";
import { t } from "@/i18n";
import { Modal } from "@/components/Modal";
import { useToast } from "@/components/Toast";
import { Badge, Button, Card, CardTitle, Field, TextInput } from "@/components/ui";
import { formatAgo, formatDay } from "@/lib/format";
import { alreadyOnDevice, getPasskey, passkeysSupported } from "@/lib/passkeys";
import { codeKind } from "@/lib/twoStep";

/** What a passkey's error says to the person: the server's words, or plainer ones for the passkey's own cases. */
export function passkeyProblem(err: unknown): string {
  if (isApiError(err) && err.code === "not_a_sign_in_address") return t("pages:passkeys.notHere");
  if (isApiError(err) && err.code === "passkey_refused") return t("pages:passkeys.refused");
  if (alreadyOnDevice(err)) return t("pages:passkeys.alreadyOnDevice");
  if (err instanceof DOMException) return t("pages:passkeys.browserRefused");
  return errorMessage(err);
}

/** What starting a link or a confirmation at the provider that didn't work says. */
export function providerCallProblem(err: unknown): string {
  if (isApiError(err) && err.code === "not_for_administrators") return t("pages:provider.errors.notForAdministrators");
  return errorMessage(err);
}

/** What a confirmation's error says: a server that requires two-step sign-in asks an account whose second step is a passkey for it. */
function confirmProblem(err: unknown): string {
  if (isApiError(err) && err.code === "passkey") return t("pages:passkeys.passkeyNeeded");
  return errorMessage(err);
}

/**
 * Asks who is using this session before a change to how the account signs
 * in: its password (and a code, with two-step sign-in), or one of its
 * passkeys. An account without a password has only its passkeys. After
 * signing in again at the provider (`afterProvider`), only the second step
 * is left: a code, or a passkey.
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
  const confirm = useConfirmIdentity();
  const [password, setPassword] = useState("");
  const [code, setCode] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [asking, setAsking] = useState(false);
  const withPassword = user.has_password && !afterProvider;
  const withPasskey = !!user.passkeys && passkeysSupported();
  /** The sign-in provider the account is linked to: signing in there again confirms too (once). */
  const linkedProvider = useMyProvider(open && !!user.provider && !afterProvider).data?.provider;
  const provider = afterProvider ? undefined : linkedProvider;
  const [leaving, setLeaving] = useState(false);

  const done = () => {
    setPassword("");
    setCode("");
    setError(null);
    onConfirmed();
  };

  const onSubmit = (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    const body = afterProvider ? { code: code.trim() } : user.two_step ? { password, code: code.trim() } : { password };
    confirm.mutate(body, { onSuccess: done, onError: (err) => setError(confirmProblem(err)) });
  };

  const confirmWithPasskey = async () => {
    setError(null);
    setAsking(true);
    try {
      const answer = await getPasskey();
      if (answer) await confirm.mutateAsync({ passkey: answer }).then(done);
    } catch (err) {
      setError(passkeyProblem(err));
    } finally {
      setAsking(false);
    }
  };

  /** Confirms at the provider's page, which comes back to Account. */
  const confirmAtProvider = () => {
    setError(null);
    setLeaving(true);
    confirmWithProvider().catch((err: unknown) => {
      setLeaving(false);
      setError(providerCallProblem(err));
    });
  };

  const providerButton = provider ? (
    <Button variant="ghost" onClick={confirmAtProvider} loading={leaving}>
      {t("provider.confirmWith", { name: provider.name })}
    </Button>
  ) : null;
  /** After the provider, an account with an authenticator app gives its code; one without, a passkey. */
  const withCode = afterProvider && !!user.two_step;

  return (
    <Modal open={open} onClose={onClose} title={t("passkeys.confirmTitle")} size="sm" locked={confirm.isPending || asking || leaving}>
      <p className="mb-4 text-sm text-muted">
        {withCode
          ? t("passkeys.secondStepCode")
          : afterProvider
            ? t("passkeys.secondStepPasskey")
            : withPassword
              ? t("passkeys.confirmHint")
              : withPasskey
                ? t("passkeys.confirmWithPasskey")
                : t("passkeys.confirmAnotherWay")}
      </p>
      {withPassword || withCode ? (
        <form onSubmit={onSubmit} className="space-y-3">
          {withPassword ? (
            <Field label={t("fields.yourPassword")} htmlFor="confirm-password">
              <TextInput
                id="confirm-password"
                type="password"
                autoComplete="current-password"
                autoFocus
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                required
              />
            </Field>
          ) : null}
          {user.two_step ? (
            <Field label={t("fields.code")} htmlFor="confirm-code" hint={t("passkeys.codeHint")}>
              <TextInput
                id="confirm-code"
                autoComplete="one-time-code"
                autoCapitalize="off"
                spellCheck={false}
                value={code}
                onChange={(e) => setCode(e.target.value)}
                required
              />
            </Field>
          ) : null}
          {error ? <p className="text-sm text-danger">{error}</p> : null}
          <div className="flex flex-wrap items-center justify-end gap-2">
            {providerButton}
            {withPasskey ? (
              <Button variant="ghost" onClick={() => void confirmWithPasskey()} loading={asking}>
                {t("passkeys.usePasskeyInstead")}
              </Button>
            ) : null}
            <Button
              type="submit"
              variant="primary"
              loading={confirm.isPending && !asking}
              disabled={(withPassword && !password) || (user.two_step && !codeKind(code))}
            >
              {t("passkeys.confirm")}
            </Button>
          </div>
        </form>
      ) : (
        <div className="space-y-3">
          {error ? <p className="text-sm text-danger">{error}</p> : null}
          <div className="flex flex-wrap justify-end gap-2">
            {providerButton}
            {withPasskey ? (
              <Button variant="primary" onClick={() => void confirmWithPasskey()} loading={asking || confirm.isPending}>
                {t("passkeys.usePasskey")}
              </Button>
            ) : null}
          </div>
        </div>
      )}
    </Modal>
  );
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

function PasskeyRow({ passkey, onRemove }: { passkey: Passkey; onRemove: () => void }) {
  const { t } = useTranslation("pages");
  return (
    <li className="flex items-center gap-3 py-3">
      <Fingerprint className="size-5 shrink-0 text-muted" aria-hidden />
      <div className="min-w-0 flex-1">
        <p className="flex flex-wrap items-center gap-2 text-sm font-medium">
          <span className="truncate">{passkey.name}</span>
          {passkey.backed_up ? <Badge>{t("passkeys.synced")}</Badge> : null}
        </p>
        <p className="truncate text-xs text-subtle">
          {passkey.last_used_at
            ? t("passkeys.usedAt", { host: passkey.rp_id, when: formatAgo(passkey.last_used_at) })
            : t("passkeys.addedAt", { host: passkey.rp_id, date: formatDay(passkey.created_at) })}
        </p>
      </div>
      <Button variant="ghost" size="sm" onClick={onRemove} title={t("passkeys.remove")} aria-label={t("passkeys.removeNamed", { name: passkey.name })}>
        <Trash2 className="size-4" />
      </Button>
    </li>
  );
}

/** The account's passkeys: they sign in by themselves, and are a second step after the password. */
export function PasskeysCard() {
  const { t } = useTranslation(["pages", "common"]);
  const user = useAuth();
  const toast = useToast();
  const passkeys = usePasskeys();
  const add = useAddPasskey();
  const remove = useRemovePasskey();
  const { run, dialog } = useWithConfirmation();
  const [name, setName] = useState("");
  const [removing, setRemoving] = useState<Passkey | null>(null);
  const [error, setError] = useState<string | null>(null);
  const supported = passkeysSupported();
  if (user.managed) return null;

  const onAdd = (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    const named = name.trim() || t("passkeys.defaultName");
    run(
      () =>
        add.mutateAsync(named).then((added) => {
          if (!added) return;
          setName("");
          toast.success(t("passkeys.added"));
        }),
      (err) => setError(passkeyProblem(err)),
    );
  };

  const onRemove = (passkey: Passkey) => {
    setRemoving(null);
    setError(null);
    run(
      () => remove.mutateAsync(passkey.id).then(() => toast.success(t("passkeys.removed"))),
      (err) => setError(passkeyProblem(err)),
    );
  };

  const list = passkeys.data ?? [];
  return (
    <Card>
      <CardTitle icon={<Fingerprint />}>{t("passkeys.title")}</CardTitle>
      <p className="text-sm text-muted">{t("passkeys.intro")}</p>
      {list.length ? (
        <ul className="mt-2 divide-y divide-border">
          {list.map((passkey) => (
            <PasskeyRow key={passkey.id} passkey={passkey} onRemove={() => setRemoving(passkey)} />
          ))}
        </ul>
      ) : null}
      {supported ? (
        <form onSubmit={onAdd} className="mt-4 flex flex-wrap items-end gap-2">
          <div className="min-w-0 flex-1">
            <Field label={t("passkeys.name")} htmlFor="passkey-name">
              <TextInput
                id="passkey-name"
                maxLength={64}
                placeholder={t("passkeys.defaultName")}
                value={name}
                onChange={(e) => setName(e.target.value)}
              />
            </Field>
          </div>
          <Button type="submit" variant="primary" loading={add.isPending}>
            {t("passkeys.add")}
          </Button>
        </form>
      ) : (
        <p className="mt-4 text-sm text-subtle">{t("passkeys.unsupported")}</p>
      )}
      {error ? <p className="mt-3 text-sm text-danger">{error}</p> : null}
      <Modal
        open={removing !== null}
        onClose={() => setRemoving(null)}
        title={t("passkeys.removeTitle")}
        size="sm"
        footer={
          <>
            <Button variant="ghost" onClick={() => setRemoving(null)}>
              {t("common:actions.cancel")}
            </Button>
            <Button variant="danger" onClick={() => removing && onRemove(removing)}>
              {t("passkeys.remove")}
            </Button>
          </>
        }
      >
        <p className="text-sm text-muted">{t("passkeys.removeHint", { name: removing?.name ?? "" })}</p>
      </Modal>
      {dialog}
    </Card>
  );
}
