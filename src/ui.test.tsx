// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { Account, AppState } from "./lib/types";

/**
 * Stage 5 UI component tests (@testing-library/react + jsdom).
 * Tauri invoke/event are mocked; App renders from a fixed AppState.
 * Real WebView2 window behaviour remains a Windows manual-acceptance item.
 */

const backend = vi.hoisted(() => ({
  state: null as AppState | null,
  calls: [] as [string, unknown][],
  failCommands: new Set<string>(),
  failOnce: new Set<string>(),
  skillContent: "",
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args?: unknown) => {
    backend.calls.push([cmd, args]);
    if (backend.failOnce.has(cmd)) {
      backend.failOnce.delete(cmd);
      throw new Error("backend boom");
    }
    if (backend.failCommands.has(cmd)) throw new Error("backend boom");
    if (cmd === "get_state") return structuredClone(backend.state);
    if (cmd === "get_skill_content") return backend.skillContent;
    if (cmd === "refresh_quota") {
      const s = structuredClone(backend.state) as AppState;
      const id = (args as { id: string }).id;
      s.quotaStatus[id] = `refreshing@${Date.now()}`;
      backend.state = s;
      return structuredClone(s);
    }
    if (cmd === "update_settings") {
      const s = structuredClone(backend.state) as AppState;
      s.revision = (s.revision ?? 0) + 1;
      s.settings = (args as { settings: AppState["settings"] }).settings;
      backend.state = s;
      return structuredClone(s);
    }
    if (cmd === "open_account") {
      const s = structuredClone(backend.state) as AppState;
      const id = (args as { id: string }).id;
      if (!s.runningIds.includes(id)) s.runningIds.push(id);
      backend.state = s;
      return structuredClone(s);
    }
    return structuredClone(backend.state);
  }),
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async () => () => {}),
}));

import App from "./App";
import FloatingApp from "./FloatingApp";

const mk = (id: string, name: string, extra: Partial<Account> = {}): Account => ({
  id, name, note: "", color: "#7c5cff", group: "", tags: [],
  openMode: "embedded", proxyUrl: "", windowBounds: null, createdAt: 0, lastOpenedAt: null, ...extra,
});
const quota = (p: number | null) => ({
  remainingPercent: p, resetText: null, extraText: null,
  source: "manual" as const, updatedAt: 1700000000000,
});

function makeState(overrides: Partial<AppState> = {}): AppState {
  return {
    accounts: [
      mk("a", "Alpha", { group: "指挥", tags: ["主力"] }),
      mk("b", "Beta", { group: "执行", openMode: "external" }),
      mk("c", "Gamma"),
    ],
    settings: {
      theme: "light", language: "zh", closeToTray: true, quotaAutoRead: true,
      skills: [], groups: ["指挥", "执行"], lowQuotaThreshold: 20,
      lowQuotaNotify: true, newMessageNotify: true, newMessageSound: false, externalBrowser: "edge", autostart: false,
      floatingWindow: false, floatingCollapsed: false, floatingX: null, floatingY: null, updateCheck: false, updateRepo: "", floatingOpacity: 1, restoreSession: true, shortcuts: { switchModifier: "ctrl", previous: "ctrl+`", palette: "ctrl+k", floating: "ctrl+shift+m" }, quotaRefreshEnabled: true, quotaRefreshMinutes: 60, downloadDir: "",
    },
    revision: 1,
    runningIds: ["c"],
    quotas: { a: quota(10), c: quota(80) }, // Beta unknown
    autostart: false,
    appVersion: "0.5.0", currentAccountId: null, shortcutErrors: [], quotaHistory: {}, unreadIds: [], quotaStatus: {}, downloads: [], importedSkills: [], mcpConfigs: [],
    ...overrides,
  };
}

beforeEach(() => {
  backend.state = makeState();
  backend.calls = [];
  backend.failCommands = new Set();
  backend.failOnce = new Set();
  backend.skillContent = "";
});
afterEach(() => cleanup());

