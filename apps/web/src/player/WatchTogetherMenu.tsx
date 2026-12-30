import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Crown, FastForward, Link2, LogOut, Users } from "lucide-react";
import { roomLink, showRoomCode } from "@/api/rooms";
import type { Room, RoomMember } from "@/api/types";
import { useToast } from "@/components/Toast";
import { currentLocale } from "@/i18n";
import { copyText } from "@/lib/clipboard";
import { cn } from "@/lib/cn";
import { useDismiss } from "@/lib/hooks";
import { roomError } from "@/lib/roomError";
import type { Together } from "./watchTogether";

const names = (members: RoomMember[]) => new Intl.ListFormat(currentLocale()).format(members.map((m) => m.name));

/** Whom the room waits for, but this player: its own spinner says that. */
const waitedFor = (room: Room) => room.members.filter((m) => m.state === "buffering" && m.id !== room.member_id);

/** Watch Together, above the control bar: starts a room, or shows the one it is in. */
export function WatchTogetherMenu({
  together,
  open,
  setOpen,
  onStart,
}: {
  together: Together;
  open: boolean;
  setOpen: (open: boolean) => void;
  onStart: () => Promise<void>;
}) {
  const { t } = useTranslation("player");
  const toast = useToast();
  const ref = useRef<HTMLDivElement>(null);
  const [starting, setStarting] = useState(false);
  useDismiss(ref, open, () => setOpen(false));
  const { room } = together;

  const start = () => {
    setStarting(true);
    onStart()
      .catch((err: unknown) => toast.error(roomError(err)))
      .finally(() => setStarting(false));
  };
  const copy = async (link: string) => {
    if (await copyText(link)) toast.success(t("together.copied"));
    else toast.error(t("together.notCopied"));
  };

  return (
    <div ref={ref} className="relative">
      <button
        type="button"
        aria-label={t("together.title")}
        title={t("together.title")}
        aria-expanded={open}
        onClick={() => setOpen(!open)}
        className={cn("relative flex size-10 items-center justify-center rounded-full transition hover:bg-white/15", open && "bg-white/15", room && "text-accent")}
      >
        <Users className="size-5" />
        {room ? (
          <span className="absolute -right-0.5 -top-0.5 flex h-4 min-w-4 items-center justify-center rounded-full bg-accent px-1 text-[10px] font-bold text-accent-fg">
            {room.members.length}
          </span>
        ) : null}
      </button>
      {open ? (
        <div className="absolute -right-20 bottom-full mb-2 max-h-[min(60vh,28rem)] w-[min(20rem,calc(100vw-2rem))] animate-pop-in overflow-y-auto rounded-lg border border-white/10 bg-black/90 p-4 text-sm shadow-2xl sm:right-0">
          <div className="font-semibold">{t("together.title")}</div>
          {room ? (
            <>
              <div className="mt-3 flex items-center justify-between gap-3">
                <div>
                  <div className="text-xs text-white/60">{t("together.code")}</div>
                  <div className="select-text font-mono text-lg font-semibold tracking-wider">{showRoomCode(room.code)}</div>
                </div>
                <button
                  type="button"
                  onClick={() => void copy(roomLink(room.code))}
                  className="flex items-center gap-2 rounded-md bg-accent px-3 py-2 font-semibold text-accent-fg hover:bg-accent-hover"
                >
                  <Link2 className="size-4" />
                  {t("together.copyLink")}
                </button>
              </div>
              <p className="mt-2 text-xs text-white/60">{t("together.whoJoins")}</p>
              <ul className="mt-3 space-y-1 border-t border-white/10 pt-3" aria-label={t("together.members")}>
                {room.members.map((m) => (
                  <li key={m.id} className="flex items-center gap-2 py-1">
                    <span className="min-w-0 truncate">{m.id === room.member_id ? t("together.you", { name: m.name }) : m.name}</span>
                    {m.id === room.host_id ? (
                      <Crown role="img" aria-label={t("together.host")} className="size-3.5 shrink-0 text-accent" />
                    ) : null}
                    {m.state !== "ready" ? <span className="ml-auto shrink-0 text-xs text-white/60">{t(`together.state.${m.state}`)}</span> : null}
                  </li>
                ))}
              </ul>
              <button
                type="button"
                onClick={() => {
                  setOpen(false);
                  together.follower.leave();
                }}
                className="mt-3 flex w-full items-center justify-center gap-2 rounded-md bg-white/10 px-3 py-2 font-semibold hover:bg-white/20"
              >
                <LogOut className="size-4" />
                {t("together.leave")}
              </button>
            </>
          ) : (
            <>
              <p className="mt-1 text-white/70">{t("together.intro")}</p>
              <button
                type="button"
                disabled={starting}
                onClick={start}
                className="mt-3 w-full rounded-md bg-accent px-3 py-2 font-semibold text-accent-fg hover:bg-accent-hover disabled:opacity-60"
              >
                {t("together.start")}
              </button>
            </>
          )}
        </div>
      ) : null}
    </div>
  );
}

/** What someone in a room needs to know with the controls hidden: whom it waits for, and the way back to the others. */
export function RoomStatus({ together }: { together: Together }) {
  const { t } = useTranslation("player");
  const { room, away, follower } = together;
  if (!room) return null;
  const waited = room.waiting ? waitedFor(room) : [];
  if (!away && !waited.length) return null;
  return (
    <div className="pointer-events-none absolute inset-x-0 top-20 z-10 flex justify-center px-4">
      {away ? (
        <div className="pointer-events-auto flex items-center gap-3 rounded-full bg-black/80 py-1.5 pl-4 pr-1.5 text-sm shadow-xl">
          <span role="status">{t("together.away")}</span>
          <button
            type="button"
            onClick={() => follower.catchUp()}
            className="flex items-center gap-1.5 rounded-full bg-accent px-3 py-1.5 font-semibold text-accent-fg hover:bg-accent-hover"
          >
            <FastForward className="size-4 fill-current" />
            {t("together.catchUp")}
          </button>
        </div>
      ) : (
        <div role="status" className="rounded-full bg-black/80 px-4 py-2 text-sm shadow-xl">
          {t("together.waitingFor", { names: names(waited) })}
        </div>
      )}
    </div>
  );
}
