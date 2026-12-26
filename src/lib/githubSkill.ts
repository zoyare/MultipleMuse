/** GitHub Skill import (v0.11.0).
 *
 * Network runs in the frontend WebView fetch so it inherits the
 * Windows system proxy / TUN exactly like the account pages (the
 * Rust reqwest client does not read the system proxy). Only
 * https://github.com, raw.githubusercontent.com and api.github.com
 * URLs constructed here are ever fetched; user input is parsed and
 * validated, never fetched verbatim. Imported content is prompt
 * text only — nothing in a Skill is ever executed.
 */
import type { ImportedSkill } from "./types";

export const MAX_SKILL_BYTES = 256 * 1024;

export interface GithubTarget {
  kind: "repo" | "file";
  owner: string;
  repo: string;
  branch: string | null;
  path: string | null;
}

export type GithubParseError = "empty" | "not-github" | "invalid";

const OWNER_REPO = /^[A-Za-z0-9_.-]+$/;

function validPart(s: string): boolean {
  return OWNER_REPO.test(s) && s !== "." && s !== "..";
}

export function parseGithubInput(
  input: string,
): { target: GithubTarget } | { error: GithubParseError } {
  const text = input.trim();
  if (!text) return { error: "empty" };
  // owner/repo shorthand
  if (!text.includes("://") && !text.startsWith("www.")) {
    const parts = text.replace(/\.git$/, "").split("/");
    if (parts.length === 2 && validPart(parts[0]) && validPart(parts[1])) {
      return { target: { kind: "repo", owner: parts[0], repo: parts[1], branch: null, path: null } };
    }
    return { error: "invalid" };
  }
  let url: URL;
  try {
    url = new URL(text);
  } catch {
    return { error: "invalid" };
  }
  if (url.protocol !== "https:" || url.username || url.password || url.port) {
    return { error: "invalid" };
  }
  let seg: string[];
  try {
    // Malformed percent-escapes (e.g. "%zz") must be a parse error,
    // not an unhandled URIError crashing the import flow.
    seg = url.pathname.split("/").filter(Boolean).map(decodeURIComponent);
  } catch {
    return { error: "invalid" };
  }
  if (url.hostname === "github.com" || url.hostname === "www.github.com") {
    if (seg.length < 2 || !validPart(seg[0]) || !validPart(seg[1].replace(/\.git$/, ""))) {
      return { error: "invalid" };
    }
    const owner = seg[0];
    const repo = seg[1].replace(/\.git$/, "");
    if (seg.length === 2) return { target: { kind: "repo", owner, repo, branch: null, path: null } };
    if (seg[2] === "tree" && seg.length >= 4) {
      return { target: { kind: "repo", owner, repo, branch: seg[3], path: null } };
    }
    if ((seg[2] === "blob" || seg[2] === "raw") && seg.length >= 5) {
      return { target: { kind: "file", owner, repo, branch: seg[3], path: seg.slice(4).join("/") } };
    }
    return { error: "invalid" };
  }
  if (url.hostname === "raw.githubusercontent.com") {
    if (seg.length < 4 || !validPart(seg[0]) || !validPart(seg[1])) return { error: "invalid" };
    return { target: { kind: "file", owner: seg[0], repo: seg[1], branch: seg[2], path: seg.slice(3).join("/") } };
  }
  if (url.hostname === "api.github.com") {
    // /repos/{owner}/{repo}/contents/{path}?ref={branch}
    if (seg[0] === "repos" && seg.length >= 5 && seg[3] === "contents"
      && validPart(seg[1]) && validPart(seg[2])) {
      return {
        target: {
          kind: "file", owner: seg[1], repo: seg[2],
          branch: url.searchParams.get("ref"), path: seg.slice(4).join("/"),
        },
      };
    }
    return { error: "invalid" };
  }
  return { error: "not-github" };
}

/** SKILL.md locations, best first: root, .muse/skills/*, skills/*, any *. */
export function candidateSkillPaths(paths: string[]): string[] {
  const rank = (p: string): number | null => {
    if (p === "SKILL.md") return 0;
    if (/^\.Muse\/skills\/[^/]+\/SKILL\.md$/i.test(p)) return 1;
    if (/^skills\/[^/]+\/SKILL\.md$/.test(p)) return 2;
    if (/(^|\/)SKILL\.md$/.test(p)) return 3;
    return null;
  };
  return paths
    .map((p) => ({ p, r: rank(p) }))
    .filter((x): x is { p: string; r: number } => x.r !== null)
    .sort((a, b) => a.r - b.r || a.p.localeCompare(b.p))
    .map((x) => x.p);
}

export interface ParsedSkill {
  name: string;
  description: string;
  content: string;
}

