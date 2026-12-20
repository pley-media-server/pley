import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { ProviderSettings } from "@/api/provider";
import { apiError, mockApi, renderWithProviders } from "@/test/render";
import { ProviderGroup } from "./ProviderGroup";

const URI = "https://media.example.com/api/auth/provider/callback";
const URIS = [URI];
const SAVED: ProviderSettings = {
  provider: { name: "Home ID", issuer: "https://id.example.com", client_id: "pley", client_secret_set: true, enabled: true, linked: 2 },
  redirect_uris: URIS,
};

function serve(initial: ProviderSettings = { provider: null, redirect_uris: URIS }) {
  let settings = initial;
  return mockApi({
    "GET /api/sign-in-provider": () => settings,
    "PUT /api/sign-in-provider": (req) => {
      const body = req.body as { issuer: string; name: string; client_id: string; enabled: boolean };
      if (!body.issuer.startsWith("https://")) return apiError(400, "bad_request", `${body.issuer} doesn't answer as an OpenID Connect provider`);
      settings = { provider: { ...body, client_secret_set: true, linked: 0 }, redirect_uris: URIS };
      return settings;
    },
    "DELETE /api/sign-in-provider": () => {
      settings = { provider: null, redirect_uris: URIS };
      return undefined;
    },
  });
}

describe("ProviderGroup", () => {
  it("sets the provider up, showing the return addresses to register there", async () => {
    const user = userEvent.setup();
    const requests = serve();
    renderWithProviders(<ProviderGroup addresses={1} />);

    expect(await screen.findByText(URI)).toBeInTheDocument();
    await user.type(screen.getByLabelText("Name"), "Home ID");
    await user.type(screen.getByLabelText("Issuer"), "http://id.example.com");
    expect(screen.getByText(/Plain HTTP works only for a provider on your own network.*Administrators can't sign in with it/)).toBeInTheDocument();
    await user.type(screen.getByLabelText("Client ID"), "pley");
    await user.type(screen.getByLabelText("Client secret"), "s3cret");
    await user.click(screen.getByRole("button", { name: "Set up" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("doesn't answer as an OpenID Connect provider");

    await user.clear(screen.getByLabelText("Issuer"));
    await user.type(screen.getByLabelText("Issuer"), "https://id.example.com");
    await user.click(screen.getByRole("button", { name: "Set up" }));
    expect(await screen.findByText("Single sign-on saved.")).toBeInTheDocument();
    expect(requests.filter((r) => r.method === "PUT").at(-1)?.body).toEqual({
      name: "Home ID",
      issuer: "https://id.example.com",
      client_id: "pley",
      enabled: true,
      client_secret: "s3cret",
    });
  });

  it("keeps the saved secret unless a new one is typed, and removes the provider after asking", async () => {
    const user = userEvent.setup();
    const requests = serve(SAVED);
    renderWithProviders(<ProviderGroup addresses={1} />);

    expect(await screen.findByText("A secret is saved. Leave this empty to keep it.")).toBeInTheDocument();
    expect(screen.getByText("2 accounts are linked.")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Save" }));
    await screen.findByText("Single sign-on saved.");
    expect(requests.filter((r) => r.method === "PUT").at(-1)?.body).not.toHaveProperty("client_secret");

    await user.click(screen.getByRole("button", { name: "Remove" }));
    const ask = await screen.findByRole("dialog", { name: "Remove single sign-on?" });
    await user.click(within(ask).getByRole("button", { name: "Remove" }));
    expect(await screen.findByText("Single sign-on removed.")).toBeInTheDocument();
    expect(requests.some((r) => r.method === "DELETE")).toBe(true);
  });

  it("asks for a sign-in address first", async () => {
    serve({ provider: null, redirect_uris: [] });
    renderWithProviders(<ProviderGroup addresses={0} />);
    expect(await screen.findByText("Add a sign-in address first: the provider sends people back to one.")).toBeInTheDocument();
    expect(screen.getByText("None until you add a sign-in address.")).toBeInTheDocument();
  });
});
