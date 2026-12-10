import { useSignal, type Signal } from "@preact/signals";
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";
import type { Hub, ItemDetail, ItemSummary, Library, LibrarySort } from "../../api/types";
import { cardSubtitle, episodeLabel, formatRuntime, formatTimeLeft, isInProgress, isPlayableVideo } from "../../format/format";
import { t } from "../../i18n";
import { useUi } from "../context";
import { artCandidates } from "../kit/art";
import { Backdrop, backdropUrls, useRested } from "../kit/backdrop";
import { Pill, Round } from "../kit/buttons";
import { G } from "../kit/focusable";
import { Row, rowHeight, SectionPage, type Section } from "../kit/row";
import { SeeAllTile, Tile, TILES, type TileKind } from "../kit/tile";
import { HERO_LOGO_BOX, logoUrlOf, TitleLogo } from "../kit/title-logo";
import type { Entry, PageKey } from "../shell/navigator";
import { drawnDark, failedTitle, Message, MetaLine, problem, useApp } from "./common";
import { inMyList, pageOf, playItem, prefetchPlayback, setInMyList, setWatched } from "./item-actions";

/** A row's tiles (rowShape): Continue Watching wide, music square, episodes wide, the rest posters. */
export function rowKind(hub: Hub, musicLibraries: number[]): TileKind {
  if (hub.key.indexOf("continue") === 0) return "landscape";
  if (hub.library_id !== null && musicLibraries.indexOf(hub.library_id) >= 0) return "square";
  const first = hub.items[0];
  if (first?.kind === "episode") return "landscape";
  if (first && (first.kind === "artist" || first.kind === "album" || first.kind === "track")) return "square";
  return "poster";
}

/**
 * The page a row's See all opens (apps/web's HubRow): the collection it
 * shows, or the merged page of the several of one title it shows; `null`
 * for a row of none (Continue Watching, My List, or a server older than
 * collections' rows).
 */
export function collectionOf(hub: Hub): PageKey | null {
  const ids = hub.collection_ids ?? [];
  if (ids.length === 0) return null;
  return ids.length === 1 ? { name: "collection", id: ids[0]! } : { name: "mergedCollection", ids };
}

/** Whether a row offers "See all" of its library: the library's newest, newly released or top rated. */
export function seeAllOf(hub: Hub): number | null {
  if (hub.library_id === null) return null;
  return seeAllSort(hub) ? hub.library_id : null;
}

/** The sort "See all" shows a row's library in, as the row lists it (newest or highest first), as on the web. */
export function seeAllSort(hub: Hub): LibrarySort | null {
  if (hub.key.indexOf("recently_added") === 0) return "added";
  if (hub.key.indexOf("recently_released") === 0) return "release";
  if (hub.key.indexOf("top_rated") === 0) return "rating";
  return null;
}

/** The hero: the first of Continue Watching, else the newest video, else the newest item. */
export function heroOf(hubs: Hub[]): ItemSummary | null {
  const cw = hubs.filter((h) => h.key.indexOf("continue") === 0)[0];
  if (cw && cw.items[0]) return cw.items[0];
  let best: ItemSummary | null = null;
  let bestAny: ItemSummary | null = null;
  for (const h of hubs) {
    for (const i of h.items) {
      if (!bestAny || i.added_at > bestAny.added_at) bestAny = i;
      if (isPlayableVideo(i.kind) && (!best || i.added_at > best.added_at)) best = i;
    }
  }
  return best ?? bestAny;
}

/** How many titles the hero takes turns showing. */
export const FEATURED_COUNT = 6;

/** A title the hero features, and why: new in its library, or on My List. */
export interface Featured {
  item: ItemSummary;
  fromList: boolean;
}

const hasArt = (i: ItemSummary) => (i.kind === "movie" || i.kind === "show") && !!i.backdrop_url;

/**
 * The titles the hero features, as the web's banner picks them
 * (apps/web/src/lib/featured.ts, Android's featuredOf): the newest
 * unwatched movies and shows with a backdrop, taken in turn from each
 * library's Recently Added, then from My List when that is too few; the
 * newest watched ones when everything has been watched.
 * test/fixtures/featured.json pins it for both Samsung apps.
 */
export function featuredOf(hubs: Hub[], count = FEATURED_COUNT): Featured[] {
  const picked = pickFeatured(hubs, count, (i) => hasArt(i) && !i.user_state.watched);
  return picked.length ? picked : pickFeatured(hubs, count, hasArt);
}

