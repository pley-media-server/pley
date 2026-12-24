import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { Navigate, useNavigate, useSearchParams } from "react-router";
import { useTranslation } from "react-i18next";
import { useQueryClient } from "@tanstack/react-query";
import { Fingerprint, KeyRound, Network } from "lucide-react";
import { fetchProfiles, useMe, useServer } from "@/api/hooks";
import { methodOf, useOffered, type OfferedMethod } from "@/api/signIn";
import type { User } from "@/api/types";
import { Splash } from "@/auth";
import { Button, Field, TextInput, touchTargetText } from "@/components/ui";
import { cn } from "@/lib/cn";
import { useDocumentTitle } from "@/lib/hooks";
import { asksWhoIsWatching, lastProfile } from "@/lib/lastProfile";
import { autofillSupported, fetchSignInOptions, getPasskey, passkeysSupported } from "@/lib/passkeys";
import { appShell, SWITCH_SERVER_PATH } from "@/lib/shell";
import { signInProblem, useSignIn, type Answer, type SignInState } from "@/lib/signIn";
import { codeKind } from "@/lib/twoStep";
import { AuthDivider, AuthError, AuthLayout } from "./AuthLayout";
import { safeNext } from "./ProfilesPage";
import { CODE_FIELD, RecoveryCodesView, ScanSetup } from "./TwoStepSetup";

/** What a server that says nothing of its ways to sign in has. */
const PASSWORD_ONLY: OfferedMethod[] = [{ kind: "password" }];

/**
 * Signing in: the ways the server offers this page, then the account's
 * second step when the way chosen is one factor (a code, or setting
 * two-step sign-in up where the server requires it), then, once set up, its
 * recovery codes. Back from the provider's page with `?continue=provider`,
 * the second step goes to the server with the ticket in this browser's
 * cookie.
 */
