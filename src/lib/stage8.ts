import type { QuotaRecord, Shortcuts } from "./types";

/** Stage 8 pure logic: quota trend, shortcut specs, theme, opacity. */

/** Sparkline points (x,y in a 100x32 viewBox) from quota history.
 *  Unknown/null percents are skipped; fewer than 2 known points = no line. */
export function trendPoints(history: QuotaRecord[] | undefined): string {
  const known = (history ?? []).filter(
    (q) => q.remainingPercent != null && Number.isFinite(q.remainingPercent),
  );
  if (known.length < 2) return "";
  const w = 100, h = 32, pad = 2;
  return known
    .map((q, i) => {
      const x = pad + (i / (known.length - 1)) * (w - pad * 2);
      const p = Math.min(100, Math.max(0, q.remainingPercent as number));
      const y = pad + (1 - p / 100) * (h - pad * 2);
      return `${x.toFixed(1)},${y.toFixed(1)}`;
    })
    .join(" ");
}

const MODS = ["ctrl", "alt", "shift", "meta"] as const;
const KEYS = new Set([
  ..."abcdefghijklmnopqrstuvwxyz0123456789".split(""),
  "`", "space", "tab", "enter", "esc", "escape",
  "left", "right", "up", "down",
  "f1", "f2", "f3", "f4", "f5", "f6", "f7", "f8", "f9", "f10", "f11", "f12",
]);

/** Normalize "Shift+CTRL+K" -> "ctrl+shift+k"; null when invalid. */
export function normalizeShortcut(spec: string): string | null {
  const parts = spec.split("+").map((p) => p.trim().toLowerCase()).filter(Boolean);
  if (parts.length < 2) return null;
  const key = parts[parts.length - 1];
  const mods = parts.slice(0, -1);
  if (!KEYS.has(key)) return null;
  if (mods.some((m) => !(MODS as readonly string[]).includes(m))) return null;
  const ordered = MODS.filter((m) => mods.includes(m));
  if (ordered.length === 0) return null;
  return [...ordered, key === "escape" ? "esc" : key].join("+");
}

export function normalizeModifier(spec: string): string | null {
  const parts = spec.split("+").map((p) => p.trim().toLowerCase()).filter(Boolean);
  if (parts.length === 0 || parts.some((m) => !(MODS as readonly string[]).includes(m))) return null;
  return MODS.filter((m) => parts.includes(m)).join("+");
}

/** Validate the whole shortcut set; returns an error code or null. */
export function validateShortcuts(s: Shortcuts): "invalid" | "conflict" | null {
  const sw = normalizeModifier(s.switchModifier);
  const prev = normalizeShortcut(s.previous);
  const pal = normalizeShortcut(s.palette);
  const flo = normalizeShortcut(s.floating);
  if (!sw || !prev || !pal || !flo) return "invalid";
  const all = [
    ...Array.from({ length: 9 }, (_, i) => `${sw}+${i + 1}`),
    prev, pal, flo,
  ];
  return new Set(all).size !== all.length ? "conflict" : null;
}

/** Map a KeyboardEvent.key to the spec vocabulary: " "->space,
 * "Escape"->esc, "ArrowLeft"->left, etc. */
export function normalizeKeyName(key: string): string {
  const k = key.toLowerCase();
  if (k === " " || k === "spacebar") return "space";
  if (k === "escape") return "esc";
  if (k.startsWith("arrow")) return k.slice("arrow".length);
  return k;
}

/**
 * Double-path shortcut dedupe: the same physical keypress can arrive
 * twice (system-wide global shortcut event + in-window keydown).
 * Within `windowMs`, the same action fires only once; the first
 * arrival wins. Different actions never block each other.
 */
export interface ShortcutDeduper {
  shouldFire(action: string, now: number): boolean;
}
export function createShortcutDeduper(windowMs = 300): ShortcutDeduper {
  const last = new Map<string, number>();
  return {
    shouldFire(action, now) {
      const prev = last.get(action);
      if (prev != null && now - prev < windowMs && now >= prev) return false;
      last.set(action, now);
      return true;
    },
  };
}

/** Does a keyboard event match a shortcut spec? (in-window fallback) */
export function eventMatchesShortcut(
  e: { ctrlKey: boolean; altKey: boolean; shiftKey: boolean; metaKey: boolean; key: string },
  spec: string,
): boolean {
  const normalized = normalizeShortcut(spec);
  if (!normalized) return false;
  const parts = normalized.split("+");
  const key = parts[parts.length - 1];
  return (
    parts.includes("ctrl") === e.ctrlKey &&
    parts.includes("alt") === e.altKey &&
    parts.includes("shift") === e.shiftKey &&
    parts.includes("meta") === e.metaKey &&
    normalizeKeyName(e.key) === key
  );
}

export function eventMatchesModifier(
  e: { ctrlKey: boolean; altKey: boolean; shiftKey: boolean; metaKey: boolean },
  spec: string,
): boolean {
  const normalized = normalizeModifier(spec);
  if (!normalized) return false;
  const parts = normalized.split("+");
  return (
    parts.includes("ctrl") === e.ctrlKey &&
    parts.includes("alt") === e.altKey &&
    parts.includes("shift") === e.shiftKey &&
    parts.includes("meta") === e.metaKey
  );
}

export type ThemeSetting = "light" | "dark" | "system";

/** Resolve the effective theme; system follows the OS preference. */
export function resolveTheme(setting: ThemeSetting, systemDark: boolean): "light" | "dark" {
  if (setting === "system") return systemDark ? "dark" : "light";
  return setting;
}

export function clampOpacity(v: number): number {
  if (!Number.isFinite(v)) return 1;
  return Math.min(1, Math.max(0.4, v));
}

export function clampRefreshMinutes(v: number): number {
  if (!Number.isFinite(v)) return 60;
  return Math.min(1440, Math.max(5, Math.round(v)));
}
