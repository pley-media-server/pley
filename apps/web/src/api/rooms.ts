import { clientId } from "@/lib/progress";
import { api } from "./client";
import type { Id, Room } from "./types";

/** What this tab's player says of itself to its room. */
export interface RoomReport {
  state: "ready" | "buffering" | "away" | "leaving";
  position_ms: number;
  /** The room's `revision` it last followed. */
  revision: number;
}

type Seat = Pick<Room, "code" | "member_id">;
const seat = ({ code, member_id }: Seat) => `/api/rooms/${encodeURIComponent(code)}/members/${encodeURIComponent(member_id)}`;

/** A room for what this tab plays, with it as the host. */
export const createRoom = (itemId: Id, positionMs: number, playing: boolean) =>
  api.post<Room>("/api/rooms", { item_id: itemId, client_id: clientId(), position_ms: positionMs, playing });

/** Joins with a code, as someone types it. This tab stays the member it was if it is in the room already. */
export const joinRoom = (code: string) =>
  api.post<Room>(`/api/rooms/${encodeURIComponent(code)}/join`, { client_id: clientId() });

export const reportToRoom = (room: Seat, report: RoomReport, keepalive = false) =>
  api.post<Room>(`${seat(room)}/report`, report, { keepalive, noAuthRedirect: keepalive });

export const commandRoom = (room: Seat, command: "play" | "pause" | "seek", positionMs: number) =>
  api.post<Room>(`${seat(room)}/command`, { command, position_ms: positionMs });

export const leaveRoom = (room: Seat) => api.del<void>(seat(room), { keepalive: true }).catch(() => undefined);

/** "K7QW-X2MP", as people read a code out. */
export const showRoomCode = (code: string) => (code.length > 4 ? `${code.slice(0, 4)}-${code.slice(4)}` : code);

/** What someone types or pastes as a code, or a whole link: its letters and digits. */
export function roomCodeOf(text: string): string {
  const linked = /\/watch-together\/([^/?#\s]+)/.exec(text)?.[1] ?? text;
  return linked.replace(/[^a-z0-9]/gi, "").toUpperCase().slice(0, 8);
}

export const roomLink = (code: string) => `${window.location.origin}/watch-together/${code}`;
