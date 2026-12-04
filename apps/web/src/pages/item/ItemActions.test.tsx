import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ItemDetail, MediaFile } from "@/api/types";
import { makeItem } from "@/test/fixtures";
import { apiError, mockApi, renderWithProviders, testUser } from "@/test/render";
import { MoreActions } from "./ItemActions";

const viewer = { ...testUser, is_admin: false };

function file(id: number, overrides: Partial<MediaFile> = {}): MediaFile {
  return {
    id,
    path: `/media/Movies/Alien (1979)/Alien.1979.${id}.mkv`,
    size: 8_804_682_752,
    container: "matroska,webm",
    duration_ms: null,
    bitrate: null,
    width: null,
    height: null,
    video_codec: null,
    audio_codec: null,
    streams: [],
    edition: null,
    selected_audio: null,
    selected_subtitle: null,
    chapters: [],
    ...overrides,
  };
}

function movie(files: MediaFile[]): ItemDetail {
  return {
    ...makeItem({ id: 5, kind: "movie", title: "Alien", year: 1979 }),
    original_title: null,
    tagline: null,
    genres: [],
    studio: null,
    content_rating: null,
    tmdb_id: null,
    imdb_id: null,
    files,
    in_watchlist: false,
  };
}

describe("MoreActions", () => {
  afterEach(() => vi.restoreAllMocks());

  it("downloads the version the page plays, named for what it is", async () => {
    const user = userEvent.setup();
    const clicked: HTMLAnchorElement[] = [];
    vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (this: HTMLAnchorElement) {
      clicked.push(this);
    });
    const item = movie([file(7), file(8, { size: 2_147_483_648, edition: "Director's Cut" })]);
    renderWithProviders(<MoreActions item={item} file={item.files[1]} />, { user: viewer });

    await user.click(screen.getByRole("button", { name: "More actions" }));
    await user.click(screen.getByRole("menuitem", { name: /Download\s*2\.0 GB/ }));

    expect(clicked.map((a) => [a.getAttribute("href"), a.download])).toEqual([
      [`/api/files/8/stream?item=${item.id}`, "Alien (1979) - Director's Cut.mkv"],
    ]);
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("has nothing to download without a file", () => {
    renderWithProviders(<MoreActions item={movie([])} />, { user: viewer });
    expect(screen.queryByRole("button", { name: "More actions" })).toBeNull();
  });

  it("hides a show's spoilers, and shows them again, while the server hides spoilers", async () => {
    const user = userEvent.setup();
    let on = true;
    let listed: { id: number }[] | null = null;
    const requests = mockApi({
      "GET /api/settings": () => ({ spoilers: on }),
      "GET /api/spoilers": () => listed ?? apiError(404, "not_found", "no list"),
      "PUT /api/items/5/spoilers": () => undefined,
    });
    const show = { ...movie([]), kind: "show" as const, title: "Jeopardy!" };
    const { unmount } = renderWithProviders(<MoreActions item={show} />);
    await user.click(screen.getByRole("button", { name: "More actions" }));
    await user.click(await screen.findByRole("menuitem", { name: "Hide spoilers" }));
    await waitFor(() => expect(requests.find((r) => r.method === "PUT")?.body).toEqual({ hidden: true }));
    expect(await screen.findByText("Spoilers hidden for Jeopardy!")).toBeInTheDocument();
    unmount();

    // Hidden already: the menu shows them again.
    const second = renderWithProviders(<MoreActions item={{ ...show, spoilers_hidden: true, labels: ["No-Spoilers"] }} />);
    await user.click(screen.getByRole("button", { name: "More actions" }));
    await user.click(await screen.findByRole("menuitem", { name: "Show spoilers" }));
    await waitFor(() => expect(requests.filter((r) => r.method === "PUT").at(-1)?.body).toEqual({ hidden: false }));
    second.unmount();

    // Hidden through a season's label, as Settings → Spoilers lists it.
    listed = [{ id: 5 }];
    const listedShow = renderWithProviders(<MoreActions item={{ ...show, spoilers_hidden: true, labels: [] }} />);
    await user.click(screen.getByRole("button", { name: "More actions" }));
    expect(await screen.findByRole("menuitem", { name: "Show spoilers" })).toBeInTheDocument();
    listedShow.unmount();
    listed = null;

    // A title goes by its label: a new movie hidden for its days, or a show
    // its library hides, has none.
    const film = { ...movie([]), spoilers_hidden: true, labels: [] };
    const third = renderWithProviders(<MoreActions item={film} />);
    await user.click(screen.getByRole("button", { name: "More actions" }));
    expect(await screen.findByRole("menuitem", { name: "Hide spoilers" })).toBeInTheDocument();
    third.unmount();

    // Turned off in Settings → Spoilers, or not an administrator: no such item.
    on = false;
    const fourth = renderWithProviders(<MoreActions item={show} />);
    await user.click(screen.getByRole("button", { name: "More actions" }));
    await screen.findByRole("menuitem", { name: "Refresh metadata" });
    expect(screen.queryByRole("menuitem", { name: /spoilers/ })).toBeNull();
    fourth.unmount();
    renderWithProviders(<MoreActions item={{ ...show, files: [file(7)] }} />, { user: viewer });
    await user.click(screen.getByRole("button", { name: "More actions" }));
    expect(screen.queryByRole("menuitem", { name: /spoilers/ })).toBeNull();
  });
});
