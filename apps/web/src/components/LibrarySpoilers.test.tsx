import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { Library } from "@/api/types";
import { mockApi, renderWithProviders, testUser } from "@/test/render";
import { LibrarySpoilersMenu } from "./LibrarySpoilers";

const quiz: Library = {
  id: 3,
  name: "Quiz",
  kind: "shows",
  paths: [],
  item_count: 0,
  created_at: 0,
  scanned_at: null,
  scanning: false,
  spoilers: "default",
};

describe("LibrarySpoilersMenu", () => {
  it("lets an administrator choose a library's spoilers beside its name", async () => {
    const user = userEvent.setup();
    const requests = mockApi({
      "GET /api/settings": () => ({ spoilers: true }),
      "PATCH /api/libraries/3": (req) => ({ ...quiz, ...(req.body as object) }),
    });
    renderWithProviders(<LibrarySpoilersMenu library={quiz} />);
    await user.click(await screen.findByRole("button", { name: "Spoilers: As in Settings → Spoilers" }));
    await user.click(screen.getByRole("menuitem", { name: "Hide every title" }));
    await waitFor(() => expect(requests.find((r) => r.method === "PATCH")?.body).toEqual({ spoilers: "always" }));
  });

  it("has nothing to choose while spoilers are off, nor for music", async () => {
    mockApi({ "GET /api/settings": () => ({ spoilers: false }) });
    const { container, unmount } = renderWithProviders(<LibrarySpoilersMenu library={quiz} />);
    await waitFor(() => expect(container).toBeEmptyDOMElement());
    unmount();
    const music = renderWithProviders(<LibrarySpoilersMenu library={{ ...quiz, kind: "music" }} />);
    expect(music.container).toBeEmptyDOMElement();
  });

  it("is for administrators", () => {
    const { container } = renderWithProviders(<LibrarySpoilersMenu library={{ ...quiz, spoilers: "always" }} />, {
      user: { ...testUser, is_admin: false },
    });
    expect(container).toBeEmptyDOMElement();
  });
});
