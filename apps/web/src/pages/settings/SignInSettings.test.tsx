import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { MethodStatus, ProviderSetup } from "@/api/signIn";
import type { Settings } from "@/api/types";
import { apiError, mockApi, renderWithProviders, testQueryClient, testUser } from "@/test/render";
import { SignInSettings } from "./SignInSettings";

/** What the page edits, as a new server has it. */
const SETTINGS: Partial<Settings> = {
  passkey_sign_in: false,
  provider_sign_in: false,
  tailscale_sign_in: false,
  public_addresses: [],
  require_two_step: false,
  third_party_apps: false,
};

/** This page's address: one a browser allows passkeys at. */
const HERE = window.location.origin;
const ELSEWHERE = "https://media.example.com";
const HOME_ID: ProviderSetup = { name: "Home ID", issuer: "https://id.example.com", client_id: "pley", client_secret_set: true };

interface Server {
  settings?: Partial<Settings>;
  provider?: ProviderSetup | null;
  /** Accounts linked to the provider. */
  linked?: number;
  tailscale?: Partial<Extract<MethodStatus, { kind: "tailscale" }>>;
  system?: object;
  users?: object[];
}

function serve({ settings = {}, provider = null, linked = 0, tailscale = {}, system = {}, users = [] }: Server = {}) {
  let saved: Partial<Settings> = { ...SETTINGS, ...settings };
  let setup = provider;
  return mockApi({
    "GET /api/settings": () => saved,
    "PUT /api/settings": (req) => {
      saved = { ...saved, ...(req.body as Partial<Settings>) };
      return saved;
    },
    "GET /api/system": () => system,
    "GET /api/users": () => users,
    "GET /api/sign-in": () => status(),
    "PUT /api/sign-in-provider": (req) => {
      const { name, issuer, client_id, client_secret } = req.body as { name: string; issuer: string; client_id: string; client_secret?: string };
      if (issuer.includes("nowhere")) return apiError(400, "bad_request", "the issuer doesn't answer");
      setup = { name, issuer, client_id, client_secret_set: client_secret === undefined ? !!setup?.client_secret_set : client_secret !== "" };
      return status();
    },
    "DELETE /api/sign-in-provider": () => {
      setup = null;
      saved = { ...saved, provider_sign_in: false };
      return undefined;
    },
  });

  function status() {
    const addresses = saved.public_addresses ?? [];
    return {
      public_addresses: addresses,
      methods: [
        { kind: "password" },
        { kind: "passkey", on: !!saved.passkey_sign_in },
        // A way this app doesn't know is left out.
        { kind: "smoke-signal", on: true },
        {
          kind: "provider",
          on: !!saved.provider_sign_in,
          provider: setup,
          linked: setup ? linked : 0,
          redirect_uris: addresses.map((address) => `${address}/api/auth/provider/callback`),
        },
        { kind: "tailscale", on: !!saved.tailscale_sign_in, socket: null, reachable: false, name: null, addresses: [], linked: 0, ...tailscale },
      ],
    };
  }
}

/** The page's row for a setting, by its label. */
function rowOf(label: string) {
  const row = screen.getByRole("switch", { name: label }).closest("div.grid");
  if (!(row instanceof HTMLElement)) throw new Error(`no row for ${label}`);
  return row;
}