/** YAML frontmatter name/description; fallbacks: first heading, dir name. */
export function parseSkillMarkdown(content: string, fallbackName: string): ParsedSkill {
  let name = "";
  let description = "";
  let body = content;
  const fm = content.match(/^---\r?\n([\s\S]*?)\r?\n---\r?\n?/);
  if (fm) {
    body = content.slice(fm[0].length);
    for (const line of fm[1].split(/\r?\n/)) {
      const m = line.match(/^(name|description)\s*:\s*(.*)$/i);
      if (m) {
        const value = m[2].trim().replace(/^["']|["']$/g, "");
        if (m[1].toLowerCase() === "name") name = value;
        else description = value;
      }
    }
  }
  if (!name) {
    const heading = body.match(/^#\s+(.+)$/m);
    name = heading ? heading[1].trim() : fallbackName;
  }
  return { name: name.slice(0, 80), description: description.slice(0, 300), content: body.trim() };
}

export type Fetcher = (url: string, init?: RequestInit) => Promise<Response>;

export const GITHUB_FETCH_TIMEOUT_MS = 15_000;

export interface GithubFetchOptions {
  /** Caller cancellation (cancel button); combined with the timeout. */
  signal?: AbortSignal;
  timeoutMs?: number;
  /** Called when the git-trees response was truncated by GitHub, so
   * the candidate list may be incomplete — the UI must say so. */
  onTruncated?: () => void;
}

export class GithubSkillError extends Error {
  constructor(
    public code: "rate-limit" | "not-found" | "too-large" | "no-skill"
      | "network" | "http" | "timeout" | "aborted",
    message: string,
  ) {
    super(message);
  }
}

/** Recovery time from Retry-After / X-RateLimit-Reset, if present. */
export function rateLimitRecovery(headers: Headers, now = Date.now()): Date | null {
  const retryAfter = headers.get("retry-after");
  if (retryAfter) {
    const seconds = Number(retryAfter);
    if (Number.isFinite(seconds) && seconds >= 0) return new Date(now + seconds * 1000);
    const date = Date.parse(retryAfter);
    if (Number.isFinite(date)) return new Date(date);
  }
  const reset = Number(headers.get("x-ratelimit-reset"));
  if (Number.isFinite(reset) && reset > 0) return new Date(reset * 1000);
  return null;
}

async function fetchAndRead<T>(
  fetcher: Fetcher,
  url: string,
  accept: string,
  opts: GithubFetchOptions,
  read: (res: Response) => Promise<T>,
): Promise<T> {
  const timeoutMs = opts.timeoutMs ?? GITHUB_FETCH_TIMEOUT_MS;
  const controller = new AbortController();
  let timedOut = false;
  const timer = setTimeout(() => { timedOut = true; controller.abort(); }, timeoutMs);
  const onExternalAbort = () => controller.abort();
  if (opts.signal?.aborted) controller.abort();
  else opts.signal?.addEventListener("abort", onExternalAbort, { once: true });
  try {
    let res: Response;
    try {
      res = await fetcher(url, { headers: { accept }, signal: controller.signal });
    } catch (e) {
      if (timedOut) {
        throw new GithubSkillError("timeout",
          `GitHub 请求超时（${Math.round(timeoutMs / 1000)} 秒无响应），已取消，可重试。/ GitHub request timed out after ${Math.round(timeoutMs / 1000)}s and was cancelled; you can retry.`);
      }
      if (opts.signal?.aborted || (e instanceof Error && e.name === "AbortError")) {
        throw new GithubSkillError("aborted", "已取消导入。/ Import cancelled.");
      }
      throw new GithubSkillError("network", `网络请求失败（检查系统代理/TUN 后重试）：${String(e)}`);
    }
    if (res.status === 403 || res.status === 429) {
      const recovery = rateLimitRecovery(res.headers);
      const when = recovery
        ? `预计 ${recovery.toLocaleString()} 后恢复（Retry-After/X-RateLimit-Reset）。`
        : "稍后再试。";
      throw new GithubSkillError("rate-limit",
        `GitHub API 未认证限流（每小时 60 次）。${when}也可以直接粘贴 SKILL.md 的 blob/raw 链接导入（走 raw 域，不占 API 限流）。/ GitHub API rate limit (60/hr unauthenticated); a blob/raw SKILL.md link bypasses it via the raw domain.`);
    }
    if (res.status === 404) {
      throw new GithubSkillError("not-found",
        "找不到该仓库/文件。私有仓库不支持（不会索要 token），请确认是公开仓库且地址正确。");
    }
    if (!res.ok) throw new GithubSkillError("http", `GitHub 返回 HTTP ${res.status}`);
    return await read(res);
  } finally {
    clearTimeout(timer);
    opts.signal?.removeEventListener("abort", onExternalAbort);
  }
}

interface TreeResponse { tree?: { path: string; type: string }[]; truncated?: boolean }

async function fetchTreePaths(
  target: GithubTarget, fetcher: Fetcher, opts: GithubFetchOptions,
): Promise<string[]> {
  const ref = target.branch ?? "HEAD";
  const url = `https://api.github.com/repos/${target.owner}/${target.repo}/git/trees/${encodeURIComponent(ref)}?recursive=1`;
  const data = await fetchAndRead(fetcher, url, "application/vnd.github+json", opts,
    (res) => res.json() as Promise<TreeResponse>);
  if (data.truncated) opts.onTruncated?.();
  return (data.tree ?? []).filter((t) => t.type === "blob").map((t) => t.path);
}

/**
 * File content URL. With a known branch, go straight to
 * raw.githubusercontent.com (no API rate limit); only an unknown
 * branch (repo root, HEAD) or a slashy branch name needs the
 * contents API.
 */
export function repoFileUrl(target: GithubTarget, path: string): string {
  const encodedPath = path.split("/").map(encodeURIComponent).join("/");
  if (target.branch && !target.branch.includes("/")) {
    return `https://raw.githubusercontent.com/${target.owner}/${target.repo}/${encodeURIComponent(target.branch)}/${encodedPath}`;
  }
  const ref = target.branch ?? "HEAD";
  return `https://api.github.com/repos/${target.owner}/${target.repo}/contents/${encodedPath}?ref=${encodeURIComponent(ref)}`;
}

async function fetchFileText(
  target: GithubTarget, path: string, fetcher: Fetcher, opts: GithubFetchOptions,
): Promise<string> {
  const text = await fetchAndRead(fetcher, repoFileUrl(target, path),
    "application/vnd.github.raw+json", opts, (res) => res.text());
  if (new TextEncoder().encode(text).length > MAX_SKILL_BYTES) {
    throw new GithubSkillError("too-large", `文件超过 ${MAX_SKILL_BYTES / 1024}KB 上限，已拒绝导入。`);
  }
  return text;
}

/** List SKILL.md candidates in a repo via the git trees API. */
export async function listSkillCandidates(
  target: GithubTarget, fetcher: Fetcher = fetch, opts: GithubFetchOptions = {},
): Promise<string[]> {
  if (target.kind === "file" && target.path) return [target.path];
  const candidates = candidateSkillPaths(await fetchTreePaths(target, fetcher, opts));
  if (candidates.length === 0) {
    throw new GithubSkillError("no-skill",
      "该仓库里没找到 SKILL.md（查过根目录、skills/*/、.muse/skills/*/）。可以直接粘贴 SKILL.md 的链接。");
  }
  return candidates;
}

export interface FetchedSkill extends ParsedSkill {
  sourceUrl: string;
  sourcePath: string;
  bytes: number;
}

export async function fetchSkill(
  target: GithubTarget, path: string, fetcher: Fetcher = fetch,
  opts: GithubFetchOptions = {},
): Promise<FetchedSkill> {
  const text = await fetchFileText(target, path, fetcher, opts);
  const bytes = new TextEncoder().encode(text).length;
  const dirName = path.split("/").slice(-2, -1)[0] ?? target.repo;
  const parsed = parseSkillMarkdown(text, dirName === "" ? target.repo : dirName);
  return {
    ...parsed,
    sourceUrl: `https://github.com/${target.owner}/${target.repo}`,
    sourcePath: path,
    bytes,
  };
}

export function findDuplicate(
  skills: ImportedSkill[], sourceUrl: string, sourcePath: string,
): ImportedSkill | undefined {
  return skills.find((s) => s.sourceUrl === sourceUrl && s.sourcePath === sourcePath);
}

/** Structured prompt filled into the chat input (never auto-sent). */
export function buildSkillFillText(skill: ImportedSkill, mode: "short" | "full"): string {
  if (mode === "short") {
    return `使用你已保存的「${skill.name}」Skill 处理：\n我的需求：`;
  }
  return `请按以下 Skill 工作：${skill.name}\n\n${skill.content}\n\n我的需求：`;
}

/** Message asking that account's Muse to save the skill itself.
 * MultipleMuse has no API into a Muse account's skill system; this
 * goes through chat and the user sends it after confirming. */
export function buildSaveToAccountText(skill: ImportedSkill): string {
  return [
    `请把下面这个 Skill 保存到你自己的记忆/自定义 Skill 中，名称为「${skill.name}」，`,
    `之后我提到这个名称时请按它工作。保存好后请回复确认。`,
    skill.description ? `\n描述：${skill.description}` : "",
    `\n--- Skill 正文开始 ---\n${skill.content}\n--- Skill 正文结束 ---`,
  ].join("");
}

export function skillBoundTo(skill: ImportedSkill, accountId: string): boolean {
  return skill.boundAccountIds.includes(accountId);
}

export function skillSaveMark(skill: ImportedSkill, accountId: string) {
  return skill.saveMarks.find((m) => m.accountId === accountId);
}

/** All blob paths in a repo (for MCP config discovery). */
export async function listRepoTreePaths(
  target: GithubTarget, fetcher: Fetcher = fetch, opts: GithubFetchOptions = {},
): Promise<string[]> {
  return fetchTreePaths(target, fetcher, opts);
}

export async function fetchRepoFileText(
  target: GithubTarget, path: string, fetcher: Fetcher = fetch,
  opts: GithubFetchOptions = {},
): Promise<string> {
  return fetchFileText(target, path, fetcher, opts);
}
