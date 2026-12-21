import { describe, expect, it, vi } from "vitest";
import { base64url, fromBase64url, hmacSha256, utf8 } from "../src/auth/hmac";
import { otherAddress } from "../src/auth/servers";
import type { KeyValue, StoredTokens } from "../src/auth/tokens";
import { NetworkError, type HttpRequest, type HttpResponse } from "../src/net/transport";
import type { Platform } from "../src/platform";
import { AppState, moveServerKeys, type SavedServer } from "../src/state";

const SAVED = "http://192.168.1.20:7539";
/** Another device at a tailnet address: it answers, but can't prove it is the server. */
const IMPOSTOR = "http://100.101.102.103:7539";
const TAILNET = "https://nas.tail1234.ts.net";
const ID = "0123456789abcdef0123456789abcdef01234567";
const KEY = base64url(new Uint8Array(32).fill(1));

function memoryStore(): KeyValue & { all: Map<string, string> } {
  const all = new Map<string, string>();
  return {
    all,
    get: (k) => all.get(k) ?? null,
    set: (k, v) => void all.set(k, v),
    remove: (k) => void all.delete(k),
    keys: () => Array.from(all.keys()),
  };
}

const response = (status: number, body: unknown, type = "application/json"): HttpResponse => ({
  status,
  header: (name) => (name.toLowerCase() === "content-type" ? type : null),
  body,
});

function proofOf(address: string, challenge: string): string {
  return base64url(hmacSha256(fromBase64url(KEY)!, utf8(`pley-server-proof\n${ID}\n${address}\n${challenge}`)));
}

function metadata(issuer: string): string {
  return JSON.stringify({
    issuer,
    token_endpoint: `${issuer}/api/oauth/token`,
    revocation_endpoint: `${issuer}/api/oauth/revoke`,
  });
}

/**
 * The server, out of reach at SAVED and proving itself at TAILNET (or
 * `proving`), and another device at IMPOSTOR that answers without a proof.
 * Everything asked is kept.
 */
function network(proving = TAILNET) {
  const asked: HttpRequest[] = [];
  const http = async (req: HttpRequest): Promise<HttpResponse> => {
    asked.push(req);
    const url = new URL(req.url);
    const at = url.origin;
    if (at === SAVED) throw new NetworkError("Can't reach the server");
    if (at === IMPOSTOR) return response(200, { name: "router", version: "1" });
    if (at !== proving) throw new NetworkError("Can't reach the server");
    if (url.pathname === "/api/server") {
      const challenge = url.searchParams.get("challenge");
      return response(200, challenge ? { id: ID, proof: proofOf(proving, challenge) } : { name: "Pley", version: "1" });
    }
    if (url.pathname === "/.well-known/oauth-authorization-server") return response(200, metadata(proving));
    return response(404, { code: "not_found" });
  };
  return { http, asked };
}

const signIn: StoredTokens = {
  issuer: SAVED,
  accessToken: "pley_at_a",
  refreshToken: "pley_rt_b",
  expiresAt: Date.now() + 3_600_000,
  scope: "library play",
  tokenEndpoint: `${SAVED}/api/oauth/token`,
  revocationEndpoint: `${SAVED}/api/oauth/revoke`,
  serverId: ID,
  proofId: "17",
  proofKey: KEY,
};

/** Requests that carried a token, or went beyond a proof's challenge, to `address`. */
function beyondChallenge(asked: HttpRequest[], address: string): HttpRequest[] {
  return asked.filter((r) => new URL(r.url).origin === address && (r.headers?.Authorization || !/\/api\/server\?challenge=/.test(r.url)));
}

describe("another address of the server", () => {
  it("is the first that proves it, after the ones on another network", async () => {
    const { http, asked } = network();
    const found = await otherAddress(http, SAVED, [IMPOSTOR, TAILNET], signIn);
    expect(found?.url).toBe(TAILNET);
    expect(found?.metadata.tokenEndpoint).toBe(`${TAILNET}/api/oauth/token`);
    // The impostor was asked for a proof, and given nothing else.
    expect(asked.filter((r) => new URL(r.url).origin === IMPOSTOR)).toHaveLength(1);
    expect(beyondChallenge(asked, IMPOSTOR)).toEqual([]);
    // Each address had 3 s.
    expect(asked.every((r) => r.timeoutMs === 3_000)).toBe(true);
  });

  it("is none when nothing proves it, or the sign-in has no key", async () => {
    const { http } = network();
    expect(await otherAddress(http, SAVED, [IMPOSTOR], signIn)).toBeNull();
    const { proofKey: _key, ...keyless } = signIn;
    expect(await otherAddress(http, SAVED, [TAILNET], keyless)).toBeNull();
  });

  it("isn't taken from one whose issuer is another address", async () => {
    const { http: inner } = network();
    const http = async (req: HttpRequest) =>
      req.url.indexOf("/.well-known/") >= 0 ? response(200, metadata("https://pley.example.com")) : inner(req);
    expect(await otherAddress(http, SAVED, [TAILNET], signIn)).toBeNull();
  });

  it("is never plain http beyond the home network, which is sent nothing", async () => {
    const plain = "http://203.0.113.7:7539";
    const { http, asked } = network(plain);
    expect(await otherAddress(http, SAVED, [plain], signIn)).toBeNull();
    expect(asked.filter((r) => new URL(r.url).origin === plain)).toEqual([]);
  });

  it("is never on the host of another of the TV's servers, which is sent nothing", async () => {
    const { http, asked } = network();
    expect(await otherAddress(http, SAVED, [TAILNET], signIn, ["http://nas.tail1234.ts.net:7539"])).toBeNull();
    expect(asked.filter((r) => new URL(r.url).origin === TAILNET)).toEqual([]);
  });
});

