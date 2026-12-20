import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { mockApi, renderWithProviders } from "@/test/render";
import { LiveTvPage } from "./LiveTvPage";

function live() {
  mockApi({
    "GET /api/live": () => ({ allowed: true, available: true }),
    "GET /api/live/groups": () => ({ favorites: 0, recent: 0, total: 0, groups: [] }),
    "GET /api/live/browse": () => ({ channels: [], total: 0, offset: 0 }),
    "GET /api/live/guide": () => ({ channels: [], programs: [] }),
  });
}

describe("LiveTvPage", () => {
  it("puts the categories away for a wider guide, and remembers it", async () => {
    const user = userEvent.setup();
    localStorage.clear();
    live();
    const first = renderWithProviders(<LiveTvPage />);
    const hide = await screen.findByRole("button", { name: "Hide categories" });
    expect(hide).toHaveAttribute("aria-expanded", "true");
    const rail = document.getElementById("live-categories");
    expect(rail).toHaveClass("lg:block");
    // The category is picked from the button above the guide, on every screen.
    const picker = screen.getAllByRole("button").find((b) => !b.closest("nav") && b.textContent?.startsWith("All channels"));
    expect(picker).toHaveClass("lg:hidden");

    await user.click(hide);
    const show = screen.getByRole("button", { name: "Show categories" });
    expect(show).toHaveAttribute("aria-expanded", "false");
    expect(rail).not.toHaveClass("lg:block");
    expect(picker).not.toHaveClass("lg:hidden");
    await waitFor(() => expect(localStorage.getItem("pley.live.railHidden")).toBe("true"));

    // Opened again, it is still put away.
    first.unmount();
    live();
    renderWithProviders(<LiveTvPage />);
    expect(await screen.findByRole("button", { name: "Show categories" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Show categories" }));
    expect(document.getElementById("live-categories")).toHaveClass("lg:block");
  });

  it("lists recordings to come with their conflicts, the series, and those done", async () => {
    const user = userEvent.setup();
    localStorage.clear();
    const recording = (id: number, title: string, state: string, more: object = {}) => ({
      id,
      channel_id: 1,
      channel_name: "News",
      title,
      subtitle: null,
      description: null,
      categories: [],
      season: null,
      episode: null,
      start: 2_000_000_000 + id * 3600,
      stop: 2_000_000_000 + id * 3600 + 1800,
      padding_before: 60,
      padding_after: 180,
      state,
      reason: null,
      conflict: false,
      bytes: 0,
      item_id: null,
      mine: true,
      series: false,
      ...more,
    });
    mockApi({
      "GET /api/live": () => ({ allowed: true, available: true, can_record: true }),
      "GET /api/live/groups": () => ({ favorites: 0, recent: 0, total: 0, groups: [] }),
      "GET /api/live/browse": () => ({ channels: [], total: 0, offset: 0 }),
      "GET /api/live/recordings": () => [
        recording(1, "Evening News", "scheduled", { conflict: true }),
        recording(2, "Old Film", "done", { bytes: 2_000_000, item_id: 7, reason: "interrupted" }),
      ],
      "GET /api/live/rules": () => [
        { id: 4, title: "Quiz Night", channel_id: null, channel_name: null, new_only: true, padding_before: 60, padding_after: 180, scheduled: 3 },
      ],
    });
    renderWithProviders(<LiveTvPage />);
    await user.click(await screen.findByRole("tab", { name: "Recordings" }));
    expect(await screen.findByText("Evening News")).toBeInTheDocument();
    expect(screen.getByText("Conflict")).toBeInTheDocument();
    expect(screen.getByText("Quiz Night")).toBeInTheDocument();
    expect(screen.getByText("Any channel · 3 to come")).toBeInTheDocument();
    expect(screen.getByText("Parts are missing: the connection was lost, or the server restarted.")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Play" })).toHaveAttribute("href", expect.stringContaining("/item/"));
  });

  it("shows recordings with recording off, keeps one, and says which are deleted or missing", async () => {
    const user = userEvent.setup();
    localStorage.clear();
    const recording = (id: number, title: string, state: string, more: object = {}) => ({
      id,
      channel_id: 1,
      channel_name: "News",
      title,
      subtitle: null,
      description: null,
      categories: [],
      season: null,
      episode: null,
      start: 1_900_000_000 + id * 3600,
      stop: 1_900_000_000 + id * 3600 + 1800,
      padding_before: 60,
      padding_after: 180,
      state,
      reason: null,
      conflict: false,
      bytes: 1_000_000,
      item_id: null,
      mine: true,
      series: false,
      keep: false,
      expires_at: null,
      ...more,
    });
    const requests = mockApi({
      // Recording is off: the tab shows for those who have recordings.
      "GET /api/live": () => ({ allowed: true, available: true, can_record: false, has_recordings: true }),
      "GET /api/live/groups": () => ({ favorites: 0, recent: 0, total: 0, groups: [] }),
      "GET /api/live/browse": () => ({ channels: [], total: 0, offset: 0 }),
      "GET /api/live/recordings": () => [
        recording(4, "Late Show", "failed", { reason: "disk_full", stop: 2_100_000_000 }),
        recording(1, "Big Match", "done", { expires_at: 2_000_000_000 }),
        recording(2, "Old Film", "deleted", { reason: "made_room" }),
        recording(3, "Far Away", "missing"),
      ],
      "GET /api/live/rules": () => [],
      "GET /api/live/recordings/space": () => ({
        used_bytes: 400e9,
        recordings: 3,
        max_bytes: 500e9,
        could_take_bytes: null,
        min_free_auto: true,
        min_free_bytes: 10e9,
        keep_days: 30,
        make_room: true,
        folders: [{ path: "/recordings/TV Shows", free_bytes: null, total_bytes: null, min_free_bytes: 10e9, found: true }],
      }),
      "PUT /api/live/recordings/1": (req) => recording(1, "Big Match", "done", { keep: (req.body as { keep: boolean }).keep }),
    });
    renderWithProviders(<LiveTvPage />);
    await user.click(await screen.findByRole("tab", { name: "Recordings" }));
    expect(await screen.findByText("Big Match")).toBeInTheDocument();
    expect(screen.getByText(/Deleted on .* unless kept/)).toBeInTheDocument();
    expect(screen.getByText("Deleted")).toBeInTheDocument();
    expect(screen.getByText("Deleted to make room for a new recording.")).toBeInTheDocument();
    expect(screen.getByText("Missing")).toBeInTheDocument();
    // The last recording failed for want of room: administrators get to the settings.
    expect(screen.getByRole("alert")).toHaveTextContent("New recordings are failing: their disk is too full.");
    expect(screen.getByRole("link", { name: "Recording settings" })).toHaveAttribute("href", "/settings/livetv?tab=recording");
    // Administrators see the space: the most recordings take, and a disk that doesn't say.
    expect(await screen.findByText(/Recordings take .* of /)).toBeInTheDocument();
    expect(screen.getByText(/Free space unknown/)).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Keep" }));
    await waitFor(() => expect(requests.find((r) => r.method === "PUT")?.body).toEqual({ keep: true }));
  });
});
