import { useState } from "react";
import { Check, CircleAlert, CircleCheck, CircleHelp, Copy, Plus, ShieldAlert, Sparkles, TriangleAlert, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { errorMessage } from "@/api/client";
import { useLibraries } from "@/api/hooks";
import {
  useAddTranscoder,
  useTestTranscoder,
  useUpdateTranscoder,
  type FolderCheck,
  type PathMap,
  type RemoteTranscoder,
  type TranscoderInput,
  type TranscoderTest,
} from "@/api/transcoders";
import type { HwAccel } from "@/api/types";
import { Modal } from "@/components/Modal";
import { useToast } from "@/components/Toast";
import { Button, Field, IconButton, Select, TextInput } from "@/components/ui";
import { cn } from "@/lib/cn";
import { copyText } from "@/lib/clipboard";
import { accelName } from "./transcodeChoices";

/** The port Pley's transcoder listens on unless told another. */
const PORT = 7540;
/** The most streams a server gives one transcoder. */
const MOST_STREAMS = 64;
/** A transcoder takes no shorter token. */
const TOKEN_MIN = 16;

interface Form extends TranscoderInput {
  token: string;
}

function blank(): Form {
  return { name: "", url: "", token: "", enabled: true, max_streams: 0, hwaccel: "auto", paths: [] };
}

/** A token no one would guess: 32 random bytes, in letters and digits a command line takes as they are. */
export function newToken(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(32));
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}

/** The address as the server saves it, or `null` while it isn't one: `http(s)://host:port`. */
export function addressOf(typed: string): URL | null {
  try {
    const url = new URL(typed.trim());
    const bare = (url.pathname === "/" || url.pathname === "") && !url.search && !url.hash && !url.username && !url.password;
    return (url.protocol === "http:" || url.protocol === "https:") && url.hostname && bare ? url : null;
  } catch {
    return null;
  }
}

/** Adds a remote transcoder, or changes one (`transcoder`). */
export function RemoteTranscoderModal({ transcoder, open, onClose }: { transcoder: RemoteTranscoder | null; open: boolean; onClose: () => void }) {
  return open ? <TranscoderForm key={transcoder?.id ?? "new"} transcoder={transcoder} onClose={onClose} /> : null;
}

