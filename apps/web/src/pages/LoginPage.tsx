import { useEffect, useRef, useState, type FormEvent } from "react";
import { Navigate, useNavigate, useSearchParams } from "react-router";
import { useTranslation } from "react-i18next";
import { useQueryClient } from "@tanstack/react-query";
import { Fingerprint, KeyRound, Network } from "lucide-react";
import { errorMessage, isApiError } from "@/api/client";
import { fetchProfiles, keys, useLogin, useMe, useServer } from "@/api/hooks";
import { startProviderSignIn } from "@/api/provider";
import { useTailscaleHere } from "@/api/tailscale";
import type { TwoStepSetup, User } from "@/api/types";
import { Splash } from "@/auth";
import { Button, Field, TextInput } from "@/components/ui";
import { useDocumentTitle } from "@/lib/hooks";
import { asksWhoIsWatching, lastProfile } from "@/lib/lastProfile";
import { appShell, SWITCH_SERVER_PATH } from "@/lib/shell";
import {
  autofillSupported,
  fetchSignInOptions,
  getPasskey,
  notASignInAddress,
  passkeysSupported,
  signInWithPasskey,
  type PasskeyAnswer,
} from "@/lib/passkeys";
import { codeKind, isPasskeyStepError, isTwoStepError, twoStepSetupOf } from "@/lib/twoStep";
import { AuthLayout } from "./AuthLayout";
import { passkeyProblem } from "./PasskeysCard";
import { providerProblem } from "./ProviderCard";
import { tailscaleProblem } from "./TailscaleCard";
import { safeNext } from "./ProfilesPage";
import { RecoveryCodesView, ScanSetup } from "./TwoStepSetup";

/**
 * After the password: a code from the authenticator app (or a passkey of the
 * account); the account's passkey, when it is its only second step and the
 * server requires one; or, when the server requires two-step sign-in and
 * the account has none yet, setting it up (the secret came with the
 * answer), then its recovery codes. A passkey alone signs in from the first
 * step. The sign-in provider is a first step too: back from its page with
 * `?continue=provider`, the second step goes to the server with the ticket
 * in this browser's cookie. So is Tailscale, which the server asks again
 * with each try.
 */
type Step =
  | { kind: "password" }
  | { kind: "code" }
  | { kind: "passkey" }
  | { kind: "setup"; setup: TwoStepSetup }
  | { kind: "codes"; codes: string[]; user: User };

