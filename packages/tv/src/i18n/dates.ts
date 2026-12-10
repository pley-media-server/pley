/**
 * Dates and times as Settings' Date format and Time format write them,
 * apart from the language: "5 Dec 2026" or "05.12.2026" in English, a
 * 24-hour clock on a TV set to 12 hours. Every app writes them the same
 * way (packages/tv/test/fixtures/date-format.json).
 *
 * Automatic takes the server's default where an administrator chose one
 * (`GET /api/server`'s `date_format` and `time_format`). Else it writes a
 * date as the language shown does, except English, whose order is the
 * region's: month first in the United States and the few regions that
 * write it so, day first everywhere else. Its words (month and weekday
 * names) are always the language shown's.
 */
import { signal } from "@preact/signals";
import { currentLanguage, deviceTagsNow, formatDate } from "./index";

export const DATE_FORMATS = ["auto", "dmy", "mdy", "dmy-dots", "dmy-slashes", "mdy-slashes", "ymd"] as const;
export type DateFormat = (typeof DATE_FORMATS)[number];
export const TIME_FORMATS = ["auto", "24", "12"] as const;
export type TimeFormat = (typeof TIME_FORMATS)[number];

/**
 * How much of a date is written: "full" with the year ("5 Dec 2026"),
 * "long" with the month's whole name ("5 December 2026"), "short" without
 * the year ("5 Dec"), "weekday" with the day of the week and no year
 * ("Sat 5 Dec").
 */
export type DateForm = "full" | "long" | "short" | "weekday";

/** The regions that write the month before the day in English (CLDR's en-US, en-CA, en-PH and the US's territories). */
const MONTH_FIRST = ["US", "CA", "PH", "PR", "GU", "VI", "AS", "MP", "UM", "FM", "MH", "PW"];

const dateFormat = signal<DateFormat>("auto");
const timeFormat = signal<TimeFormat>("auto");
const serverDate = signal<DateFormat>("auto");
const serverTime = signal<TimeFormat>("auto");
let regionNow: () => string | null = () => null;

/** The date and time formats picked in Settings (Automatic until one is); components that write dates draw again. */
export function setDateTimeFormats(date: DateFormat, time: TimeFormat): void {
  dateFormat.value = date;
  timeFormat.value = time;
}

/**
 * The server's default formats, as `GET /api/server` names them, which
 * Automatic takes (Automatic for one this app doesn't know, or none, from
 * a server before them); components that write dates draw again.
 */
export function setServerFormats(date: unknown, time: unknown): void {
  serverDate.value = dateFormatOf(date);
  serverTime.value = timeFormatOf(time);
}

/**
 * The format written with: the one picked on this device, else the
 * server's default, Automatic's own rule ("auto") when it has none either.
 */
export function inherited<F extends DateFormat | TimeFormat>(picked: F, server: F): F {
  return picked === "auto" ? server : picked;
}

/** Where the device's region comes from (the platform's own, else the region of its first language). */
export function setRegion(region: () => string | null | undefined): void {
  regionNow = () => region() ?? regionOf(deviceTagsNow()[0]);
}

/** A date format from what was kept; Automatic for anything else. */
export function dateFormatOf(value: unknown): DateFormat {
  return DATE_FORMATS.find((f) => f === value) ?? "auto";
}

/** A time format from what was kept; Automatic for anything else. */
export function timeFormatOf(value: unknown): TimeFormat {
  return TIME_FORMATS.find((f) => f === value) ?? "auto";
}

/** The region of a language tag ("de-DE", "en_GB", "zh-Hant-TW" → "DE", "GB", "TW"), if it has one. */
export function regionOf(tag: string | null | undefined): string | null {
  const parts = (tag ?? "").trim().replace(/\..*$/, "").split(/[-_]/);
  for (let i = 1; i < parts.length; i++) {
    const part = parts[i]!;
    if (/^[A-Za-z]{2}$/.test(part) || /^\d{3}$/.test(part)) return part.toUpperCase();
  }
  return null;
}

/** English's order in a region: "mdy" in the United States and the regions that write it so (and with none), else "dmy". */
export function englishOrder(region: string | null | undefined): "dmy" | "mdy" {
  return !region || MONTH_FIRST.indexOf(region.toUpperCase()) >= 0 ? "mdy" : "dmy";
}

/** Whether times are written on a 24-hour clock: the format picked, else the server's, else the device's (`device24`). */
export function uses24Hours(device24: boolean, format: TimeFormat = timeFormat.value): boolean {
  const written = inherited(format, serverTime.value);
  return written === "auto" ? device24 : written === "24";
}

/**
 * The words Chinese and Japanese write before a 12-hour time for the morning and
 * the afternoon, as every other app writes them ("午後9:05", "下午9:05"); the
 * other languages write "AM" and "PM" after it.
 */
const HALVES_OF_THE_DAY: Partial<Record<string, readonly [string, string]>> = {
  ja: ["午前", "午後"],
  "zh-CN": ["上午", "下午"],
  "zh-TW": ["上午", "下午"],
};

