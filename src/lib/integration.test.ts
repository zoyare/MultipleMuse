import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Account, AppState, Settings } from "./types";
import { parseBackup, planImport } from "./backup";
import { filterByGroup } from "./groups";
import { lowQuotaAccounts, lowestQuotaAccount } from "./quota";
import { buildPaletteItems, filterPaletteItems, type PaletteLabels } from "./palette";
import { validateAccountName } from "./validate";

/**
 * Stage 5 integration tests (frontend side).
 *
 * The Tauri `invoke` bridge is mocked with an in-memory fake backend that
 * mirrors the Rust command contract (command names, argument shapes,
 * AppState returns, duplicate-name rejection, backup metadata-only rule).
 * These tests therefore verify the frontend data flow end to end —
 * api.ts argument packing + pure-function logic + state transitions —
 * but NOT the Rust implementation itself (no Rust toolchain here;
 * Rust tests are listed in docs/测试报告.md as not run).
 */

type Handler = (args: Record<string, unknown>) => unknown;
const backend = vi.hoisted(() => ({ handlers: new Map<string, Handler>(), calls: [] as [string, unknown][] }));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args?: Record<string, unknown>) => {
    backend.calls.push([cmd, args]);
    const h = backend.handlers.get(cmd);
    if (!h) throw new Error(`unknown command ${cmd}`);
    return h(args ?? {});
  }),
}));

import { api, type AccountInput } from "./api";

const defaultSettings = (): Settings => ({
  theme: "light", language: "zh", closeToTray: true, quotaAutoRead: true,
  skills: [], groups: [], lowQuotaThreshold: 20, lowQuotaNotify: true, newMessageNotify: true, newMessageSound: false,
  externalBrowser: "edge", autostart: false, floatingWindow: false, floatingCollapsed: false, floatingX: null, floatingY: null,
  updateCheck: false, updateRepo: "", floatingOpacity: 1, restoreSession: true, shortcuts: { switchModifier: "ctrl", previous: "ctrl+`", palette: "ctrl+k", floating: "ctrl+shift+m" }, quotaRefreshEnabled: true, quotaRefreshMinutes: 60, downloadDir: "",
});

