import { useCallback, useReducer, useRef } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { api, errorMessage, isApiError } from "@/api/client";
import { keys } from "@/api/hooks";
import { startProviderSignIn, type OfferedMethod } from "@/api/signIn";
import type { LoginResponse, TwoStepSetup, User } from "@/api/types";
import { t } from "@/i18n";
import { alreadyOnDevice, getPasskey, type PasskeyAnswer } from "./passkeys";
import { isTwoStepError, twoStepSetupOf } from "./twoStep";

/*
 * Signing in, as the sign-in page walks through it: a first step (a
 * password, the sign-in provider, Tailscale), then, for a way that is one
 * factor, the account's second step: its code, or setting two-step sign-in
 * up when the server requires it. A passkey signs in by itself.
 */

/** What a sign-in starts with, and is sent again with each answer to its second step. */
export type First = { kind: "password"; username: string; password: string } | { kind: "provider" } | { kind: "tailscale" };

/** The second step's answer: a code, with the `setup_id` of the secret it is the first code of. */
export interface Answer {
  code?: string;
  setup_id?: string;
}

export type Stage =
  | { at: "start" }
  | { at: "code"; first: First }
  | { at: "setup"; first: First; setup: TwoStepSetup }
  /** Two-step sign-in was set up on the way in: its recovery codes, shown once. */
  | { at: "codes"; codes: string[]; user: User };

export interface SignInState {
  stage: Stage;
  /** The way to sign in that is at work, for its button. */
  busy: null | OfferedMethod["kind"];
  error: string | null;
}

export type SignInEvent =
  | { type: "try"; kind: OfferedMethod["kind"] }
  /** The browser's own dialog was closed: nothing was tried. */
  | { type: "idle" }
  | { type: "asks_code"; first: First; wrong: boolean }
  /** `message`: what the server said of the code that came with it (a wrong one, a secret that ran out). */
  | { type: "asks_setup"; first: First; setup: TwoStepSetup; message: string | null }
  | { type: "set_up"; codes: string[]; user: User }
  /** `stay`: the step it happened at can be tried again (a wrong code, too many tries). */
  | { type: "failed"; message: string; stay?: boolean }
  | { type: "back" };

export const SIGN_IN_START: SignInState = { stage: { at: "start" }, busy: null, error: null };

export function signInReducer(state: SignInState, event: SignInEvent): SignInState {
  switch (event.type) {
    case "try":
      return { ...state, busy: event.kind, error: null };
    case "idle":
      return { ...state, busy: null };
    case "asks_code":
      return { stage: { at: "code", first: event.first }, busy: null, error: event.wrong ? t("pages:signIn.errors.wrongCode") : null };
    case "asks_setup":
      return { stage: { at: "setup", first: event.first, setup: event.setup }, busy: null, error: event.message };
    case "set_up":
      return { stage: { at: "codes", codes: event.codes, user: event.user }, busy: null, error: null };
    case "failed":
      return { stage: event.stay ? state.stage : { at: "start" }, busy: null, error: event.message };
    case "back":
      return SIGN_IN_START;
  }
}

/**
 * What a sign-in, a link or a confirmation that didn't work says: for the
 * server's answer, the browser's refusal of a passkey, or the code the
 * provider's answer came back with (`?provider_error=`). `name` is what
 * the way to sign in is called (the provider's name, "Tailscale").
 */
export function signInProblem(problem: unknown, name = ""): string {
  const code = typeof problem === "string" ? problem : isApiError(problem) ? problem.code : null;
  const status = isApiError(problem) ? problem.status : 0;
  switch (code) {
    case "two_step":
      return t("pages:signIn.errors.wrongCode");
    case "passkey_refused":
      return t("pages:signIn.errors.passkey");
    case "use_passkey":
      return t("pages:signIn.errors.usePasskey");
    case "not_linked":
      return t("pages:signIn.errors.notLinked", { name });
    case "expired":
      return t("pages:signIn.errors.tookTooLong");
    case "disabled":
      return t("pages:signIn.errors.disabled");
    case "busy":
    case "too_many_requests":
      return t("pages:signIn.errors.tooMany");
    case "not_for_administrators":
      return t("pages:signIn.errors.notForAdministrators", { name });
    case "denied":
      return t("pages:signIn.errors.canceled");
    case "linked_elsewhere":
      return t("pages:signIn.errors.linkedElsewhere", { name });
    case "already_linked":
      return t("pages:signIn.errors.alreadyLinked", { name });
    case "taken":
      return t("pages:signIn.errors.taken");
    case "invite":
      return t("pages:signIn.errors.invite");
    case "signed_out":
      return t("pages:signIn.errors.signedOut");
    case "not_a_public_address":
    case "off":
    case "tailscale_not_here":
    case "tailscale_no_person":
    case "tailscale_relays":
      return t("pages:signIn.errors.notHere");
  }
  if (code === "unavailable" && name) return t("pages:signIn.errors.unavailable", { name });
  if (typeof problem === "string") return t("pages:signIn.errors.failed");
  if (status === 429) return t("pages:signIn.errors.tooMany");
  if (alreadyOnDevice(problem)) return t("pages:signIn.errors.alreadyOnDevice");
  if (problem instanceof DOMException) return t("pages:signIn.errors.passkey");
  return errorMessage(problem);
}

