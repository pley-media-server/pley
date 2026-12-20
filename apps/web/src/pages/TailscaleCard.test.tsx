import { Route, Routes } from "react-router";
import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { MyTailscale } from "@/api/tailscale";
import { apiError, mockApi, renderWithProviders, testUser } from "@/test/render";
import { TailscaleCard } from "./TailscaleCard";

const LINK = { login_name: "sam@example.com", created_at: 1_700_000_000, last_used_at: null, here: true };

/** The server: changes take a confirmation, with the password "hunter22" or from the linked device. */
function serve(initial: Partial<MyTailscale> = {}) {
  let mine: MyTailscale = { enabled: true, here: "sam@example.com", link: null, ...initial };
  let confirmed = false;
  return mockApi({
    "GET /api/me/tailscale": () => mine,
    "POST /api/me/confirm": (req) => {
      if ((req.body as { password?: string }).password !== "hunter22") return apiError(403, "forbidden", "the password is wrong");
      confirmed = true;
      return { confirmed_until: 0 };
    },
    "POST /api/me/tailscale/confirm": () => {
      confirmed = true;
      return undefined;
    },
    "POST /api/me/tailscale": () => {
      if (!confirmed) return apiError(403, "confirm", "confirm it's you first");
      mine = { ...mine, link: LINK };
      return undefined;
    },
    "DELETE /api/me/tailscale": () => {
      if (!confirmed) return apiError(403, "confirm", "confirm it's you first");
      mine = { ...mine, link: null };
      return undefined;
    },
  });
}

function renderCard(user = testUser) {
  return renderWithProviders(
    <Routes>
      <Route path="/account" element={<TailscaleCard />} />
    </Routes>,
    { route: "/account", user },
  );
}

describe("TailscaleCard", () => {
  it("links the account to the person this device is, once confirmed", async () => {
    const user = userEvent.setup();
    serve();
    renderCard();

    expect(await screen.findByText(/sign in as sam@example.com from your own devices/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Link" }));
    const dialog = await screen.findByRole("dialog", { name: "Confirm it's you" });
    await user.type(within(dialog).getByLabelText("Your password"), "hunter22");
    await user.click(within(dialog).getByRole("button", { name: "Confirm" }));
    expect(await screen.findByText("Linked to sam@example.com on Tailscale.")).toBeInTheDocument();
  });

  it("says where to link from on another device", async () => {
    serve({ here: null });
    renderCard();
    expect(await screen.findByText(/open Pley at the server's tailnet address/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Link" })).not.toBeInTheDocument();
  });

  it("confirms from the linked device and unlinks", async () => {
    const user = userEvent.setup();
    serve({ link: LINK });
    renderCard({ ...testUser, has_password: false, tailscale: true });

    await user.click(await screen.findByRole("button", { name: "Unlink" }));
    await user.click(within(await screen.findByRole("dialog", { name: "Unlink Tailscale?" })).getByRole("button", { name: "Unlink" }));
    const confirm = await screen.findByRole("dialog", { name: "Confirm it's you" });
    expect(within(confirm).getByText(/confirm it's you another way you sign in/)).toBeInTheDocument();
    await user.click(within(confirm).getByRole("button", { name: "Confirm with Tailscale" }));
    expect(await screen.findByText("Unlinked. You're signed out on your other devices and apps.")).toBeInTheDocument();
  });

  it("isn't there while Tailscale sign-in is off, for an account never linked", async () => {
    const requests = serve({ enabled: false, here: null });
    renderCard();
    await vi.waitFor(() => expect(requests.some((r) => r.path === "/api/me/tailscale")).toBe(true));
    expect(screen.queryByText("Tailscale")).not.toBeInTheDocument();
  });
});