/** In-memory fake of the Rust store, following the documented contract. */
function installFakeBackend() {
  let seq = 0;
  const state: AppState = {
    accounts: [], settings: defaultSettings(), runningIds: [],
    quotas: {}, autostart: false, appVersion: "0.5.0", currentAccountId: null, shortcutErrors: [], quotaHistory: {}, unreadIds: [], quotaStatus: {}, downloads: [], importedSkills: [], mcpConfigs: [],
  };
  const snap = (): AppState => structuredClone(state);
  const ensureGroup = (g: string) => {
    const name = g.trim();
    if (name && !state.settings.groups.some((x) => x.toLowerCase() === name.toLowerCase())) {
      state.settings.groups.push(name);
    }
    return name;
  };
  const checkName = (name: string, excludeId?: string) => {
    const code = validateAccountName(name, state.accounts, excludeId);
    if (code) throw new Error(code);
  };
  const handlers: Record<string, Handler> = {
    get_state: () => snap(),
    add_account: (a) => {
      checkName(a.name as string);
      const account: Account = {
        id: `id-${++seq}`, name: (a.name as string).trim(), note: a.note as string,
        color: a.color as string, group: ensureGroup(a.group as string),
        tags: a.tags as string[], openMode: a.openMode as Account["openMode"],
        proxyUrl: a.proxyUrl as string, windowBounds: null, createdAt: seq, lastOpenedAt: null,
      };
      state.accounts.push(account);
      return snap();
    },
    rename_account: (a) => {
      const target = state.accounts.find((x) => x.id === a.id);
      if (!target) throw new Error("not found");
      checkName(a.name as string, target.id);
      Object.assign(target, {
        name: (a.name as string).trim(), note: a.note, color: a.color,
        group: ensureGroup(a.group as string), tags: a.tags,
        openMode: a.openMode, proxyUrl: a.proxyUrl,
      });
      return snap();
    },
    delete_account: (a) => {
      const before = state.accounts.length;
      state.accounts = state.accounts.filter((x) => x.id !== a.id);
      if (state.accounts.length === before) throw new Error("not found");
      delete state.quotas[a.id as string];
      state.runningIds = state.runningIds.filter((id) => id !== a.id);
      return snap();
    },
    reorder_accounts: (a) => {
      const ids = a.ids as string[];
      state.accounts.sort((x, y) => ids.indexOf(x.id) - ids.indexOf(y.id));
      return snap();
    },
    open_account: (a) => {
      if (!state.runningIds.includes(a.id as string)) state.runningIds.push(a.id as string);
      return snap();
    },
    close_account: (a) => {
      state.runningIds = state.runningIds.filter((id) => id !== a.id);
      return snap();
    },
    set_quota_manual: (a) => {
      state.quotas[a.id as string] = {
        remainingPercent: a.remainingPercent as number | null,
        resetText: a.resetText as string | null, extraText: a.extraText as string | null,
        source: "manual", updatedAt: 1,
      };
      return snap();
    },
    add_group: (a) => {
      const name = (a.name as string).trim();
      if (state.settings.groups.some((g) => g.toLowerCase() === name.toLowerCase())) {
        throw new Error("duplicate group");
      }
      state.settings.groups.push(name);
      return snap();
    },
    rename_group: (a) => {
      state.settings.groups = state.settings.groups.map((g) => (g === a.oldName ? (a.newName as string) : g));
      for (const acc of state.accounts) if (acc.group === a.oldName) acc.group = a.newName as string;
      return snap();
    },
    delete_group: (a) => {
      state.settings.groups = state.settings.groups.filter((g) => g !== a.name);
      for (const acc of state.accounts) if (acc.group === a.name) acc.group = "";
      return snap();
    },
    export_backup: () => ({
      path: "/tmp/backup.json",
      json: JSON.stringify({
        app: "MultipleMuse", kind: "account-backup", version: 1, exportedAt: 1,
        // Metadata only: proxyUrl deliberately excluded (may hold a password).
        accounts: state.accounts.map(({ name, note, color, group, tags, openMode, createdAt }) =>
          ({ name, note, color, group, tags, openMode, createdAt })),
        groups: state.settings.groups,
      }),
    }),
    import_backup: (a) => {
      const backup = parseBackup(a.json as string); // throws before any write
      const plan = planImport(backup, state.accounts, a.duplicateMode as "skip" | "rename");
      for (const g of backup.groups) ensureGroup(g);
      const byName = new Map(backup.accounts.map((x) => [x.name, x]));
      let renamedIdx = 0;
      for (const finalName of plan.toAdd) {
        const renamed = plan.renamed.find((r) => r.to === finalName);
        const src = byName.get(renamed ? renamed.from : finalName) ?? backup.accounts[renamedIdx];
        renamedIdx += 1;
        state.accounts.push({
          id: `id-${++seq}`, name: finalName, note: src.note, color: src.color,
          group: ensureGroup(src.group), tags: src.tags, openMode: src.openMode,
          proxyUrl: "", windowBounds: null, createdAt: src.createdAt ?? seq, lastOpenedAt: null,
        });
      }
      return {
        state: snap(), added: plan.toAdd.length,
        skipped: plan.skipped, renamed: plan.renamed.map((r) => `${r.from} → ${r.to}`),
      };
    },
    update_settings: (a) => {
      state.settings = a.settings as Settings;
      return snap();
    },
  };
  backend.handlers = new Map(Object.entries(handlers));
  backend.calls = [];
  return state;
}

const input = (name: string, extra: Partial<AccountInput> = {}): AccountInput => ({
  name, note: "", color: "#7c5cff", group: "", tags: [],
  openMode: "embedded", proxyUrl: "", ...extra,
});
const labels: PaletteLabels = {
  open: "打开", focus: "聚焦", closeWindow: "关闭窗口", rename: "重命名",
  settings: "设置", addAccount: "添加账号", dashboard: "仪表盘", accounts: "账号",
  running: "运行中", idle: "未打开",
};

beforeEach(() => { installFakeBackend(); });