function TranscoderForm({ transcoder, onClose }: { transcoder: RemoteTranscoder | null; onClose: () => void }) {
  const { t } = useTranslation(["settings", "common"]);
  const toast = useToast();
  const add = useAddTranscoder();
  const update = useUpdateTranscoder();
  const test = useTestTranscoder();
  const libraries = useLibraries();
  const [form, setForm] = useState<Form>(() =>
    transcoder
      ? { ...blank(), ...transcoder, token: "", paths: transcoder.paths.map((p) => ({ ...p })) }
      : blank(),
  );
  // A token made here is shown, to be copied to the other computer; one typed stays hidden.
  const [generated, setGenerated] = useState(false);
  const [tested, setTested] = useState<{ form: string; result: TranscoderTest } | null>(null);
  const [testError, setTestError] = useState<string | null>(null);
  const set = <K extends keyof Form>(key: K, value: Form[K]) => {
    setForm((f) => ({ ...f, [key]: value }));
    setTestError(null);
  };
  const saving = add.isPending || update.isPending;

  const address = addressOf(form.url);
  const moved = transcoder !== null && address !== null && address.origin !== transcoder.url;
  // The saved token stays with the address it was entered for.
  const needsToken = transcoder === null || moved;
  const token = form.token.trim();
  const tokenShort = token !== "" && token.length < TOKEN_MIN;
  const paths = form.paths.map((p) => ({ from: p.from.trim(), to: p.to.trim() })).filter((p) => p.from !== "" || p.to !== "");
  const pathsHalf = paths.some((p) => p.from === "" || p.to === "");
  const complete = address !== null && !tokenShort && (token !== "" || !needsToken) && !pathsHalf;

  const body = (): TranscoderInput => {
    const { enabled, max_streams, hwaccel } = form;
    const name = form.name.trim() || address?.hostname || "";
    return { name, url: form.url.trim(), enabled, max_streams, hwaccel, paths, ...(token ? { token } : {}) };
  };
  // What a test found holds for the transcoder and the folders it looked at.
  const key = JSON.stringify([form.url.trim(), token, paths]);
  const result = tested?.form === key ? tested.result : null;
  // What it can encode with, once a test or the list says; every choice before.
  const accels: HwAccel[] = result?.ok ? result.accels : (transcoder?.accels ?? []);
  const accelChoices: HwAccel[] = ["auto", ...accels, "none"];
  if (!accelChoices.includes(form.hwaccel)) accelChoices.splice(1, 0, form.hwaccel);

  const runTest = () => {
    setTestError(null);
    test.mutate(
      { id: transcoder?.id, url: form.url.trim(), paths, ...(token ? { token } : {}) },
      { onSuccess: (r) => setTested({ form: key, result: r }), onError: (e) => setTestError(errorMessage(e)) },
    );
  };
  const save = () => {
    const done = {
      onSuccess: () => {
        toast.success(transcoder ? t("transcoder.remote.form.saved") : t("transcoder.remote.form.added"));
        onClose();
      },
      onError: (e: unknown) => toast.error(errorMessage(e)),
    };
    if (transcoder) update.mutate({ id: transcoder.id, input: body() }, done);
    else add.mutate(body(), done);
  };
  const setPath = (index: number, change: Partial<PathMap>) =>
    set(
      "paths",
      form.paths.map((p, i) => (i === index ? { ...p, ...change } : p)),
    );
  /** One row for each library folder not listed yet, to say where it is on the other computer. */
  const libraryFolders = (libraries.data ?? []).flatMap((l) => l.paths).filter((folder) => !form.paths.some((p) => p.from.trim() === folder));

  return (
    <Modal
      open
      onClose={onClose}
      locked={saving}
      size="lg"
      title={transcoder ? t("transcoder.remote.form.editTitle", { name: transcoder.name }) : t("transcoder.remote.form.addTitle")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose} disabled={saving}>
            {t("common:actions.cancel")}
          </Button>
          <Button onClick={runTest} loading={test.isPending} disabled={!complete || saving}>
            {t("transcoder.remote.form.test")}
          </Button>
          <Button variant="primary" onClick={save} loading={saving} disabled={!complete}>
            {transcoder ? t("common:actions.save") : t("transcoder.remote.form.add")}
          </Button>
        </>
      }
    >
      <form
        className="space-y-5"
        onSubmit={(e) => {
          e.preventDefault();
          if (complete) save();
        }}
      >
        <div className="grid gap-4 sm:grid-cols-[1fr_1.4fr]">
          <Field label={t("transcoder.remote.form.name")} htmlFor="remote-name">
            <TextInput
              id="remote-name"
              value={form.name}
              maxLength={64}
              onChange={(e) => set("name", e.target.value)}
              placeholder={address?.hostname || t("transcoder.remote.form.namePlaceholder")}
            />
          </Field>
          <Field
            label={t("transcoder.remote.form.address")}
            htmlFor="remote-url"
            hint={t("transcoder.remote.form.addressHint", { port: PORT })}
            error={form.url.trim() !== "" && address === null ? t("transcoder.remote.form.addressWrong", { example: `http://192.168.1.20:${PORT}` }) : null}
          >
            <TextInput
              id="remote-url"
              value={form.url}
              onChange={(e) => set("url", e.target.value)}
              placeholder={`http://192.168.1.20:${PORT}`}
              inputMode="url"
              autoComplete="off"
              spellCheck={false}
            />
          </Field>
        </div>
        {address?.protocol === "http:" ? (
          <p className="-mt-2 flex items-start gap-1.5 text-xs text-muted">
            <ShieldAlert className="mt-px size-3.5 shrink-0 text-warning" />
            <span>{t("transcoder.remote.form.plainHttp")}</span>
          </p>
        ) : null}

        <Field
          label={t("transcoder.remote.form.token")}
          htmlFor="remote-token"
          hint={moved ? t("transcoder.remote.form.tokenAgain") : transcoder ? t("transcoder.remote.form.tokenSaved") : t("transcoder.remote.form.tokenHint", { min: TOKEN_MIN })}
          error={tokenShort ? t("transcoder.remote.form.tokenShort", { min: TOKEN_MIN }) : null}
        >
          <div className="flex gap-2">
            <TextInput
              id="remote-token"
              type={generated ? "text" : "password"}
              value={form.token}
              onChange={(e) => {
                set("token", e.target.value);
                setGenerated(false);
              }}
              placeholder={transcoder && !moved ? "••••••••••••••••" : ""}
              autoComplete="new-password"
              spellCheck={false}
              className="min-w-0 flex-1 font-mono"
            />
            <Button
              variant="outline"
              icon={<Sparkles className="size-4" />}
              onClick={() => {
                set("token", newToken());
                setGenerated(true);
              }}
            >
              {t("transcoder.remote.form.generate")}
            </Button>
          </div>
        </Field>

        <SetUp token={generated ? token : ""} port={address?.port || String(address?.protocol === "https:" ? 443 : PORT)} />

        <div className="grid gap-4 sm:grid-cols-2">
          <Field label={t("transcoder.remote.form.accel")} htmlFor="remote-accel" hint={t("transcoder.remote.form.accelHint")}>
            <Select id="remote-accel" value={form.hwaccel} onChange={(e) => set("hwaccel", e.target.value as HwAccel)} className="w-full">
              {accelChoices.map((accel) => (
                <option key={accel} value={accel}>
                  {accelName(accel)}
                </option>
              ))}
            </Select>
          </Field>
          <Field label={t("transcoder.remote.form.streams")} htmlFor="remote-streams" hint={t("transcoder.remote.form.streamsHint")}>
            <TextInput
              id="remote-streams"
              type="number"
              min={0}
              max={MOST_STREAMS}
              value={form.max_streams}
              onChange={(e) => set("max_streams", Math.max(0, Math.min(MOST_STREAMS, Math.floor(Number(e.target.value)) || 0)))}
            />
          </Field>
        </div>

        <fieldset className="space-y-2">
          <legend className="text-sm font-medium text-fg">{t("transcoder.remote.form.folders")}</legend>
          <p className="text-xs text-subtle">{t("transcoder.remote.form.foldersHint")}</p>
          {form.paths.length ? (
            <ul className="space-y-2">
              {form.paths.map((p, index) => (
                <li key={index} className="grid grid-cols-[1fr_1fr_auto] items-center gap-2">
                  <TextInput
                    aria-label={t("transcoder.remote.form.folderHere")}
                    value={p.from}
                    onChange={(e) => setPath(index, { from: e.target.value })}
                    placeholder={t("transcoder.remote.form.folderHere")}
                    spellCheck={false}
                    className="font-mono text-xs"
                  />
                  <TextInput
                    aria-label={t("transcoder.remote.form.folderThere")}
                    value={p.to}
                    onChange={(e) => setPath(index, { to: e.target.value })}
                    placeholder={t("transcoder.remote.form.folderThere")}
                    spellCheck={false}
                    className="font-mono text-xs"
                  />
                  <IconButton
                    label={t("transcoder.remote.form.removeFolder")}
                    size="sm"
                    onClick={() =>
                      set(
                        "paths",
                        form.paths.filter((_, i) => i !== index),
                      )
                    }
                  >
                    <X className="size-4" />
                  </IconButton>
                </li>
              ))}
            </ul>
          ) : null}
          <div className="flex flex-wrap gap-2">
            <Button size="sm" variant="outline" icon={<Plus className="size-4" />} onClick={() => set("paths", [...form.paths, { from: "", to: "" }])}>
              {t("transcoder.remote.form.addFolder")}
            </Button>
            {libraryFolders.length ? (
              <Button size="sm" variant="ghost" onClick={() => set("paths", [...form.paths, ...libraryFolders.map((from) => ({ from, to: "" }))])}>
                {t("transcoder.remote.form.addLibraries")}
              </Button>
            ) : null}
          </div>
        </fieldset>

        {result ? <TestResult result={result} /> : testError ? <Failure>{testError}</Failure> : null}
        <button type="submit" hidden />
      </form>
    </Modal>
  );
}

