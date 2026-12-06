import { afterEach, describe, expect, it } from "vitest";
import { setLanguage, type Language } from "../src/i18n";
import {
  DATE_FORMATS,
  dateFormatOf,
  englishOrder,
  regionOf,
  setDateTimeFormats,
  setRegion,
  TIME_FORMATS,
  timeFormatOf,
  uses24Hours,
  writeDate,
  writeTime,
  type DateForm,
  type DateFormat,
  type TimeFormat,
} from "../src/i18n/dates";
// Shared with every app's tests, which must offer the same choices and write the same dates and times.
import fixture from "./fixtures/date-format.json";

const FORMS: DateForm[] = ["full", "long", "short", "weekday"];

/** "2026-12-05" as a local date, at noon. */
function day(iso: string): Date {
  const [y, m, d] = iso.split("-").map(Number);
  return new Date(y!, m! - 1, d!, 12);
}

afterEach(() => {
  setLanguage("en");
  setRegion(() => null);
  setDateTimeFormats("auto", "auto");
});

describe("date and time formats, as the shared fixture has them", () => {
  it("offers the choices in the fixture's order", () => {
    expect([...DATE_FORMATS]).toEqual(fixture.dateFormats);
    expect([...TIME_FORMATS]).toEqual(fixture.timeFormats);
  });

  it("finds a tag's region", () => {
    for (const c of fixture.regionOf) expect([c.tag, regionOf(c.tag)]).toEqual([c.tag, c.out]);
  });

  it("orders English by the region", () => {
    for (const c of fixture.englishOrder) expect([c.region, englishOrder(c.region)]).toEqual([c.region, c.out]);
  });

  it("writes each date format", () => {
    for (const c of fixture.dates) {
      setLanguage(c.language as Language);
      for (const form of FORMS) {
        const want = (c as Record<string, string | undefined>)[form];
        if (want === undefined) continue;
        expect([c.language, c.format, c.date, form, writeDate(day(c.date), form, c.format as DateFormat)]).toEqual([c.language, c.format, c.date, form, want]);
      }
    }
  });

  it("writes English's Automatic in the region's order", () => {
    setLanguage("en");
    for (const c of fixture.automaticEnglish) {
      setRegion(() => c.region);
      for (const form of FORMS) {
        expect([c.region, form, writeDate(day(c.date), form, "auto")]).toEqual([c.region, form, (c as Record<string, string | null>)[form]]);
      }
    }
  });

  it("writes times on the clock picked, else the device's", () => {
    for (const c of fixture.times) {
      const [h, m] = c.time.split(":").map(Number);
      const at = new Date(2026, 11, 5, h, m);
      expect([c.format, c.device24, c.time, writeTime(at, uses24Hours(c.device24, c.format as TimeFormat))]).toEqual([c.format, c.device24, c.time, c.out]);
    }
  });
});

describe("date and time formats kept on the TV", () => {
  it("reads back what was kept, Automatic for anything else", () => {
    expect(dateFormatOf("dmy-dots")).toBe("dmy-dots");
    expect(dateFormatOf("d/m/y")).toBe("auto");
    expect(dateFormatOf(undefined)).toBe("auto");
    expect(timeFormatOf("24")).toBe("24");
    expect(timeFormatOf(24)).toBe("auto");
  });

  it("writes with the formats picked when none is given", () => {
    setDateTimeFormats("ymd", "24");
    expect(writeDate(day("2026-12-05"), "full")).toBe("2026-12-05");
    expect(uses24Hours(false)).toBe(true);
  });

  it("writes French's Automatic as French does", () => {
    setLanguage("fr");
    expect(writeDate(day("2026-12-05"), "full", "auto")).toMatch(/^5 déc\.? 2026$/);
  });

  it("names the month as a date says it in the other languages", () => {
    setLanguage("fr");
    expect(writeDate(day("2026-12-05"), "long", "dmy")).toBe("5 décembre 2026");
    setLanguage("pl");
    expect(writeDate(day("2026-12-05"), "long", "dmy")).toBe("5 grudnia 2026");
    setLanguage("es");
    expect(writeDate(day("2026-12-05"), "long", "dmy")).toBe("5 diciembre 2026");
    setLanguage("zh-CN");
    expect(writeDate(day("2026-12-05"), "short", "mdy")).toBe("12月 5");
  });
});
