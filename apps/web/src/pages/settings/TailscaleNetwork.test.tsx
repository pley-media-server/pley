import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { TailscaleStatus } from "@/api/types";
import { mockApi, renderWithProviders } from "@/test/render";
import { TailscaleNetwork } from "./TailscaleNetwork";

const running: TailscaleStatus = {
  socket: "/var/run/tailscale/tailscaled.sock",
  state: "running",
  name: "nas.tail1234.ts.net",
  ips: ["100.101.102.103"],
  https: true,
  serve_url: null,
  serve_port: 7539,
  addresses: [
    { url: "http://192.168.1.20:7539", network: "local" },
    { url: "http://100.101.102.103:7539", network: "tailscale" },
  ],
};

describe("TailscaleNetwork", () => {
  it("shows what apps are told, the command for HTTPS, and saves an address of its own", async () => {
    const user = userEvent.setup();
    let saved = { tailscale: true, tailscale_address: "" };
    const requests = mockApi({
      "GET /api/settings": () => saved,
      "PUT /api/settings": (req) => {
        saved = { ...saved, ...(req.body as Partial<typeof saved>) };
        return saved;
      },
      "GET /api/network/tailscale": () => running,
    });
    renderWithProviders(<TailscaleNetwork />);
    expect(await screen.findByText("nas.tail1234.ts.net")).toBeInTheDocument();
    expect(screen.getByText("http://100.101.102.103:7539")).toBeInTheDocument();
    expect(screen.getByText("Tailnet")).toBeInTheDocument();
    expect(screen.getByText("tailscale serve --bg 7539")).toBeInTheDocument();

    await user.type(screen.getByLabelText("Tailnet address"), "https://nas.tail1234.ts.net");
    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() =>
      expect(requests.find((r) => r.method === "PUT")?.body).toEqual({ tailscale_address: "https://nas.tail1234.ts.net" }),
    );

    await user.click(screen.getByRole("switch", { name: "Tell apps the tailnet addresses" }));
    await waitFor(() => expect(requests.filter((r) => r.method === "PUT").at(-1)?.body).toEqual({ tailscale: false }));
  });

  it("says when Tailscale can't be asked, and when no tailnet address is told", async () => {
    mockApi({
      "GET /api/settings": () => ({ tailscale: true, tailscale_address: "" }),
      "GET /api/network/tailscale": () => ({
        ...running,
        state: "unavailable",
        name: null,
        ips: [],
        https: false,
        addresses: [{ url: "http://192.168.1.20:7539", network: "local" }],
      }),
    });
    renderWithProviders(<TailscaleNetwork />);
    expect(await screen.findByText(/No answer from Tailscale/)).toBeInTheDocument();
    expect(screen.getByText(/No tailnet address/)).toBeInTheDocument();
    expect(screen.queryByText(/tailscale serve/)).not.toBeInTheDocument();
  });

  it("names the address Tailscale Serve gives Pley", async () => {
    mockApi({
      "GET /api/settings": () => ({ tailscale: true, tailscale_address: "" }),
      "GET /api/network/tailscale": () => ({ ...running, serve_url: "https://nas.tail1234.ts.net" }),
    });
    renderWithProviders(<TailscaleNetwork />);
    expect(await screen.findByText("https://nas.tail1234.ts.net")).toBeInTheDocument();
    expect(screen.queryByText(/tailscale serve --bg/)).not.toBeInTheDocument();
  });

  it("shows nothing for a server from before the setting", async () => {
    mockApi({
      "GET /api/settings": () => ({ server_name: "Den" }),
      "GET /api/network/tailscale": () => running,
    });
    const { container } = renderWithProviders(<TailscaleNetwork />);
    await waitFor(() => expect(container).toBeEmptyDOMElement());
  });
});
