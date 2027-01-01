import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { Route, Routes, useLocation } from "react-router";
import { describe, expect, it } from "vitest";
import type { ItemRequest } from "@/api/requests";
import type { ItemDetail } from "@/api/types";
import { makeItem } from "@/test/fixtures";
import { apiError, mockApi, renderWithProviders, testUser } from "@/test/render";
import { makeRequest, makeSummary } from "@/test/requests";
import { MoreActions } from "./ItemActions";
import { ItemRequestLine } from "./ItemRequest";

const ann = { ...testUser, id: 2, username: "ann", name: "Ann", is_admin: false };

const dark: ItemDetail = {
  ...makeItem({ id: 40, kind: "show", title: "Dark", year: 2017 }),
  original_title: null,
  tagline: null,
  genres: [],
  studio: null,
  content_rating: null,
  tmdb_id: 1399,
  imdb_id: null,
  files: [],
  in_watchlist: false,
  cast: [],
  crew: [],
  extras: [],
};

function standing(overrides: Partial<ItemRequest> = {}): ItemRequest {
  return { kind: "show", tmdb_id: 1399, status: "partial", request: null, askable: [3, 4], ...overrides };
}

function Address() {
  const { pathname, search } = useLocation();
  return <p>{pathname + search}</p>;
}

describe("the More menu", () => {
  it("requests the seasons a library's show lacks, on Discover's page with its picker", async () => {
    const user = userEvent.setup();
    mockApi({ "GET /api/requests/summary": () => makeSummary(), "GET /api/items/40/request": () => standing() });
    renderWithProviders(
      <Routes>
        <Route path="/discover/*" element={<Address />} />
        <Route path="*" element={<MoreActions item={dark} />} />
      </Routes>,
      { user: ann },
    );
    await user.click(await screen.findByRole("button", { name: "More actions" }));
    await user.click(screen.getByRole("menuitem", { name: "Request more seasons" }));
    expect(screen.getByText("/discover/show/1399?pick=1")).toBeInTheDocument();
  });

  it("offers no seasons to an account that may not ask, or when none are left", async () => {
    mockApi({ "GET /api/requests/summary": () => makeSummary({ access: "off", own: 1 }), "GET /api/items/40/request": () => standing() });
    const { client, unmount } = renderWithProviders(<MoreActions item={dark} />, { user: ann });
    await waitFor(() => expect(client.getQueryState(["requests", "item", 40])?.status).toBe("success"));
    expect(screen.queryByRole("button", { name: "More actions" })).not.toBeInTheDocument();
    unmount();

    mockApi({ "GET /api/requests/summary": () => makeSummary(), "GET /api/items/40/request": () => standing({ askable: [] }) });
    const none = renderWithProviders(<MoreActions item={dark} />, { user: ann });
    await waitFor(() => expect(none.client.getQueryState(["requests", "item", 40])?.status).toBe("success"));
    expect(screen.queryByRole("button", { name: "More actions" })).not.toBeInTheDocument();
  });
});

describe("ItemRequestLine", () => {
  it("shows where a request for it is", async () => {
    const request = makeRequest({ id: 5, kind: "show", tmdb_id: 1399, title: "Dark", seasons: [3], status: "approved", stage: "searching", mine: true });
    mockApi({ "GET /api/requests/summary": () => makeSummary(), "GET /api/items/40/request": () => standing({ request, askable: [4] }) });
    renderWithProviders(<ItemRequestLine item={dark} />, { user: ann });
    expect(await screen.findByText("Searching")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "See the request" })).toHaveAttribute("href", "/discover/show/1399");
  });

  it("shows nothing when there's nothing to ask for, or no TMDB match", async () => {
    const requests = mockApi({ "GET /api/requests/summary": () => makeSummary(), "GET /api/items/40/request": () => standing({ status: "library", askable: [] }) });
    const { container, unmount } = renderWithProviders(<ItemRequestLine item={dark} />, { user: ann });
    await waitFor(() => expect(requests.some((r) => r.path === "/api/items/40/request")).toBe(true));
    expect(container).toBeEmptyDOMElement();
    unmount();

    mockApi({ "GET /api/requests/summary": () => makeSummary(), "GET /api/items/40/request": () => apiError(404, "not_found", "no TMDB match") });
    const other = renderWithProviders(<ItemRequestLine item={dark} />, { user: ann });
    await waitFor(() => expect(other.client.getQueryState(["requests", "item", 40])?.status).toBe("error"));
    expect(other.container).toBeEmptyDOMElement();
  });

  it("never asks for an account without requests, and shows one that may no longer ask its request", async () => {
    const requests = mockApi({ "GET /api/requests/summary": () => makeSummary({ access: "off" }), "GET /api/items/40/request": () => standing() });
    const { client, unmount } = renderWithProviders(<ItemRequestLine item={dark} />, { user: ann });
    await waitFor(() => expect(client.getQueryState(["requests", "summary"])?.status).toBe("success"));
    expect(requests.some((r) => r.path === "/api/items/40/request")).toBe(false);
    unmount();

    const request = makeRequest({ id: 5, kind: "show", tmdb_id: 1399, title: "Dark", mine: true });
    mockApi({ "GET /api/requests/summary": () => makeSummary({ access: "off", own: 1 }), "GET /api/items/40/request": () => standing({ request }) });
    renderWithProviders(<ItemRequestLine item={dark} />, { user: ann });
    expect(await screen.findByText("Waiting for approval")).toBeInTheDocument();
  });
});
