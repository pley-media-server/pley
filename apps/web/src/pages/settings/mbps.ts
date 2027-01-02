import { currentLocale } from "@/i18n";

/** The lowest limit the server takes, in kbps: the lowest quality's. */
const LEAST_KBPS = 2_000;
const MOST_KBPS = 10_000_000;

/** A limit in kbps as its field shows it, in Mbps; none (0) is empty. */
export function mbpsOf(kbps: number | null | undefined): string {
  if (!kbps) return "";
  return new Intl.NumberFormat(currentLocale(), { maximumFractionDigits: 3, useGrouping: false }).format(kbps / 1000);
}

/** What was typed in a limit's field, in kbps: 0 when empty, `null` when it can't be a limit. */
export function kbpsOf(typed: string): number | null {
  const text = typed.trim().replace(",", ".");
  if (!text) return 0;
  if (!/^\d+(\.\d+)?$/.test(text)) return null;
  const kbps = Math.round(Number(text) * 1000);
  return kbps >= LEAST_KBPS && kbps <= MOST_KBPS ? kbps : null;
}

/** What to share of a measured upload: four fifths, in whole Mbps, so that the rest of the home still gets through. */
export function suggestedKbps(measured: number): number {
  return Math.max(LEAST_KBPS, Math.floor((measured * 0.8) / 1000) * 1000);
}