describe("dashboard cards", () => {
  it("renders summary, low-quota banner, cards with quota/unknown/running states", async () => {
    render(<App />);
    expect(await screen.findAllByText("Alpha")).toBeTruthy();
    expect(screen.getAllByText("Beta")[0]).toBeTruthy();
    expect(screen.getAllByText("Gamma")[0]).toBeTruthy();
    // Stat tiles (stage 13 dashboard)
    expect(screen.getByText("账号总数")).toBeTruthy();
    expect(screen.getByText("运行中窗口")).toBeTruthy();
    expect(screen.getByText("配额最低")).toBeTruthy();
    expect(screen.getByText("平均剩余")).toBeTruthy();
    // Low-quota banner (Alpha 10% < 20%)
    const banner = screen.getByRole("alert");
    expect(banner.textContent).toContain("Alpha");
    expect(banner.textContent).toContain("10%");
    // Card states: unknown quota is shown as unknown, never a number
    expect(screen.getAllByText(/配额未知/).length).toBeGreaterThan(0);
    expect(screen.getAllByText(/80%/).length).toBeGreaterThan(0);
    expect(screen.getByText("运行中")).toBeTruthy();
    expect(screen.getAllByText("未打开")).toHaveLength(2);
    expect(screen.getByText("外部浏览器")).toBeTruthy(); // Beta badge
    expect(screen.getByText("低量")).toBeTruthy(); // Alpha low badge
  });

  it("group filter chips narrow the visible cards", async () => {
    render(<App />);
    await screen.findAllByText("Alpha");
    fireEvent.click(screen.getByRole("button", { name: /执行（1）/ }));
    expect(document.querySelectorAll(".card")).toHaveLength(1);
    expect(document.querySelector(".card")?.textContent).toContain("Beta");
    fireEvent.click(screen.getByRole("button", { name: /未分组（1）/ }));
    expect(document.querySelectorAll(".card")).toHaveLength(1);
    expect(document.querySelector(".card")?.textContent).toContain("Gamma");
    fireEvent.click(screen.getByRole("button", { name: "全部" }));
    expect(screen.getAllByText("Alpha")[0]).toBeTruthy();
  });

  it("empty state when there are no accounts", async () => {
    backend.state = makeState({ accounts: [], runningIds: [], quotas: {} });
    render(<App />);
    expect((await screen.findAllByText("还没有账号")).length).toBeGreaterThan(0);
  });

  it("add-account dialog rejects a duplicate name without calling the backend", async () => {
    render(<App />);
    await screen.findAllByText("Alpha");
    fireEvent.click(screen.getAllByRole("button", { name: "添加账号" })[0]);
    const nameInput = document.querySelector(".dialog input") as HTMLInputElement;
    fireEvent.change(nameInput, { target: { value: "alpha" } });
    fireEvent.click(screen.getByRole("button", { name: "创建" }));
    expect(await screen.findByText("已有同名账号")).toBeTruthy();
    expect(backend.calls.some(([cmd]) => cmd === "add_account")).toBe(false);
  });

  it("50 accounts render 50 cards (scale smoke test)", async () => {
    const accounts = Array.from({ length: 50 }, (_, i) => mk(`id-${i}`, `账号${i}`));
    backend.state = makeState({ accounts, runningIds: [], quotas: {} });
    const t0 = performance.now();
    const { container } = render(<App />);
    await screen.findAllByText("账号49");
    const elapsed = performance.now() - t0;
    console.log(`[perf] jsdom render 50 dashboard cards: ${elapsed.toFixed(1)}ms`);
    expect(container.querySelectorAll(".card")).toHaveLength(50);
    expect(document.querySelector(".stat-grid")?.textContent).toContain("50");
  });
});

