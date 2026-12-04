import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { ItemSummary, Library, Settings } from "@/api/types";
import { makeItem } from "@/test/fixtures";
import { mockApi, renderWithProviders } from "@/test/render";
import { SpoilersSettings } from "./SpoilersSettings";

describe("SpoilersSettings", () => {
  it("turns spoiler protection and new titles on and off, saving each change at once", async () => {
    const user = userEvent.setup();
    let saved: Partial<Settings> = { spoilers: true, spoilers_new_episodes: false, spoilers_new_movies: false, spoilers_new_days: 7 };
    const requests = mockApi({
      "GET /api/settings": () => saved,
      "PUT /api/settings": (req) => (saved = { ...saved, ...(req.body as Partial<Settings>) }),
      "GET /api/spoilers": () => [],
    });
    renderWithProviders(<SpoilersSettings />);

    const episodes = await screen.findByRole("switch", { name: "New episodes" });
    const days = screen.getByRole("combobox", { name: "New for" });
    await user.click(episodes);
    await waitFor(() => expect(requests.find((r) => r.method === "PUT")?.body).toEqual({ spoilers_new_episodes: true }));
    await waitFor(() => expect(episodes).toBeEnabled());
    await user.selectOptions(days, "30 days");
    await waitFor(() => expect(requests.filter((r) => r.method === "PUT").at(-1)?.body).toEqual({ spoilers_new_days: 30 }));

    // Off, the rest waits for it to be on again.
    await user.click(screen.getByRole("switch", { name: "Hide spoilers" }));
    await waitFor(() => expect(saved.spoilers).toBe(false));
    await waitFor(() => expect(screen.getByRole("switch", { name: "New episodes" })).toBeDisabled());
    expect(screen.getByRole("combobox", { name: "New for" })).toBeDisabled();
    expect(screen.getByText("No show or movie hides its spoilers yet.")).toBeInTheDocument();
  });

  it("chooses each movie or show library's spoilers, saving at once", async () => {
    const user = userEvent.setup();
    const library = (id: number, name: string, kind: Library["kind"]): Library => ({
      id,
      name,
      kind,
      paths: [],
      item_count: 0,
      created_at: 0,
      scanned_at: null,
      scanning: false,
      spoilers: "default",
    });
    const requests = mockApi({
      "GET /api/settings": () => ({ spoilers: true, spoilers_new_episodes: false, spoilers_new_movies: false, spoilers_new_days: 7 }),
      "GET /api/spoilers": () => [],
      "GET /api/libraries": () => [library(1, "Quiz", "shows"), library(2, "Music", "music")],
      "PATCH /api/libraries/1": (req) => ({ ...library(1, "Quiz", "shows"), ...(req.body as object) }),
    });
    renderWithProviders(<SpoilersSettings />);
    await user.selectOptions(await screen.findByRole("combobox", { name: "Quiz" }), "Hide every title");
    await waitFor(() => expect(requests.find((r) => r.method === "PATCH")?.body).toEqual({ spoilers: "always" }));
    // Music has nothing to hide.
    expect(screen.queryByRole("combobox", { name: "Music" })).toBeNull();
  });

  it("lists the shows and movies hidden by hand, finds one to add, and shows one again", async () => {
    const user = userEvent.setup();
    let hidden: ItemSummary[] = [makeItem({ id: 10, kind: "show", title: "Jeopardy!", year: 1984 })];
    const film = makeItem({ id: 30, kind: "movie", title: "The Final Round" });
    const requests = mockApi({
      "GET /api/settings": () => ({ spoilers: true, spoilers_new_episodes: false, spoilers_new_movies: false, spoilers_new_days: 7 }),
      "GET /api/spoilers": () => hidden,
      "GET /api/search": () => ({ items: [film, makeItem({ id: 31, kind: "episode", title: "Final" }), hidden[0]] }),
      "PUT /api/items/30/spoilers": () => {
        hidden = [...hidden, film];
        return undefined;
      },
      "PUT /api/items/10/spoilers": () => {
        hidden = hidden.filter((i) => i.id !== 10);
        return undefined;
      },
    });
    renderWithProviders(<SpoilersSettings />);

    const list = await screen.findByRole("list", { name: "Shows and movies" });
    expect(within(list).getByText("Jeopardy!")).toBeInTheDocument();

    // Search offers shows and movies not hidden yet.
    await user.type(screen.getByRole("searchbox", { name: "Find a show or movie" }), "final");
    const add = await screen.findByRole("button", { name: "Hide spoilers" });
    expect(screen.getAllByRole("button", { name: "Hide spoilers" })).toHaveLength(1);
    await user.click(add);
    await waitFor(() => expect(requests.find((r) => r.path === "/api/items/30/spoilers")?.body).toEqual({ hidden: true }));
    expect(await within(list).findByText("The Final Round")).toBeInTheDocument();

    const jeopardy = within(list).getByText("Jeopardy!").closest("li");
    await user.click(within(jeopardy as HTMLElement).getByRole("button", { name: "Show spoilers" }));
    await waitFor(() => expect(requests.find((r) => r.path === "/api/items/10/spoilers")?.body).toEqual({ hidden: false }));
    await waitFor(() => expect(within(list).queryByText("Jeopardy!")).toBeNull());
  });
});
