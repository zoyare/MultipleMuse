import { describe, expect, it } from "vitest";
import { hasProxy, validateProxyUrl } from "./proxy";
import { compareVersions, isNewerVersion, parseVersion, validateUpdateRepo } from "./update";
import { floatingLowest, floatingRows } from "./floating";
import { parseBackup } from "./backup";
import type { Account, QuotaRecord } from "./types";

const acc = (id: string, name = id): Account => ({
  id, name, note: "", color: "#000", group: "", tags: [], openMode: "embedded",
  proxyUrl: "", windowBounds: null, createdAt: 0, lastOpenedAt: null,
});
const rec = (p: number | null): QuotaRecord => ({
  remainingPercent: p, resetText: null, extraText: null, source: "auto", updatedAt: 0,
});

describe("per-account proxy validation (P2-2)", () => {
  it("empty means off (inherit system proxy) and is valid", () => {
    expect(validateProxyUrl("")).toBeNull();
    expect(validateProxyUrl("   ")).toBeNull();
    expect(hasProxy("")).toBe(false);
    expect(hasProxy(" socks5://127.0.0.1:1080 ")).toBe(true);
  });

  it("accepts http/https/socks5 with host:port and optional credentials", () => {
    for (const ok of [
      "http://127.0.0.1:8080",
      "https://proxy.example.com:443",
      "socks5://127.0.0.1:1080",
      "socks5://user:pass@proxy.example.com:1080",
      "http://user@10.0.0.2:3128",
      "http://[::1]:8080",
      "http://host_name.local:8080/",
    ]) {
      expect(validateProxyUrl(ok), ok).toBeNull();
    }
  });

  it("rejects bad schemes, missing port/host and out-of-range ports", () => {
    for (const bad of [
      "ftp://host:21",
      "direct://",
      "127.0.0.1:1080",
      "socks5://127.0.0.1",
      "socks5://:1080",
      "socks5://host:0",
      "socks5://host:65536",
      "socks5://host:abc",
      "socks5://host:1080/path",
      "socks5://host:1080?x=1",
      "socks5://@host:1080",
      "socks5://:pass@host:1080",
    ]) {
      expect(validateProxyUrl(bad), bad).toBe("invalid");
    }
  });

  it("rejects argument injection: spaces, quotes, leading dashes", () => {
    for (const bad of [
      "--no-proxy-server",
      "--proxy-server=direct://",
      "socks5://127.0.0.1:1080 --no-proxy-server",
      "socks5://127.0.0.1:1080\"",
      "socks5://'127.0.0.1':1080",
      "socks5://127.0.0.1:1080`whoami`",
      "socks5://user name:pass@host:1080",
    ]) {
      expect(validateProxyUrl(bad), bad).toBe("invalid");
    }
  });

  it("backup parsing drops proxyUrl and any proxy password (P2-2)", () => {
    const backup = parseBackup(JSON.stringify({
      kind: "account-backup", version: 1,
      accounts: [{
        name: "Pengu", openMode: "embedded",
        proxyUrl: "socks5://user:secret-pass@proxy.example.com:1080",
      }],
    }));
    expect(backup.accounts[0]).not.toHaveProperty("proxyUrl");
    expect(JSON.stringify(backup)).not.toContain("secret-pass");
    expect(JSON.stringify(backup)).not.toContain("proxy");
  });
});

describe("version comparison (P2-4)", () => {
  it("parses v-prefix, short and suffixed versions", () => {
    expect(parseVersion("v0.4.0")).toEqual([0, 4, 0]);
    expect(parseVersion("1.2")).toEqual([1, 2]);
    expect(parseVersion("v1.0.0-beta.1")).toEqual([1, 0, 0]);
    expect(parseVersion("")).toBeNull();
    expect(parseVersion("latest")).toBeNull();
    expect(parseVersion("1.x.0")).toBeNull();
  });

  it("compares numerically, missing parts are zero", () => {
    expect(compareVersions("0.4.0", "0.3.0")).toBe(1);
    expect(compareVersions("0.3.0", "0.4.0")).toBe(-1);
    expect(compareVersions("v0.4.0", "0.4")).toBe(0);
    expect(compareVersions("0.10.0", "0.9.9")).toBe(1);
    expect(compareVersions("1.0.0", "0.99.99")).toBe(1);
    expect(compareVersions("nope", "1.0.0")).toBeNull();
  });

  it("isNewerVersion only when strictly newer and parseable", () => {
    expect(isNewerVersion("0.4.0", "v0.5.0")).toBe(true);
    expect(isNewerVersion("0.4.0", "v0.4.0")).toBe(false);
    expect(isNewerVersion("0.4.0", "v0.3.9")).toBe(false);
    expect(isNewerVersion("0.4.0", "garbage")).toBe(false);
  });

  it("validates owner/repo, empty means not configured", () => {
    expect(validateUpdateRepo("")).toBeNull();
    expect(validateUpdateRepo("your-name/MultipleMuse")).toBeNull();
    expect(validateUpdateRepo("owner/repo.js")).toBeNull();
    for (const bad of ["noslash", "a/b/c", "/repo", "owner/", "own er/repo", "../etc", "https://github.com/a/b"]) {
      expect(validateUpdateRepo(bad), bad).toBe("invalid");
    }
  });
});

describe("floating window rows (P2-1)", () => {
  it("stable account order for switching, lowest flagged, current highlighted", () => {
    const accounts = [acc("a"), acc("b"), acc("c"), acc("d")];
    const quotas = { a: rec(80), c: rec(15), d: rec(null) };
    const rows = floatingRows(accounts, quotas, ["c"], "a");
    expect(rows.map((r) => r.account.id)).toEqual(["a", "b", "c", "d"]);
    expect(rows[2].isLowest).toBe(true);
    expect(rows[2].running).toBe(true);
    expect(rows[0].isCurrent).toBe(true);
    expect(rows[1].percent).toBeNull();
    expect(rows[1].level).toBe("unknown");
    expect(floatingLowest(rows)?.account.id).toBe("c");
  });

  it("no known quota means no lowest; empty stays empty", () => {
    const rows = floatingRows([acc("a"), acc("b")], {}, []);
    expect(rows.every((r) => !r.isLowest)).toBe(true);
    expect(floatingLowest(rows)).toBeNull();
    expect(floatingRows([], {}, [])).toEqual([]);
  });

  it("supports 6+ accounts, ties keep a single lowest", () => {
    const accounts = ["a", "b", "c", "d", "e", "f", "g"].map((id) => acc(id));
    const quotas = Object.fromEntries(accounts.map((a, i) => [a.id, rec(10 + i * 10)]));
    quotas.b = rec(10);
    const rows = floatingRows(accounts, quotas, []);
    expect(rows).toHaveLength(7);
    expect(rows.filter((r) => r.isLowest)).toHaveLength(1);
    expect(floatingLowest(rows)?.percent).toBe(10);
  });
});
