import type { Account, OpenMode } from "./types";

/**
 * Backup format (stage 3, P1-6): account *metadata only* — never any
 * credential, cookie or profile data. Imported accounts get fresh ids and
 * fresh profiles, so the user signs in again after importing.
 * Stage 4 (P2-2): the per-account proxyUrl is deliberately NOT part of
 * the backup (it may contain a proxy password). A proxyUrl field in an
 * imported file is ignored here and on the Rust side.
 */
export interface BackupAccount {
  name: string;
  note: string;
  color: string;
  group: string;
  tags: string[];
  openMode: OpenMode;
  createdAt: number | null;
}

export interface BackupFile {
  app: "MultipleMuse";
  kind: "account-backup";
  version: 1;
  exportedAt: number;
  accounts: BackupAccount[];
  groups: string[];
  importedSkillsCount: number;
  mcpConfigsCount: number;
}

export type DuplicateMode = "skip" | "rename";

const MAX_ACCOUNTS = 200;

function asString(v: unknown, fallback = ""): string {
  return typeof v === "string" ? v : fallback;
}

/**
 * Validate + normalize a backup JSON text. Throws an Error with a
 * user-readable (Chinese) message on any structural problem; the Rust side
 * re-validates the same rules before writing anything.
 */
export function parseBackup(text: string): BackupFile {
  let raw: unknown;
  try {
    raw = JSON.parse(text);
  } catch {
    throw new Error("备份内容不是有效的 JSON");
  }
  if (!raw || typeof raw !== "object") throw new Error("备份格式不正确");
  const obj = raw as Record<string, unknown>;
  if (obj.kind !== undefined && obj.kind !== "account-backup") {
    throw new Error("这不是 MultipleMuse 账号备份文件");
  }
  if (typeof obj.version === "number" && obj.version > 1) {
    throw new Error(`备份版本 ${obj.version} 高于当前支持的版本 1，请升级 MultipleMuse`);
  }
  if (!Array.isArray(obj.accounts)) throw new Error("备份缺少 accounts 列表");
  if (obj.accounts.length > MAX_ACCOUNTS) throw new Error(`备份账号过多（最多 ${MAX_ACCOUNTS} 个）`);

  const accounts: BackupAccount[] = obj.accounts.map((entry, i) => {
    if (!entry || typeof entry !== "object") throw new Error(`第 ${i + 1} 个账号格式不正确`);
    const a = entry as Record<string, unknown>;
    const name = asString(a.name).trim();
    if (!name) throw new Error(`第 ${i + 1} 个账号名称为空`);
    if (name.length > 40) throw new Error(`账号「${name.slice(0, 12)}…」名称太长（最多 40 字）`);
    const tags = Array.isArray(a.tags)
      ? a.tags.filter((t): t is string => typeof t === "string").map((t) => t.trim()).filter(Boolean).slice(0, 8)
      : [];
    return {
      name,
      note: asString(a.note).trim().slice(0, 200),
      color: asString(a.color, "#7c5cff") || "#7c5cff",
      group: asString(a.group).trim().slice(0, 30),
      tags,
      openMode: a.openMode === "external" ? "external" : "embedded",
      createdAt: typeof a.createdAt === "number" ? a.createdAt : null,
    };
  });

  const groups = Array.isArray(obj.groups)
    ? obj.groups.filter((g): g is string => typeof g === "string").map((g) => g.trim()).filter(Boolean)
    : [];
  return {
    app: "MultipleMuse",
    kind: "account-backup",
    version: 1,
    exportedAt: typeof obj.exportedAt === "number" ? obj.exportedAt : 0,
    accounts,
    groups,
    importedSkillsCount: Array.isArray(obj.importedSkills) ? obj.importedSkills.length : 0,
    mcpConfigsCount: Array.isArray(obj.mcpConfigs) ? obj.mcpConfigs.length : 0,
  };
}

/**
 * Preview how an import would resolve name clashes against existing
 * accounts (and within the backup itself), without changing anything.
 */
export function planImport(
  backup: BackupFile,
  existing: Account[],
  mode: DuplicateMode,
): { toAdd: string[]; skipped: string[]; renamed: { from: string; to: string }[] } {
  const taken = new Set(existing.map((a) => a.name.trim().toLowerCase()));
  const toAdd: string[] = [];
  const skipped: string[] = [];
  const renamed: { from: string; to: string }[] = [];
  for (const account of backup.accounts) {
    const key = account.name.trim().toLowerCase();
    if (!taken.has(key)) {
      taken.add(key);
      toAdd.push(account.name);
    } else if (mode === "skip") {
      skipped.push(account.name);
    } else {
      let n = 2;
      let candidate = `${account.name} (${n})`;
      while (taken.has(candidate.toLowerCase())) {
        n += 1;
        candidate = `${account.name} (${n})`;
      }
      taken.add(candidate.toLowerCase());
      renamed.push({ from: account.name, to: candidate });
      toAdd.push(candidate);
    }
  }
  return { toAdd, skipped, renamed };
}

/**
 * Frontend-side backup redaction (defense in depth): the exported
 * backup JSON is displayed and copyable in the UI, so before it is
 * shown/copied every MCP config inside it is field-redacted and any
 * proxyUrl is stripped, even if a backend build regresses. Throws on
 * unparseable JSON so the caller can refuse to display it at all
 * rather than showing unscrubbed text.
 */
export async function redactBackupJson(text: string): Promise<string> {
  const { redactMcpFields } = await import("./mcpConfig");
  const raw: unknown = JSON.parse(text);
  if (!raw || typeof raw !== "object") return text;
  const obj = raw as Record<string, unknown>;
  if (Array.isArray(obj.accounts)) {
    obj.accounts = obj.accounts.map((entry) => {
      if (!entry || typeof entry !== "object") return entry;
      const { proxyUrl: _dropped, ...rest } = entry as Record<string, unknown>;
      return rest;
    });
  }
  if (Array.isArray(obj.mcpConfigs)) {
    obj.mcpConfigs = obj.mcpConfigs.map((entry) => {
      if (!entry || typeof entry !== "object") return entry;
      const c = entry as Record<string, unknown>;
      const draft = {
        name: typeof c.name === "string" ? c.name : "",
        transport: (c.transport === "http" || c.transport === "sse" ? c.transport : "stdio") as "stdio" | "http" | "sse",
        command: typeof c.command === "string" ? c.command : "",
        args: Array.isArray(c.args) ? c.args.map(String) : [],
        url: typeof c.url === "string" ? c.url : "",
        env: (c.env && typeof c.env === "object" ? c.env : {}) as Record<string, string>,
        headers: (c.headers && typeof c.headers === "object" ? c.headers : {}) as Record<string, string>,
      };
      return { ...c, ...redactMcpFields(draft) };
    });
  }
  return JSON.stringify(obj, null, 2);
}