describe("command palette keyboard interaction", () => {
  const openPalette = async () => {
    render(<App />);
    await screen.findAllByText("Alpha");
    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    return screen.getByPlaceholderText(/搜索账号或动作/);
  };

  it("Ctrl+K opens, typing filters, Escape closes", async () => {
    const input = await openPalette();
    expect(screen.getByText("打开 Alpha")).toBeTruthy();
    expect(screen.getByText("聚焦 Gamma")).toBeTruthy(); // running account
    fireEvent.change(input, { target: { value: "Beta" } });
    expect(screen.queryByText("打开 Alpha")).toBeNull();
    expect(screen.getByText("打开 Beta")).toBeTruthy();
    fireEvent.change(input, { target: { value: "不存在的东西" } });
    expect(screen.getByText("没有匹配的命令")).toBeTruthy();
    fireEvent.keyDown(input, { key: "Escape" });
    await waitFor(() => expect(screen.queryByPlaceholderText(/搜索账号或动作/)).toBeNull());
  });

  it("ArrowDown/ArrowUp move selection with wrap-around, Enter executes", async () => {
    const input = await openPalette();
    const selected = () => document.querySelector(".palette-item.sel")?.textContent ?? "";
    expect(selected()).toContain("打开 Alpha");
    fireEvent.keyDown(input, { key: "ArrowDown" });
    expect(selected()).toContain("重命名 Alpha");
    fireEvent.keyDown(input, { key: "ArrowUp" });
    expect(selected()).toContain("打开 Alpha");
    fireEvent.keyDown(input, { key: "ArrowUp" }); // wraps to last item
    expect(selected()).toContain("账号");
    fireEvent.keyDown(input, { key: "ArrowDown" }); // wraps back to first
    expect(selected()).toContain("打开 Alpha");
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() =>
      expect(backend.calls).toContainEqual(["open_account", { id: "a" }]));
    await waitFor(() => expect(screen.queryByPlaceholderText(/搜索账号或动作/)).toBeNull());
  });

  it("Enter with no matches does nothing and keeps the palette open", async () => {
    const input = await openPalette();
    fireEvent.change(input, { target: { value: "zzz-no-match" } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(screen.getByPlaceholderText(/搜索账号或动作/)).toBeTruthy();
    expect(backend.calls.some(([cmd]) => cmd === "open_account")).toBe(false);
  });
});

describe("floating window component", () => {
  it("stable account order, lowest badge, unknown dash, click opens", async () => {
    const { container } = render(<FloatingApp />);
    expect(await screen.findAllByText("Alpha")).toBeTruthy();
    const rows = [...container.querySelectorAll(".floating-row")];
    expect(rows.map((r) => r.querySelector(".floating-name")?.textContent)).toEqual([
      expect.stringContaining("Alpha"), // 10% lowest, stable order
      expect.stringContaining("Beta"), // unknown
      expect.stringContaining("Gamma"), // 80%
    ]);
    expect(rows[0].className).toContain("lowest");
    expect(screen.getByText("—")).toBeTruthy(); // Beta unknown percent
    fireEvent.click(rows[1]);
    await waitFor(() =>
      expect(backend.calls).toContainEqual(["open_account", { id: "b" }]));
  });
});

describe("v0.11.0 delete running account / refresh / slider / sidebar", () => {
  it("running account delete dialog explains and offers close-and-delete; checkbox resets", async () => {
    render(<App />);
    await screen.findAllByText("Gamma");
    // Gamma is running (runningIds: ["c"]); its card delete is the 3rd.
    fireEvent.click(screen.getAllByRole("button", { name: "删除" })[2]);
    expect(await screen.findByText("该账号正在运行，删除前需要先关闭它。")).toBeTruthy();
    const checkbox = document.querySelector('.dialog input[type="checkbox"]') as HTMLInputElement;
    expect(checkbox.checked).toBe(false);
    fireEvent.click(checkbox);
    expect(checkbox.checked).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "取消" }));
    fireEvent.click(screen.getAllByRole("button", { name: "删除" })[2]);
    const checkbox2 = document.querySelector('.dialog input[type="checkbox"]') as HTMLInputElement;
    expect(checkbox2.checked).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: "关闭并删除" }));
    await waitFor(() => expect(backend.calls).toContainEqual(
      ["close_and_delete_account", { id: "c", deleteProfile: false }]));
  });

  it("sidebar never renders legacy raw quota snippets", async () => {
    const dirty = "助手消息：想让我回传周额度已用/剩余百分比、重置时间、额外额度和查询时间。";
    backend.state = makeState({
      quotas: { c: { remainingPercent: 80, resetText: dirty, extraText: dirty, source: "auto-page", updatedAt: 1 } },
    });
    render(<App />);
    await screen.findAllByText("Gamma");
    expect(screen.queryByText(/助手消息/)).toBeNull();
    expect(screen.getAllByText(/已用 20%/).length).toBeGreaterThan(0);
  });

  it("refresh click shows refreshing state and last-attempt time", async () => {
    render(<App />);
    await screen.findAllByText("Gamma");
    const buttons = screen.getAllByRole("button", { name: "刷新配额" });
    fireEvent.click(buttons[2]); // Gamma, running
    expect(await screen.findByRole("button", { name: "正在刷新…" })).toBeTruthy();
    expect(screen.getByText(/上次尝试/)).toBeTruthy();
    expect(backend.calls.some(([cmd]) => cmd === "refresh_quota")).toBe(true);
  });

  it("opacity slider drag commits updateSettings once on pointer-up", async () => {
    render(<App />);
    await screen.findAllByText("Alpha");
    fireEvent.click(screen.getAllByRole("button", { name: "设置" })[0]);
    const slider = document.querySelector('input[type="range"]') as HTMLInputElement;
    for (const v of ["50", "60", "70", "80"]) {
      fireEvent.change(slider, { target: { value: v } });
    }
    expect(backend.calls.filter(([cmd]) => cmd === "update_settings")).toHaveLength(0);
    fireEvent.pointerUp(slider);
    await waitFor(() => expect(
      backend.calls.filter(([cmd]) => cmd === "update_settings")).toHaveLength(1));
    const call = backend.calls.find(([cmd]) => cmd === "update_settings");
    expect((call?.[1] as { settings: { floatingOpacity: number } }).settings.floatingOpacity).toBe(0.8);
  });
});