describe("an app whose saved address stops answering", () => {
  function setup(before?: (store: KeyValue) => void) {
    const store = memoryStore();
    const saved: SavedServer[] = [{ url: SAVED, name: "Pley", lastUsed: 1, addresses: [IMPOSTOR, TAILNET] }];
    store.set("pley.servers", JSON.stringify(saved));
    store.set("pley.server", SAVED);
    store.set(`pley.tokens.${SAVED}`, JSON.stringify(signIn));
    store.set(`pley.household.${SAVED}`, "2");
    store.set(`pley.theme.${SAVED}.5`, "daylight");
    store.set(`pley.library.${SAVED}.5.3`, "{}");
    store.set("pley.subtitleOffsets", JSON.stringify([[`${SAVED}/api/files/9#u5`, 500]]));
    before?.(store);
    const { http, asked } = network();
    const platform = { name: "tizen", clientId: "test", storage: store } as unknown as Platform;
    return { app: new AppState(platform, http), store, asked };
  }

  it("moves to the tailnet address that proves it is the server, keeping its sign-in", async () => {
    const { app, store, asked } = setup();
    // Starting, the app asks the saved address, which doesn't answer.
    await vi.waitFor(() => expect(app.server.value).toBe(TAILNET));
    expect(store.get("pley.server")).toBe(TAILNET);
    expect(store.get(`pley.tokens.${SAVED}`)).toBeNull();
    const moved = JSON.parse(store.get(`pley.tokens.${TAILNET}`)!) as StoredTokens;
    expect(moved).toEqual({
      ...signIn,
      issuer: TAILNET,
      tokenEndpoint: `${TAILNET}/api/oauth/token`,
      revocationEndpoint: `${TAILNET}/api/oauth/revoke`,
    });
    expect(app.signedIn).toBe(true);
    // The address it left joins the others, first.
    const list = JSON.parse(store.get("pley.servers")!) as SavedServer[];
    expect(list).toEqual([{ url: TAILNET, name: "Pley", lastUsed: 1, addresses: [SAVED, IMPOSTOR] }]);
    // What the TV keeps by the server's address went with it.
    expect(store.get(`pley.household.${TAILNET}`)).toBe("2");
    expect(store.get(`pley.theme.${TAILNET}.5`)).toBe("daylight");
    expect(store.get(`pley.library.${TAILNET}.5.3`)).toBe("{}");
    expect(store.get("pley.subtitleOffsets")).toBe(JSON.stringify([[`${TAILNET}/api/files/9#u5`, 500]]));
    expect(app.householdSize()).toBe(2);
    // The address that answered without a proof got nothing but the challenge.
    expect(beyondChallenge(asked, IMPOSTOR)).toEqual([]);
  });

  it("never moves onto the host of another server it keeps, or another sign-in", async () => {
    const theirs = JSON.stringify({ ...signIn, issuer: TAILNET, serverId: "another", accessToken: "pley_at_theirs" });
    const another: SavedServer = { url: "http://nas.tail1234.ts.net:7539", name: "Den", lastUsed: 2 };
    const list = [{ url: SAVED, name: "Pley", lastUsed: 1, addresses: [IMPOSTOR, TAILNET] }, another];
    for (const before of [
      (store: KeyValue) => store.set(`pley.tokens.${TAILNET}`, theirs),
      (store: KeyValue) => store.set("pley.servers", JSON.stringify(list)),
    ]) {
      const { app, store, asked } = setup(before);
      const kept = Array.from(store.all.entries());
      expect(await app.lookElsewhere(true)).toBe(false);
      expect(app.server.value).toBe(SAVED);
      // Nothing was asked of that host, and nothing the TV keeps changed: neither sign-in, nor the list.
      expect(asked.filter((r) => new URL(r.url).origin === TAILNET)).toEqual([]);
      expect(Array.from(store.all.entries())).toEqual(kept);
    }
  });

  it("stays when the saved address answers, even with an error", async () => {
    const store = memoryStore();
    store.set("pley.servers", JSON.stringify([{ url: SAVED, name: "Pley", lastUsed: 1, addresses: [TAILNET] }]));
    store.set("pley.server", SAVED);
    store.set(`pley.tokens.${SAVED}`, JSON.stringify(signIn));
    const asked: string[] = [];
    const http = async (req: HttpRequest) => {
      asked.push(req.url);
      return response(502, "Bad Gateway", "text/plain");
    };
    const app = new AppState({ name: "tizen", clientId: "test", storage: store } as unknown as Platform, http);
    expect(await app.lookElsewhere()).toBe(false);
    expect(app.server.value).toBe(SAVED);
    expect(asked.some((u) => u.indexOf(TAILNET) === 0)).toBe(false);
  });
});

describe("what the TV keeps by the server's address", () => {
  it("moves, but not what belongs to another address that begins as this one", () => {
    const store = memoryStore();
    const from = "http://nas";
    const to = "http://100.101.102.103:7539";
    store.set(`pley.alwaysStartAs.${from}`, "5");
    store.set(`pley.searches.${from}.5`, "[]");
    store.set(`pley.requestNews.${from}.5`, "{}");
    store.set(`pley.theme.${from}.lan:7539.5`, "daylight");
    store.set(`pley.autoQuality.${from}`, "{}");
    moveServerKeys(store, from, to);
    expect(Array.from(store.all.keys()).sort()).toEqual(
      [`pley.alwaysStartAs.${to}`, `pley.autoQuality.${from}`, `pley.requestNews.${to}.5`, `pley.searches.${to}.5`, `pley.theme.${from}.lan:7539.5`].sort(),
    );
  });
});
