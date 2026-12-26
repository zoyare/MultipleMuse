import { describe, expect, it } from "vitest";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { parseBackup, planImport } from "./backup";
import { buildPaletteItems, filterPaletteItems, type PaletteLabels } from "./palette";
import { floatingRows } from "./floating";
import { filterByGroup } from "./groups";
import { lowQuotaAccounts, lowestQuotaAccount } from "./quota";
import { validateProxyUrl } from "./proxy";
import type { Account, QuotaRecord } from "./types";

/**
 * Stage 5 regression tests:
 *  - forced-direct proxy flags must never reappear outside the guard/tests
 *    (the MuseDesk --no-proxy-server lesson),
 *  - no hardcoded user accounts / credentials in production sources,
 *  - old-format data still parses on the frontend side,
 *  - 6+ and 50-account scale behaviour of the pure logic layer.
 */

const root = process.cwd();
function walk(dir: string, exts: string[]): string[] {
  const out: string[] = [];
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) out.push(...walk(p, exts));
    else if (exts.some((e) => name.endsWith(e))) out.push(p);
  }
  return out;
}
const isTest = (p: string) => /\.test\.tsx?$/.test(p);
const prodFrontend = walk(join(root, "src"), [".ts", ".tsx"]).filter((p) => !isTest(p));
const prodRust = walk(join(root, "src-tauri", "src"), [".rs"])
  .filter((p) => !p.endsWith("proxy_guard.rs")); // guard names the forbidden strings
const read = (p: string) => readFileSync(p, "utf8");

const FORBIDDEN = ["--no-proxy-server", "--proxy-server=direct://", "--proxy-bypass-list=*"];

describe("regression: forced-direct proxy flags stay banned", () => {
  it("scan is not vacuous: proxy_guard.rs really contains the forbidden list", () => {
    const guard = read(join(root, "src-tauri", "src", "proxy_guard.rs"));
    for (const f of FORBIDDEN) expect(guard).toContain(f);
    expect(prodFrontend.length).toBeGreaterThan(5);
    expect(prodRust.length).toBeGreaterThan(5);
  });
  it("no forbidden flag in production frontend or Rust sources", () => {
    for (const file of [...prodFrontend, ...prodRust]) {
      const text = read(file);
      for (const f of FORBIDDEN) {
        expect(text.includes(f), `${file} contains ${f}`).toBe(false);
      }
    }
  });
  it("frontend proxy validation rejects every forbidden flag as input", () => {
    for (const f of FORBIDDEN) expect(validateProxyUrl(f)).toBe("invalid");
    expect(validateProxyUrl("socks5://127.0.0.1:1080 --no-proxy-server")).toBe("invalid");
  });
});

describe("regression: no hardcoded accounts or credentials in production sources", () => {
  it("no user account names / emails hardcoded outside tests", () => {
    // Names may appear in Rust #[cfg(test)] modules and frontend tests only.
    const needles = ["@qq.com", "@gmail.com", "hellopengu"];
    for (const file of [...prodFrontend, ...prodRust, join(root, "src-tauri", "src", "proxy_guard.rs")]) {
      const text = read(file);
      for (const n of needles) expect(text.includes(n), `${file} contains ${n}`).toBe(false);
    }
    for (const file of prodFrontend) {
      const text = read(file);
      expect(text.includes("Pengu"), file).toBe(false);
      expect(text.includes("MoMo"), file).toBe(false);
    }
  });
  it("no credential-looking literal assignments in production sources", () => {
    const pattern = /(password|passwd|secret|api[_-]?key|access[_-]?token)\s*[:=]\s*["'][^"']+["']/i;
    for (const file of [...prodFrontend, ...prodRust]) {
      expect(pattern.test(read(file)), file).toBe(false);
    }
  });
});