describe("SignInSettings", () => {
  it("lists the ways to sign in, each with its switch, the password always on", async () => {
    serve();
    renderWithProviders(<SignInSettings />);

    expect(await screen.findByRole("heading", { name: "Ways to sign in" })).toBeInTheDocument();
    const password = screen.getByRole("switch", { name: "Password" });
    expect(password).toBeChecked();
    expect(password).toBeDisabled();
    expect(screen.getByText("Always on.")).toBeInTheDocument();
    for (const name of ["Passkeys", "Tailscale"]) expect(screen.getByRole("switch", { name })).not.toBeChecked();
    expect(await screen.findByRole("switch", { name: "Single sign-on" })).not.toBeChecked();
    expect(screen.getByText("Fingerprint, face or device PIN.")).toBeInTheDocument();
    expect(screen.getByText("An OpenID Connect provider.")).toBeInTheDocument();
    expect(screen.getByText("From people's own tailnet devices. Not for administrators.")).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Two-step sign-in" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Apps" })).toBeInTheDocument();
  });

  it("leaves out the ways a server from before them doesn't have", async () => {
    mockApi({ "GET /api/settings": () => ({ require_two_step: false, third_party_apps: false }), "GET /api/system": () => ({}), "GET /api/users": () => [] });
    renderWithProviders(<SignInSettings />);
    expect(await screen.findByRole("switch", { name: "Password" })).toBeInTheDocument();
    for (const name of ["Passkeys", "Single sign-on", "Tailscale"]) expect(screen.queryByRole("switch", { name })).not.toBeInTheDocument();
  });

  it("turns passkeys on with this page's address, saved together", async () => {
    const user = userEvent.setup();
    const requests = serve();
    renderWithProviders(<SignInSettings />);

    const passkeys = await screen.findByRole("switch", { name: "Passkeys" });
    expect(rowOf("Passkeys")).toHaveTextContent("Needs a public address.");
    await user.click(passkeys);
    await user.click(within(rowOf("Passkeys")).getByRole("button", { name: `Add ${HERE}` }));
    expect(rowOf("Passkeys")).toHaveTextContent(`Works at ${HERE}.`);
    // Nothing is saved until the page is.
    expect(requests.some((r) => r.method === "PUT")).toBe(false);
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByText("Settings saved")).toBeInTheDocument();
    expect(requests.find((r) => r.method === "PUT")?.body).toEqual({ passkey_sign_in: true, public_addresses: [HERE] });
  });

  it("says when this page isn't at a public address, where passkeys and single sign-on aren't offered", async () => {
    const user = userEvent.setup();
    serve({ settings: { public_addresses: [ELSEWHERE] } });
    renderWithProviders(<SignInSettings />);

    const passkeys = await screen.findByRole("switch", { name: "Passkeys" });
    expect(rowOf("Passkeys")).toHaveTextContent(`Works at ${ELSEWHERE}.`);
    // Nothing to say while neither is on.
    expect(screen.queryByText(/aren't offered here/)).not.toBeInTheDocument();
    await user.click(passkeys);
    expect(screen.getByText(`You're at ${HERE}. Passkeys and single sign-on aren't offered here.`, { exact: false })).toBeInTheDocument();
  });

  it("sends an address it can't add itself to Network", async () => {
    serve();
    const location = window.location;
    Object.defineProperty(window, "location", { value: { ...location, origin: "http://192.168.1.20:7539" }, configurable: true });
    try {
      renderWithProviders(<SignInSettings />);
      await screen.findByRole("switch", { name: "Passkeys" });
      expect(within(rowOf("Passkeys")).getByRole("link", { name: "Add one in Network" })).toHaveAttribute("href", "/settings/network");
      expect(screen.queryByRole("button", { name: /^Add http/ })).not.toBeInTheDocument();
    } finally {
      Object.defineProperty(window, "location", { value: location, configurable: true });
    }
  });

  it("sets the provider up in its own dialog, then turns it on", async () => {
    const user = userEvent.setup();
    const requests = serve({ settings: { public_addresses: [HERE] } });
    renderWithProviders(<SignInSettings />);

    // Nothing to turn on until one is set up.
    expect(await screen.findByRole("switch", { name: "Single sign-on" })).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Set up single sign-on" }));
    const dialog = screen.getByRole("dialog", { name: "Single sign-on" });
    expect(within(dialog).getByText(`${HERE}/api/auth/provider/callback`)).toBeInTheDocument();
    expect(within(dialog).getByText("Empty for a public client.")).toBeInTheDocument();
    const save = within(dialog).getByRole("button", { name: "Save" });
    expect(save).toBeDisabled();
    expect(within(dialog).queryByRole("button", { name: "Remove" })).not.toBeInTheDocument();

    await user.type(within(dialog).getByLabelText("Name"), "Home ID");
    await user.type(within(dialog).getByLabelText("Issuer"), "http://nowhere.example.com");
    expect(within(dialog).getByText(/Plain HTTP: anyone on the network can pose as the provider/)).toBeInTheDocument();
    await user.type(within(dialog).getByLabelText("Client ID"), "pley");
    await user.click(save);
    // What the server says of the issuer stays in the dialog.
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("The issuer doesn't answer");

    await user.clear(within(dialog).getByLabelText("Issuer"));
    await user.type(within(dialog).getByLabelText("Issuer"), " https://id.example.com ");
    await user.click(save);
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(requests.filter((r) => r.method === "PUT" && r.path === "/api/sign-in-provider").at(-1)?.body).toEqual({
      name: "Home ID",
      issuer: "https://id.example.com",
      client_id: "pley",
      client_secret: "",
    });

    // Set up, it is called by its name, and the switch works.
    const toggle = await screen.findByRole("switch", { name: "Home ID" });
    expect(toggle).toBeEnabled();
    expect(screen.getByRole("button", { name: "Edit Home ID" })).toBeInTheDocument();
    await user.click(toggle);
    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(requests.filter((r) => r.path === "/api/settings" && r.method === "PUT").at(-1)?.body).toEqual({ provider_sign_in: true }));
  });

  it("edits the provider keeping its secret, and removes it after asking", async () => {
    const user = userEvent.setup();
    const requests = serve({ settings: { public_addresses: [HERE], provider_sign_in: true }, provider: HOME_ID, linked: 2 });
    renderWithProviders(<SignInSettings />);

    expect(await screen.findByRole("switch", { name: "Home ID" })).toBeChecked();
    expect(within(rowOf("Home ID")).getByRole("link", { name: "2 accounts linked." })).toHaveAttribute("href", "/settings/users");
    await user.click(screen.getByRole("button", { name: "Edit Home ID" }));
    const dialog = screen.getByRole("dialog", { name: "Home ID" });
    expect(within(dialog).getByLabelText("Issuer")).toHaveValue("https://id.example.com");
    expect(within(dialog).getByLabelText("Client secret")).toHaveValue("");
    expect(within(dialog).getByText("Empty keeps the saved one.")).toBeInTheDocument();
    // What to register at the provider, with a button that copies it.
    await user.click(within(dialog).getByRole("button", { name: "Copy" }));
    expect(await screen.findByText("Copied")).toBeInTheDocument();
    expect(await navigator.clipboard.readText()).toBe(`${HERE}/api/auth/provider/callback`);

    await user.clear(within(dialog).getByLabelText("Name"));
    await user.type(within(dialog).getByLabelText("Name"), "House ID");
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    // No secret sent: the one saved stays.
    expect(requests.find((r) => r.method === "PUT" && r.path === "/api/sign-in-provider")?.body).toEqual({
      name: "House ID",
      issuer: "https://id.example.com",
      client_id: "pley",
    });

    await user.click(await screen.findByRole("button", { name: "Edit House ID" }));
    await user.click(within(screen.getByRole("dialog", { name: "House ID" })).getByRole("button", { name: "Remove" }));
    const asking = screen.getByRole("dialog", { name: "Remove House ID?" });
    expect(asking).toHaveTextContent("Linked accounts are unlinked and signed out.");
    expect(requests.some((r) => r.method === "DELETE")).toBe(false);
    await user.click(within(asking).getByRole("button", { name: "Remove" }));
    expect(await screen.findByText("Single sign-on removed")).toBeInTheDocument();
    // Off again, with nothing to turn on.
    const toggle = await screen.findByRole("switch", { name: "Single sign-on" });
    await waitFor(() => expect(toggle).not.toBeChecked());
    expect(toggle).toBeDisabled();
  });

  it("says a provider that is set up needs a public address", async () => {
    serve({ provider: HOME_ID });
    renderWithProviders(<SignInSettings />);
    await screen.findByRole("switch", { name: "Home ID" });
    expect(rowOf("Home ID")).toHaveTextContent("Needs a public address.");
  });

  it("turns Tailscale sign-in on, saying where people sign in or that tailscaled doesn't answer", async () => {
    const user = userEvent.setup();
    const requests = serve({
      tailscale: { socket: "/var/run/tailscale/tailscaled.sock", reachable: true, name: "media.tail1234.ts.net", addresses: ["100.101.0.1"], linked: 2 },
    });
    const first = renderWithProviders(<SignInSettings />);
    expect(await screen.findByText("At media.tail1234.ts.net.", { exact: false })).toBeInTheDocument();
    expect(within(rowOf("Tailscale")).getByRole("link", { name: "2 accounts linked." })).toBeInTheDocument();
    await user.click(screen.getByRole("switch", { name: "Tailscale" }));
    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(requests.find((r) => r.method === "PUT")?.body).toEqual({ tailscale_sign_in: true }));
    first.unmount();

    serve({ tailscale: { socket: "/var/run/tailscale/tailscaled.sock" } });
    const second = renderWithProviders(<SignInSettings />);
    expect(await screen.findByText("Can't reach tailscaled at /var/run/tailscale/tailscaled.sock.")).toBeInTheDocument();
    second.unmount();

    serve();
    renderWithProviders(<SignInSettings />);
    expect(await screen.findByText("Tailscale isn't available on this system.")).toBeInTheDocument();
  });

  it("requires two-step sign-in only from an administrator who uses it", async () => {
    serve();
    renderWithProviders(<SignInSettings />, { user: { ...testUser, two_step: false } });
    expect(await screen.findByRole("switch", { name: "Require two-step sign-in" })).toBeDisabled();
    expect(screen.getByText("Everyone sets it up at their next sign-in.")).toBeInTheDocument();
    expect(screen.getByText(/Turn it on for your own account first/)).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Account" })).toHaveAttribute("href", "/account/security");
  });

  it("says who gets signed out, requires two-step sign-in, and has the server's status read again", async () => {
    const user = userEvent.setup();
    const requests = serve({
      users: [
        { ...testUser, two_step: true },
        { ...testUser, id: 2, name: "Bob" },
        // Signs in through a link alone: one factor, as a password is.
        { ...testUser, id: 3, name: "Cy", has_password: false, links: [{ kind: "provider", name: "Home ID" }] },
        { ...testUser, id: 4, name: "Kid", managed: true, has_password: false },
        { ...testUser, id: 5, name: "Old", disabled: true },
        // A passkey is two steps by itself.
        { ...testUser, id: 6, name: "Pat", passkeys: true },
      ],
    });
    const client = testQueryClient();
    // What the sign-in pages and the account page read before.
    client.setQueryData(["server"], { name: "Den", version: "1.0.0", setup_required: false, two_step_required: false });
    renderWithProviders(<SignInSettings />, { user: { ...testUser, two_step: true }, client });

    const toggle = await screen.findByRole("switch", { name: "Require two-step sign-in" });
    expect(toggle).toBeEnabled();
    expect(toggle).not.toBeChecked();
    await user.click(toggle);
    expect(await screen.findByText("Saving signs out 2 people who haven't set it up.")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByText("Settings saved")).toBeInTheDocument();
    await waitFor(() => expect(requests.find((r) => r.method === "PUT")?.body).toEqual({ require_two_step: true }));
    await waitFor(() => expect(client.getQueryState(["server"])?.isInvalidated).toBe(true));
    expect(screen.queryByText(/Saving signs out/)).not.toBeInTheDocument();
  });

  it("says when the server can't read its key, with two-step sign-in required", async () => {
    serve({ settings: { require_two_step: true }, system: { secret_key_ok: false } });
    renderWithProviders(<SignInSettings />, { user: { ...testUser, two_step: false } });
    const toggle = await screen.findByRole("switch", { name: "Require two-step sign-in" });
    expect(toggle).toBeChecked();
    // On, it can always go off.
    expect(toggle).toBeEnabled();
    expect(await screen.findByText(/can't read its secret.key, so codes can't be set up or checked/)).toBeInTheDocument();
  });

  it("lets apps by other publishers sign in", async () => {
    const user = userEvent.setup();
    const requests = serve();
    renderWithProviders(<SignInSettings />);
    const toggle = await screen.findByRole("switch", { name: "Apps by other publishers" });
    expect(toggle).not.toBeChecked();
    expect(screen.getByText("Pley's own apps always can. Turning this off signs the others out.")).toBeInTheDocument();

    await user.click(toggle);
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByText("Settings saved")).toBeInTheDocument();
    await waitFor(() => expect(requests.find((r) => r.method === "PUT")?.body).toEqual({ third_party_apps: true }));
    expect(screen.getByRole("switch", { name: "Apps by other publishers" })).toBeChecked();
  });

  it("lists apps again once turning other publishers off signed them out", async () => {
    const user = userEvent.setup();
    serve({ settings: { third_party_apps: true } });
    const client = testQueryClient();
    // What the account page and the users dialog showed before.
    client.setQueryData(["me", "apps"], []);
    client.setQueryData(["users", 2, "apps"], []);
    renderWithProviders(<SignInSettings />, { client });

    await user.click(await screen.findByRole("switch", { name: "Apps by other publishers" }));
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByText("Settings saved")).toBeInTheDocument();
    await waitFor(() => expect(client.getQueryState(["me", "apps"])?.isInvalidated).toBe(true));
    expect(client.getQueryState(["users", 2, "apps"])?.isInvalidated).toBe(true);
  });

  it("keeps apps by other publishers off when the server doesn't say", async () => {
    mockApi({ "GET /api/settings": () => ({ require_two_step: false }), "GET /api/system": () => ({}), "GET /api/users": () => [] });
    renderWithProviders(<SignInSettings />);
    expect(await screen.findByRole("switch", { name: "Apps by other publishers" })).not.toBeChecked();
    expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
  });
});
