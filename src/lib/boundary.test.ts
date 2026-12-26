import { describe, expect, it } from "vitest";
import { moveAccount, validateAccountName } from "./validate";
import {
  clampThreshold, formatPercent, isLowQuota, lowQuotaAccounts,
  lowestQuotaAccount, quotaLevel,
} from "./quota";
import { allGroupNames, filterByGroup, parseTags, validateGroupName } from "./groups";
import { parseBackup, planImport, type BackupFile } from "./backup";
import { buildPaletteItems, filterPaletteItems, moveSelection, type PaletteLabels } from "./palette";
import { hasProxy, validateProxyUrl } from "./proxy";
import { compareVersions, isNewerVersion, parseVersion, validateUpdateRepo } from "./update";
import { floatingLowest, floatingRows } from "./floating";
import { messages } from "./i18n";
import { ACCOUNT_COLORS, type Account, type QuotaRecord } from "./types";

/**
 * Stage 5 boundary / abnormal-data unit tests.
 * Expected values are the *current documented* behaviour; where frontend
 * and Rust rules differ (UTF-16 length vs chars, truncation vs reject)
 * the difference is asserted here and listed in docs/测试报告.md.
 */

const mk = (id: string, name: string, extra: Partial<Account> = {}): Account => ({
  id, name, note: "", color: "#000", group: "", tags: [],
  openMode: "embedded", proxyUrl: "", windowBounds: null, createdAt: 0, lastOpenedAt: null, ...extra,
});
const rec = (p: number | null): QuotaRecord => ({
  remainingPercent: p, resetText: null, extraText: null, source: "manual", updatedAt: 0,
});
const labels: PaletteLabels = {
  open: "打开", focus: "聚焦", closeWindow: "关闭窗口", rename: "重命名",
  settings: "设置", addAccount: "添加账号", dashboard: "仪表盘", accounts: "账号",
  running: "运行中", idle: "未打开",
};

describe("account name boundaries", () => {
  it("empty / whitespace-only / tab-newline only are empty", () => {
    for (const n of ["", " ", "   ", "\t\n ", "　"]) {
      // Note: full-width space U+3000 is trimmed by String.trim.
      expect(validateAccountName(n, []), JSON.stringify(n)).toBe("empty");
    }
  });
  it("40 chars ok, 41 tooLong, surrounding spaces do not count", () => {
    expect(validateAccountName("a".repeat(40), [])).toBeNull();
    expect(validateAccountName("a".repeat(41), [])).toBe("tooLong");
    expect(validateAccountName(`  ${"a".repeat(40)}  `, [])).toBeNull();
    expect(validateAccountName("字".repeat(40), [])).toBeNull();
    expect(validateAccountName("字".repeat(41), [])).toBe("tooLong");
  });
  it("emoji length counts UTF-16 units in TS (Rust counts chars — known difference)", () => {
    expect(validateAccountName("🐧".repeat(20), [])).toBeNull(); // 40 UTF-16 units
    expect(validateAccountName("🐧".repeat(21), [])).toBe("tooLong"); // 42 units, 21 chars
  });
  it("special characters are allowed in names (name is never a browser arg)", () => {
    for (const n of ["<script>alert(1)</script>", "a/b\\c", "--no-proxy", "O'Brien", "a|b;c", "100%", "账号🚀", "a.b_c-d"]) {
      expect(validateAccountName(n, []), n).toBeNull();
    }
  });
  it("duplicate check is case/space-insensitive incl. non-ASCII case", () => {
    const list = [mk("1", "Pengu"), mk("2", "Äpfel")];
    expect(validateAccountName(" pengu ", list)).toBe("duplicate");
    expect(validateAccountName("PENGU", list)).toBe("duplicate");
    expect(validateAccountName("äpfel", list)).toBe("duplicate");
    expect(validateAccountName("Pengu2", list)).toBeNull();
    expect(validateAccountName("Pengu", list, "1")).toBeNull(); // self excluded
    expect(validateAccountName("Pengu", list, "2")).toBe("duplicate"); // other excluded only
    expect(validateAccountName("Pengu", list, "missing-id")).toBe("duplicate");
  });
  it("moveAccount: unknown id / empty / single list are no-ops returning same ref", () => {
    const list = [mk("1", "a")];
    expect(moveAccount(list, "nope", 1)).toBe(list);
    expect(moveAccount([], "1", -1)).toEqual([]);
    expect(moveAccount(list, "1", 1)).toBe(list);
    const two = [mk("1", "a"), mk("2", "b")];
    const moved = moveAccount(two, "1", 1);
    expect(moved.map((a) => a.id)).toEqual(["2", "1"]);
    expect(two.map((a) => a.id)).toEqual(["1", "2"]); // original untouched
  });
});

