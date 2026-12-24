import { Route, Routes } from "react-router";
import { cleanup, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { User } from "@/api/types";
import { rememberProfile } from "@/lib/lastProfile";
import { apiError, LocationDisplay, mockApi, renderWithProviders, testSetup, testUser, twoStepSetupAnswer } from "@/test/render";
import { LoginPage } from "./LoginPage";

interface Server {
  setupRequired?: boolean;
  /** The ways the server offers this page besides a password, in its order. */
  methods?: unknown[];
  signedIn?: boolean;
  profiles?: User[];
  /** Who signing in signs in as. */
  user?: User;
}

const RECOVERY_CODES = Array.from({ length: 10 }, (_, i) => `${i}aaa-bbbb-cccc-dddd`);
/** What the server shows once the first secret got too many wrong codes. */
const NEW_SETUP = {
  ...testSetup,
  secret: "KRSXG5CTMVRXEZLU",
  uri: "otpauth://totp/Pley:admin?secret=KRSXG5CTMVRXEZLU",
  id: "7RZCN3W2HLMQ5DKAXVBT6YPGEU",
};

function serve({
  setupRequired = false,
  signedIn = false,
  profiles = [testUser],
  user = testUser,
  methods = [],
}: Server = {}) {
  /** Wrong codes while setting up: the third starts over with a new secret. */
  let wrongSetupCodes = 0;
  return mockApi({
    "GET /api/server": () => ({ name: "Living Room", version: "1.0.0", setup_required: setupRequired }),
    "POST /api/auth/options": () => ({ methods: [{ kind: "password" }, ...methods] }),
    "POST /api/auth/provider/start": () => ({ url: "https://id.example.com/authorize?state=s" }),
    // Back from the provider: the ticket in this browser's cookie, for a second step.
    "POST /api/auth/continue": (req) => {
      const { code } = req.body as { code?: string };
      if (!code) return apiError(401, "two_step", "enter the 6-digit code from your authenticator app");
      return code === "123456" ? { user } : apiError(401, "two_step", "that code didn't work");
    },
    "GET /api/auth/me": () => (signedIn ? testUser : apiError(401, "unauthorized", "not signed in")),
    "POST /api/auth/passkey/options": () => ({
      challenge: "AQID",
      rpId: "pley.test",
      timeout: 300000,
      userVerification: "required",
      allowCredentials: [],
    }),
    "POST /api/auth/tailscale": (req) => {
      const { code } = req.body as { code?: string };
      if (!code) return apiError(401, "two_step", "enter the 6-digit code from your authenticator app");
      return { user };
    },
    "POST /api/auth/passkey": (req) =>
      (req.body as { challenge: string }).challenge === "AQID" ? { user } : apiError(403, "passkey_refused", "this passkey didn't work"),
    "POST /api/auth/login": (req) => {
      const { password, code } = req.body as { password: string; code?: string };
      // The server requires two-step sign-in, and this account's is its passkey.
      if (password === "passkey-step") return apiError(403, "use_passkey", "this account signs in with its passkey");
      if (password === "disabled") return apiError(403, "forbidden", "this account is disabled");
      if (password === "too many") return apiError(429, "too_many_requests", "too many attempts, wait a minute");
      // The server requires two-step sign-in, and this account doesn't use it yet.
      if (password === "required") {
        if (!code) return twoStepSetupAnswer();
        const secret = wrongSetupCodes >= 3 ? NEW_SETUP : testSetup;
        if (code !== (secret === testSetup ? "123456" : "654321")) {
          wrongSetupCodes++;
          return wrongSetupCodes === 3
            ? twoStepSetupAnswer(NEW_SETUP, "that QR code doesn't work any more: add Pley to your authenticator app again with this new one")
            : twoStepSetupAnswer(secret, "that code didn't work: check that your phone's clock is right, and enter the newest code");
        }
        return { user: testUser, recovery_codes: RECOVERY_CODES };
      }
      if (password === "two-step") {
        if (!code) return apiError(401, "two_step", "enter the 6-digit code from your authenticator app");
        if (code !== "123456" && code !== "7k2m-q9xd-4hpt-3vwr") {
          return apiError(401, "two_step", "that code didn't work: enter the newest code from your authenticator app");
        }
        return { user: testUser };
      }
      return password === "open-sesame" ? { user, token: "t" } : apiError(401, "unauthorized", "invalid credentials");
    },
    "GET /api/auth/profiles": () => profiles,
  });
}

function renderLogin(route = "/login?next=%2Flibrary%2F2") {
  return renderWithProviders(
    <Routes>
      <Route path="/login" element={<LoginPage />} />
      <Route path="/setup" element={<p>Setup</p>} />
      <Route path="*" element={<LocationDisplay />} />
    </Routes>,
    { route },
  );
}

async function signIn(password: string) {
  const user = userEvent.setup();
  await user.type(await screen.findByLabelText("Username"), "  admin ");
  await user.type(screen.getByLabelText("Password"), password);
  await user.click(screen.getByRole("button", { name: "Sign in" }));
}

/** A browser with a passkey for this site, which the person picks when asked. */
function withPasskey() {
  const credential = {
    rawId: new Uint8Array([9, 9]).buffer,
    type: "public-key",
    response: {
      clientDataJSON: new Uint8Array([1]).buffer,
      authenticatorData: new Uint8Array([2]).buffer,
      signature: new Uint8Array([3]).buffer,
      userHandle: new Uint8Array([4]).buffer,
    },
  };
  const get = vi.fn(async (options: CredentialRequestOptions) => {
    // Waiting among the username field's suggestions until another ceremony starts.
    if (options.mediation === "conditional") {
      return new Promise((_, reject) =>
        options.signal?.addEventListener("abort", () => reject(new DOMException("aborted", "AbortError"))),
      );
    }
    return credential;
  });
  vi.stubGlobal("PublicKeyCredential", Object.assign(function PublicKeyCredential() {}, { isConditionalMediationAvailable: () => Promise.resolve(true) }));
  Object.defineProperty(navigator, "credentials", { value: { get }, configurable: true });
  return get;
}

afterEach(() => {
  vi.unstubAllGlobals();
  Reflect.deleteProperty(navigator, "credentials");
});

describe("LoginPage", () => {
  it("signs in and goes where the user was headed", async () => {
    const requests = serve();
    renderLogin();

    expect(await screen.findByText("to Living Room")).toBeInTheDocument();
    await signIn("open-sesame");

    expect(await screen.findByTestId("location")).toHaveTextContent("/library/2");
    expect(requests.find((r) => r.path === "/api/auth/login")?.body).toEqual({ username: "admin", password: "open-sesame" });
  });

  it("says when signing in is for letting an app in", async () => {
    serve();
    const authorize = "/oauth/authorize?response_type=code&client_id=https%3A%2F%2Fapps.example.com%2Fpley.json&state=a%26b";
    renderLogin(`/login?next=${encodeURIComponent(authorize)}`);

    expect(await screen.findByText("to let an app use Living Room")).toBeInTheDocument();
    await signIn("open-sesame");
    expect(await screen.findByTestId("location")).toHaveTextContent(authorize);
  });

  it("says when signing in is for letting a TV in", async () => {
    serve();
    renderLogin(`/login?next=${encodeURIComponent("/link?code=BCDFGHJK")}`);

    expect(await screen.findByText("to let your TV use Living Room")).toBeInTheDocument();
    await signIn("open-sesame");
    expect(await screen.findByTestId("location")).toHaveTextContent("/link?code=BCDFGHJK");
  });

  it("lets a household pick a profile first", async () => {
    serve({ profiles: [testUser, { ...testUser, id: 2, name: "Kid" }] });
    renderLogin();

    await signIn("open-sesame");
    expect(await screen.findByTestId("location")).toHaveTextContent("/profiles?next=%2Flibrary%2F2");
  });

  it("goes straight in as the profile this browser was last used as, when it has no PIN", async () => {
    rememberProfile(testUser.id);
    serve({ profiles: [testUser, { ...testUser, id: 2, name: "Kid" }] });
    renderLogin();

    await signIn("open-sesame");
    expect(await screen.findByTestId("location")).toHaveTextContent("/library/2");
  });

  it("still lets a household pick when that profile has a PIN, or another was used last", async () => {
    const household = [testUser, { ...testUser, id: 2, name: "Kid" }];
    rememberProfile(testUser.id);
    serve({ profiles: household, user: { ...testUser, has_pin: true } });
    const first = renderLogin();
    await signIn("open-sesame");
    expect(await screen.findByTestId("location")).toHaveTextContent("/profiles?next=%2Flibrary%2F2");
    first.unmount();

    rememberProfile(2);
    serve({ profiles: household });
    renderLogin();
    await signIn("open-sesame");
    expect(await screen.findByTestId("location")).toHaveTextContent("/profiles?next=%2Flibrary%2F2");
  });

  it("asks for the code from the authenticator app, and signs in with it", async () => {
    const requests = serve();
    renderLogin();

    await signIn("two-step");
    expect(await screen.findByRole("heading", { name: "Two-step sign-in" })).toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    const user = userEvent.setup();
    const code = screen.getByLabelText("Code");
    expect(code).toHaveAttribute("autocomplete", "one-time-code");

    // A wrong code says so; a whole one goes as soon as it's typed.
    await user.type(code, "999999");
    expect(await screen.findByRole("alert")).toHaveTextContent("Wrong code. Try again.");
    await user.clear(screen.getByLabelText("Code"));
    await user.type(screen.getByLabelText("Code"), "123 456");
    expect(await screen.findByTestId("location")).toHaveTextContent("/library/2");
    expect(requests.filter((r) => r.method === "POST").at(-1)?.body).toEqual({
      username: "admin",
      password: "two-step",
      code: "123456",
    });
  });

  it("takes a recovery code instead", async () => {
    serve();
    renderLogin();

    await signIn("two-step");
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: "Use a recovery code" }));
    const code = screen.getByLabelText("Recovery code");
    const submit = screen.getByRole("button", { name: "Sign in" });
    await user.type(code, "7k2m-q9xd");
    expect(submit).toBeDisabled();
    await user.type(code, "-4hpt-3vwr");
    await user.click(submit);
    expect(await screen.findByTestId("location")).toHaveTextContent("/library/2");
  });

  it("stops saying an app's code was wrong once a recovery code is asked for instead", async () => {
    serve();
    renderLogin();

    await signIn("two-step");
    const user = userEvent.setup();
    await user.type(await screen.findByLabelText("Code"), "999999");
    expect(await screen.findByRole("alert")).toHaveTextContent("Wrong code. Try again.");
    await user.click(screen.getByRole("button", { name: "Use a recovery code" }));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();

    // A wrong recovery code says so in its turn.
    await user.type(screen.getByLabelText("Recovery code"), "0000-0000-0000-0000");
    await user.click(screen.getByRole("button", { name: "Sign in" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Wrong code. Try again.");
  });

  it("takes an app's code pasted with a space in it", async () => {
    serve();
    renderLogin();

    await signIn("two-step");
    const user = userEvent.setup();
    await user.click(await screen.findByLabelText("Code"));
    await user.paste("123 456");
    expect(await screen.findByTestId("location")).toHaveTextContent("/library/2");
  });

  it("sets two-step sign-in up right after the password when the server requires it", async () => {
    const requests = serve();
    renderLogin();

    await signIn("required");
    expect(await screen.findByRole("heading", { name: "Set up two-step sign-in" })).toBeInTheDocument();
    expect(screen.getByText(/Living Room asks everyone for a code/)).toBeInTheDocument();
    // Being asked to set it up isn't an error.
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(screen.getByRole("img", { name: /QR code/ })).toBeInTheDocument();
    expect(screen.getByText("JBSW Y3DP EHPK 3PXP")).toBeInTheDocument();
    expect(screen.getByText(/Google Authenticator, Microsoft Authenticator/)).toBeInTheDocument();

    const user = userEvent.setup();
    const code = screen.getByLabelText("Code from the app");
    expect(code).toHaveAttribute("autocomplete", "one-time-code");
    await user.type(code, "999999");
    expect(await screen.findByRole("alert")).toHaveTextContent("That code didn't work");
    await user.clear(code);
    await user.type(code, "123 456");

    // The recovery codes come first, once; then where the person was going.
    expect(await screen.findByRole("heading", { name: "Save your recovery codes" })).toBeInTheDocument();
    const list = screen.getByRole("list", { name: "Recovery codes" });
    expect(within(list).getAllByRole("listitem")).toHaveLength(10);
    expect(screen.queryByTestId("location")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "I've saved them" }));
    expect(await screen.findByTestId("location")).toHaveTextContent("/library/2");

    // The password was typed once, and went with every try.
    const logins = requests.filter((r) => r.method === "POST" && r.path === "/api/auth/login");
    expect(logins.map((r) => r.body)).toEqual([
      { username: "admin", password: "required" },
      // With the id of the secret shown: only it gets that secret again.
      { username: "admin", password: "required", code: "999999", setup_id: testSetup.id },
      { username: "admin", password: "required", code: "123456", setup_id: testSetup.id },
    ]);
  });

  it("shows a new QR code when the last one stops working", async () => {
    const requests = serve();
    renderLogin();

    await signIn("required");
    const user = userEvent.setup();
    for (const wrong of ["111111", "222222", "333333"]) {
      const code = await screen.findByLabelText("Code from the app");
      await user.clear(code);
      await user.type(code, wrong);
    }
    expect(await screen.findByText("KRSX G5CT MVRX EZLU")).toBeInTheDocument();
    expect(screen.getByRole("alert")).toHaveTextContent("That QR code doesn't work any more");
    // A new secret starts the code over.
    const code = screen.getByLabelText("Code from the app");
    expect(code).toHaveValue("");
    await user.type(code, "654321");
    expect(await screen.findByRole("heading", { name: "Save your recovery codes" })).toBeInTheDocument();
    const last = requests.filter((r) => r.method === "POST" && r.path === "/api/auth/login").at(-1);
    expect(last?.body).toMatchObject({ code: "654321", setup_id: NEW_SETUP.id });
  });

  it("goes back to the password from setting it up", async () => {
    serve();
    renderLogin();

    await signIn("required");
    await userEvent.setup().click(await screen.findByRole("button", { name: "Back" }));
    expect(await screen.findByLabelText("Password")).toHaveValue("");
  });

  it("goes back to the password", async () => {
    serve();
    renderLogin();

    await signIn("two-step");
    await userEvent.setup().click(await screen.findByRole("button", { name: "Back" }));
    expect(await screen.findByLabelText("Password")).toHaveValue("");
    expect(screen.getByLabelText("Username")).toHaveValue("  admin ");
  });

  it("says when the password is wrong", async () => {
    serve();
    renderLogin();

    await signIn("nope");
    expect(await screen.findByRole("alert")).toHaveTextContent("Wrong username or password.");
    expect(screen.getByRole("button", { name: "Sign in" })).toBeEnabled();
  });

  it("says to wait after too many tries, and passes on what else the server refuses", async () => {
    serve();
    renderLogin();

    await signIn("too many");
    expect(await screen.findByRole("alert")).toHaveTextContent("Too many tries. Wait a few minutes.");
    cleanup();

    serve();
    renderLogin();
    await signIn("disabled");
    expect(await screen.findByRole("alert")).toHaveTextContent("This account is disabled");
  });

  it("shows a password alone when that is all the server offers, or it doesn't say", async () => {
    serve();
    renderLogin();
    expect(await screen.findByLabelText("Username")).toHaveAttribute("autocomplete", "username");
    // One way to sign in: one button, and no "or".
    expect(screen.getAllByRole("button")).toHaveLength(1);
    expect(screen.queryByText("or")).not.toBeInTheDocument();
    cleanup();

    // A server from before it listed its ways.
    mockApi({
      "GET /api/server": () => ({ name: "Living Room", version: "1.0.0", setup_required: false }),
      "GET /api/auth/me": () => apiError(401, "unauthorized", "not signed in"),
    });
    renderLogin();
    expect(await screen.findByLabelText("Password")).toBeInTheDocument();
    expect(screen.getAllByRole("button")).toHaveLength(1);
  });

  it("leaves out a way to sign in it doesn't know", async () => {
    serve({ methods: [{ kind: "carrier-pigeon", name: "Pigeon" }, { kind: "provider", name: "Home ID" }] });
    renderLogin();
    expect(await screen.findByRole("button", { name: "Sign in with Home ID" })).toBeInTheDocument();
    expect(screen.getAllByRole("button").map((button) => button.textContent)).toEqual(["Sign in", "Sign in with Home ID"]);
  });

  it("skips the form when already signed in", async () => {
    serve({ signedIn: true });
    renderLogin();
    expect(await screen.findByTestId("location")).toHaveTextContent("/library/2");
  });

  it("sends a new server to setup", async () => {
    serve({ setupRequired: true });
    renderLogin();
    expect(await screen.findByText("Setup")).toBeInTheDocument();
  });

  it("ignores redirects to other sites", async () => {
    serve();
    renderLogin("/login?next=%2F%5Cevil.example");

    await signIn("open-sesame");
    expect((await screen.findByTestId("location")).textContent).toBe("/");
  });

  it("signs in with a passkey alone, where the server offers them", async () => {
    const get = withPasskey();
    const requests = serve({ methods: [{ kind: "passkey" }] });
    renderLogin();

    // Offered among the username's suggestions too.
    expect(await screen.findByLabelText("Username")).toHaveAttribute("autocomplete", "username webauthn");
    // The password's button stays the filled one; the passkey's follows an "or".
    expect(screen.getByText("or")).toBeInTheDocument();
    await userEvent.setup().click(await screen.findByRole("button", { name: "Sign in with a passkey" }));
    expect(await screen.findByTestId("location")).toHaveTextContent("/library/2");
    expect(get.mock.lastCall?.[0].publicKey?.rpId).toBe("pley.test");
    expect(requests.find((r) => r.path === "/api/auth/passkey")?.body).toEqual({
      challenge: "AQID",
      credential: {
        id: "CQk",
        rawId: "CQk",
        type: "public-key",
        response: { clientDataJSON: "AQ", authenticatorData: "Ag", signature: "Aw", userHandle: "BA" },
      },
    });
  });

  it("offers no passkey where the server doesn't, or the browser can't use one", async () => {
    withPasskey();
    const requests = serve();
    renderLogin();

    expect(await screen.findByLabelText("Username")).toHaveAttribute("autocomplete", "username");
    expect(screen.queryByRole("button", { name: "Sign in with a passkey" })).not.toBeInTheDocument();
    // No challenge is asked for where none can be answered.
    expect(requests.some((r) => r.path === "/api/auth/passkey/options")).toBe(false);
    cleanup();

    vi.unstubAllGlobals();
    Reflect.deleteProperty(navigator, "credentials");
    serve({ methods: [{ kind: "passkey" }] });
    renderLogin();
    expect(await screen.findByLabelText("Username")).toHaveAttribute("autocomplete", "username");
    expect(screen.queryByRole("button", { name: "Sign in with a passkey" })).not.toBeInTheDocument();
  });

  it("sends an account whose second step is a passkey to sign in with it", async () => {
    withPasskey();
    const requests = serve({ methods: [{ kind: "passkey" }] });
    renderLogin();

    await signIn("passkey-step");
    expect(await screen.findByRole("alert")).toHaveTextContent("This account's second step is a passkey. Sign in with it.");
    // Back at the start, with the passkey's button there to use: nothing is set up instead.
    expect(screen.queryByRole("heading", { name: "Set up two-step sign-in" })).not.toBeInTheDocument();
    await userEvent.setup().click(screen.getByRole("button", { name: "Sign in with a passkey" }));
    expect(await screen.findByTestId("location")).toHaveTextContent("/library/2");
    expect(requests.filter((r) => r.path === "/api/auth/login")).toHaveLength(1);
  });

  it("says when a passkey didn't work", async () => {
    withPasskey();
    mockApi({
      "GET /api/server": () => ({ name: "Living Room", version: "1.0.0", setup_required: false }),
      "GET /api/auth/me": () => apiError(401, "unauthorized", "not signed in"),
      "POST /api/auth/options": () => ({ methods: [{ kind: "password" }, { kind: "passkey" }] }),
      "POST /api/auth/passkey/options": () => ({ challenge: "AQID", rpId: "pley.test", timeout: 300000 }),
      "POST /api/auth/passkey": () => apiError(403, "passkey_refused", "this passkey didn't work"),
    });
    renderLogin();
    await userEvent.setup().click(await screen.findByRole("button", { name: "Sign in with a passkey" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("That passkey didn't work. Try again, or sign in another way.");
    expect(screen.getByRole("button", { name: "Sign in with a passkey" })).toBeEnabled();
  });

  it("goes to the sign-in provider's page, coming back where the person was headed", async () => {
    const assign = vi.fn();
    vi.stubGlobal("location", { ...window.location, assign });
    const requests = serve({ methods: [{ kind: "provider", name: "Home ID" }] });
    renderLogin();

    await userEvent.setup().click(await screen.findByRole("button", { name: "Sign in with Home ID" }));
    await vi.waitFor(() => expect(assign).toHaveBeenCalledWith("https://id.example.com/authorize?state=s"));
    expect(requests.find((r) => r.path === "/api/auth/provider/start")?.body).toEqual({ purpose: "sign_in", return_to: "/library/2" });
  });

  it("never goes to the provider by itself", async () => {
    const assign = vi.fn();
    vi.stubGlobal("location", { ...window.location, assign });
    const requests = serve({ methods: [{ kind: "provider", name: "Home ID" }] });
    renderLogin();
    expect(await screen.findByRole("button", { name: "Sign in with Home ID" })).toBeInTheDocument();
    expect(requests.some((r) => r.path === "/api/auth/provider/start")).toBe(false);
    expect(assign).not.toHaveBeenCalled();
  });

  it("says why the provider's sign-in didn't work", async () => {
    serve({ methods: [{ kind: "provider", name: "Home ID" }] });
    renderLogin("/login?provider_error=not_linked&next=%2Flibrary%2F2");
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "No account is linked to that Home ID sign-in. Sign in another way, then link it in Account.",
    );
    cleanup();

    serve({ methods: [{ kind: "provider", name: "Home ID" }] });
    renderLogin("/login?provider_error=not_for_administrators");
    expect(await screen.findByRole("alert")).toHaveTextContent("Administrators can't sign in with Home ID. Use your password.");
  });

  it("finishes a sign-in with the provider with the account's second step", async () => {
    const requests = serve({ methods: [{ kind: "provider", name: "Home ID" }] });
    renderLogin("/login?continue=provider&next=%2Flibrary%2F2");

    expect(await screen.findByRole("heading", { name: "Two-step sign-in" })).toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    await userEvent.setup().type(screen.getByLabelText("Code"), "123456");
    expect(await screen.findByTestId("location")).toHaveTextContent("/library/2");
    const continued = requests.filter((r) => r.path === "/api/auth/continue").map((r) => r.body);
    expect(continued).toEqual([{}, { code: "123456" }]);
    expect(requests.some((r) => r.path === "/api/auth/login")).toBe(false);
  });

  it("starts over when the provider's sign-in waited too long", async () => {
    mockApi({
      "GET /api/server": () => ({ name: "Living Room", version: "1.0.0", setup_required: false }),
      "GET /api/auth/me": () => apiError(401, "unauthorized", "not signed in"),
      "POST /api/auth/options": () => ({ methods: [{ kind: "password" }, { kind: "provider", name: "Home ID" }] }),
      "POST /api/auth/continue": () => apiError(403, "expired", "this sign-in took too long: sign in again"),
    });
    renderLogin("/login?continue=provider");
    expect(await screen.findByRole("alert")).toHaveTextContent("That took too long. Try again.");
    expect(screen.getByLabelText("Password")).toBeInTheDocument();
  });

  it("continues as the person a linked device belongs to, with the account's second step", async () => {
    const requests = serve({ methods: [{ kind: "tailscale", as: "sam@example.com" }] });
    renderLogin("/login?next=%2Flibrary%2F2");
    const user = userEvent.setup();
    const go = await screen.findByRole("button", { name: "Continue as sam@example.com" });
    // It comes first, and nothing signs in until it is clicked.
    expect(screen.getAllByRole("button")[0]).toBe(go);
    expect(requests.some((r) => r.path === "/api/auth/tailscale")).toBe(false);
    await user.click(go);
    expect(await screen.findByRole("heading", { name: "Two-step sign-in" })).toBeInTheDocument();
    await user.type(screen.getByLabelText("Code"), "123456");
    expect(await screen.findByTestId("location")).toHaveTextContent("/library/2");
    const tries = requests.filter((r) => r.path === "/api/auth/tailscale" && r.method === "POST").map((r) => r.body);
    expect(tries).toEqual([{}, { code: "123456" }]);
    expect(requests.some((r) => r.path === "/api/auth/login")).toBe(false);
  });

  it("says why Tailscale didn't sign this device in", async () => {
    mockApi({
      "GET /api/server": () => ({ name: "Living Room", version: "1.0.0", setup_required: false }),
      "GET /api/auth/me": () => apiError(401, "unauthorized", "not signed in"),
      "POST /api/auth/options": () => ({ methods: [{ kind: "password" }, { kind: "tailscale", as: "sam@example.com" }] }),
      "POST /api/auth/tailscale": () => apiError(403, "not_for_administrators", "administrators can't sign in with Tailscale"),
    });
    renderLogin();
    await userEvent.setup().click(await screen.findByRole("button", { name: "Continue as sam@example.com" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Administrators can't sign in with Tailscale. Use your password.");
    expect(screen.getByLabelText("Password")).toBeInTheDocument();
  });
});
