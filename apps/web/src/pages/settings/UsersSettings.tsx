import { useState } from "react";
import { Trans, useTranslation } from "react-i18next";
import { joinSentences } from "@/i18n";
import { useQueryClient } from "@tanstack/react-query";
import { AppWindow, ChevronRight, Laptop, Lock, LogOut, Plus, ShieldAlert, ShieldCheck, Smartphone, Trash2, UserPlus } from "lucide-react";
import { appKeys, appLabel, scopesLabel, useSignOutUserApp, useUserApps } from "@/api/apps";
import { errorMessage } from "@/api/client";
import {
  useCreateUser,
  useDeleteUser,
  useLibraries,
  useRatingSystems,
  useResetUserTwoStep,
  useServer,
  useSignOutEverywhere,
  useUpdateUser,
  useUserDevices,
  useUsers,
  type UserPatch,
} from "@/api/hooks";
import { useRemoveUserSignInLink } from "@/api/signIn";
import type { Device, RequestAccess, User } from "@/api/types";
import { useAuth } from "@/auth";
import { AccessFields, type AccessValue } from "@/components/AccessFields";
import { Avatar } from "@/components/Avatar";
import { ConfirmModal, Modal } from "@/components/Modal";
import { useToast } from "@/components/Toast";
import { Badge, Button, EmptyState, Field, PageSpinner, Select, TextInput, Toggle, touchTarget } from "@/components/ui";
import { ageBadge, librariesLabel } from "@/lib/access";
import { inBoth, sameLabels } from "@/lib/labels";
import { cn } from "@/lib/cn";
import { passwordProblem } from "@/lib/passwords";
import { formatAgo } from "@/lib/format";
import { useDocumentTitle, useOnChange } from "@/lib/hooks";
import { mustSetUpTwoStep } from "@/lib/twoStep";

const PIN_RE = /^\d{4,8}$/;

/** The edit dialog's tabs: who the account is, what it may see, where it's signed in. */
type UserTab = "profile" | "access" | "devices";

function SwitchRow({
  label,
  description,
  checked,
  onChange,
  disabled,
}: {
  label: string;
  description: string;
  checked: boolean;
  onChange: (v: boolean) => void;
  disabled?: boolean;
}) {
  return (
    <div className={cn("flex items-center justify-between gap-4 rounded-md border border-border bg-surface-2 px-3 py-2.5", disabled && "opacity-60")}>
      <div className="min-w-0">
        <div className="text-sm font-medium">{label}</div>
        <div className="text-xs text-subtle">{description}</div>
      </div>
      <Toggle checked={checked} onChange={onChange} label={label} disabled={disabled} />
    </div>
  );
}

/** One of the ways `user` signs in, with the one thing an administrator does about it, asked twice. */
function SignInRow({
  title,
  hint,
  action,
  label,
  loading,
  onConfirm,
}: {
  title: string;
  hint: string;
  /** What the button says ("Unlink"). */
  action: string;
  /** What it says to a screen reader, where the rows' buttons say the same. */
  label: string;
  loading: boolean;
  /** Does it; `done` once it settled. */
  onConfirm: (done: () => void) => void;
}) {
  const { t } = useTranslation("common");
  const [confirming, setConfirming] = useState(false);
  return (
    <li className="flex items-center justify-between gap-3 px-3 py-2.5">
      <div className="min-w-0">
        <div className="truncate text-sm font-medium">{title}</div>
        <div className="text-xs text-subtle">{hint}</div>
      </div>
      {confirming ? (
        <div className="flex shrink-0 gap-1">
          <Button size="sm" variant="ghost" className={touchTarget} onClick={() => setConfirming(false)} disabled={loading}>
            {t("actions.cancel")}
          </Button>
          <Button size="sm" variant="danger" className={touchTarget} loading={loading} aria-label={label} onClick={() => onConfirm(() => setConfirming(false))}>
            {action}
          </Button>
        </div>
      ) : (
        <Button size="sm" variant="ghost" className={cn("shrink-0", touchTarget)} aria-label={label} onClick={() => setConfirming(true)}>
          {action}
        </Button>
      )}
    </li>
  );
}

