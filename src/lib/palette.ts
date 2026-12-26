import type { Account } from "./types";

export type PaletteAction =
  | "open" | "focus" | "close" | "rename" | "settings" | "add" | "dashboard" | "accounts";

export interface PaletteItem {
  id: string;
  action: PaletteAction;
  accountId: string | null;
  title: string;
  subtitle: string;
  keywords: string;
}

export interface PaletteLabels {
  open: string;
  focus: string;
  closeWindow: string;
  rename: string;
  settings: string;
  addAccount: string;
  dashboard: string;
  accounts: string;
  running: string;
  idle: string;
}

/** Build the full command list: per-account actions + global actions. */
export function buildPaletteItems(
  accounts: Account[],
  runningIds: string[],
  labels: PaletteLabels,
): PaletteItem[] {
  const items: PaletteItem[] = [];
  for (const a of accounts) {
    const running = runningIds.includes(a.id);
    const meta = [a.group, a.note, ...a.tags].filter(Boolean).join(" ");
    items.push({
      id: `${running ? "focus" : "open"}:${a.id}`,
      action: running ? "focus" : "open",
      accountId: a.id,
      title: `${running ? labels.focus : labels.open} ${a.name}`,
      subtitle: running ? labels.running : labels.idle,
      keywords: `${a.name} ${meta} open focus 打开 聚焦`,
    });
    if (running) {
      items.push({
        id: `close:${a.id}`, action: "close", accountId: a.id,
        title: `${labels.closeWindow} ${a.name}`, subtitle: labels.running,
        keywords: `${a.name} ${meta} close 关闭`,
      });
    }
    items.push({
      id: `rename:${a.id}`, action: "rename", accountId: a.id,
      title: `${labels.rename} ${a.name}`, subtitle: a.group,
      keywords: `${a.name} ${meta} rename edit 改名 重命名 编辑`,
    });
  }
  items.push(
    { id: "settings", action: "settings", accountId: null, title: labels.settings, subtitle: "", keywords: "settings 设置 preferences" },
    { id: "add", action: "add", accountId: null, title: labels.addAccount, subtitle: "", keywords: "add new account 添加账号 新建" },
    { id: "dashboard", action: "dashboard", accountId: null, title: labels.dashboard, subtitle: "", keywords: "dashboard home 仪表盘 首页" },
    { id: "accounts", action: "accounts", accountId: null, title: labels.accounts, subtitle: "", keywords: "accounts list 账号列表" },
  );
  return items;
}

/**
 * Keyword filter: every whitespace-separated token must appear in the
 * item's searchable text. Title matches rank above keyword-only matches;
 * original order is kept within a rank. Empty query returns everything.
 */
export function filterPaletteItems(items: PaletteItem[], query: string): PaletteItem[] {
  const tokens = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  if (tokens.length === 0) return items;
  const scored: { item: PaletteItem; rank: number; index: number }[] = [];
  items.forEach((item, index) => {
    const title = item.title.toLowerCase();
    const haystack = `${title} ${item.subtitle.toLowerCase()} ${item.keywords.toLowerCase()}`;
    if (!tokens.every((tok) => haystack.includes(tok))) return;
    const rank = tokens.every((tok) => title.includes(tok)) ? 0 : 1;
    scored.push({ item, rank, index });
  });
  return scored
    .sort((a, b) => a.rank - b.rank || a.index - b.index)
    .map((s) => s.item);
}

/** Next selection index for ArrowUp/ArrowDown, wrapping around. */
export function moveSelection(current: number, delta: number, length: number): number {
  if (length <= 0) return 0;
  return ((current + delta) % length + length) % length;
}
