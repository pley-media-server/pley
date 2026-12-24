import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Play, Shuffle, X } from "lucide-react";
import type { ItemSummary } from "@/api/types";
import { episodeLabel } from "@/lib/format";

const COUNTDOWN = 10;

/**
 * `paused`: the viewer paused during the credits, and the countdown waits
 * too. `shuffled`: the next episode was picked by Shuffle, and the card
 * says so.
 */
export function UpNext({
  next,
  paused,
  shuffled,
  onPlay,
  onCancel,
}: {
  next: ItemSummary;
  paused: boolean;
  shuffled?: boolean;
  onPlay: () => void;
  onCancel: () => void;
}) {
  const { t } = useTranslation("player");
  const [left, setLeft] = useState(COUNTDOWN);

  useEffect(() => {
    if (paused) return;
    const timer = window.setInterval(() => setLeft((l) => Math.max(0, l - 1)), 1000);
    return () => window.clearInterval(timer);
  }, [paused]);

  useEffect(() => {
    if (left <= 0) onPlay();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [left]);

  const progress = Math.max(0, Math.min(1, (COUNTDOWN - left) / COUNTDOWN));

  return (
    <div className="absolute bottom-28 right-4 z-30 w-[min(92vw,22rem)] animate-pop-in overflow-hidden rounded-xl border border-white/10 bg-black/90 text-white shadow-2xl sm:right-8">
      <div className="px-4 pt-3">
        <div className="flex items-center gap-2 text-xs font-semibold">
          <span className="min-w-0 truncate text-accent">
            {next.kind === "episode" ? t("upNext.episode", { episode: episodeLabel(next) }) : t("upNext.title")}
          </span>
          {shuffled ? (
            <span className="ml-auto flex shrink-0 items-center gap-1 text-white/70">
              <Shuffle className="size-3.5" aria-hidden />
              {t("upNext.shuffleOn")}
            </span>
          ) : null}
        </div>
        <div className="truncate text-base font-semibold">{next.title}</div>
      </div>
      <div className="flex items-center gap-2 p-3">
        <button
          type="button"
          onClick={onPlay}
          className="relative flex h-10 flex-1 items-center justify-center gap-2 overflow-hidden rounded-md bg-white/15 text-sm font-semibold transition hover:bg-white/25"
        >
          <span className="absolute inset-y-0 left-0 bg-accent/80 transition-[width] duration-1000 ease-linear" style={{ width: `${progress * 100}%` }} />
          <span className="relative flex items-center gap-2">
            <Play className="size-4 fill-current" /> {t("upNext.playNow")} {left > 0 ? `(${left})` : ""}
          </span>
        </button>
        <button
          type="button"
          aria-label={t("upNext.cancel")}
          onClick={onCancel}
          className="flex size-10 items-center justify-center rounded-md bg-white/10 transition hover:bg-white/20"
        >
          <X className="size-4" />
        </button>
      </div>
    </div>
  );
}
