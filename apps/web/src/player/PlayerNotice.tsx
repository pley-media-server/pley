import { useEffect, useState, type ReactNode } from "react";
import { CircleAlert, Gauge } from "lucide-react";
import { cn } from "@/lib/cn";

/** How long the notice shows (an error a little longer), and how long it takes to fade. */
const SHOW_MS = 4_000;
const ERROR_MS = 6_000;
const FADE_MS = 300;

export interface PlayerNoticeText {
  text: string;
  /** Its icon; Automatic's gauge when none. */
  icon?: ReactNode;
  /** Something failed: said as an alert, with a warning icon. */
  error?: boolean;
  /** Bumped for each notice, so the same words again show again. */
  n: number;
}

/**
 * A word on what just changed, said once over the picture, then fading:
 * what Automatic did ("Playing at 8 Mbps 1080p for a smoother picture"),
 * Shuffle on, the speed, subtitles added, what a remote did, or what
 * failed. At the top, clear of the controls and Skip, which a toast in the
 * corner would cover. Each replaces the last. Screen readers hear it once.
 */
export function PlayerNotice({ notice, hidden }: { notice: PlayerNoticeText | null; hidden?: boolean }) {
  const [shown, setShown] = useState<{ n: number; leaving: boolean } | null>(null);
  const [heard, setHeard] = useState<number | null>(null);
  if (notice && notice.n !== heard) {
    setHeard(notice.n);
    // Said while hidden (an error, a stop): heard, never shown later, when it's old.
    if (!hidden) setShown({ n: notice.n, leaving: false });
  }
  if (hidden && shown) setShown(null);
  useEffect(() => {
    if (!shown || shown.leaving) return;
    const t = window.setTimeout(() => setShown({ n: shown.n, leaving: true }), notice?.error ? ERROR_MS : SHOW_MS);
    return () => window.clearTimeout(t);
  }, [shown, notice?.error]);
  useEffect(() => {
    if (!shown?.leaving) return;
    const t = window.setTimeout(() => setShown(null), FADE_MS);
    return () => window.clearTimeout(t);
  }, [shown]);

  return (
    // One live region, said at once for an error.
    <div
      role="status"
      aria-live={notice?.error ? "assertive" : "polite"}
      className="pointer-events-none absolute inset-x-0 top-20 z-20 flex justify-center px-4 sm:top-24"
    >
      {shown && notice && !hidden ? (
        <div
          key={shown.n}
          className={cn(
            "flex animate-pop-in items-center gap-2.5 rounded-full border border-white/20 bg-black/80 py-2 pl-3.5 pr-4 text-sm text-white shadow-2xl transition-opacity duration-300",
            shown.leaving && "opacity-0",
          )}
        >
          <span className={cn("shrink-0 [&>svg]:size-4", notice.error ? "text-danger" : "text-accent")}>
            {notice.error ? <CircleAlert /> : (notice.icon ?? <Gauge />)}
          </span>
          <span>{notice.text}</span>
        </div>
      ) : null}
    </div>
  );
}