describe("integration: account CRUD + quota + groups data flow", () => {
  it("empty start (no hardcoded accounts) -> add -> quota -> low list -> rename -> delete", async () => {
    let state = await api.getState();
    expect(state.accounts).toEqual([]);

    state = await api.addAccount(input("Alpha", { group: "指挥", tags: ["主力"] }));
    state = await api.addAccount(input("Beta", { group: "执行" }));
    state = await api.addAccount(input("Gamma"));
    expect(state.accounts.map((a) => a.name)).toEqual(["Alpha", "Beta", "Gamma"]);
    expect(state.settings.groups).toEqual(["指挥", "执行"]); // auto-registered
    const [alpha, beta] = state.accounts;

    await expect(api.addAccount(input("alpha"))).rejects.toThrow("duplicate");
    await expect(api.addAccount(input("   "))).rejects.toThrow("empty");

    state = await api.setQuotaManual(alpha.id, 10, null, null);
    state = await api.setQuotaManual(beta.id, 80, null, null);
    expect(lowestQuotaAccount(state.accounts, state.quotas)?.account.name).toBe("Alpha");
    expect(lowQuotaAccounts(state.accounts, state.quotas, state.settings.lowQuotaThreshold)
      .map((l) => l.account.name)).toEqual(["Alpha"]);

    state = await api.renameAccount(beta.id, input("Beta2", { group: "执行" }));
    expect(state.accounts.map((a) => a.name)).toEqual(["Alpha", "Beta2", "Gamma"]);

    state = await api.openAccount(alpha.id);
    expect(state.runningIds).toEqual([alpha.id]);
    const items = buildPaletteItems(state.accounts, state.runningIds, labels);
    expect(filterPaletteItems(items, "关闭 Alpha")).toHaveLength(1);
    state = await api.closeAccount(alpha.id);
    expect(state.runningIds).toEqual([]);

    state = await api.deleteAccount(alpha.id, false);
    expect(state.accounts.map((a) => a.name)).toEqual(["Beta2", "Gamma"]);
    expect(state.quotas[alpha.id]).toBeUndefined();
    await expect(api.deleteAccount("missing", false)).rejects.toThrow("not found");
  });

  it("group lifecycle: add/rename/delete keeps accounts, filter follows", async () => {
    let state = await api.addAccount(input("A", { group: "指挥" }));
    state = await api.addAccount(input("B", { group: "指挥" }));
    state = await api.addGroup("内容");
    await expect(api.addGroup("内容")).rejects.toThrow("duplicate");
    expect(filterByGroup(state.accounts, "指挥")).toHaveLength(2);

    state = await api.renameGroup("指挥", "统筹");
    expect(state.accounts.every((a) => a.group === "统筹")).toBe(true);
    expect(filterByGroup(state.accounts, "统筹")).toHaveLength(2);

    state = await api.deleteGroup("统筹");
    expect(state.accounts).toHaveLength(2); // accounts survive
    expect(state.accounts.every((a) => a.group === "")).toBe(true);
    expect(filterByGroup(state.accounts, "")).toHaveLength(2);
  });

  it("reorder persists order through the api layer", async () => {
    let state = await api.addAccount(input("A"));
    state = await api.addAccount(input("B"));
    state = await api.addAccount(input("C"));
    const ids = state.accounts.map((a) => a.id).reverse();
    state = await api.reorderAccounts(ids);
    expect(state.accounts.map((a) => a.name)).toEqual(["C", "B", "A"]);
    expect((await api.getState()).accounts.map((a) => a.name)).toEqual(["C", "B", "A"]);
  });
});