function pickFeatured(hubs: Hub[], count: number, featurable: (i: ItemSummary) => boolean): Featured[] {
  const sources = hubs.filter((h) => h.key.indexOf("recently_added") === 0).map((h) => h.items.filter(featurable));
  const picked: Featured[] = [];
  const seen: Record<number, true> = {};
  const take = (item: ItemSummary, fromList: boolean) => {
    if (seen[item.id] || picked.length >= count) return;
    seen[item.id] = true;
    picked.push({ item, fromList });
  };
  for (let i = 0; picked.length < count && sources.some((s) => i < s.length); i++) {
    for (const s of sources) {
      const item = s[i];
      if (item) take(item, false);
    }
  }
  for (const i of hubs.filter((h) => h.key === "my_list")[0]?.items ?? []) if (featurable(i)) take(i, true);
  return picked;
}

/** Why a featured title is there: "New in Movies", "New" without its library's name, "On your list". */
export function featuredLabel(f: Featured, libraries: Library[] | null): string {
  if (f.fromList) return t("browse.home.featured.onList");
  const library = (libraries ?? []).filter((l) => l.id === f.item.library_id)[0]?.name;
  return library ? t("browse.home.featured.newIn", { library }) : t("browse.home.featured.new");
}

/** What the hero and the info block say of an item (homeInfo). */
export function homeInfo(item: ItemSummary, detail: ItemDetail | null) {
  const episode = item.kind === "episode";
  let runtime = "";
  if (item.kind === "movie" || episode) runtime = formatRuntime(item.duration_ms);
  else {
    runtime = cardSubtitle(item);
    if (item.kind === "show" && item.year && runtime === String(item.year)) runtime = "";
  }
  return {
    title: episode ? item.grandparent_title || item.title : item.title,
    context: episode ? [episodeLabel(item.parent_index, item.index), item.title].filter(Boolean).join(" · ") : "",
    runtime,
    summary: (detail?.summary ?? item.summary ?? "").trim(),
    timeLeft: isInProgress(item) ? formatTimeLeft(item.user_state.position_ms, item.duration_ms) : "",
    inProgress: isInProgress(item),
    watched: item.user_state.watched,
  };
}

/** An item's details when the app has them, fetched when it doesn't; `null` until then. */
export function useDetail(id: number | null): ItemDetail | null {
  const app = useApp();
  const [detail, setDetail] = useState<ItemDetail | null>(id !== null ? app.cachedItem(id) : null);
  useEffect(() => {
    if (id === null) {
      setDetail(null);
      return;
    }
    const cached = app.cachedItem(id);
    setDetail(cached);
    if (cached) return;
    let live = true;
    app.item(id).then(
      (d) => live && setDetail(d),
      () => undefined,
    );
    return () => {
      live = false;
    };
  }, [id, app.changes.value]);
  return detail && detail.id === id ? detail : null;
}

const HERO_H = 356;
const ROWS_ANCHOR = 172;
/** How long each featured title stays in the hero while nothing is pressed: the web's banner's. */
const TURN_MS = 9_000;

/**
 * Home (TvHome): the hero (the featured titles, taking turns, else
 * Continue Watching's first), the rows under it, the backdrop of what
 * focus rests on. Drawn at once from what was saved, then from the server.
 */
export function HomeScreen(p: { entry: Entry }) {
  const app = useApp();
  const hubs = app.home.value;
  const error = app.homeError.value;
  const libraries = app.libraries.value;
  useEffect(() => {
    void app.loadHome();
    if (!app.me.value || !app.libraries.value) void app.loadAccount().catch(() => undefined);
  }, []);
  const [slow, setSlow] = useState(false);
  useEffect(() => {
    const t = setTimeout(() => setSlow(true), 300);
    return () => clearTimeout(t);
  }, []);
  const rows = (hubs ?? []).filter((h) => h.items.length > 0);
  if (!hubs) {
    if (libraries && !libraries.length) return <Message title={t("browse.home.noLibraries")} body={t("browse.home.noLibrariesHint")} />;
    if (error) {
      return (
        <Message
          title={failedTitle(error, t("browse.home.cantLoad"))}
          body={problem(error)}
          action={{ label: t("common.actions.retry"), icon: "refresh-cw", onSelect: () => void app.loadHome() }}
        />
      );
    }
    return slow ? <HomeSkeleton /> : null;
  }
  if (!rows.length) {
    if (libraries && !libraries.length) return <Message title={t("browse.home.noLibraries")} body={t("browse.home.noLibrariesHint")} />;
    const scanning = (libraries ?? []).some((l) => l.scanning);
    return scanning ? (
      <Message title={t("browse.home.scanning")} body={t("browse.home.scanningHint")} />
    ) : (
      <Message title={t("browse.home.empty")} body={t("browse.home.emptyHint")} />
    );
  }
  return <HomeRows entry={p.entry} rows={rows} />;
}

