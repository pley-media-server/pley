import { useEffect, useLayoutEffect, useState } from "preact/hooks";
import type { ItemSummary } from "../../api/types";
import { useUi, type Ui } from "../context";
import { bucket, sized } from "../images";

/**
 * A movie's or show's title drawn as its logo, in place of its name on
 * Home's hero and the title's page, as every app draws it. The rules below
 * are pinned by test/fixtures/title-logo.json for both Samsung apps.
 */

/** The slot a logo not measured yet takes, as width ÷ height. */
export const LOGO_FALLBACK_ASPECT = 3;
const MIN_ASPECT = 0.8;
const MAX_ASPECT = 8;
/** How long the slot stays empty for a logo before the title's text shows. */
export const LOGO_WAIT_MS = 400;
/** A logo in by then fades in over the empty slot. */
const FADE_MS = 150;
/** A logo later than that cross-fades with the text. */
const CROSS_FADE_MS = 200;

/** A logo's width ÷ height as it is drawn: unmeasured is 3:1, and nothing is narrower than 0.8 or wider than 8. */
export function logoAspect(aspect: number | null | undefined): number {
  const a = typeof aspect === "number" && isFinite(aspect) && aspect > 0 ? aspect : LOGO_FALLBACK_ASPECT;
  return Math.min(MAX_ASPECT, Math.max(MIN_ASPECT, a));
}

/**
 * A logo's size in a `maxW` × `maxH` box, whole px: as wide as the box's
 * area allows at half of it, so a square emblem and a wide wordmark weigh
 * about the same, never wider or taller than the box.
 */
export function logoBox(aspect: number | null | undefined, maxW: number, maxH: number): { w: number; h: number } {
  const a = logoAspect(aspect);
  const w = Math.min(maxW, maxH * a, Math.sqrt(0.5 * maxW * maxH * a));
  return { w: Math.round(w), h: Math.round(w / a) };
}

/** The width a logo is asked for at, in the box's units: as drawn, or the box's whole width while its shape isn't known. */
export function logoAskWidth(aspect: number | null | undefined, maxW: number, maxH: number): number {
  const known = typeof aspect === "number" && isFinite(aspect) && aspect > 0;
  return known ? logoBox(aspect, maxW, maxH).w : maxW;
}

/** A logo's address for a picture `px` wide, drawn on a dark or a light screen (the server turns one that would vanish around). */
export function logoAddress(logoUrl: string, px: number, dark: boolean, cap = 1920): string {
  return `${sized(logoUrl, bucket(px, cap))}&on=${dark ? "dark" : "light"}`;
}

/**
 * How a logo comes in: one in memory at once; one in before the text
 * showed fades in alone, a later one cross-fades with the text; at once
 * with less motion.
 */
export function logoArrival(cached: boolean, ms: number, reduced: boolean): { fadeMs: number; fromText: boolean } {
  if (cached) return { fadeMs: 0, fromText: false };
  const fromText = ms >= LOGO_WAIT_MS;
  return { fadeMs: reduced ? 0 : fromText ? CROSS_FADE_MS : FADE_MS, fromText };
}

/** The TV heroes' title box (Home's and a title's page): the 72 px the name's two lines sit in. */
export const HERO_LOGO_BOX = { w: 464, h: 72 } as const;

/** The full address of `item`'s logo in a box, on this screen; `null` without one. */
export function logoUrlOf(ui: Pick<Ui, "api" | "images" | "scale">, item: Pick<ItemSummary, "logo_url" | "logo_aspect">, box: { w: number; h: number }, dark: boolean): string | null {
  if (!item.logo_url) return null;
  const px = logoAskWidth(item.logo_aspect, box.w, box.h) * ui.scale;
  return ui.api.url(logoAddress(item.logo_url, px, dark, ui.images.cap));
}

/** Logos that couldn't be had or drawn this session: their titles show as text from then on. */
const failed = new Set<string>();

/** wait: the empty slot; late: the name in the slot; text: the name alone (no logo, or it failed); logo: the logo. */
type Phase = "wait" | "late" | "text" | "logo";

interface Shown {
  key: string | null;
  phase: Phase;
  objectUrl: string | null;
  fadeMs: number;
  fromText: boolean;
  /** The logo's own width ÷ height, once drawn, when the server hadn't measured it. */
  natural: number | null;
}

function initial(ui: Ui, url: string | null): Shown {
  const ready = url && !failed.has(url) && !ui.images.isMissing(url) ? ui.images.ready(url) : null;
  if (ready) return { key: url, phase: "logo", objectUrl: ready, fadeMs: 0, fromText: false, natural: null };
  const none = !url || failed.has(url) || ui.images.isMissing(url);
  return { key: url, phase: none ? "text" : "wait", objectUrl: null, fadeMs: 0, fromText: false, natural: null };
}

