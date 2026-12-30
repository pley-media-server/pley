import { errorMessage, isApiError } from "@/api/client";
import { t } from "@/i18n";

/** Why a Watch Together room can't be made or joined, in the language shown. */
export function roomError(err: unknown): string {
  // No such room, or a title this account can't play: the server doesn't say which.
  if (isApiError(err, 404)) return t("together.notFound", { ns: "common" });
  if (isApiError(err) && err.code === "room_full") return t("together.full", { ns: "common" });
  if (isApiError(err) && err.code === "too_many_rooms") return t("together.tooMany", { ns: "common" });
  return errorMessage(err);
}
