import type { Account, QuotaRecord } from "./types";

export type QuotaLevel = "unknown" | "low" | "mid" | "high";

export function quotaLevel(q: QuotaRecord | undefined): QuotaLevel {
  if (!q || q.remainingPercent == null || !Number.isFinite(q.remainingPercent)) return "unknown";
  if (q.remainingPercent < 20) return "low";
  if (q.remainingPercent < 50) return "mid";
  return "high";
}

/** Account with the lowest known remaining quota, for the summary bar. */
export function lowestQuotaAccount(
  accounts: Account[],
  quotas: Record<string, QuotaRecord>,
): { account: Account; percent: number } | null {
  let best: { account: Account; percent: number } | null = null;
  for (const account of accounts) {
    const p = quotas[account.id]?.remainingPercent;
    if (p == null || !Number.isFinite(p)) continue;
    if (!best || p < best.percent) best = { account, percent: p };
  }
  return best;
}

/** v0.10.2: only normalized quota fragments may be displayed
 * (e.g. "重置：2027年1月2日 11:54", "额外额度剩余 40亿词元").
 * Anything longer / sentence-like is legacy page text that leaked
 * into storage before the parser was tightened — never render it. */
export function cleanQuotaText(v: string | null | undefined): string | null {
  if (!v) return null;
  const text = v.trim();
  if (!text || text.length > 40) return null;
  if (!/\d/.test(text)) return null;
  if (!/重置|reset|额外|extra/i.test(text)) return null;
  if (/助手|回传|消息|说要|请查|查询时间/.test(text)) return null;
  return text;
}

/** Clamp a percent for bar widths / display: finite, 0-100. */
export function clampPercent(p: number | null | undefined): number {
  if (p == null || !Number.isFinite(p)) return 0;
  return Math.min(100, Math.max(0, p));
}

export function formatPercent(p: number): string {
  return `${Math.round(p)}%`;
}

/**
 * Low-quota judgement (P1-2): known remaining strictly below the user's
 * threshold. Unknown quota is never "low" — we don't guess.
 */
export function isLowQuota(q: QuotaRecord | undefined, threshold: number): boolean {
  if (!q || q.remainingPercent == null || !Number.isFinite(q.remainingPercent)) return false;
  return q.remainingPercent < threshold;
}

/** All accounts currently below the threshold, lowest first. */
export function lowQuotaAccounts(
  accounts: Account[],
  quotas: Record<string, QuotaRecord>,
  threshold: number,
): { account: Account; percent: number }[] {
  return accounts
    .filter((a) => isLowQuota(quotas[a.id], threshold))
    .map((a) => ({ account: a, percent: quotas[a.id].remainingPercent as number }))
    .sort((x, y) => x.percent - y.percent);
}

/** quotaStatus wire format: "<reason>@<attempt ms>". */
export function parseQuotaStatus(status: string | undefined): { reason: string; at: number | null } {
  if (!status) return { reason: "", at: null };
  const [reason, atText] = status.split("@");
  const at = atText ? Number(atText) : NaN;
  return { reason, at: Number.isFinite(at) ? at : null };
}

export function isQuotaRefreshing(status: string | undefined): boolean {
  return parseQuotaStatus(status).reason === "refreshing";
}

export function clampThreshold(v: number): number {
  if (!Number.isFinite(v)) return 20;
  return Math.min(100, Math.max(0, Math.round(v)));
}