/** How to start the transcoder on the other computer, with the token made here. */
function SetUp({ token, port }: { token: string; port: string }) {
  const { t } = useTranslation("settings");
  if (!token) return null;
  const listen = `0.0.0.0:${port}`;
  return (
    <div className="space-y-2 rounded-lg border border-border bg-surface-2/50 p-3">
      <div className="text-sm font-medium">{t("transcoder.remote.form.setup")}</div>
      <p className="text-xs text-muted">{t("transcoder.remote.form.setupHint")}</p>
      <Command label={t("transcoder.remote.form.setupLinux")} text={`PLEY_TRANSCODER_TOKEN=${token} pley-transcoder --listen ${listen}`} />
      <Command
        label={t("transcoder.remote.form.setupWindows")}
        text={`$env:PLEY_TRANSCODER_TOKEN="${token}"; .\\pley-transcoder.exe --listen ${listen}`}
      />
    </div>
  );
}

function Command({ label, text }: { label: string; text: string }) {
  const { t } = useTranslation(["settings", "common"]);
  const [copied, setCopied] = useState(false);
  return (
    <div>
      <div className="text-xs text-subtle">{label}</div>
      <div className="mt-1 flex items-start gap-1">
        <code className="min-w-0 flex-1 break-all rounded bg-fg/[0.06] px-2 py-1.5 font-mono text-xs">{text}</code>
        <IconButton
          label={copied ? t("common:actions.copied") : t("transcoder.remote.form.copy", { system: label })}
          size="sm"
          onClick={() =>
            void copyText(text).then((ok) => {
              if (!ok) return;
              setCopied(true);
              window.setTimeout(() => setCopied(false), 1500);
            })
          }
        >
          {copied ? <Check className="size-4 text-success" /> : <Copy className="size-4" />}
        </IconButton>
      </div>
    </div>
  );
}

