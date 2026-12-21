import type { ButtonHTMLAttributes } from "react";
import { useTooltip, withTrigger } from "@/components/Tooltip";

/** Far enough above the button for its tip to clear the seek bar. */
const ABOVE_SEEK_BAR_PX = 16;

/**
 * A button of the player's controls whose name shows in a tip over it, after
 * a moment, as the app's other icons show theirs, above the seek bar as
 * YouTube shows them. The tip is drawn in the player (`container`), so it
 * shows in fullscreen too.
 */
export function ControlButton({
  tip,
  container,
  type = "button",
  children,
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & { tip: string | undefined; container?: () => HTMLElement | null }) {
  const { trigger, tip: shown } = useTooltip(tip, { side: "top", container, gapPx: ABOVE_SEEK_BAR_PX });
  return (
    <>
      <button type={type} {...withTrigger(trigger, rest)}>
        {children}
      </button>
      {shown}
    </>
  );
}
