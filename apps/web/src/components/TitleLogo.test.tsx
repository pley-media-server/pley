import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MemoryRouter } from "react-router";
import { showTheme } from "@/theme";
import { HEADER_LOGO, LOGO_FADE_MS, LOGO_WAIT_MS, TitleLogo } from "./TitleLogo";

let next = 0;
/** A logo's url no other test has failed. */
const logoUrl = () => `/api/items/${++next}/images/logo?v=1`;

function renderLogo(url: string | null) {
  const view = render(
    <h1>
      <TitleLogo url={url} aspect={3} title="Northern Lights" place={HEADER_LOGO} />
    </h1>,
  );
  return { ...view, img: () => view.container.querySelector("img"), words: () => screen.getByText("Northern Lights") };
}

/** The logo loads, and is decoded where the browser can say. */
async function load(img: HTMLImageElement) {
  await act(async () => {
    fireEvent.load(img);
    await Promise.resolve();
  });
}

describe("TitleLogo", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it("shows the title as words without a logo", () => {
    const { img, words } = renderLogo(null);
    expect(img()).toBeNull();
    expect(words()).not.toHaveClass("sr-only");
    expect(screen.getByRole("heading", { name: "Northern Lights" })).toBeInTheDocument();
  });

  it("keeps the logo's place empty while it loads, then fades it in, the words left for screen readers", async () => {
    const { img, words } = renderLogo(logoUrl());
    expect(img()).toHaveClass("opacity-0");
    expect(img()).toHaveAttribute("alt", "");
    expect(words()).toHaveClass("sr-only");
    await load(img()!);
    expect(img()).toHaveClass("opacity-100", "transition-opacity");
    expect(words()).toHaveClass("sr-only");
    expect(screen.getByRole("heading", { name: "Northern Lights" })).toBeInTheDocument();
  });

  it("shows the words after 400 ms, and the logo in their place when it comes late", async () => {
    const { img, words } = renderLogo(logoUrl());
    act(() => {
      vi.advanceTimersByTime(LOGO_WAIT_MS - 1);
    });
    expect(words()).toHaveClass("sr-only");
    act(() => {
      vi.advanceTimersByTime(1);
    });
    expect(words()).not.toHaveClass("sr-only");
    expect(img()).toHaveClass("opacity-0");

    await load(img()!);
    // One cross-fade: the logo in, the words out, then left for screen readers.
    expect(img()).toHaveClass("opacity-100");
    expect(words()).toHaveClass("opacity-0");
    act(() => {
      vi.advanceTimersByTime(LOGO_FADE_MS);
    });
    expect(words()).toHaveClass("sr-only");
  });

  it("shows the words at once when the logo fails, and again for the rest of the session", () => {
    const url = logoUrl();
    const first = renderLogo(url);
    fireEvent.error(first.img()!);
    expect(first.img()).toBeNull();
    expect(first.words()).not.toHaveClass("sr-only");
    first.unmount();

    const again = renderLogo(url);
    expect(again.img()).toBeNull();
    expect(again.words()).not.toHaveClass("sr-only");
  });

  it("styles a link by what shows: the words, or the logo", async () => {
    const url = logoUrl();
    const link = () => screen.getByRole("link");
    const view = render(
      <MemoryRouter>
        <TitleLogo
          url={url}
          aspect={3}
          title="Northern Lights"
          place={HEADER_LOGO}
          to="/item/1"
          className={(logo) => (logo ? "as-logo" : "as-words")}
        />
      </MemoryRouter>,
    );
    act(() => {
      vi.advanceTimersByTime(LOGO_WAIT_MS);
    });
    expect(link()).toHaveClass("as-words");
    await load(view.container.querySelector("img")!);
    expect(link()).toHaveClass("as-logo");
  });

  it("draws a logo already loaded at once", () => {
    vi.spyOn(HTMLImageElement.prototype, "complete", "get").mockReturnValue(true);
    vi.spyOn(HTMLImageElement.prototype, "naturalWidth", "get").mockReturnValue(600);
    vi.spyOn(HTMLImageElement.prototype, "naturalHeight", "get").mockReturnValue(200);
    const { img, words } = renderLogo(logoUrl());
    expect(img()).toHaveClass("opacity-100");
    expect(words()).toHaveClass("sr-only");
  });

  it("asks for the logo made for the page's tone", () => {
    const url = logoUrl();
    const dark = renderLogo(url);
    expect(dark.img()?.getAttribute("src")).toMatch(/&w=\d+&on=dark$/);
    dark.unmount();
    act(() => showTheme("starlight"));
    try {
      expect(renderLogo(url).img()?.getAttribute("src")).toMatch(/&on=light$/);
    } finally {
      act(() => showTheme("midnight"));
    }
  });
});
