import type { ItemDetail, MediaFile } from "@/api/types";
import { t } from "@/i18n";
import { codecLabel, formatBytes, resolutionLabel } from "./format";

/** The version that plays when none is named: the user's last pick, else the first (the movie's default). */
export function startingFile(item: ItemDetail): MediaFile | undefined {
  return item.files.find((f) => f.id === item.picked_file_id) ?? item.files[0];
}

/** A version's label: "Final Cut · 4K · HEVC · MKV · 58.2 GB", else "Version N" for the `i`th. */
export function versionLabel(f: MediaFile, i: number): string {
  const parts = [f.edition, resolutionLabel(f.width, f.height), codecLabel(f.video_codec), f.container?.toUpperCase(), f.size ? formatBytes(f.size) : ""].filter(Boolean);
  return parts.length ? parts.join(" · ") : t("versionNumber", { ns: "item", number: i + 1 });
}

/** A version's label in a list of the item's versions, the movie's default marked. */
export function versionChoiceLabel(item: ItemDetail, f: MediaFile, i: number): string {
  const label = versionLabel(f, i);
  return f.id === item.default_file_id ? t("video.versionDefault", { ns: "item", label }) : label;
}
