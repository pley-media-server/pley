import { describe, expect, it } from "vitest";
import { collectionUrl, itemUrl, libraryUrl, personUrl, playlistUrl } from "./urls";
import { pageOfWebLink } from "./webLinks";

const MACHINE = "0123456789abcdef0123456789abcdef01234567";

/** An id as the server makes them, its check left to the server's own tests (apps/server/src/jellyfin/ids.rs). */
const jellyfinId = (kind: string, number: number) => `${kind}${number.toString(16).padStart(14, "0")}c0ffee00c0ffee00`;

describe("links into Plex's web app", () => {
  const link = (key: string) => `#!/server/${MACHINE}/details?key=${key}`;

  it("open the title their key names", () => {
    expect(pageOfWebLink(link("%2Flibrary%2Fmetadata%2F42"))).toBe(itemUrl(42));
    expect(pageOfWebLink(link("/library/metadata/42")), "not encoded").toBe(itemUrl(42));
    expect(pageOfWebLink(link("%2Flibrary%2Fmetadata%2F42%2Fchildren"))).toBe(itemUrl(42));
    expect(pageOfWebLink(`${link("%2flibrary%2Fmetadata%2F42")}&context=external&X-Plex-Token=t`)).toBe(itemUrl(42));
    expect(pageOfWebLink(`#/server/${MACHINE}/details?key=%2Flibrary%2Fmetadata%2F42`), "without the !").toBe(itemUrl(42));
  });

  it("open collections and playlists by keys of their own", () => {
    expect(pageOfWebLink(link("%2Flibrary%2Fmetadata%2F1000000007"))).toBe(collectionUrl(7));
    expect(pageOfWebLink(link("%2Flibrary%2Fmetadata%2F2000000007"))).toBe(playlistUrl(7));
    expect(pageOfWebLink(link("%2Flibrary%2Fcollections%2F1000000007"))).toBe(collectionUrl(7));
    expect(pageOfWebLink(`#!/server/${MACHINE}/playlist?key=%2Fplaylists%2F2000000007`)).toBe(playlistUrl(7));
  });
});

describe("links into Jellyfin's web app", () => {
  it("open the title their id names", () => {
    const id = jellyfinId("01", 42);
    expect(pageOfWebLink(`#/details?id=${id}&serverId=${MACHINE.slice(0, 32)}`)).toBe(itemUrl(42));
    expect(pageOfWebLink(`#!/details?id=${id}&context=home&serverId=x`), "as many tools write it").toBe(itemUrl(42));
    expect(pageOfWebLink(`#!/item?id=${id}`), "as Emby's web app is linked").toBe(itemUrl(42));
    const dashed = `${id.slice(0, 8)}-${id.slice(8, 12)}-${id.slice(12, 16)}-${id.slice(16, 20)}-${id.slice(20)}`;
    expect(pageOfWebLink(`#/details?id=${dashed.toUpperCase()}`), "a GUID's dashes and capitals").toBe(itemUrl(42));
  });

  it("open what else an id names", () => {
    expect(pageOfWebLink(`#/details?id=${jellyfinId("02", 7)}`)).toBe(libraryUrl(7));
    expect(pageOfWebLink(`#/details?id=${jellyfinId("04", 7)}`)).toBe(personUrl(7));
    expect(pageOfWebLink(`#/details?id=${jellyfinId("07", 7)}`)).toBe(collectionUrl(7));
    expect(pageOfWebLink(`#/details?id=${jellyfinId("08", 7)}`)).toBe(playlistUrl(7));
  });
});

it("links that name nothing of Pley's open no page", () => {
  for (const hash of [
    "",
    "#",
    "#!/",
    "#/home",
    `#!/server/${MACHINE}/details`,
    `#!/server/${MACHINE}/details?key=%2Flibrary%2Fmetadata%2F0`,
    `#!/server/${MACHINE}/details?key=%2Flibrary%2Fmetadata%2F42x`,
    `#!/server/${MACHINE}/details?key=https%3A%2F%2Fevil.example%2Flibrary%2Fmetadata%2F42`,
    `#!/server/${MACHINE}/details?key=%2Flibrary%2Fmetadata%2F${"9".repeat(30)}`,
    `#!/server/${MACHINE}/details?key=%2Flibrary%2Fcollections%2F7`,
    `#!/media/${MACHINE}/com.plexapp.plugins.library?source=1`,
    "#/details",
    "#/details?id=42",
    "#/details?id=//evil.example",
    // A user's, a file's, and another server's, whose ids are any 32 characters.
    `#/details?id=${jellyfinId("03", 7)}`,
    `#/details?id=${jellyfinId("05", 7)}`,
    "#/details?id=f27caa37e5142225cceded48f6553502",
    "#/details?id=01ffffffffffffffc0ffee00c0ffee00",
    `#/details?id=${jellyfinId("01", 0)}`,
    `#/details?id=${jellyfinId("01", 42)}00`,
  ]) {
    expect(pageOfWebLink(hash), hash).toBeNull();
  }
});
