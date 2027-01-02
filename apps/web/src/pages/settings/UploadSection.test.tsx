import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { UploadInfo } from "@/api/types";
import { mockApi, renderWithProviders } from "@/test/render";
import { UploadSection } from "./UploadSection";

const IDLE: UploadInfo = { streams: 0, used_kbps: 0, test: { running: false, last: null, error: null } };
const OFF = { upload_management: false, max_upload_kbps: 0, max_remote_stream_kbps: 0, transcode_video: true };

/** A server with `settings`, whose upload is as `upload` says at each look. */
function serve({ settings = {}, upload = () => IDLE, ffmpeg = true }: { settings?: object; upload?: () => UploadInfo; ffmpeg?: boolean } = {}) {
  let saved: object = { ...OFF, ...settings };
  return mockApi({
    "GET /api/settings": () => saved,
    "PUT /api/settings": (req) => (saved = { ...saved, ...(req.body as object) }),
    "GET /api/upload": upload,
    "POST /api/upload/test": () => undefined,
    "GET /api/system": () => ({ transcoder: { available: ffmpeg } }),
  });
}

describe("UploadSection", () => {
  it("shares a max upload, which automatic management needs", async () => {
    const user = userEvent.setup();
    const requests = serve();
    renderWithProviders(<UploadSection />);
    await user.click(await screen.findByRole("switch", { name: "Automatic bandwidth management" }));
    expect(screen.getByText("Enter your max upload, or test your speed.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();

    await user.type(screen.getByRole("textbox", { name: "Max upload" }), "10");
    await user.type(screen.getByRole("textbox", { name: "Max per stream" }), "1");
    expect(screen.getByText(/Enter 2 to 10,000 Mbps/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
    await user.clear(screen.getByRole("textbox", { name: "Max per stream" }));
    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() =>
      expect(requests.find((r) => r.method === "PUT")?.body).toEqual({ upload_management: true, max_upload_kbps: 10_000 }),
    );
  });

  it("fills in what a speed test measured", async () => {
    const user = userEvent.setup();
    let started = false;
    let looks = 0;
    const requests = serve({
      upload: () => {
        if (!started) return IDLE;
        looks += 1;
        return looks === 1
          ? { ...IDLE, test: { running: true, last: null, error: null } }
          : { ...IDLE, test: { running: false, last: { kbps: 23_400, at: Date.now() }, error: null } };
      },
    });
    renderWithProviders(<UploadSection />);
    started = true;
    await user.click(await screen.findByRole("button", { name: "Test speed" }));
    expect(requests.some((r) => r.method === "POST" && r.path === "/api/upload/test")).toBe(true);
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Max upload" })).toHaveValue("18"), { timeout: 4_000 });
    expect(screen.getByText(/^Measured 23 Mbps/)).toBeInTheDocument();
  });

  it("keeps a max upload already set, and offers the measured one", async () => {
    const user = userEvent.setup();
    serve({
      settings: { max_upload_kbps: 5_000 },
      upload: () => ({ streams: 2, used_kbps: 4_200, test: { running: false, last: { kbps: 40_000, at: Date.now() }, error: null } }),
    });
    renderWithProviders(<UploadSection />);
    expect(await screen.findByText(/2 streams away from home, 4.2 Mbps\./)).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Max upload" })).toHaveValue("5");
    await user.click(screen.getByRole("button", { name: "Use 32 Mbps" }));
    expect(screen.getByRole("textbox", { name: "Max upload" })).toHaveValue("32");
  });

  it("says why a test failed, and recommends FFmpeg where there is none", async () => {
    serve({ ffmpeg: false, upload: () => ({ ...IDLE, test: { running: false, last: null, error: "no connection" } }) });
    renderWithProviders(<UploadSection />);
    expect(await screen.findByText("The speed test failed: no connection")).toBeInTheDocument();
    expect(await screen.findByText(/We strongly recommend setting it up/)).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Transcoder settings" })).toHaveAttribute("href", "/settings/transcoder");
  });

  it("shows nothing for a server from before it", async () => {
    mockApi({ "GET /api/settings": () => ({ server_name: "Den" }) });
    const { container } = renderWithProviders(<UploadSection />);
    await waitFor(() => expect(container).toBeEmptyDOMElement());
  });
});
