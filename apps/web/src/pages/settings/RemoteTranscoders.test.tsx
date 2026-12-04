import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { RemoteTranscoder, TranscoderTest } from "@/api/transcoders";
import { mockApi, renderWithProviders } from "@/test/render";
import { addressOf, newToken } from "./RemoteTranscoderModal";
import { RemoteTranscoders } from "./RemoteTranscoders";

const GPU: RemoteTranscoder = {
  id: 1,
  name: "GPU box",
  url: "http://192.168.1.20:7540",
  enabled: true,
  max_streams: 0,
  hwaccel: "auto",
  paths: [],
  health: "ready",
  version: "1.2.3",
  version_differs: false,
  ffmpeg_version: "8.0",
  accels: ["nvenc"],
  takes: 4,
  keeps_hdr: true,
  streams: 1,
  room: 4,
};
const NAS: RemoteTranscoder = { ...GPU, id: 2, name: "NAS", url: "http://192.168.1.30:7540", accels: [], streams: 0 };

const listed = (...transcoders: RemoteTranscoder[]) => ({ transcoders, most: 16, version: "1.2.3" });

describe("RemoteTranscoders", () => {
  it("says what a remote transcoder is and how it is", async () => {
    mockApi({
      "GET /api/transcoders": () =>
        listed(
          { ...GPU, version: "1.2.2", version_differs: true, trouble: { at: Date.now() / 1000 - 120, message: "busy" } },
          { ...NAS, health: "refused", error: "unauthorized" },
        ),
    });
    renderWithProviders(<RemoteTranscoders />);
    const [gpu, nas] = (await screen.findAllByRole("listitem")) as [HTMLElement, HTMLElement];
    expect(within(gpu).getByText("Ready")).toBeInTheDocument();
    expect(within(gpu).getByText("1 of 4")).toBeInTheDocument();
    expect(within(gpu).getByText("NVIDIA NVENC")).toBeInTheDocument();
    expect(within(gpu).getByText("It runs Pley 1.2.2 and this server runs 1.2.3. Update them together.")).toBeInTheDocument();
    expect(within(gpu).getByText(/It didn't take a stream 2 minutes ago, which played on another transcoder: busy/)).toBeInTheDocument();
    expect(within(nas).getByText("Token refused")).toBeInTheDocument();
    expect(within(nas).getByRole("alert")).toHaveTextContent("It refused the token. Start it with the same token as the one entered here.");
    // Nothing it said of itself is shown for one that doesn't answer.
    expect(within(nas).queryByText("Streams")).not.toBeInTheDocument();
  });

  it("turns one off as it is, and changes the order streams go in", async () => {
    const user = userEvent.setup();
    const requests = mockApi({
      "GET /api/transcoders": () => listed(GPU, NAS),
      "PUT /api/transcoders/1": (req) => ({ ...GPU, ...(req.body as object) }),
      "PUT /api/transcoders/order": () => undefined,
    });
    renderWithProviders(<RemoteTranscoders />);
    await user.click(await screen.findByRole("switch", { name: "Stop sending streams to GPU box" }));
    await waitFor(() =>
      expect(requests.find((r) => r.method === "PUT" && r.path === "/api/transcoders/1")?.body).toEqual({
        name: "GPU box",
        url: "http://192.168.1.20:7540",
        enabled: false,
        max_streams: 0,
        hwaccel: "auto",
        paths: [],
      }),
    );
    expect(screen.getByRole("button", { name: "Move GPU box up" })).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Move NAS up" }));
    await waitFor(() => expect(requests.find((r) => r.path === "/api/transcoders/order")?.body).toEqual({ ids: [2, 1] }));
  });

  it("adds one with a token made here, tested before it is saved", async () => {
    const user = userEvent.setup();
    const found: TranscoderTest = {
      ok: true,
      ms: 12,
      version: "1.2.3",
      version_differs: false,
      ffmpeg_version: "8.0",
      accels: ["qsv"],
      takes: 3,
      folders: [
        { library: "Movies", folder: "/mnt/media/movies", theirs: "D:\\Media\\movies", reads: "yes" },
        { library: "Shows", folder: "/mnt/media/shows", theirs: "/mnt/media/shows", reads: "missing" },
      ],
    };
    const requests = mockApi({
      "GET /api/transcoders": () => listed(),
      "GET /api/libraries": () => [{ id: 1, name: "Movies", kind: "movies", paths: ["/mnt/media/movies"] }],
      "POST /api/transcoders/test": () => found,
      "POST /api/transcoders": (req) => ({ ...GPU, ...(req.body as object) }),
    });
    renderWithProviders(<RemoteTranscoders />);
    await user.click(await screen.findByRole("button", { name: "Add a transcoder" }));
    const dialog = await screen.findByRole("dialog");
    const add = within(dialog).getByRole("button", { name: "Add" });
    expect(add).toBeDisabled();

    await user.type(within(dialog).getByLabelText("Address"), "http://192.168.1.20:7540/v1");
    expect(within(dialog).getByText(/Enter an address like/)).toBeInTheDocument();
    await user.clear(within(dialog).getByLabelText("Address"));
    await user.type(within(dialog).getByLabelText("Address"), "http://192.168.1.20:7540");
    expect(within(dialog).getByText(/the video isn't encrypted/)).toBeInTheDocument();
    // No token yet: nothing to add, and no command to copy.
    expect(add).toBeDisabled();
    expect(within(dialog).queryByText("On that computer")).not.toBeInTheDocument();

    await user.click(within(dialog).getByRole("button", { name: "Generate" }));
    const token = within(dialog).getByLabelText<HTMLInputElement>("Token").value;
    expect(token).toMatch(/^[0-9a-f]{64}$/);
    expect(within(dialog).getByText(`PLEY_TRANSCODER_TOKEN=${token} pley-transcoder --listen 0.0.0.0:7540`)).toBeInTheDocument();

    await user.click(within(dialog).getByRole("button", { name: "Fill in the libraries' folders" }));
    expect(within(dialog).getByLabelText("Folder on this server")).toHaveValue("/mnt/media/movies");
    // Half a folder isn't one.
    expect(add).toBeDisabled();
    await user.type(within(dialog).getByLabelText("The same folder on that computer"), "D:\\Media\\movies");

    await user.click(within(dialog).getByRole("button", { name: "Test" }));
    expect(await within(dialog).findByText("Pley transcoder 1.2.3 with FFmpeg 8.0 answered in 12 ms.")).toBeInTheDocument();
    expect(within(dialog).getByText("It converts up to 3 streams at once.")).toBeInTheDocument();
    expect(within(dialog).getByText("· it reads this folder")).toBeInTheDocument();
    expect(within(dialog).getByText("· not found there")).toBeInTheDocument();
    const paths = [{ from: "/mnt/media/movies", to: "D:\\Media\\movies" }];
    expect(requests.find((r) => r.path === "/api/transcoders/test")?.body).toEqual({ url: "http://192.168.1.20:7540", token, paths });
    // What it can encode with is offered once it said.
    await user.selectOptions(within(dialog).getByLabelText("Hardware acceleration"), "Intel Quick Sync");

    await user.click(add);
    expect(await screen.findByText("Transcoder added")).toBeInTheDocument();
    expect(requests.find((r) => r.method === "POST" && r.path === "/api/transcoders")?.body).toEqual({
      name: "192.168.1.20",
      url: "http://192.168.1.20:7540",
      token,
      enabled: true,
      max_streams: 0,
      hwaccel: "qsv",
      paths,
    });
  });

  it("keeps the saved token unless the address changes", async () => {
    const user = userEvent.setup();
    const requests = mockApi({
      "GET /api/transcoders": () => listed(GPU),
      "GET /api/libraries": () => [],
      "PUT /api/transcoders/1": (req) => ({ ...GPU, ...(req.body as object) }),
    });
    renderWithProviders(<RemoteTranscoders />);
    await user.click(await screen.findByRole("button", { name: "Edit GPU box" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByLabelText("Token")).toHaveValue("");
    expect(within(dialog).getByText("Leave empty to keep the saved token.")).toBeInTheDocument();
    const save = within(dialog).getByRole("button", { name: "Save" });
    expect(save).toBeEnabled();

    // Another address: the saved token isn't sent there.
    const address = within(dialog).getByLabelText("Address");
    await user.clear(address);
    await user.type(address, "http://192.168.1.21:7540");
    expect(within(dialog).getByText("The address changed: enter the token again.")).toBeInTheDocument();
    expect(save).toBeDisabled();
    await user.clear(address);
    await user.type(address, GPU.url);

    await user.clear(within(dialog).getByLabelText("Streams at once"));
    await user.type(within(dialog).getByLabelText("Streams at once"), "2");
    await user.click(save);
    expect(await screen.findByText("Transcoder saved")).toBeInTheDocument();
    const sent = requests.find((r) => r.method === "PUT")?.body as Record<string, unknown>;
    expect(sent).toMatchObject({ name: "GPU box", url: GPU.url, max_streams: 2 });
    expect(sent).not.toHaveProperty("token");
  });
});

describe("a transcoder's address and token", () => {
  it("is a host and a port, nothing more", () => {
    expect(addressOf(" http://gpu.lan:7540 ")?.origin).toBe("http://gpu.lan:7540");
    expect(addressOf("https://gpu.example.org/")?.origin).toBe("https://gpu.example.org");
    for (const bad of ["", "gpu.lan:7540", "ftp://gpu.lan", "http://user:secret@gpu.lan", "http://gpu.lan/v1", "http://gpu.lan/?a=1"]) {
      expect(addressOf(bad), bad).toBeNull();
    }
  });

  it("makes a token no two alike", () => {
    expect(newToken()).toMatch(/^[0-9a-f]{64}$/);
    expect(newToken()).not.toBe(newToken());
  });
});
