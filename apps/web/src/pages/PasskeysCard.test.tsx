import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Passkey } from "@/api/passkeys";
import { apiError, mockApi, renderWithProviders, testUser } from "@/test/render";
import { PasskeysCard } from "./PasskeysCard";

const LAPTOP: Passkey = { id: 1, name: "Laptop", rp_id: "pley.test", backed_up: true, created_at: 1_700_000_000, last_used_at: null };

/** A browser that makes a passkey when asked. */
function browser() {
  const create = vi.fn(() =>
    Promise.resolve({
      rawId: new Uint8Array([7]).buffer,
      type: "public-key",
      response: { clientDataJSON: new Uint8Array([1]).buffer, attestationObject: new Uint8Array([2]).buffer },
    }),
  );
  vi.stubGlobal("PublicKeyCredential", function PublicKeyCredential() {});
  Object.defineProperty(navigator, "credentials", { value: { create, get: vi.fn() }, configurable: true });
  return create;
}

afterEach(() => {
  vi.unstubAllGlobals();
  Reflect.deleteProperty(navigator, "credentials");
});

/** The server: changes take a confirmation, with the password "hunter22". */
function serve(initial: Passkey[] = []) {
  let passkeys = initial;
  let confirmed = false;
  return mockApi({
    "GET /api/me/passkeys": () => ({ passkeys }),
    "POST /api/me/confirm": (req) => {
      if ((req.body as { password?: string }).password !== "hunter22") return apiError(403, "forbidden", "the password is wrong");
      confirmed = true;
      return { confirmed_until: 0 };
    },
    "POST /api/me/passkeys/options": () =>
      confirmed
        ? {
            challenge: "AQID",
            rp: { id: "pley.test", name: "Living Room" },
            user: { id: "BAUG", name: "admin", displayName: "Admin" },
            pubKeyCredParams: [{ type: "public-key", alg: -7 }],
          }
        : apiError(403, "confirm", "confirm it's you first"),
    "POST /api/me/passkeys": (req) => {
      const added = { ...LAPTOP, id: 2, name: (req.body as { name: string }).name };
      passkeys = [...passkeys, added];
      return added;
    },
    "DELETE /api/me/passkeys/1": () => {
      if (!confirmed) return apiError(403, "confirm", "confirm it's you first");
      passkeys = passkeys.filter((p) => p.id !== 1);
      return undefined;
    },
  });
}

describe("PasskeysCard", () => {
  it("adds a passkey once the person confirmed who they are", async () => {
    const user = userEvent.setup();
    const create = browser();
    const requests = serve();
    renderWithProviders(<PasskeysCard />);

    await user.type(await screen.findByLabelText("Name"), "Phone");
    await user.click(screen.getByRole("button", { name: "Add a passkey" }));
    const dialog = await screen.findByRole("dialog", { name: "Confirm it's you" });
    await user.type(within(dialog).getByLabelText("Your password"), "hunter22");
    await user.click(within(dialog).getByRole("button", { name: "Confirm" }));

    expect(await screen.findByText("Phone")).toBeInTheDocument();
    expect(create).toHaveBeenCalledTimes(1);
    expect(requests.find((r) => r.method === "POST" && r.path === "/api/me/passkeys")?.body).toMatchObject({
      name: "Phone",
      challenge: "AQID",
      credential: { id: "Bw", response: { attestationObject: "Ag" } },
    });
  });

  it("says when each passkey was last used", async () => {
    browser();
    serve([{ ...LAPTOP, last_used_at: Math.floor(Date.now() / 1000) - 3 * 3600 }]);
    renderWithProviders(<PasskeysCard />);
    expect(await screen.findByText(/^pley\.test · last used .*3/)).toBeInTheDocument();
    expect(screen.queryByText(/\{\{when\}\}/)).not.toBeInTheDocument();
  });

  it("removes one after asking, then confirming who it is", async () => {
    const user = userEvent.setup();
    browser();
    serve([LAPTOP]);
    renderWithProviders(<PasskeysCard />, { user: { ...testUser, passkeys: true } });

    expect(await screen.findByText("Synced")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Remove Laptop" }));
    const ask = await screen.findByRole("dialog", { name: "Remove this passkey?" });
    await user.click(within(ask).getByRole("button", { name: "Remove" }));
    const confirm = await screen.findByRole("dialog", { name: "Confirm it's you" });
    expect(within(confirm).getByRole("button", { name: "Use a passkey instead" })).toBeInTheDocument();
    await user.type(within(confirm).getByLabelText("Your password"), "hunter22");
    await user.click(within(confirm).getByRole("button", { name: "Confirm" }));
    expect(await screen.findByText("Passkey removed. You're signed out on your other devices and apps.")).toBeInTheDocument();
  });

  it("says when this browser can't use passkeys", async () => {
    serve();
    renderWithProviders(<PasskeysCard />);
    expect(await screen.findByText("This browser can't use passkeys.")).toBeInTheDocument();
  });
});
