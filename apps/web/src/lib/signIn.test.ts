import { describe, expect, it } from "vitest";
import { ApiError } from "@/api/client";
import { knownKinds, methodOf, type OfferedMethod } from "@/api/signIn";
import { testSetup, testUser } from "@/test/render";
import { SIGN_IN_START, signInProblem, signInReducer, type First, type SignInState } from "./signIn";

const PASSWORD: First = { kind: "password", username: "sam", password: "hunter22" };
const AT_CODE: SignInState = { stage: { at: "code", first: PASSWORD }, busy: null, error: null };

describe("signing in, step by step", () => {
  it("marks the way at work, and clears what the last try said", () => {
    const failed = signInReducer(SIGN_IN_START, { type: "failed", message: "Wrong username or password." });
    expect(failed).toEqual({ stage: { at: "start" }, busy: null, error: "Wrong username or password." });
    expect(signInReducer(failed, { type: "try", kind: "passkey" })).toEqual({ stage: { at: "start" }, busy: "passkey", error: null });
  });

  it("goes back to rest when the browser's own dialog was closed, saying nothing", () => {
    const trying = signInReducer(SIGN_IN_START, { type: "try", kind: "passkey" });
    expect(signInReducer(trying, { type: "idle" })).toEqual(SIGN_IN_START);
  });

  it("asks for the code after a first step that is one factor, whichever it was", () => {
    for (const first of [PASSWORD, { kind: "provider" }, { kind: "tailscale" }] satisfies First[]) {
      const asked = signInReducer(signInReducer(SIGN_IN_START, { type: "try", kind: first.kind }), { type: "asks_code", first, wrong: false });
      expect(asked).toEqual({ stage: { at: "code", first }, busy: null, error: null });
    }
  });

  it("says a code was wrong only once one was given", () => {
    expect(signInReducer(AT_CODE, { type: "asks_code", first: PASSWORD, wrong: true }).error).toBe("Wrong code. Try again.");
    expect(signInReducer(AT_CODE, { type: "asks_code", first: PASSWORD, wrong: false }).error).toBeNull();
  });

  it("sets two-step sign-in up where the server requires it, passing on what it says of a code", () => {
    const asked = signInReducer(SIGN_IN_START, { type: "asks_setup", first: PASSWORD, setup: testSetup, message: null });
    expect(asked).toEqual({ stage: { at: "setup", first: PASSWORD, setup: testSetup }, busy: null, error: null });
    const again = signInReducer(asked, { type: "asks_setup", first: PASSWORD, setup: testSetup, message: "That code didn't work" });
    expect(again.stage).toEqual(asked.stage);
    expect(again.error).toBe("That code didn't work");
  });

  it("shows the recovery codes once two-step sign-in was set up on the way in", () => {
    const done = signInReducer(AT_CODE, { type: "set_up", codes: ["aaaa-bbbb-cccc-dddd"], user: testUser });
    expect(done).toEqual({ stage: { at: "codes", codes: ["aaaa-bbbb-cccc-dddd"], user: testUser }, busy: null, error: null });
  });

  it("starts over when a sign-in fails, unless the step can be tried again", () => {
    expect(signInReducer(AT_CODE, { type: "failed", message: "This account is disabled." })).toEqual({
      stage: { at: "start" },
      busy: null,
      error: "This account is disabled.",
    });
    // Too many tries: the code stays where it was typed.
    expect(signInReducer(AT_CODE, { type: "failed", message: "Too many tries. Wait a few minutes.", stay: true })).toEqual({
      ...AT_CODE,
      error: "Too many tries. Wait a few minutes.",
    });
  });

  it("goes back to the start from any step", () => {
    expect(signInReducer({ ...AT_CODE, error: "Wrong code. Try again." }, { type: "back" })).toEqual(SIGN_IN_START);
  });
});

describe("what a sign-in that didn't work says", () => {
  it("names the way to sign in where it helps", () => {
    expect(signInProblem("not_linked", "Home ID")).toBe(
      "No account is linked to that Home ID sign-in. Sign in another way, then link it in Account.",
    );
    expect(signInProblem(new ApiError(403, "not_for_administrators", "no"), "Tailscale")).toBe(
      "Administrators can't sign in with Tailscale. Use your password.",
    );
    expect(signInProblem("unavailable", "Home ID")).toBe("Can't reach Home ID. Try again later.");
    expect(signInProblem("already_linked", "Home ID")).toBe("This account is already linked to Home ID. Unlink it first.");
  });

  it("sends an account whose second step is a passkey to it", () => {
    expect(signInProblem(new ApiError(403, "use_passkey", "sign in with your passkey"))).toBe(
      "This account's second step is a passkey. Sign in with it.",
    );
  });

  it("says the same of everything that doesn't work at this address", () => {
    for (const code of ["not_a_public_address", "off", "tailscale_not_here", "tailscale_no_person", "tailscale_relays"]) {
      expect(signInProblem(new ApiError(403, code, "no"))).toBe("That doesn't work at this address.");
    }
  });

  it("has words for each code the provider's answer comes back with, and for one it doesn't know", () => {
    expect(signInProblem("expired")).toBe("That took too long. Try again.");
    expect(signInProblem("denied")).toBe("Sign-in canceled.");
    expect(signInProblem("busy")).toBe("Too many tries. Wait a few minutes.");
    expect(signInProblem("disabled")).toBe("This account is disabled.");
    expect(signInProblem("signed_out")).toBe("You were signed out. Sign in and try again.");
    expect(signInProblem("taken")).toBe("That username is taken.");
    expect(signInProblem("invite")).toBe("This invitation no longer works.");
    expect(signInProblem("something_new")).toBe("That didn't work. Try again.");
  });

  it("tells the browser's refusals of a passkey apart", () => {
    expect(signInProblem(new DOMException("exists", "InvalidStateError"))).toBe("This device already has a passkey for this account.");
    expect(signInProblem(new DOMException("no", "SecurityError"))).toBe("That passkey didn't work. Try again, or sign in another way.");
    expect(signInProblem(new ApiError(403, "passkey_refused", "no"))).toBe("That passkey didn't work. Try again, or sign in another way.");
  });

  it("says to wait after too many tries, and otherwise passes on what the server says", () => {
    expect(signInProblem(new ApiError(429, "too_many_requests", "slow down"))).toBe("Too many tries. Wait a few minutes.");
    expect(signInProblem(new ApiError(403, "forbidden", "this account is disabled"))).toBe("This account is disabled");
  });
});

describe("the ways to sign in a server lists", () => {
  it("keeps the kinds this app knows, in the server's order", () => {
    const listed = [{ kind: "tailscale", as: "sam@example.com" }, { kind: "smoke-signal" }, null, "password", { kind: "password" }];
    const known = knownKinds<OfferedMethod>(listed);
    expect(known).toEqual([{ kind: "tailscale", as: "sam@example.com" }, { kind: "password" }]);
    expect(methodOf(known, "tailscale")?.as).toBe("sam@example.com");
    expect(methodOf(known, "provider")).toBeUndefined();
    expect(knownKinds({ kind: "password" })).toEqual([]);
  });
});
