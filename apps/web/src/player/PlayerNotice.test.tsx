import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { PlayerNotice } from "./PlayerNotice";

describe("PlayerNotice", () => {
  it("says a notice once, and not again when shown after being hidden", () => {
    const notice = { text: "Speed: 1.5×", n: 1 };
    const { rerender } = render(<PlayerNotice notice={notice} />);
    expect(screen.getByText("Speed: 1.5×")).toBeInTheDocument();
    rerender(<PlayerNotice notice={notice} hidden />);
    expect(screen.queryByText("Speed: 1.5×")).not.toBeInTheDocument();
    rerender(<PlayerNotice notice={notice} />);
    expect(screen.queryByText("Speed: 1.5×")).not.toBeInTheDocument();
  });

  it("doesn't show later what was said while hidden", () => {
    const { rerender } = render(<PlayerNotice notice={null} hidden />);
    rerender(<PlayerNotice notice={{ text: "Subtitles off", n: 1 }} hidden />);
    rerender(<PlayerNotice notice={{ text: "Subtitles off", n: 1 }} />);
    expect(screen.queryByText("Subtitles off")).not.toBeInTheDocument();
  });

  it("says an error as such, in the one live region", () => {
    render(<PlayerNotice notice={{ text: "These subtitles couldn't be loaded.", error: true, n: 1 }} />);
    const region = screen.getByRole("status");
    expect(region).toHaveAttribute("aria-live", "assertive");
    expect(region).toHaveTextContent("These subtitles couldn't be loaded.");
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });
});
