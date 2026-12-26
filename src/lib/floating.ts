import type { Account, QuotaRecord } from "./types";
import { quotaLevel, type QuotaLevel } from "./quota";

/**
 * Floating quota window data selection (stage 4, P2-1). Pure logic so the
 * ordering/lowest rules are unit-tested without a Tauri window.
 */

export interface FloatingRow {
  account: Account;
  /** Known remaining percent, or null when unknown (never fabricated). */
  percent: number | null;
  level: QuotaLevel;
  running: boolean;
  /** True for the single account with the lowest known quota. */
  isLowest: boolean;
  /** True for the most recently focused account (switcher highlight). */
  isCurrent: boolean;
}

/**
 * Rows for the floating window: accounts with a known quota first,
 * lowest remaining first (the one needing attention is on top), then
 * unknown-quota accounts in their normal account order.
 */
export function floatingRows(
  accounts: Account[],
  quotas: Record<string, QuotaRecord>,
  runningIds: string[],
  currentAccountId?: string | null,
): FloatingRow[] {
  const rows: FloatingRow[] = accounts.map((account) => {
    const q = quotas[account.id];
    const raw = q?.remainingPercent ?? null;
    const percent = raw != null && Number.isFinite(raw) ? raw : null;
    return {
      account,
      percent,
      level: quotaLevel(q),
      running: runningIds.includes(account.id),
      isLowest: false,
      isCurrent: account.id === currentAccountId,
    };
  });
  const known = rows.filter((r) => r.percent != null);
  if (known.length > 0) {
    known.reduce((a, b) => ((a.percent as number) <= (b.percent as number) ? a : b)).isLowest = true;
  }
  return rows;
}

/** The lowest-quota row, or null when no account has a known quota. */
export function floatingLowest(rows: FloatingRow[]): FloatingRow | null {
  return rows.find((r) => r.isLowest) ?? null;
}
