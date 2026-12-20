import { api, isApiError } from "@/api/client";
import type { LoginResponse } from "@/api/types";

/**
 * Passkeys in the browser (WebAuthn): the server's options arrive as JSON,
 * with bytes in base64url, and the browser's answers go back the same way
 * (`PublicKeyCredential.toJSON()`'s shape). Every ceremony starts with a
 * challenge from the server, which works once, at the sign-in address it
 * was asked from.
 */

/** An assertion or a new credential, as the server takes it. */
export interface PasskeyAnswer {
  challenge: string;
  credential: Record<string, unknown>;
}

/** Whether this browser can use passkeys at all. */
export function passkeysSupported(): boolean {
  return typeof window !== "undefined" && typeof window.PublicKeyCredential === "function" && !!navigator.credentials;
}

/** Whether the browser offers passkeys among the username field's suggestions. */
export async function autofillSupported(): Promise<boolean> {
  const check = window.PublicKeyCredential as unknown as { isConditionalMediationAvailable?: () => Promise<boolean> };
  try {
    return passkeysSupported() && !!(await check.isConditionalMediationAvailable?.());
  } catch {
    return false;
  }
}

export function toBase64url(bytes: ArrayBuffer | Uint8Array): string {
  const array = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
  let text = "";
  for (const byte of array) text += String.fromCharCode(byte);
  return btoa(text).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

export function fromBase64url(text: string): Uint8Array<ArrayBuffer> {
  const padded = text.replace(/-/g, "+").replace(/_/g, "/") + "===".slice((text.length + 3) % 4);
  const raw = atob(padded);
  const bytes = new Uint8Array(new ArrayBuffer(raw.length));
  for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
  return bytes;
}

interface CredentialDescriptorJSON {
  type: "public-key";
  id: string;
}

/** `PublicKeyCredentialRequestOptions` as the server sends them. */
export interface RequestOptionsJSON {
  challenge: string;
  rpId: string;
  timeout?: number;
  userVerification?: UserVerificationRequirement;
  allowCredentials?: CredentialDescriptorJSON[];
}

/** `PublicKeyCredentialCreationOptions` as the server sends them. */
export interface CreationOptionsJSON {
  challenge: string;
  rp: { id: string; name: string };
  user: { id: string; name: string; displayName: string };
  pubKeyCredParams: { type: "public-key"; alg: number }[];
  timeout?: number;
  attestation?: AttestationConveyancePreference;
  authenticatorSelection?: AuthenticatorSelectionCriteria;
  excludeCredentials?: CredentialDescriptorJSON[];
}

const descriptor = (d: CredentialDescriptorJSON): PublicKeyCredentialDescriptor => ({ type: d.type, id: fromBase64url(d.id) });

export function requestOptions(json: RequestOptionsJSON): PublicKeyCredentialRequestOptions {
  return {
    challenge: fromBase64url(json.challenge),
    rpId: json.rpId,
    timeout: json.timeout,
    userVerification: json.userVerification ?? "required",
    allowCredentials: (json.allowCredentials ?? []).map(descriptor),
  };
}

export function creationOptions(json: CreationOptionsJSON): PublicKeyCredentialCreationOptions {
  return {
    challenge: fromBase64url(json.challenge),
    rp: json.rp,
    user: { id: fromBase64url(json.user.id), name: json.user.name, displayName: json.user.displayName },
    pubKeyCredParams: json.pubKeyCredParams,
    timeout: json.timeout,
    attestation: json.attestation ?? "none",
    authenticatorSelection: json.authenticatorSelection,
    excludeCredentials: (json.excludeCredentials ?? []).map(descriptor),
  };
}

/** An assertion as the server takes it. */
export function assertionJSON(challenge: string, credential: PublicKeyCredential): PasskeyAnswer {
  const response = credential.response as AuthenticatorAssertionResponse;
  return {
    challenge,
    credential: {
      id: toBase64url(credential.rawId),
      rawId: toBase64url(credential.rawId),
      type: credential.type,
      response: {
        clientDataJSON: toBase64url(response.clientDataJSON),
        authenticatorData: toBase64url(response.authenticatorData),
        signature: toBase64url(response.signature),
        userHandle: response.userHandle ? toBase64url(response.userHandle) : null,
      },
    },
  };
}

/** A new credential as the server takes it. */
export function registrationJSON(challenge: string, credential: PublicKeyCredential): PasskeyAnswer {
  const response = credential.response as AuthenticatorAttestationResponse;
  return {
    challenge,
    credential: {
      id: toBase64url(credential.rawId),
      rawId: toBase64url(credential.rawId),
      type: credential.type,
      response: {
        clientDataJSON: toBase64url(response.clientDataJSON),
        attestationObject: toBase64url(response.attestationObject),
      },
    },
  };
}

/** A challenge to sign in, or to answer a second step or a confirmation. */
export function fetchSignInOptions(): Promise<RequestOptionsJSON> {
  return api.post<RequestOptionsJSON>("/api/auth/passkey/options", undefined, { noAuthRedirect: true });
}

/**
 * Asks the browser for one of the person's passkeys for a new challenge:
 * the answer to send, or `null` when they canceled. `mediation:
 * "conditional"` waits for them to pick it among the username field's
 * suggestions, until `signal` aborts.
 */
export async function getPasskey(
  options?: RequestOptionsJSON,
  extra: { mediation?: CredentialMediationRequirement; signal?: AbortSignal } = {},
): Promise<PasskeyAnswer | null> {
  const json = options ?? (await fetchSignInOptions());
  try {
    const credential = (await navigator.credentials.get({ publicKey: requestOptions(json), ...extra })) as PublicKeyCredential | null;
    return credential ? assertionJSON(json.challenge, credential) : null;
  } catch (err) {
    if (canceled(err)) return null;
    throw err;
  }
}

/** Makes a passkey for the server's `options`: the answer, or `null` when the person canceled. */
export async function createPasskey(options: CreationOptionsJSON): Promise<PasskeyAnswer | null> {
  try {
    const credential = (await navigator.credentials.create({ publicKey: creationOptions(options) })) as PublicKeyCredential | null;
    return credential ? registrationJSON(options.challenge, credential) : null;
  } catch (err) {
    if (canceled(err)) return null;
    throw err;
  }
}

/** The browser's way of saying the person closed its dialog, or another ceremony took over. */
function canceled(err: unknown): boolean {
  return err instanceof DOMException && (err.name === "NotAllowedError" || err.name === "AbortError");
}

/** Whether the browser refused to make a passkey because this account already has one on that device. */
export function alreadyOnDevice(err: unknown): boolean {
  return err instanceof DOMException && err.name === "InvalidStateError";
}

/** Signs in with a passkey's answer. */
export function signInWithPasskey(answer: PasskeyAnswer): Promise<LoginResponse> {
  return api.post<LoginResponse>("/api/auth/passkey", answer, { noAuthRedirect: true });
}

/** Whether passkeys can't be used at this address (not one of the server's sign-in addresses). */
export function notASignInAddress(err: unknown): boolean {
  return isApiError(err, 403) && err.code === "not_a_sign_in_address";
}