function Failure({ children }: { children: React.ReactNode }) {
  return (
    <div className="flex items-start gap-3 rounded-lg border border-danger/30 bg-danger/[0.08] p-3 text-sm animate-fade-in" role="alert">
      <TriangleAlert className="mt-0.5 size-5 shrink-0 text-danger" />
      <div className="min-w-0 break-words">{children}</div>
    </div>
  );
}

function TestResult({ result }: { result: TranscoderTest }) {
  const { t } = useTranslation("settings");
  if (!result.ok) {
    return (
      <Failure>
        {result.unfit
          ? t(`transcoder.remote.unfit.${result.unfit}`, { version: result.version ?? "" })
          : t(`transcoder.remote.why.${result.why ?? "other"}`)}
        {result.detail ? <span className="mt-0.5 block text-xs text-muted">{result.detail}</span> : null}
      </Failure>
    );
  }
  const unread = result.folders.some((f) => f.reads === "missing" || f.reads === "failed");
  return (
    <div
      className={cn(
        "flex items-start gap-3 rounded-lg border p-3 text-sm animate-fade-in",
        unread ? "border-warning/40 bg-warning/[0.08]" : "border-success/30 bg-success/[0.08]",
      )}
      role="status"
    >
      {unread ? <TriangleAlert className="mt-0.5 size-5 shrink-0 text-warning" /> : <CircleCheck className="mt-0.5 size-5 shrink-0 text-success" />}
      <div className="min-w-0 flex-1">
        <div className="font-medium">
          {t("transcoder.remote.form.answers", { version: result.version ?? "?", ffmpeg: result.ffmpeg_version ?? "?", ms: result.ms })}
        </div>
        <div className="mt-0.5 text-muted">{t("transcoder.remote.form.takes", { count: result.takes })}</div>
        {result.folders.length ? (
          <ul className="mt-2 space-y-1">
            {result.folders.map((f) => (
              <Folder key={`${f.library}\n${f.folder}`} check={f} />
            ))}
          </ul>
        ) : null}
        {unread ? <div className="mt-2 text-xs text-muted">{t("transcoder.remote.form.missingHelp")}</div> : null}
      </div>
    </div>
  );
}

function Folder({ check: f }: { check: FolderCheck }) {
  const { t } = useTranslation("settings");
  const Icon = f.reads === "yes" ? CircleCheck : f.reads === "untried" ? CircleHelp : CircleAlert;
  return (
    <li className="flex items-start gap-1.5 text-xs">
      <Icon className={cn("mt-px size-3.5 shrink-0", f.reads === "yes" ? "text-success" : f.reads === "untried" ? "text-subtle" : "text-danger")} />
      <span className="min-w-0">
        <span className="font-medium">{f.library}</span> <span className="break-all font-mono text-muted">{f.theirs}</span>{" "}
        <span className={f.reads === "yes" || f.reads === "untried" ? "text-muted" : "text-danger"}>· {t(`transcoder.remote.form.reads.${f.reads}`)}</span>
      </span>
    </li>
  );
}
