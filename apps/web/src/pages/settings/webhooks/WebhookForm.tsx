import { useState, type FormEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Check, ChevronDown, KeyRound, Minus, Plus, Send, Trash2, TriangleAlert } from "lucide-react";
import { errorMessage } from "@/api/client";
import { useLibraries, useUsers } from "@/api/hooks";
import {
  useCreateWebhook,
  useRotateWebhookSecret,
  useTestWebhook,
  useUpdateWebhook,
  useWebhookExample,
  WEBHOOK_EVENT_GROUPS,
  type Webhook,
  type WebhookEvent,
  type WebhookFormat,
  type WebhookHeaderInput,
} from "@/api/webhooks";
import { ConfirmModal, Modal } from "@/components/Modal";
import { useToast } from "@/components/Toast";
import { Button, Select, TextInput } from "@/components/ui";
import { cn } from "@/lib/cn";
import { formatRelative } from "@/lib/format";
import { FormatIcon, formatOf, JsonBody, LOOKS, plainHttpBeyondHome, PRESETS, SecretPanel, TestResultLine, TipButton, useEventLabel, type Preset } from "./common";

/** What a webhook may be sent as: the services, then Pley's own format. */
const CHOICES: Preset[] = [...PRESETS, "pley"];

/** The longest name the server takes. */
const MAX_NAME = 80;
/** The most headers a webhook sends. */
const MAX_HEADERS = 8;

interface HeaderRow {
  /** Told apart in the list while being typed. */
  key: number;
  name: string;
  value: string;
  /** Saved before: an empty value keeps the saved one, at the saved address. */
  saved: boolean;
}

let nextRow = 0;

/** A checkbox row, as the other settings' choices; `mixed` when some of a group are chosen. */
export function CheckRow({
  id,
  checked,
  mixed,
  onChange,
  children,
  hint,
}: {
  id: string;
  checked: boolean;
  mixed?: boolean;
  onChange: () => void;
  children: ReactNode;
  hint?: ReactNode;
}) {
  return (
    <label htmlFor={id} className="flex cursor-pointer items-start gap-2.5 rounded-md px-2 py-1.5 text-sm hover:bg-fg/5">
      <input
        id={id}
        type="checkbox"
        checked={checked}
        aria-checked={mixed ? "mixed" : checked}
        onChange={onChange}
        className="peer sr-only"
      />
      <span
        className={cn(
          "mt-0.5 flex size-4 shrink-0 items-center justify-center rounded border transition-colors peer-focus-visible:ring-2 peer-focus-visible:ring-accent",
          checked || mixed ? "border-accent bg-accent text-accent-fg" : "border-border-strong",
        )}
      >
        {mixed ? <Minus className="size-3" strokeWidth={3} /> : checked ? <Check className="size-3" strokeWidth={3} /> : null}
      </span>
      <span className="min-w-0 flex-1">
        {children}
        {hint ? <span className="block text-xs text-subtle">{hint}</span> : null}
      </span>
    </label>
  );
}

/** An event as a pill that turns on and off: its short name shown, its whole name read out. */
function EventPill({ short, label, checked, onChange }: { short: string; label: string; checked: boolean; onChange: () => void }) {
  return (
    <label title={label} className="relative cursor-pointer">
      <input type="checkbox" aria-label={label} checked={checked} onChange={onChange} className="peer sr-only" />
      <span
        className={cn(
          "inline-flex h-8 items-center gap-1.5 rounded-full border px-3 text-sm transition-colors peer-focus-visible:ring-2 peer-focus-visible:ring-accent",
          checked ? "border-accent/60 bg-accent/15 text-fg" : "border-border text-muted hover:border-border-strong hover:text-fg",
        )}
      >
        {checked ? <Check className="size-3.5 text-accent" strokeWidth={3} /> : null}
        {short}
      </span>
    </label>
  );
}

