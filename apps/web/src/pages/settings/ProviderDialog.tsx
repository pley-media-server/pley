import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Copy, Trash2 } from "lucide-react";
import { errorMessage } from "@/api/client";
import { useRemoveProvider, useSaveProvider, type MethodStatus } from "@/api/signIn";
import { ConfirmModal, Modal } from "@/components/Modal";
import { PasswordInput } from "@/components/PasswordInput";
import { useToast } from "@/components/Toast";
import { Button, Field, IconButton, TextInput } from "@/components/ui";
import { copyText } from "@/lib/clipboard";
import { Note } from "./SettingsForm";

type ProviderStatus = Extract<MethodStatus, { kind: "provider" }>;

/**
 * The server's OpenID Connect provider (Settings → Sign-in): its name on
 * the sign-in button, its issuer, the client Pley is there, and the
 * redirect URIs to register there, one per public address. Saved on its
 * own: the server checks the issuer as it saves.
 */
export function ProviderDialog({ open, onClose, status }: { open: boolean; onClose: () => void; status: ProviderStatus }) {
  const { t } = useTranslation("settings");
  const name = status.provider?.name;
  return (
    <Modal open={open} onClose={onClose} title={name ?? t("signIn.provider.label")}>
      {/* Opened again, it starts from what the server has. */}
      {open ? <ProviderForm status={status} onClose={onClose} /> : null}
    </Modal>
  );
}

function ProviderForm({ status, onClose }: { status: ProviderStatus; onClose: () => void }) {
  const { t } = useTranslation(["settings", "common"]);
  const toast = useToast();
  const save = useSaveProvider();
  const remove = useRemoveProvider();
  const provider = status.provider;
  const [name, setName] = useState(provider?.name ?? "");
  const [issuer, setIssuer] = useState(provider?.issuer ?? "");
  const [clientId, setClientId] = useState(provider?.client_id ?? "");
  const [secret, setSecret] = useState("");
  const [removing, setRemoving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const busy = save.isPending || remove.isPending;

  const onSubmit = (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    save.mutate(
      {
        name: name.trim(),
        issuer: issuer.trim(),
        client_id: clientId.trim(),
        // Empty keeps the secret saved; a new provider without one is a public client.
        ...(secret || !provider?.client_secret_set ? { client_secret: secret } : {}),
      },
      {
        onSuccess: () => {
          toast.success(t("common:states.saved"));
          onClose();
        },
        onError: (err) => setError(errorMessage(err)),
      },
    );
  };

  const onRemove = () => {
    setRemoving(false);
    setError(null);
    remove.mutate(undefined, {
      onSuccess: () => {
        toast.success(t("signIn.provider.removed"));
        onClose();
      },
      onError: (err) => setError(errorMessage(err)),
    });
  };

  return (
    <form onSubmit={onSubmit} className="space-y-4">
      <Field label={t("signIn.provider.name")} htmlFor="provider-name" hint={t("signIn.provider.nameHint")}>
        <TextInput id="provider-name" maxLength={64} data-autofocus value={name} onChange={(e) => setName(e.target.value)} required />
      </Field>
      <Field label={t("signIn.provider.issuer")} htmlFor="provider-issuer">
        <TextInput
          id="provider-issuer"
          spellCheck={false}
          autoCapitalize="off"
          placeholder="https://id.example.com"
          value={issuer}
          onChange={(e) => setIssuer(e.target.value)}
          className="font-mono"
          required
        />
        {issuer.trim().toLowerCase().startsWith("http://") ? <Note notice>{t("signIn.provider.plainHttp")}</Note> : null}
      </Field>
      <Field label={t("signIn.provider.clientId")} htmlFor="provider-client-id">
        <TextInput
          id="provider-client-id"
          spellCheck={false}
          autoCapitalize="off"
          value={clientId}
          onChange={(e) => setClientId(e.target.value)}
          className="font-mono"
          required
        />
      </Field>
      <Field
        label={t("signIn.provider.clientSecret")}
        htmlFor="provider-client-secret"
        hint={provider?.client_secret_set ? t("signIn.provider.clientSecretKept") : t("signIn.provider.clientSecretHint")}
      >
        <PasswordInput id="provider-client-secret" autoComplete="off" value={secret} onChange={(e) => setSecret(e.target.value)} />
      </Field>
      {/* Laid out as a field is: what to copy to the provider, each with its button. */}
      <div className="space-y-1.5">
        <div className="text-sm font-medium">{t("signIn.provider.redirectUris")}</div>
        {status.redirect_uris.length ? (
          <ul className="space-y-1.5">
            {status.redirect_uris.map((uri) => (
              <li key={uri} className="flex items-center gap-1 rounded-md border border-border bg-surface-2 py-1 pl-3 pr-1">
                <code className="min-w-0 flex-1 break-all font-mono text-xs select-all">{uri}</code>
                <IconButton
                  size="sm"
                  label={t("common:actions.copy")}
                  onClick={() => void copyText(uri).then((ok) => (ok ? toast.success(t("common:actions.copied")) : toast.error(t("signIn.provider.notCopied"))))}
                >
                  <Copy className="size-4" />
                </IconButton>
              </li>
            ))}
          </ul>
        ) : null}
        <p className="text-xs text-subtle">{status.redirect_uris.length ? t("signIn.provider.redirectUrisHint") : t("signIn.needsAddress")}</p>
      </div>
      {error ? (
        <p role="alert" className="text-sm text-danger">
          {error}
        </p>
      ) : null}
      <div className="flex flex-wrap items-center gap-2">
        {provider ? (
          // As a person's Delete: quiet, and red.
          <Button variant="ghost" icon={<Trash2 className="size-4 text-danger" />} onClick={() => setRemoving(true)} loading={remove.isPending} disabled={busy}>
            <span className="text-danger">{t("common:actions.remove")}</span>
          </Button>
        ) : null}
        <span className="flex-1" />
        <Button variant="ghost" onClick={onClose} disabled={busy}>
          {t("common:actions.cancel")}
        </Button>
        <Button type="submit" variant="primary" loading={save.isPending} disabled={busy || !name.trim() || !issuer.trim() || !clientId.trim()}>
          {t("common:actions.save")}
        </Button>
      </div>
      <ConfirmModal
        open={removing}
        onClose={() => setRemoving(false)}
        onConfirm={onRemove}
        title={t("signIn.provider.removeTitle", { name: provider?.name ?? "" })}
        message={t("signIn.provider.removeHint")}
        confirmLabel={t("common:actions.remove")}
        danger
      />
    </form>
  );
}