/**
 * A time of day: "21:05" on a 24-hour clock, "9:05 PM" ("午後9:05" in Japanese,
 * "下午9:05" in Chinese) on a 12-hour one. Japanese counts its hours from 0, as
 * its clocks do: noon is "午後0:00".
 */
export function writeTime(date: Date, hours24: boolean): string {
  const h = date.getHours();
  const m = pad2(date.getMinutes());
  if (hours24) return `${pad2(h)}:${m}`;
  const language = currentLanguage();
  const h12 = h % 12 === 0 && language !== "ja" ? 12 : h % 12;
  const halves = HALVES_OF_THE_DAY[language];
  if (halves) return `${halves[h < 12 ? 0 : 1]}${h12}:${m}`;
  return `${h12}:${m} ${h < 12 ? "AM" : "PM"}`;
}

const AUTOMATIC: Record<DateForm, Intl.DateTimeFormatOptions> = {
  full: { day: "numeric", month: "short", year: "numeric" },
  long: { day: "numeric", month: "long", year: "numeric" },
  short: { day: "numeric", month: "short" },
  weekday: { weekday: "short", day: "numeric", month: "short" },
};

/** `date` as the date format picked (else the server's) writes it, in the language shown. */
export function writeDate(date: Date, form: DateForm, format: DateFormat = dateFormat.value): string {
  const lang = currentLanguage();
  const written = inherited(format, serverDate.value);
  const style = written === "auto" && lang === "en" ? englishOrder(regionNow()) : written;
  if (style === "auto" && form === "weekday" && lang === "de") return germanWeekday(date);
  if (style === "auto") return formatDate(date, AUTOMATIC[form]);
  return dateIn(style, date, form, lang === "en" ? ENGLISH : localWords);
}

/**
 * German's weekday and date as every app writes them, "Sa., 5. Dez.": ICU
 * versions disagree on the comma written together, not on the parts.
 */
function germanWeekday(date: Date): string {
  const weekday = formatDate(date, { weekday: "short" }).replace(/\.$/, "");
  return `${weekday}., ${formatDate(date, { day: "numeric", month: "short" })}`;
}

/** The words a date is written with: the month's name (short or whole) and the weekday's short name. */
interface DateWords {
  month(date: Date, long: boolean): string;
  weekday(date: Date): string;
}

const MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const DAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

const ENGLISH: DateWords = {
  month: (date, long) => (long ? MONTHS[date.getMonth()]! : MONTHS[date.getMonth()]!.slice(0, 3)),
  weekday: (date) => DAYS[date.getDay()]!,
};

/*
 * The other languages' names come from Intl. The TVs' engines (Chromium 53
 * and 56) have no formatToParts, so a month's name is the day and month
 * written together, without the day: that keeps Polish's "grudnia", the
 * month's name as a date says it, where the month alone is "grudzień".
 */
const localWords: DateWords = {
  month(date, long) {
    const lang = currentLanguage();
    // Chinese and Japanese write a month as its number: "12月".
    if (lang === "zh-CN" || lang === "zh-TW" || lang === "ja") return `${date.getMonth() + 1}月`;
    const written = formatDate(date, { day: "numeric", month: long ? "long" : "short" });
    // Spanish writes "5 de diciembre": the "de" goes with the day.
    return written.replace(/\d+/g, "").replace(/^[\s.,]+|[\s,]+$/g, "").replace(/^de\s+/, "");
  },
  weekday: (date) => formatDate(date, { weekday: "short" }),
};

function dateIn(style: Exclude<DateFormat, "auto">, date: Date, form: DateForm, words: DateWords): string {
  const d = date.getDate();
  const y = date.getFullYear();
  const dd = pad2(d);
  const mm = pad2(date.getMonth() + 1);
  const day = form === "weekday" ? `${words.weekday(date)} ` : "";
  switch (style) {
    case "dmy": {
      const month = words.month(date, form === "long");
      return form === "full" || form === "long" ? `${d} ${month} ${y}` : `${day}${d} ${month}`;
    }
    case "mdy": {
      const month = words.month(date, form === "long");
      if (form === "full" || form === "long") return `${month} ${d}, ${y}`;
      return form === "weekday" ? `${words.weekday(date)}, ${month} ${d}` : `${month} ${d}`;
    }
    case "dmy-dots":
      return form === "full" || form === "long" ? `${dd}.${mm}.${y}` : `${day}${dd}.${mm}.`;
    case "dmy-slashes":
      return form === "full" || form === "long" ? `${dd}/${mm}/${y}` : `${day}${dd}/${mm}`;
    case "mdy-slashes":
      return form === "full" || form === "long" ? `${mm}/${dd}/${y}` : `${day}${mm}/${dd}`;
    case "ymd":
      return form === "full" || form === "long" ? `${y}-${mm}-${dd}` : `${day}${mm}-${dd}`;
  }
}

function pad2(n: number): string {
  return n < 10 ? `0${n}` : String(n);
}
