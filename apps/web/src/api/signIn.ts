import { useMutation, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { createPasskey, type CreationOptionsJSON, type PasskeyAnswer } from "@/lib/passkeys";
import { appKeys } from "./apps";
import { api } from "./client";
import { compatibilityTokenKeys } from "./compatibilityTokens";
import { keys } from "./hooks";
import type { Id, Timestamp } from "./types";

/*
 * The ways to sign in: which ones a page is offered, an account's own, and
 * what an administrator sees of them. The server lists them by `kind`; a
 * kind this app doesn't know is left out, so a newer server's list still
 * reads.
 */

/** A way to sign in the page is offered, in the order it shows them. */
export type OfferedMethod =
  | { kind: "password" }
  | { kind: "passkey" }
  /** The sign-in provider, by the name on its button. */
  | { kind: "provider"; name: string }
  /** As the person this device belongs to on the server's tailnet. */
  | { kind: "tailscale"; as: string };

/** One of the account's passkeys. */
export interface Passkey {
  id: Id;
  name: string;
  /** The host it signs in at. */
  rp_id: string;
  /** Kept by a password manager or a cloud account, so on the owner's other devices too. */
  backed_up: boolean;
  created_at: Timestamp;
  last_used_at: Timestamp | null;
}

export interface ProviderLink {
  /** What the person is called at the provider: a label, nothing more. */
  shown_as: string | null;
  created_at: Timestamp;
  last_used_at: Timestamp | null;
}

export interface TailscaleLink {
  login_name: string | null;
  created_at: Timestamp;
  last_used_at: Timestamp | null;
  /** This device is the linked person's. */
  here: boolean;
}

/** A way to sign in the server has on, with what the account has of it. */
export type MyMethod =
  | { kind: "password"; set: boolean }
  | { kind: "passkey"; passkeys: Passkey[] }
  | { kind: "provider"; name: string; link: ProviderLink | null }
  /** `here`: who this device is on the tailnet, when it can link. */
  | { kind: "tailscale"; here: string | null; link: TailscaleLink | null };

/** `GET /api/me/sign-in` */
export interface MySignIn {
  methods: MyMethod[];
  /** Where passkeys and the provider work. */
  public_addresses: string[];
  /** The ways the account confirms who is using it: `password`, `passkey`, `provider`. */
  confirm_with: string[];
}

/** The provider as set up; its secret is never sent. */
export interface ProviderSetup {
  name: string;
  issuer: string;
  client_id: string;
  client_secret_set: boolean;
}

/** A way to sign in as Settings → Sign-in shows it. */
export type MethodStatus =
  | { kind: "password" }
  | { kind: "passkey"; on: boolean }
  | { kind: "provider"; on: boolean; provider: ProviderSetup | null; linked: number; redirect_uris: string[] }
  | {
      kind: "tailscale";
      on: boolean;
      socket: string | null;
      reachable: boolean;
      name: string | null;
      addresses: string[];
      linked: number;
    };

/** `GET /api/sign-in` */
export interface SignInStatus {
  public_addresses: string[];
  methods: MethodStatus[];
}

export interface ProviderInput {
  name: string;
  issuer: string;
  client_id: string;
  /** Absent: the one kept stays. Empty: none (a public client). */
  client_secret?: string;
}

const KINDS = ["password", "passkey", "provider", "tailscale"];

/** The entries of `list` whose kind this app knows. */
export function knownKinds<T extends { kind: string }>(list: unknown): T[] {
  if (!Array.isArray(list)) return [];
  return list.filter((entry): entry is T => typeof entry === "object" && entry !== null && KINDS.includes((entry as { kind?: unknown }).kind as string));
}

/** The entry of `kind` in a list of methods. */
export function methodOf<T extends { kind: string }, K extends T["kind"]>(list: readonly T[] | undefined, kind: K): Extract<T, { kind: K }> | undefined {
  return list?.find((entry): entry is Extract<T, { kind: K }> => entry.kind === kind);
}

/** Whether this page is at one of the server's public addresses, where passkeys and the provider work. */
export function atPublicAddress(addresses: readonly string[] | undefined): boolean {
  return !!addresses?.includes(window.location.origin);
}

/**
 * Whether `origin` can be a public address: HTTPS at a name, or plain HTTP
 * on this computer, where browsers allow passkeys too.
 */
export function canBePublic(origin: string): boolean {
  try {
    const url = new URL(origin);
    const ip = /^[\d.]+$/.test(url.hostname) || url.hostname.startsWith("[");
    if (url.protocol === "https:") return !ip;
    return url.protocol === "http:" && ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname);
  } catch {
    return false;
  }
}

export const signInKeys = {
  offered: ["auth", "options"] as const,
  mine: ["me", "sign-in"] as const,
  status: ["sign-in"] as const,
};

/**
 * The ways to sign in this page is offered. A password always works, so it
 * is what a server that doesn't answer (one from before this) leaves.
 */
export async function fetchOffered(): Promise<OfferedMethod[]> {
  try {
    const res = await api.post<{ methods?: unknown }>("/api/auth/options", undefined, { noAuthRedirect: true });
    const methods = knownKinds<OfferedMethod>(res.methods);
    return methods.some((method) => method.kind === "password") ? methods : [...methods, { kind: "password" }];
  } catch {
    return [{ kind: "password" }];
  }
}

export function useOffered(enabled = true) {
  return useQuery({ queryKey: signInKeys.offered, queryFn: fetchOffered, enabled, retry: false, staleTime: 0, gcTime: 0 });
}

