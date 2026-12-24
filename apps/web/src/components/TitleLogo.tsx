import { useEffect, useState, type CSSProperties, type ReactNode } from "react";
import { Link } from "react-router";
import { cn } from "@/lib/cn";
import { titleLogoSize, titleLogoUrl, type LogoBox } from "@/lib/images";
import { themeTone, useTheme } from "@/theme";

/** Where a title logo is drawn: its box on phones, from `sm` and from `xl`, and at most this share of a phone's width. */
export interface LogoPlace {
  box: LogoBox;
  sm?: LogoBox;
  xl?: LogoBox;
  maxVw?: number;
}

/** Home's banner. */
export const BANNER_LOGO: LogoPlace = {
  box: { width: 300, height: 112 },
  sm: { width: 420, height: 140 },
  xl: { width: 520, height: 176 },
  maxVw: 78,
};
/** A movie's or show's page, in place of its heading. */
export const HEADER_LOGO: LogoPlace = { box: { width: 340, height: 96 }, sm: { width: 440, height: 120 }, maxVw: 85 };
/**
 * The show's name above an episode's or a season's heading. Only a little
 * taller than the line of words it replaces, so the heading stays where it
 * was and stays the larger: a common 3:1 wordmark draws 96 × 32.
 */
export const SHOW_LINE_LOGO: LogoPlace = { box: { width: 220, height: 32 } };

/** How long the logo's place stays empty before the title's words show instead. */
export const LOGO_WAIT_MS = 400;
/** How long the logo takes to fade in, or to take the words' place. */
export const LOGO_FADE_MS = 200;

/** Logos that failed to load this session: their titles show as words at once. */
const failed = new Set<string>();

/** The address a title logo is asked for at, at the widest `place` draws it, so a window resized doesn't ask again. */
export function titleLogoSrc(url: string, aspect: number | null | undefined, place: LogoPlace, tone: "dark" | "light"): string {
  const widest = Math.max(...[place.box, place.sm, place.xl].map((box) => (box ? titleLogoSize(aspect, box).width : 0)));
  return titleLogoUrl(url, widest, tone);
}

/** Starts loading a title's logo, for a title about to show (the banner's next), unless it failed before. */
export function preloadTitleLogo(url: string | null | undefined, aspect: number | null | undefined, place: LogoPlace, tone: "dark" | "light") {
  if (!url || failed.has(url)) return;
  new Image().src = titleLogoSrc(url, aspect, place, tone);
}

/** Whether the picture at `src` is in the browser's image cache, decoded and ready to draw now. */
function cached(src: string): HTMLImageElement | null {
  const probe = new Image();
  probe.src = src;
  return probe.complete && probe.naturalWidth > 0 ? probe : null;
}

interface TitleLogoProps {
  /** The item's `logo_url`; without one, the title shows as words. */
  url: string | null | undefined;
  /** The item's `logo_aspect`, if the server has measured it. */
  aspect?: number | null;
  /** The title, shown when there's no logo, and read out by screen readers when there is. */
  title: string;
  place: LogoPlace;
  /** Where the title links to, if it does. */
  to?: string;
  /**
   * On what holds the title: the link, or the logo's place. As a function,
   * it's told whether the logo is what shows, so a link can mark its focus
   * one way around a logo and another under words.
   */
  className?: string | ((logo: boolean) => string | undefined);
}

function classFor(className: TitleLogoProps["className"], logo: boolean): string | undefined {
  return typeof className === "function" ? className(logo) : className;
}

/**
 * A movie's or show's title drawn as its logo, in place of its words, or the
 * words when there is none. The logo's place is kept from its shape while it
 * loads: one already loaded draws at once; another fades in if it comes
 * within 400 ms, else the words show and the logo takes their place when it
 * comes. One that fails leaves the words, for the rest of the session. The
 * words stay in the heading for screen readers.
 */