const ROUTES = { password: "/api/auth/login", provider: "/api/auth/continue", tailscale: "/api/auth/tailscale" } as const;

/** What `first` is called in what a failure says. */
function nameOf(first: First, methods: readonly OfferedMethod[]): string {
  if (first.kind === "tailscale") return "Tailscale";
  if (first.kind === "provider") return methods.find((method) => method.kind === "provider")?.name ?? "";
  return "";
}

/**
 * The sign-in page's state and what moves it. `methods` are the ways the
 * page is offered; `onSignedIn` runs once someone is signed in (after their
 * recovery codes, when the sign-in set two-step sign-in up).
 */
export function useSignIn({ methods, onSignedIn }: { methods: readonly OfferedMethod[]; onSignedIn: (user: User) => void }) {
  const qc = useQueryClient();
  const [state, dispatch] = useReducer(signInReducer, SIGN_IN_START);
  /** Ends the wait for a passkey picked among the username field's suggestions. */
  const autofill = useRef<AbortController | null>(null);
  /** Starts that wait: what ends it, which any other way of signing in does too. */
  const waitForAutofill = useCallback(() => {
    const abort = new AbortController();
    autofill.current = abort;
    return abort;
  }, []);

  const signedIn = useCallback(
    (res: LoginResponse) => {
      qc.setQueryData(keys.me, res.user);
      if (res.recovery_codes?.length) dispatch({ type: "set_up", codes: res.recovery_codes, user: res.user });
      else onSignedIn(res.user);
    },
    [qc, onSignedIn],
  );

  /** Signs in with `first`, and with `answer` to its second step once the server asked for one. */
  const attempt = (first: First, answer: Answer = {}) => {
    autofill.current?.abort();
    dispatch({ type: "try", kind: first.kind });
    const body = first.kind === "password" ? { username: first.username.trim(), password: first.password, ...answer } : answer;
    api.post<LoginResponse>(ROUTES[first.kind], body, { noAuthRedirect: true }).then(signedIn, (err: unknown) => {
      const setup = twoStepSetupOf(err);
      if (setup) return dispatch({ type: "asks_setup", first, setup, message: answer.code ? errorMessage(err) : null });
      if (isTwoStepError(err)) return dispatch({ type: "asks_code", first, wrong: !!answer.code });
      // Too many tries leave the code where it was typed; anything else starts over.
      const wrongPassword = first.kind === "password" && isApiError(err, 401) && err.code === "unauthorized";
      const message = wrongPassword ? t("pages:signIn.errors.wrongPassword") : signInProblem(err, nameOf(first, methods));
      dispatch({ type: "failed", message, stay: isApiError(err, 429) });
    });
  };

  /** Signs in with a passkey: `answer` when one was picked already, else the browser asks. */
  const withPasskey = async (answer?: PasskeyAnswer | null) => {
    if (!answer) autofill.current?.abort();
    dispatch({ type: "try", kind: "passkey" });
    try {
      const given = answer ?? (await getPasskey());
      if (!given) return dispatch({ type: "idle" });
      signedIn(await api.post<LoginResponse>("/api/auth/passkey", given, { noAuthRedirect: true }));
    } catch (err) {
      dispatch({ type: "failed", message: signInProblem(err) });
    }
  };

  /** Goes to the provider's page to sign in there, and back to `next`. */
  const toProvider = (next: string) => {
    autofill.current?.abort();
    dispatch({ type: "try", kind: "provider" });
    startProviderSignIn({ purpose: "sign_in", return_to: next }).catch((err: unknown) =>
      dispatch({ type: "failed", message: signInProblem(err, nameOf({ kind: "provider" }, methods)) }),
    );
  };

  return {
    state,
    attempt,
    withPasskey,
    toProvider,
    waitForAutofill,
    back: () => dispatch({ type: "back" }),
    /** Says why a sign-in that ended elsewhere (at the provider's page) didn't work. */
    fail: (message: string) => dispatch({ type: "failed", message }),
    /** After the recovery codes were saved. */
    finish: onSignedIn,
  };
}