/** A part of the form shown on demand, open when it holds something. */
function Disclosure({ title, summary, open, onToggle, children }: { title: string; summary?: string; open: boolean; onToggle: () => void; children: ReactNode }) {
  return (
    <section className="rounded-lg border border-border">
      <button
        type="button"
        aria-expanded={open}
        onClick={onToggle}
        className="flex w-full items-center gap-2 rounded-lg px-3 py-2.5 text-left text-sm font-medium hover:bg-fg/5"
      >
        <ChevronDown className={cn("size-4 shrink-0 text-subtle transition-transform", !open && "-rotate-90")} />
        <span className="flex-1">{title}</span>
        {summary ? <span className="truncate text-xs font-normal text-subtle">{summary}</span> : null}
      </button>
      {open ? <div className="space-y-3 border-t border-border px-3 py-3">{children}</div> : null}
    </section>
  );
}

/** An example of what's sent about one of `events`, as the server would word it. */
function Preview({ format, events }: { format: WebhookFormat; events: WebhookEvent[] }) {
  const { t } = useTranslation("settings");
  const label = useEventLabel();
  const [picked, setPicked] = useState<WebhookEvent | null>(null);
  // In the form's order; all of them while none is ticked.
  const all = WEBHOOK_EVENT_GROUPS.flatMap((g) => g.events);
  const offered = events.length ? all.filter((e) => events.includes(e)) : all;
  const event = picked && offered.includes(picked) ? picked : offered[0]!;
  const example = useWebhookExample(format, event);
  return (
    <>
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
        <Select aria-label={t("webhooks.form.previewEvent")} value={event} onChange={(e) => setPicked(e.target.value as WebhookEvent)}>
          {offered.map((e) => (
            <option key={e} value={e}>
              {label(e)}
            </option>
          ))}
        </Select>
        <p className="text-xs text-subtle">{t("webhooks.form.previewHint")}</p>
      </div>
      {/* As high for every event, so that the form doesn't move as another is chosen. */}
      <div className="h-80 rounded-md bg-surface-2/60 p-3">
        {example.data ? <JsonBody body={example.data.body} className="h-74" /> : example.isError ? <p className="text-xs text-danger">{errorMessage(example.error)}</p> : null}
      </div>
    </>
  );
}

/**
 * Adding a webhook (from `preset`) or changing `webhook`: where it goes and
 * what it's sent, tested before it's saved. A new webhook of Pley's own
 * format shows its signing secret once, as it's made.
 */
