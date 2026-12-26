/** MCP configuration management (v0.11.0).
 *
 * Configuration only: MultipleMuse never connects to an MCP server
 * and never executes a configured command. A config can be kept in
 * the local library or "saved into" a Muse account by filling a
 * chat message asking that Muse to set it up — secrets are always
 * redacted from chat text, call phrases, copies and backups.
 */
import type { McpConfig } from "./types";

export const MAX_MCP_BYTES = 256 * 1024;
export const SECRET_PLACEHOLDER = "<请在该账号的安全入口填写>";

const SECRET_KEY = /key|token|secret|password|passwd|authorization|auth|credential|private|session|cookie/i;

export function isSecretKey(key: string): boolean {
  return SECRET_KEY.test(key);
}

/** Fixed mask: reveals neither head/tail nor length. */
export function maskSecret(value: string): string {
  return value ? "••••••••" : "";
}

export interface McpDraft {
  name: string;
  transport: "stdio" | "http" | "sse";
  command: string;
  args: string[];
  url: string;
  env: Record<string, string>;
  headers: Record<string, string>;
}

export function validateMcpDraft(d: McpDraft): string | null {
  if (!d.name.trim()) return "名称必填";
  if (d.transport === "stdio" && !d.command.trim()) return "stdio 传输必须填写 command";
  if (d.transport === "http" || d.transport === "sse") {
    if (!d.url.trim()) return `${d.transport} 传输必须填写 url`;
    let url: URL;
    try { url = new URL(d.url.trim()); } catch { return "url 格式不正确"; }
    const local = url.hostname === "localhost" || url.hostname === "127.0.0.1";
    if (url.protocol !== "https:" && !(local && url.protocol === "http:")) {
      return "url 必须是 https（本地 http://localhost 例外）";
    }
  }
  return null;
}

function asRecord(v: unknown): Record<string, unknown> | null {
  return v && typeof v === "object" && !Array.isArray(v)
    ? (v as Record<string, unknown>) : null;
}

function stringRecord(v: unknown): Record<string, string> {
  const rec = asRecord(v);
  if (!rec) return {};
  const out: Record<string, string> = {};
  for (const [k, value] of Object.entries(rec)) {
    if (typeof value === "string" || typeof value === "number" || typeof value === "boolean") {
      out[k] = String(value);
    }
  }
  return out;
}

function draftFromServer(name: string, raw: unknown): McpDraft {
  const rec = asRecord(raw) ?? {};
  const url = typeof rec.url === "string" ? rec.url : "";
  const type = typeof rec.type === "string" ? rec.type.toLowerCase() : "";
  const transport: McpDraft["transport"] =
    type === "sse" ? "sse" : type === "http" || url ? "http" : "stdio";
  return {
    name,
    transport,
    command: typeof rec.command === "string" ? rec.command : "",
    args: Array.isArray(rec.args) ? rec.args.map(String) : [],
    url,
    env: stringRecord(rec.env),
    headers: stringRecord(rec.headers),
  };
}

