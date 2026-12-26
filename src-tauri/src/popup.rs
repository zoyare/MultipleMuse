//! New-window (popup) policy for account pages (v0.12.1).
//!
//! muse.ai connector/OAuth flows call `window.open`; with no
//! `on_new_window` handler the request was denied and the page
//! toasted "无法打开连接页面。请允许弹窗并重试。". Popups now open
//! as real windows sharing the account's profile/environment (see
//! lib.rs), so login state and the auth callback stay in-account.
//! https and the about:blank starter are allowed, plus (v0.12.2)
//! blob: URLs minted by an https page and non-HTML data: URLs —
//! chat attachment downloads open those in a new window, and
//! denying them made clicking a zip attachment do nothing.
//! file/javascript/data:text/html and friends stay denied.

/// True when a popup request may open: https anywhere, the
/// about:blank starter page OAuth flows open before navigating,
/// a blob: URL minted by an https page (attachment download /
/// preview), or a non-HTML data: URL (attachment download).
/// data:text/html stays denied: it would run script in an opaque
/// origin inside the account profile for no download benefit.
pub fn allowed_popup_url(url: &str) -> bool {
    let url = url.trim();
    if url.eq_ignore_ascii_case("about:blank") {
        return true;
    }
    // Scheme is case-insensitive; require an authority so
    // "https:evil" style oddities do not slip through.
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("https://") && lower.len() > "https://".len() {
        return true;
    }
    if let Some(inner) = lower.strip_prefix("blob:") {
        return inner.starts_with("https://") && inner.len() > "https://".len();
    }
    if let Some(rest) = lower.strip_prefix("data:") {
        let mime = rest.split([';', ',']).next().unwrap_or("");
        return !mime.is_empty()
            && mime != "text/html"
            && mime != "image/svg+xml"
            && mime.contains('/');
    }
    false
}

/// Default OAuth popup size when the page requests none.
pub const DEFAULT_POPUP_SIZE: (f64, f64) = (520.0, 720.0);
pub const MIN_POPUP_SIZE: (f64, f64) = (360.0, 480.0);

/// Clamp requested popup geometry inside a monitor work area
/// (all logical px). Missing/invalid size or position falls back
/// to a centred default; the result always fits the monitor.
pub fn clamp_popup_geometry(
    size: Option<(f64, f64)>,
    position: Option<(f64, f64)>,
    monitor: (f64, f64, f64, f64), // x, y, width, height
) -> ((f64, f64), (f64, f64)) {
    let (mx, my, mw, mh) = monitor;
    let (mw, mh) = (mw.max(MIN_POPUP_SIZE.0), mh.max(MIN_POPUP_SIZE.1));
    let finite = |v: f64, fallback: f64| if v.is_finite() && v > 0.0 { v } else { fallback };
    let (req_w, req_h) = size.unwrap_or(DEFAULT_POPUP_SIZE);
    let width = finite(req_w, DEFAULT_POPUP_SIZE.0)
        .clamp(MIN_POPUP_SIZE.0.min(mw), mw);
    let height = finite(req_h, DEFAULT_POPUP_SIZE.1)
        .clamp(MIN_POPUP_SIZE.1.min(mh), mh);
    let (req_x, req_y) = position.unwrap_or((mx + (mw - width) / 2.0, my + (mh - height) / 2.0));
    let x = if req_x.is_finite() { req_x } else { mx + (mw - width) / 2.0 }
        .clamp(mx, mx + (mw - width).max(0.0));
    let y = if req_y.is_finite() { req_y } else { my + (mh - height) / 2.0 }
        .clamp(my, my + (mh - height).max(0.0));
    ((x, y), (width, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_https_blank_and_attachment_downloads() {
        assert!(allowed_popup_url("https://zapier.com/oauth/authorize?x=1"));
        assert!(allowed_popup_url("HTTPS://auth.muse.ai/connect"));
        assert!(allowed_popup_url("about:blank"));
        assert!(allowed_popup_url("  about:blank  "));
        // Attachment downloads (v0.12.2): blob minted by an https
        // page and non-HTML data URLs may open (the popup shares
        // the account profile, so the blob resolves and the native
        // download handler saves it).
        assert!(allowed_popup_url("blob:https://muse.ai/550e8400-e29b-41d4"));
        assert!(allowed_popup_url("data:application/zip;base64,UEsDBA=="));
        assert!(allowed_popup_url("data:application/pdf;base64,JVBERi0="));
        for bad in [
            "http://example.com/",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,<script>1</script>",
            "data:image/svg+xml,<svg onload=alert(1)>",
            "blob:file:///etc/passwd",
            "blob:http://example.com/123",
            "about:config",
            "https:example.com",
            "https://",
            "",
            "muse://connect",
        ] {
            assert!(!allowed_popup_url(bad), "{bad} 必须拒绝");
        }
    }

    #[test]
    fn geometry_defaults_centred_and_clamps_to_monitor() {
        let monitor = (0.0, 0.0, 1920.0, 1040.0);
        let ((x, y), (w, h)) = clamp_popup_geometry(None, None, monitor);
        assert_eq!((w, h), DEFAULT_POPUP_SIZE);
        assert_eq!((x, y), ((1920.0 - 520.0) / 2.0, (1040.0 - 720.0) / 2.0));
        // Oversized request shrinks to the monitor; off-screen
        // position is pulled back inside.
        let ((x, y), (w, h)) =
            clamp_popup_geometry(Some((4000.0, 3000.0)), Some((5000.0, -200.0)), monitor);
        assert_eq!((w, h), (1920.0, 1040.0));
        assert_eq!((x, y), (0.0, 0.0));
        // Tiny/invalid request gets the minimum usable size.
        let ((_, _), (w, h)) =
            clamp_popup_geometry(Some((10.0, f64::NAN)), Some((f64::NAN, 50.0)), monitor);
        assert_eq!((w, h), (MIN_POPUP_SIZE.0, DEFAULT_POPUP_SIZE.1));
        // Secondary monitor offset is respected.
        let ((x, y), _) = clamp_popup_geometry(
            Some((520.0, 720.0)),
            Some((-3000.0, 9000.0)),
            (1920.0, 0.0, 1280.0, 800.0),
        );
        assert_eq!((x, y), (1920.0, 80.0));
    }
}