/**
 * How `user` signs in, as far as an administrator can undo it: two-step
 * sign-in, for someone who lost their phone and recovery codes (an account
 * with a password loses its passkeys too), and each link to the sign-in
 * provider or the tailnet, say one its owner didn't make. Nothing for an
 * account with neither.
 */
function SignInSection({ user }: { user: User }) {
  const { t } = useTranslation("settings");
  const reset = useResetUserTwoStep();
  const unlink = useRemoveUserSignInLink();
  const server = useServer();
  const toast = useToast();
  const required = !!server.data?.two_step_required;
  // An account with a password loses its passkeys too, and is signed out.
  const passkeys = !!user.passkeys && user.has_password;
  const links = user.links ?? [];
  if (!user.two_step && !passkeys && !links.length) return null;
  return (
    <section>
      <h3 className="text-sm font-medium">{t("users.signIn.title")}</h3>
      {/* On the tab's own tone, as the switches above it. */}
      <ul className="mt-1.5 divide-y divide-border rounded-md border border-border bg-surface-2">
        {user.two_step || passkeys ? (
          <SignInRow
            title={t("users.twoStep.title")}
            hint={joinSentences(t("users.twoStep.lost"), passkeys && t("users.twoStep.passkeysToo"))}
            action={t("users.twoStep.turnOff")}
            label={t("users.twoStep.turnOffNamed")}
            loading={reset.isPending}
            onConfirm={(done) =>
              reset.mutate(user.id, {
                onSuccess: () =>
                  toast.success(
                    passkeys
                      ? t("users.twoStep.passkeysRemoved", { name: user.name })
                      : required
                        ? t("users.twoStep.signedOut", { name: user.name })
                        : t("users.twoStep.off", { name: user.name }),
                  ),
                onError: (e) => toast.error(errorMessage(e)),
                onSettled: done,
              })
            }
          />
        ) : null}
        {links.map((link) => (
          <SignInRow
            key={link.kind}
            title={link.name}
            hint={t("users.links.hint", { name: user.name })}
            action={t("users.links.unlink")}
            label={t("users.links.unlinkNamed", { name: link.name })}
            loading={unlink.isPending && unlink.variables?.kind === link.kind}
            onConfirm={(done) =>
              unlink.mutate(
                { id: user.id, kind: link.kind },
                {
                  onSuccess: () => toast.success(t("users.links.removed", { name: user.name })),
                  onError: (e) => toast.error(errorMessage(e)),
                  onSettled: done,
                },
              )
            }
          />
        ))}
      </ul>
    </section>
  );
}

function isPhone(d: Device) {
  return /iPhone|iPad|Android/.test(d.name);
}