describe("quota boundaries 0 / 100 / unknown / abnormal", () => {
  it("level thresholds are exact at 0, 20, 50, 100", () => {
    expect(quotaLevel(rec(0))).toBe("low");
    expect(quotaLevel(rec(19.99))).toBe("low");
    expect(quotaLevel(rec(20))).toBe("mid");
    expect(quotaLevel(rec(49.99))).toBe("mid");
    expect(quotaLevel(rec(50))).toBe("high");
    expect(quotaLevel(rec(100))).toBe("high");
  });
  it("out-of-range values are not clamped by quotaLevel (documented现状)", () => {
    expect(quotaLevel(rec(150))).toBe("high");
    expect(quotaLevel(rec(-5))).toBe("low");
  });
  it("NaN / Infinity are unknown, never fabricated as high (stage5 fix)", () => {
    expect(quotaLevel(rec(Number.NaN))).toBe("unknown");
    expect(quotaLevel(rec(Number.POSITIVE_INFINITY))).toBe("unknown");
    expect(isLowQuota(rec(Number.NaN), 20)).toBe(false);
    const accounts = [mk("a", "A"), mk("b", "B")];
    expect(lowestQuotaAccount(accounts, { a: rec(Number.NaN), b: rec(80) })?.account.id).toBe("b");
    expect(lowestQuotaAccount(accounts, { a: rec(Number.NaN) })).toBeNull();
  });
  it("isLowQuota at threshold edges 0 and 100", () => {
    expect(isLowQuota(rec(0), 0)).toBe(false); // strictly below
    expect(isLowQuota(rec(0), 1)).toBe(true);
    expect(isLowQuota(rec(99), 100)).toBe(true);
    expect(isLowQuota(rec(100), 100)).toBe(false);
    expect(isLowQuota(undefined, 100)).toBe(false);
    expect(isLowQuota(rec(null), 100)).toBe(false);
  });
  it("lowQuotaAccounts: empty, all-unknown, ties keep account order", () => {
    expect(lowQuotaAccounts([], {}, 20)).toEqual([]);
    const accounts = [mk("a", "A"), mk("b", "B"), mk("c", "C")];
    expect(lowQuotaAccounts(accounts, {}, 20)).toEqual([]);
    const lows = lowQuotaAccounts(accounts, { a: rec(10), b: rec(10), c: rec(5) }, 20);
    expect(lows.map((l) => l.account.id)).toEqual(["c", "a", "b"]);
  });
  it("clampThreshold: NaN/Infinity default 20, clamps and rounds", () => {
    expect(clampThreshold(Number.NaN)).toBe(20);
    expect(clampThreshold(Number.POSITIVE_INFINITY)).toBe(20);
    expect(clampThreshold(-5)).toBe(0);
    expect(clampThreshold(0)).toBe(0);
    expect(clampThreshold(100)).toBe(100);
    expect(clampThreshold(100.6)).toBe(100);
    expect(clampThreshold(20.5)).toBe(21);
    expect(clampThreshold(20.4)).toBe(20);
  });
  it("formatPercent rounds half up", () => {
    expect(formatPercent(0)).toBe("0%");
    expect(formatPercent(100)).toBe("100%");
    expect(formatPercent(46.5)).toBe("47%");
    expect(formatPercent(46.4)).toBe("46%");
  });
});

