import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { makeItem } from "@/test/fixtures";
import { UpNext } from "./UpNext";

describe("UpNext", () => {
  const next = makeItem({ id: 9, kind: "episode", title: "Second" });

  it("says Shuffle picked the next episode while shuffle is on", () => {
    render(<UpNext next={next} paused shuffled onPlay={vi.fn()} onCancel={vi.fn()} />);
    expect(screen.getByText("Shuffle on")).toBeInTheDocument();
  });

  it("says nothing of Shuffle otherwise", () => {
    render(<UpNext next={next} paused onPlay={vi.fn()} onCancel={vi.fn()} />);
    expect(screen.queryByText("Shuffle on")).not.toBeInTheDocument();
  });
});
