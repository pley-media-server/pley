import { useCallback, useEffect, useEffectEvent, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { cn } from "@/lib/cn";
import { useDismiss } from "@/lib/hooks";

/**
 * Small dropdown menu anchored to a trigger. Opened, its first item has
 * focus; the arrow keys, Home and End move through the items, Escape goes
 * back to the trigger and Tab leaves it closed. The keys it takes go no
 * further: a page's own shortcuts (a player's) leave them alone.
 */
export function Menu({
  trigger,
  children,
  align = "right",
  placement = "below",
  label,
  onOpenChange,
  className,
}: {
  trigger: (props: { open: boolean; toggle: () => void }) => ReactNode;
  children: (close: () => void) => ReactNode;
  /** Which edge of the trigger it lines up with, or centered under it (the globe under the sign-in card). */
  align?: "left" | "right" | "center";
  /**
   * The side it opens on (above: a dialog's footer). Where the window has no room for it there and
   * more on the other side, as in a short window, it opens on the other.
   */
  placement?: "below" | "above";
  /** What the menu is, for screen readers. */
  label?: string;
  /** Hears it open and close: a page whose controls hide keeps them while it is open. */
  onOpenChange?: (open: boolean) => void;
  className?: string;
}) {
  const [open, setOpen] = useState(false);
  const [side, setSide] = useState(placement);
  const ref = useRef<HTMLDivElement>(null);
  const menuRef = useRef<HTMLDivElement | null>(null);
  // Measured as it is drawn, before it shows, so it never flashes on the side that doesn't fit.
  const placeMenu = useCallback(
    (menu: HTMLDivElement | null) => {
      menuRef.current = menu;
      const trigger = ref.current?.getBoundingClientRect();
      if (!menu || !trigger) return;
      setSide(fitBeside(menu, trigger, placement));
    },
    [placement],
  );
  useDismiss(ref, open, () => setOpen(false));
  // Gone while open (what it offered went) is closed too.
  const opened = useEffectEvent((now: boolean) => onOpenChange?.(now));
  useEffect(() => {
    if (!open) return;
    opened(true);
    return () => opened(false);
  }, [open]);

  const items = () =>
    Array.from(
      menuRef.current?.querySelectorAll<HTMLElement>('[role="menuitem"]:not(:disabled), [role="menuitemcheckbox"]:not(:disabled)') ?? [],
    );
  useEffect(() => {
    if (open) items()[0]?.focus();
  }, [open]);

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const list = items();
    const at = list.indexOf(document.activeElement as HTMLElement);
    let next: number;
    switch (e.key) {
      case "ArrowDown":
        next = at + 1 < list.length ? at + 1 : 0;
        break;
      case "ArrowUp":
        next = at > 0 ? at - 1 : list.length - 1;
        break;
      case "Home":
        next = 0;
        break;
      case "End":
        next = list.length - 1;
        break;
      case "Escape":
        e.stopPropagation();
        setOpen(false);
        ref.current?.querySelector<HTMLElement>("button, [href], [tabindex]")?.focus();
        return;
      case "Tab":
        setOpen(false);
        return;
      default:
        return;
    }
    e.preventDefault();
    e.stopPropagation();
    list[next]?.focus();
  };

  return (
    <div ref={ref} className="relative">
      {trigger({ open, toggle: () => setOpen((o) => !o) })}
      {open ? (
        <div
          ref={placeMenu}
          role="menu"
          aria-label={label}
          onKeyDown={onKeyDown}
          className={cn(
            // A long menu (Play on… with many devices) scrolls within the window rather than past its edge
            // (`--room`, from `fitBeside`).
            "absolute z-40 max-h-[min(28rem,var(--room,calc(100dvh-6rem)))] min-w-48 animate-pop-in overflow-y-auto overscroll-contain rounded-lg border border-border bg-surface-2 py-1 shadow-xl shadow-shade/50",
            side === "below" ? "top-full mt-2" : "bottom-full mb-2",
            align === "right" ? "right-0" : align === "center" ? "left-1/2 -translate-x-1/2" : "left-0",
            className,
          )}
        >
          {children(() => setOpen(false))}
        </div>
      ) : null}
    </div>
  );
}

/** Room left between a popover and the window's edge. */
const EDGE = 8;

/**
 * The side of `trigger` a popover opens on, `preferred` unless the window has more room on the
 * other, and caps its height to the room there, so in a short window it scrolls within it rather
 * than running past its edge.
 */
export function fitBeside(popover: HTMLElement, trigger: DOMRect, preferred: "below" | "above"): "below" | "above" {
  const height = popover.getBoundingClientRect().height;
  const gap = 8;
  const below = window.innerHeight - trigger.bottom - gap - EDGE;
  const above = trigger.top - gap - EDGE;
  const other = preferred === "below" ? "above" : "below";
  const room = preferred === "below" ? below : above;
  const otherRoom = preferred === "below" ? above : below;
  const side = height > room && otherRoom > room ? other : preferred;
  // Its class caps its height by `--room` (see the menu's), its own limit kept in a tall window.
  popover.style.setProperty("--room", `${Math.max(Math.floor(side === "below" ? below : above), 0)}px`);
  return side;
}

export function MenuItem({
  children,
  onClick,
  icon,
  danger,
  disabled,
}: {
  children: ReactNode;
  onClick: () => void;
  icon?: ReactNode;
  danger?: boolean;
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      role="menuitem"
      disabled={disabled}
      onClick={onClick}
      className={cn(
        "flex w-full items-center gap-2.5 px-3.5 py-2 text-left text-sm transition-colors outline-none hover:bg-fg/5 focus-visible:bg-fg/10 disabled:opacity-50",
        danger ? "text-danger" : "text-fg",
      )}
    >
      {icon ? <span className="text-muted [&>svg]:size-4">{icon}</span> : null}
      {children}
    </button>
  );
}

export function MenuSeparator() {
  return <div className="my-1 h-px bg-border" />;
}
