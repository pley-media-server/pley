/**
 * What the browser shows of what plays, and the keys it passes on: the
 * keyboard's media keys, a headset's buttons, the system's own controls and
 * the picture in picture window. There is one for the whole tab, and music
 * stays queued under a film or a channel, so each player claims it while it
 * is open. The last to claim it has it; once that one lets go, the one
 * before has it again.
 */

export interface MediaKeys {
  metadata?: MediaMetadataInit | null;
  /** `null` where there is nothing to go to: the browser then offers no button. */
  next?: (() => void) | null;
  previous?: (() => void) | null;
}

export interface MediaClaim {
  set: (keys: MediaKeys) => void;
  release: () => void;
}

const claims: { keys: MediaKeys }[] = [];

function apply() {
  if (!("mediaSession" in navigator)) return;
  const session = navigator.mediaSession;
  const { metadata, next, previous } = claims.at(-1)?.keys ?? {};
  const set = (action: MediaSessionAction, handler: (() => void) | null | undefined) => {
    try {
      session.setActionHandler(action, handler ? () => handler() : null);
    } catch {
      // A browser without that action.
    }
  };
  set("nexttrack", next);
  set("previoustrack", previous);
  if (typeof MediaMetadata !== "undefined") session.metadata = metadata ? new MediaMetadata(metadata) : null;
}

export function claimMediaSession(keys: MediaKeys = {}): MediaClaim {
  const claim = { keys };
  claims.push(claim);
  apply();
  const has = () => claims.at(-1) === claim;
  return {
    set: (to) => {
      claim.keys = to;
      if (has()) apply();
    },
    release: () => {
      const had = has();
      const i = claims.indexOf(claim);
      if (i >= 0) claims.splice(i, 1);
      if (had) apply();
    },
  };
}
