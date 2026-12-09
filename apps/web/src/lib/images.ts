import type { Id, ItemSummary } from "@/api/types";

export const IMAGE_BUCKETS = [160, 240, 320, 480, 640, 960, 1280, 1920] as const;

/** Smallest bucket that covers `cssWidth` CSS pixels at the current DPR. */
export function bucketFor(cssWidth: number): number {
  const dpr = typeof window !== "undefined" ? window.devicePixelRatio || 1 : 1;
  const need = Math.ceil(cssWidth * Math.min(dpr, 3));
  return IMAGE_BUCKETS.find((b) => b >= need) ?? Math.max(...IMAGE_BUCKETS);
}

/** Append `w=<bucket>` to an image url returned by the API (which already carries `?v=`). */
export function sizedImage(url: string | null | undefined, cssWidth: number): string | null {
  if (!url) return null;
  const sep = url.includes("?") ? "&" : "?";
  return `${url}${sep}w=${bucketFor(cssWidth)}`;
}

/** The box a title logo is drawn in, in CSS pixels. */
export interface LogoBox {
  width: number;
  height: number;
}

/** The shape a title logo's place takes before the picture says: most are about 3:1. */
export const DEFAULT_LOGO_ASPECT = 3;

/**
 * A title logo's size in its box, the same in every app: a square emblem
 * and an 8:1 wordmark weigh about the same, neither filling the box's
 * width nor its height alone.
 */
export function titleLogoSize(aspect: number | null | undefined, box: LogoBox): LogoBox {
  const a = Math.min(8, Math.max(0.8, aspect && Number.isFinite(aspect) ? aspect : DEFAULT_LOGO_ASPECT));
  const width = Math.min(box.width, box.height * a, Math.sqrt(0.5 * box.width * box.height * a));
  return { width, height: width / a };
}

/** A title logo's url at `cssWidth`, made to show on a page of tone `on`. */
export function titleLogoUrl(url: string, cssWidth: number, on: "dark" | "light"): string {
  return `${sizedImage(url, cssWidth)}&on=${on}`;
}

export type ImageKind = "poster" | "backdrop" | "thumb";

/** Direct image url for an item id (used for parent/grandparent fallbacks). */
export function itemImageUrl(id: Id, kind: ImageKind): string {
  return `/api/items/${id}/images/${kind}`;
}

/** Ordered list of candidate urls for a backdrop: own → show/artist → parent. */
export function backdropCandidates(item: ItemSummary): string[] {
  const out: string[] = [];
  if (item.backdrop_url) out.push(item.backdrop_url);
  if (item.grandparent_id) out.push(itemImageUrl(item.grandparent_id, "backdrop"));
  if (item.parent_id) out.push(itemImageUrl(item.parent_id, "backdrop"));
  return out;
}

/** Ordered list of candidate urls for a poster: own → parent → grandparent. */
export function posterCandidates(item: ItemSummary): string[] {
  const out: string[] = [];
  if (item.poster_url) out.push(item.poster_url);
  if (item.parent_id) out.push(itemImageUrl(item.parent_id, "poster"));
  if (item.grandparent_id) out.push(itemImageUrl(item.grandparent_id, "poster"));
  return out;
}

/**
 * Ordered list of candidate urls for a 16:9 thumb: a movie's backdrop first
 * (its thumb is a frame grab, made on demand), otherwise the own thumb, then
 * the show's backdrop.
 */
export function thumbCandidates(item: ItemSummary): string[] {
  const out: string[] = [];
  if (item.kind === "movie" && item.backdrop_url) out.push(item.backdrop_url);
  if (item.thumb_url) out.push(item.thumb_url);
  if (item.kind === "episode" && item.grandparent_id) out.push(itemImageUrl(item.grandparent_id, "backdrop"));
  if (item.kind !== "episode" && item.backdrop_url && !out.includes(item.backdrop_url)) out.push(item.backdrop_url);
  return out;
}

/** A title's own gradient for its picture's place (packages/placeholder, as every app draws it). */
export { placeholderGradient } from "pley-placeholder";
