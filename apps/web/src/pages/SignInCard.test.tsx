import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { MyMethod, Passkey } from "@/api/signIn";
import type { User } from "@/api/types";
import { apiError, mockApi, renderWithProviders, testUser } from "@/test/render";
import { SignInCard } from "./SignInCard";

const HOURS = 3600;
const NOW = Math.floor(Date.now() / 1000);
const LAPTOP: Passkey = { id: 1, name: "Laptop", rp_id: "pley.test", backed_up: true, created_at: NOW - 90 * 24 * HOURS, last_used_at: NOW - 3 * HOURS };
/** Where the server says passkeys and the provider work, when it isn't this page. */
const ELSEWHERE = "https://media.example.com";

const PASSWORD: MyMethod = { kind: "password", set: true };
const NO_PASSKEYS: MyMethod = { kind: "passkey", passkeys: [] };
const NOT_LINKED: MyMethod = { kind: "provider", name: "Home ID", link: null };
const LINKED: MyMethod = {
  kind: "provider",
  name: "Home ID",
  link: { shown_as: "sam@example.com", created_at: NOW - 24 * HOURS, last_used_at: NOW - 2 * HOURS },
};

/** A browser that makes a passkey, and has one to confirm with. */
function browser() {
  const create = vi.fn(() =>
    Promise.resolve({
      rawId: new Uint8Array([7]).buffer,
      type: "public-key",
      response: { clientDataJSON: new Uint8Array([1]).buffer, attestationObject: new Uint8Array([2]).buffer },
    }),
  );
  const get = vi.fn(() =>
    Promise.resolve({
      rawId: new Uint8Array([9]).buffer,
      type: "public-key",
      response: {
        clientDataJSON: new Uint8Array([1]).buffer,
        authenticatorData: new Uint8Array([2]).buffer,
        signature: new Uint8Array([3]).buffer,
        userHandle: null,
      },
    }),
  );
  vi.stubGlobal("PublicKeyCredential", function PublicKeyCredential() {});
  Object.defineProperty(navigator, "credentials", { value: { create, get }, configurable: true });
  return { create, get };
}

afterEach(() => {
  vi.unstubAllGlobals();
  Reflect.deleteProperty(navigator, "credentials");
});

interface Server {
  methods?: unknown[];
  /** Where passkeys and the provider work: this page, unless said otherwise. */
  addresses?: string[];
  confirmWith?: string[];
  twoStep?: { enabled: boolean; since: number | null; recovery_codes_left: number };
}

/** The server: a change to how the account signs in takes a confirmation first, with the password "hunter22". */
function serve({
  methods = [PASSWORD],
  addresses = [window.location.origin],
  confirmWith = ["password"],
  twoStep = { enabled: false, since: null, recovery_codes_left: 0 },
}: Server = {}) {
  let list = methods;
  let confirmed = false;
  const change = <T,>(done: () => T) => (confirmed ? done() : apiError(403, "confirm", "confirm it's you first"));
  const set = (kind: string, next: object) => {
    list = list.map((method) => ((method as { kind: string }).kind === kind ? { ...(method as object), ...next } : method));
  };
  return mockApi({
    "GET /api/server": () => ({ name: "Living Room", version: "1.0.0", setup_required: false }),
    "GET /api/me/sign-in": () => ({ methods: list, public_addresses: addresses, confirm_with: confirmWith }),
    "GET /api/me/two-step": () => twoStep,
    "POST /api/me/confirm": (req) => {
      const body = req.body as { password?: string; code?: string; passkey?: unknown };
      if (body.password !== undefined && body.password !== "hunter22") return apiError(403, "forbidden", "the password is wrong");
      if (body.code !== undefined && body.code !== "123456") return apiError(401, "two_step", "that code didn't work");
      confirmed = true;
      return { confirmed_until: 0 };
    },
    "POST /api/auth/passkey/options": () => ({ challenge: "AQID", rpId: "pley.test", timeout: 300000 }),
    "POST /api/me/passkeys/options": () =>
      change(() => ({
        challenge: "AQID",
        rp: { id: "pley.test", name: "Living Room" },
        user: { id: "BAUG", name: "admin", displayName: "Admin" },
        pubKeyCredParams: [{ type: "public-key", alg: -7 }],
      })),
    "POST /api/me/passkeys": () => {
      const added = { ...LAPTOP, id: 2, name: "Phone", backed_up: false, last_used_at: null };
      set("passkey", { passkeys: [added] });
      return added;
    },
    "DELETE /api/me/passkeys/1": () =>
      change(() => {
        set("passkey", { passkeys: [] });
        return undefined;
      }),
    "POST /api/me/provider/link": () => change(() => ({ url: "https://id.example.com/authorize?state=link" })),
    "POST /api/me/provider/confirm": () => ({ url: "https://id.example.com/authorize?state=confirm" }),
    "DELETE /api/me/provider": () =>
      change(() => {
        set("provider", { link: null });
        return undefined;
      }),
    "POST /api/me/tailscale": () =>
      change(() => {
        set("tailscale", { link: { login_name: "sam@example.com", created_at: NOW, last_used_at: null, here: true } });
        return undefined;
      }),
    "DELETE /api/me/tailscale": () =>
      change(() => {
        set("tailscale", { link: null });
        return undefined;
      }),
  });
}