export function LoginPage() {
  const { t } = useTranslation(["pages", "common"]);
  useDocumentTitle(t("login.signIn"));
  const [params, setParams] = useSearchParams();
  const next = safeNext(params.get("next"));
  /** Signing in to allow an app (the OAuth authorize page). */
  const forApp = next === "/oauth/authorize" || next.startsWith("/oauth/authorize?");
  /** Signing in to allow a TV (the page for the code it shows). */
  const forTv = next === "/link" || next.startsWith("/link?");
  const navigate = useNavigate();
  const qc = useQueryClient();
  const server = useServer();
  const me = useMe(!server.data?.setup_required);
  const login = useLogin();
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [signingIn, setSigningIn] = useState(false);
  const [step, setStep] = useState<Step>({ kind: "password" });
  const [code, setCode] = useState("");
  /** A recovery code instead of one from the app. */
  const [recovery, setRecovery] = useState(false);
  /** Passkeys work at this address (one of the server's sign-in addresses), as the server answered. */
  const [passkeyHere, setPasskeyHere] = useState(false);
  /** The browser is asking for a passkey (its own dialog is open). */
  const [askingPasskey, setAskingPasskey] = useState(false);
  const [passkeyError, setPasskeyError] = useState<string | null>(null);
  /** The page isn't at one of the server's sign-in addresses: no provider either. */
  const [elsewhere, setElsewhere] = useState(false);
  /**
   * Signing in after the provider's page (its second step), or with
   * Tailscale, instead of a password.
   */
  const [via, setVia] = useState<"provider" | "tailscale" | null>(params.get("continue") === "provider" ? "provider" : null);
  /** Going to the provider's page. */
  const [toProvider, setToProvider] = useState(false);
  const [providerError, setProviderError] = useState<string | null>(() => {
    const code = params.get("provider_error");
    return code ? providerProblem(code) : null;
  });
  const providerName = server.data?.sign_in_provider;
  const [tailscaleError, setTailscaleError] = useState<string | null>(null);
  /** Ends the passkey suggestions in the username field, before another ceremony starts. */
  const autofill = useRef<AbortController | null>(null);
  const setupRequired = !!server.data?.setup_required;
  const signedIn = !!me.data;
  /** This device is someone's on the server's tailnet, and Tailscale sign-in is on. */
  const tailscale = useTailscaleHere(!!server.data && !setupRequired && !signedIn).data;

  // Whether passkeys work here, by asking for a challenge; where the browser
  // offers them among the username field's suggestions, that challenge waits
  // for one to be picked there.
  useEffect(() => {
    if (setupRequired || signedIn || !passkeysSupported()) return;
    const abort = new AbortController();
    autofill.current = abort;
    void (async () => {
      let options;
      try {
        options = await fetchSignInOptions();
      } catch (err) {
        if (notASignInAddress(err)) setElsewhere(true);
        return;
      }
      if (abort.signal.aborted) return;
      setPasskeyHere(true);
      if (!(await autofillSupported()) || abort.signal.aborted) return;
      try {
        const answer = await getPasskey(options, { mediation: "conditional", signal: abort.signal });
        if (answer) await finishWithPasskey(answer);
      } catch (err) {
        if (!abort.signal.aborted) setPasskeyError(passkeyProblem(err));
      }
    })();
    return () => abort.abort();
    // Once, as the page opens.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [setupRequired, signedIn]);

  // Back from the provider's page: which second step it is, or that it
  // took too long. The address keeps only where to go next.
  const continued = useRef(false);
  const ready = !!server.data && !setupRequired && !signedIn && !(me.isPending && me.fetchStatus === "fetching");
  useEffect(() => {
    if (via !== "provider" || !ready || continued.current) return;
    continued.current = true;
    signIn();
    setParams(
      (current) => {
        current.delete("continue");
        current.delete("provider_error");
        return current;
      },
      { replace: true },
    );
    // Once, as the page is ready.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ready]);


  // A household with several profiles picks one first, unless this browser
  // was last used as the profile signed in to and it has no PIN.
  const goOn = (user: User) => {
    void fetchProfiles(qc)
      .catch(() => [])
      .then((profiles) =>
        navigate(asksWhoIsWatching(user, profiles.length, lastProfile()) ? `/profiles?next=${encodeURIComponent(next)}` : next, {
          replace: true,
        }),
      );
  };

  /** Signs in with a passkey's answer alone. */
  async function finishWithPasskey(answer: PasskeyAnswer) {
    setSigningIn(true);
    try {
      const res = await signInWithPasskey(answer);
      qc.setQueryData(keys.me, res.user);
      goOn(res.user);
    } catch (err) {
      setSigningIn(false);
      setPasskeyError(passkeyProblem(err));
    }
  }

  /** Asks the browser for a passkey: `null` when the person closed its dialog. */
  const askPasskey = async (): Promise<PasskeyAnswer | null> => {
    autofill.current?.abort();
    setPasskeyError(null);
    login.reset();
    setAskingPasskey(true);
    try {
      return await getPasskey();
    } catch (err) {
      setPasskeyError(passkeyProblem(err));
      return null;
    } finally {
      setAskingPasskey(false);
    }
  };

  const signInWithAPasskey = async () => {
    const answer = await askPasskey();
    if (answer) await finishWithPasskey(answer);
  };

  /** The password's second step answered with a passkey of the account. */
  const secondStepWithPasskey = async () => {
    const answer = await askPasskey();
    if (answer) signIn(undefined, undefined, answer);
  };

  const signIn = (withCode?: string, setupId?: string, passkey?: PasskeyAnswer, through = via) => {
    setSigningIn(true);
    setPasskeyError(null);
    setProviderError(null);
    setTailscaleError(null);
    const step = {
      ...(withCode ? { code: withCode } : {}),
      ...(setupId ? { setup_id: setupId } : {}),
      ...(passkey ? { passkey } : {}),
    };
    login.mutate(
      through ? { via: through, ...step } : { username: username.trim(), password, ...step },
      {
        onSuccess: (res) => {
          // Set up on the way in: its recovery codes are shown once, first.
          if (res.recovery_codes?.length) setStep({ kind: "codes", codes: res.recovery_codes, user: res.user });
          else goOn(res.user);
        },
        onError: (err) => {
          setSigningIn(false);
          // The ticket from the provider took too long, or was used: from the start.
          if (through === "provider" && isApiError(err, 403) && err.code === "expired") {
            setVia(null);
            setStep({ kind: "password" });
            setProviderError(providerProblem("expired"));
            login.reset();
            return;
          }
          // Tailscale doesn't sign this device in: from the start, saying why.
          if (through === "tailscale" && !withCode && !passkey && !isTwoStepError(err) && !twoStepSetupOf(err) && !isPasskeyStepError(err)) {
            setVia(null);
            setStep({ kind: "password" });
            setTailscaleError(tailscaleProblem(err));
            login.reset();
            return;
          }
          const setup = twoStepSetupOf(err);
          if (setup) setStep({ kind: "setup", setup });
          else if (!withCode && !passkey && isTwoStepError(err)) setStep({ kind: "code" });
          else if (isPasskeyStepError(err)) setStep({ kind: "passkey" });
        },
      },
    );
  };

  const onSubmit = (e: FormEvent) => {
    e.preventDefault();
    signIn();
  };

  const onSubmitCode = (e: FormEvent) => {
    e.preventDefault();
    if (codeKind(code) && !login.isPending) signIn(code.trim());
  };

  const typeCode = (value: string) => {
    if (recovery) return setCode(value);
    const digits = value.replace(/\D/g, "").slice(0, 6);
    setCode(digits);
    // A whole code from the app goes right away.
    if (digits.length === 6 && !login.isPending) signIn(digits);
  };

  const chooseRecovery = (on: boolean) => {
    setRecovery(on);
    setCode("");
    login.reset();
  };

  /** Signs in as the person this device is on the tailnet. */
  const signInWithTailscale = () => {
    autofill.current?.abort();
    login.reset();
    setVia("tailscale");
    signIn(undefined, undefined, undefined, "tailscale");
  };

  /** Goes to the provider's page to sign in there. */
  const signInWithProvider = () => {
    autofill.current?.abort();
    setPasskeyError(null);
    setProviderError(null);
    login.reset();
    setToProvider(true);
    startProviderSignIn({ purpose: "sign_in", return_to: next }).catch((err: unknown) => {
      setToProvider(false);
      setProviderError(errorMessage(err));
    });
  };

  const back = () => {
    setVia(null);
    setStep({ kind: "password" });
    setPassword("");
    setPasskeyError(null);
    chooseRecovery(false);
  };

  if (server.data?.setup_required) return <Navigate to="/setup" replace />;
  if (me.data && !signingIn) return <Navigate to={next} replace />;
  if (server.isPending || (me.isPending && me.fetchStatus === "fetching")) return <Splash />;

  // 403: disabled account, 429: too many attempts; the server explains both,
  // and a wrong code. Asking for the code, or to set it up, isn't an error.
  const error = passkeyError
    ? passkeyError
    : providerError
      ? providerError
      : tailscaleError
      ? tailscaleError
      : !login.error
      ? null
      : isTwoStepError(login.error) || twoStepSetupOf(login.error) || isPasskeyStepError(login.error)
        ? login.variables?.code
          ? errorMessage(login.error)
          : null
        : isApiError(login.error, 403) && login.error.code === "passkey_refused"
          ? passkeyProblem(login.error)
          : isApiError(login.error, 401)
            ? t("login.wrongPassword")
            : errorMessage(login.error);

  const errorBox = error ? (
    <p role="alert" className="rounded-md border border-danger/40 bg-danger/10 px-3 py-2 text-sm text-danger">
      {error}
    </p>
  ) : null;

  if (step.kind === "passkey") {
    return (
      <AuthLayout title={t("login.codeTitle")} subtitle={t("login.passkeyStepHint")}>
        <div className="space-y-4">
          {errorBox}
          <Button
            variant="primary"
            size="lg"
            className="w-full"
            icon={<Fingerprint className="size-4" />}
            loading={askingPasskey || login.isPending || (signingIn && !login.isError && !passkeyError)}
            onClick={() => void secondStepWithPasskey()}
          >
            {t("login.usePasskey")}
          </Button>
          <div className="flex justify-end text-sm">
            <button type="button" className="text-muted hover:text-fg" onClick={back}>
              {t("common:actions.back")}
            </button>
          </div>
        </div>
      </AuthLayout>
    );
  }

  if (step.kind === "codes") {
    return (
      <AuthLayout title={t("twoStepSetup.saveYourCodes")} subtitle={t("login.codesSubtitle")}>
        <RecoveryCodesView
          codes={step.codes}
          username={step.user.username}
          serverName={server.data?.name}
          onDone={() => goOn(step.user)}
        />
      </AuthLayout>
    );
  }

  if (step.kind === "setup") {
    return (
      <AuthLayout
        title={t("twoStepSetup.setUpTitle")}
        subtitle={t("login.setupSubtitle", { server: server.data?.name ?? t("twoStepSetup.thisServer") })}
      >
        <ScanSetup
          // A new secret (the last one expired) starts the code over.
          key={step.setup.secret}
          stacked
          appsHint
          setup={step.setup}
          busy={login.isPending || (signingIn && !login.isError)}
          error={error}
          submitLabel={t("twoStepSetup.turnOnAndSignIn")}
          onCode={(value) => signIn(value, step.setup.id)}
          onCancel={back}
          cancelLabel={t("common:actions.back")}
        />
      </AuthLayout>
    );
  }

  if (step.kind === "code") {
    return (
      <AuthLayout title={t("login.codeTitle")} subtitle={recovery ? t("login.recoveryHint") : t("login.codeHint")}>
        <form onSubmit={onSubmitCode} className="space-y-4">
          <Field label={recovery ? t("login.recoveryCode") : t("fields.code")} htmlFor="code">
            <TextInput
              key={recovery ? "recovery" : "app"}
              id="code"
              autoFocus
              autoComplete={recovery ? "off" : "one-time-code"}
              inputMode={recovery ? "text" : "numeric"}
              autoCapitalize="off"
              spellCheck={false}
              // An app's code keeps its 6 digits whatever comes with them ("123 456" pasted).
              maxLength={recovery ? 24 : undefined}
              placeholder={recovery ? "xxxx-xxxx-xxxx-xxxx" : undefined}
              value={code}
              onChange={(e) => typeCode(e.target.value)}
              className={
                recovery ? "font-mono" : "indent-[0.4em] text-center text-2xl font-semibold tracking-[0.4em] tabular-nums"
              }
              required
            />
          </Field>
          {errorBox}
          <Button
            type="submit"
            variant="primary"
            size="lg"
            className="w-full"
            loading={login.isPending || (signingIn && !login.isError && !passkeyError)}
            disabled={!codeKind(code)}
          >
            {t("login.signIn")}
          </Button>
          {passkeyHere ? (
            <Button
              variant="ghost"
              className="w-full"
              icon={<Fingerprint className="size-4" />}
              loading={askingPasskey}
              onClick={() => void secondStepWithPasskey()}
            >
              {t("login.usePasskeyInstead")}
            </Button>
          ) : null}
          <div className="flex items-center justify-between gap-3 text-sm">
            <button type="button" className="font-medium text-accent hover:text-accent-hover" onClick={() => chooseRecovery(!recovery)}>
              {recovery ? t("login.useApp") : t("login.useRecoveryCode")}
            </button>
            <button type="button" className="text-muted hover:text-fg" onClick={back}>
              {t("common:actions.back")}
            </button>
          </div>
        </form>
      </AuthLayout>
    );
  }

  return (
    <AuthLayout
      title={t("login.signIn")}
      subtitle={
        server.data
          ? t(forApp ? "login.toServerForApp" : forTv ? "login.toServerForTv" : "login.toServer", { server: server.data.name })
          : undefined
      }
    >
      <form onSubmit={onSubmit} className="space-y-4">
        <Field label={t("fields.username")} htmlFor="username">
          <TextInput
            id="username"
            autoComplete={passkeyHere ? "username webauthn" : "username"}
            autoFocus
            value={username}
            onChange={(e) => setUsername(e.target.value)}
            required
          />
        </Field>
        <Field label={t("fields.password")} htmlFor="password">
          <TextInput
            id="password"
            type="password"
            autoComplete="current-password"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
            required
          />
        </Field>
        {errorBox}
        <Button
          type="submit"
          variant="primary"
          size="lg"
          className="w-full"
          loading={via !== "tailscale" && (login.isPending || (signingIn && !login.isError && !passkeyError && !askingPasskey))}
        >
          {t("login.signIn")}
        </Button>
        {passkeyHere ? (
          <Button
            variant="outline"
            size="lg"
            className="w-full"
            icon={<Fingerprint className="size-4" />}
            loading={askingPasskey}
            onClick={() => void signInWithAPasskey()}
          >
            {t("login.withPasskey")}
          </Button>
        ) : null}
        {tailscale?.available && tailscale.login_name ? (
          <Button
            variant="outline"
            size="lg"
            className="w-full"
            icon={<Network className="size-4" />}
            loading={via === "tailscale" && step.kind === "password" && (login.isPending || signingIn)}
            onClick={signInWithTailscale}
          >
            {t("login.withTailscale", { name: tailscale.login_name })}
          </Button>
        ) : null}
        {providerName && !elsewhere ? (
          <Button
            variant="outline"
            size="lg"
            className="w-full"
            icon={<KeyRound className="size-4" />}
            loading={toProvider}
            onClick={signInWithProvider}
          >
            {t("login.withProvider", { name: providerName })}
          </Button>
        ) : null}
        {appShell() ? (
          <p className="text-center text-xs text-subtle">
            <a href={SWITCH_SERVER_PATH} className="font-medium text-accent hover:text-accent-hover">
              {t("login.otherServer")}
            </a>
          </p>
        ) : null}
      </form>
    </AuthLayout>
  );
}
