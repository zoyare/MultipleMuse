import type { QuotaRecord } from "./types";

/**
 * Suspected cross-recorded quota (v0.12.1 stock check): two accounts
 * whose latest AUTO-read values are identical in both percent and
 * reset text. That can happen legitimately (fresh accounts at 100%),
 * so this only flags for confirmation — it never edits values.
 * Manual records are trusted and never flagged.
 */
export function suspectDuplicateQuotaIds(
  quotas: Record<string, QuotaRecord | undefined>,
): Set<string> {
  const byKey = new Map<string, string[]>();
  for (const [id, q] of Object.entries(quotas)) {
    if (!q || q.source === "manual") continue;
    if (q.remainingPercent == null || !q.resetText) continue;
    // A shared 100% with no usage yet is normal, not suspicious.
    if (q.remainingPercent >= 100) continue;
    const key = `${q.remainingPercent}|${q.resetText}`;
    byKey.set(key, [...(byKey.get(key) ?? []), id]);
  }
  const out = new Set<string>();
  for (const ids of byKey.values()) {
    if (ids.length > 1) ids.forEach((id) => out.add(id));
  }
  return out;
}