/** After the rows' first frame and their first pictures, about. */
const PROBE_AFTER_MS = 1_000;

function HomeRows(p: { entry: Entry; rows: Hub[] }) {
  const app = useApp();
  const ui = useUi();
  const entry = p.entry;
  const rows = p.rows;
  const music = (app.libraries.value ?? []).filter((l) => l.kind === "music").map((l) => l.id);
  // The hero takes turns through the featured titles; without any, it is Continue Watching's first and stays.
  const featured = featuredOf(rows);
  const fallback = heroOf(rows);
  const heroes: { item: ItemSummary; label: string | null }[] = featured.length
    ? featured.map((f) => ({ item: f.item, label: featuredLabel(f, app.libraries.value) }))
    : fallback
      ? [{ item: fallback, label: null }]
      : [];
  const [turn, setTurn] = useState<number>((entry.state.turn as number | undefined) ?? 0);
  const current = heroes.length ? heroes[turn % heroes.length]! : null;
  const hero = current?.item ?? null;
  const [inRows, setInRows] = useState<boolean>(!!entry.state.inRows);
  // The tile focus is on: only the backdrop and the info block read it, so a move draws neither the page nor its rows again.
  const focused = useSignal<ItemSummary | null>(null);
  const heroDetail = useDetail(hero?.id ?? null);
  const rowIndex = (entry.state.rowIndex as Record<string, number> | undefined) ?? {};
  entry.state.rowIndex = rowIndex;

  // The TV's capabilities once the rows are drawn (as Android warms its probe then): a first Play has them.
  useEffect(() => {
    const t = setTimeout(() => void app.caps(), PROBE_AFTER_MS);
    return () => clearTimeout(t);
  }, []);

  // Details of the first three in Continue Watching, ahead of a press, and of every featured title: turning to one shows it whole.
  useEffect(() => {
    const cw = rows.filter((h) => h.key.indexOf("continue") === 0)[0];
    const ahead = [...(cw?.items ?? []).slice(0, 3), ...featured.map((f) => f.item)];
    for (const i of ahead) if (!app.cachedItem(i.id)) void app.item(i.id).catch(() => undefined);
  }, []);

  // The hero's turns: every TURN_MS while no key is pressed (each press starts the time over),
  // not in the rows nor with less motion. Right from its last button turns it too.
  const lastKey = useRef(0);
  useEffect(
    () =>
      ui.input.push(() => {
        lastKey.current = Date.now();
        return false;
      }),
    [],
  );
  const [focusPlay, setFocusPlay] = useState(0);
  const next = (toPlay: boolean) => {
    setTurn((n) => {
      entry.state.turn = n + 1;
      return n + 1;
    });
    if (toPlay) setFocusPlay((n) => n + 1);
  };
  useLayoutEffect(() => {
    if (!focusPlay) return;
    const play = document.querySelector<HTMLElement>('.home [data-fid="hero/play"]');
    if (play) ui.focus.focus(play);
  }, [focusPlay]);
  // The next title's backdrop and logo come ahead of its turn: it is shown whole, never beside the last one's.
  const coming = heroes.length > 1 ? heroes[(turn + 1) % heroes.length]!.item : null;
  useEffect(() => {
    if (!coming) return;
    const backdrop = backdropUrls(ui, artCandidates(coming, "backdrop"))[0];
    if (backdrop) ui.images.prefetch(backdrop);
    const logo = logoUrlOf(ui, coming, HERO_LOGO_BOX, drawnDark(app));
    if (logo) ui.images.prefetch(logo);
  }, [coming?.id]);
  useEffect(() => {
    if (inRows || heroes.length < 2 || ui.reducedMotion) return;
    let since = Math.max(lastKey.current, Date.now());
    let timer = 0;
    const wait = () => {
      timer = window.setTimeout(() => {
        if (lastKey.current > since) {
          since = lastKey.current;
          wait();
          return;
        }
        // Its buttons may not be the last one's (From start): focus starts again on Play.
        const shown = document.querySelector(".home .hero");
        next(!!(shown && ui.focus.current && shown.contains(ui.focus.current)));
      }, Math.max(0, since + TURN_MS - Date.now()));
    };
    wait();
    return () => clearTimeout(timer);
  }, [turn, inRows, heroes.length]);

  // Back from the rows: the page goes back to its hero (focus on Play), then to the rail, as on Android TV.
  // Far down the rows the hero isn't drawn: the page goes to its top first, and Play takes focus once it's there.
  const [toHero, setToHero] = useState(0);
  const backToHero = () => {
    const play = document.querySelector<HTMLElement>('.home [data-fid="hero/play"]');
    if (play) ui.focus.focus(play);
    ui.toRail();
  };
  useEffect(
    () =>
      ui.input.push((key, e) => {
        if (key !== "back" || !inRows) return false;
        const home = document.querySelector(".home");
        const at = ui.focus.current;
        if (!home || !at || !home.contains(at)) return false;
        if (e.type !== "down" || e.repeat) return true;
        if (!hero || home.querySelector('[data-fid="hero/play"]')) backToHero();
        else {
          entry.state.section = "hero";
          setToHero((n) => n + 1);
        }
        return true;
      }),
    [inRows],
  );
  useLayoutEffect(() => {
    if (toHero) backToHero();
  }, [toHero]);

  // Back from a tile's actions that removed it: the tile now in its place.
  useLayoutEffect(() => {
    const memory = entry.memory;
    const standIn = entry.state.standIn as string | undefined;
    if (!memory || !standIn) return;
    entry.state.standIn = undefined;
    if (document.querySelector(`[data-fid="${cssEscape(memory)}"]`)) return;
    const el = document.querySelector<HTMLElement>(`[data-fid="${cssEscape(standIn)}"]`);
    if (el) {
      entry.memory = standIn;
      ui.focus.focus(el);
    }
  }, []);

  const fidOf = (hub: Hub, item: ItemSummary) => `${hub.key}/${item.id}`;
  const standInFor = (h: number, i: number): string | null => {
    const hub = rows[h]!;
    const near = hub.items[i + 1] ?? hub.items[i - 1];
    if (near) return fidOf(hub, near);
    const below = rows[h + 1];
    if (below?.items[0]) return fidOf(below, below.items[0]);
    const above = rows[h - 1];
    return above?.items[0] ? fidOf(above, above.items[0]) : null;
  };

  const sections: Section[] = [];
  if (hero) {
    sections.push({
      key: "hero",
      height: HERO_H,
      anchor: null,
      render: (onFocus) => (
        <Hero
          item={hero}
          detail={heroDetail}
          label={current?.label ?? null}
          turns={heroes.length}
          turn={turn % Math.max(1, heroes.length)}
          onNext={heroes.length > 1 ? () => next(true) : undefined}
          hidden={inRows}
          onFocus={() => {
            onFocus();
            if (inRows) setInRows(false);
            entry.state.inRows = false;
          }}
        />
      ),
    });
  }
  rows.forEach((hub, h) => {
    const kind = rowKind(hub, music);
    const collection = collectionOf(hub);
    const library = collection ? null : seeAllOf(hub);
    const sort = seeAllSort(hub) ?? undefined;
    const seeAll: PageKey | null = collection ?? (library !== null ? { name: "library", id: library, tab: "library", sort } : null);
    sections.push({
      key: hub.key,
      height: rowHeight(kind),
      anchor: ROWS_ANCHOR,
      render: (onFocus) => (
        <Row
          title={hub.title}
          kind={kind}
          items={hub.items}
          keyOf={(item) => item.id}
          enterAt={rowIndex[hub.key]}
          onLeftEdge={ui.toRail}
          onFocusIndex={(i) => {
            rowIndex[hub.key] = i;
            onFocus();
            focused.value = hub.items[i] ?? null;
            if (!inRows) setInRows(true);
            entry.state.inRows = true;
          }}
          tile={(item, i, place) => (
            <Tile
              item={item}
              kind={kind}
              fid={fidOf(hub, item)}
              priority={place.priority}
              onFocus={place.onFocus}
              onSelect={() => ui.nav.open(pageOf(item))}
              onActions={() => {
                entry.state.standIn = standInFor(h, i) ?? undefined;
                ui.nav.open({ name: "actions", id: item.id, continueWatching: hub.key.indexOf("continue") === 0 });
              }}
            />
          )}
          seeAll={
            seeAll ? (place) => <SeeAllTile kind={kind} fid={`${hub.key}/all`} onFocus={place.onFocus} onSelect={() => ui.nav.open(seeAll)} /> : undefined
          }
        />
      ),
    });
  });

  return (
    <div class="home">
      <HomeFocus hero={hero} heroDetail={heroDetail} inRows={inRows} focused={focused} rows={rows} />
      <SectionPage
        sections={sections}
        clipAbove={ROWS_ANCHOR - 12}
        focusedKey={entry.state.section as string | undefined}
        onFocusSection={(key) => (entry.state.section = key)}
      />
      <div class="rail-fade" />
    </div>
  );
}

