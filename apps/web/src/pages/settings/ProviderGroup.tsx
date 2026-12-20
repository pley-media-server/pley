import { useState } from "react";
import { useTranslation } from "react-i18next";
import { errorMessage } from "@/api/client";
import { useProviderSettings, useRemoveProvider, useSaveProvider, type ProviderSettings } from "@/api/provider";
import { Modal } from "@/components/Modal";
import { PasswordInput } from "@/components/PasswordInput";
import { useToast } from "@/components/Toast";
import { Button, TextInput, Toggle } from "@/components/ui";
import { Group, Note, Row } from "./SettingsForm";

/** What the form holds, from what the server has. */
function fieldsOf(settings: ProviderSettings) {
  const provider = settings.provider;
  return {
    name: provider?.name ?? "",
    issuer: provider?.issuer ?? "",
    clientId: provider?.client_id ?? "",
    secret: "",
    publicClient: provider ? !provider.client_secret_set : false,
    enabled: provider?.enabled ?? true,
  };
}

/**
 * The server's OpenID Connect provider (Settings → Server → Sign-in): its
 * name on the sign-in button, its issuer, the client Pley is there, and
 * the return addresses to register there, one per sign-in address. Saved
 * on its own: the server checks the issuer as it saves.
 */
export function ProviderGroup({ addresses }: { addresses: number }) {
  const settings = useProviderSettings();
  if (!settings.data) return null;
  // What the server has starts the form over once saved or removed.
  return <ProviderForm key={JSON.stringify(settings.data.provider)} loaded={settings.data} addresses={addresses} />;
}

function ProviderForm({ loaded, addresses }: { loaded: ProviderSettings; addresses: number }) {
  const { t } = useTranslation(["settings", "common"]);
  const toast = useToast();
  const save = useSaveProvider();
  const remove = useRemoveProvider();
  const [fields, setFields] = useState(() => fieldsOf(loaded));
  const [removing, setRemoving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const provider = loaded.provider;
  const set = <K extends keyof typeof fields>(key: K, value: (typeof fields)[K]) => setFields((f) => ({ ...f, [key]: value }));

  const onSave = () => {
    setError(null);
    save.mutate(
      {
        name: fields.name.trim(),
        issuer: fields.issuer.trim(),
        client_id: fields.clientId.trim(),
        enabled: fields.enabled,
        // Empty keeps the secret saved; a public client has none.
        ...(fields.publicClient ? { client_secret: "" } : fields.secret ? { client_secret: fields.secret } : {}),
      },
      {
        onSuccess: () => toast.success(t("server.provider.saved")),
        onError: (err) => setError(errorMessage(err)),
      },
    );
  };

  const onRemove = () => {
    setRemoving(false);
    setError(null);
    remove.mutate(undefined, {
      onSuccess: () => toast.success(t("server.provider.removed")),
      onError: (err) => setError(errorMessage(err)),
    });
  };

  const complete = fields.name.trim() && fields.issuer.trim() && fields.clientId.trim();
  return (
    <Group title={t("server.provider.title")} description={t("server.provider.description")}>
      {addresses === 0 ? <Note notice>{t("server.provider.addressFirst")}</Note> : null}
      <Row label={t("server.provider.name")} hint={t("server.provider.nameHint")} htmlFor="provider-name">
        <TextInput id="provider-name" maxLength={64} value={fields.name} onChange={(e) => set("name", e.target.value)} />
      </Row>
      <Row label={t("server.provider.issuer")} hint={t("server.provider.issuerHint")} htmlFor="provider-issuer">
        <TextInput
          id="provider-issuer"
          spellCheck={false}
          autoCapitalize="off"
          placeholder="https://id.example.com"
          value={fields.issuer}
          onChange={(e) => set("issuer", e.target.value)}
          className="font-mono"
        />
        {fields.issuer.trim().toLowerCase().startsWith("http://") ? <Note notice>{t("server.provider.plainHttp")}</Note> : null}
      </Row>
      <Row label={t("server.provider.clientId")} htmlFor="provider-client-id">
        <TextInput
          id="provider-client-id"
          spellCheck={false}
          autoCapitalize="off"
          value={fields.clientId}
          onChange={(e) => set("clientId", e.target.value)}
          className="font-mono"
        />
      </Row>
      <Row label={t("server.provider.publicClient")} hint={t("server.provider.publicClientHint")}>
        <Toggle checked={fields.publicClient} onChange={(v) => set("publicClient", v)} label={t("server.provider.publicClient")} />
      </Row>
      {fields.publicClient ? null : (
        <Row
          label={t("server.provider.clientSecret")}
          hint={provider?.client_secret_set ? t("server.provider.clientSecretKept") : t("server.provider.clientSecretHint")}
          htmlFor="provider-client-secret"
        >
          <PasswordInput
            id="provider-client-secret"
            autoComplete="off"
            value={fields.secret}
            onChange={(e) => set("secret", e.target.value)}
          />
        </Row>
      )}
      <Row label={t("server.provider.redirectUris")} hint={t("server.provider.redirectUrisHint")}>
        {loaded.redirect_uris.length ? (
          <ul className="space-y-1">
            {loaded.redirect_uris.map((uri) => (
              <li key={uri} className="break-all rounded-md bg-surface-2 px-2 py-1 font-mono text-xs select-all">
                {uri}
              </li>
            ))}
          </ul>
        ) : (
          <p className="text-sm text-subtle">{t("server.provider.noRedirectUris")}</p>
        )}
      </Row>
      {provider ? (
        <Row label={t("server.provider.enabled")} hint={t("server.provider.linked", { count: provider.linked })}>
          <Toggle checked={fields.enabled} onChange={(v) => set("enabled", v)} label={t("server.provider.enabled")} />
        </Row>
      ) : null}
      {error ? (
        <p role="alert" className="text-sm text-danger">
          {error}
        </p>
      ) : null}
      <div className="flex flex-wrap justify-end gap-2">
        {provider ? (
          <Button variant="ghost" onClick={() => setRemoving(true)} loading={remove.isPending}>
            {t("server.provider.remove")}
          </Button>
        ) : null}
        <Button variant="primary" onClick={onSave} loading={save.isPending} disabled={!complete}>
          {provider ? t("server.provider.save") : t("server.provider.setUp")}
        </Button>
      </div>
      <Modal
        open={removing}
        onClose={() => setRemoving(false)}
        title={t("server.provider.removeTitle")}
        size="sm"
        footer={
          <>
            <Button variant="ghost" onClick={() => setRemoving(false)}>
              {t("common:actions.cancel")}
            </Button>
            <Button variant="danger" onClick={onRemove}>
              {t("server.provider.remove")}
            </Button>
          </>
        }
      >
        <p className="text-sm text-muted">{t("server.provider.removeHint")}</p>
      </Modal>
    </Group>
  );
}
