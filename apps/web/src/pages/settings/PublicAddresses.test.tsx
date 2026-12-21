import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { Settings } from "@/api/types";
import { apiError, mockApi, renderWithProviders, testQueryClient } from "@/test/render";
import { PublicAddresses } from "./PublicAddresses";

const HERE = window.location.origin;

function serve(addresses: string[] | undefined) {
  let saved = addresses;
  return mockApi({
    "GET /api/settings": () => ({ public_addresses: saved }),
    "PUT /api/settings": (req) => {
      const next = (req.body as Partial<Settings>).public_addresses ?? [];
      const wrong = next.find((address) => !address.startsWith("https://") && !address.startsWith("http://localhost"));
      if (wrong) return apiError(400, "bad_request", `not a public address: ${wrong}`);
      saved = next;
      return { public_addresses: saved };
    },
  });
}

describe("PublicAddresses", () => {
  it("lists the addresses, adds one as it is typed, and removes one", async () => {
    const user = userEvent.setup();
    const requests = serve(["https://media.example.com"]);
    const client = testQueryClient();
    // What Settings → Sign-in read before: the provider's redirect URIs follow the addresses.
    client.setQueryData(["sign-in"], { public_addresses: [], methods: [] });
    renderWithProviders(<PublicAddresses />, { client });

    expect(await screen.findByText("https://media.example.com")).toBeInTheDocument();
    const add = screen.getByRole("button", { name: "Add" });
    expect(add).toBeDisabled();
    await user.type(screen.getByLabelText("Address"), " https://tv.example.com {Enter}");
    expect(await screen.findByText("https://tv.example.com")).toBeInTheDocument();
    expect(requests.find((r) => r.method === "PUT")?.body).toEqual({
      public_addresses: ["https://media.example.com", "https://tv.example.com"],
    });
    expect(screen.getByLabelText("Address")).toHaveValue("");
    await waitFor(() => expect(client.getQueryState(["sign-in"])?.isInvalidated).toBe(true));

    await user.click(screen.getByRole("button", { name: "Remove https://media.example.com" }));
    await waitFor(() => expect(screen.queryByText("https://media.example.com")).not.toBeInTheDocument());
    expect(requests.filter((r) => r.method === "PUT").at(-1)?.body).toEqual({ public_addresses: ["https://tv.example.com"] });
  });

  it("offers this page's address until it is listed", async () => {
    const user = userEvent.setup();
    const requests = serve([]);
    renderWithProviders(<PublicAddresses />);

    await user.click(await screen.findByRole("button", { name: `Add ${HERE}` }));
    expect(await screen.findByText(HERE)).toBeInTheDocument();
    expect(requests.find((r) => r.method === "PUT")?.body).toEqual({ public_addresses: [HERE] });
    await waitFor(() => expect(screen.queryByRole("button", { name: `Add ${HERE}` })).not.toBeInTheDocument());
  });

  it("keeps what was typed when the server refuses it, and says why", async () => {
    const user = userEvent.setup();
    serve([]);
    renderWithProviders(<PublicAddresses />);
    const field = await screen.findByLabelText("Address");
    await user.type(field, "http://192.168.1.20:7539");
    await user.click(screen.getByRole("button", { name: "Add" }));
    expect(await screen.findByText("Not a public address: http://192.168.1.20:7539")).toBeInTheDocument();
    expect(field).toHaveValue("http://192.168.1.20:7539");
  });

  it("isn't there on a server from before the setting", async () => {
    const requests = serve(undefined);
    renderWithProviders(<PublicAddresses />);
    await waitFor(() => expect(requests).toHaveLength(1));
    expect(screen.queryByText("Public addresses")).not.toBeInTheDocument();
  });
});