/** Parse {"mcpServers": {...}} or a single server object. */
export function parseMcpJson(text: string): { drafts: McpDraft[] } | { error: string } {
  if (new TextEncoder().encode(text).length > MAX_MCP_BYTES) {
    return { error: `配置超过 ${MAX_MCP_BYTES / 1024}KB 上限` };
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch (e) {
    return { error: `JSON 解析失败：${e instanceof Error ? e.message : String(e)}` };
  }
  const root = asRecord(parsed);
  if (!root) return { error: "配置必须是 JSON 对象" };
  const servers = asRecord(root.mcpServers);
  const drafts: McpDraft[] = [];
  if (servers) {
    for (const [name, raw] of Object.entries(servers)) {
      drafts.push(draftFromServer(name, raw));
    }
    if (drafts.length === 0) return { error: "mcpServers 为空" };
  } else if (root.command || root.url || root.type) {
    const name = typeof root.name === "string" ? root.name : "mcp-server";
    drafts.push(draftFromServer(name, root));
  } else {
    return { error: "未找到 mcpServers 或单个服务器配置（command/url）" };
  }
  for (const draft of drafts) {
    const problem = validateMcpDraft(draft);
    if (problem) return { error: `「${draft.name}」${problem}` };
  }
  return { drafts };
}

/** Common MCP config locations in a repo, best first. */
export function candidateMcpPaths(paths: string[]): string[] {
  const wanted = [
    "mcp.json", ".mcp.json", ".cursor/mcp.json",
    "claude_desktop_config.json", ".vscode/mcp.json",
  ];
  const rank = (p: string): number | null => {
    const i = wanted.indexOf(p);
    if (i >= 0) return i;
    if (/(^|\/)(mcp|claude_desktop_config)\.json$/i.test(p)) return wanted.length;
    return null;
  };
  return paths
    .map((p) => ({ p, r: rank(p) }))
    .filter((x): x is { p: string; r: number } => x.r !== null)
    .sort((a, b) => a.r - b.r || a.p.localeCompare(b.p))
    .map((x) => x.p);
}

/**
 * Redaction policy (v0.12, audit-hardened): default-deny.
 * env/headers values are ALL redacted except a small whitelist of
 * known non-sensitive keys; command/args/url are scrubbed token by
 * token (env assignments, --flag=value, --flag value, -H headers,
 * Authorization: Bearer, URL userinfo + sensitive query params,
 * known token formats). A placeholder / ${VAR} reference is not a
 * secret and passes through. This is the ONLY form that may leave
 * the local library: chat, call phrases, copies, previews, backups.
 */
const NON_SENSITIVE_ENV = new Set([
  "region", "node_env", "env", "environment", "stage", "lang",
  "language", "locale", "tz", "timezone", "log_level", "debug",
  "port", "country",
]);
const NON_SENSITIVE_HEADERS = new Set([
  "content-type", "accept", "user-agent", "x-api-version",
  "api-version", "anthropic-version",
]);

function isPlaceholderRef(value: string): boolean {
  const v = value.trim();
  return v === "" || v === SECRET_PLACEHOLDER
    || /^\$\{[A-Za-z_][A-Za-z0-9_]*\}$/.test(v)
    || /^\$[A-Za-z_][A-Za-z0-9_]*$/.test(v);
}

const TOKEN_FORMATS: RegExp[] = [
  /\bsk-[A-Za-z0-9_-]{8,}\b/g,
  /\bgh[pousr]_[A-Za-z0-9]{8,}\b/g,
  /\bgithub_pat_[A-Za-z0-9_]{8,}\b/g,
  /\bxox[baprs]-[A-Za-z0-9-]{8,}\b/g,
  /\bAKIA[0-9A-Z]{12,}\b/g,
  /\bAIza[A-Za-z0-9_-]{10,}\b/g,
  /\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{4,}\.[A-Za-z0-9_-]{4,}\b/g,
];

/** Scrub secret patterns embedded anywhere inside a text fragment. */
export function scrubSecretText(text: string): string {
  let out = text;
  out = out.replace(/\b(Bearer|Basic)\s+[A-Za-z0-9._~+/=-]+/gi, `$1 ${SECRET_PLACEHOLDER}`);
  for (const re of TOKEN_FORMATS) out = out.replace(re, SECRET_PLACEHOLDER);
  // key=value / key: value with a secret-looking key, anywhere in text
  out = out.replace(
    /([A-Za-z][A-Za-z0-9_-]*(?:key|token|secret|password|passwd|auth|credential|session|cookie)[A-Za-z0-9_-]*\s*[:=]\s*)("[^"]*"|'[^']*'|\S+)/gi,
    `$1${SECRET_PLACEHOLDER}`,
  );
  // URL userinfo anywhere in text: scheme://user:pass@host
  out = out.replace(/([a-z][a-z0-9+.-]*:\/\/)[^/@\s]+@/gi, `$1${SECRET_PLACEHOLDER}@`);
  return out;
}

const SENSITIVE_QUERY = /key|token|secret|password|passwd|auth|credential|session|cookie|signature|^sig$|^code$/i;

/** URL with userinfo removed, sensitive query values redacted,
 * fragment dropped, and token-looking path segments masked. */
export function redactUrl(raw: string): string {
  const value = raw.trim();
  if (!value) return value;
  let url: URL;
  try {
    url = new URL(value);
  } catch {
    return scrubSecretText(value);
  }
  url.username = "";
  url.password = "";
  url.hash = "";
  for (const key of [...url.searchParams.keys()]) {
    const v = url.searchParams.get(key) ?? "";
    if (SENSITIVE_QUERY.test(key) && !isPlaceholderRef(v)) {
      url.searchParams.set(key, SECRET_PLACEHOLDER);
    } else {
      url.searchParams.set(key, scrubSecretText(v));
    }
  }
  const segments = url.pathname.split("/");
  url.pathname = segments.map((seg, i) => {
    const prev = (segments[i - 1] ?? "").toLowerCase();
    if (isSecretKey(prev) && seg) return SECRET_PLACEHOLDER;
    // Long opaque path segment (mixed alnum/-/_ , 24+ chars) is
    // treated as an embedded token, not a resource name.
    if (seg.length >= 24 && /^[A-Za-z0-9_-]+$/.test(seg)
      && /[0-9]/.test(seg) && /[A-Za-z]/.test(seg)) return SECRET_PLACEHOLDER;
    return seg;
  }).join("/");
  return url.toString();
}

function redactHeaderValue(name: string, value: string): string {
  if (isPlaceholderRef(value)) return value;
  if (NON_SENSITIVE_HEADERS.has(name.trim().toLowerCase())) {
    return scrubSecretText(value);
  }
  return SECRET_PLACEHOLDER;
}

/** "Name: value" header fragment (from -H / --header). */
function redactHeaderFragment(fragment: string): string {
  const m = fragment.match(/^([^:=]{1,64})\s*[:=]\s*(.*)$/);
  if (!m) return scrubSecretText(fragment);
  return `${m[1].trim()}: ${redactHeaderValue(m[1], m[2])}`;
}

function redactEnvAssignment(fragment: string): string {
  const m = fragment.match(/^([A-Za-z_][A-Za-z0-9_]*)=(.*)$/);
  if (!m) return scrubSecretText(fragment);
  if (isPlaceholderRef(m[2])) return fragment;
  if (NON_SENSITIVE_ENV.has(m[1].toLowerCase())) {
    return `${m[1]}=${scrubSecretText(m[2])}`;
  }
  return `${m[1]}=${SECRET_PLACEHOLDER}`;
}

function redactRecord(
  rec: Record<string, string>,
  whitelist: Set<string>,
): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [k, v] of Object.entries(rec)) {
    if (isPlaceholderRef(v)) out[k] = v;
    else if (whitelist.has(k.trim().toLowerCase())) out[k] = scrubSecretText(v);
    else out[k] = SECRET_PLACEHOLDER;
  }
  return out;
}