describe("regression: old data compatibility (frontend side)", () => {
  it("stage-3 backup without kind/version/groups still parses with defaults", () => {
    const old = JSON.stringify({ accounts: [{ name: "Old" }] });
    const b = parseBackup(old);
    expect(b.accounts[0]).toEqual({
      name: "Old", note: "", color: "#7c5cff", group: "", tags: [],
      openMode: "embedded", createdAt: null,
    });
    expect(b.groups).toEqual([]);
  });
  it("accounts.json-shaped data (id/settings fields) parses as backup, ids ignored", () => {
    // Rust store.rs has the real accounts.json compat test
    // (old_accounts_json_without_stage3_fields_still_loads, not run here);
    // the frontend has no accounts.json parser, this pins parseBackup's
    // tolerance so a mistakenly-picked data file still previews sanely.
    const legacy = JSON.stringify({
      accounts: [{
        id: "123e4567-e89b-12d3-a456-426614174000", name: "Old", note: "",
        color: "#000", windowBounds: null, createdAt: 1, lastOpenedAt: null,
      }],
      settings: { theme: "dark", language: "zh", closeToTray: true },
    });
    const b = parseBackup(legacy);
    expect(b.accounts).toHaveLength(1);
    expect(b.accounts[0].name).toBe("Old");
    expect(JSON.stringify(b)).not.toContain("123e4567");
  });
  it("duplicate keys in JSON: last value wins (JSON.parse semantics)", () => {
    const b = parseBackup('{"accounts":[{"name":"First","name":"Second"}]}');
    expect(b.accounts[0].name).toBe("Second");
  });
});

const mk = (i: number): Account => ({
  id: `id-${i}`, name: `账号${i}`, note: i % 3 ? "" : "备注",
  color: "#7c5cff", group: i % 4 === 0 ? "" : `组${i % 4}`,
  tags: [`t${i % 5}`], openMode: i % 2 ? "external" : "embedded",
  proxyUrl: "", windowBounds: null, createdAt: i, lastOpenedAt: null,
});
const rec = (p: number | null): QuotaRecord => ({
  remainingPercent: p, resetText: null, extraText: null, source: "auto", updatedAt: 0,
});
const labels: PaletteLabels = {
  open: "打开", focus: "聚焦", closeWindow: "关闭窗口", rename: "重命名",
  settings: "设置", addAccount: "添加账号", dashboard: "仪表盘", accounts: "账号",
  running: "运行中", idle: "未打开",
};

describe("scale: 6 / 50 / 200 accounts pure-logic behaviour + timing", () => {
  it("6 accounts (above the usual handful) all logic paths agree", () => {
    const accounts = Array.from({ length: 6 }, (_, i) => mk(i));
    const quotas = Object.fromEntries(accounts.map((a, i) => [a.id, rec(i * 15)]));
    expect(lowestQuotaAccount(accounts, quotas)?.percent).toBe(0);
    expect(lowQuotaAccounts(accounts, quotas, 20)).toHaveLength(2); // 0, 15
    expect(floatingRows(accounts, quotas, [])[0].percent).toBe(0);
    expect(buildPaletteItems(accounts, [], labels)).toHaveLength(6 * 2 + 4);
  });

  it("50 accounts: palette/floating/filter/quota correct and fast", () => {
    const accounts = Array.from({ length: 50 }, (_, i) => mk(i));
    const quotas: Record<string, QuotaRecord> = {};
    accounts.forEach((a, i) => { if (i % 5 !== 0) quotas[a.id] = rec((i * 7) % 101); });
    const running = accounts.slice(0, 10).map((a) => a.id);

    const t0 = performance.now();
    const items = buildPaletteItems(accounts, running, labels);
    const filtered = filterPaletteItems(items, "账号4");
    const rows = floatingRows(accounts, quotas, running);
    const group = filterByGroup(accounts, "组1");
    const lows = lowQuotaAccounts(accounts, quotas, 20);
    const elapsed = performance.now() - t0;
    console.log(`[perf] 50 accounts palette+floating+filter+quota: ${elapsed.toFixed(2)}ms`);

    // 10 running: open/focus+close+rename = 3 each; 40 idle: 2 each; +4 global
    expect(items).toHaveLength(10 * 3 + 40 * 2 + 4);
    expect(filtered.length).toBeGreaterThan(0);
    expect(rows).toHaveLength(50);
    expect(rows.filter((r) => r.percent === null)).toHaveLength(10); // every 5th unknown
    expect(rows.filter((r) => r.percent !== null)).toHaveLength(40);
    expect(group.length).toBe(accounts.filter((a) => a.group === "组1").length);
    expect(lows.every((l) => l.percent < 20)).toBe(true);
    expect(elapsed).toBeLessThan(1000); // generous ceiling; actual logged above
  });

  it("200-account backup parse + import plan (max size) correct and fast", () => {
    const text = JSON.stringify({
      app: "MultipleMuse", kind: "account-backup", version: 1, exportedAt: 1,
      accounts: Array.from({ length: 200 }, (_, i) => ({ name: `acc${i}`, group: `g${i % 10}` })),
      groups: Array.from({ length: 10 }, (_, i) => `g${i}`),
    });
    const existing = Array.from({ length: 50 }, (_, i) => ({ ...mk(i), name: `acc${i}` }));
    const t0 = performance.now();
    const backup = parseBackup(text);
    const planSkip = planImport(backup, existing, "skip");
    const planRename = planImport(backup, existing, "rename");
    const elapsed = performance.now() - t0;
    console.log(`[perf] 200-account backup parse+2x planImport: ${elapsed.toFixed(2)}ms`);
    expect(planSkip.toAdd).toHaveLength(150);
    expect(planSkip.skipped).toHaveLength(50);
    expect(planRename.toAdd).toHaveLength(200);
    expect(planRename.renamed).toHaveLength(50);
    expect(elapsed).toBeLessThan(1000);
  });
});