function renderCard(user: User = testUser, route = "/account/security") {
  return renderWithProviders(<SignInCard />, { user, route });
}

/** The card's row for one way to sign in, by its title. */
async function rowOf(title: string) {
  const row = (await screen.findByText(title)).closest("li");
  if (!row) throw new Error(`no row for ${title}`);
  return row;
}

async function confirmWithPassword(user: ReturnType<typeof userEvent.setup>) {
  const dialog = await screen.findByRole("dialog", { name: "Confirm it's you" });
  await user.type(within(dialog).getByLabelText("Your password"), "hunter22");
  await user.click(within(dialog).getByRole("button", { name: "Confirm" }));
}

describe("SignInCard", () => {
  it("lists only the ways the server has on, in its order, two-step sign-in after the password", async () => {
    serve();
    const first = renderCard();
    await rowOf("Password");
    expect(screen.getAllByRole("listitem").map((row) => row.querySelector(".font-medium")?.textContent)).toEqual([
      "Password",
      "Two-step sign-in",
    ]);
    expect(screen.queryByText("Passkeys")).not.toBeInTheDocument();
    expect(screen.queryByText("Tailscale")).not.toBeInTheDocument();
    first.unmount();

    // With every way on, and one this app doesn't know.
    serve({ methods: [PASSWORD, NO_PASSKEYS, { kind: "smoke-signal", name: "Smoke" }, NOT_LINKED, { kind: "tailscale", here: null, link: null }] });
    browser();
    renderCard();
    await rowOf("Passkeys");
    expect(screen.getAllByRole("listitem").map((row) => row.querySelector(".font-medium")?.textContent)).toEqual([
      "Password",
      "Two-step sign-in",
      "Passkeys",
      "Home ID",
      "Tailscale",
    ]);
  });

  it("is nothing for a managed profile, which doesn't sign in", () => {
    const requests = serve();
    renderCard({ ...testUser, managed: true, has_password: false });
    expect(screen.queryByRole("heading", { name: "Sign-in" })).not.toBeInTheDocument();
    expect(requests).toHaveLength(0);
  });

  it("adds a passkey once the person confirmed who they are", async () => {
    const user = userEvent.setup();
    const { create } = browser();
    const requests = serve({ methods: [PASSWORD, NO_PASSKEYS] });
    renderCard();

    expect(await rowOf("Passkeys")).toHaveTextContent("None");
    await user.click(screen.getByRole("button", { name: "Add a passkey" }));
    await confirmWithPassword(user);

    expect(await screen.findByText("Passkey added")).toBeInTheDocument();
    expect(await screen.findByText("Phone")).toBeInTheDocument();
    expect(await rowOf("Passkeys")).toHaveTextContent("1 passkey");
    expect(create).toHaveBeenCalledTimes(1);
    // The server names it, from the device that made it.
    expect(requests.find((r) => r.method === "POST" && r.path === "/api/me/passkeys")?.body).toEqual({
      challenge: "AQID",
      credential: { id: "Bw", rawId: "Bw", type: "public-key", response: { clientDataJSON: "AQ", attestationObject: "Ag" } },
    });
  });

  it("says where passkeys and the provider work, on a page that isn't there", async () => {
    browser();
    serve({ methods: [PASSWORD, { kind: "passkey", passkeys: [LAPTOP] }, NOT_LINKED], addresses: [ELSEWHERE] });
    renderCard();

    const passkeys = await rowOf("Passkeys");
    expect(passkeys).toHaveTextContent(`Open Pley at ${ELSEWHERE} to use passkeys.`);
    expect(within(passkeys).queryByRole("button", { name: "Add a passkey" })).not.toBeInTheDocument();
    // What the account has is still listed, and can go.
    expect(within(passkeys).getByRole("button", { name: "Remove Laptop" })).toBeInTheDocument();
    const provider = await rowOf("Home ID");
    expect(provider).toHaveTextContent(`Open Pley at ${ELSEWHERE} to link.`);
    expect(within(provider).queryByRole("button")).not.toBeInTheDocument();
  });

  it("says when this browser can't use passkeys", async () => {
    serve({ methods: [PASSWORD, NO_PASSKEYS] });
    renderCard();
    const passkeys = await rowOf("Passkeys");
    expect(passkeys).toHaveTextContent("This browser can't use passkeys.");
    expect(within(passkeys).queryByRole("button")).not.toBeInTheDocument();
  });

  it("removes a passkey after asking, then confirming who it is", async () => {
    const user = userEvent.setup();
    browser();
    const requests = serve({ methods: [PASSWORD, { kind: "passkey", passkeys: [LAPTOP] }] });
    renderCard();

    const passkeys = await rowOf("Passkeys");
    expect(passkeys).toHaveTextContent("1 passkey");
    expect(passkeys).toHaveTextContent("Synced");
    expect(passkeys).toHaveTextContent("last used 3 hours ago");
    await user.click(within(passkeys).getByRole("button", { name: "Remove Laptop" }));

    const asking = screen.getByRole("dialog", { name: "Remove Laptop?" });
    expect(asking).toHaveTextContent("You'll be signed out on your other devices and apps.");
    expect(requests.some((r) => r.method === "DELETE")).toBe(false);
    await user.click(within(asking).getByRole("button", { name: "Remove" }));
    await confirmWithPassword(user);

    expect(await screen.findByText("Passkey removed")).toBeInTheDocument();
    await waitFor(() => expect(screen.queryByText("Laptop")).not.toBeInTheDocument());
    expect(requests.filter((r) => r.method === "DELETE" && r.path === "/api/me/passkeys/1")).toHaveLength(2);
  });

  it("links the account at the provider's page once the person confirmed who they are", async () => {
    const assign = vi.fn();
    vi.stubGlobal("location", { ...window.location, assign });
    const user = userEvent.setup();
    serve({ methods: [PASSWORD, NOT_LINKED] });
    renderCard();

    const provider = await rowOf("Home ID");
    expect(provider).toHaveTextContent("Not linked");
    await user.click(within(provider).getByRole("button", { name: "Link Home ID" }));
    await confirmWithPassword(user);
    await waitFor(() => expect(assign).toHaveBeenCalledWith("https://id.example.com/authorize?state=link"));
  });

  it("shows whom the account is linked to at the provider, and unlinks it after asking", async () => {
    const user = userEvent.setup();
    const requests = serve({ methods: [PASSWORD, LINKED] });
    renderCard();

    const provider = await rowOf("Home ID");
    expect(provider).toHaveTextContent("sam@example.com · last used 2 hours ago");
    await user.click(within(provider).getByRole("button", { name: "Unlink Home ID" }));
    const asking = screen.getByRole("dialog", { name: "Unlink Home ID?" });
    expect(asking).toHaveTextContent("You'll be signed out on your other devices and apps.");
    await user.click(within(asking).getByRole("button", { name: "Unlink" }));
    await confirmWithPassword(user);

    expect(await screen.findByText("Unlinked")).toBeInTheDocument();
    await waitFor(() => expect(provider).toHaveTextContent("Not linked"));
    expect(requests.some((r) => r.method === "DELETE" && r.path === "/api/me/provider")).toBe(true);
  });

  it("says what came of the provider's page, once", async () => {
    serve({ methods: [PASSWORD, LINKED] });
    const first = renderCard(testUser, "/account/security?provider=linked");
    expect(await screen.findByText("Linked")).toBeInTheDocument();
    first.unmount();

    serve({ methods: [PASSWORD, NOT_LINKED] });
    renderCard(testUser, "/account/security?provider_error=linked_elsewhere");
    expect(await screen.findByRole("alert")).toHaveTextContent("That Home ID sign-in is linked to another account.");
  });

  it("asks for the account's code after it confirmed at the provider", async () => {
    const user = userEvent.setup();
    const requests = serve({ methods: [{ kind: "password", set: false }, LINKED], confirmWith: ["provider"] });
    renderCard({ ...testUser, has_password: false, two_step: true }, "/account/security?provider=second_step");

    const dialog = await screen.findByRole("dialog", { name: "Confirm it's you" });
    expect(await within(dialog).findByText("Now enter your code.")).toBeInTheDocument();
    expect(within(dialog).queryByLabelText("Your password")).not.toBeInTheDocument();
    expect(within(dialog).queryByRole("button", { name: "Confirm with Home ID" })).not.toBeInTheDocument();
    await user.type(within(dialog).getByLabelText("Code"), "123456");
    await user.click(within(dialog).getByRole("button", { name: "Confirm" }));
    expect(await screen.findByText("Confirmed")).toBeInTheDocument();
    expect(requests.find((r) => r.path === "/api/me/confirm")?.body).toEqual({ code: "123456" });
  });

  it("confirms with the password and a code when the account has two-step sign-in", async () => {
    const user = userEvent.setup();
    browser();
    const requests = serve({ methods: [PASSWORD, NO_PASSKEYS], twoStep: { enabled: true, since: NOW, recovery_codes_left: 8 } });
    renderCard({ ...testUser, two_step: true });

    await user.click(await screen.findByRole("button", { name: "Add a passkey" }));
    // Canceled, nothing is asked of the server, and the dialog comes back when asked again.
    await user.click(within(await screen.findByRole("dialog", { name: "Confirm it's you" })).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(requests.some((r) => r.path === "/api/me/confirm")).toBe(false);

    await user.click(screen.getByRole("button", { name: "Add a passkey" }));
    const dialog = await screen.findByRole("dialog", { name: "Confirm it's you" });
    const confirm = within(dialog).getByRole("button", { name: "Confirm" });
    await user.type(within(dialog).getByLabelText("Your password"), "hunter22");
    expect(confirm).toBeDisabled();
    await user.type(within(dialog).getByLabelText("Code"), "999999");
    await user.click(confirm);
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Wrong code. Try again.");
    await user.clear(within(dialog).getByLabelText("Code"));
    await user.type(within(dialog).getByLabelText("Code"), "123456");
    await user.click(confirm);
    expect(await screen.findByText("Passkey added")).toBeInTheDocument();
    expect(requests.filter((r) => r.path === "/api/me/confirm").at(-1)?.body).toEqual({ password: "hunter22", code: "123456" });
  });

  it("confirms an account without a password with one of its passkeys, or at the provider", async () => {
    const assign = vi.fn();
    vi.stubGlobal("location", { ...window.location, assign });
    const user = userEvent.setup();
    const { get } = browser();
    const requests = serve({
      methods: [{ kind: "password", set: false }, { kind: "passkey", passkeys: [LAPTOP] }, LINKED],
      confirmWith: ["passkey", "provider"],
    });
    renderCard({ ...testUser, has_password: false, passkeys: true });

    expect(await rowOf("Password")).toHaveTextContent("No password. An administrator can set one.");
    await user.click(await screen.findByRole("button", { name: "Unlink Home ID" }));
    await user.click(within(screen.getByRole("dialog", { name: "Unlink Home ID?" })).getByRole("button", { name: "Unlink" }));
    const dialog = await screen.findByRole("dialog", { name: "Confirm it's you" });
    expect(within(dialog).queryByLabelText("Your password")).not.toBeInTheDocument();
    expect(await within(dialog).findByRole("button", { name: "Confirm with Home ID" })).toBeInTheDocument();
    expect(within(dialog).getByRole("button", { name: "Cancel" })).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Use a passkey" }));

    expect(await screen.findByText("Unlinked")).toBeInTheDocument();
    expect(get).toHaveBeenCalledTimes(1);
    expect(requests.find((r) => r.path === "/api/me/confirm")?.body).toMatchObject({ passkey: { challenge: "AQID" } });
    expect(assign).not.toHaveBeenCalled();
  });

  it("goes to the provider to confirm, and says so when the account has no way to here", async () => {
    const assign = vi.fn();
    vi.stubGlobal("location", { ...window.location, assign });
    const user = userEvent.setup();
    serve({ methods: [{ kind: "password", set: false }, LINKED, { kind: "tailscale", here: "sam@example.com", link: null }], confirmWith: ["provider"] });
    const first = renderCard({ ...testUser, has_password: false });
    await user.click(within(await rowOf("Tailscale")).getByRole("button", { name: "Link Tailscale" }));
    await user.click(await screen.findByRole("button", { name: "Confirm with Home ID" }));
    await waitFor(() => expect(assign).toHaveBeenCalledWith("https://id.example.com/authorize?state=confirm"));
    first.unmount();

    // The provider works only at the server's public addresses: the dialog says where.
    serve({
      methods: [{ kind: "password", set: false }, LINKED, { kind: "tailscale", here: "sam@example.com", link: null }],
      confirmWith: ["provider"],
      addresses: [ELSEWHERE],
    });
    const second = renderCard({ ...testUser, has_password: false });
    await user.click(within(await rowOf("Tailscale")).getByRole("button", { name: "Link Tailscale" }));
    expect(await screen.findByText(`Open Pley at ${ELSEWHERE} to confirm.`)).toBeInTheDocument();
    second.unmount();

    serve({ methods: [{ kind: "password", set: false }, { kind: "tailscale", here: "sam@example.com", link: null }], confirmWith: [] });
    renderCard({ ...testUser, has_password: false });
    await user.click(within(await rowOf("Tailscale")).getByRole("button", { name: "Link Tailscale" }));
    expect(await screen.findByText("Ask an administrator for a password.")).toBeInTheDocument();
  });

  it("links this device's person on the tailnet, and says where to link from elsewhere", async () => {
    const user = userEvent.setup();
    const requests = serve({ methods: [PASSWORD, { kind: "tailscale", here: "sam@example.com", link: null }] });
    const first = renderCard();
    const tailscale = await rowOf("Tailscale");
    expect(tailscale).toHaveTextContent("This device: sam@example.com");
    await user.click(within(tailscale).getByRole("button", { name: "Link Tailscale" }));
    await confirmWithPassword(user);
    expect(await screen.findByText("Linked")).toBeInTheDocument();
    await waitFor(() => expect(tailscale).toHaveTextContent("sam@example.com · this device"));
    expect(requests.filter((r) => r.method === "POST" && r.path === "/api/me/tailscale")).toHaveLength(2);
    first.unmount();

    serve({ methods: [PASSWORD, { kind: "tailscale", here: null, link: null }] });
    renderCard();
    const elsewhere = await rowOf("Tailscale");
    expect(elsewhere).toHaveTextContent("Open Pley at its tailnet address to link.");
    expect(within(elsewhere).queryByRole("button")).not.toBeInTheDocument();
  });

  it("unlinks Tailscale only once confirmed, never by being on the linked device alone", async () => {
    const user = userEvent.setup();
    const requests = serve({
      methods: [PASSWORD, { kind: "tailscale", here: "sam@example.com", link: { login_name: "sam@example.com", created_at: NOW, last_used_at: null, here: true } }],
    });
    renderCard();
    await user.click(within(await rowOf("Tailscale")).getByRole("button", { name: "Unlink Tailscale" }));
    await user.click(within(screen.getByRole("dialog", { name: "Unlink Tailscale?" })).getByRole("button", { name: "Unlink" }));
    expect(await screen.findByRole("dialog", { name: "Confirm it's you" })).toBeInTheDocument();
    expect(requests.filter((r) => r.method === "DELETE")).toHaveLength(1);
    expect(await rowOf("Tailscale")).toHaveTextContent("sam@example.com · this device");
  });

  it("says where two-step sign-in stands, and opens it", async () => {
    const user = userEvent.setup();
    serve();
    const first = renderCard();
    const off = await rowOf("Two-step sign-in");
    await waitFor(() => expect(off).toHaveTextContent("Off"));
    await user.click(within(off).getByRole("button", { name: "Set up two-step sign-in" }));
    // Straight to setting it up.
    expect(within(screen.getByRole("dialog", { name: "Two-step sign-in" })).getByLabelText("Your password")).toBeInTheDocument();
    first.unmount();

    serve({ twoStep: { enabled: true, since: NOW - 24 * HOURS, recovery_codes_left: 8 } });
    renderCard({ ...testUser, two_step: true });
    const on = await rowOf("Two-step sign-in");
    await waitFor(() => expect(on).toHaveTextContent("On · 8 recovery codes left"));
    await user.click(within(on).getByRole("button", { name: "Manage two-step sign-in" }));
    expect(await within(screen.getByRole("dialog", { name: "Two-step sign-in" })).findByRole("button", { name: "New recovery codes" })).toBeInTheDocument();
  });

  it("says why a change didn't work, by the way's name", async () => {
    const user = userEvent.setup();
    mockApi({
      "GET /api/server": () => ({ name: "Living Room", version: "1.0.0", setup_required: false }),
      "GET /api/me/sign-in": () => ({
        methods: [PASSWORD, { kind: "tailscale", here: "sam@example.com", link: null }],
        public_addresses: [],
        confirm_with: ["password"],
      }),
      "GET /api/me/two-step": () => ({ enabled: false, since: null, recovery_codes_left: 0 }),
      "POST /api/me/tailscale": () => apiError(409, "linked_elsewhere", "that person is linked to another account"),
    });
    renderCard();
    await user.click(within(await rowOf("Tailscale")).getByRole("button", { name: "Link Tailscale" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("That Tailscale sign-in is linked to another account.");
  });
});
