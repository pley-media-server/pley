import { useState, type ReactNode } from "react";
import { Link as RouterLink } from "react-router";
import { Trans, useTranslation } from "react-i18next";
import { useQueryClient } from "@tanstack/react-query";
import { appKeys } from "@/api/apps";
import { keys, useSettings, useSystemInfo, useUsers } from "@/api/hooks";
import { canBePublic, methodOf, signInKeys, useSignInStatus } from "@/api/signIn";
import type { Settings } from "@/api/types";
import { useAuth } from "@/auth";
import { Button, PageSpinner, Toggle } from "@/components/ui";
import { useDocumentTitle } from "@/lib/hooks";
import { ProviderDialog } from "./ProviderDialog";
import { Group, Note, Row, SettingsForm, useSettingsForm } from "./SettingsForm";

/** The settings this page edits. The public addresses are Network's: here, the page's own can be added to them. */
const KEYS = [
  "passkey_sign_in",
  "provider_sign_in",
  "tailscale_sign_in",
  "public_addresses",
  "require_two_step",
  "third_party_apps",
] as const satisfies readonly (keyof Settings)[];

const linkClass = "font-medium text-accent hover:text-accent-hover";

/** A row's switch, and what stands beside it, 2rem tall in every row: each label is level with its switch. */
function Control({ children }: { children: ReactNode }) {
  return <div className="flex min-h-8 items-center gap-3">{children}</div>;
}

/**
 * Settings → Sign-in: the ways people sign in, each with its switch and
 * what it needs; whether everyone signs in with two steps; and which apps
 * may sign in. The switches save with the page; the provider is set up in
 * its own dialog, where the server checks it.
 */
export function SignInSettings() {
  const { t } = useTranslation(["settings", "common"]);
  useDocumentTitle(t("signIn.title"));
  const draft = useSettingsForm(KEYS);
  const status = useSignInStatus();
  const qc = useQueryClient();
  const [settingUp, setSettingUp] = useState(false);
  const { set } = draft;
  const provider = methodOf(status.data?.methods, "provider");
  const tailscale = methodOf(status.data?.methods, "tailscale");

  const onSaved = (changes: Partial<Settings>) => {
    void qc.invalidateQueries({ queryKey: signInKeys.status });
    void qc.invalidateQueries({ queryKey: signInKeys.mine });
    // Turning a way off signed out whoever relied on it; requiring two steps, everyone without them.
    void qc.invalidateQueries({ queryKey: keys.server });
    void qc.invalidateQueries({ queryKey: keys.users });
    // Turning apps by other publishers off signed them out.
    if (changes.third_party_apps === false) void qc.invalidateQueries({ queryKey: appKeys.mine });
  };

  // The rows wait for what the server has of each way, so that none comes in under the others.
  if (status.isPending && !draft.settings.isError) return <PageSpinner />;

  return (
    <>
      <SettingsForm draft={draft} title={t("signIn.title")} onSaved={onSaved}>
        {(form) => {
          const addresses = form.public_addresses ?? [];
          const here = window.location.origin;
          const listed = addresses.includes(here);
          const addHere =
            !listed && canBePublic(here) ? (
              <button type="button" className={linkClass} onClick={() => set("public_addresses", [...addresses, here])}>
                {t("signIn.addHere", { address: here })}
              </button>
            ) : null;
          const needsAddress = (on: boolean): ReactNode => (
            <Note notice={on}>
              {/* One run of text, so the link wraps with the words before it. */}
              <span>
                {t("signIn.needsAddress")}{" "}
                {addHere ?? (
                  <RouterLink to="/settings/network" className={linkClass}>
                    {t("signIn.addInNetwork")}
                  </RouterLink>
                )}
              </span>
            </Note>
          );
          const providerName = provider?.provider?.name;
          const linkedNote = (count: number): ReactNode =>
            count > 0 ? (
              <RouterLink to="/settings/users" className="hover:text-fg hover:underline">
                {t("signIn.linked", { count })}
              </RouterLink>
            ) : null;
          const where = tailscale?.name ?? tailscale?.addresses[0];
          return (
            <>
              <Group title={t("signIn.ways")}>
                {/* Off until a server that knows these sends them. */}
                {form.public_addresses !== undefined && addresses.length > 0 && !listed && (form.passkey_sign_in || form.provider_sign_in) ? (
                  <Note notice>
                    <span>
                      {t("signIn.notHere", { here })} {addHere}
                    </span>
                  </Note>
                ) : null}
                <Row align="start" label={t("signIn.password.label")} hint={t("signIn.password.hint")}>
                  <Control>
                    <Toggle checked onChange={() => {}} label={t("signIn.password.label")} disabled />
                  </Control>
                </Row>
                {form.passkey_sign_in !== undefined ? (
                  <Row align="start" label={t("signIn.passkeys.label")} hint={t("signIn.passkeys.hint")}>
                    <Control>
                      <Toggle checked={form.passkey_sign_in} onChange={(v) => set("passkey_sign_in", v)} label={t("signIn.passkeys.label")} />
                    </Control>
                    {addresses.length ? <Note>{t("signIn.worksAt", { addresses: addresses.join(", ") })}</Note> : needsAddress(form.passkey_sign_in)}
                  </Row>
                ) : null}
                {form.provider_sign_in !== undefined && provider ? (
                  <Row align="start" label={providerName ?? t("signIn.provider.label")} hint={t("signIn.provider.hint")}>
                    <Control>
                      <Toggle
                        checked={form.provider_sign_in}
                        onChange={(v) => set("provider_sign_in", v)}
                        label={providerName ?? t("signIn.provider.label")}
                        // Nothing to turn on until one is set up; on, it can always go off.
                        disabled={!provider.provider && !form.provider_sign_in}
                      />
                      <Button
                        size="sm"
                        variant="outline"
                        aria-label={
                          providerName ? t("signIn.provider.editNamed", { name: providerName }) : t("signIn.provider.setUpNamed")
                        }
                        onClick={() => setSettingUp(true)}
                      >
                        {provider.provider ? t("common:actions.edit") : t("signIn.provider.setUp")}
                      </Button>
                    </Control>
                    {!provider.provider ? null : !addresses.length ? (
                      needsAddress(form.provider_sign_in)
                    ) : provider.linked > 0 ? (
                      <Note>{linkedNote(provider.linked)}</Note>
                    ) : null}
                  </Row>
                ) : null}
                {form.tailscale_sign_in !== undefined ? (
                  <Row align="start" label="Tailscale" hint={t("signIn.tailscale.hint")}>
                    <Control>
                      <Toggle checked={form.tailscale_sign_in} onChange={(v) => set("tailscale_sign_in", v)} label="Tailscale" />
                    </Control>
                    {tailscale && !tailscale.reachable ? (
                      <Note notice={form.tailscale_sign_in}>
                        {tailscale.socket ? t("signIn.tailscale.unreachable", { socket: tailscale.socket }) : t("signIn.tailscale.noSocket")}
                      </Note>
                    ) : tailscale && where ? (
                      <Note>
                        <span>
                          {t("signIn.tailscale.at", { address: where })} {linkedNote(tailscale.linked)}
                        </span>
                      </Note>
                    ) : null}
                  </Row>
                ) : null}
              </Group>

              <Group title={t("signIn.twoStep.title")}>
                <RequireTwoStepRow
                  checked={form.require_two_step ?? false}
                  onChange={(v) => set("require_two_step", v)}
                  known={form.require_two_step !== undefined}
                />
              </Group>

              <Group title={t("signIn.apps.title")}>
                <Row align="start" label={t("signIn.apps.thirdParty")} hint={t("signIn.apps.thirdPartyHint")}>
                  {/* Off until a server that knows the setting sends it. */}
                  <Control>
                    <Toggle
                      checked={form.third_party_apps ?? false}
                      onChange={(v) => set("third_party_apps", v)}
                      label={t("signIn.apps.thirdParty")}
                    />
                  </Control>
                </Row>
              </Group>
            </>
          );
        }}
      </SettingsForm>
      {provider ? <ProviderDialog open={settingUp} onClose={() => setSettingUp(false)} status={provider} /> : null}
    </>
  );
}

