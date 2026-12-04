import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api } from "./client";
import type { Id } from "./types";

/** A cast member a film's face scan found on screen. */
export interface FacePerson {
  id: Id;
  name: string;
  character?: string;
  photo_url?: string;
}

/** A cast member on screen, from `start_ms` to `end_ms`. */
export interface FaceSpan {
  start_ms: number;
  end_ms: number;
  person_id: Id;
  confidence: number;
}

/** Why a scan failed. */
export type FaceFailure = "no_cast" | "no_file" | "download" | "engine" | "frames" | "stopped";

/** A scan waiting, under way or failed (administrators only). */
export type FaceJob =
  | { state: "queued" }
  | { state: "preparing" }
  | { state: "scanning"; progress: number }
  | { state: "failed"; reason: FaceFailure };

/** `GET /api/items/{id}/faces`. */
export interface Faces {
  /** Whether the server can scan faces. */
  available: boolean;
  /** When the film was scanned (Unix seconds), if it was. */
  scanned_at?: number;
  job?: FaceJob;
  people: FacePerson[];
  spans: FaceSpan[];
}

/** How close (ms) a span must be to the moment to count as on screen now. */
export const ON_SCREEN_MS = 3_000;
/** How close (ms) a span may be to count as part of the scene. */
export const SCENE_MS = 10_000;
/** People named at most. */
export const SCENE_MAX = 6;

export const facesKey = (id: Id) => ["item", id, "faces"] as const;

/** A scan waiting or under way: its state is asked for again until it ends. */
export const scanning = (job: FaceJob | undefined) => !!job && job.state !== "failed";

/** A film's face scan. Asked for again every few seconds while it is being scanned. */
export function useFaces(id: Id | null | undefined, enabled = true) {
  return useQuery({
    queryKey: facesKey(id ?? 0),
    queryFn: ({ signal }) => api.get<Faces>(`/api/items/${id}/faces`, { signal }),
    enabled: enabled && id != null && id > 0,
    retry: false,
    staleTime: 5 * 60_000,
    refetchInterval: (query) => (scanning(query.state.data?.job) ? 3_000 : false),
  });
}

/** Puts a film in line to be scanned (administrators). */
export function useScanFaces() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (id: Id) => api.post<void>(`/api/items/${id}/faces/scan`),
    onSuccess: (_, id) => void qc.invalidateQueries({ queryKey: facesKey(id) }),
  });
}

/**
 * The people in the scene at `ms`: those on screen then first (closest
 * spans), then those seen within {@link SCENE_MS}, each once, at most
 * {@link SCENE_MAX}, in billing order within each group.
 */
export function inThisScene(faces: Pick<Faces, "people" | "spans"> | undefined, ms: number): FacePerson[] {
  if (!faces) return [];
  const distance = new Map<Id, number>();
  for (const span of faces.spans) {
    const away = ms < span.start_ms ? span.start_ms - ms : ms > span.end_ms ? ms - span.end_ms : 0;
    if (away > SCENE_MS) continue;
    distance.set(span.person_id, Math.min(away, distance.get(span.person_id) ?? Infinity));
  }
  const near = (p: FacePerson) => ((distance.get(p.id) ?? Infinity) <= ON_SCREEN_MS ? 0 : 1);
  return faces.people
    .filter((p) => distance.has(p.id))
    .map((p, order) => ({ p, order }))
    .sort((a, b) => near(a.p) - near(b.p) || a.order - b.order)
    .slice(0, SCENE_MAX)
    .map(({ p }) => p);
}