export function WebhookFormModal({
  webhook,
  preset,
  onClose,
}: {
  webhook: Webhook | null;
  preset: Preset;
  onClose: () => void;
}) {
  const { t } = useTranslation(["settings", "common"]);
  const toast = useToast();
  const libraries = useLibraries();
  const users = useUsers();
  const create = useCreateWebhook();
  const update = useUpdateWebhook();
  const test = useTestWebhook();
  const rotate = useRotateWebhookSecret();
  const editing = webhook !== null;

  // The choice made: a format, or Home Assistant, which takes Pley's own.
  const [choice, setChoice] = useState<Preset>(webhook?.format ?? preset);
  const format = formatOf(choice);
  const [name, setName] = useState(webhook?.name ?? t(`webhooks.formats.${preset}.name`));
  const [named, setNamed] = useState(editing);
  const [url, setUrl] = useState(webhook?.url ?? "");
  const [events, setEventList] = useState<WebhookEvent[]>(webhook?.events ?? LOOKS[preset].events);
  // Until events are picked, a new webhook's follow the service chosen.
  const [picked, setPicked] = useState(editing);
  const setEvents = (next: (now: WebhookEvent[]) => WebhookEvent[]) => {
    setPicked(true);
    setEventList(next);
  };
  const [libraryIds, setLibraryIds] = useState<number[] | null>(webhook?.library_ids ?? null);
  const [userIds, setUserIds] = useState<number[] | null>(webhook?.user_ids ?? null);
  const [headers, setHeaders] = useState<HeaderRow[]>(() =>
    (webhook?.headers ?? []).map((h) => ({ key: nextRow++, name: h, value: "", saved: true })),
  );
  const [limitsOpen, setLimitsOpen] = useState(libraryIds !== null || userIds !== null);
  const [headersOpen, setHeadersOpen] = useState(headers.length > 0);
  const [previewOpen, setPreviewOpen] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [testError, setTestError] = useState<string | null>(null);
  const [rotating, setRotating] = useState(false);
  const [secret, setSecret] = useState<string | null>(null);
  // A secret made as the webhook was saved, shown this once, with what to call it.
  const [shown, setShown] = useState<{ title: string; secret: string } | null>(null);
  // The last test was of something not saved yet: unsigned.
  const [testedDraft, setTestedDraft] = useState(false);

  const address = url.trim();
  // The address isn't the saved one, or what was saved can't be read: sending it again makes a new secret.
  const moved = editing && (address !== webhook.url || !webhook.readable);
  // A new address takes the headers' values again: saved ones go to the saved address only.
  const retype = editing && address !== "" && address !== webhook.url && headers.some((h) => h.saved && !h.value.trim());
  const libraryList = libraries.data ?? [];
  const people = users.data ?? [];
  const busy = create.isPending || update.isPending;
  /** What was tested isn't what the form holds any more. */
  const untest = () => {
    test.reset();
    setTestError(null);
  };
  const changeHeaders = (next: (now: HeaderRow[]) => HeaderRow[]) => {
    setHeaders(next);
    untest();
  };

  const choose = (next: Preset) => {
    setChoice(next);
    if (!named) setName(t(`webhooks.formats.${next}.name`));
    if (!picked) setEventList(LOOKS[next].events);
    untest();
  };

  const headerInputs = (): WebhookHeaderInput[] =>
    headers
      .filter((h) => h.name.trim())
      .map((h) => (h.value.trim() ? { name: h.name.trim(), value: h.value.trim() } : { name: h.name.trim() }));

  /** What's wrong before anything is sent, if anything is. */
  const problem = (): string | null => {
    if (!address) return t("webhooks.form.needAddress");
    if (retype) return t("webhooks.form.retypeHeaders");
    if (headers.some((h) => !h.name.trim() && h.value.trim())) return t("webhooks.form.needHeaderName");
    if (headers.some((h) => h.name.trim() && !h.saved && !h.value.trim())) return t("webhooks.form.needValue");
    return null;
  };

  const sendTest = () => {
    setTestError(null);
    const wrong = problem();
    if (wrong) return setTestError(wrong);
    const asSaved = editing && !moved;
    setTestedDraft(!asSaved || webhook.format !== format);
    test.mutate(
      asSaved
        ? { id: webhook.id, name: name.trim() || webhook.name, format, headers: headerInputs() }
        : { name: name.trim() || t(`webhooks.formats.${choice}.name`), format, url: address, headers: headerInputs() },
      { onError: (err) => setTestError(errorMessage(err)) },
    );
  };

  const submit = (e: FormEvent) => {
    e.preventDefault();
    // Enter pressed again while it saves would add it twice.
    if (busy) return;
    setError(null);
    if (!name.trim()) return setError(t("webhooks.form.needName"));
    if (events.length === 0) return setError(t("webhooks.form.noEvents"));
    // A library or an account removed since it was chosen is left out.
    const libraryChoice = libraryIds && libraries.data ? libraryIds.filter((id) => libraryList.some((l) => l.id === id)) : libraryIds;
    const userChoice = userIds && users.data ? userIds.filter((id) => people.some((u) => u.id === id)) : userIds;
    if ((libraryChoice && libraryChoice.length === 0) || (userChoice && userChoice.length === 0)) return setError(t("webhooks.form.pickOne"));
    const wrong = problem();
    if (wrong) return setError(wrong);
    // The address too, though it is the saved one: another administrator may have changed it since, and
    // the headers typed here are for this one.
    const fields = { name: name.trim(), format, url: address, events, library_ids: libraryChoice, user_ids: userChoice, headers: headerInputs() };
    if (editing) {
      update.mutate(
        { id: webhook.id, patch: fields },
        {
          onSuccess: (saved) => {
            toast.success(t("webhooks.form.saved"));
            // A new secret, for Pley's own format chosen now, or an unreadable one's address typed again.
            // Home Assistant's webhook trigger checks no signature.
            if (saved.secret && choice !== "homeassistant") setShown({ title: t("webhooks.form.newSecretTitle", { name: saved.name }), secret: saved.secret });
            else onClose();
          },
          onError: (err) => setError(errorMessage(err)),
        },
      );
    } else {
      create.mutate(
        { ...fields, enabled: true },
        {
          onSuccess: (made) => {
            toast.success(t("webhooks.form.created", { name: made.name }));
            // Only Pley's own format is signed: its secret is shown this once.
            if (made.format === "pley" && choice !== "homeassistant") {
              setShown({ title: t("webhooks.form.createdTitle", { name: made.name }), secret: made.secret });
            } else onClose();
          },
          onError: (err) => setError(errorMessage(err)),
        },
      );
    }
  };

  if (shown) {
    return (
      <Modal
        open
        onClose={onClose}
        title={shown.title}
        size="lg"
        footer={
          <Button variant="primary" onClick={onClose}>
            {t("common:actions.done")}
          </Button>
        }
      >
        <SecretPanel secret={shown.secret} />
      </Modal>
    );
  }

  const toggle = <T,>(list: T[], value: T) => (list.includes(value) ? list.filter((v) => v !== value) : [...list, value]);
  const libraryNames = libraryIds?.map((id) => libraryList.find((l) => l.id === id)?.name).filter(Boolean);
  const peopleNames = userIds?.map((id) => people.find((u) => u.id === id)?.name).filter(Boolean);
  const limitsSummary = [
    libraryIds ? libraryNames?.join(", ") : t("webhooks.form.allLibraries"),
    userIds ? peopleNames?.join(", ") : t("webhooks.form.everyone"),
  ].join(" · ");

  return (
    <>
      <Modal
        open
        onClose={onClose}
        locked={busy}
        size="lg"
        align="top"
        title={editing ? t("webhooks.form.editTitle") : t("webhooks.form.newTitle")}
        footer={
          // On a phone the test and how it went get a row of their own, above the buttons.
          <div className="flex w-full flex-wrap items-center justify-end gap-x-2 gap-y-3">
            <div className="mr-auto flex min-w-0 basis-full items-center gap-3 sm:basis-auto">
              <Button variant="outline" size="sm" icon={<Send className="size-3.5" />} loading={test.isPending} onClick={sendTest} className="shrink-0">
                {t("webhooks.form.test")}
              </Button>
              <div role="status" className="min-w-0 text-xs">
                <TestResultLine result={test.data} error={testError} />
                {test.data && testedDraft && choice === "pley" ? <span className="mt-0.5 block text-subtle">{t("webhooks.form.testUnsigned")}</span> : null}
              </div>
            </div>
            <Button variant="ghost" onClick={onClose} disabled={busy}>
              {t("common:actions.cancel")}
            </Button>
            <Button variant="primary" type="submit" form="webhook-form" loading={busy}>
              {editing ? t("webhooks.form.save") : t("webhooks.form.create")}
            </Button>
          </div>
        }
      >
        <form id="webhook-form" onSubmit={submit} className="space-y-5">
          {/* Enter submits; first, as the last child's gap would show below the form. */}
          <button type="submit" className="hidden" />
          <fieldset>
            <legend className="mb-1.5 text-sm font-medium">{t("webhooks.form.sendTo")}</legend>
            {/* On a phone the tiles would push the rest of the form off the screen. */}
            <div className="space-y-1.5 sm:hidden">
              <Select aria-label={t("webhooks.form.sendTo")} value={choice} onChange={(e) => choose(e.target.value as Preset)} className="w-full">
                {CHOICES.map((c) => (
                  <option key={c} value={c}>
                    {t(`webhooks.formats.${c}.name`)}
                  </option>
                ))}
              </Select>
              <p className="text-xs text-subtle">{t(`webhooks.formats.${choice}.hint`)}</p>
            </div>
            <div className="hidden grid-cols-2 gap-2 sm:grid">
              {CHOICES.map((c) => (
                <label key={c} className={cn("relative cursor-pointer", c === "pley" && "col-span-2")}>
                  <input
                    type="radio"
                    name="webhook-format"
                    value={c}
                    checked={choice === c}
                    onChange={() => choose(c)}
                    className="peer sr-only"
                  />
                  <span
                    className={cn(
                      "flex h-full items-center gap-3 rounded-lg border p-2.5 transition-colors peer-focus-visible:ring-2 peer-focus-visible:ring-accent",
                      choice === c ? "border-accent bg-accent/5" : "border-border hover:border-border-strong hover:bg-fg/5",
                    )}
                  >
                    <FormatIcon preset={c} size="sm" />
                    <span className="min-w-0 flex-1">
                      <span className="block text-sm font-medium">{t(`webhooks.formats.${c}.name`)}</span>
                      <span className="line-clamp-2 block text-xs text-subtle">{t(`webhooks.formats.${c}.hint`)}</span>
                    </span>
                    {choice === c ? <Check className="size-4 shrink-0 text-accent" strokeWidth={3} /> : null}
                  </span>
                </label>
              ))}
            </div>
          </fieldset>

          <div className="space-y-1.5">
            <label htmlFor="webhook-name" className="block text-sm font-medium">
              {t("webhooks.form.name")}
            </label>
            <TextInput
              id="webhook-name"
              maxLength={MAX_NAME}
              autoComplete="off"
              data-autofocus
              value={name}
              onChange={(e) => {
                setName(e.target.value);
                setNamed(true);
              }}
            />
          </div>

          <div className="space-y-1.5">
            <label htmlFor="webhook-url" className="block text-sm font-medium">
              {t("webhooks.form.address")}
            </label>
            <TextInput
              id="webhook-url"
              type="url"
              inputMode="url"
              autoComplete="off"
              spellCheck={false}
              maxLength={2048}
              value={url}
              placeholder={LOOKS[choice].placeholder}
              onChange={(e) => {
                setUrl(e.target.value);
                untest();
              }}
              className="font-mono text-xs"
            />
            <p className="text-xs text-subtle">{t(`webhooks.addressHelp.${choice}`)}</p>
            {editing && webhook.url === null ? (
              <p className="flex items-start gap-1.5 text-xs text-fg/80">
                <TriangleAlert className="mt-px size-3.5 shrink-0 text-warning" />
                {t("webhooks.form.addressUnreadable")}
              </p>
            ) : null}
            {plainHttpBeyondHome(url) ? (
              <p className="flex items-start gap-1.5 text-xs text-fg/80">
                <TriangleAlert className="mt-px size-3.5 shrink-0 text-warning" />
                {t("webhooks.form.plainHttp")}
              </p>
            ) : null}
          </div>

          <fieldset>
            <legend className="mb-1.5 text-sm font-medium">{t("webhooks.form.events")}</legend>
            <div className="divide-y divide-border rounded-lg border border-border">
              {WEBHOOK_EVENT_GROUPS.map(({ group, events: inGroup }) => {
                const chosen = inGroup.filter((e) => events.includes(e));
                return (
                  <fieldset key={group} className="px-2 pb-3 pt-1.5">
                    <legend className="sr-only">{t(`webhooks.groups.${group}`)}</legend>
                    <CheckRow
                      id={`webhook-group-${group}`}
                      checked={chosen.length === inGroup.length}
                      mixed={chosen.length > 0 && chosen.length < inGroup.length}
                      onChange={() =>
                        setEvents((now) =>
                          chosen.length === inGroup.length ? now.filter((e) => !inGroup.includes(e)) : [...new Set([...now, ...inGroup])],
                        )
                      }
                    >
                      <span className="font-semibold">{t(`webhooks.groups.${group}`)}</span>
                    </CheckRow>
                    <div className="mt-0.5 flex flex-wrap gap-1.5 pl-[2.125rem] pr-1">
                      {inGroup.map((event) => (
                        <EventPill
                          key={event}
                          short={t(`webhooks.events.${event}.short`)}
                          label={t(`webhooks.events.${event}.label`)}
                          checked={events.includes(event)}
                          onChange={() => setEvents((now) => toggle(now, event))}
                        />
                      ))}
                    </div>
                  </fieldset>
                );
              })}
            </div>
          </fieldset>

          <div className="space-y-2">
            <Disclosure title={t("webhooks.form.limits")} summary={limitsSummary} open={limitsOpen} onToggle={() => setLimitsOpen((o) => !o)}>
              <div className="grid gap-4 sm:grid-cols-2">
                <fieldset>
                  <legend className="text-sm font-medium">{t("webhooks.form.libraries")}</legend>
                  <p className="mb-1 text-xs text-subtle">{t("webhooks.form.librariesHint")}</p>
                  {/* The rows' own padding, so their boxes line up with the heading. */}
                  <div className="-ml-2">
                    <CheckRow id="webhook-all-libraries" checked={libraryIds === null} onChange={() => setLibraryIds((ids) => (ids === null ? [] : null))}>
                      {t("webhooks.form.allLibraries")}
                    </CheckRow>
                    {libraryIds !== null ? (
                      <div className="ml-4 border-l border-border pl-1">
                        {libraryList.map((l) => (
                          <CheckRow key={l.id} id={`webhook-library-${l.id}`} checked={libraryIds.includes(l.id)} onChange={() => setLibraryIds((ids) => toggle(ids ?? [], l.id))}>
                            {l.name}
                          </CheckRow>
                        ))}
                      </div>
                    ) : null}
                  </div>
                </fieldset>
                <fieldset>
                  <legend className="text-sm font-medium">{t("webhooks.form.people")}</legend>
                  <p className="mb-1 text-xs text-subtle">{t("webhooks.form.peopleHint")}</p>
                  <div className="-ml-2">
                    <CheckRow id="webhook-everyone" checked={userIds === null} onChange={() => setUserIds((ids) => (ids === null ? [] : null))}>
                      {t("webhooks.form.everyone")}
                    </CheckRow>
                    {userIds !== null ? (
                      <div className="ml-4 max-h-48 overflow-y-auto border-l border-border pl-1">
                        {people.map((u) => (
                          <CheckRow key={u.id} id={`webhook-user-${u.id}`} checked={userIds.includes(u.id)} onChange={() => setUserIds((ids) => toggle(ids ?? [], u.id))}>
                            {u.name}
                          </CheckRow>
                        ))}
                      </div>
                    ) : null}
                  </div>
                </fieldset>
              </div>
            </Disclosure>
            <Disclosure
              title={t("webhooks.form.headers")}
              summary={headers.filter((h) => h.name.trim()).map((h) => h.name.trim()).join(", ")}
              open={headersOpen}
              onToggle={() => setHeadersOpen((o) => !o)}
            >
              <p className="text-xs text-subtle">{t("webhooks.form.headersHint")}</p>
              {retype ? (
                <p className="flex items-start gap-1.5 text-xs text-fg/80">
                  <TriangleAlert className="mt-px size-3.5 shrink-0 text-warning" />
                  {t("webhooks.form.retypeHeaders")}
                </p>
              ) : null}
              {headers.map((h, i) => (
                <div key={h.key} className="flex items-center gap-2">
                  <TextInput
                    aria-label={t("webhooks.form.headerName")}
                    placeholder={t("webhooks.form.headerName")}
                    value={h.name}
                    maxLength={64}
                    autoComplete="off"
                    spellCheck={false}
                    onChange={(e) => changeHeaders((all) => all.map((x, j) => (j === i ? { ...x, name: e.target.value, saved: false } : x)))}
                    className="w-2/5 font-mono text-xs"
                  />
                  <TextInput
                    type="password"
                    aria-label={t("webhooks.form.headerValue")}
                    placeholder={h.saved ? t("webhooks.form.headerSaved") : t("webhooks.form.headerValue")}
                    value={h.value}
                    maxLength={2048}
                    // Not a password of the user's: the browser mustn't offer or save one.
                    autoComplete="new-password"
                    spellCheck={false}
                    onChange={(e) => changeHeaders((all) => all.map((x, j) => (j === i ? { ...x, value: e.target.value } : x)))}
                    className="min-w-0 flex-1 font-mono text-xs"
                  />
                  <TipButton
                    label={t("webhooks.form.removeHeader", { name: h.name || t("webhooks.form.headerName") })}
                    tip={t("common:actions.remove")}
                    size="sm"
                    onClick={() => changeHeaders((all) => all.filter((_, j) => j !== i))}
                    className="hover:text-danger"
                  >
                    <Trash2 className="size-4" />
                  </TipButton>
                </div>
              ))}
              {headers.length < MAX_HEADERS ? (
                <Button
                  size="sm"
                  variant="ghost"
                  icon={<Plus className="size-4" />}
                  onClick={() => changeHeaders((all) => [...all, { key: nextRow++, name: format === "ntfy" ? "Authorization" : "", value: "", saved: false }])}
                >
                  {t("webhooks.form.addHeader")}
                </Button>
              ) : null}
            </Disclosure>
            <Disclosure title={t("webhooks.form.preview")} open={previewOpen} onToggle={() => setPreviewOpen((o) => !o)}>
              <Preview format={format} events={events} />
            </Disclosure>
          </div>

          {/* One of another format has no secret yet: saving it as this one makes it. */}
          {editing && format === "pley" && webhook.format === "pley" ? (
            <section className="space-y-2 rounded-lg border border-border p-3">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="min-w-0">
                  <h3 className="flex items-center gap-1.5 text-sm font-medium">
                    <KeyRound className="size-4 text-accent" /> {t("webhooks.form.secret")}
                  </h3>
                  <p className="text-xs text-subtle">
                    {t("webhooks.form.secretHint")}
                    {webhook.previous_secret_until ? ` ${t("webhooks.form.previousUntil", { when: formatRelative(webhook.previous_secret_until) })}` : ""}
                  </p>
                </div>
                <Button size="sm" variant="outline" onClick={() => setRotating(true)} loading={rotate.isPending}>
                  {t("webhooks.form.newSecret")}
                </Button>
              </div>
              {secret ? <SecretPanel secret={secret} /> : null}
            </section>
          ) : null}

          {error ? (
            <p role="alert" className="text-sm text-danger">
              {error}
            </p>
          ) : null}
        </form>
      </Modal>
      {editing ? (
        <ConfirmModal
          open={rotating}
          onClose={() => setRotating(false)}
          title={t("webhooks.form.rotateTitle")}
          message={t("webhooks.form.rotateMessage")}
          confirmLabel={t("webhooks.form.newSecret")}
          loading={rotate.isPending}
          onConfirm={() =>
            rotate.mutate(webhook.id, {
              onSuccess: (made) => {
                setSecret(made.secret);
                setRotating(false);
              },
              onError: (err) => toast.error(errorMessage(err)),
            })
          }
        />
      ) : null}
    </>
  );
}
