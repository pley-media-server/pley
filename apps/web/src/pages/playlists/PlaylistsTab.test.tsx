import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { Route, Routes } from "react-router";
import { describe, expect, it } from "vitest";
import type { Playlist } from "@/api/lists";
import type { Library } from "@/api/types";
import { LibraryPage } from "@/pages/LibraryPage";
import { libraryUrl, playlistUrl } from "@/lib/urls";
import { LocationDisplay, mockApi, renderWithProviders } from "@/test/render";

const MUSIC: Library = {
  id: 3,
  name: "Music",
  kind: "music",
  paths: [],
  item_count: 10,
  created_at: 1_700_000_000,
  scanned_at: null,
  scanning: false,
};

const playlist = (id: number, title: string, more: Partial<Playlist> = {}): Playlist => ({
  id,
  title,
  kind: "audio",
  item_count: 12,
  duration_ms: 2_400_000,
  artwork: [],
  smart_filter: null,
  library_id: null,
  created_at: 0,
  updated_at: 0,
  ...more,
});

function open(playlists: Playlist[], library = MUSIC) {
  const requests = mockApi({
    "GET /api/libraries": () => [library],
    "GET /api/libraries/3/items": () => ({ total: 0, items: [] }),
    "GET /api/libraries/3/filters": () => ({ genres: [], years: [], resolutions: [], dynamic_ranges: [] }),
    "GET /api/playlists": () => ({ playlists }),
    "POST /api/playlists": () => ({ ...playlist(9, "Long Drive"), entries: [] }),
  });
  renderWithProviders(
    <>
      <Routes>
        <Route path="/library/:id" element={<LibraryPage />} />
      </Routes>
      <LocationDisplay />
    </>,
    { route: libraryUrl(3, "tab=playlists") },
  );
  return requests;
}

describe("a music library's Playlists tab", () => {
  it("has the music playlists, without films' and another library's", async () => {
    open([
      playlist(1, "Night Shift"),
      playlist(2, "Film Night", { kind: "video" }),
      playlist(3, "Top Rated", { smart_filter: "sort=userRating:desc", library_id: 3 }),
      playlist(4, "Elsewhere", { smart_filter: "sort=userRating:desc", library_id: 4 }),
    ]);
    expect(await screen.findByRole("link", { name: /Night Shift/ })).toHaveAttribute("href", playlistUrl(1));
    expect(screen.getByRole("link", { name: /Top Rated/ })).toBeInTheDocument();
    expect(screen.queryByText("Film Night")).not.toBeInTheDocument();
    expect(screen.queryByText("Elsewhere")).not.toBeInTheDocument();
    expect(screen.getAllByRole("tab").map((tab) => tab.textContent)).toEqual(["Recommended", "Library", "Playlists"]);
    expect(screen.getByRole("tab", { name: "Playlists" })).toHaveAttribute("aria-selected", "true");
  });

  it("makes a music playlist without asking what it's for", async () => {
    const user = userEvent.setup();
    const requests = open([]);
    await user.click(await screen.findByRole("button", { name: "New playlist" }));
    const dialog = screen.getByRole("dialog");
    expect(within(dialog).queryByRole("radio")).not.toBeInTheDocument();
    await user.type(within(dialog).getByLabelText("Title"), "Long Drive");
    await user.click(within(dialog).getByRole("button", { name: "Create" }));
    await waitFor(() => expect(screen.getByTestId("location")).toHaveTextContent(playlistUrl(9)));
    expect(requests.find((r) => r.method === "POST")?.body).toEqual({ title: "Long Drive", kind: "audio" });
  });

  it("is music's alone: another library shows its titles", async () => {
    open([playlist(1, "Night Shift")], { ...MUSIC, name: "Movies", kind: "movies" });
    expect(await screen.findByRole("tab", { name: "Library", selected: true })).toBeInTheDocument();
    expect(screen.queryByText("Night Shift")).not.toBeInTheDocument();
  });
});
