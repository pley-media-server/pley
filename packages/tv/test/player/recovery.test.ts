import { describe, expect, it } from "vitest";
import { errorName, Recovery, type EngineError } from "../../src/player/recovery";

const audio: EngineError = { kind: "unsupported", audio: true, container: false, detail: "audio" };
const video: EngineError = { kind: "unsupported", audio: false, container: false, detail: "video" };
const container: EngineError = { kind: "unsupported", audio: false, container: true, detail: "container" };

describe("an error that says nothing of what failed (AVPlay's)", () => {
  const vague: EngineError = { kind: "unsupported", audio: false, container: true, detail: "PLAYER_ERROR_NOT_SUPPORTED_FILE", vague: true };
  const vagueAudio: EngineError = { ...audio, vague: true };

  it("gets the session again as it was, once per item, before the ladder", () => {
    const r = new Recovery();
    expect(r.decide(vague, "direct", "hevc", "eac3")).toEqual({ kind: "new_session", mode: null, reason: null });
    expect([r.fallbackMode, r.fallbackReason, r.refusedAudio]).toEqual([null, null, []]);
    expect(r.decide(vague, "direct", "hevc", "eac3")).toEqual({ kind: "new_session", mode: "remux", reason: "unplayable" });
    // Its audio is tried as it is again before it is refused.
    const a = new Recovery();
    expect(a.decide(vagueAudio, "direct", "hevc", "eac3")).toEqual({ kind: "new_session", mode: null, reason: null });
    expect(a.decide(vagueAudio, "direct", "hevc", "eac3")).toEqual({ kind: "new_session", mode: null, reason: "audio_unplayable" });
    expect(a.refusedAudio).toEqual(["eac3"]);
  });

  it("keeps a fallback's mode, and isn't tried again on Retry, only for a new item", () => {
    const r = new Recovery();
    r.decide(container, "direct", "h264");
    expect(r.decide(vague, "remux", "h264")).toEqual({ kind: "new_session", mode: "remux", reason: null });
    r.retry();
    expect(r.decide(vague, "remux", "h264")).toEqual({ kind: "new_session", mode: "transcode", reason: "unplayable" });
    r.newItem();
    expect(r.decide(vague, "direct", "h264")).toEqual({ kind: "new_session", mode: null, reason: null });
  });

  it("is named to the server only by the player's name for it, never by its words", () => {
    expect(errorName(vague)).toBe("PLAYER_ERROR_NOT_SUPPORTED_FILE");
    expect(errorName({ kind: "other", detail: "PIPELINE_ERROR_DECODE: video decoder failed" })).toBe("PIPELINE_ERROR_DECODE");
    expect(errorName({ kind: "network", detail: "couldn't reach http://nas:7539/api/media/pley_mk_KEY/master.m3u8" })).toBeNull();
    expect(errorName({ kind: "unsupported", audio: false, container: false, detail: "the TV couldn't decode it" })).toBeNull();
    expect(errorName({ kind: "other", detail: "PLAYER_ERROR_GENEREIC http://nas:7539/api/media/pley_mk_KEY" })).toBe("PLAYER_ERROR_GENEREIC");
    expect(errorName({ kind: "stopped", message: "STOPPED" })).toBeNull();
  });
});

describe("audio the TV fails to play", () => {
  it("is refused at once, in the same mode, once per codec", () => {
    const r = new Recovery();
    expect(r.decide(audio, "direct", "hevc", "EAC3")).toEqual({ kind: "new_session", mode: null, reason: "audio_unplayable" });
    expect(r.refusedAudio).toEqual(["eac3"]);
    expect(r.fallbackMode).toBeNull();
    expect(r.fallbackReason).toBe("audio_unplayable");
    // The file's AC-3, which the server played next, fails too: refused as well.
    expect(r.decide(audio, "remux", "hevc", "ac3")).toEqual({ kind: "new_session", mode: null, reason: "audio_unplayable" });
    expect(r.refusedAudio).toEqual(["eac3", "ac3"]);
    // A codec refused already, AAC, or none known: the ladder as before.
    expect(r.decide(audio, "remux", "hevc", "eac3")).toEqual({ kind: "new_session", mode: "transcode", reason: "unplayable" });
    expect(r.decide(audio, "transcode", "hevc", "aac")).toEqual({ kind: "fail", failure: "unplayable", detail: "audio" });
    expect(r.refusedAudio).toEqual(["eac3", "ac3"]);
    expect(new Recovery().decide(audio, "direct", "h264", "aac")).toEqual({ kind: "new_session", mode: "remux", reason: "unplayable" });
    expect(new Recovery().decide(audio, "direct", "h264")).toEqual({ kind: "new_session", mode: "remux", reason: "unplayable" });
    // A video failure refuses nothing, whatever the audio.
    const v = new Recovery();
    expect(v.decide(video, "direct", "h264", "eac3")).toEqual({ kind: "new_session", mode: "transcode", reason: "unplayable" });
    expect(v.refusedAudio).toEqual([]);
  });

  it("keeps a fallback's mode", () => {
    const r = new Recovery();
    r.decide(container, "direct", "h264");
    expect(r.decide(audio, "remux", "h264", "truehd")).toEqual({ kind: "new_session", mode: "remux", reason: "audio_unplayable" });
    expect(r.fallbackMode).toBe("remux");
  });

  it("is forgotten for a new item, not on Retry or another quality", () => {
    const r = new Recovery();
    r.decide(audio, "direct", "h264", "eac3");
    r.retry();
    r.qualityChanged();
    expect(r.refusedAudio).toEqual(["eac3"]);
    r.newItem();
    expect(r.refusedAudio).toEqual([]);
    expect(r.decide(audio, "direct", "h264", "eac3")).toEqual({ kind: "new_session", mode: null, reason: "audio_unplayable" });
  });
});
