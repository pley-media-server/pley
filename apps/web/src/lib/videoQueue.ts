import { useCallback } from "react";
import { useNavigate } from "react-router";
import { useQuery, type QueryClient } from "@tanstack/react-query";
import { api, errorMessage } from "@/api/client";
import { keys } from "@/api/hooks";
import type { Id, ItemDetail, ItemSummary } from "@/api/types";
import { useOptionalAudioPlayer } from "@/audio/AudioPlayer";
import { useToast } from "@/components/Toast";
import { t } from "@/i18n";
import { isPlayableVideo } from "./format";
import { shuffled } from "./shuffle";
import { itemUrl } from "./urls";
import { playUrl } from "./usePlayItem";

/**
 * Videos played one after the other (a playlist, a collection). Kept in
 * sessionStorage and named in the player URL (`?queue=<key>&qi=<index>`), so
 * reloading the player keeps its place.
 */
export interface VideoQueue {
  key: string;
  ids: Id[];
  /** Where to go after the last one. */
  returnTo?: string;
  /** A show's or a season's episodes in a random order: that show or season. */
  shuffled?: Id;
}

/** The queue being played and the position in it. */
export interface QueuePosition {
  queue: VideoQueue;
  index: number;
}

const PREFIX = "pley.queue.";

export function loadQueue(key: string | null): VideoQueue | null {
  if (!key) return null;
  try {
    const raw = window.sessionStorage.getItem(PREFIX + key);
    if (!raw) return null;
    const saved = JSON.parse(raw) as Omit<VideoQueue, "key">;
    return Array.isArray(saved.ids) ? { ...saved, key } : null;
  } catch {
    return null;
  }
}

function saveQueue(queue: Omit<VideoQueue, "key">): VideoQueue {
  const key = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
  try {
    // One queue per tab: starting another replaces it.
    for (let i = window.sessionStorage.length - 1; i >= 0; i--) {
      const k = window.sessionStorage.key(i);
      if (k?.startsWith(PREFIX)) window.sessionStorage.removeItem(k);
    }
    window.sessionStorage.setItem(PREFIX + key, JSON.stringify(queue));
  } catch {
    // storage unavailable: the first video still plays, alone
  }
  return { ...queue, key };
}

/** Player URL of entry `index` (item `id`) of the queue. */
export function queuePlayUrl(queue: VideoQueue, index: number, id: Id, startMs?: number): string {
  const url = playUrl(id, { startMs });
  return `${url}${url.includes("?") ? "&" : "?"}queue=${encodeURIComponent(queue.key)}&qi=${index}`;
}

/** The entry after `position`, loaded fresh (for its watch state). */
export async function nextInQueue(qc: QueryClient, position: QueuePosition): Promise<ItemSummary | null> {
  return entryOf(qc, position.queue, position.index + 1);
}

/** The queue's entry at `index`, loaded fresh (for its watch state); null past either end. */
export async function entryOf(qc: QueryClient, queue: VideoQueue, index: number): Promise<ItemSummary | null> {
  const id = queue.ids[index];
  if (id == null) return null;
  return qc.fetchQuery({ queryKey: keys.item(id), queryFn: () => api.get<ItemDetail>(`/api/items/${id}`), staleTime: 0 });
}

/**
 * The first episode of a show or a season, as Play goes through them (a
 * show's without its Specials), and `play()` to start it from its beginning;
 * `first` is `undefined` until it is known, `null` when there is none.
 */
export function useFromBeginning(item: Pick<ItemSummary, "id">, enabled: boolean) {
  const navigate = useNavigate();
  const audio = useOptionalAudioPlayer();
  const episodes = useQuery({
    queryKey: ["episodes", item.id],
    queryFn: () => api.get<{ ids: Id[] }>(`/api/items/${item.id}/episodes`),
    enabled,
  });
  const first = episodes.data ? (episodes.data.ids[0] ?? null) : undefined;
  const play = useCallback(() => {
    if (first == null) return;
    audio?.pause();
    void navigate(playUrl(first, { startMs: 0 }));
  }, [audio, first, navigate]);
  return { first, play };
}

/**
 * Returns `shuffle(item)`: plays a show's or a season's episodes in a random
 * order, as a queue, each once (a show's without its Specials: the server
 * picks them, `GET /api/items/{id}/episodes?shuffle=true`). After the last
 * it goes back to the show's or the season's page. It resolves to whether
 * one plays; when none does, it has said why.
 */
export function useShuffleEpisodes() {
  const navigate = useNavigate();
  const audio = useOptionalAudioPlayer();
  const toast = useToast();
  return useCallback(
    async (item: Pick<ItemSummary, "id">): Promise<boolean> => {
      try {
        const { ids } = await api.get<{ ids: Id[] }>(`/api/items/${item.id}/episodes?shuffle=true`);
        const first = ids[0];
        if (first == null) {
          toast.info(t("play.nothing"));
          return false;
        }
        const queue = saveQueue({ ids, returnTo: itemUrl(item.id), shuffled: item.id });
        audio?.pause();
        void navigate(queuePlayUrl(queue, 0, first));
        return true;
      } catch (err) {
        toast.error(errorMessage(err));
        return false;
      }
    },
    [audio, navigate, toast],
  );
}

/**
 * The show of `episode` shuffled, as a queue that starts with `episode` (so
 * it plays on) and goes on with the show's others in a random order, each
 * once (without its Specials, as the show's Shuffle). `null` when the show
 * has nothing else to play.
 */
export async function shuffleShowFrom(episode: Pick<ItemDetail, "id" | "grandparent_id">): Promise<VideoQueue | null> {
  const show = episode.grandparent_id;
  if (show == null) return null;
  const { ids } = await api.get<{ ids: Id[] }>(`/api/items/${show}/episodes?shuffle=true`);
  const others = ids.filter((id) => id !== episode.id);
  if (others.length === 0) return null;
  return saveQueue({ ids: [episode.id, ...others], returnTo: itemUrl(show), shuffled: show });
}

/**
 * Returns `start(items, opts)`: plays the movies and episodes of `items` in
 * order. It returns whether one plays; when none does, it has said so.
 */
export function useVideoQueue() {
  const navigate = useNavigate();
  const audio = useOptionalAudioPlayer();
  const toast = useToast();
  return useCallback(
    (items: ItemSummary[], opts: { startIndex?: number; shuffle?: boolean; returnTo?: string } = {}): boolean => {
      const start = items[opts.startIndex ?? 0];
      let videos = items.filter(isPlayableVideo);
      if (opts.shuffle) videos = shuffled(videos);
      else if (start) videos = videos.slice(Math.max(0, videos.indexOf(start)));
      const first = videos[0];
      if (!first) {
        toast.info(t("play.nothing"));
        return false;
      }
      const queue = saveQueue({ ids: videos.map((v) => v.id), returnTo: opts.returnTo });
      audio?.pause();
      void navigate(queuePlayUrl(queue, 0, first.id, first.user_state.position_ms));
      return true;
    },
    [audio, navigate, toast],
  );
}
