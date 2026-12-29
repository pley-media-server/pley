import { collectionUrl, itemUrl, libraryUrl, personUrl, playlistUrl } from "./urls";

/**
 * Links into Plex's and Jellyfin's web apps, which tools that read Pley
 * through its compatibility APIs write for a title (newsletters, activity
 * monitors): Pley's server answers their address, `/web/`, with this app,
 * and this names the page they mean. What they name is after the `#`, which
 * browsers don't send, so the server can't.
 *
 * - Plex: `#!/server/{machineIdentifier}/details?key=%2Flibrary%2Fmetadata%2F{ratingKey}`
 * - Jellyfin: `#/details?id={id}&serverId={serverId}`, with `#!/` in many tools
 *
 * Tools differ in the rest (the route, whether the key is encoded, other
 * parameters), so the key or the id alone decides. The numbers they carry
 * hide nothing: the server checks access to the page's title as it always
 * does. `null` for a link to anything else.
 */
export function pageOfWebLink(hash: string): string | null {
  const params = new URLSearchParams(hash.split("?")[1]);
  const key = params.get("key");
  return key === null ? pageOfJellyfinId(params.get("id") ?? "") : pageOfPlexKey(key);
}

/** The first `ratingKey` of collections and of playlists; items' are their ids (apps/server/src/plex/keys.rs). */
const PLEX_COLLECTIONS = 1_000_000_000;
const PLEX_PLAYLISTS = 2_000_000_000;

function pageOfPlexKey(key: string): string | null {
  const [, list, digits] = /^\/(library\/metadata|library\/collections|playlists)\/([1-9]\d{0,9})(?:\/|$)/.exec(key) ?? [];
  if (!digits) return null;
  const number = Number(digits);
  if (number > PLEX_PLAYLISTS) return playlistUrl(number - PLEX_PLAYLISTS);
  if (number > PLEX_COLLECTIONS) return collectionUrl(number - PLEX_COLLECTIONS);
  return list === "library/metadata" ? itemUrl(number) : null;
}

/** The page of each kind of id, by its first byte (`Kind` in apps/server/src/jellyfin/ids.rs). */
const JELLYFIN_PAGES: Record<string, (id: number) => string> = {
  "01": itemUrl,
  "02": libraryUrl,
  "04": personUrl,
  "07": collectionUrl,
  "08": playlistUrl,
};

/** A Jellyfin id has its kind, Pley's number, then a check only the server can make (apps/server/src/jellyfin/ids.rs). */
function pageOfJellyfinId(text: string): string | null {
  const id = /^([0-9a-f]{2})([0-9a-f]{14})[0-9a-f]{16}$/.exec(text.replaceAll("-", "").toLowerCase());
  const page = JELLYFIN_PAGES[id?.[1] ?? ""];
  const number = Number.parseInt(id?.[2] ?? "", 16);
  return page && number > 0 && Number.isSafeInteger(number) ? page(number) : null;
}
