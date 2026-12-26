/**
 * Update-check helpers (stage 4, P2-4 framework).
 *
 * The backend (update.rs) queries the GitHub Releases API for the
 * user-configured `owner/repo` and compares the latest release tag with
 * the running version. These pure functions mirror that logic for instant
 * UI feedback; the Rust side is authoritative. No update channel is
 * configured by default, and nothing is downloaded or installed
 * automatically — see docs/自动更新配置.md.
 */

/** Parse "v1.2.3" / "1.2" / "1.2.3-beta" into numeric parts, or null. */
export function parseVersion(value: string): number[] | null {
  const text = value.trim().replace(/^v/i, "");
  if (!text) return null;
  const core = text.split(/[-+]/)[0];
  if (!core) return null;
  const parts = core.split(".");
  const numbers: number[] = [];
  for (const part of parts) {
    if (!/^\d+$/.test(part)) return null;
    numbers.push(Number(part));
  }
  return numbers.length ? numbers : null;
}

/**
 * Compare two versions numerically: -1 if a < b, 0 if equal, 1 if a > b,
 * null if either is unparseable. Missing parts count as 0, so
 * "0.4" == "0.4.0" and "0.10.0" > "0.9.9".
 */
export function compareVersions(a: string, b: string): -1 | 0 | 1 | null {
  const pa = parseVersion(a);
  const pb = parseVersion(b);
  if (!pa || !pb) return null;
  const len = Math.max(pa.length, pb.length);
  for (let i = 0; i < len; i++) {
    const x = pa[i] ?? 0;
    const y = pb[i] ?? 0;
    if (x !== y) return x < y ? -1 : 1;
  }
  return 0;
}

/** True only when `latest` parses and is strictly newer than `current`. */
export function isNewerVersion(current: string, latest: string): boolean {
  return compareVersions(latest, current) === 1;
}

/**
 * Validate a GitHub `owner/repo` slug. Empty = not configured (valid,
 * the check then reports "未配置更新渠道" instead of guessing a repo).
 */
export function validateUpdateRepo(input: string): "invalid" | null {
  const value = input.trim();
  if (!value) return null;
  const parts = value.split("/");
  if (parts.length !== 2) return "invalid";
  const [owner, repo] = parts;
  const okPart = (s: string) =>
    s.length >= 1 && s.length <= 100 &&
    /^[A-Za-z0-9._-]+$/.test(s) &&
    !s.startsWith(".") && !s.startsWith("-") && s !== "." && s !== "..";
  return okPart(owner) && okPart(repo) ? null : "invalid";
}
