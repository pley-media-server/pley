import { useState, type FormEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { errorMessage } from "@/api/client";
import { useDisableTwoStep, useEnableTwoStep, useNewRecoveryCodes, useServer, useStartTwoStep, useTwoStep } from "@/api/hooks";
import type { TwoStepSetup, TwoStepStatus } from "@/api/types";
import { useAuth } from "@/auth";
import { Modal } from "@/components/Modal";
import { useToast } from "@/components/Toast";
import { Button, Field, TextInput } from "@/components/ui";
import { cn } from "@/lib/cn";
import { formatDay } from "@/lib/format";
import { codeKind } from "@/lib/twoStep";
import { useWithConfirmation } from "./ConfirmIdentity";
import { RecoveryCodesView, ScanSetup } from "./TwoStepSetup";

/**
 * Where the dialog is: showing the status, asking for the password (and, to
 * move to another app, a code of the current one), scanning, turning off,
 * or showing new codes.
 */
type Stage =
  | { kind: "status" }
  | { kind: "password"; next: "setup" | "codes" | "move" }
  | { kind: "scan"; setup: TwoStepSetup; moving: boolean }
  | { kind: "off" }
  | { kind: "codes"; codes: string[]; after: "on" | "moved" | "renewed" };

/** Recovery codes left at which the card suggests making new ones. */
const FEW_CODES = 3;

/**
 * Two-step sign-in, from Account: a code from an authenticator app after
 * the password. `start="setup"` opens it at setting one up.
 */
export function TwoStepDialog({ open, onClose, start }: { open: boolean; onClose: () => void; start?: "setup" }) {
  const { t } = useTranslation("pages");
  return (
    <Modal open={open} onClose={onClose} title={t("twoStep.title")}>
      {/* Opened again, it starts over. */}
      {open ? <Stages start={start} onClose={onClose} /> : null}
    </Modal>
  );
}

function Stages({ start, onClose }: { start?: "setup"; onClose: () => void }) {
  const { t } = useTranslation(["pages", "common"]);
  const status = useTwoStep();
  const [stage, setStage] = useState<Stage>(start === "setup" ? { kind: "password", next: "setup" } : { kind: "status" });
  const done = () => setStage({ kind: "status" });
  // Leaving the first step of setting it up leaves the dialog: there is no status to go back to.
  const cancel = () => (status.data?.enabled ? done() : onClose());

  return stage.kind === "password" ? (
    <PasswordStep
      next={stage.next}
      onCancel={cancel}
      onSetup={(setup) => setStage({ kind: "scan", setup, moving: stage.next === "move" })}
      onCodes={(codes) => setStage({ kind: "codes", codes, after: "renewed" })}
    />
  ) : stage.kind === "scan" ? (
    <ScanStep
      setup={stage.setup}
      moving={stage.moving}
      onCancel={cancel}
      onDone={(codes) => setStage({ kind: "codes", codes, after: stage.moving ? "moved" : "on" })}
    />
  ) : stage.kind === "off" ? (
    <TurnOff onCancel={done} onOff={onClose} />
  ) : stage.kind === "codes" ? (
    <SavedCodes codes={stage.codes} after={stage.after} onDone={done} />
  ) : status.isPending ? (
    <p className="text-sm text-subtle">{t("common:states.loading")}</p>
  ) : status.isError ? (
    <p className="text-sm text-danger">{errorMessage(status.error)}</p>
  ) : (
    <Status
      status={status.data}
      onSetUp={() => setStage({ kind: "password", next: "setup" })}
      onMove={() => setStage({ kind: "password", next: "move" })}
      onNewCodes={() => setStage({ kind: "password", next: "codes" })}
      onTurnOff={() => setStage({ kind: "off" })}
    />
  );
}

function Status({
  status,
  onSetUp,
  onMove,
  onNewCodes,
  onTurnOff,
}: {
  status: TwoStepStatus;
  onSetUp: () => void;
  onMove: () => void;
  onNewCodes: () => void;
  onTurnOff: () => void;
}) {
  const { t } = useTranslation("pages");
  // The server requires it: it stays on, unless the account has a passkey to sign in with.
  const server = useServer();
  const user = useAuth();
  const required = !!server.data?.two_step_required && !user.passkeys;
  if (!status.enabled) {
    return (
      <>
        <p className="text-sm text-muted">{t("twoStep.intro")}</p>
        <div className="mt-4 flex justify-end">
          <Button variant="primary" onClick={onSetUp}>
            {t("twoStep.setUp")}
          </Button>
        </div>
      </>
    );
  }
  const left = status.recovery_codes_left;
  return (
    <>
      <p className="text-sm text-muted">
        {t("twoStep.onSince", { date: formatDay(status.since) })}
        {required ? ` ${t("twoStep.required")}` : null}
      </p>
      <p className={cn("mt-2 text-sm", left <= FEW_CODES ? "text-danger" : "text-subtle")}>
        {left === 0
          ? t("twoStep.noCodesLeft")
          : left <= FEW_CODES
            ? t("twoStep.fewCodesLeft", { count: left })
            : t("twoStep.codesLeft", { count: left })}
      </p>
      {/* One under the other, the likeliest first: in a row, the longer languages' three break in two. */}
      <div className="mt-4 flex flex-col gap-2">
        <Button variant="outline" onClick={onNewCodes}>
          {t("twoStep.newCodes")}
        </Button>
        <Button variant="ghost" onClick={onMove} title={t("twoStep.useAnotherAppHint")}>
          {t("twoStep.useAnotherApp")}
        </Button>
        {required ? null : (
          <Button variant="ghost" onClick={onTurnOff}>
            {t("twoStep.turnOff")}
          </Button>
        )}
      </div>
    </>
  );
}

/** New recovery codes, shown once, with what came before them. */
function SavedCodes({ codes, after, onDone }: { codes: string[]; after: "on" | "moved" | "renewed"; onDone: () => void }) {
  const { t } = useTranslation("pages");
  const user = useAuth();
  const server = useServer();
  return (
    <RecoveryCodesView
      codes={codes}
      username={user.username}
      serverName={server.data?.name}
      note={after === "on" ? t("twoStep.noteOn") : after === "moved" ? t("twoStep.noteMoved") : undefined}
      onDone={onDone}
    />
  );
}

function Problem({ children }: { children: ReactNode }) {
  return children ? <p className="text-sm text-danger">{children}</p> : null;
}

/**
 * Changing how the account signs in takes its password: a session alone
 * isn't enough. Moving to another app takes a code of the current one too
 * (or a recovery code, for a phone that's gone). An account without a
 * password confirms who it is another way instead, and gives a code for new
 * recovery codes as well.
 */
function PasswordStep({
  next,
  onCancel,
  onSetup,
  onCodes,
}: {
  next: "setup" | "codes" | "move";
  onCancel: () => void;
  onSetup: (setup: TwoStepSetup) => void;
  onCodes: (codes: string[]) => void;
}) {
  const { t } = useTranslation(["pages", "common"]);
  const user = useAuth();
  const start = useStartTwoStep();
  const codes = useNewRecoveryCodes();
  const [password, setPassword] = useState("");
  const [code, setCode] = useState("");
  const [error, setError] = useState<string | null>(null);
  const busy = start.isPending || codes.isPending;
  const moving = next === "move";
  const withPassword = user.has_password;
  const withCode = moving || (next === "codes" && !withPassword);
  // The server asks an account that can't answer with its password alone
  // (it has none, or signs in with its passkey) to confirm who it is.
  const { run, dialog } = useWithConfirmation();

  const onSubmit = (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    const onError = (err: unknown) => setError(errorMessage(err));
    const body = { ...(withPassword ? { password } : {}), ...(withCode ? { code: code.trim() } : {}) };
    if (next === "codes") run(() => codes.mutateAsync(body).then((res) => onCodes(res.recovery_codes)), onError);
    else run(() => start.mutateAsync(body).then(onSetup), onError);
  };

  return (
    <>
      <form onSubmit={onSubmit} className="space-y-3">
        <p className="text-sm text-muted">
          {next === "setup" ? t("twoStep.needApp") : moving ? t("twoStep.moveHint") : t("twoStep.newCodesHint")}
        </p>
        <div className={cn("grid gap-3", withPassword && withCode && "sm:grid-cols-2")}>
          {withPassword ? (
            <Field label={t("fields.yourPassword")} htmlFor="two-step-password">
              <TextInput
                id="two-step-password"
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
            <Field label={t("twoStep.currentCode")} htmlFor="two-step-current-code" hint={t("twoStep.currentCodeHint")}>
              <TextInput
                id="two-step-current-code"
                autoComplete="one-time-code"
                autoCapitalize="off"
                spellCheck={false}
                value={code}
                onChange={(e) => setCode(e.target.value)}
                required
              />
            </Field>
          ) : null}
        </div>
        <Problem>{error}</Problem>
        <div className="flex justify-end gap-2">
          <Button variant="ghost" onClick={onCancel} disabled={busy}>
            {t("common:actions.cancel")}
          </Button>
          <Button type="submit" variant="primary" loading={busy} disabled={(withPassword && !password) || (withCode && !codeKind(code))}>
            {next === "codes" ? t("twoStep.makeNewCodes") : t("common:actions.continue")}
          </Button>
        </div>
      </form>
      {dialog}
    </>
  );
}

/** The QR code (or the key, or a link on phones) and the first code from the app, which turns it on or moves it. */
function ScanStep({
  setup,
  moving,
  onCancel,
  onDone,
}: {
  setup: TwoStepSetup;
  moving: boolean;
  onCancel: () => void;
  onDone: (codes: string[]) => void;
}) {
  const { t } = useTranslation("pages");
  const enable = useEnableTwoStep();
  const toast = useToast();
  const [error, setError] = useState<string | null>(null);

  const confirm = (code: string) => {
    setError(null);
    enable.mutate(code, {
      onSuccess: (res) => {
        toast.success(moving ? t("twoStep.movedToast") : t("twoStep.onToast"));
        onDone(res.recovery_codes);
      },
      onError: (err) => setError(errorMessage(err)),
    });
  };

  return (
    <ScanSetup
      setup={setup}
      busy={enable.isPending}
      error={error}
      submitLabel={moving ? t("twoStep.useThisApp") : t("twoStep.turnOn")}
      onCode={confirm}
      onCancel={onCancel}
    />
  );
}

/**
 * Turning it off takes the password and a code: neither alone can. An
 * account without a password confirms who it is another way instead.
 */
function TurnOff({ onCancel, onOff }: { onCancel: () => void; onOff: () => void }) {
  const { t } = useTranslation(["pages", "common"]);
  const user = useAuth();
  const disable = useDisableTwoStep();
  const toast = useToast();
  const [password, setPassword] = useState("");
  const [code, setCode] = useState("");
  const [error, setError] = useState<string | null>(null);
  const withPassword = user.has_password;
  const { run, dialog } = useWithConfirmation();

  const onSubmit = (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    run(
      () =>
        disable.mutateAsync({ ...(withPassword ? { password } : {}), code: code.trim() }).then(() => {
          toast.success(t("twoStep.offToast"));
          onOff();
        }),
      (err) => setError(errorMessage(err)),
    );
  };

  return (
    <>
      <form onSubmit={onSubmit} className="space-y-3">
        <p className="text-sm text-muted">{t("twoStep.turnOffHint")}</p>
        <div className={cn("grid gap-3", withPassword && "sm:grid-cols-2")}>
          {withPassword ? (
            <Field label={t("fields.yourPassword")} htmlFor="two-step-off-password">
              <TextInput
                id="two-step-off-password"
                type="password"
                autoComplete="current-password"
                data-autofocus
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                required
              />
            </Field>
          ) : null}
          <Field label={t("fields.code")} htmlFor="two-step-off-code">
            <TextInput
              id="two-step-off-code"
              autoComplete="one-time-code"
              autoCapitalize="off"
              spellCheck={false}
              value={code}
              onChange={(e) => setCode(e.target.value)}
              required
            />
          </Field>
        </div>
        <Problem>{error}</Problem>
        <div className="flex justify-end gap-2">
          <Button variant="ghost" onClick={onCancel} disabled={disable.isPending}>
            {t("common:actions.cancel")}
          </Button>
          <Button type="submit" variant="danger" loading={disable.isPending} disabled={(withPassword && !password) || !codeKind(code)}>
            {t("twoStep.turnOff")}
          </Button>
        </div>
      </form>
      {dialog}
    </>
  );
}
