import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { DeletePlan, ItemDetail, MediaFile } from "@/api/types";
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

  /** What a delete of Alien would do: one file, by these ways. */
  function plan(ways: DeletePlan["ways"], more: Partial<DeletePlan> = {}): DeletePlan {
    return { files: 1, bytes: 8_804_682_752, ways, in_service: false, ...more };
  }

  async function openDelete(user: ReturnType<typeof userEvent.setup>) {
    await user.click(screen.getByRole("button", { name: "More actions" }));
    await user.click(screen.getByRole("menuitem", { name: "Delete…" }));
    return screen.getByRole("dialog", { name: "Delete this movie?" });
  }

  it("deletes a title the server lets an administrator delete, once asked, then leaves its page", async () => {
    const user = userEvent.setup();
    const requests = mockApi({
      "GET /api/items/5/delete": () => plan([{ by: "pley", able: true }]),
      "DELETE /api/items/5": () => undefined,
    });
    renderWithProviders(
      <>
        <MoreActions item={{ ...movie([file(7)]), deletable: true }} />
        <LocationDisplay />
      </>,
      { route: "/item/5" },
    );

    const dialog = await openDelete(user);
    expect(await within(dialog).findByText("Pley will delete the files from disk. This can't be undone.")).toBeInTheDocument();
    expect(dialog).toHaveTextContent("Alien · 1 file, 8.2 GB");
    expect(within(dialog).queryByRole("radiogroup")).toBeNull();
    expect(within(dialog).queryByRole("combobox")).toBeNull();
    await user.click(within(dialog).getByRole("button", { name: "Delete" }));

    await waitFor(() => expect(screen.getByTestId("location")).toHaveTextContent(/^\/library\//));
    expect(requests.map((r) => `${r.method} ${r.path}`)).toEqual(["GET /api/items/5/delete", "DELETE /api/items/5?by=pley&arr=keep"]);
    expect(screen.getByText('Deleted "Alien"')).toBeInTheDocument();
  });

  it("chooses who deletes, Radarr first, and unmonitors it there unless told otherwise", async () => {
    const user = userEvent.setup();
    const requests = mockApi({
      "GET /api/items/5/delete": () =>
        plan([{ by: "arr", able: true }, { by: "pley", able: true }], { service: "radarr", in_service: true }),
      "DELETE /api/items/5": () => undefined,
    });
    renderWithProviders(<MoreActions item={{ ...movie([file(7)]), deletable: true }} />, { route: "/item/5" });

    const dialog = await openDelete(user);
    const radarr = await within(dialog).findByRole("radio", { name: /^Radarr/ });
    expect(radarr).toBeChecked();
    expect(radarr).toHaveTextContent("To its recycle bin, if it has one");
    await user.click(within(dialog).getByRole("radio", { name: /^Pley/ }));
    const then = within(dialog).getByRole("combobox", { name: "In Radarr" });
    expect(then).toHaveValue("unmonitor");
    expect(dialog).toHaveTextContent("So Radarr doesn't download it again.");
    await user.selectOptions(then, "remove");
    expect(dialog).toHaveTextContent("Removes the movie from Radarr, and keeps its import lists from adding it back.");
    await user.click(within(dialog).getByRole("button", { name: "Delete" }));

    await waitFor(() => expect(requests.at(-1)?.path).toBe("/api/items/5?by=pley&arr=remove"));
  });

  it("says why one can't delete, and offers the other", async () => {
    const user = userEvent.setup();
    const requests = mockApi({
      "GET /api/items/5/delete": () =>
        plan(
          [
            { by: "arr", able: true },
            { by: "pley", able: false, code: "no_write", why: "pley can't write to this library's folders, so it can't delete their files" },
          ],
          { service: "radarr", in_service: true },
        ),
      "DELETE /api/items/5": () => undefined,
    });
    renderWithProviders(<MoreActions item={{ ...movie([file(7)]), deletable: true }} />, { route: "/item/5" });

    const dialog = await openDelete(user);
    const pley = await within(dialog).findByRole("radio", { name: /^Pley/ });
    expect(pley).toBeDisabled();
    expect(pley).toHaveTextContent("can't write to this library's folders");
    expect(within(dialog).getByRole("radio", { name: /^Radarr/ })).toBeChecked();
    await user.click(within(dialog).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(requests.at(-1)?.path).toBe("/api/items/5?by=arr&arr=unmonitor"));
  });

  it("says once why Radarr can't, where it doesn't have the title", async () => {
    const user = userEvent.setup();
    mockApi({
      "GET /api/items/5/delete": () =>
        plan(
          [
            { by: "arr", able: false, code: "not_in_arr", why: "Radarr doesn't have this title" },
            { by: "pley", able: true },
          ],
          { service: "radarr", service_why: "Radarr doesn't have this title" },
        ),
    });
    renderWithProviders(<MoreActions item={{ ...movie([file(7)]), deletable: true }} />, { route: "/item/5" });

    const dialog = await openDelete(user);
    expect(await within(dialog).findByRole("radio", { name: /^Pley/ })).toBeChecked();
    expect(within(dialog).getAllByText("Radarr doesn't have this title")).toHaveLength(1);
  });

  it("can't delete where nobody can, and says why", async () => {
    const user = userEvent.setup();
    mockApi({
      "GET /api/items/5/delete": () =>
        plan([{ by: "arr", able: false, code: "file_not_in_arr", why: "Alien.mkv isn't one of Radarr's files, so Radarr can't delete it" }], {
          service: "radarr",
          in_service: true,
        }),
    });
    renderWithProviders(<MoreActions item={{ ...movie([file(7)]), deletable: true }} />);

    const dialog = await openDelete(user);
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Alien.mkv isn't one of Radarr's files");
    expect(within(dialog).getByRole("button", { name: "Delete" })).toBeDisabled();
  });

  it("leaves the page when the files went and Radarr then failed", async () => {
    const user = userEvent.setup();
    mockApi({
      "GET /api/items/5/delete": () => plan([{ by: "pley", able: true }], { service: "radarr", in_service: true }),
      "DELETE /api/items/5": () => apiError(409, "arr_failed_after", "the files were deleted, but Radarr or Sonarr then failed: Radarr refused"),
    });
    renderWithProviders(
      <>
        <MoreActions item={{ ...movie([file(7)]), deletable: true }} />
        <LocationDisplay />
      </>,
      { route: "/item/5" },
    );

    const dialog = await openDelete(user);
    await user.click(await within(dialog).findByRole("button", { name: "Delete" }));

    await waitFor(() => expect(screen.getByTestId("location")).toHaveTextContent(/^\/library\//));
    expect(screen.getByText(/^The files were deleted, but Radarr or Sonarr then failed/)).toBeInTheDocument();
  });

  it("says nothing was deleted when it was refused, and stays", async () => {
    const user = userEvent.setup();
    mockApi({
      "GET /api/items/5/delete": () => plan([{ by: "pley", able: true }]),
      "DELETE /api/items/5": () => apiError(409, "no_write", "Pley can't write to this library's folders, so it can't delete their files"),
    });
    renderWithProviders(<MoreActions item={{ ...movie([file(7)]), deletable: true }} />);

    const dialog = await openDelete(user);
    await user.click(await within(dialog).findByRole("button", { name: "Delete" }));

    expect(await within(dialog).findByRole("alert")).toHaveTextContent(
      "Nothing was deleted: Pley can't write to this library's folders, so it can't delete their files",
    );
    expect(screen.getByRole("dialog", { name: "Delete this movie?" })).toBeInTheDocument();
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
