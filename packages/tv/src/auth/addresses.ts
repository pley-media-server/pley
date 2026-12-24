/** pley's web port, for addresses typed without one. */
export const DEFAULT_PORT = 7539;

interface Parsed {
  scheme: string;
  host: string;
  port: number | null;
}

/** Scheme, host and port of an absolute http(s) address; `null` otherwise. */
function parse(url: string): Parsed | null {
  const m = /^([a-zA-Z][a-zA-Z0-9+.-]*):\/\/(\[[0-9a-fA-F:.]+\]|[^/?#:@\s]+)(?::(\d{1,5}))?(?:[/?#].*)?$/.exec(url.trim());
  if (!m) return null;
  const scheme = m[1]!.toLowerCase();
  if (scheme !== "http" && scheme !== "https") return null;
  const port = m[3] ? Number(m[3]) : null;
  if (port !== null && (port < 1 || port > 65535)) return null;
  return { scheme, host: m[2]!.toLowerCase(), port };
}

function write(p: Parsed): string {
  const defaultPort = p.port === null || (p.scheme === "http" && p.port === 80) || (p.scheme === "https" && p.port === 443);
  return defaultPort ? `${p.scheme}://${p.host}` : `${p.scheme}://${p.host}:${p.port}`;
}

/**
 * The origin of `url` as browsers write it (`https://pley.example.com`,
 * `http://nas:7539`): scheme and host in lower case, the port only when it
 * isn't the scheme's own. A server's issuer is its origin, so tokens are
 * matched against this.
 */
export function origin(url: string): string | null {
  const p = parse(url);
  return p ? write(p) : null;
}

/**
 * `nas`, `nas:8080`, `192.168.1.20` or `https://pley.example.com/` as a
 * server's address; `null` when it can't be one. Without a scheme it's
 * http, and without a port pley's.
 */
export function normalizeServer(input: string): string | null {
  const text = input.trim();
  if (!text || /\s/.test(text)) return null;
  const hasScheme = /^[a-zA-Z][a-zA-Z0-9+.-]*:\/\//.test(text);
  const p = parse(hasScheme ? text : `http://${text}`);
  if (!p) return null;
  if (p.port === null && !hasScheme) p.port = DEFAULT_PORT;
  return write(p);
}

/**
 * Whether `host` is this device, on its local network (a private address,
 * a name without dots, `.local`…) or a Tailscale name: where plain http is
 * how pley is reached, and the network itself is trusted.
 */
export function isLocalHost(host: string): boolean {
  const h = host.toLowerCase().replace(/^\[/, "").replace(/\]$/, "");
  if (h === "localhost" || (h.indexOf(".") < 0 && h.indexOf(":") < 0)) return true;
  if (/\.(local|lan|home|internal|localdomain|home\.arpa|ts\.net)$/.test(h)) return true;
  const v4 = /^(\d+)\.(\d+)\.\d+\.\d+$/.exec(h);
  if (v4) {
    const a = Number(v4[1]);
    const b = Number(v4[2]);
    return (
      a === 10 || a === 127 || (a === 172 && b >= 16 && b <= 31) || (a === 192 && b === 168) || (a === 169 && b === 254) ||
      (a === 100 && b >= 64 && b <= 127)
    );
  }
  return h === "::1" || /^f[cd][0-9a-f]{0,2}:/.test(h) || /^fe[89ab][0-9a-f]?:/.test(h);
}

/**
 * Whether `url`'s server is on the home network itself (a private address,
 * a name without dots, `.local`…), which accepts a connection at once or
 * never: not a Tailscale address, which may be far away (the Android app's
 * LocalRoute.isHomeHost).
 */
export function atHome(url: string): boolean {
  const p = parse(url);
  if (!p) return false;
  const h = p.host.replace(/^\[/, "").replace(/\]$/, "");
  if (/\.ts\.net$/.test(h)) return false;
  const v4 = /^(\d+)\.(\d+)\.\d+\.\d+$/.exec(h);
  if (v4 && Number(v4[1]) === 100 && Number(v4[2]) >= 64 && Number(v4[2]) <= 127) return false;
  return isLocalHost(h);
}

/** Whether a connection to `url` would travel unencrypted beyond the local network. */
export function unencrypted(url: string): boolean {
  const p = parse(url);
  return !!p && p.scheme === "http" && !isLocalHost(p.host);
}

/** The address to show for a server: its host and, unless it's pley's, its port. */
export function displayAddress(url: string): string {
  const p = parse(url);
  if (!p) return url;
  return p.port === null || (p.scheme === "http" && p.port === DEFAULT_PORT) ? p.host : `${p.host}:${p.port}`;
}

/**
 * The addresses to try, in turn, for what someone typed: a name on the
 * internet typed without `http://` is tried with https first (pley behind
 * a proxy with a certificate), then with plain http on pley's port.
 */
export function candidates(input: string): string[] {
  const url = normalizeServer(input);
  if (!url) return [];
  const text = input.trim();
  const typedScheme = /^[a-zA-Z][a-zA-Z0-9+.-]*:\/\//.test(text);
  const typedPort = /^[^/]*:\d+$/.test(text.split("/")[0]!);
  const p = parse(url)!;
  if (typedScheme || typedPort) return [url];
  // A tailnet name: Tailscale Serve's https address first, then the server's own port.
  if (/\.ts\.net$/.test(p.host)) return [`https://${p.host}`, url];
  if (isLocalHost(p.host)) return [url];
  return [`https://${p.host}`, url];
}

/** How many of the server's other addresses an app keeps (docs/API.md, The server's other addresses). */
export const MAX_OTHER_ADDRESSES = 16;

/** The eight groups of an IPv6 address, or `null` when `h` isn't one. */
function ipv6Groups(h: string): number[] | null {
  if (h.indexOf(":") < 0 || !/^[0-9a-f:.]+$/.test(h)) return null;
  const halves = h.split("::");
  if (halves.length > 2) return null;
  const groups = (part: string): number[] | null => {
    if (!part) return [];
    const out: number[] = [];
    const pieces = part.split(":");
    for (let i = 0; i < pieces.length; i++) {
      const piece = pieces[i]!;
      // An IPv4 address may end one (`::ffff:192.168.1.20`): two groups.
      if (i === pieces.length - 1 && piece.indexOf(".") >= 0) {
        const v4 = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(piece);
        if (!v4 || v4.slice(1).some((n) => Number(n) > 255)) return null;
        out.push(Number(v4[1]) * 256 + Number(v4[2]), Number(v4[3]) * 256 + Number(v4[4]));
      } else if (/^[0-9a-f]{1,4}$/.test(piece)) {
        out.push(parseInt(piece, 16));
      } else {
        return null;
      }
    }
    return out;
  };
  const head = groups(halves[0]!);
  const tail = halves.length === 2 ? groups(halves[1]!) : [];
  if (!head || !tail) return null;
  if (halves.length === 1) return head.length === 8 ? head : null;
  if (head.length + tail.length > 7) return null;
  const zeros: number[] = [];
  for (let i = head.length + tail.length; i < 8; i++) zeros.push(0);
  return head.concat(zeros, tail);
}

/**
 * Whether `url` is an address on a Tailscale network: its host in
 * 100.64.0.0/10 or fd7a:115c:a1e0::/48, or a name under `ts.net`. Anything
 * else, an address that isn't one included, isn't.
 */
export function onTailnet(url: string): boolean {
  const p = parse(url);
  if (!p) return false;
  const h = p.host.replace(/^\[/, "").replace(/\]$/, "");
  if (/\.ts\.net$/.test(h)) return true;
  const v4 = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(h);
  if (v4) {
    if (v4.slice(1).some((n) => Number(n) > 255)) return false;
    return Number(v4[1]) === 100 && Number(v4[2]) >= 64 && Number(v4[2]) <= 127;
  }
  const v6 = ipv6Groups(h);
  return !!v6 && v6[0] === 0xfd7a && v6[1] === 0x115c && v6[2] === 0xa1e0;
}

/**
 * The server's other addresses to keep from its answer to
 * `GET /api/server/addresses`: the entries of a kind this app knows (`local`,
 * `tailscale`) whose `url` is an http or https address without a user name,
 * as origins, in the server's order, without repeats or `saved` itself; at
 * most 16. An answer that can't be read keeps none.
 */
export function keep(saved: string, answer: unknown): string[] {
  if (!answer || typeof answer !== "object") return [];
  const list = (answer as { addresses?: unknown }).addresses;
  if (!Array.isArray(list)) return [];
  const own = origin(saved);
  const out: string[] = [];
  for (const entry of list) {
    if (out.length >= MAX_OTHER_ADDRESSES) break;
    if (!entry || typeof entry !== "object") continue;
    const { url, network } = entry as { url?: unknown; network?: unknown };
    if (typeof url !== "string" || (network !== "local" && network !== "tailscale")) continue;
    const o = origin(url);
    if (!o || o === own || out.indexOf(o) >= 0) continue;
    out.push(o);
  }
  return out;
}

/**
 * The order to try the kept addresses in when `failed` doesn't answer:
 * all but `failed`, those on the same network as it last. A home address
 * that doesn't answer usually means the TV is away; a tailnet address that
 * doesn't, that Tailscale is off.
 */
export function tryOrder(failed: string, kept: string[]): string[] {
  const gone = origin(failed) ?? failed;
  const rest = kept.filter((k) => (origin(k) ?? k) !== gone);
  const tailnet = onTailnet(failed);
  return rest.filter((k) => onTailnet(k) !== tailnet).concat(rest.filter((k) => onTailnet(k) === tailnet));
}

/**
 * Whether a server may move to `url`, one of the other addresses it named:
 * never plain http beyond the home network or the tailnet, where sign-in
 * itself refuses to go (`unencrypted`).
 */
export function mayMove(url: string): boolean {
  return !!parse(url) && !unencrypted(url);
}

/** The host of an http(s) address, in lower case (`192.168.1.20`, `[fd7a:115c:a1e0::1]`); `null` otherwise. */
export function hostOf(url: string): string | null {
  return parse(url)?.host ?? null;
}
