// Remote transcoders (docs/API.md, "Remote transcoders"): types and React Query hooks.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api } from "./client";
import type { HwAccel, Id, Timestamp } from "./types";

/** A folder of the server's as a transcoder on another computer names it. */
export interface PathMap {
  from: string;
  to: string;
}

/** How a remote transcoder is: ready, not asked yet, or why it isn't given streams. */
export type TranscoderHealth = "ready" | "checking" | "unfit" | TranscoderProblem;
/** Why a transcoder at an address doesn't answer as one. */
export type TranscoderProblem = "unreachable" | "timeout" | "not_pley" | "refused" | "clock" | "other";
/** Why a transcoder that answers isn't given streams. */
export type TranscoderUnfit = "protocol" | "ffmpeg" | "old" | "encoders";

/** What a transcoder said of itself. */
interface Told {
  version: string | null;
  /** Its version isn't the server's. */
  version_differs: boolean;
  ffmpeg_version: string | null;
  /** The hardware accelerations it has a working encoder for, best first. */
  accels: HwAccel[];
  /** The video conversions it takes at once. */
  takes: number;
}

/** A remote transcoder as an administrator sees it. The server never says its token. */
export interface RemoteTranscoder extends Told {
  id: Id;
  name: string;
  url: string;
  /** New streams go to it. Off, it finishes those it has. */
  enabled: boolean;
  /** The streams it is given at once; 0 for as many as it takes. */
  max_streams: number;
  hwaccel: HwAccel;
  paths: PathMap[];
  health: TranscoderHealth;
  unfit?: TranscoderUnfit;
  /** What went wrong asking it, in the system's words. */
  error?: string;
  /** HDR video converted on it stays HDR. */
  keeps_hdr: boolean;
  /** The streams it makes now, and how many it is given at once. */
  streams: number;
  room: number;
  /** The last stream it was offered and didn't take, which played elsewhere. */
  trouble?: { at: Timestamp; message: string };
}

export interface RemoteTranscoders {
  /** In the order streams go to them. */
  transcoders: RemoteTranscoder[];
  /** How many a server has at most. */
  most: number;
  /** The server's version. */
  version: string;
}

/** What Settings sends to add or change one. Without a token, the saved one stays. */
export interface TranscoderInput {
  name: string;
  url: string;
  token?: string;
  enabled: boolean;
  max_streams: number;
  hwaccel: HwAccel;
  paths: PathMap[];
}

/** Whether a transcoder reads one of the server's library folders. */
export interface FolderCheck {
  library: string;
  /** The folder on the server, and as the transcoder is asked for it. */
  folder: string;
  theirs: string;
  reads: "yes" | "missing" | "failed" | "untried";
}

/** What a look at a transcoder found, before it is saved. */
export interface TranscoderTest extends Told {
  /** It answers, takes the token, and would be given streams. */
  ok: boolean;
  why?: TranscoderProblem;
  unfit?: TranscoderUnfit;
  detail?: string;
  ms: number;
  folders: FolderCheck[];
}

const KEY = ["transcoders"] as const;

/** The remote transcoders, asked again every few seconds while `watching`: what they make changes as people play. */
export function useRemoteTranscoders(watching = true) {
  return useQuery({
    queryKey: KEY,
    queryFn: () => api.get<RemoteTranscoders>("/api/transcoders"),
    refetchInterval: watching ? 5000 : false,
  });
}

function useInvalidate() {
  const qc = useQueryClient();
  return () => qc.invalidateQueries({ queryKey: KEY });
}

export function useAddTranscoder() {
  const invalidate = useInvalidate();
  return useMutation({
    mutationFn: (input: TranscoderInput) => api.post<RemoteTranscoder>("/api/transcoders", input),
    onSuccess: invalidate,
  });
}

export function useUpdateTranscoder() {
  const invalidate = useInvalidate();
  return useMutation({
    mutationFn: ({ id, input }: { id: Id; input: TranscoderInput }) => api.put<RemoteTranscoder>(`/api/transcoders/${id}`, input),
    onSuccess: invalidate,
  });
}

export function useDeleteTranscoder() {
  const invalidate = useInvalidate();
  return useMutation({ mutationFn: (id: Id) => api.del<void>(`/api/transcoders/${id}`), onSuccess: invalidate });
}

export function useOrderTranscoders() {
  const invalidate = useInvalidate();
  return useMutation({
    mutationFn: (ids: Id[]) => api.put<void>("/api/transcoders/order", { ids }),
    onSettled: invalidate,
  });
}

export function useTestTranscoder() {
  return useMutation({
    mutationFn: (body: { id?: Id; url: string; token?: string; paths: PathMap[] }) => api.post<TranscoderTest>("/api/transcoders/test", body),
  });
}

/** What Settings sends to change `transcoder` as it is, but for `changes`. */
export function inputOf(transcoder: RemoteTranscoder, changes: Partial<TranscoderInput> = {}): TranscoderInput {
  const { name, url, enabled, max_streams, hwaccel, paths } = transcoder;
  return { name, url, enabled, max_streams, hwaccel, paths, ...changes };
}
