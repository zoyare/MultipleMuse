//! First-open reveal gate (v0.10.2, hardened v0.12.1): a newly
//! created account pane / pop-out window stays hidden until the page
//! is actually painted, so the WebView2 default white surface never
//! flashes over the shell's loading skeleton — most visible under
//! the dark theme.
//!
//! v0.12.1: a single early signal is no longer enough. The user
//! still saw a flash because MMREADY fired at DOMContentLoaded +
//! double rAF, when the muse.ai SPA shell had not painted real
//! content yet (blank/white page revealed, content popping in a
//! beat later), and on_page_load Finished can likewise precede the
//! SPA's first meaningful paint. Reveal now requires BOTH:
//!   1. `LoadFinished` — on_page_load Finished, and
//!   2. `ContentReady` — the injected script confirming real page
//!      content (interactive input / substantial text) after load.
//! If only one signal ever arrives (the other lost), a grace period
//! after the first signal reveals anyway; an overall timeout is the
//! final fallback so a pane can never stay hidden forever. The
//! skeleton therefore stays up until the last responsible moment.
//! Already-open panes never enter the gate, so switching between
//! them is unaffected. Pure state logic, unit-tested with explicit
//! timestamps; show/hide calls live in lib.rs.

use std::collections::HashMap;

/// Overall cap: reveal unconditionally this long after creation,
/// even if no signal arrived (slow network / lost injection).
pub const REVEAL_TIMEOUT_MS: u64 = 9000;
/// After the first of the two signals, wait this long for the
/// second before revealing on the strength of one.
pub const REVEAL_GRACE_MS: u64 = 1800;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevealSignal {
    LoadFinished,
    ContentReady,
}

#[derive(Debug, PartialEq, Eq)]
pub enum RevealDecision {
    /// Show the surface now.
    Show,
    /// Ready, but the user switched to another account meanwhile:
    /// clear the pending state, keep it hidden (the next switch to
    /// it shows instantly, already loaded).
    ClearOnly,
    /// Not enough evidence yet; stay hidden behind the skeleton.
    Wait,
    /// Duplicate/stale signal, or the account was closed/deleted.
    Ignore,
}

struct Pending {
    generation: u64,
    begun_ms: u64,
    load_finished: bool,
    content_ready: bool,
    first_signal_ms: Option<u64>,
}

#[derive(Default)]
pub struct RevealGate {
    pending: HashMap<String, Pending>,
    next_generation: u64,
}

impl RevealGate {
    /// Mark an account surface as loading-hidden. Returns the
    /// generation the watcher must present, so a watcher armed for
    /// an earlier incarnation cannot reveal a reopened pane early.
    pub fn begin(&mut self, id: &str, now_ms: u64) -> u64 {
        self.next_generation += 1;
        let generation = self.next_generation;
        self.pending.insert(
            id.to_string(),
            Pending {
                generation,
                begun_ms: now_ms,
                load_finished: false,
                content_ready: false,
                first_signal_ms: None,
            },
        );
        generation
    }

    pub fn is_pending(&self, id: &str) -> bool {
        self.pending.contains_key(id)
    }

    fn decide(&mut self, id: &str, is_current: bool) -> RevealDecision {
        self.pending.remove(id);
        if is_current {
            RevealDecision::Show
        } else {
            RevealDecision::ClearOnly
        }
    }

    /// One of the two ready signals arrived. Shows only when both
    /// have arrived; a lone early signal (the v0.12 flash) waits.
    pub fn signal(
        &mut self,
        id: &str,
        signal: RevealSignal,
        now_ms: u64,
        is_current: bool,
    ) -> RevealDecision {
        let Some(p) = self.pending.get_mut(id) else {
            return RevealDecision::Ignore;
        };
        match signal {
            RevealSignal::LoadFinished => p.load_finished = true,
            RevealSignal::ContentReady => p.content_ready = true,
        }
        if p.first_signal_ms.is_none() {
            p.first_signal_ms = Some(now_ms);
        }
        if p.load_finished && p.content_ready {
            self.decide(id, is_current)
        } else {
            RevealDecision::Wait
        }
    }

    /// Periodic watcher tick for `generation`: reveals when the
    /// grace period after a lone signal elapsed, or at the overall
    /// timeout. Stale generations are ignored.
    pub fn poll(
        &mut self,
        id: &str,
        generation: u64,
        now_ms: u64,
        is_current: bool,
    ) -> RevealDecision {
        let Some(p) = self.pending.get(id) else {
            return RevealDecision::Ignore;
        };
        if p.generation != generation {
            return RevealDecision::Ignore;
        }
        let grace_done = p
            .first_signal_ms
            .map(|t| now_ms.saturating_sub(t) >= REVEAL_GRACE_MS)
            .unwrap_or(false);
        let timed_out = now_ms.saturating_sub(p.begun_ms) >= REVEAL_TIMEOUT_MS;
        if grace_done || timed_out {
            self.decide(id, is_current)
        } else {
            RevealDecision::Wait
        }
    }

    /// The surface was closed/deleted before becoming ready.
    pub fn cancel(&mut self, id: &str) {
        self.pending.remove(id);
    }
}


/// Main-window startup reveal (v0.12.2). The v0.12.1 hidden-until-
/// first-paint main window could fail to appear at all on Windows
/// ("Running ...exe, then stuck, no window") — anti-flash must
/// never cost the window itself. The main window is now visible
/// from creation (theme background + skeleton cover the flash),
/// and this decision drives the belt-and-braces watcher: show on
/// the frontend signal, show on timeout regardless, show on any
/// setup error path.
pub const MAIN_REVEAL_TIMEOUT_MS: u64 = 1500;

