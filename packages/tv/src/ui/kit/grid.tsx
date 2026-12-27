import type { ComponentChildren } from "preact";
import { useLayoutEffect, useRef, useState } from "preact/hooks";
import { useUi } from "../context";
import { nudge, type Dir } from "../focus";
import { FocusWatch, G } from "./focusable";
import { GUTTER } from "./row";
import { TILES, type TileKind } from "./tile";

/** Between a caption and the next row's wells (the grid's own gap, tighter than a page's rows). */
export const GRID_ROW_GAP = 20;
const CAPTION_BLOCK = 14 + 34;
/** Between the last row of cards and the first tiles' wells, which grow with focus. */
const CARDS_GAP = 28;
/** The grid's right edge leaves room for the A–Z jump: 960 − 48 − 40 − 14. */
export const GRID_END = 858;

/** How many columns of `kind` fit between x 96 and the grid's end (7 posters, 5 squares). */
export function gridColumns(kind: TileKind): number {
  const { w } = TILES[kind];
  return Math.max(1, Math.floor((GRID_END - GUTTER + 14) / (w + 14)));
}

export function gridPitch(kind: TileKind): number {
  return TILES[kind].h + CAPTION_BLOCK + GRID_ROW_GAP;
}

export interface GridProps {
  kind: TileKind;
  /** Cells: one per position, loaded or not. */
  count: number;
  columns?: number;
  /** The y the focused row's wells sit at. */
  top: number;
  /** The y the grid's content may draw from (above it, the page's header). */
  clipTop: number;
  /** One cell; `place.onFocus` must reach its focusable element. */
  cell: (index: number, place: { onFocus: (el: HTMLElement) => void; priority: number }) => ComponentChildren;
  /** The position to focus when the grid is entered and has nothing to come back to. */
  enterAt?: number;
  onFocusIndex?: (index: number) => void;
  /** Right from the last column (the A–Z jump). */
  onRightEdge?: (index: number) => boolean;
  /** Focus moved to this position by the page (a letter jump): the grid scrolls there. */
  focusTo?: { index: number; n: number } | null;
  /** Rows the grid starts scrolled to (Back to the page). */
  startIndex?: number;
  bottomPad?: number;
  /** A hero spanning the full first row, `heroHeight` tall (a collection's page). */
  hero?: ComponentChildren;
  heroHeight?: number;
  /**
   * Cells before the tiles that are cards, in rows of their own (a folder's folders): the first
   * `count` of the positions. A grid has a hero or cards, not both.
   */
  cards?: { count: number; columns: number; w: number; h: number; gap: number };
}

/**
 * A grid of tiles (TvPosterGrid): rows of 7 posters or 5 squares from x 96;
 * the focused row's wells stay at the grid's top line and the rows slide
 * under it. Only the rows near the screen are drawn, so a library of
 * thousands moves as lightly as one of ten. What the pointer focuses
 * leaves the grid where it is, but for a row cut off at an edge (`nudge`).
 */
