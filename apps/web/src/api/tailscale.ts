import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { appKeys } from "./apps";
import { api } from "./client";
import { compatibilityTokenKeys } from "./compatibilityTokens";
import { keys } from "./hooks";
import type { Timestamp, User } from "./types";

/** `GET /api/auth/tailscale`: whether this page can sign in with Tailscale, and as whom. */
export interface TailscaleHere {
  available: boolean;
  login_name: string | null;
}

/** `GET /api/me/tailscale`: whether the account can link, to whom here, and whom it is linked to. */
export interface MyTailscale {
  /** Tailscale sign-in is on, and the account isn't an administrator's. */
  enabled: boolean;
  /** Who this device is on the tailnet, when it can link. */
  here: string | null;
  link: {
    login_name: string | null;
    created_at: Timestamp;
    last_used_at: Timestamp | null;
    /** This device is the linked person's. */
    here: boolean;
  } | null;
}

/** `GET /api/sign-in-tailscale`: the server's tailscaled, as Pley sees it, for administrators. */
export interface TailscaleStatus {
  socket: string | null;
  reachable: boolean;
  name: string | null;
  addresses: string[];
  linked: number;
}

export const tailscaleKeys = {
  here: ["auth", "tailscale"] as const,
  mine: ["me", "tailscale"] as const,
  status: ["sign-in-tailscale"] as const,
};

export function useTailscaleHere(enabled: boolean) {
  return useQuery({
    queryKey: tailscaleKeys.here,
    queryFn: () => api.get<TailscaleHere>("/api/auth/tailscale", { noAuthRedirect: true }),
    enabled,
    retry: false,
  });
}

export function useMyTailscale(enabled = true) {
  return useQuery({ queryKey: tailscaleKeys.mine, queryFn: () => api.get<MyTailscale>("/api/me/tailscale"), enabled });
}

export function useTailscaleStatus(enabled: boolean) {
  return useQuery({
    queryKey: tailscaleKeys.status,
    queryFn: () => api.get<TailscaleStatus>("/api/sign-in-tailscale"),
    enabled,
  });
}

/** Links the account to the person this device is on the tailnet. */
export function useLinkTailscale() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: () => api.post<void>("/api/me/tailscale", undefined, { noAuthRedirect: true }),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: tailscaleKeys.mine });
      qc.setQueryData<User | undefined>(keys.me, (u) => (u ? { ...u, tailscale: true } : u));
    },
  });
}

/** Unlinks the account from Tailscale: it is signed out everywhere else, its apps too. */
export function useUnlinkTailscale() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: () => api.del<void>("/api/me/tailscale", { noAuthRedirect: true }),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: tailscaleKeys.mine });
      qc.setQueryData<User | undefined>(keys.me, (u) => (u ? { ...u, tailscale: false } : u));
      void qc.invalidateQueries({ queryKey: appKeys.mine });
      void qc.invalidateQueries({ queryKey: compatibilityTokenKeys.mine });
      void qc.invalidateQueries({ queryKey: keys.devices });
    },
  });
}

/** Confirms who is using this session, from the linked person's device. */
export function useConfirmWithTailscale() {
  return useMutation({
    mutationFn: () => api.post<void>("/api/me/tailscale/confirm", undefined, { noAuthRedirect: true }),
  });
}