#[derive(Debug, PartialEq, Eq)]
pub enum MainRevealDecision {
    Show,
    Wait,
}

pub fn main_reveal_decision(
    signaled: bool,
    visible: bool,
    elapsed_ms: u64,
    setup_failed: bool,
) -> MainRevealDecision {
    if visible && !setup_failed {
        return MainRevealDecision::Wait;
    }
    if signaled || setup_failed || elapsed_ms >= MAIN_REVEAL_TIMEOUT_MS {
        MainRevealDecision::Show
    } else {
        MainRevealDecision::Wait
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn main_window_always_appears() {
        use MainRevealDecision::*;
        // Frontend signal shows immediately.
        assert_eq!(main_reveal_decision(true, false, 10, false), Show);
        // Signal lost: timeout shows anyway.
        assert_eq!(main_reveal_decision(false, false, MAIN_REVEAL_TIMEOUT_MS, false), Show);
        assert_eq!(main_reveal_decision(false, false, MAIN_REVEAL_TIMEOUT_MS - 1, false), Wait);
        // Setup error path shows even before the timeout.
        assert_eq!(main_reveal_decision(false, false, 0, true), Show);
        // Already visible: watcher stands down (unless setup failed
        // after a partial show, then force show+focus again).
        assert_eq!(main_reveal_decision(false, true, 99_999, false), Wait);
        assert_eq!(main_reveal_decision(false, true, 0, true), Show);
    }

    #[test]
    fn lone_early_signal_does_not_reveal() {
        let mut gate = RevealGate::default();
        gate.begin("a", 0);
        assert_eq!(
            gate.signal("a", RevealSignal::ContentReady, 300, true),
            RevealDecision::Wait
        );
        assert!(gate.is_pending("a"));
        let mut gate = RevealGate::default();
        gate.begin("a", 0);
        assert_eq!(
            gate.signal("a", RevealSignal::LoadFinished, 300, true),
            RevealDecision::Wait
        );
        assert!(gate.is_pending("a"));
    }

    #[test]
    fn both_signals_reveal_in_either_order() {
        for (first, second) in [
            (RevealSignal::ContentReady, RevealSignal::LoadFinished),
            (RevealSignal::LoadFinished, RevealSignal::ContentReady),
        ] {
            let mut gate = RevealGate::default();
            gate.begin("a", 0);
            assert_eq!(gate.signal("a", first, 500, true), RevealDecision::Wait);
            assert_eq!(gate.signal("a", second, 900, true), RevealDecision::Show);
            assert!(!gate.is_pending("a"));
            assert_eq!(gate.signal("a", second, 1000, true), RevealDecision::Ignore);
        }
    }

    #[test]
    fn grace_reveals_when_second_signal_is_lost() {
        let mut gate = RevealGate::default();
        let gen = gate.begin("a", 0);
        gate.signal("a", RevealSignal::LoadFinished, 1000, true);
        assert_eq!(gate.poll("a", gen, 1000 + REVEAL_GRACE_MS - 1, true), RevealDecision::Wait);
        assert_eq!(gate.poll("a", gen, 1000 + REVEAL_GRACE_MS, true), RevealDecision::Show);
    }

    #[test]
    fn overall_timeout_reveals_with_no_signals() {
        let mut gate = RevealGate::default();
        let gen = gate.begin("a", 10_000);
        assert_eq!(gate.poll("a", gen, 10_000 + REVEAL_TIMEOUT_MS - 1, true), RevealDecision::Wait);
        assert_eq!(gate.poll("a", gen, 10_000 + REVEAL_TIMEOUT_MS, true), RevealDecision::Show);
        assert_eq!(gate.signal("a", RevealSignal::ContentReady, 99_000, true), RevealDecision::Ignore);
    }

    #[test]
    fn stale_generation_cannot_reveal_reopened_pane() {
        let mut gate = RevealGate::default();
        let old = gate.begin("a", 0);
        gate.cancel("a");
        let new = gate.begin("a", 5000);
        assert_ne!(old, new);
        assert_eq!(gate.poll("a", old, 5000 + REVEAL_TIMEOUT_MS, true), RevealDecision::Ignore);
        assert!(gate.is_pending("a"));
        assert_eq!(gate.poll("a", new, 5000 + REVEAL_TIMEOUT_MS, true), RevealDecision::Show);
    }

    #[test]
    fn ready_after_switch_away_clears_without_showing() {
        let mut gate = RevealGate::default();
        gate.begin("a", 0);
        gate.signal("a", RevealSignal::LoadFinished, 400, false);
        assert_eq!(
            gate.signal("a", RevealSignal::ContentReady, 800, false),
            RevealDecision::ClearOnly
        );
        assert!(!gate.is_pending("a"));
    }

    #[test]
    fn cancel_then_signal_or_poll_ignored() {
        let mut gate = RevealGate::default();
        let gen = gate.begin("a", 0);
        gate.cancel("a");
        assert_eq!(gate.signal("a", RevealSignal::ContentReady, 100, true), RevealDecision::Ignore);
        assert_eq!(gate.poll("a", gen, REVEAL_TIMEOUT_MS, true), RevealDecision::Ignore);
    }

    #[test]
    fn accounts_are_independent() {
        let mut gate = RevealGate::default();
        gate.begin("a", 0);
        gate.begin("b", 0);
        gate.signal("b", RevealSignal::LoadFinished, 100, true);
        assert_eq!(gate.signal("b", RevealSignal::ContentReady, 200, true), RevealDecision::Show);
        assert!(gate.is_pending("a"));
    }
}
