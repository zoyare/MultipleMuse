import type { Account } from "./types";
export function validateAccountName(name: string, accounts: Account[], excludeId?: string): string | null {
  const trimmed = name.trim();
  if (!trimmed) return "empty";
  if (trimmed.length > 40) return "tooLong";
  const dup = accounts.some((a) => a.id !== excludeId && a.name.trim().toLowerCase() === trimmed.toLowerCase());
  return dup ? "duplicate" : null;
}
export function moveAccount(accounts: Account[], id: string, dir: -1 | 1): Account[] {
  const idx = accounts.findIndex((a) => a.id === id);
  const target = idx + dir;
  if (idx < 0 || target < 0 || target >= accounts.length) return accounts;
  const next = [...accounts];
  [next[idx], next[target]] = [next[target], next[idx]];
  return next;
}