describe("integration: backup export -> wipe -> import round trip", () => {
  it("export excludes proxy/password; import skip and rename modes", async () => {
    let state = await api.addAccount(input("Alpha", {
      group: "指挥", tags: ["主力"], proxyUrl: "socks5://user:secret-pass@proxy.example.com:1080",
    }));
    state = await api.addAccount(input("Beta", { openMode: "external" }));

    const exported = await api.exportBackup();
    expect(exported.json).not.toContain("secret-pass");
    expect(exported.json).not.toContain("proxyUrl");
    const parsed = parseBackup(exported.json);
    expect(parsed.accounts.map((a) => a.name)).toEqual(["Alpha", "Beta"]);
    expect(parsed.groups).toEqual(["指挥"]);

    // Import into the same state: skip mode adds nothing.
    let result = await api.importBackup(exported.json, "skip");
    expect(result.added).toBe(0);
    expect(result.skipped).toEqual(["Alpha", "Beta"]);
    expect(result.state.accounts).toHaveLength(2);

    // Rename mode adds copies with fresh ids and proxy off.
    result = await api.importBackup(exported.json, "rename");
    expect(result.added).toBe(2);
    expect(result.renamed).toEqual(["Alpha → Alpha (2)", "Beta → Beta (2)"]);
    const copies = result.state.accounts.filter((a) => a.name.includes("(2)"));
    expect(copies.every((a) => a.proxyUrl === "")).toBe(true);
    expect(new Set(result.state.accounts.map((a) => a.id)).size).toBe(4);
    expect(copies.find((a) => a.name.startsWith("Alpha"))?.group).toBe("指挥");

    // Wipe then restore from the same backup.
    for (const a of [...result.state.accounts]) state = await api.deleteAccount(a.id, true);
    expect(state.accounts).toEqual([]);
    result = await api.importBackup(exported.json, "skip");
    expect(result.state.accounts.map((a) => a.name)).toEqual(["Alpha", "Beta"]);
  });

  it("corrupted import rejects and leaves state unchanged", async () => {
    await api.addAccount(input("Alpha"));
    await expect(api.importBackup("{broken json", "skip")).rejects.toThrow("不是有效的 JSON");
    await expect(api.importBackup('{"kind":"other","accounts":[]}', "skip")).rejects.toThrow();
    const state = await api.getState();
    expect(state.accounts.map((a) => a.name)).toEqual(["Alpha"]);
  });
});

describe("integration: api command contract (names + argument packing)", () => {
  it("every api method invokes the exact Rust command name", async () => {
    // Register catch-all handlers so unimplemented-in-fake commands resolve.
    for (const cmd of [
      "reset_profile", "check_network", "focus_account_index", "focus_previous_account",
      "refresh_quota", "import_quota_text", "fill_skill", "set_autostart",
      "set_floating_window", "check_update",
    ]) {
      if (!backend.handlers.has(cmd)) backend.handlers.set(cmd, () => ({}));
    }
    const settings = defaultSettings();
    await api.getState();
    await api.addAccount(input("A"));
    const state = await api.getState();
    const id = state.accounts[0].id;
    await api.renameAccount(id, input("A2"));
    await api.deleteAccount(id, true);
    await api.reorderAccounts([]);
    await api.openAccount(id);
    await api.closeAccount(id);
    await api.resetProfile(id);
    await api.updateSettings(settings);
    await api.checkNetwork();
    await api.focusAccountIndex(0);
    await api.focusPreviousAccount();
    await api.refreshQuota(id);
    await api.setQuotaManual(id, 50, null, null);
    await api.importQuotaText(id, "text");
    await api.fillSkill(id, "skill");
    await api.addGroup("G");
    await api.renameGroup("G", "H");
    await api.deleteGroup("H");
    await api.exportBackup();
    await api.importBackup('{"accounts":[]}', "skip");
    await api.setAutostart(true);
    await api.setFloatingWindow(true);
    await api.checkUpdate();

    expect(backend.calls.map(([cmd]) => cmd)).toEqual([
      "get_state", "add_account", "get_state", "rename_account", "delete_account",
      "reorder_accounts", "open_account", "close_account", "reset_profile",
      "update_settings", "check_network", "focus_account_index",
      "focus_previous_account", "refresh_quota", "set_quota_manual",
      "import_quota_text", "fill_skill", "add_group", "rename_group",
      "delete_group", "export_backup", "import_backup", "set_autostart",
      "set_floating_window", "check_update",
    ]);
    // Argument packing spot checks (camelCase keys the Rust side expects).
    const byCmd = new Map(backend.calls);
    expect(byCmd.get("delete_account")).toEqual({ id, deleteProfile: true });
    expect(byCmd.get("rename_group")).toEqual({ oldName: "G", newName: "H" });
    expect(byCmd.get("import_backup")).toEqual({ json: '{"accounts":[]}', duplicateMode: "skip" });
    expect(byCmd.get("set_quota_manual")).toEqual({
      id, remainingPercent: 50, resetText: null, extraText: null,
    });
    expect(byCmd.get("add_account")).toMatchObject({ name: "A", proxyUrl: "", openMode: "embedded" });
  });

  it("backend errors propagate to the caller unchanged", async () => {
    backend.handlers.set("get_state", () => { throw new Error("账号数据文件损坏：x"); });
    await expect(api.getState()).rejects.toThrow("账号数据文件损坏");
  });
});