/**
 * Requiring two-step sign-in: only an administrator who uses it can turn it
 * on, and turning it on signs out everyone without it, who sets it up at
 * their next sign-in.
 */
function RequireTwoStepRow({ checked, onChange, known }: { checked: boolean; onChange: (v: boolean) => void; known: boolean }) {
  const { t } = useTranslation("settings");
  const me = useAuth();
  const saved = useSettings().data?.require_two_step ?? false;
  const noKey = useSystemInfo().data?.secret_key_ok === false;
  const users = useUsers();
  // Whoever signs in without a second step: no authenticator app, and no passkey to sign in with.
  const without = (users.data ?? []).filter(
    (u) => !u.managed && !u.disabled && !u.two_step && !u.passkeys && (u.has_password || !!u.links?.length),
  ).length;
  // Off, it turns on only for someone who uses it; on, it can always go off.
  const blocked = !checked && !me.two_step;

  return (
    <Row align="start" label={t("signIn.twoStep.require")} hint={t("signIn.twoStep.hint")}>
      {/* Off until a server that knows the setting sends it. */}
      <Control>
        <Toggle checked={checked} onChange={onChange} label={t("signIn.twoStep.require")} disabled={!known || blocked} />
      </Control>
      {blocked ? (
        <Note>
          <Trans t={t} i18nKey="signIn.twoStep.ownFirst" components={{ account: <RouterLink to="/account/security" className={linkClass} /> }} />
        </Note>
      ) : checked && !saved && users.data ? (
        <Note notice>{without === 0 ? t("signIn.twoStep.everyoneHasIt") : t("signIn.twoStep.signsOut", { count: without })}</Note>
      ) : checked && saved && noKey ? (
        <Note notice>{t("signIn.twoStep.noSecretKey")}</Note>
      ) : null}
    </Row>
  );
}
