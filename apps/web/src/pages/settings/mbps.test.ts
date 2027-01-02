import { describe, expect, it } from "vitest";
import { kbpsOf, mbpsOf, suggestedKbps } from "./mbps";

describe("limits in Mbps", () => {
  it("reads what was typed", () => {
    expect(kbpsOf("")).toBe(0);
    expect(kbpsOf(" 10 ")).toBe(10_000);
    expect(kbpsOf("7.5")).toBe(7_500);
    expect(kbpsOf("7,5")).toBe(7_500);
    expect(kbpsOf("2")).toBe(2_000);
  });

  it("refuses what the server would", () => {
    for (const typed of ["1.9", "0", "-5", "10001", "fast", "1,000.5", "5 Mbps"]) expect(kbpsOf(typed)).toBeNull();
  });

  it("shows a limit as it is typed", () => {
    expect(mbpsOf(0)).toBe("");
    expect(mbpsOf(undefined)).toBe("");
    expect(mbpsOf(7_500)).toBe("7.5");
    expect(mbpsOf(1_000_000)).toBe("1000");
  });

  it("suggests four fifths of a measured upload", () => {
    expect(suggestedKbps(23_456)).toBe(18_000);
    expect(suggestedKbps(1_000)).toBe(2_000);
  });
});
