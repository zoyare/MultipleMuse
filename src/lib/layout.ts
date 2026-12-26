/** Stage 12 pure layout/open-guard logic for the embedded pane.
 * Kept side-effect free so the double-click overlap and rect-overflow
 * fixes are unit-testable; Rust re-clamps authoritatively (layout.rs).
 */

export interface Rect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export const MIN_PANE = 50;

/** Clamp a pane rect inside the viewport; NaN/infinity sanitize to
 * safe values instead of reaching the Rust side. */
export function clampRect(rect: Rect, viewport: { width: number; height: number }): Rect {
  const fin = (v: number, fallback: number) => (Number.isFinite(v) ? v : fallback);
  let x = Math.max(0, fin(rect.x, 0));
  let y = Math.max(0, fin(rect.y, 0));
  let width = Math.max(MIN_PANE, fin(rect.width, MIN_PANE));
  let height = Math.max(MIN_PANE, fin(rect.height, MIN_PANE));
  const vw = fin(viewport.width, 0);
  const vh = fin(viewport.height, 0);
  if (vw >= MIN_PANE && vh >= MIN_PANE) {
    x = Math.min(x, Math.max(0, vw - MIN_PANE));
    y = Math.min(y, Math.max(0, vh - MIN_PANE));
    width = Math.min(width, Math.max(MIN_PANE, vw - x));
    height = Math.min(height, Math.max(MIN_PANE, vh - y));
  }
  return { x, y, width, height };
}

/** True when two reported layouts differ enough to re-send to Rust.
 * Sub-pixel differences are DPI rounding noise; re-sending them makes
 * the child webview re-set position/size and flicker. */
export function layoutChanged(
  prev: { rect: Rect; visible: boolean } | null,
  next: { rect: Rect; visible: boolean },
): boolean {
  if (!prev) return true;
  if (prev.visible !== next.visible) return true;
  const a = prev.rect;
  const b = next.rect;
  return (
    Math.abs(a.x - b.x) > 0.5 ||
    Math.abs(a.y - b.y) > 0.5 ||
    Math.abs(a.width - b.width) > 0.5 ||
    Math.abs(a.height - b.height) > 0.5
  );
}

export interface OpenGuardState {
  id: string;
  at: number;
}

/** Double-click / rapid-click guard for opening accounts.
 * - Re-opening the same account within 800ms is a no-op (the stage-11
 *   double-click overlap came from running open+layout twice).
 * - Opening a *different* account within 250ms of the last open is
 *   also dropped: two add_child/show sequences racing each other is
 *   how panes end up stacked over the shell. The user's next click
 *   (human speed) still works. */
export function shouldOpen(
  guard: OpenGuardState,
  id: string,
  now: number,
): boolean {
  if (!guard.id) return true; // nothing opened yet
  const elapsed = now - guard.at;
  if (elapsed < 0) return true; // clock went backwards; don't lock out
  if (guard.id === id) return elapsed >= 800;
  return elapsed >= 250;
}
