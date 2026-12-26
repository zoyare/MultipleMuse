//! Embedded-pane geometry rules (stage 12).
//!
//! Pure functions so the double-click overlap / right-edge overflow
//! class of bugs is unit-testable without a real window: every rect
//! the frontend reports is sanitized and clamped inside the main
//! window before it can position a child webview, and bounds are only
//! re-applied when they move by more than a sub-pixel epsilon (DPI
//! rounding jitter otherwise re-sets position/size on every switch,
//! which is visible as flicker on Windows WebView2).

/// (x, y, width, height) in logical pixels.
pub type Bounds = (f64, f64, f64, f64);

pub const MIN_PANE: f64 = 50.0;
/// Sub-pixel tolerance: changes at or below this are rounding noise.
pub const EPSILON: f64 = 0.5;

fn finite_or(v: f64, fallback: f64) -> f64 {
    if v.is_finite() {
        v
    } else {
        fallback
    }
}

/// Sanitize a frontend-reported rect and clamp it inside the main
/// window (`win_w`/`win_h` logical px; pass `None` when the window
/// size is unknown, e.g. mid-teardown — then only sanitizing applies).
/// NaN/infinity from a racing layout report can never reach
/// `set_position`/`set_size`.
pub fn clamp_embedded_bounds(rect: Bounds, window: Option<(f64, f64)>) -> Bounds {
    let mut bounds = (
        finite_or(rect.0, 0.0).max(0.0),
        finite_or(rect.1, 0.0).max(0.0),
        finite_or(rect.2, MIN_PANE).max(MIN_PANE),
        finite_or(rect.3, MIN_PANE).max(MIN_PANE),
    );
    if let Some((win_w, win_h)) = window {
        let win_w = finite_or(win_w, 0.0);
        let win_h = finite_or(win_h, 0.0);
        if win_w >= MIN_PANE && win_h >= MIN_PANE {
            bounds.0 = bounds.0.min((win_w - MIN_PANE).max(0.0));
            bounds.1 = bounds.1.min((win_h - MIN_PANE).max(0.0));
            bounds.2 = bounds.2.min((win_w - bounds.0).max(MIN_PANE));
            bounds.3 = bounds.3.min((win_h - bounds.1).max(MIN_PANE));
        }
    }
    bounds
}

/// True when re-applying bounds would change anything visible.
pub fn bounds_changed(applied: Option<Bounds>, next: Bounds) -> bool {
    match applied {
        None => true,
        Some(a) => {
            (a.0 - next.0).abs() > EPSILON
                || (a.1 - next.1).abs() > EPSILON
                || (a.2 - next.2).abs() > EPSILON
                || (a.3 - next.3).abs() > EPSILON
        }
    }
}

/// True when at least a usable slice of the window intersects a
/// monitor work area. A window restored/shown fully off-screen
/// (monitor unplugged, DPI change, stale OS placement) looks
/// exactly like "the app hung with no window" (v0.12.1 report).
pub fn window_on_screen(
    pos: (f64, f64),
    size: (f64, f64),
    monitors: &[(f64, f64, f64, f64)],
) -> bool {
    if monitors.is_empty() {
        return true; // cannot tell; never move the window blindly
    }
    monitors.iter().any(|&(mx, my, mw, mh)| {
        let overlap_w = (pos.0 + size.0).min(mx + mw) - pos.0.max(mx);
        let overlap_h = (pos.1 + size.1).min(my + mh) - pos.1.max(my);
        overlap_w >= 120.0 && overlap_h >= 60.0
    })
}

/// Centred position for `size` inside a monitor work area.
pub fn centered_position(size: (f64, f64), monitor: (f64, f64, f64, f64)) -> (f64, f64) {
    (
        monitor.0 + ((monitor.2 - size.0) / 2.0).max(0.0),
        monitor.1 + ((monitor.3 - size.1) / 2.0).max(0.0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_overflow_inside_window() {
        // The stage-11 double-click screenshot: pane wider than the
        // window and spilling past the right edge.
        let b = clamp_embedded_bounds((280.0, 48.0, 1400.0, 900.0), Some((1180.0, 760.0)));
        assert_eq!(b, (280.0, 48.0, 900.0, 712.0));
        assert!(b.0 + b.2 <= 1180.0 && b.1 + b.3 <= 760.0);
        // Origin past the edge is pulled back, size stays >= MIN_PANE.
        let b = clamp_embedded_bounds((2000.0, 2000.0, 900.0, 700.0), Some((1180.0, 760.0)));
        assert_eq!(b, (1130.0, 710.0, 50.0, 50.0));
    }

    #[test]
    fn sanitizes_nan_infinity_and_negatives() {
        let b = clamp_embedded_bounds((f64::NAN, -10.0, f64::INFINITY, 0.0), Some((1180.0, 760.0)));
        assert_eq!(b.0, 0.0);
        assert_eq!(b.1, 0.0);
        assert!(b.2 >= MIN_PANE && b.0 + b.2 <= 1180.0);
        assert_eq!(b.3, MIN_PANE);
        // Unknown window size: sanitize only, keep the reported size.
        let b = clamp_embedded_bounds((280.0, 48.0, 900.0, 700.0), None);
        assert_eq!(b, (280.0, 48.0, 900.0, 700.0));
        // Degenerate window size must not produce negative sizes.
        let b = clamp_embedded_bounds((280.0, 48.0, 900.0, 700.0), Some((0.0, 0.0)));
        assert!(b.2 >= MIN_PANE && b.3 >= MIN_PANE);
    }

    #[test]
    fn window_on_screen_detects_offscreen() {
        let monitors = [(0.0, 0.0, 1920.0, 1040.0), (1920.0, 0.0, 1280.0, 800.0)];
        assert!(window_on_screen((100.0, 100.0), (1180.0, 760.0), &monitors));
        assert!(window_on_screen((2100.0, 50.0), (900.0, 700.0), &monitors));
        // Fully past the right/bottom edge, or parked at -10000.
        assert!(!window_on_screen((5000.0, 100.0), (1180.0, 760.0), &monitors));
        assert!(!window_on_screen((-10000.0, -10000.0), (1180.0, 760.0), &monitors));
        // Only a sliver visible is not usable.
        assert!(!window_on_screen((100.0, 1000.0), (1180.0, 760.0), &monitors));
        // No monitor info: assume fine, do not move blindly.
        assert!(window_on_screen((5000.0, 100.0), (1180.0, 760.0), &[]));
        assert_eq!(
            centered_position((1180.0, 760.0), (0.0, 0.0, 1920.0, 1040.0)),
            (370.0, 140.0)
        );
    }

    #[test]
    fn epsilon_ignores_dpi_rounding_jitter() {
        let applied = Some((280.0, 48.0, 900.0, 712.0));
        assert!(!bounds_changed(applied, (280.4, 47.6, 900.5, 711.5)));
        assert!(bounds_changed(applied, (281.0, 48.0, 900.0, 712.0)));
        assert!(bounds_changed(applied, (280.0, 48.0, 860.0, 712.0)));
        assert!(bounds_changed(None, (280.0, 48.0, 900.0, 712.0)));
    }
}