const HEADER_FLAGS = new Set(["h", "header", "headers"]);
const ENV_FLAGS = new Set(["e", "env"]);
const SECRET_FLAGS = /key|token|secret|password|passwd|authorization|auth|credential|private|session|cookie|bearer/i;

function flagName(arg: string): string | null {
  const m = arg.match(/^--?([A-Za-z][A-Za-z0-9_-]*)$/);
  return m ? m[1].toLowerCase() : null;
}

/** Token-level args redaction. */
export function redactArgs(args: string[]): string[] {
  const out: string[] = [];
  let pending: "secret" | "header" | "env" | "auth-value" | null = null;
  for (const arg of args) {
    if (pending === "secret") {
      out.push(isPlaceholderRef(arg) ? arg : SECRET_PLACEHOLDER);
      pending = null;
      continue;
    }
    if (pending === "header") {
      out.push(redactHeaderFragment(arg));
      pending = null;
      continue;
    }
    if (pending === "env") {
      out.push(redactEnvAssignment(arg));
      pending = null;
      continue;
    }
    if (pending === "auth-value") {
      // Previous token was "Authorization:" — this token is the
      // scheme and/or credential ("Bearer" then the token itself).
      if (/^(bearer|basic)$/i.test(arg)) {
        out.push(arg);
        pending = "secret";
      } else {
        out.push(isPlaceholderRef(arg) ? arg : SECRET_PLACEHOLDER);
        pending = null;
      }
      continue;
    }
    // -HAuthorization: Bearer x  (combined short flag)
    const combinedH = arg.match(/^-H(.+)$/);
    if (combinedH && /[:=]/.test(combinedH[1])) {
      out.push(`-H${redactHeaderFragment(combinedH[1])}`);
      continue;
    }
    // --flag=value / -flag=value
    const eq = arg.match(/^(--?[A-Za-z][A-Za-z0-9_-]*)=(.*)$/);
    if (eq) {
      const name = eq[1].replace(/^--?/, "").toLowerCase();
      const value = eq[2];
      if (HEADER_FLAGS.has(name)) out.push(`${eq[1]}=${redactHeaderFragment(value)}`);
      else if (ENV_FLAGS.has(name)) out.push(`${eq[1]}=${redactEnvAssignment(value)}`);
      else if (SECRET_FLAGS.test(name)) {
        out.push(`${eq[1]}=${isPlaceholderRef(value) ? value : SECRET_PLACEHOLDER}`);
      } else if (/url|endpoint|host|server/i.test(name) && value.includes("://")) {
        out.push(`${eq[1]}=${redactUrl(value)}`);
      } else out.push(`${eq[1]}=${scrubSecretText(value)}`);
      continue;
    }
    // Bare flag whose value follows in the next token.
    const flag = flagName(arg);
    if (flag) {
      if (HEADER_FLAGS.has(flag)) pending = "header";
      else if (ENV_FLAGS.has(flag)) pending = "env";
      else if (SECRET_FLAGS.test(flag)) pending = "secret";
      out.push(arg);
      continue;
    }
    // "Authorization:" as its own token; value follows.
    if (/^['"]?authorization:$/i.test(arg)) {
      out.push(arg);
      pending = "auth-value";
      continue;
    }
    // Env assignment token: API_KEY=... (default-deny unless whitelist)
    if (/^[A-Za-z_][A-Za-z0-9_]*=/.test(arg)) {
      out.push(redactEnvAssignment(arg));
      continue;
    }
    // Header fragment token: "X-Api-Key: ..." / "Authorization: Bearer ..."
    const headerFrag = arg.match(/^['"]?([A-Za-z][A-Za-z0-9-]*)\s*:\s*(.+?)['"]?$/);
    if (headerFrag && (isSecretKey(headerFrag[1])
      || NON_SENSITIVE_HEADERS.has(headerFrag[1].toLowerCase()))) {
      out.push(redactHeaderFragment(arg));
      continue;
    }
    if (arg.includes("://")) {
      out.push(redactUrl(arg));
      continue;
    }
    out.push(scrubSecretText(arg));
  }
  return out;
}

/** Command string may be a whole shell line ("API_KEY=x npx srv
 * --token y -H 'Authorization: Bearer z'"): scrub token by token,
 * preserving the original spacing. */
export function redactCommand(command: string): string {
  if (!command.trim()) return command;
  // Quoted fragments first: tokenizing would split them apart.
  command = command.replace(
    /(['"])([A-Za-z][A-Za-z0-9-]*)\s*:\s*[^'"]*\1/g,
    (whole, quote: string, name: string) =>
      isSecretKey(name) || !NON_SENSITIVE_HEADERS.has(name.toLowerCase())
        ? `${quote}${name}: ${SECRET_PLACEHOLDER}${quote}` : whole,
  );
  command = command.replace(
    /\b([A-Za-z_][A-Za-z0-9_]*)=("[^"]*"|'[^']*')/g,
    (whole, name: string) =>
      NON_SENSITIVE_ENV.has(name.toLowerCase()) ? whole : `${name}=${SECRET_PLACEHOLDER}`,
  );
  const tokens = command.split(/(\s+)/);
  const words = tokens.filter((t) => t.trim() !== "");
  const redacted = redactArgs(words);
  let i = 0;
  return tokens.map((t) => (t.trim() === "" ? t : redacted[i++])).join("");
}

/** Field-wise redacted copy (structure preserved) — used by the
 * backup path, where the config shape must survive. */
export function redactMcpFields<T extends McpDraft>(config: T): T {
  return {
    ...config,
    command: redactCommand(config.command),
    args: redactArgs(config.args),
    url: redactUrl(config.url),
    env: redactRecord(config.env, NON_SENSITIVE_ENV),
    headers: redactRecord(config.headers, NON_SENSITIVE_HEADERS),
  };
}

/** Config JSON with every secret value replaced by a placeholder.
 * This is the ONLY form that may leave the local library: chat
 * messages, call phrases, clipboard copies and backups. */
export function redactedMcpJson(config: McpConfig | McpDraft): string {
  const safe = redactMcpFields(config);
  const server: Record<string, unknown> = {};
  if (safe.transport === "stdio") {
    server.command = safe.command;
    if (safe.args.length) server.args = safe.args;
  } else {
    server.type = safe.transport;
    server.url = safe.url;
  }
  if (Object.keys(safe.env).length) server.env = safe.env;
  if (Object.keys(safe.headers).length) server.headers = safe.headers;
  return JSON.stringify({ mcpServers: { [config.name]: server } }, null, 2);
}

export function buildMcpSaveToAccountText(config: McpConfig): string {
  return [
    `请按下面这份 MCP 配置，在你自己的账号里建立对应的自定义 MCP/连接器，名称为「${config.name}」。`,
    `其中密钥已用占位符代替；需要凭据时请走你的安全入口让我填写，不要让我把密钥发在聊天里。配置好后请回复确认。`,
    `\n${redactedMcpJson(config)}`,
  ].join("\n");
}

export function buildMcpCallText(config: McpConfig, mode: "short" | "full"): string {
  if (mode === "short") {
    return `使用已配置的「${config.name}」MCP 处理：\n我的需求：`;
  }
  return `请按以下 MCP 配置（密钥为占位符，需要时走安全入口）使用「${config.name}」处理我的需求：\n\n${redactedMcpJson(config)}\n\n我的需求：`;
}
