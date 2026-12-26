import { describe, expect, it } from "vitest";
import { clampRect, layoutChanged, shouldOpen } from "./layout";

describe("stage12 clampRect", () => {
  it("clamps right/bottom overflow inside the viewport", () => {
    expect(clampRect({ x: 280, y: 48, width: 1400, height: 900 }, { width: 1180, height: 760 }))
      .toEqual({ x: 280, y: 48, width: 900, height: 712 });
  });
  it("pulls an off-screen origin back with minimum size", () => {
    expect(clampRect({ x: 2000, y: 2000, width: 900, height: 700 }, { width: 1180, height: 760 }))
      .toEqual({ x: 1130, y: 710, width: 50, height: 50 });
  });
  it("sanitizes NaN/infinity/negatives", () => {
    const r = clampRect(
      { x: Number.NaN, y: -5, width: Number.POSITIVE_INFINITY, height: 0 },
      { width: 1180, height: 760 },
    );
    expect(r.x).toBe(0);
    expect(r.y).toBe(0);
    expect(r.x + r.width).toBeLessThanOrEqual(1180);
    expect(r.height).toBe(50);
  });
});

describe("stage12 layoutChanged", () => {
  const base = { rect: { x: 280, y: 48, width: 900, height: 712 }, visible: true };
  it("ignores sub-pixel jitter, catches real changes", () => {
    expect(layoutChanged(base, { rect: { x: 280.4, y: 47.6, width: 900.5, height: 711.5 }, visible: true })).toBe(false);
    expect(layoutChanged(base, { rect: { x: 281, y: 48, width: 900, height: 712 }, visible: true })).toBe(true);
    expect(layoutChanged(base, { ...base, visible: false })).toBe(true);
    expect(layoutChanged(null, base)).toBe(true);
  });
});

describe("stage12 shouldOpen double-click guard", () => {
  it("same account within 800ms is a no-op", () => {
    const guard = { id: "a", at: 1000 };
    expect(shouldOpen(guard, "a", 1000)).toBe(false);
    expect(shouldOpen(guard, "a", 1799)).toBe(false);
    expect(shouldOpen(guard, "a", 1800)).toBe(true);
  });
  it("different account within 250ms is dropped, then allowed", () => {
    const guard = { id: "a", at: 1000 };
    expect(shouldOpen(guard, "b", 1100)).toBe(false);
    expect(shouldOpen(guard, "b", 1250)).toBe(true);
  });
  it("first open and clock skew are allowed", () => {
    expect(shouldOpen({ id: "", at: 0 }, "a", 10)).toBe(true);
    expect(shouldOpen({ id: "a", at: 5000 }, "a", 1000)).toBe(true);
  });
});
