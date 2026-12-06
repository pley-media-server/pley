import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ItemDetail, MediaFile } from "@/api/types";
import { makeItem } from "@/test/fixtures";
import { apiError, LocationDisplay, mockApi, renderWithProviders, testUser } from "@/test/render";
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

  it("deletes a title the server lets an administrator delete, once asked, then leaves its page", async () => {
    const user = userEvent.setup();
    const requests = mockApi({ "DELETE /api/items/5": () => undefined });
    const item = { ...movie([file(7)]), deletable: true };
    renderWithProviders(
      <>
        <MoreActions item={item} />
        <LocationDisplay />
      </>,
      { route: "/item/5" },
    );

    await user.click(screen.getByRole("button", { name: "More actions" }));
    await user.click(screen.getByRole("menuitem", { name: "Delete…" }));
    expect(screen.getByRole("dialog", { name: "Delete this movie?" })).toHaveTextContent(
      "The files of Alien will be deleted from disk. This can't be undone.",
    );
    expect(screen.queryByRole("checkbox")).toBeNull();
    expect(requests).toEqual([]);
    await user.click(screen.getByRole("button", { name: "Delete" }));

    await waitFor(() => expect(screen.getByTestId("location")).toHaveTextContent(/^\/library\//));
    expect(requests.map((r) => `${r.method} ${r.path}`)).toEqual(["DELETE /api/items/5"]);
    expect(screen.getByText('Deleted "Alien"')).toBeInTheDocument();
  });

  it("removes it from Radarr too only when ticked", async () => {
    const user = userEvent.setup();
    const requests = mockApi({ "DELETE /api/items/5": () => undefined });
    const item: ItemDetail = { ...movie([file(7)]), deletable: true, delete_leaves: "radarr" };
    const { unmount } = renderWithProviders(<MoreActions item={item} />, { route: "/item/5" });

    await user.click(screen.getByRole("button", { name: "More actions" }));
    await user.click(screen.getByRole("menuitem", { name: "Delete…" }));
    const box = screen.getByRole("checkbox", { name: "Also remove from Radarr" });
    expect(box).not.toBeChecked();
    expect(box).toHaveAccessibleDescription(/^Removes the movie from Radarr/);
    await user.click(box);
    await user.click(screen.getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(requests).toHaveLength(1));
    expect(requests.map((r) => `${r.method} ${r.path}`)).toEqual(["DELETE /api/items/5?from_arr=true"]);
    unmount();
  });

  it("leaves the page when the files went and Radarr then failed", async () => {
    const user = userEvent.setup();
    mockApi({
      "DELETE /api/items/5": () =>
        apiError(409, "arr_failed_after", "the files were deleted, but the title is still in Radarr or Sonarr: Radarr refused"),
    });
    const item: ItemDetail = { ...movie([file(7)]), deletable: true, delete_leaves: "radarr" };
    renderWithProviders(
      <>
        <MoreActions item={item} />
        <LocationDisplay />
      </>,
      { route: "/item/5" },
    );

    await user.click(screen.getByRole("button", { name: "More actions" }));
    await user.click(screen.getByRole("menuitem", { name: "Delete…" }));
    await user.click(screen.getByRole("checkbox", { name: "Also remove from Radarr" }));
    await user.click(screen.getByRole("button", { name: "Delete" }));

    await waitFor(() => expect(screen.getByTestId("location")).toHaveTextContent(/^\/library\//));
    expect(screen.getByText(/^The files were deleted, but the title is still in Radarr or Sonarr/)).toBeInTheDocument();
  });

  it("says why it couldn't be deleted, and stays", async () => {
    const user = userEvent.setup();
    mockApi({
      "DELETE /api/items/5": () =>
        apiError(409, "no_write", "Pley can't delete files in this library's folders: give it write access to them"),
    });
    renderWithProviders(<MoreActions item={{ ...movie([file(7)]), deletable: true }} />);

    await user.click(screen.getByRole("button", { name: "More actions" }));
    await user.click(screen.getByRole("menuitem", { name: "Delete…" }));
    await user.click(screen.getByRole("button", { name: "Delete" }));

    expect(await screen.findByText(/^Pley can't delete files in this library's folders/)).toBeInTheDocument();
  });

  it("offers no Delete where the server doesn't, nor to anyone but an administrator", async () => {
    const user = userEvent.setup();
    const { unmount } = renderWithProviders(<MoreActions item={movie([file(7)])} />);
    await user.click(screen.getByRole("button", { name: "More actions" }));
    expect(screen.queryByRole("menuitem", { name: "Delete…" })).toBeNull();
    unmount();

    renderWithProviders(<MoreActions item={{ ...movie([file(7)]), deletable: true }} />, { user: viewer });
    await user.click(screen.getByRole("button", { name: "More actions" }));
    expect(screen.queryByRole("menuitem", { name: "Delete…" })).toBeNull();
  });
});