export function PosterGrid(p: GridProps) {
  const ui = useUi();
  const spec = TILES[p.kind];
  const cols = p.columns ?? gridColumns(p.kind);
  const pitch = gridPitch(p.kind);
  const cards = p.cards && p.cards.count > 0 ? p.cards : null;
  const cardCount = cards ? cards.count : 0;
  const cardRows = cards ? Math.ceil(cardCount / cards.columns) : 0;
  const cardPitch = cards ? cards.h + cards.gap : 0;
  const cardsH = cards ? cardRows * cardPitch - cards.gap : 0;
  const rows = Math.ceil((p.count - cardCount) / cols);
  const heroH = p.hero ? p.heroHeight ?? 0 : 0;
  const [focused, setFocused] = useState(p.startIndex ?? p.enterAt ?? 0);
  const [inHero, setInHero] = useState(!!p.hero && p.startIndex === undefined);
  /** Where the pointer left the grid, until a key moves focus in it. */
  const [held, setHeld] = useState<number | null>(null);
  /** The first row of tiles, under the hero or the cards. */
  const tilesY = heroH ? heroH + GRID_ROW_GAP : cards ? cardsH + CARDS_GAP : 0;
  // Rows' wells in the content, from its top; the content slides by `t`.
  const rowY = (r: number) => tilesY + r * pitch;
  /** The row of tiles a position is in; before the first, for a card. */
  const rowOf = (i: number) => (i < cardCount ? -1 : Math.floor((i - cardCount) / cols));
  /** From where to where a position's row reaches in the content. */
  const span = (i: number): [number, number] => {
    if (cards && i < cardCount) {
      const y = Math.floor(i / cards.columns) * cardPitch;
      return [y, y + cards.h];
    }
    const y = rowY(rowOf(i));
    return [y, y + spec.h + CAPTION_BLOCK];
  };
  const at = Math.min(focused, Math.max(0, p.count - 1));
  const row = rowOf(at);
  const contentH = rows ? rowY(rows - 1) + spec.h + CAPTION_BLOCK + (p.bottomPad ?? 41) : cards ? cardsH + (p.bottomPad ?? 41) : heroH;
  const restT = heroH ? 0 : p.top - p.clipTop;
  const minT = Math.min(restT, 540 - p.clipTop - contentH);
  const t = held ?? (inHero ? 0 : Math.max(minT, Math.min(restT, p.top - p.clipTop - span(at)[0])));
  const shown = useRef(t);
  shown.current = t;
  const visible = Math.ceil((540 - p.clipTop) / pitch) + 1;
  const firstRow = Math.max(0, Math.floor((-t - tilesY) / pitch) - 1);
  const lastRow = Math.min(rows, firstRow + visible + 2);
  const content = useRef<HTMLDivElement>(null);
  const group = useRef<HTMLElement | null>(null);
  const cardGroup = useRef<HTMLElement | null>(null);
  const focusedEl = useRef<HTMLElement | null>(null);

  const place = (i: number) => ({
    onFocus: (el: HTMLElement) => {
      focusedEl.current = el;
      setFocused(i);
      setInHero(false);
      if (ui.focus.byPointer) {
        // The content shows from -t to -t + (540 − clipTop): the cell's row comes in whole, if it is cut off.
        const [top, foot] = span(i);
        setHeld(-nudge(-shown.current, top, foot, 0, 540 - p.clipTop, -restT, -minT));
      } else setHeld(null);
      p.onFocusIndex?.(i);
    },
    priority: Math.abs(rowOf(i) - row),
  });

  const cardCells: ComponentChildren[] = [];
  if (cards) {
    const first = Math.max(0, Math.floor(-t / cardPitch) - 1);
    const last = Math.min(cardCount, (first + Math.ceil((540 - p.clipTop) / cardPitch) + 3) * cards.columns);
    for (let i = first * cards.columns; i < last; i++) {
      const left = GUTTER + (i % cards.columns) * (cards.w + cards.gap);
      cardCells.push(
        <div key={i} class="grid-slot" data-index={i} style={`left:${left}px;top:${span(i)[0]}px`}>
          {p.cell(i, place(i))}
        </div>,
      );
    }
  }
  const cells: ComponentChildren[] = [];
  for (let r = firstRow; r < lastRow; r++) {
    for (let c = 0; c < cols; c++) {
      const i = cardCount + r * cols + c;
      if (i >= p.count) break;
      cells.push(
        // The cells' box comes after the hero in the content, so a slot's top is counted from under it.
        <div key={i} class="grid-slot" data-index={i} style={`left:${GUTTER + c * (spec.w + 14)}px;top:${rowY(r) - heroH}px`}>
          {p.cell(i, place(i))}
        </div>,
      );
    }
  }

  // A cell that changed under focus (its page arrived, its item went): the one now at that position.
  useLayoutEffect(() => {
    const was = focusedEl.current;
    if (!was || was.isConnected || ui.focus.current !== was || !content.current || !p.count) return;
    const el = content.current.querySelector<HTMLElement>(`[data-index="${at}"] [data-f]`);
    if (el) ui.focus.focus(el, ui.focus.byPointer);
  });

  // A jump: the target's row comes up, then the target takes focus.
  useLayoutEffect(() => {
    if (!p.focusTo) return;
    setFocused(p.focusTo.index);
    setInHero(false);
    setHeld(null);
  }, [p.focusTo?.n]);
  useLayoutEffect(() => {
    if (!p.focusTo || !content.current) return;
    const el = content.current.querySelector<HTMLElement>(`[data-index="${p.focusTo.index}"] [data-f]`);
    if (el) ui.focus.focus(el);
  }, [p.focusTo?.n, focused]);

  const onEdge = (dir: Dir, from: HTMLElement) => {
    if (dir === "right" && p.onRightEdge) {
      const slot = from.closest("[data-index]");
      const i = slot ? Number(slot.getAttribute("data-index")) : focused;
      if ((i - cardCount) % cols === cols - 1 || i === p.count - 1) return p.onRightEdge(i);
    }
    return dir === "right";
  };

  /** Between the cards and the tiles: the first cell of `g` from `lo` up to `hi` whose middle is straight over or under `from`, else the nearest. */
  const across = (g: HTMLElement, from: DOMRect, lo: number, hi: number): HTMLElement | null => {
    let best: HTMLElement | null = null;
    let bestD = Infinity;
    for (let i = lo; i < hi; i++) {
      const el = g.querySelector<HTMLElement>(`[data-index="${i}"] [data-f]`);
      if (!el) continue;
      const r = el.getBoundingClientRect();
      const x = r.left + r.width / 2;
      const d = Math.max(0, from.left - x, x - from.right);
      if (d < bestD) {
        bestD = d;
        best = el;
      }
    }
    return best;
  };

  const tiles = (
    <G
      kind="grid"
      columns={cols}
      restore
      class="grid-cells"
      onEdge={onEdge}
      onEnter={(dir, from) => {
        const g = group.current;
        if (!g) return null;
        if (cards && from && dir === "down") return across(g, from, cardCount, Math.min(p.count, cardCount + cols));
        if (ui.focus.rememberedIn(g)) return null;
        if (p.enterAt !== undefined) return g.querySelector<HTMLElement>(`[data-index="${p.enterAt}"] [data-f]`);
        return from ? null : g.querySelector<HTMLElement>("[data-f]");
      }}
      elRef={(el) => (group.current = el)}
    >
      {cells}
    </G>
  );

  return (
    <div class="grid-viewport" style={`top:${p.clipTop}px`}>
      <div ref={content} class="grid-content" style={`transform:translateY(${t}px)`}>
        {p.hero && (
          <div class="grid-hero" style={`height:${heroH}px`}>
            <FocusWatch
              onFocus={() => {
                setInHero(true);
                if (!ui.focus.byPointer) setHeld(null);
              }}
            >
              {p.hero}
            </FocusWatch>
          </div>
        )}
        {cards ? (
          <G kind="col">
            <G
              kind="grid"
              columns={cards.columns}
              restore
              class="grid-cells"
              onEdge={(dir) => dir === "right"}
              onEnter={(dir, from) => {
                const g = cardGroup.current;
                return g && from && dir === "up" ? across(g, from, (cardRows - 1) * cards.columns, cardCount) : null;
              }}
              elRef={(el) => (cardGroup.current = el)}
            >
              {cardCells}
            </G>
            {tiles}
          </G>
        ) : (
          tiles
        )}
      </div>
    </div>
  );
}