describe("groups / tags abnormal data", () => {
  it("validateGroupName boundaries 30/31, empty, duplicate, exclude", () => {
    expect(validateGroupName("", [])).toBe("empty");
    expect(validateGroupName("  ", [])).toBe("empty");
    expect(validateGroupName("组".repeat(30), [])).toBeNull();
    expect(validateGroupName("组".repeat(31), [])).toBe("tooLong");
    expect(validateGroupName("work", ["Work"])).toBe("duplicate");
    expect(validateGroupName("work", ["Work"], "Work")).toBeNull(); // renaming itself
    expect(validateGroupName("work", ["Work", "Play"], "Play")).toBe("duplicate");
  });
  it("filterByGroup: all / ungrouped / exact case-sensitive match", () => {
    const accounts = [mk("1", "A", { group: "Work" }), mk("2", "B"), mk("3", "C", { group: "work" })];
    expect(filterByGroup(accounts, "all")).toHaveLength(3);
    expect(filterByGroup(accounts, "").map((a) => a.id)).toEqual(["2"]);
    expect(filterByGroup(accounts, "Work").map((a) => a.id)).toEqual(["1"]);
    expect(filterByGroup(accounts, "不存在")).toEqual([]);
    expect(filterByGroup([], "all")).toEqual([]);
  });
  it("allGroupNames dedups case-insensitively, drops blanks, managed first", () => {
    const accounts = [mk("1", "A", { group: " work " }), mk("2", "B", { group: "" })];
    expect(allGroupNames(accounts, ["Work", "", "  ", "Play", "play"])).toEqual(["Work", "Play"]);
    expect(allGroupNames([], [])).toEqual([]);
  });
  it("parseTags: separators, dedup, 20-char truncation, 8-tag cap, empty", () => {
    expect(parseTags("")).toEqual([]);
    expect(parseTags(" , ，、 ")).toEqual([]);
    expect(parseTags("主力,备用，测试、主力 主力")).toEqual(["主力", "备用", "测试"]);
    expect(parseTags("A,a,B")).toEqual(["A", "B"]);
    expect(parseTags("x".repeat(25))).toEqual(["x".repeat(20)]);
    expect(parseTags(Array.from({ length: 12 }, (_, i) => `t${i}`).join(","))).toHaveLength(8);
  });
});

