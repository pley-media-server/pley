import { describe, expect, it } from "vitest";
import { atHome, candidates, displayAddress, isLocalHost, keep, mayMove, normalizeServer, onTailnet, origin, tryOrder, unencrypted } from "../src/auth/addresses";
// Shared with the native Samsung app's tests, which must answer the same.
import fixture from "./fixtures/addresses.json";
import others from "./fixtures/other-addresses.json";

describe("server addresses, as the shared fixture has them", () => {
  const rules = { normalizeServer, candidates, isLocalHost, atHome, unencrypted, displayAddress, origin };
  for (const [name, cases] of Object.entries(fixture)) {
    it(name, () => {
      const rule = rules[name as keyof typeof rules] as (input: string) => unknown;
      for (const c of cases) expect([c.in, rule(c.in)]).toEqual([c.in, c.out]);
    });
  }
});

describe("the server's other addresses, as the shared fixture has them", () => {
  it("onTailnet", () => {
    for (const c of others.onTailnet) expect([c.in, onTailnet(c.in)]).toEqual([c.in, c.out]);
  });

  it("keep", () => {
    for (const c of others.keep) expect([c.saved, keep(c.saved, c.answer)]).toEqual([c.saved, c.out]);
  });

  it("tryOrder", () => {
    for (const c of others.tryOrder) expect([c.failed, tryOrder(c.failed, c.kept)]).toEqual([c.failed, c.out]);
  });

  it("mayMove", () => {
    for (const c of others.mayMove) expect([c.to, mayMove(c.to)]).toEqual([c.to, c.out]);
  });
});
