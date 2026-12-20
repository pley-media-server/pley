import { Route, Routes } from "react-router";
import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { MyProvider } from "@/api/provider";
import { apiError, mockApi, renderWithProviders, testUser } from "@/test/render";
import { ProviderCard } from "./ProviderCard";

const LINK = { shown_as: "sam@id.example.com", created_at: 1_700_000_000, last_used_at: null };

/** The server: changes take a confirmation, with the password "hunter22". */
function serve(initial: MyProvider["link"] = null) {
  let link = initial;
  let confirmed = false;
  return mockApi({
    "GET /api/me/provider": () => ({ provider: { name: "Home ID" }, link }),
    "POST /api/me/confirm": (req) => {
      if ((req.body as { password?: string }).password !== "hunter22") return apiError(403, "forbidden", "the password is wrong");
      confirmed = true;
      return { confirmed_until: 0 };
    },
    "POST /api/me/provider/link": () =>
      confirmed ? { url: "https://id.example.com/authorize?state=s" } : apiError(403, "confirm", "confirm it's you first"),
    "POST /api/me/provider/confirm": () => ({ url: "https://id.example.com/authorize?state=c" }),
    "DELETE /api/me/provider": () => {
      if (!confirmed) return apiError(403, "confirm", "confirm it's you first");
      link = null;
      return undefined;
    },
  });
}

function renderCard(route = "/account", user = testUser) {
  return renderWithProviders(
    <Routes>
      <Route path="/account" element={<ProviderCard />} />
    </Routes>,
    { route, user },
  );
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("ProviderCard", () => {
  it("links the account at the provider's page once the person confirmed who they are", async () => {
    const assign = vi.fn();
    vi.stubGlobal("location", { ...window.location, assign });
    const user = userEvent.setup();
    serve();
    renderCard();

    expect(await screen.findByText("Link your account to sign in with Home ID.")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Link" }));
    const dialog = await screen.findByRole("dialog", { name: "Confirm it's you" });
    await user.type(within(dialog).getByLabelText("Your password"), "hunter22");
    await user.click(within(dialog).getByRole("button", { name: "Confirm" }));
    await vi.waitFor(() => expect(assign).toHaveBeenCalledWith("https://id.example.com/authorize?state=s"));
  });

  it("shows whom the account is linked to, and unlinks it", async () => {
    const user = userEvent.setup();
    serve(LINK);
    renderCard("/account", { ...testUser, provider: true });

    expect(await screen.findByText("Linked to sam@id.example.com at Home ID.")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Unlink" }));
    const ask = await screen.findByRole("dialog", { name: "Unlink Home ID?" });
    await user.click(within(ask).getByRole("button", { name: "Unlink" }));
    const confirm = await screen.findByRole("dialog", { name: "Confirm it's you" });
    // Signing in again at the provider confirms too.
    expect(within(confirm).getByRole("button", { name: "Confirm with Home ID" })).toBeInTheDocument();
    await user.type(within(confirm).getByLabelText("Your password"), "hunter22");
    await user.click(within(confirm).getByRole("button", { name: "Confirm" }));
    expect(await screen.findByText("Unlinked. You're signed out on your other devices and apps.")).toBeInTheDocument();
  });

  it("says why linking didn't work, back from the provider", async () => {
    serve();
    renderCard("/account?provider_error=linked_elsewhere");
    expect(await screen.findByRole("alert")).toHaveTextContent("That sign-in is already linked to another account here.");
  });

  it("confirms an account without a password at the provider", async () => {
    const assign = vi.fn();
    vi.stubGlobal("location", { ...window.location, assign });
    const user = userEvent.setup();
    serve(LINK);
    renderCard("/account", { ...testUser, has_password: false, provider: true });

    await user.click(await screen.findByRole("button", { name: "Unlink" }));
    await user.click(within(await screen.findByRole("dialog", { name: "Unlink Home ID?" })).getByRole("button", { name: "Unlink" }));
    const confirm = await screen.findByRole("dialog", { name: "Confirm it's you" });
    expect(within(confirm).queryByLabelText("Your password")).not.toBeInTheDocument();
    await user.click(within(confirm).getByRole("button", { name: "Confirm with Home ID" }));
    await vi.waitFor(() => expect(assign).toHaveBeenCalledWith("https://id.example.com/authorize?state=c"));
  });
});
