import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { LiveSettings } from "@/api/livetv";
import { mockApi, renderWithProviders } from "@/test/render";
import { LiveTvSettings } from "./LiveTvSettings";

const SETTINGS = {
  access: "admins",
  age_limited: false,
  deinterlace: true,
  max_height: null,
  timeshift_minutes: 5,
  refresh_hours: 24,
  guide_days: 7,
  hide_offline: true,
  allowed_users: [],
  denied_users: [],
  recording: "admins",
  recordings_tv_library: 3,
  recordings_movie_library: null,
  recordings_min_free_gb: 10,
  recording_enabled: false,
  recordings_folder: null,
  recordings_max_gb: 0,
  recordings_keep_days: 0,
  recordings_make_room: false,
} satisfies LiveSettings;

const check = (path: string, more: object) => ({
  path,
  exists: true,
  will_create: false,
  writable: false,
  free_bytes: null,
  total_bytes: null,
  problem: null,
  hint: null,
  ...more,
});

describe("Live TV's recording options", () => {
  it("turns recording on, checks a recordings folder, and saves the limits", async () => {
    const user = userEvent.setup();
    localStorage.setItem("pley.settings.live.tab", JSON.stringify("recording"));
    const requests = mockApi({
      "GET /api/live": () => ({ allowed: true, available: true }),
      "GET /api/live/sources": () => [],
      "GET /api/live/settings": () => SETTINGS,
      "GET /api/libraries": () => [{ id: 3, name: "TV", kind: "shows", paths: ["/media/TV"] }],
      "GET /api/users": () => [],
      "POST /api/live/settings/recordings/check": (req) => {
        const path = (req.body as { path: string }).path;
        return path === "/media/rec"
          ? { folder: check(path, { problem: "read_only", hint: "docker" }), libraries: [] }
          : { folder: check(path, { writable: true, will_create: true, free_bytes: 2e12, total_bytes: 4e12 }), libraries: [] };
      },
      "PUT /api/live/settings": (req) => req.body,
    });
    renderWithProviders(<LiveTvSettings />);
    const on = await screen.findByRole("switch", { name: "Record Live TV" });
    // The tab says it's a beta.
    expect(screen.getByRole("tab", { name: /Recording/ })).toHaveTextContent("Beta");
    expect(on).not.toBeChecked();
    expect(screen.getByLabelText("Who may record")).toBeDisabled();
    await user.click(on);

    const folder = screen.getByLabelText("Recordings folder");
    await user.type(folder, "/media/rec");
    await user.click(screen.getByRole("button", { name: "Check" }));
    expect(await screen.findByText(/This folder is read-only/)).toBeInTheDocument();
    expect(screen.getByText(/take :ro or read_only off its volume/)).toBeInTheDocument();

    await user.clear(folder);
    await user.type(folder, "/recordings");
    await user.click(screen.getByRole("button", { name: "Check" }));
    expect(await screen.findByText(/Made when saved/)).toBeInTheDocument();
    expect(screen.getByText(/free of/)).toBeInTheDocument();

    await user.selectOptions(screen.getByLabelText("Most space for recordings"), "500");
    await user.selectOptions(screen.getByLabelText("Delete recordings after"), "30");
    await user.click(screen.getByRole("switch", { name: "Make room for new recordings" }));
    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() =>
      expect(requests.find((r) => r.method === "PUT")?.body).toMatchObject({
        recording_enabled: true,
        recordings_folder: "/recordings",
        recordings_max_gb: 500,
        recordings_keep_days: 30,
        recordings_make_room: true,
      }),
    );
  });
});