describe("regression v0.12.1: layout height chain + no toolbar + hidden startup", () => {
  const css = read(join(root, "src", "styles.css"));
  const inject = read(join(root, "src-tauri", "src", "inject.rs"));
  const conf = read(join(root, "src-tauri", "tauri.conf.json"));
  const index = read(join(root, "index.html"));

  it("shell is exactly one viewport; pane flexes instead of calc overflow", () => {
    // The old chain summed to 100vh + 8 and clipped the rail's
    // settings gear below the window bottom.
    expect(css).toContain(".shell { height:100dvh; overflow:hidden; }");
    expect(css).toContain(".account-pane { flex:1 1 auto; min-height:0; height:auto;");
    expect(css).toContain(".side-accounts { flex:1 1 auto; min-height:0; overflow-y:auto; }");
    expect(css).toContain(".icon-rail .spacer { flex:1 1 auto; min-height:0; }");
    expect(css).toContain("@media (max-height: 700px)");
  });

  it("injected script creates no toolbar DOM or top padding", () => {
    const prod = inject.split("#[cfg(test)]")[0];
    expect(prod).not.toContain("mm-toolbar");
    expect(prod).not.toContain("mm-pill");
    expect(prod).not.toContain("paddingTop");
    expect(prod).not.toContain("MMTOOLBAR");
  });

  it("main window starts visible with a background; boot skeleton is themed (v0.12.2: hidden startup could leave no window)", () => {
    expect(conf).toContain('"visible": true');
    expect(conf).toContain('"backgroundColor"');
    expect(index).toContain("mm-resolved-theme");
  });
});

import { suspectDuplicateQuotaIds } from "./quotaSuspect";
describe("regression v0.12.1: suspect duplicate quota", () => {
  const rec = (remainingPercent: number, resetText: string, source: QuotaRecord["source"]): QuotaRecord =>
    ({ remainingPercent, resetText, source, updatedAt: 1 });
  it("flags identical auto values on two accounts, not manual or 100%", () => {
    const ids = suspectDuplicateQuotaIds({
      pengu: rec(33, "2027年1月1日 18:22 重置", "auto-page"),
      momo: rec(33, "2027年1月1日 18:22 重置", "auto-page"),
      sunny: rec(99, "1月2日 13:15 重置", "auto-page"),
      rumi: rec(100, "1月2日 16:43 重置", "auto-page"),
      other: rec(100, "1月2日 16:43 重置", "auto-page"),
      manual1: rec(50, "1月2日 重置", "manual"),
      manual2: rec(50, "1月2日 重置", "manual"),
    });
    expect([...ids].sort()).toEqual(["momo", "pengu"]);
  });
});