/**
 * The backdrop and, in the rows, the info block: the hero's, then the
 * tile's where focus rests (400 ms with no key held). The one part of Home
 * that follows each move.
 */
function HomeFocus(p: { hero: ItemSummary | null; heroDetail: ItemDetail | null; inRows: boolean; focused: Signal<ItemSummary | null>; rows: Hub[] }) {
  const app = useApp();
  const rested = useRested(p.focused.value);
  const shown = p.inRows ? rested ?? p.hero : p.hero;
  const restedDetail = useDetail(p.inRows && rested ? rested.id : null);

  // Where focus rests: the server gets that video ready, and the next two tiles' details come.
  useEffect(() => {
    if (!rested) return;
    prefetchPlayback(app, rested);
    for (const h of p.rows) {
      const at = h.items.findIndex((i) => i.id === rested.id);
      if (at < 0) continue;
      for (const n of h.items.slice(at + 1, at + 3)) if (!app.cachedItem(n.id)) void app.item(n.id).catch(() => undefined);
      break;
    }
  }, [rested?.id]);

  if (!shown) return null;
  const info = homeInfo(shown, p.inRows ? restedDetail ?? (shown === p.hero ? p.heroDetail : null) : p.heroDetail);
  return (
    <>
      <Backdrop candidates={artCandidates(shown, "backdrop")} title={shown.title} scrim={p.inRows ? "rows" : "hero"} />
      <div class={`info-block${p.inRows ? " in" : ""}`} aria-hidden={!p.inRows}>
        <div class="info-title">
          <div class="t-page c-fg one-line">{info.title}</div>
        </div>
        <div style="margin-top:10px">
          <MetaLine item={shown} detail={p.inRows ? restedDetail : p.heroDetail} lead={info.context} runtime={info.runtime} />
        </div>
        {info.summary && (
          <div class="t-body lines-2 info-summary" style="margin-top:8px">
            {info.summary}
          </div>
        )}
      </div>
    </>
  );
}

