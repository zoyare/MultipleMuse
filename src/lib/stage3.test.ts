import { describe, expect, it } from "vitest";
import { buildPaletteItems, filterPaletteItems, moveSelection, type PaletteLabels } from "./palette";
import { allGroupNames, filterByGroup, parseTags, validateGroupName } from "./groups";
import { parseBackup, planImport } from "./backup";
import { clampThreshold, isLowQuota, lowQuotaAccounts } from "./quota";
import type { Account, QuotaRecord } from "./types";

const acc = (id: string, name: string, group = "", tags: string[] = []): Account => ({
  id, name, note: "", color: "#000", group, tags, openMode: "embedded", proxyUrl: "", windowBounds: null,
  createdAt: 0, lastOpenedAt: null,
});
const labels: PaletteLabels = {
  open: "打开", focus: "聚焦", closeWindow: "关闭窗口", rename: "重命名",
  settings: "设置", addAccount: "添加账号", dashboard: "仪表盘", accounts: "账号",
  running: "运行中", idle: "未打开",
};
const rec = (p: number | null): QuotaRecord => ({
  remainingPercent: p, resetText: null, extraText: null, source: "auto", updatedAt: 0,
});

describe("command palette (P1-4)", () => {
  const accounts = [acc("1", "Pengu", "指挥", ["主力"]), acc("2", "MoMo", "执行")];
  const items = buildPaletteItems(accounts, ["1"], labels);

  it("running account gets focus+close, idle gets open, both get rename", () => {
    const actions = items.map((i) => i.id);
    expect(actions).toContain("focus:1");
    expect(actions).toContain("close:1");
    expect(actions).toContain("open:2");
    expect(actions).not.toContain("close:2");
    expect(actions).toContain("rename:1");
    expect(actions).toContain("settings");
  });

  it("keyword filter matches name, group, tag and action words", () => {
    expect(filterPaletteItems(items, "pengu").map((i) => i.accountId)).toContain("1");
    expect(filterPaletteItems(items, "执行").every((i) => i.accountId === "2")).toBe(true);
    expect(filterPaletteItems(items, "主力").length).toBeGreaterThan(0);
    expect(filterPaletteItems(items, "改名 momo").map((i) => i.id)).toEqual(["rename:2"]);
    expect(filterPaletteItems(items, "设置").map((i) => i.id)).toContain("settings");
    expect(filterPaletteItems(items, "不存在的词")).toEqual([]);
    expect(filterPaletteItems(items, "  ")).toEqual(items);
  });

  it("selection wraps around", () => {
    expect(moveSelection(0, -1, 3)).toBe(2);
    expect(moveSelection(2, 1, 3)).toBe(0);
    expect(moveSelection(0, 1, 0)).toBe(0);
  });
});

describe("groups and tags (P1-5)", () => {
  const accounts = [acc("1", "A", "指挥"), acc("2", "B", "执行"), acc("3", "C")];

  it("filters by group, ungrouped and all", () => {
    expect(filterByGroup(accounts, "指挥").map((a) => a.id)).toEqual(["1"]);
    expect(filterByGroup(accounts, "").map((a) => a.id)).toEqual(["3"]);
    expect(filterByGroup(accounts, "all")).toHaveLength(3);
    expect(filterByGroup(accounts, "内容")).toEqual([]);
  });

  it("merges managed and in-use group names without duplicates", () => {
    expect(allGroupNames(accounts, ["指挥", "内容"])).toEqual(["指挥", "内容", "执行"]);
  });

  it("validates group names", () => {
    expect(validateGroupName(" ", [])).toBe("empty");
    expect(validateGroupName("指挥", ["指挥"])).toBe("duplicate");
    expect(validateGroupName("指挥", ["指挥"], "指挥")).toBeNull();
    expect(validateGroupName("内容", ["指挥"])).toBeNull();
  });

  it("parses tags from comma/space input, de-duplicated and capped", () => {
    expect(parseTags("主力, 备用、主力  测试")).toEqual(["主力", "备用", "测试"]);
    expect(parseTags("")).toEqual([]);
  });
});

describe("backup import validation (P1-6)", () => {
  const good = JSON.stringify({
    app: "MultipleMuse", kind: "account-backup", version: 1, exportedAt: 1,
    groups: ["指挥"],
    accounts: [
      { name: "Pengu", note: "主", color: "#7c5cff", group: "指挥", tags: ["主力"], openMode: "embedded" },
      { name: "MoMo", openMode: "external" },
      { name: "Legacy" },
    ],
  });

  it("parses and normalizes, defaulting missing fields (old backups)", () => {
    const backup = parseBackup(good);
    expect(backup.accounts).toHaveLength(3);
    expect(backup.accounts[1].openMode).toBe("external");
    expect(backup.accounts[2]).toMatchObject({ group: "", tags: [], openMode: "embedded" });
    expect(backup.groups).toEqual(["指挥"]);
  });

  it("rejects invalid JSON, wrong kind, future version and bad entries", () => {
    expect(() => parseBackup("not json")).toThrow(/JSON/);
    expect(() => parseBackup('{"kind":"other","accounts":[]}')).toThrow(/不是/);
    expect(() => parseBackup('{"version":99,"accounts":[]}')).toThrow(/版本/);
    expect(() => parseBackup('{"accounts":[{"name":"  "}]}')).toThrow(/名称为空/);
    expect(() => parseBackup('{"accounts":"x"}')).toThrow(/accounts/);
  });

  it("plans duplicate handling: skip vs auto-rename, incl. in-file dupes", () => {
    const backup = parseBackup(JSON.stringify({
      accounts: [{ name: "Pengu" }, { name: "New" }, { name: "New" }],
    }));
    const existing = [acc("1", "pengu")];
    const skip = planImport(backup, existing, "skip");
    expect(skip.toAdd).toEqual(["New"]);
    expect(skip.skipped).toEqual(["Pengu", "New"]);
    const rename = planImport(backup, existing, "rename");
    expect(rename.toAdd).toEqual(["Pengu (2)", "New", "New (2)"]);
    expect(rename.renamed).toHaveLength(2);
  });
});

describe("low quota judgement (P1-2)", () => {
  it("below threshold is low; at/above and unknown are not", () => {
    expect(isLowQuota(rec(19), 20)).toBe(true);
    expect(isLowQuota(rec(20), 20)).toBe(false);
    expect(isLowQuota(rec(98), 20)).toBe(false);
    expect(isLowQuota(rec(null), 20)).toBe(false);
    expect(isLowQuota(undefined, 20)).toBe(false);
    expect(isLowQuota(rec(30), 50)).toBe(true);
  });

  it("lists low accounts lowest-first and clamps the threshold", () => {
    const accounts = [acc("1", "A"), acc("2", "B"), acc("3", "C")];
    const quotas = { "1": rec(15), "2": rec(5), "3": rec(80) };
    expect(lowQuotaAccounts(accounts, quotas, 20).map((x) => x.account.id)).toEqual(["2", "1"]);
    expect(clampThreshold(150)).toBe(100);
    expect(clampThreshold(-3)).toBe(0);
    expect(clampThreshold(Number.NaN)).toBe(20);
  });
});
