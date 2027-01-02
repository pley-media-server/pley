import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { Hub } from "@/api/types";
import { itemUrl } from "@/lib/urls";
import { makeItem } from "@/test/fixtures";
import { mockApi, renderWithProviders } from "@/test/render";
import { JumpBackIn, Rediscover } from "./MusicRows";

const album = (id: number, title: string, plays = 0, last?: number) =>
  makeItem({
    id,
    kind: "album",
    title,
    parent_title: `${title}'s band`,
    user_state: { position_ms: 0, watched: false, play_count: plays, last_played_at: last },
  });
const hub = (key: string, items: Hub["items"]): Hub => ({ key: `${key}:3`, title: key, library_id: 3, items });

describe("JumpBackIn", () => {
  it("shows the last eight, albums by their artist, and leads to the rest", () => {
    mockApi({});
    const items = [makeItem({ id: 50, kind: "artist", title: "Band" }), ...Array.from({ length: 12 }, (_, i) => album(i + 1, `Album ${i + 1}`))];
    renderWithProviders(<JumpBackIn hub={hub("recently_played", items)} />);
    const tiles = screen.getAllByRole("listitem");
    expect(tiles).toHaveLength(8);
    expect(within(tiles[0]!).getByRole("link")).toHaveAttribute("href", itemUrl(50));
    expect(within(tiles[0]!).getByText("Artist")).toBeInTheDocument();
    expect(within(tiles[1]!).getByText("Album 1's band")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "See all" })).toHaveAttribute("href", expect.stringContaining("list=albums&sort=last_played"));
  });
});

describe("Rediscover", () => {
  it("shows an album at a time, with how much it was played and when last", async () => {
    mockApi({});
    const march = Date.UTC(2026, 2, 15, 12) / 1000;
    renderWithProviders(<Rediscover hub={hub("rediscover", [album(1, "Blue", 42, march), album(2, "Green", 21, march)])} />);
    expect(screen.getByRole("link", { name: "Blue" })).toBeInTheDocument();
    expect(screen.getByText("42 song plays, the last in March 2026")).toBeInTheDocument();
    await userEvent.setup().click(screen.getByRole("button", { name: "Next" }));
    expect(screen.getByRole("link", { name: "Green" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Next" })).toBeDisabled();
  });
});