describe("backup abnormal data", () => {
  const wrap = (accounts: unknown, extra: Record<string, unknown> = {}) =>
    JSON.stringify({ app: "MultipleMuse", kind: "account-backup", version: 1, accounts, ...extra });

  it("corrupted JSON variants all throw the JSON error", () => {
    for (const bad of ["", "{", '{"a":1,}', "not json", "\uFEFF{}", "{'single':1}"]) {
      expect(() => parseBackup(bad), JSON.stringify(bad)).toThrow("不是有效的 JSON");
    }
  });
  it("non-object top level and missing accounts throw", () => {
    for (const bad of ["null", "42", '"str"', "true"]) {
      expect(() => parseBackup(bad)).toThrow("备份格式不正确");
    }
    expect(() => parseBackup("{}")).toThrow("缺少 accounts");
    expect(() => parseBackup(wrap("nope"))).toThrow("缺少 accounts");
    expect(() => parseBackup(wrap(null))).toThrow("缺少 accounts");
  });
  it("wrong kind / future version throw; version 0 and string version pass (现状)", () => {
    expect(() => parseBackup(wrap([], { kind: "other" }))).toThrow("不是 MultipleMuse");
    expect(() => parseBackup(wrap([], { version: 2 }))).toThrow("高于当前支持");
    expect(() => parseBackup(wrap([], { version: 1.5 }))).toThrow("高于当前支持");
    expect(parseBackup(wrap([], { version: 0 })).version).toBe(1);
    // Rust BackupFile.version is u32: a string version fails serde there,
    // while the TS preview tolerates it. Documented difference.
    expect(parseBackup(wrap([], { version: "2" })).accounts).toEqual([]);
  });
  it("account entry anomalies: null entry, numeric/missing/blank name, 41-char name", () => {
    expect(() => parseBackup(wrap([null]))).toThrow("第 1 个账号格式不正确");
    expect(() => parseBackup(wrap(["x"]))).toThrow("第 1 个账号格式不正确");
    expect(() => parseBackup(wrap([{ name: 123 }]))).toThrow("名称为空");
    expect(() => parseBackup(wrap([{}]))).toThrow("名称为空");
    expect(() => parseBackup(wrap([{ name: "   " }]))).toThrow("名称为空");
    expect(() => parseBackup(wrap([{ name: "a".repeat(41) }]))).toThrow("名称太长");
    expect(parseBackup(wrap([{ name: "a".repeat(40) }])).accounts[0].name).toHaveLength(40);
    // Error position points at the bad entry, not the first.
    expect(() => parseBackup(wrap([{ name: "ok" }, { name: "" }]))).toThrow("第 2 个账号");
  });
  it("field normalization: wrong types fall back, long fields truncated", () => {
    const b = parseBackup(wrap([{
      name: " A ", note: 42, color: "", group: "组".repeat(35),
      tags: "not-array", openMode: "weird", createdAt: "yesterday",
    }]));
    expect(b.accounts[0]).toEqual({
      name: "A", note: "", color: "#7c5cff", group: "组".repeat(30),
      tags: [], openMode: "embedded", createdAt: null,
    });
    // TS truncates group to 30; Rust parse_backup rejects group >30 chars.
    const b2 = parseBackup(wrap([{
      name: "B", note: "n".repeat(250), tags: [" a ", 1, "", "b", null],
      openMode: "external", createdAt: 123,
    }]));
    expect(b2.accounts[0].note).toHaveLength(200);
    expect(b2.accounts[0].tags).toEqual(["a", "b"]);
    expect(b2.accounts[0].openMode).toBe("external");
    expect(b2.accounts[0].createdAt).toBe(123);
  });
  it("groups field anomalies are filtered, not fatal", () => {
    expect(parseBackup(wrap([], { groups: [" A ", 1, "", null, "B"] })).groups).toEqual(["A", "B"]);
    expect(parseBackup(wrap([], { groups: "nope" })).groups).toEqual([]);
    expect(parseBackup(wrap([])).groups).toEqual([]);
  });
  it("account count cap: 200 ok, 201 rejected", () => {
    const many = (n: number) => Array.from({ length: n }, (_, i) => ({ name: `acc${i}` }));
    expect(parseBackup(wrap(many(200))).accounts).toHaveLength(200);
    expect(() => parseBackup(wrap(many(201)))).toThrow("最多 200");
  });
  it("planImport rename chain skips taken (2) and grows past 40 chars (现状)", () => {
    const backup: BackupFile = {
      app: "MultipleMuse", kind: "account-backup", version: 1, exportedAt: 0,
      importedSkillsCount: 0, mcpConfigsCount: 0,
      groups: [],
      accounts: [{ name: "A", note: "", color: "#000", group: "", tags: [], openMode: "embedded", createdAt: null }],
    };
    const existing = [mk("1", "A"), mk("2", "A (2)")];
    expect(planImport(backup, existing, "rename").renamed).toEqual([{ from: "A", to: "A (3)" }]);
    expect(planImport(backup, existing, "skip").skipped).toEqual(["A"]);
    const longName = "a".repeat(40);
    const longBackup = { ...backup, accounts: [{ ...backup.accounts[0], name: longName }] };
    const plan = planImport(longBackup, [mk("1", longName)], "rename");
    expect(plan.renamed[0].to.length).toBe(44); // exceeds 40-char name limit; Rust import does the same
  });
});