function UserDevices({ user, self }: { user: User; self: boolean }) {
  const { t } = useTranslation(["settings", "common"]);
  const devices = useUserDevices(user.id);
  const apps = useUserApps(user.id);
  const signOut = useSignOutEverywhere();
  const qc = useQueryClient();
  const toast = useToast();
  const [confirming, setConfirming] = useState(false);
  const list = devices.data ?? [];
  const signedIn = list.length > 0 || (apps.data ?? []).length > 0;
  return (
    <section className="space-y-2">
      <div className="flex items-center justify-between gap-3">
        <h3 className="text-sm font-medium">{t("users.devices.title")}</h3>
        {!self && signedIn && !confirming ? (
          <Button size="sm" variant="ghost" icon={<LogOut className="size-4" />} onClick={() => setConfirming(true)}>
            {t("users.devices.signOutEverywhere")}
          </Button>
        ) : null}
      </div>
      {confirming ? (
        <div className="flex items-center justify-between gap-3 rounded-md border border-border bg-surface-2 px-3 py-2.5">
          <p className="text-sm text-fg">{t("users.devices.confirm", { name: user.name })}</p>
          <div className="flex shrink-0 gap-1">
            <Button size="sm" variant="ghost" onClick={() => setConfirming(false)} disabled={signOut.isPending}>
              {t("common:actions.cancel")}
            </Button>
            <Button
              size="sm"
              variant="danger"
              loading={signOut.isPending}
              onClick={() =>
                signOut.mutate(user.id, {
                  onSuccess: () => {
                    toast.success(t("users.devices.signedOut", { name: user.name }));
                    void qc.invalidateQueries({ queryKey: appKeys.user(user.id) });
                  },
                  onError: (e) => toast.error(errorMessage(e)),
                  onSettled: () => setConfirming(false),
                })
              }
            >
              {t("users.devices.signOutEverywhere")}
            </Button>
          </div>
        </div>
      ) : null}
      {devices.isPending ? (
        <p className="text-sm text-subtle">{t("common:states.loading")}</p>
      ) : list.length === 0 ? (
        <p className="text-sm text-subtle">{t("users.devices.none")}</p>
      ) : (
        <ul className="divide-y divide-fg/[0.05] rounded-md border border-border">
          {list.map((d) => {
            const Icon = isPhone(d) ? Smartphone : Laptop;
            return (
              <li key={d.id} className="flex items-center gap-3 px-3 py-2 text-sm">
                <Icon className="size-4 shrink-0 text-subtle" />
                <span className="min-w-0 flex-1 truncate" title={d.user_agent ?? undefined}>
                  {d.name}
                </span>
                <span className="shrink-0 text-xs text-subtle">
                  {[d.ip, formatAgo(d.last_seen_at)].filter(Boolean).join(" · ")}
                </span>
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}

/** The apps using someone's account, or allowed by them for another profile. */
function UserApps({ user }: { user: User }) {
  const { t } = useTranslation(["settings", "common"]);
  const apps = useUserApps(user.id);
  const signOut = useSignOutUserApp();
  const toast = useToast();
  const list = apps.data ?? [];
  return (
    <section className="space-y-2">
      <h3 className="text-sm font-medium">{t("users.apps.title")}</h3>
      {apps.isPending ? (
        <p className="text-sm text-subtle">{t("common:states.loading")}</p>
      ) : apps.isError ? (
        <p className="text-sm text-danger">{errorMessage(apps.error)}</p>
      ) : list.length === 0 ? (
        <p className="text-sm text-subtle">{t("users.apps.none")}</p>
      ) : (
        <ul className="divide-y divide-fg/[0.05] rounded-md border border-border">
          {list.map((a) => {
            const label = appLabel(a);
            return (
              <li key={a.id} className="flex items-center gap-3 px-3 py-2 text-sm">
                <AppWindow className="size-4 shrink-0 text-subtle" />
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
                    <span className="truncate" title={a.client_id}>
                      {label}
                    </span>
                    {a.first_party ? (
                      <Badge tone="accent">{t("users.apps.pleyApp")}</Badge>
                    ) : a.name ? (
                      <span className="truncate text-xs text-subtle">{t("users.apps.callsItself", { name: a.name })}</span>
                    ) : null}
                  </div>
                  <div className="truncate text-xs text-muted">
                    {[
                      a.profile.id !== user.id ? t("users.apps.using", { name: a.profile.name }) : null,
                      a.approved_by.id !== user.id ? t("users.apps.allowedBy", { name: a.approved_by.name }) : null,
                      scopesLabel(a.scopes),
                    ]
                      .filter(Boolean)
                      .join(" · ")}
                  </div>
                  <div className="truncate text-xs text-subtle">
                    {[a.device, a.ip, t("users.apps.lastActive", { when: formatAgo(a.last_used_at) })].filter(Boolean).join(" · ")}
                  </div>
                </div>
                <Button
                  size="sm"
                  variant="ghost"
                  aria-label={t("users.apps.signOut", { name: label })}
                  loading={signOut.isPending && signOut.variables?.app === a.id}
                  onClick={() =>
                    signOut.mutate(
                      { user: user.id, app: a.id },
                      {
                        onSuccess: () => toast.success(t("users.apps.signedOut", { name: label })),
                        onError: (e) => toast.error(errorMessage(e)),
                      },
                    )
                  }
                >
                  {t("common:actions.signOut")}
                </Button>
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}

type Kind = "regular" | "managed";

function UserDialog({ user, open, onClose, onDelete }: { user: User | null; open: boolean; onClose: () => void; onDelete: (u: User) => void }) {
  const { t } = useTranslation(["settings", "common"]);
  const me = useAuth();
  const users = useUsers();
  const create = useCreateUser();
  const update = useUpdateUser();
  const toast = useToast();
  const isNew = user == null;
  const self = user?.id === me.id;

  const [kind, setKind] = useState<Kind>("regular");
  const [username, setUsername] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [password, setPassword] = useState("");
  const [isAdmin, setIsAdmin] = useState(false);
  const [home, setHome] = useState(true);
  const [disabled, setDisabled] = useState(false);
  const [access, setAccess] = useState<AccessValue>({
    all_libraries: true,
    library_ids: [],
    max_age: null,
    max_age_system: null,
    birth_month: null,
    show_labels: [],
    hide_labels: [],
  });
  const [pin, setPin] = useState("");
  const [clearPin, setClearPin] = useState(false);
  // What the Requests select was set to; `null` until then (a new account, or an administrator).
  const [requestChoice, setRequestChoice] = useState<RequestAccess | null>(null);
  // Whether it was set in this dialog, not kept from the account.
  const [requestPicked, setRequestPicked] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [tab, setTab] = useState<UserTab>("profile");

  // Reset the form whenever the dialog opens (for someone else); background
  // refetches don't touch what is being edited.
  useOnChange(open ? (user?.id ?? "new") : null, (key) => {
    if (key === null) return;
    setKind(user?.managed ? "managed" : "regular");
    // Administrators report "auto" whatever is kept for them: no choice to keep.
    setRequestChoice(user && !user.is_admin ? (user.request_access ?? null) : null);
    setRequestPicked(false);
    setUsername(user?.username ?? "");
    setDisplayName(user?.display_name ?? "");
    setPassword("");
    setIsAdmin(user?.is_admin ?? false);
    setHome(user?.home ?? true);
    setDisabled(user?.disabled ?? false);
    setAccess({
      all_libraries: user?.all_libraries ?? true,
      library_ids: user?.library_ids ?? [],
      max_age: user?.max_age ?? null,
      max_age_system: user?.max_age_system ?? null,
      birth_month: user?.birth_month ?? null,
      show_labels: user?.show_labels ?? [],
      hide_labels: user?.hide_labels ?? [],
    });
    setPin("");
    setClearPin(false);
    setError(null);
    setTab("profile");
  });
  // Devices and apps act at once, not on Save: a new account has none.
  const tabs: UserTab[] = isNew ? ["profile", "access"] : ["profile", "access", "devices"];
  const accessProblem = inBoth(access.show_labels, access.hide_labels).length > 0;

  const managed = isNew ? kind === "managed" : (user?.managed ?? false) && !password;
  const otherAdmins = (users.data ?? []).filter((u) => u.is_admin && !u.disabled && u.id !== user?.id).length;
  const lastAdmin = !!user?.is_admin && otherAdmins === 0;
  const busy = create.isPending || update.isPending;
  // Servers before requests have no `request_access`.
  const requestsKnown = (users.data ?? []).some((u) => u.request_access !== undefined);
  // Administrators' requests are always approved as they make them.
  const asAdmin = isAdmin && !managed;
  // As the server has it: an account made without one doesn't ask if it's
  // a managed profile or has an age limit, and adding an age limit to one
  // that asks for approval stops it asking, unless picked here too.
  const ageAdded = !!user && user.max_age === null && access.max_age !== null;
  const requestAccess: RequestAccess =
    ageAdded && !requestPicked && requestChoice === "ask"
      ? "off"
      : (requestChoice ?? (managed || access.max_age !== null ? "off" : "ask"));

  const validate = (): string | null => {
    if (isNew && !username.trim()) return t("users.dialog.enterUsername");
    if (isNew && kind === "regular") {
      const problem = passwordProblem(password, username);
      if (problem) return problem;
    }
    if (!isNew && password) {
      const problem = passwordProblem(password, user?.username);
      if (problem) return problem;
    }
    if (pin && !PIN_RE.test(pin)) return t("users.dialog.pinDigits");
    if (!access.all_libraries && access.library_ids.length === 0) return t("users.dialog.pickLibrary");
    return null;
  };

  const save = () => {
    const problem = validate();
    if (problem) return setError(problem);
    setError(null);
    const name = displayName.trim();
    if (isNew) {
      create.mutate(
        {
          username: username.trim(),
          password: kind === "regular" ? password : undefined,
          display_name: name || undefined,
          is_admin: kind === "regular" && isAdmin,
          managed: kind === "managed",
          home,
          ...access,
          // A limit that follows a birthday is worked out by the server.
          max_age: access.birth_month ? undefined : access.max_age,
          birth_month: access.birth_month || undefined,
          pin: pin || undefined,
          request_access: requestsKnown && !asAdmin ? requestAccess : undefined,
        },
        {
          onSuccess: (u) => {
            toast.success(t("users.dialog.added", { name: u.name }));
            onClose();
          },
          onError: (e) => setError(errorMessage(e)),
        },
      );
      return;
    }
    if (!user) return;
    const patch: UserPatch = {};
    if (name !== (user.display_name ?? "")) patch.display_name = name || null;
    if (password) patch.password = password;
    if (isAdmin !== user.is_admin) patch.is_admin = isAdmin;
    if (home !== user.home) patch.home = home;
    if (disabled !== user.disabled) patch.disabled = disabled;
    if (access.all_libraries !== user.all_libraries) patch.all_libraries = access.all_libraries;
    const sameLibraries =
      access.library_ids.length === user.library_ids.length && access.library_ids.every((id) => user.library_ids.includes(id));
    if (!access.all_libraries && !sameLibraries) patch.library_ids = access.library_ids;
    if (access.birth_month) {
      if (access.birth_month !== user.birth_month) patch.birth_month = access.birth_month;
    } else if (access.max_age !== user.max_age || user.birth_month) {
      // A fixed limit (or none) stops one following a birthday.
      patch.max_age = access.max_age;
    }
    if (access.max_age_system !== (user.max_age_system ?? null)) patch.max_age_system = access.max_age_system;
    if (!sameLabels(access.show_labels, user.show_labels ?? [])) patch.show_labels = access.show_labels;
    if (!sameLabels(access.hide_labels, user.hide_labels ?? [])) patch.hide_labels = access.hide_labels;
    if (pin) patch.pin = pin;
    else if (clearPin) patch.pin = null;
    // One no longer an administrator keeps what the dialog shows, not what was kept from before.
    // An age limit added says along with it whether the account still asks.
    if (requestsKnown && !asAdmin && (user.is_admin || ageAdded || requestAccess !== user.request_access)) patch.request_access = requestAccess;
    if (Object.keys(patch).length === 0) return onClose();
    update.mutate(
      { id: user.id, ...patch },
      {
        onSuccess: (u) => {
          toast.success(t("users.dialog.saved", { name: u.name }));
          onClose();
        },
        onError: (e) => setError(errorMessage(e)),
      },
    );
  };

  return (
    <Modal
      open={open}
      onClose={onClose}
      locked={busy}
      size="lg"
      // Its tabs differ in height: the top stays put as they change.
      align="top"
      title={isNew ? t("users.dialog.addTitle") : t("users.dialog.editTitle", { name: user?.name ?? "" })}
      footer={
        <>
          {!isNew && user && !self ? (
            <Button variant="ghost" className="mr-auto" icon={<Trash2 className="size-4 text-danger" />} onClick={() => onDelete(user)}>
              <span className="text-danger">{t("common:actions.delete")}</span>
            </Button>
          ) : null}
          <Button variant="ghost" onClick={onClose} disabled={busy}>
            {t("common:actions.cancel")}
          </Button>
          <Button variant="primary" onClick={save} loading={busy}>
            {isNew ? t("users.dialog.addTitle") : t("common:actions.save")}
          </Button>
        </>
      }
    >
      <form
        className="space-y-5"
        onSubmit={(e) => {
          e.preventDefault();
          save();
        }}
      >
        {isNew ? (
          <div className="grid gap-2 sm:grid-cols-2">
            {(
              [
                { id: "regular", title: t("users.dialog.regular"), text: t("users.dialog.regularText") },
                { id: "managed", title: t("users.dialog.managed"), text: t("users.dialog.managedText") },
              ] as const
            ).map((o) => (
              <button
                key={o.id}
                type="button"
                aria-pressed={kind === o.id}
                onClick={() => {
                  setKind(o.id);
                  setRequestChoice(null);
                }}
                className={cn(
                  "rounded-lg border p-3 text-left transition-colors",
                  kind === o.id ? "border-accent bg-accent/10" : "border-border hover:border-border-strong",
                )}
              >
                <div className="text-sm font-semibold">{o.title}</div>
                <div className="mt-0.5 text-xs text-muted">{o.text}</div>
              </button>
            ))}
          </div>
        ) : user ? (
          <div className="flex items-center gap-3">
            <Avatar user={user} size="lg" />
            <div className="min-w-0">
              <div className="truncate font-semibold">{user.name}</div>
              <div className="text-sm text-muted">
                @{user.username} · {user.managed ? t("users.dialog.managed") : user.is_admin ? t("users.dialog.administrator") : t("users.dialog.regular")}
              </div>
            </div>
          </div>
        ) : null}

        <div role="tablist" aria-label={t("users.dialog.tabsLabel")} className="flex gap-1 border-b border-border">
          {tabs.map((key) => (
            <button
              key={key}
              type="button"
              role="tab"
              id={`user-tab-${key}`}
              aria-selected={tab === key}
              aria-controls={`user-panel-${key}`}
              onClick={() => setTab(key)}
              className={cn(
                "-mb-px flex h-10 items-center gap-2 border-b-2 px-3 text-sm font-medium transition-colors",
                tab === key ? "border-accent text-fg" : "border-transparent text-muted hover:text-fg",
              )}
            >
              {t(`users.dialog.tabs.${key}`)}
              {key === "access" && accessProblem ? (
                <span className="size-1.5 rounded-full bg-danger" aria-label={t("users.dialog.tabNeedsLook")} />
              ) : null}
            </button>
          ))}
        </div>

        {tab === "profile" ? (
          <div role="tabpanel" id="user-panel-profile" aria-labelledby="user-tab-profile" className="space-y-5">
            <div className="grid gap-4 sm:grid-cols-2">
              {isNew ? (
                <Field label={t("users.dialog.username")} htmlFor="user-username" hint={kind === "managed" ? t("users.dialog.usernameManagedHint") : undefined}>
                  <TextInput id="user-username" autoComplete="off" value={username} onChange={(e) => setUsername(e.target.value)} />
                </Field>
              ) : null}
              <Field label={t("users.dialog.displayName")} htmlFor="user-display" hint={t("users.dialog.displayNameHint")}>
                <TextInput
                  id="user-display"
                  autoComplete="off"
                  placeholder={username || user?.username}
                  value={displayName}
                  onChange={(e) => setDisplayName(e.target.value)}
                />
              </Field>
              {isNew && kind === "regular" ? (
                <Field label={t("users.dialog.password")} htmlFor="user-password">
                  <TextInput id="user-password" type="password" autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} />
                </Field>
              ) : null}
              {!isNew && self ? (
                <p className="text-xs text-subtle">{t("users.dialog.ownPassword")}</p>
              ) : null}
              {!isNew && !self ? (
                <Field
                  label={user?.managed ? t("users.dialog.password") : t("users.dialog.newPassword")}
                  htmlFor="user-password"
                  hint={
                    user?.managed
                      ? t("users.dialog.managedPasswordHint")
                      : user?.has_password === false
                        ? t("users.dialog.noPasswordHint")
                        : t("users.dialog.keepPasswordHint")
                  }
                >
                  <TextInput id="user-password" type="password" autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} />
                </Field>
              ) : null}
            </div>

            <div className="space-y-2">
              <SwitchRow
                label={t("users.dialog.administrator")}
                description={managed ? t("users.dialog.managedNotAdmin") : t("users.dialog.adminHint")}
                checked={isAdmin && !managed}
                onChange={setIsAdmin}
                disabled={managed || (self && isAdmin) || (lastAdmin && isAdmin)}
              />
              <SwitchRow
                label={t("users.dialog.home")}
                description={t("users.dialog.homeHint")}
                checked={home}
                onChange={setHome}
              />
              {!isNew ? (
                <SwitchRow
                  label={t("users.dialog.disabled")}
                  description={t("users.dialog.disabledHint")}
                  checked={disabled}
                  onChange={setDisabled}
                  disabled={self || (lastAdmin && !disabled)}
                />
              ) : null}
            </div>

            {self ? null : (
              <Field
                label={t("users.dialog.pin")}
                htmlFor="user-pin"
                hint={user?.has_pin && !clearPin ? t("users.dialog.pinSet") : t("users.dialog.pinHint")}
              >
                <div className="flex gap-2">
                  <TextInput
                    id="user-pin"
                    inputMode="numeric"
                    autoComplete="off"
                    maxLength={8}
                    placeholder={user?.has_pin && !clearPin ? "••••" : ""}
                    value={pin}
                    onChange={(e) => {
                      setPin(e.target.value.replace(/\D/g, ""));
                      setClearPin(false);
                    }}
                  />
                  {user?.has_pin ? (
                    <Button
                      variant="outline"
                      icon={<Lock className="size-4" />}
                      onClick={() => {
                        setPin("");
                        setClearPin(!clearPin);
                      }}
                    >
                      {clearPin ? t("users.dialog.keepPin") : t("users.dialog.removePin")}
                    </Button>
                  ) : null}
                </div>
              </Field>
            )}
            {!isNew && user && !self ? <SignInSection user={user} /> : null}
          </div>
        ) : null}
        {tab === "access" ? (
          <div role="tabpanel" id="user-panel-access" aria-labelledby="user-tab-access" className="space-y-5">
            <AccessFields value={access} onChange={setAccess} idPrefix="user" birthday />

            {requestsKnown ? (
              <Field
                label={t("users.dialog.requests")}
                htmlFor="user-requests"
                hint={
                  asAdmin
                    ? t("users.dialog.requestsAdmin")
                    : access.max_age !== null
                      ? t("users.dialog.requestsAgeLimit")
                      : t("users.dialog.requestsHint")
                }
              >
                <Select
                  id="user-requests"
                  className="h-10 w-full"
                  value={asAdmin ? "auto" : requestAccess}
                  disabled={asAdmin}
                  onChange={(e) => {
                    setRequestChoice(e.target.value as RequestAccess);
                    setRequestPicked(true);
                  }}
                >
                  <option value="ask">{t("users.dialog.requestAsk")}</option>
                  <option value="auto">{t("users.dialog.requestAuto")}</option>
                  <option value="off">{t("users.dialog.requestOff")}</option>
                </Select>
              </Field>
            ) : null}
          </div>
        ) : null}
        {tab === "devices" && !isNew && user ? (
          <div role="tabpanel" id="user-panel-devices" aria-labelledby="user-tab-devices" className="space-y-5">
            <UserDevices key={user.id} user={user} self={self} />
            <UserApps user={user} />
          </div>
        ) : null}

        {error ? <p className="text-sm text-danger">{error}</p> : null}
        <button type="submit" className="hidden" />
      </form>
    </Modal>
  );
}

function UserRow({ user, self, libraries, onOpen }: { user: User; self: boolean; libraries: ReturnType<typeof useLibraries>["data"]; onOpen: () => void }) {
  const { t } = useTranslation("settings");
  const age = ageBadge(useRatingSystems().data, user.max_age_system, user.max_age, user.birth_month);
  const server = useServer();
  return (
    <li>
      <button
        type="button"
        onClick={onOpen}
        className="flex w-full items-center gap-3 px-4 py-3 text-left transition-colors hover:bg-fg/[0.03] focus-visible:bg-fg/[0.04] focus-visible:outline-none"
      >
        <Avatar user={user} size="md" className={cn(user.disabled && "opacity-40 grayscale")} />
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
            <span className={cn("truncate font-medium", user.disabled && "text-muted")}>{user.name}</span>
            {user.name !== user.username ? <span className="truncate text-xs text-subtle">@{user.username}</span> : null}
            {self ? <span className="text-xs text-subtle">{t("users.you")}</span> : null}
          </div>
          <div className="mt-1 flex flex-wrap gap-1.5">
            {user.is_admin ? <Badge tone="accent">{t("users.badges.admin")}</Badge> : null}
            {user.managed ? <Badge tone="info">{t("users.badges.managed")}</Badge> : null}
            {user.home ? <Badge>{t("users.badges.home")}</Badge> : null}
            {user.disabled ? <Badge tone="danger">{t("users.badges.disabled")}</Badge> : null}
            {!user.is_admin && !user.all_libraries ? <Badge>{librariesLabel(user, libraries)}</Badge> : null}
            {age && !user.is_admin ? <Badge>{age}</Badge> : null}
            {user.has_pin ? (
              <Badge>
                <Lock className="size-3" /> {t("users.badges.pin")}
              </Badge>
            ) : null}
            {user.two_step ? (
              <Badge tone="success">
                <ShieldCheck className="size-3" /> {t("users.badges.twoStep")}
              </Badge>
            ) : mustSetUpTwoStep(user, server.data) && !user.disabled ? (
              <Badge tone="danger">
                <ShieldAlert className="size-3" /> {t("users.badges.twoStepMissing")}
              </Badge>
            ) : null}
          </div>
        </div>
        <ChevronRight className="size-4 shrink-0 text-subtle" />
      </button>
    </li>
  );
}

export function UsersSettings() {
  const { t } = useTranslation(["settings", "common"]);
  useDocumentTitle(t("users.title"));
  const me = useAuth();
  const users = useUsers();
  const libs = useLibraries();
  const del = useDeleteUser();
  const toast = useToast();
  const [dialog, setDialog] = useState<{ user: User | null } | null>(null);
  const [deleting, setDeleting] = useState<User | null>(null);

  if (users.isPending) return <PageSpinner />;
  if (users.isError) {
    return (
      <EmptyState
        title={t("users.couldntLoad")}
        description={errorMessage(users.error)}
        action={<Button onClick={() => void users.refetch()}>{t("common:actions.retry")}</Button>}
      />
    );
  }

  // Keep the dialog's user in sync with refetched data.
  const dialogUser = dialog?.user ? (users.data.find((u) => u.id === dialog.user?.id) ?? dialog.user) : null;

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-lg font-semibold">{t("users.title")}</h2>
          <p className="text-sm text-muted">{t("users.description")}</p>
        </div>
        <Button variant="primary" icon={<Plus className="size-4" />} onClick={() => setDialog({ user: null })}>
          {t("users.add")}
        </Button>
      </div>

      {users.data.length === 0 ? (
        <EmptyState icon={<UserPlus />} title={t("users.empty")} />
      ) : (
        <ul className="divide-y divide-fg/[0.05] overflow-hidden rounded-lg border border-border bg-surface">
          {users.data.map((u) => (
            <UserRow key={u.id} user={u} self={u.id === me.id} libraries={libs.data} onOpen={() => setDialog({ user: u })} />
          ))}
        </ul>
      )}

      <UserDialog
        open={!!dialog}
        user={dialogUser}
        onClose={() => setDialog(null)}
        onDelete={(u) => {
          setDialog(null);
          setDeleting(u);
        }}
      />
      <ConfirmModal
        open={!!deleting}
        onClose={() => setDeleting(null)}
        title={t("users.deleteTitle")}
        danger
        confirmLabel={t("common:actions.delete")}
        loading={del.isPending}
        message={
          <Trans t={t} i18nKey="users.deleteMessage" values={{ name: deleting?.name ?? "" }} components={{ name: <strong className="text-fg" /> }} />
        }
        onConfirm={() => {
          if (!deleting) return;
          del.mutate(deleting.id, {
            onSuccess: () => {
              toast.success(t("users.deleted", { name: deleting.name }));
              setDeleting(null);
            },
            onError: (e) => toast.error(errorMessage(e)),
          });
        }}
      />
    </div>
  );
}
