import { describe, expect, it } from "vitest";
import { lowestQuotaAccount, quotaLevel } from "./quota";
import type { Account, QuotaRecord } from "./types";

const acc = (id: string): Account => ({
  id, name: id, note: "", color: "#000", group: "", tags: [], openMode: "embedded", proxyUrl: "", windowBounds: null,
  createdAt: 0, lastOpenedAt: null,
});
const rec = (p: number | null): QuotaRecord => ({
  remainingPercent: p, resetText: null, extraText: null, source: "auto", updatedAt: 0,
});

describe("quotaLevel", () => {
  it("unknown without data, never fabricated", () => {
    expect(quotaLevel(undefined)).toBe("unknown");
    expect(quotaLevel(rec(null))).toBe("unknown");
  });
  it("thresholds", () => {
    expect(quotaLevel(rec(10))).toBe("low");
    expect(quotaLevel(rec(46))).toBe("mid");
    expect(quotaLevel(rec(98))).toBe("high");
  });
});

describe("lowestQuotaAccount", () => {
  it("ignores unknown quotas", () => {
    const accounts = [acc("a"), acc("b"), acc("c")];
    const quotas = { a: rec(98), b: rec(46) };
    expect(lowestQuotaAccount(accounts, quotas)?.account.id).toBe("b");
    expect(lowestQuotaAccount(accounts, {})).toBeNull();
  });
});
