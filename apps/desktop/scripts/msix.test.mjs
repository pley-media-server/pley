import { existsSync, readFileSync, readdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { manifest, storeVersion, wholeIndex } from "./msix.mjs";

const app = join(dirname(fileURLToPath(import.meta.url)), "..");
const template = readFileSync(join(app, "msix/AppxManifest.xml"), "utf8");

describe("the Microsoft Store's package", () => {
  it("has a version the Store takes: the first number never 0, the last always", () => {
    expect(storeVersion("0.1.17")).toBe("1.1.17.0");
    expect(storeVersion("0.2.0")).toBe("1.2.0.0");
    expect(storeVersion("1.0.0")).toBe("2.0.0.0");
  });

  it("refuses a version it can't write", () => {
    for (const version of ["", "1.2", "1.2.3.4", "1.2.3-beta", "0.1.65536"]) expect(() => storeVersion(version)).toThrow();
  });

  it("puts this version in its manifest", () => {
    const { version } = JSON.parse(readFileSync(join(app, "package.json"), "utf8"));
    const written = manifest(template, version);
    expect(written).toContain(`Version="${storeVersion(version)}"`);
    expect(written).not.toContain("{{");
  });

  it("names the languages the app is in", () => {
    const named = [...template.matchAll(/<Resource Language="([^"]+)"/g)].map((m) => m[1]);
    const locales = readdirSync(join(app, "src/locales")).map((file) => file.replace(".json", ""));
    expect(named[0]).toBe("en-US");
    // The two Chinese ones are told apart by their region, the others go by their language.
    expect(named.map((tag) => (tag.startsWith("zh") ? tag : tag.slice(0, 2))).sort()).toEqual(locales.sort());
  });

  it("has every picture the manifest names, at each scale", () => {
    const pictures = [...template.matchAll(/Assets\\(\w+)\.png/g)].map((m) => m[1]);
    expect(pictures).toHaveLength(3);
    for (const picture of pictures) {
      for (const scale of [100, 200]) expect(existsSync(join(app, `msix/Assets/${picture}.scale-${scale}.png`)), `${picture} at ${scale}`).toBe(true);
    }
  });

  it("keeps every picture in one index", () => {
    const index = '<index root="\\" startIndexAt="\\" />';
    const config = `<resources>\n  <packaging>\n    <autoResourcePackage qualifier="Scale" />\n  </packaging>\n  ${index}\n</resources>`;
    expect(wholeIndex(config)).toBe(`<resources>\n  ${index}\n</resources>`);
    expect(() => wholeIndex("<resources />")).toThrow();
  });
});