export function useMySignIn(enabled = true) {
  return useQuery({
    queryKey: signInKeys.mine,
    queryFn: async () => {
      const res = await api.get<MySignIn>("/api/me/sign-in");
      return { ...res, methods: knownKinds<MyMethod>(res.methods), confirm_with: res.confirm_with ?? [], public_addresses: res.public_addresses ?? [] };
    },
    enabled,
  });
}

const readStatus = (res: SignInStatus): SignInStatus => ({ ...res, methods: knownKinds<MethodStatus>(res.methods) });

export function useSignInStatus() {
  return useQuery({ queryKey: signInKeys.status, queryFn: () => api.get<SignInStatus>("/api/sign-in").then(readStatus) });
}

/** An account's ways to sign in changed: what lists them is read again. */
function mineChanged(qc: QueryClient) {
  void qc.invalidateQueries({ queryKey: signInKeys.mine });
  void qc.invalidateQueries({ queryKey: keys.me });
}

/** A way to sign in went, and the account's other sessions with it: what lists those is read again. */
function signedOutElsewhere(qc: QueryClient) {
  mineChanged(qc);
  void qc.invalidateQueries({ queryKey: appKeys.mine });
  void qc.invalidateQueries({ queryKey: compatibilityTokenKeys.mine });
  void qc.invalidateQueries({ queryKey: keys.devices });
}

/**
 * Confirms who is using this session, for the next minutes: the password
 * (and a code, with two-step sign-in), a passkey, or, after signing in
 * again at the provider, the account's code alone. Adding or removing a
 * way to sign in takes it.
 */
export function useConfirmIdentity() {
  return useMutation({
    mutationFn: (body: { password: string; code?: string } | { code: string } | { passkey: PasskeyAnswer }) =>
      api.post<{ confirmed_until: Timestamp }>("/api/me/confirm", body, { noAuthRedirect: true }),
  });
}

/** Makes a passkey on this device and adds it: `null` when the person closed the browser's dialog. */
export function useAddPasskey() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: async () => {
      const options = await api.post<CreationOptionsJSON>("/api/me/passkeys/options", undefined, { noAuthRedirect: true });
      const answer = await createPasskey(options);
      if (!answer) return null;
      return api.post<Passkey>("/api/me/passkeys", answer, { noAuthRedirect: true });
    },
    onSuccess: (added) => {
      if (added) mineChanged(qc);
    },
  });
}

/** Removes a passkey: the account is signed out everywhere else, its apps too. */
export function useRemovePasskey() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (id: Id) => api.del<void>(`/api/me/passkeys/${id}`, { noAuthRedirect: true }),
    onSuccess: () => signedOutElsewhere(qc),
  });
}

/** Unlinks the account from the provider: it is signed out everywhere else, its apps too. */
export function useUnlinkProvider() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: () => api.del<void>("/api/me/provider", { noAuthRedirect: true }),
    onSuccess: () => signedOutElsewhere(qc),
  });
}

/** Links the account to the person this device is on the tailnet. */
export function useLinkTailscale() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: () => api.post<void>("/api/me/tailscale", undefined, { noAuthRedirect: true }),
    onSuccess: () => mineChanged(qc),
  });
}

/** Unlinks the account from Tailscale: it is signed out everywhere else, its apps too. */
export function useUnlinkTailscale() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: () => api.del<void>("/api/me/tailscale", { noAuthRedirect: true }),
    onSuccess: () => signedOutElsewhere(qc),
  });
}

/** What starts a sign-in at the provider from the sign-in page or an invitation. */
export type ProviderStart =
  | { purpose: "sign_in"; return_to?: string }
  | { purpose: "invite"; invite: string; username: string; display_name?: string };

/**
 * Goes to the provider's sign-in page for what `path` starts: signing in,
 * linking the account, or confirming who one is. Its answer comes back to
 * Pley's page that the server names.
 */
export async function goToProvider(path: string, body?: ProviderStart): Promise<void> {
  const { url } = await api.post<{ url: string }>(path, body, { noAuthRedirect: true });
  window.location.assign(url);
}

export const startProviderSignIn = (body: ProviderStart) => goToProvider("/api/auth/provider/start", body);
export const linkProvider = () => goToProvider("/api/me/provider/link");
export const confirmWithProvider = () => goToProvider("/api/me/provider/confirm");

/** The provider changed: so did what a page is offered and what accounts see of it. */
function providerChanged(qc: QueryClient) {
  void qc.invalidateQueries({ queryKey: signInKeys.mine });
  void qc.invalidateQueries({ queryKey: keys.server });
  void qc.invalidateQueries({ queryKey: keys.users });
}

/** Sets the provider up; it signs people in once it is turned on. */
export function useSaveProvider() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: ProviderInput) => api.put<SignInStatus>("/api/sign-in-provider", body).then(readStatus),
    onSuccess: (saved) => {
      qc.setQueryData(signInKeys.status, saved);
      providerChanged(qc);
    },
  });
}

/** Removes the provider: every link to it goes, the linked accounts are signed out, and it is off. */
export function useRemoveProvider() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: () => api.del<void>("/api/sign-in-provider"),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: signInKeys.status });
      void qc.invalidateQueries({ queryKey: ["settings"] });
      providerChanged(qc);
    },
  });
}

/** An administrator unlinks someone from the provider or the tailnet (`kind`), and signs them out. */
export function useRemoveUserSignInLink() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({ id, kind }: { id: Id; kind: string }) => api.del<void>(`/api/users/${id}/sign-in-links/${encodeURIComponent(kind)}`),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: keys.users });
      void qc.invalidateQueries({ queryKey: signInKeys.status });
    },
  });
}
