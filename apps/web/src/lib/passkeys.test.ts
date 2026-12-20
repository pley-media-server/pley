import { describe, expect, it } from "vitest";
import { assertionJSON, creationOptions, fromBase64url, registrationJSON, requestOptions, toBase64url } from "./passkeys";

const bytes = (...values: number[]) => new Uint8Array(values);

describe("passkeys", () => {
  it("writes and reads bytes as base64url without padding", () => {
    const all = new Uint8Array(256).map((_, i) => i);
    for (const length of [0, 1, 2, 3, 4, 31, 32, 33, 256]) {
      const some = all.slice(0, length);
      const text = toBase64url(some);
      expect(text).not.toMatch(/[+/=]/);
      expect(Array.from(fromBase64url(text))).toEqual(Array.from(some));
    }
    expect(toBase64url(bytes(0xfb, 0xff))).toBe("-_8");
  });

  it("turns the server's options into the browser's, asking for user verification", () => {
    const get = requestOptions({ challenge: "AQID", rpId: "media.example.com", timeout: 300000 });
    expect(Array.from(new Uint8Array(get.challenge as ArrayBuffer))).toEqual([1, 2, 3]);
    expect(get).toMatchObject({ rpId: "media.example.com", userVerification: "required", allowCredentials: [] });

    const create = creationOptions({
      challenge: "AQID",
      rp: { id: "media.example.com", name: "Living Room" },
      user: { id: "BAUG", name: "sam", displayName: "Sam" },
      pubKeyCredParams: [{ type: "public-key", alg: -7 }],
      excludeCredentials: [{ type: "public-key", id: "Bwg" }],
      authenticatorSelection: { residentKey: "required", userVerification: "required" },
    });
    expect(Array.from(new Uint8Array(create.user.id as ArrayBuffer))).toEqual([4, 5, 6]);
    expect(Array.from(new Uint8Array((create.excludeCredentials?.[0]?.id ?? new ArrayBuffer(0)) as ArrayBuffer))).toEqual([7, 8]);
    expect(create.attestation).toBe("none");
  });

  it("hands the browser's answers over as the server reads them", () => {
    const rawId = bytes(9, 9).buffer;
    const assertion = {
      rawId,
      type: "public-key",
      response: { clientDataJSON: bytes(1).buffer, authenticatorData: bytes(2).buffer, signature: bytes(3).buffer, userHandle: bytes(4).buffer },
    } as unknown as PublicKeyCredential;
    expect(assertionJSON("c", assertion)).toEqual({
      challenge: "c",
      credential: {
        id: "CQk",
        rawId: "CQk",
        type: "public-key",
        response: { clientDataJSON: "AQ", authenticatorData: "Ag", signature: "Aw", userHandle: "BA" },
      },
    });
    const made = {
      rawId,
      type: "public-key",
      response: { clientDataJSON: bytes(1).buffer, attestationObject: bytes(5).buffer },
    } as unknown as PublicKeyCredential;
    expect(registrationJSON("c", made).credential).toEqual({
      id: "CQk",
      rawId: "CQk",
      type: "public-key",
      response: { clientDataJSON: "AQ", attestationObject: "BQ" },
    });
  });
});
