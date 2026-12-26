import { describe, expect, it } from "vitest";
import {
  clampOpacity, clampRefreshMinutes, eventMatchesModifier, eventMatchesShortcut,
  normalizeModifier, normalizeShortcut, resolveTheme, trendPoints, validateShortcuts,
} from "./stage8";
import type { QuotaRecord, Shortcuts } from "./types";

const rec = (p: number | null, at: number): QuotaRecord => ({
  remainingPercent: p, resetText: null, extraText: null, source: "auto", updatedAt: at,
});
const defaults: Shortcuts = {
  switchModifier: "ctrl", previous: "ctrl+`", palette: "ctrl+k", floating: "ctrl+shift+m",
};

describe("quota trend", () => {
  it("needs at least two known points", () => {
    expect(trendPoints(undefined)).toBe("");
    expect(trendPoints([])).toBe("");
    expect(trendPoints([rec(50, 1)])).toBe("");
    expect(trendPoints([rec(null, 1), rec(50, 2)])).toBe("");
  });
  it("maps percent to inverted y and skips unknowns", () => {
    const pts = trendPoints([rec(100, 1), rec(null, 2), rec(0, 3)]).split(" ");
    expect(pts).toHaveLength(2);
    expect(pts[0]).toBe("2.0,2.0");
    expect(pts[1]).toBe("98.0,30.0");
  });
});

describe("shortcuts", () => {
  it("normalizes and rejects invalid specs", () => {
    expect(normalizeShortcut("Shift+CTRL+K")).toBe("ctrl+shift+k");
    expect(normalizeShortcut("k")).toBeNull();
    expect(normalizeShortcut("ctrl+banana")).toBeNull();
    expect(normalizeShortcut("hyper+k")).toBeNull();
    expect(normalizeModifier("shift+ctrl")).toBe("ctrl+shift");
    expect(normalizeModifier("")).toBeNull();
  });
  it("detects internal conflicts incl. switch digits", () => {
    expect(validateShortcuts(defaults)).toBeNull();
    expect(validateShortcuts({ ...defaults, palette: "ctrl+1" })).toBe("conflict");
    expect(validateShortcuts({ ...defaults, floating: "ctrl+k" })).toBe("conflict");
    expect(validateShortcuts({ ...defaults, palette: "nope" })).toBe("invalid");
    expect(validateShortcuts({ ...defaults, switchModifier: "alt", palette: "ctrl+1" })).toBeNull();
  });
  it("matches keyboard events", () => {
    const e = { ctrlKey: true, altKey: false, shiftKey: true, metaKey: false, key: "M" };
    expect(eventMatchesShortcut(e, "ctrl+shift+m")).toBe(true);
    expect(eventMatchesShortcut(e, "ctrl+m")).toBe(false);
    expect(eventMatchesModifier(e, "ctrl+shift")).toBe(true);
    expect(eventMatchesModifier(e, "ctrl")).toBe(false);
  });
});

describe("theme / opacity / refresh interval", () => {
  it("system theme follows OS", () => {
    expect(resolveTheme("system", true)).toBe("dark");
    expect(resolveTheme("system", false)).toBe("light");
    expect(resolveTheme("dark", false)).toBe("dark");
  });
  it("clamps opacity and refresh minutes", () => {
    expect(clampOpacity(0.1)).toBe(0.4);
    expect(clampOpacity(2)).toBe(1);
    expect(clampOpacity(NaN)).toBe(1);
    expect(clampRefreshMinutes(60)).toBe(60);
    expect(clampRefreshMinutes(1)).toBe(5);
    expect(clampRefreshMinutes(99999)).toBe(1440);
  });
});