export function TitleLogo({ url, aspect, title, place, to, className }: TitleLogoProps) {
  const [, setBroken] = useState(0);
  if (!url || failed.has(url)) {
    return to ? (
      <Link to={to} className={classFor(className, false)}>
        {title}
      </Link>
    ) : (
      title
    );
  }
  return (
    <Logo
      key={url}
      url={url}
      aspect={aspect}
      title={title}
      place={place}
      to={to}
      className={className}
      onFail={() => {
        failed.add(url);
        setBroken((n) => n + 1);
      }}
    />
  );
}

/**
 * What shows: `wait`, nothing yet; `logo`; `words`, the logo not there in
 * time; `late`, the logo taking the words' place.
 */
type Phase = "wait" | "logo" | "words" | "late";

function Logo({ url, aspect, title, place, to, className, onFail }: TitleLogoProps & { url: string; onFail: () => void }) {
  const tone = themeTone(useTheme());
  const src = titleLogoSrc(url, aspect, place, tone);
  const [ready] = useState(() => cached(src));
  const [phase, setPhase] = useState<Phase>(ready ? "logo" : "wait");
  const [measured, setMeasured] = useState<number | null>(() => (ready ? ready.naturalWidth / ready.naturalHeight : null));

  useEffect(() => {
    if (phase !== "wait" && phase !== "late") return;
    // Not there in time, the words show; come late, it takes their place once it has faded in.
    const timer = setTimeout(() => setPhase(phase === "wait" ? "words" : "logo"), phase === "wait" ? LOGO_WAIT_MS : LOGO_FADE_MS);
    return () => clearTimeout(timer);
  }, [phase]);

  const shape = aspect ?? measured;
  const size = (box: LogoBox | undefined) => `${titleLogoSize(shape, box ?? place.box).width}px`;
  const base = size(place.box);
  const sm = place.sm ? size(place.sm) : base;
  const style = {
    "--logo-w": base,
    "--logo-w-sm": sm,
    "--logo-w-xl": place.xl ? size(place.xl) : sm,
    aspectRatio: titleLogoSize(shape, place.box).width / titleLogoSize(shape, place.box).height,
    maxWidth: place.maxVw ? `${place.maxVw}vw` : undefined,
  } as CSSProperties;

  const shown = phase === "logo" || phase === "late";
  const content: ReactNode = (
    <>
      <span
        className={cn(
          "[grid-area:1/1] self-end",
          phase === "words" ? null : phase === "late" ? "opacity-0 transition-opacity duration-200 motion-reduce:transition-none" : "sr-only",
        )}
      >
        {title}
      </span>
      <img
        src={src}
        alt=""
        draggable={false}
        decoding="async"
        onLoad={(e) => {
          const img = e.currentTarget;
          if (img.naturalHeight > 0) setMeasured(img.naturalWidth / img.naturalHeight);
          const show = () => setPhase((p) => (p === "wait" ? "logo" : p === "words" ? "late" : p));
          // Drawn once decoded, so it never shows half drawn.
          if (typeof img.decode === "function") img.decode().then(show, show);
          else show();
        }}
        onError={onFail}
        style={style}
        className={cn(
          "pointer-events-none [grid-area:1/1] h-auto w-[var(--logo-w)] self-end object-contain sm:w-[var(--logo-w-sm)] xl:w-[var(--logo-w-xl)]",
          // A halo in the page's color keeps the logo readable on any picture.
          "[filter:drop-shadow(0_2px_16px_color-mix(in_oklab,var(--color-bg)_50%,transparent))]",
          "transition-opacity duration-200 motion-reduce:transition-none",
          shown ? "opacity-100" : "opacity-0",
        )}
      />
    </>
  );
  const root = cn("inline-grid align-bottom", classFor(className, phase !== "words"));
  return to ? (
    <Link to={to} className={root}>
      {content}
    </Link>
  ) : (
    <span className={root}>{content}</span>
  );
}