function Hero(p: {
  item: ItemSummary;
  detail: ItemDetail | null;
  label: string | null;
  turns: number;
  turn: number;
  onNext?: () => void;
  hidden: boolean;
  onFocus: () => void;
}) {
  const app = useApp();
  const ui = useUi();
  const item = p.item;
  const info = homeInfo(item, p.detail);
  // On My List: as its details say, else as Home's My List row does.
  const listed = p.detail?.in_watchlist ?? inMyList(app, item.id) ?? false;
  const resumeRef = useRef<HTMLElement | null>(null);
  const groupRef = useRef<HTMLElement | null>(null);
  const focus = () => {
    p.onFocus();
    prefetchPlayback(app, item);
  };
  // The pointer moving back up into the hero's place, hidden while it was on the rows, brings it back.
  const pointedAt = () => {
    const group = groupRef.current;
    const el = (group && ui.focus.rememberedIn(group)) ?? resumeRef.current?.querySelector<HTMLElement>("[data-f]") ?? null;
    if (el && ui.input.pointerMoved && ui.focus.inScope(el)) ui.focus.focus(el, true);
  };
  return (
    <>
      {p.hidden && <div class="hero-zone" onMouseMove={pointedAt} />}
      <div class={`hero${p.hidden ? " hidden" : ""}${p.turns > 1 ? " turns" : ""}`}>
        <div class="hero-title">
          {p.label && (
            <div class="hero-label t-label one-line">{p.label}</div>
          )}
          <TitleLogo item={item} title={info.title} textClass="t-hero c-fg lines-2" box={HERO_LOGO_BOX} dark={drawnDark(app)} />
        </div>
        {info.context && <div class="t-title c-fg one-line" style="margin-top:10px;width:464px">{info.context}</div>}
        <div style="margin-top:8px">
          <MetaLine item={item} detail={p.detail} runtime={info.runtime} />
        </div>
        {info.timeLeft && <div class="t-caption c-fg one-line" style="margin-top:10px">{info.timeLeft}</div>}
        {(info.summary || p.turns > 1) && <div class="t-body-large lines-3 hero-summary">{info.summary}</div>}
        <G
          kind="row"
          restore
          class="buttons hero-buttons"
          // Right from the last button: the next title, as along a row. Left still finds the rail.
          onEdge={(dir) => {
            if (dir !== "right" || !p.onNext) return false;
            p.onNext();
            return true;
          }}
          elRef={(el) => (groupRef.current = el)}
          onEnter={() => (groupRef.current && ui.focus.rememberedIn(groupRef.current)) ?? resumeRef.current?.querySelector<HTMLElement>("[data-f]") ?? null}
        >
          <div ref={(el) => {
            resumeRef.current = el;
          }} style="display:flex">
            <Pill label={info.inProgress ? t("common.actions.resume") : t("common.actions.play")} icon="play" fid="hero/play" initial onFocus={focus} onSelect={() => void playItem(app, ui, item)} />
          </div>
          {info.inProgress && <Round label={t("browse.actions.fromStart")} icon="rotate-ccw" fid="hero/start" onFocus={focus} onSelect={() => void playItem(app, ui, item, { fromStart: true })} />}
          <Round label={t("browse.actions.info")} icon="info" fid="hero/info" onFocus={focus} onSelect={() => ui.nav.open(pageOf(item))} />
          {item.kind === "movie" || item.kind === "show" ? (
            <Round
              label={listed ? t("browse.actions.removeFromMyList") : t("browse.actions.addToMyList")}
              icon={listed ? "check" : "plus"}
              fid="hero/list"
              onFocus={focus}
              onSelect={() => void setInMyList(app, ui, item, !listed)}
            />
          ) : (
            <Round
              label={info.watched ? t("browse.actions.markUnwatched") : t("browse.actions.markWatched")}
              icon="circle-check"
              fid="hero/watched"
              onFocus={focus}
              onSelect={() => void setWatched(app, ui, item, !info.watched)}
            />
          )}
          {p.turns > 1 && (
            <div class="hero-turns" aria-hidden="true">
              {Array.from({ length: p.turns }, (_, i) => (
                <span class={i === p.turn ? "on" : ""} />
              ))}
            </div>
          )}
        </G>
      </div>
    </>
  );
}

