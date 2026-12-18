import { useEffect, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { usePlaybackStatus } from "@/api/hooks";
import type { MediaFile, MediaStream, PlaybackInfo, PlaybackMethod, TranscodeInfo, TranscodePipeline } from "@/api/types";
import { currentLocale, t as translate } from "@/i18n";
import { cn } from "@/lib/cn";
import { codecLabel, dynamicRangeLabel, formatBitrate, resolutionLabel } from "@/lib/format";

/** What each way of playing is called (as in Plex): "Direct play", "Direct stream", "Transcoding". */
function methodName(method: PlaybackMethod): string {
  return translate(`details.method.${method}`, { ns: "player" });
}

/** How a session plays, in a few words: a direct stream says when its audio is converted. */
export function methodLabel(info: Pick<PlaybackInfo, "method" | "audio_converted">): string {
  return info.method === "remux" && info.audio_converted
    ? `${methodName("remux")} · ${translate("details.audioTranscoding", { ns: "player" })}`
    : methodName(info.method);
}

const ENCODERS: Record<string, string> = {
  libx264: "x264",
  libx265: "x265",
  h264_nvenc: "NVIDIA NVENC",
  hevc_nvenc: "NVIDIA NVENC",
  h264_qsv: "Intel Quick Sync",
  hevc_qsv: "Intel Quick Sync",
  h264_amf: "AMD AMF",
  hevc_amf: "AMD AMF",
  h264_vaapi: "VA-API",
  hevc_vaapi: "VA-API",
  h264_videotoolbox: "VideoToolbox",
  hevc_videotoolbox: "VideoToolbox",
  h264_vulkan: "Vulkan",
  hevc_vulkan: "Vulkan",
  h264_rkmpp: "Rockchip MPP",
  hevc_rkmpp: "Rockchip MPP",
  h264_v4l2m2m: "V4L2",
};

/** Where the transcoder works: "GPU", "GPU and CPU", "CPU". */
function pipelineName(pipeline: TranscodePipeline): string {
  return translate(`details.pipeline.${pipeline}`, { ns: "player" });
}

/** A video stream as `"HEVC 4K Dolby Vision P8.1"`, `"HEVC 4K Dolby Vision P7 FEL"`. */
export function videoLabel(v: MediaStream | undefined): string {
  if (!v) return "";
  return [codecLabel(v.codec), resolutionLabel(v.width, v.height), dynamicRangeLabel(v)].filter(Boolean).join(" ");
}

/**
 * What the screen gets of HDR video: the live transcode's tone mapping when
 * there is one, else what the server said ("HDR10 (Dolby Vision base
 * layer)"), else nothing (SDR video, or an older server).
 */
export function shownAsLabel(info: PlaybackInfo, live: TranscodeInfo | null): string | null {
  if (live?.tonemap) return translate("details.toneMapped", { ns: "player", method: live.tonemap });
  return info.video_range ?? null;
}

/** An audio stream as `"TrueHD 7.1"`. */
export function audioLabel(a: MediaStream | undefined): string {
  return a ? soundLabel(a.codec, a.channels) : "";
}

/** Sound as `"AAC 2.0"`, `"EAC3 5.1"`: a codec and its channels, as Playback details write them (a live channel's too). */
export function soundLabel(codec: string | null | undefined, count: number | null | undefined): string {
  const channels = count ? ({ 1: "1.0", 2: "2.0", 3: "2.1", 6: "5.1", 7: "6.1", 8: "7.1" } as Record<number, string>)[count] : null;
  return [codecLabel(codec), channels ?? (count ? `${count}ch` : null)].filter(Boolean).join(" ");
}

/** The transcoder's `"H.264 1920×1080"` as `"H.264 1080p"`. */
export function simplified(text: string): string {
  return text.replace(/(\d+)×(\d+)/, (whole, w: string, h: string) => resolutionLabel(Number(w), Number(h)) ?? whole);
}

/** What an FFmpeg encoder is called: `"h264_nvenc"` is `"NVIDIA NVENC"`; one without a name here, as FFmpeg has it. */
export function encoderName(encoder: string): string {
  return ENCODERS[encoder] ?? encoder;
}

/** The encoder, and where it runs: `"NVIDIA NVENC (GPU)"`, `"x264 veryfast (CPU)"`. */
export function encoderLabel(t: TranscodeInfo): string {
  const name = t.encoder ? encoderName(t.encoder) : null;
  const where = t.pipeline && t.pipeline !== "copy" ? `(${pipelineName(t.pipeline)})` : null;
  return [name, t.preset, where].filter(Boolean).join(" ");
}

/** A line of the details: what it is, and its value. */
export function Row({ label, children }: { label: string; children: ReactNode }) {
  return (
    <>
      <dt className="text-white/45">{label}</dt>
      <dd className="min-w-0 text-white/85">{children}</dd>
    </>
  );
}

/** Each way in the badge's color, as the apps write it. */
const METHOD_TEXT: Record<PlaybackMethod, string> = {
  direct: "text-success",
  remux: "text-info",
  transcode: "text-accent",
};

/** This device's side, as far as a browser tells it (no decoder, no audio output). */
interface DeviceSide {
  picture: { width: number; height: number } | null;
  frames: { dropped: number; total: number } | null;
  display: { width: number; height: number; hdr: boolean } | null;
}

function readDevice(video: HTMLVideoElement | null): DeviceSide {
  const quality = video?.getVideoPlaybackQuality?.();
  const ratio = window.devicePixelRatio || 1;
  const width = Math.round(window.screen.width * ratio);
  const height = Math.round(window.screen.height * ratio);
  return {
    picture: video?.videoWidth ? { width: video.videoWidth, height: video.videoHeight } : null,
    frames: quality?.totalVideoFrames ? { dropped: quality.droppedVideoFrames, total: quality.totalVideoFrames } : null,
    display: width ? { width, height, hdr: !!window.matchMedia?.("(dynamic-range: high)").matches } : null,
  };
}

/** This device's lines while the details show, read again each second for the dropped frames. */
function useDeviceSide(element: (() => HTMLVideoElement | null) | undefined, open: boolean): DeviceSide | null {
  const [side, setSide] = useState<DeviceSide | null>(null);
  useEffect(() => {
    if (!open || !element) return;
    const read = () => setSide(readDevice(element()));
    const first = window.setTimeout(read, 0);
    const timer = window.setInterval(read, 1000);
    return () => {
      window.clearTimeout(first);
      window.clearInterval(timer);
    };
  }, [open, element]);
  return open && element ? side : null;
}

/**
 * How this video plays, in the menu's Playback details and the badge's
 * tooltip, as the apps' Playback details show it: the way (direct play,
 * direct stream, transcoding), the server's reasons, then what goes in and
 * what comes out, with a transcode's numbers live while it shows; then this
 * device's side: the picture, dropped frames, the display.
 */
export function PlaybackDetails({
  info,
  file,
  audioIndex,
  note,
  positionMs,
  open,
  element,
}: {
  info: PlaybackInfo | null;
  file: MediaFile | null;
  /** The audio track playing. */
  audioIndex: number | null;
  /** Why it plays this way, from the player (a fallback after the original didn't play). */
  note: string | null;
  positionMs: number;
  open: boolean;
  /** The element playing, for this device's lines. */
  element?: () => HTMLVideoElement | null;
}) {
  const { t } = useTranslation("player");
  const device = useDeviceSide(element, open);
  const status = usePlaybackStatus(info?.session_id ?? null, open && !!info && info.method !== "direct");
  if (!info) return null;
  const live = info.method === "direct" ? null : (status.data?.transcode ?? null);
  const streams = file?.streams ?? [];
  const video = streams.find((s) => s.kind === "video");
  const audios = streams.filter((s) => s.kind === "audio");
  const audio =
    audios.find((s) => s.index === (audioIndex ?? info.audio_index)) ?? audios.find((s) => s.default) ?? audios[0];
  // The file as it is needs no reason; a fallback's says why it plays so. Nothing more specific known: the method says it.
  const why = info.method === "direct" ? note : (note ?? info.reasons?.join(" ") ?? info.reason ?? null);
  const pending = "…";

  const videoIn = live?.video_in ? simplified(live.video_in) : videoLabel(video);
  const audioIn = live?.audio_in ?? audioLabel(audio);
  const converting = info.method !== "direct";
  const videoRow =
    converting && live?.video !== "copy"
      ? `${videoIn} → ${live?.video_out ? `${simplified(live.video_out)}${live.tonemap ? " SDR" : ""}` : pending}`
      : videoIn;
  const audioRow =
    converting && live?.audio !== "copy" ? `${audioIn} → ${live?.audio_out ?? pending}` : audioIn;
  const bitrate = formatBitrate(file?.bitrate);
  const bitrateRow = live?.bitrate_out && bitrate ? `${bitrate} → ${formatBitrate(live.bitrate_out)}` : bitrate;
  const ahead = live ? Math.max(0, Math.round((live.transcoded_ms - positionMs) / 1000)) : 0;
  const shownAs = video ? shownAsLabel(info, live) : null;

  return (
    <div className="px-4 pb-3 pt-1">
      <div className="flex items-center justify-between gap-2">
        <span className={cn("text-sm font-semibold", METHOD_TEXT[info.method])}>{methodLabel(info)}</span>
        {live?.pipeline && live.video === "transcode" ? (
          <span className="rounded bg-white/10 px-1.5 py-0.5 text-[10px] font-semibold tracking-wide text-white/75">
            {pipelineName(live.pipeline)}
          </span>
        ) : null}
      </div>
      {why ? <p className="mt-0.5 text-xs leading-snug text-white/65">{why}</p> : null}
      <dl className="mt-2.5 grid empty:hidden grid-cols-[auto_1fr] gap-x-3 gap-y-1 text-xs tabular-nums">
        {video ? <Row label={t("details.video")}>{videoRow}</Row> : null}
        {audio ? <Row label={t("details.audio")}>{audioRow}</Row> : null}
        {bitrateRow ? <Row label={t("details.bitrate")}>{bitrateRow}</Row> : null}
        {live?.video === "transcode" && live.encoder ? <Row label={t("details.encoder")}>{encoderLabel(live)}</Row> : null}
        {shownAs ? <Row label={t("details.shownAs")}>{shownAs}</Row> : null}
        {live?.subtitle_burn ? <Row label={t("details.subtitles")}>{t("details.burnedIn")}</Row> : null}
        {live?.speed ? (
          <Row label={t("details.speed")}>
            {t("details.realTime", {
              speed: live.speed.toLocaleString(currentLocale(), { minimumFractionDigits: 1, maximumFractionDigits: 1 }),
            })}
            {ahead > 0 ? ` · ${t("details.ready", { seconds: ahead })}` : ""}
          </Row>
        ) : null}
      </dl>
      {device && (device.picture || device.frames || device.display) ? (
        <>
          <div className="mt-3 border-t border-white/10 pt-2.5 text-xs font-medium text-white/45">{t("details.device")}</div>
          <dl className="mt-1.5 grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 text-xs tabular-nums">
            {device.picture ? (
              <Row label={t("details.picture")}>{`${n(device.picture.width)} × ${n(device.picture.height)}`}</Row>
            ) : null}
            {device.frames ? (
              <Row label={t("details.dropped")}>
                {t("details.droppedOf", { dropped: n(device.frames.dropped), total: n(device.frames.total) })}
              </Row>
            ) : null}
            {device.display ? (
              <Row label={t("details.display")}>
                {`${n(device.display.width)} × ${n(device.display.height)}${device.display.hdr ? " · HDR" : ""}`}
              </Row>
            ) : null}
          </dl>
        </>
      ) : null}
    </div>
  );
}

/** A count in the language shown: "4,512". */
function n(value: number): string {
  return value.toLocaleString(currentLocale());
}
