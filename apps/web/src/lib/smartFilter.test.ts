import { describe, expect, it } from "vitest";
import { describeSmartFilter, smartFilterOf } from "./smartFilter";

describe("smart filters", () => {
  it("turn the library page's filters into Plex's syntax", () => {
    expect(smartFilterOf({ sort: "year", order: "desc", watched: false, genre: "Science Fiction" })).toBe(
      "genre=Science+Fiction&unwatched=1&sort=year%3Adesc",
    );
    expect(smartFilterOf({ sort: "title", order: "asc", watched: true, year: 1999 })).toBe("year=1999&unwatched=0&sort=titleSort");
    expect(smartFilterOf({ sort: "bitrate", order: "desc", year: 2020, resolution: "4k", dynamic_range: "dolby_vision", watched: false })).toBe(
      "year=2020&resolution=4k&dynamicRange=dolby_vision&unwatched=1&sort=mediaBitrate%3Adesc",
    );
    // Plex's syntax has no author: the filter lists by title.
    expect(smartFilterOf({ sort: "author", order: "asc", genre: "Fantasy" })).toBe("genre=Fantasy");
  });

  it("are described in words", () => {
    expect(describeSmartFilter("type=1&genre=Comedy&unwatched=1&sort=year%3Adesc")).toEqual([
      "Genre: Comedy",
      "Unwatched",
      "Newest first",
    ]);
    // As python-plexapi writes them.
    expect(describeSmartFilter("year%3E%3E=2019&sort=movie.addedAt:desc&includeGuids=1&limit=20")).toEqual([
      "After 2019",
      "Recently added first",
      "At most 20",
    ]);
    expect(describeSmartFilter("resolution=4k&dynamicRange=hdr")).toEqual(["4K", "Any HDR"]);
    expect(describeSmartFilter("resolution=1080&dynamicRange=hdr10plus")).toEqual(["1080p", "HDR+"]);
    expect(describeSmartFilter("resolution=8k")).toEqual(["Resolution: 8k"]);
    expect(describeSmartFilter("videoCodec=hevc")).toEqual(["videoCodec: hevc"]);
  });
});