describe("v0.12 dialog errors / load failure / quota validation / search", () => {
  it("add-account backend failure keeps dialog open, input kept, error inside dialog", async () => {
    backend.failCommands.add("add_account");
    render(<App />);
    await screen.findAllByText("Alpha");
    fireEvent.click(screen.getAllByRole("button", { name: "添加账号" })[0]);
    const dialog = screen.getByRole("dialog");
    expect(dialog.getAttribute("aria-modal")).toBe("true");
    const nameInput = dialog.querySelector("input") as HTMLInputElement;
    fireEvent.change(nameInput, { target: { value: "Delta" } });
    fireEvent.click(screen.getByRole("button", { name: "创建" }));
    const alert = await screen.findByText(/backend boom/);
    expect(alert.getAttribute("role")).toBe("alert");
    expect(dialog.contains(alert)).toBe(true);
    expect(screen.getByRole("dialog")).toBeTruthy(); // still open
    expect((dialog.querySelector("input") as HTMLInputElement).value).toBe("Delta");
  });

  it("get_state failure shows error page with retry that recovers", async () => {
    backend.failOnce.add("get_state");
    render(<App />);
    expect(await screen.findByText("无法读取应用状态")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "重试" }));
    expect(await screen.findAllByText("Alpha")).toBeTruthy();
  });

  it("manual quota: empty and reset-only are validation errors, percent saves", async () => {
    render(<App />);
    await screen.findAllByText("Alpha");
    fireEvent.click(screen.getAllByRole("button", { name: "手动录入配额" })[0]);
    const dialog = screen.getByRole("dialog");
    const saveButtons = dialog.querySelectorAll("button.primary");
    fireEvent.click(saveButtons[0]); // all empty
    expect(await screen.findByText(/请至少填写剩余百分比/)).toBeTruthy();
    expect(backend.calls.some(([cmd]) => cmd === "set_quota_manual")).toBe(false);
    const inputs = dialog.querySelectorAll("input");
    fireEvent.change(inputs[1], { target: { value: "重置：明天" } }); // reset only
    fireEvent.click(saveButtons[0]);
    expect(await screen.findByText(/只填重置/)).toBeTruthy();
    expect(backend.calls.some(([cmd]) => cmd === "set_quota_manual")).toBe(false);
    fireEvent.change(inputs[0], { target: { value: "55" } });
    fireEvent.click(saveButtons[0]);
    await waitFor(() => expect(backend.calls).toContainEqual(
      ["set_quota_manual", { id: "a", remainingPercent: 55, resetText: "重置：明天", extraText: null }]));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("sidebar search matches group and tags, not just name", async () => {
    const { container } = render(<App />);
    await screen.findAllByText("Alpha");
    const search = screen.getByPlaceholderText(/搜索账号、分组、标签/);
    fireEvent.change(search, { target: { value: "指挥" } }); // Alpha's group
    expect(container.querySelectorAll(".side-account")).toHaveLength(1);
    fireEvent.change(search, { target: { value: "主力" } }); // Alpha's tag
    expect(container.querySelectorAll(".side-account")).toHaveLength(1);
    fireEvent.change(search, { target: { value: "Beta" } });
    expect(container.querySelectorAll(".side-account")).toHaveLength(1);
    expect(container.querySelector(".side-account")?.textContent).toContain("Beta");
  });

  it("skill detail lazily fetches elided content, truncates, expands", async () => {
    backend.skillContent = "x".repeat(5000);
    backend.state = makeState({
      importedSkills: [{
        id: "s1", name: "lazy-skill", description: "", content: "", contentBytes: 5000,
        sourceUrl: "https://github.com/o/r", sourcePath: "SKILL.md",
        importedAt: 1, boundAccountIds: [], saveMarks: [],
      }],
    });
    render(<App />);
    await screen.findAllByText("Alpha");
    fireEvent.click(screen.getAllByRole("button", { name: "设置" })[0]);
    expect(await screen.findByText("lazy-skill")).toBeTruthy();
    expect(screen.getByText(/5000 字/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "详情" }));
    const expand = await screen.findByRole("button", { name: "展开全文" });
    expect(backend.calls).toContainEqual(["get_skill_content", { id: "s1" }]);
    const pre = document.querySelector(".skill-preview") as HTMLElement;
    expect(pre.textContent?.length).toBe(4000);
    fireEvent.click(expand);
    expect((document.querySelector(".skill-preview") as HTMLElement).textContent?.length).toBe(5000);
  });

  it("skill detail content failure shows error with retry, no fake body", async () => {
    backend.failCommands.add("get_skill_content");
    backend.state = makeState({
      importedSkills: [{
        id: "s1", name: "broken-skill", description: "", content: "", contentBytes: 10,
        sourceUrl: "https://github.com/o/r", sourcePath: "SKILL.md",
        importedAt: 1, boundAccountIds: [], saveMarks: [],
      }],
    });
    render(<App />);
    await screen.findAllByText("Alpha");
    fireEvent.click(screen.getAllByRole("button", { name: "设置" })[0]);
    fireEvent.click(await screen.findByRole("button", { name: "详情" }));
    const alert = await screen.findByText(/正文加载失败/);
    expect(alert.getAttribute("role")).toBe("alert");
    expect(screen.getByRole("button", { name: "重试" })).toBeTruthy();
    expect(document.querySelector(".skill-preview")).toBeNull();
  });

  it("new-message reminder settings render and toggle persists (v0.12.3)", async () => {
    render(<App />);
    await screen.findAllByText("Alpha");
    fireEvent.click(screen.getAllByRole("button", { name: "设置" })[0]);
    const notify = await screen.findByLabelText(/新消息提醒/);
    const sound = screen.getByLabelText(/提醒提示音/);
    expect((notify as HTMLInputElement).checked).toBe(true);
    expect((sound as HTMLInputElement).checked).toBe(false);
    expect(screen.getByText(/不读取消息内容/)).toBeTruthy();
    fireEvent.click(notify);
    await waitFor(() => expect(
      backend.calls.filter(([cmd]) => cmd === "update_settings")).toHaveLength(1));
    const call = backend.calls.find(([cmd]) => cmd === "update_settings");
    expect((call?.[1] as { settings: { newMessageNotify: boolean } }).settings.newMessageNotify).toBe(false);
  });

  it("floating shows remaining label and suspect reason", async () => {
    backend.state = makeState({
      runningIds: ["b", "c"],
      quotaStatus: { b: `suspect@${Date.now()}` },
    });
    render(<FloatingApp />);
    expect(await screen.findByText("剩余 10%")).toBeTruthy();
    expect(screen.getByText(/差异过大/)).toBeTruthy();
  });
});
