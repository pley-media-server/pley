import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { createPasskey, type CreationOptionsJSON, type PasskeyAnswer } from "@/lib/passkeys";
import { appKeys } from "./apps";
import { api } from "./client";
import { compatibilityTokenKeys } from "./compatibilityTokens";
import { keys } from "./hooks";
import type { Id, Timestamp, User } from "./types";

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

export const passkeyKeys = {
  mine: ["me", "passkeys"] as const,
};

export function usePasskeys() {
  return useQuery({
    queryKey: passkeyKeys.mine,
    queryFn: () => api.get<{ passkeys: Passkey[] }>("/api/me/passkeys").then((res) => res.passkeys),
  });
}

/**
 * Confirms who is using this session, for the next minutes: the password
 * (and a code, with two-step sign-in), a passkey, or after the provider
 * the second step's code alone. Adding or removing a way to sign in takes
 * it.
 */
export function useConfirmIdentity() {
  return useMutation({
    mutationFn: (body: { password: string; code?: string } | { code: string } | { passkey: PasskeyAnswer }) =>
      api.post<{ confirmed_until: Timestamp }>("/api/me/confirm", body, { noAuthRedirect: true }),
  });
}

function passkeysChanged(qc: ReturnType<typeof useQueryClient>, any: boolean | undefined) {
  void qc.invalidateQueries({ queryKey: passkeyKeys.mine });
  if (any !== undefined) qc.setQueryData<User | undefined>(keys.me, (u) => (u ? { ...u, passkeys: any } : u));
  void qc.invalidateQueries({ queryKey: keys.users });
}

/**
 * Makes a passkey on this device and adds it, named `name`: `null` when the
 * person closed the browser's dialog.
 */
export function useAddPasskey() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: async (name: string) => {
      const options = await api.post<CreationOptionsJSON>("/api/me/passkeys/options", undefined, { noAuthRedirect: true });
      const answer = await createPasskey(options);
      if (!answer) return null;
      return api.post<Passkey>("/api/me/passkeys", { name, ...answer }, { noAuthRedirect: true });
    },
    onSuccess: (added) => {
      if (added) passkeysChanged(qc, true);
    },
  });
}

/** Removes a passkey: the account is signed out everywhere else, its apps too. */
export function useRemovePasskey() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (id: Id) => api.del<void>(`/api/me/passkeys/${id}`, { noAuthRedirect: true }),
    onSuccess: (_, id) => {
      const left = qc.getQueryData<Passkey[]>(passkeyKeys.mine)?.filter((p) => p.id !== id);
      passkeysChanged(qc, left ? left.length > 0 : undefined);
      void qc.invalidateQueries({ queryKey: appKeys.mine });
      void qc.invalidateQueries({ queryKey: compatibilityTokenKeys.mine });
      void qc.invalidateQueries({ queryKey: keys.devices });
    },
  });
}