describe("palette boundaries", () => {
  it("zero accounts still yields the 4 global actions", () => {
    const items = buildPaletteItems([], [], labels);
    expect(items.map((i) => i.action)).toEqual(["settings", "add", "dashboard", "accounts"]);
  });
  it("duplicate display names keep distinct ids via account id", () => {
    const items = buildPaletteItems([mk("1", "Same"), mk("2", "Same")], [], labels);
    const ids = items.map((i) => i.id);
    expect(new Set(ids).size).toBe(ids.length);
  });
  it("filter: empty query, multi-token AND, no match, case-insensitive", () => {
    const items = buildPaletteItems([mk("1", "Alpha", { group: "Work", tags: ["主力"] })], [], labels);
    expect(filterPaletteItems(items, "")).toBe(items);
    expect(filterPaletteItems(items, "   ")).toBe(items);
    expect(filterPaletteItems(items, "ALPHA work").length).toBeGreaterThan(0);
    expect(filterPaletteItems(items, "alpha 不存在")).toEqual([]);
    expect(filterPaletteItems([], "x")).toEqual([]);
  });
  it("moveSelection wraps, handles empty/negative length and big deltas", () => {
    expect(moveSelection(0, 1, 0)).toBe(0);
    expect(moveSelection(0, 1, -3)).toBe(0);
    expect(moveSelection(2, 1, 3)).toBe(0);
    expect(moveSelection(0, -1, 3)).toBe(2);
    expect(moveSelection(0, 7, 3)).toBe(1);
    expect(moveSelection(0, -7, 3)).toBe(2);
    expect(moveSelection(5, 1, 3)).toBe(0); // stale index normalized by modulo
  });
});

describe("proxy boundaries", () => {
  it("port edges 1 and 65535 ok, 0 / 65536 / leading-zero overflow rejected", () => {
    expect(validateProxyUrl("http://host:1")).toBeNull();
    expect(validateProxyUrl("http://host:65535")).toBeNull();
    expect(validateProxyUrl("http://host:0")).toBe("invalid");
    expect(validateProxyUrl("http://host:65536")).toBe("invalid");
    expect(validateProxyUrl("http://host:00080")).toBeNull();
    expect(validateProxyUrl("http://host:99999999999999999999")).toBe("invalid");
    expect(validateProxyUrl("http://host:-1")).toBe("invalid");
    expect(validateProxyUrl("http://host:80.0")).toBe("invalid");
  });
  it("host/userinfo anomalies", () => {
    expect(validateProxyUrl("socks5://user:pa:ss@host:1080")).toBeNull(); // colon in password
    expect(validateProxyUrl("socks5://user@host:1080/")).toBeNull(); // single trailing slash
    expect(validateProxyUrl("socks5://user@host:1080//")).toBe("invalid");
    expect(validateProxyUrl("http://.host:80")).toBe("invalid");
    expect(validateProxyUrl("http://host.:80")).toBe("invalid");
    expect(validateProxyUrl("http://-host:80")).toBe("invalid");
    expect(validateProxyUrl("http://ho_st:80")).toBeNull();
    expect(validateProxyUrl("http://[::1]:8080")).toBeNull();
    expect(validateProxyUrl("http://[::1]8080")).toBe("invalid");
    expect(validateProxyUrl("http://[fe80::1%25eth0]:8080")).toBe("invalid"); // zone id unsupported
    expect(validateProxyUrl("http://a@b@host:80")).toBe("invalid");
    expect(validateProxyUrl("http://-user@host:80")).toBe("invalid");
  });
  it("control characters and unicode whitespace injection rejected", () => {
    expect(validateProxyUrl("http://host:80\u0000")).toBe("invalid");
    expect(validateProxyUrl("http://ho\u007fst:80")).toBe("invalid");
    expect(validateProxyUrl("http://ho\u3000st:80")).toBe("invalid"); // internal unicode space
    expect(validateProxyUrl("http://host:80\u3000")).toBeNull(); // trailing trimmed by trim()
    expect(validateProxyUrl("  http://host:80  ")).toBeNull(); // outer trim ok
  });
  it("hasProxy", () => {
    expect(hasProxy(undefined)).toBe(false);
    expect(hasProxy("")).toBe(false);
    expect(hasProxy("   ")).toBe(false);
    expect(hasProxy("socks5://h:1")).toBe(true);
  });
});