export function LoginPage() {
  const { t } = useTranslation(["pages", "common"]);
  useDocumentTitle(t("login.signIn"));
  const [params, setParams] = useSearchParams();
  const next = safeNext(params.get("next"));
  const navigate = useNavigate();
  const qc = useQueryClient();
  const server = useServer();
  const setupRequired = !!server.data?.setup_required;
  const me = useMe(!setupRequired);
  const checkingMe = me.isPending && me.fetchStatus === "fetching";
  const ready = !!server.data && !setupRequired && !checkingMe && !me.data;
  const offered = useOffered(ready);
  const methods = offered.data ?? PASSWORD_ONLY;
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  /** Back from the provider's page, until the server says which second step it is. */
  const [continuing, setContinuing] = useState(params.get("continue") === "provider");

  // A household with several profiles picks one first, unless this browser
  // was last used as the profile signed in to and it has no PIN.
  const goOn = useCallback(
    (user: User) => {
      void fetchProfiles(qc)
        .catch(() => [])
        .then((profiles) =>
          navigate(asksWhoIsWatching(user, profiles.length, lastProfile()) ? `/profiles?next=${encodeURIComponent(next)}` : next, {
            replace: true,
          }),
        );
    },
    [qc, navigate, next],
  );
  const signIn = useSignIn({ methods, onSignedIn: goOn });
  const { state } = signIn;
  const passkeyHere = !!methodOf(methods, "passkey") && passkeysSupported();

  // Back from the provider's page: its second step, or why it didn't work.
  // The address keeps only where to go next.
  const returned = useRef(false);
  useEffect(() => {
    if (!offered.isFetched || returned.current) return;
    returned.current = true;
    const failure = params.get("provider_error");
    if (failure) signIn.fail(signInProblem(failure, methodOf(methods, "provider")?.name));
    else if (params.get("continue") === "provider") signIn.attempt({ kind: "provider" });
    if (!failure && !params.has("continue")) return;
    setParams(
      (current) => {
        current.delete("continue");
        current.delete("provider_error");
        return current;
      },
      { replace: true },
    );
    // Once, as the page knows what it is offered.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [offered.isFetched]);

  // Where the browser offers passkeys among the username field's
  // suggestions, a challenge waits for one to be picked there.
  useEffect(() => {
    if (!passkeyHere) return;
    const abort = signIn.waitForAutofill();
    void (async () => {
      if (!(await autofillSupported()) || abort.signal.aborted) return;
      try {
        const options = await fetchSignInOptions();
        if (abort.signal.aborted) return;
        const answer = await getPasskey(options, { mediation: "conditional", signal: abort.signal });
        if (answer) await signIn.withPasskey(answer);
      } catch (err) {
        if (!abort.signal.aborted) signIn.fail(signInProblem(err));
      }
    })();
    return () => abort.abort();
    // Once, as the page knows passkeys work here.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [passkeyHere]);

  /** Signing in, or signed in and on the way: the page stays until it leaves. */
  const working = state.busy !== null || state.stage.at !== "start";
  if (setupRequired) return <Navigate to="/setup" replace />;
  if (me.data && !working) return <Navigate to={next} replace />;
  if (server.isPending || checkingMe || (ready && offered.isPending)) return <Splash />;
  if (continuing && state.stage.at === "start" && !state.error) return <Splash />;

  const back = () => {
    setContinuing(false);
    setPassword("");
    signIn.back();
  };

  const { stage } = state;
  if (stage.at === "codes") {
    return (
      <AuthLayout title={t("twoStepSetup.saveYourCodes")} subtitle={t("login.codesSubtitle")}>
        <RecoveryCodesView
          stacked
          codes={stage.codes}
          username={stage.user.username}
          serverName={server.data?.name}
          onDone={() => signIn.finish(stage.user)}
        />
      </AuthLayout>
    );
  }

  if (stage.at === "setup") {
    return (
      <AuthLayout
        title={t("twoStepSetup.setUpTitle")}
        subtitle={t("login.setupSubtitle", { server: server.data?.name ?? t("twoStepSetup.thisServer") })}
      >
        <ScanSetup
          // A new secret (the last one expired) starts the code over.
          key={stage.setup.secret}
          stacked
          appsHint
          setup={stage.setup}
          busy={state.busy !== null}
          error={state.error}
          submitLabel={t("twoStepSetup.turnOnAndSignIn")}
          onCode={(code) => signIn.attempt(stage.first, { code, setup_id: stage.setup.id })}
          onCancel={back}
          cancelLabel={t("common:actions.back")}
        />
      </AuthLayout>
    );
  }

  if (stage.at === "code") {
    return <CodeView state={state} onCode={(answer) => signIn.attempt(stage.first, answer)} onBack={back} />;
  }

  /** Signing in to allow an app (the OAuth authorize page), or a TV (the page for the code it shows). */
  const forApp = next === "/oauth/authorize" || next.startsWith("/oauth/authorize?");
  const forTv = next === "/link" || next.startsWith("/link?");
  const tailscale = methodOf(methods, "tailscale");
  const provider = methodOf(methods, "provider");
  const busy = state.busy;
  const onSubmit = (e: FormEvent) => {
    e.preventDefault();
    signIn.attempt({ kind: "password", username, password });
  };

  return (
    <AuthLayout
      title={t("login.signIn")}
      subtitle={
        server.data
          ? t(forApp ? "login.toServerForApp" : forTv ? "login.toServerForTv" : "login.toServer", { server: server.data.name })
          : undefined
      }
    >
      <div className="space-y-4">
        {/* On a device its owner linked, one click signs in: it comes first, and is the page's one filled button. */}
        {tailscale ? (
          <>
            <Button
              variant="primary"
              size="lg"
              className="w-full"
              icon={<Network className="size-4" />}
              loading={busy === "tailscale"}
              disabled={busy !== null}
              onClick={() => signIn.attempt({ kind: "tailscale" })}
            >
              <span className="truncate">{t("login.continueAs", { name: tailscale.as })}</span>
            </Button>
            <AuthDivider>{t("login.or")}</AuthDivider>
          </>
        ) : null}
        <form onSubmit={onSubmit} className="space-y-4">
          <Field label={t("fields.username")} htmlFor="username">
            <TextInput
              id="username"
              autoComplete={passkeyHere ? "username webauthn" : "username"}
              autoCapitalize="off"
              autoFocus={!tailscale}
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
          <AuthError>{state.error}</AuthError>
          <Button
            type="submit"
            variant={tailscale ? "outline" : "primary"}
            size="lg"
            className="w-full"
            loading={busy === "password"}
            disabled={busy !== null}
          >
            {t("login.signIn")}
          </Button>
        </form>
        {!tailscale && (passkeyHere || provider) ? <AuthDivider>{t("login.or")}</AuthDivider> : null}
        {passkeyHere ? (
          <Button
            variant="outline"
            size="lg"
            className="w-full"
            icon={<Fingerprint className="size-4" />}
            loading={busy === "passkey"}
            disabled={busy !== null}
            onClick={() => void signIn.withPasskey()}
          >
            {t("login.withPasskey")}
          </Button>
        ) : null}
        {provider ? (
          <Button
            variant="outline"
            size="lg"
            className="w-full"
            icon={<KeyRound className="size-4" />}
            loading={busy === "provider"}
            disabled={busy !== null}
            onClick={() => signIn.toProvider(next)}
          >
            <span className="truncate">{t("login.withProvider", { name: provider.name })}</span>
          </Button>
        ) : null}
        {appShell() ? (
          <p className="text-center text-xs text-subtle">
            <a href={SWITCH_SERVER_PATH} className={cn("font-medium text-accent hover:text-accent-hover", touchTargetText)}>
              {t("login.otherServer")}
            </a>
          </p>
        ) : null}
      </div>
    </AuthLayout>
  );
}

/** The second step: a code from the authenticator app, or a recovery code instead. */
function CodeView({ state, onCode, onBack }: { state: SignInState; onCode: (answer: Answer) => void; onBack: () => void }) {
  const { t } = useTranslation(["pages", "common"]);
  const [code, setCode] = useState("");
  /** A recovery code instead of one from the app. */
  const [recovery, setRecovery] = useState(false);
  /** What the last code got is about the other kind of code: not said once the field changed kind. */
  const [stale, setStale] = useState(false);
  const busy = state.busy !== null;

  const send = (value: string) => {
    setStale(false);
    onCode({ code: value });
  };

  const onSubmit = (e: FormEvent) => {
    e.preventDefault();
    if (codeKind(code) && !busy) send(code.trim());
  };

  const type = (value: string) => {
    if (recovery) return setCode(value);
    const digits = value.replace(/\D/g, "").slice(0, 6);
    setCode(digits);
    // A whole code from the app goes right away.
    if (digits.length === 6 && !busy) send(digits);
  };

  return (
    <AuthLayout title={t("login.codeTitle")} subtitle={recovery ? t("login.recoveryHint") : t("login.codeHint")}>
      <form onSubmit={onSubmit} className="space-y-4">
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
            onChange={(e) => type(e.target.value)}
            className={recovery ? "font-mono" : CODE_FIELD}
            required
          />
        </Field>
        <AuthError>{stale ? null : state.error}</AuthError>
        <Button type="submit" variant="primary" size="lg" className="w-full" loading={busy} disabled={!codeKind(code)}>
          {t("login.signIn")}
        </Button>
        <div className="flex items-center justify-between gap-3 text-sm">
          <button
            type="button"
            className={cn("font-medium text-accent hover:text-accent-hover", touchTargetText)}
            onClick={() => {
              setRecovery(!recovery);
              setCode("");
              setStale(true);
            }}
          >
            {recovery ? t("login.useApp") : t("login.useRecoveryCode")}
          </button>
          <button type="button" className={cn("text-muted hover:text-fg", touchTargetText)} onClick={onBack}>
            {t("common:actions.back")}
          </button>
        </div>
      </form>
    </AuthLayout>
  );
}
