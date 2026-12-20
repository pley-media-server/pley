import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { appKeys } from "./apps";
import { api } from "./client";
import { compatibilityTokenKeys } from "./compatibilityTokens";
import { keys } from "./hooks";
import type { Timestamp, User } from "./types";

/** `GET /api/sign-in-provider`: the server's OpenID Connect provider, for administrators. */
export interface ProviderSettings {
  provider: {
    name: string;
    issuer: string;
    client_id: string;
    /** A client secret is kept; it is never shown again. */
    client_secret_set: boolean;
    enabled: boolean;
    /** Accounts linked to someone there. */
    linked: number;
  } | null;
  /** The return addresses to register at the provider, one per sign-in address. */
  redirect_uris: string[];
}

export interface ProviderInput {
  name: string;
  issuer: string;
  client_id: string;
  /** Absent: the one kept stays. Empty: none (a public client). */
  client_secret?: string;
  enabled: boolean;
}

/** `GET /api/me/provider`: the provider, and whom at it the account is linked to. */
export interface MyProvider {
  provider: { name: string } | null;
  link: { shown_as: string | null; created_at: Timestamp; last_used_at: Timestamp | null } | null;
}

export const providerKeys = {
  settings: ["sign-in-provider"] as const,
  mine: ["me", "provider"] as const,
};

export function useProviderSettings() {
  return useQuery({ queryKey: providerKeys.settings, queryFn: () => api.get<ProviderSettings>("/api/sign-in-provider") });
}

function providerChanged(qc: ReturnType<typeof useQueryClient>) {
  void qc.invalidateQueries({ queryKey: providerKeys.settings });
  void qc.invalidateQueries({ queryKey: providerKeys.mine });
  void qc.invalidateQueries({ queryKey: keys.server });
}

export function useSaveProvider() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: ProviderInput) => api.put<ProviderSettings>("/api/sign-in-provider", body),
    onSuccess: (saved) => {
      qc.setQueryData(providerKeys.settings, saved);
      providerChanged(qc);
    },
  });
}

/** Removes the provider: every link to it goes, and the linked accounts are signed out. */
export function useRemoveProvider() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: () => api.del<void>("/api/sign-in-provider"),
    onSuccess: () => {
      providerChanged(qc);
      void qc.invalidateQueries({ queryKey: keys.users });
    },
  });
}

export function useMyProvider(enabled = true) {
  return useQuery({ queryKey: providerKeys.mine, queryFn: () => api.get<MyProvider>("/api/me/provider"), enabled });
}

/** Unlinks the account from the provider: it is signed out everywhere else, its apps too. */
export function useUnlinkProvider() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: () => api.del<void>("/api/me/provider", { noAuthRedirect: true }),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: providerKeys.mine });
      qc.setQueryData<User | undefined>(keys.me, (u) => (u ? { ...u, provider: false } : u));
      void qc.invalidateQueries({ queryKey: appKeys.mine });
      void qc.invalidateQueries({ queryKey: compatibilityTokenKeys.mine });
      void qc.invalidateQueries({ queryKey: keys.devices });
    },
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