/**
 * A title's name, or its logo in its place (`item.logo_url`), bottom-left
 * in its box: the slot kept from the logo's shape while it loads, for up
 * to 400 ms, then the name at the slot's foot until the logo comes (so
 * nothing below moves); the name alone, at once, for one that fails. The name stays under the logo for screen readers. The last
 * title's logo is never shown with the next title's name: all is kept by
 * the logo's address.
 */
export function TitleLogo(p: {
  item: Pick<ItemSummary, "logo_url" | "logo_aspect">;
  title: string;
  /** The name's classes (its type and lines). */
  textClass: string;
  box: { w: number; h: number };
  /** Drawn on a dark screen: the theme is dark. */
  dark: boolean;
  /** Called once the name takes the logo's place, or the logo the name's: what follows may have moved. */
  onSwap?: () => void;
}) {
  const ui = useUi();
  const url = logoUrlOf(ui, p.item, p.box, p.dark);
  const [state, setState] = useState<Shown>(() => initial(ui, url));
  const shown = state.key === url ? state : initial(ui, url);
  const reduced = ui.reducedMotion || ui.tier === "low";
  useLayoutEffect(() => p.onSwap?.(), [url, shown.phase]);

  useEffect(() => {
    const start = initial(ui, url);
    setState((s) => (s.key === url ? s : start));
    if (!url || start.phase === "text") return;
    let live = true;
    const asked = Date.now();
    const cached = start.phase === "logo";
    // Not in by 400 ms: the name shows, and the logo cross-fades in when it comes.
    const wait = cached
      ? 0
      : window.setTimeout(() => {
          if (live) setState((s) => (s.key === url && s.phase === "wait" ? { ...s, phase: "late" } : s));
        }, LOGO_WAIT_MS);
    const give = () => {
      failed.add(url);
      clearTimeout(wait);
      if (live) setState((s) => (s.key === url ? { ...s, phase: "text", objectUrl: null } : s));
    };
    const release = ui.images.load(url, (objectUrl) => {
      if (!live || cached) return;
      if (!objectUrl) {
        give();
        return;
      }
      decoded(objectUrl, () => {
        if (!live) return;
        clearTimeout(wait);
        const arrival = logoArrival(false, Date.now() - asked, reduced);
        setState((s) => (s.key === url ? { ...s, phase: "logo", objectUrl, fadeMs: arrival.fadeMs, fromText: arrival.fromText && s.phase === "late" } : s));
      }, give);
    });
    return () => {
      live = false;
      clearTimeout(wait);
      release();
    };
  }, [url]);

  const text = (behind: boolean, fade: number) => (
    <div
      class={`${p.textClass} title-logo-text${behind ? " behind" : ""}${fade ? " title-logo-out" : ""}`}
      style={fade ? `animation-duration:${fade}ms` : undefined}
    >
      {p.title}
    </div>
  );
  if (!url || shown.phase === "text") return text(false, 0);
  const box = logoBox(p.item.logo_aspect ?? shown.natural, p.box.w, p.box.h);
  if (shown.phase === "wait") {
    return (
      <div class="title-logo" style={`height:${box.h}px`}>
        {text(true, 0)}
      </div>
    );
  }
  if (shown.phase === "late") {
    return (
      <div class="title-logo title-logo-late" style={`min-height:${box.h}px`}>
        {text(false, 0)}
      </div>
    );
  }
  return (
    <div class="title-logo">
      {text(true, shown.fromText ? shown.fadeMs : 0)}
      <img
        class={`title-logo-img${shown.fadeMs ? " title-logo-in" : ""}`}
        style={`width:${box.w}px;height:${box.h}px${shown.fadeMs ? `;animation-duration:${shown.fadeMs}ms` : ""}`}
        src={shown.objectUrl ?? undefined}
        alt=""
        draggable={false}
        decoding="async"
        onLoad={(e) => {
          // Not measured by the server: its own shape, once it is in.
          if (p.item.logo_aspect) return;
          const img = e.currentTarget as HTMLImageElement;
          if (img.naturalWidth > 0 && img.naturalHeight > 0) {
            const natural = img.naturalWidth / img.naturalHeight;
            setState((s) => (s.key === url && s.natural !== natural ? { ...s, natural } : s));
          }
        }}
        onError={() => {
          if (!url) return;
          failed.add(url);
          setState((s) => (s.key === url ? { ...s, phase: "text", objectUrl: null } : s));
        }}
      />
    </div>
  );
}

/** Calls `then` once the picture at `url` is decoded (img.decode, Chromium 64), else once loaded; `fail` when it can't be. */
function decoded(url: string, then: () => void, fail: () => void): void {
  const img = new Image();
  img.src = url;
  if (typeof img.decode === "function") {
    img.decode().then(then, fail);
  } else if (img.complete && img.naturalWidth > 0) {
    then();
  } else {
    img.onload = () => then();
    img.onerror = () => fail();
  }
}

/** Forgets the logos that failed (tests). */
export function forgetFailedLogos(): void {
  failed.clear();
}
