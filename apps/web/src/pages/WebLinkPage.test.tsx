import { Route, Routes } from "react-router";
import { screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { RequireAuth } from "@/auth";
import { itemUrl } from "@/lib/urls";
import { apiError, LocationDisplay, mockApi, renderWithProviders, testUser } from "@/test/render";
import { WebLinkPage } from "./WebLinkPage";

beforeEach(() => {
  // No live updates in tests.
  vi.stubGlobal("EventSource", undefined);
});

const server = { name: "pley", version: "1.0.0", setup_required: false };
const LINK = "/web/index.html#!/server/0123456789abcdef/details?key=%2Flibrary%2Fmetadata%2F42";

function open(route: string) {
  renderWithProviders(
    <Routes>
      <Route path="/web" element={<WebLinkPage />} />
      <Route path="/web/index.html" element={<WebLinkPage />} />
      <Route path="/login" element={<LocationDisplay />} />
      <Route element={<RequireAuth />}>
        <Route path="*" element={<LocationDisplay />} />
      </Route>
    </Routes>,
    { route },
  );
  return screen.findByTestId("location");
}

describe("WebLinkPage", () => {
  it("goes on to the title a link names", async () => {
    mockApi({ "GET /api/server": () => server, "GET /api/auth/me": () => testUser });
    expect((await open(LINK)).textContent).toBe(itemUrl(42));
  });

  it("asks for a sign-in first, then comes back to the title", async () => {
    mockApi({ "GET /api/server": () => server, "GET /api/auth/me": () => apiError(401, "unauthorized", "not signed in") });
    expect((await open(LINK)).textContent).toBe(`/login?next=${encodeURIComponent(itemUrl(42))}`);
  });

  it("goes Home without a title", async () => {
    mockApi({ "GET /api/server": () => server, "GET /api/auth/me": () => testUser });
    expect((await open("/web/")).textContent).toBe("/");
  });
});
