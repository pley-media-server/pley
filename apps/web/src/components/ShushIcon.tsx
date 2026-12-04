import { cn } from "@/lib/cn";

/**
 * A finger to the lips, on Lucide's 24 grid and in its strokes so it sits
 * beside Lucide's icons: the mark of a title whose spoilers are hidden.
 * The Android app draws the same paths.
 */
export const SHUSH_PATHS = [
  // The finger and the fist under it, knuckles out.
  "M10 21V5a2 2 0 0 1 4 0v8h2.5a1.33 1.33 0 0 1 0 2.67a1.33 1.33 0 0 1 0 2.67a1.33 1.33 0 0 1 0 2.66Z",
  "M14 15.67h2.5M14 18.33h2.5",
  // The lips either side of it, and the line between them.
  "M10 7.6C8.9 6.6 8 5.8 6.7 5.8c-1.8 0-3.4 2-4.95 4.7c1.6 3.2 4.6 5.4 8.25 5.6",
  "M14 7.6c1.1-1 2-1.8 3.3-1.8c1.8 0 3.4 2 4.95 4.7c-1.2 1.75-2.65 2.9-4.5 3.4",
  "M5.5 11.1q2.25.3 4.5.25M14 11.35q2.25-.05 4.5-.3",
] as const;

export function ShushIcon({ className, strokeWidth = 2 }: { className?: string; strokeWidth?: number }) {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={strokeWidth}
      strokeLinecap="round"
      strokeLinejoin="round"
      className={cn("size-4 shrink-0", className)}
      aria-hidden
    >
      {SHUSH_PATHS.map((d) => (
        <path key={d} d={d} />
      ))}
    </svg>
  );
}