/** Home while it loads (after 300 ms): gray blocks where the hero and the first row go; nothing takes focus. */
function HomeSkeleton() {
  const ui = useUi();
  useEffect(() => {
    const t = setTimeout(() => {
      if (!ui.focus.current || !ui.focus.current.isConnected) ui.toRail();
    }, 16);
    return () => clearTimeout(t);
  }, []);
  const block = (x: number, y: number, w: number, h: number, r = 2) => (
    <div class="skeleton" style={`position:absolute;left:${x}px;top:${y}px;width:${w}px;height:${h}px;border-radius:${r}px`} />
  );
  const l = TILES.landscape;
  return (
    <div class="home" aria-label={t("browse.home.loading")} role="status">
      {block(96, 84, 260, 38)}
      {block(96, 132, 210, 18)}
      {block(96, 168, 440, 15)}
      {block(96, 190, 400, 15)}
      {block(96, 212, 260, 15)}
      {block(96, 250, 128, 40, 6)}
      {block(96, 387, 180, 17)}
      {[0, 1, 2, 3].map((i) => block(96 + i * (l.w + l.gap), 422, l.w, l.h, 4))}
    </div>
  );
}

/** CSS.escape where the engine has it; ids and hub keys need little else. */
export function cssEscape(s: string): string {
  const css = (window as unknown as { CSS?: { escape?: (s: string) => string } }).CSS;
  return css?.escape ? css.escape(s) : s.replace(/["\\]/g, "\\$&");
}
