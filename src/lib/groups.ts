import type { Account } from "./types";

/** Filter sentinel values: "all" = everything, "" = ungrouped only. */
export type GroupFilter = string;

export function filterByGroup(accounts: Account[], filter: GroupFilter): Account[] {
  if (filter === "all") return accounts;
  return accounts.filter((a) => (a.group ?? "") === filter);
}

/** Group names actually in use plus managed-but-empty groups, de-duplicated. */
export function allGroupNames(accounts: Account[], managed: string[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const name of [...managed, ...accounts.map((a) => a.group ?? "")]) {
    const trimmed = name.trim();
    if (trimmed && !seen.has(trimmed.toLowerCase())) {
      seen.add(trimmed.toLowerCase());
      out.push(trimmed);
    }
  }
  return out;
}

export function validateGroupName(name: string, groups: string[], exclude?: string): string | null {
  const trimmed = name.trim();
  if (!trimmed) return "empty";
  if (trimmed.length > 30) return "tooLong";
  const dup = groups.some(
    (g) => g.toLowerCase() === trimmed.toLowerCase() && g !== exclude,
  );
  return dup ? "duplicate" : null;
}

/** Parse a comma/space separated tag input into a clean tag list. */
export function parseTags(input: string): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const part of input.split(/[,，、\s]+/)) {
    const tag = part.trim().slice(0, 20);
    if (tag && !seen.has(tag.toLowerCase())) {
      seen.add(tag.toLowerCase());
      out.push(tag);
      if (out.length >= 8) break;
    }
  }
  return out;
}