describe("update version boundaries", () => {
  it("parseVersion anomalies", () => {
    expect(parseVersion("")).toBeNull();
    expect(parseVersion("v")).toBeNull();
    expect(parseVersion("1..2")).toBeNull();
    expect(parseVersion("1.2.x")).toBeNull();
    expect(parseVersion("-1.2")).toBeNull(); // core before '-' is empty
    expect(parseVersion("01.02")).toEqual([1, 2]);
    expect(parseVersion("1.2.3.4.5")).toEqual([1, 2, 3, 4, 5]);
    expect(parseVersion("V2.0+build")).toEqual([2, 0]);
  });
  it("compareVersions / isNewerVersion edges", () => {
    expect(compareVersions("1.0", "1.0.0.0")).toBe(0);
    expect(compareVersions("2", "10")).toBe(-1);
    expect(compareVersions("bad", "1")).toBeNull();
    expect(isNewerVersion("0.4.0", "0.4.0")).toBe(false);
    expect(isNewerVersion("0.4.0", "garbage")).toBe(false);
    expect(isNewerVersion("garbage", "9.9.9")).toBe(false);
  });
  it("validateUpdateRepo length and shape edges", () => {
    expect(validateUpdateRepo("")).toBeNull();
    expect(validateUpdateRepo("a/b")).toBeNull();
    expect(validateUpdateRepo(`${"a".repeat(100)}/b`)).toBeNull();
    expect(validateUpdateRepo(`${"a".repeat(101)}/b`)).toBe("invalid");
    expect(validateUpdateRepo("a/b/c")).toBe("invalid");
    expect(validateUpdateRepo("a/")).toBe("invalid");
    expect(validateUpdateRepo("/b")).toBe("invalid");
    expect(validateUpdateRepo("a b/c")).toBe("invalid");
    expect(validateUpdateRepo("../etc")).toBe("invalid");
    expect(validateUpdateRepo("-a/b")).toBe("invalid");
    expect(validateUpdateRepo("a/.hidden")).toBe("invalid");
  });
});

describe("floating rows boundaries", () => {
  it("all unknown: account order kept, no lowest", () => {
    const rows = floatingRows([mk("a", "A"), mk("b", "B")], {}, ["b"]);
    expect(rows.map((r) => r.account.id)).toEqual(["a", "b"]);
    expect(rows.every((r) => r.percent === null && r.level === "unknown" && !r.isLowest)).toBe(true);
    expect(rows[1].running).toBe(true);
    expect(floatingLowest(rows)).toBeNull();
    expect(floatingRows([], {}, [])).toEqual([]);
  });
  it("0% is known and lowest; NaN treated as unknown (stage5 fix)", () => {
    const rows = floatingRows(
      [mk("a", "A"), mk("b", "B"), mk("c", "C")],
      { a: rec(Number.NaN), b: rec(0), c: rec(100) },
      [],
    );
    expect(rows.map((r) => r.account.id)).toEqual(["a", "b", "c"]);
    expect(floatingLowest(rows)?.account.id).toBe("b");
    expect(rows[0].percent).toBeNull();
  });
});

describe("i18n and constants sanity", () => {
  it("zh/en message keys are identical and non-empty", () => {
    const zh = Object.keys(messages.zh).sort();
    const en = Object.keys(messages.en).sort();
    expect(en).toEqual(zh);
    for (const lang of ["zh", "en"] as const) {
      for (const [k, v] of Object.entries(messages[lang])) {
        expect(typeof v, `${lang}.${k}`).toBe("string");
        expect((v as string).length, `${lang}.${k}`).toBeGreaterThan(0);
      }
    }
  });
  it("account colors are unique hex values", () => {
    expect(new Set(ACCOUNT_COLORS).size).toBe(ACCOUNT_COLORS.length);
    for (const c of ACCOUNT_COLORS) expect(c).toMatch(/^#[0-9a-f]{6}$/);
  });
});
