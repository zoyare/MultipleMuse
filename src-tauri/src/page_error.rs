//! muse.ai error-page auto-retry state machine (v0.12.3).
//!
//! The injected script conservatively detects the site's own error
//! page (「出错了」/ "Something went wrong" with no chat UI) and
//! reports MMERROR; the host reloads that account page with backoff
//! (3s / 8s / 20s), at most MAX_RETRIES times. A normal page
//! (MMPAGEOK) or a manual refresh clears the state. After the last
//! retry still lands on the error page the state becomes "failed"
//! and the shell shows a banner with a manual refresh button —
//! never an infinite reload loop.

use serde::Serialize;

/// Automatic reloads allowed per error episode.
pub const MAX_RETRIES: u32 = 3;
/// Backoff before retry #1 / #2 / #3, seconds.
pub const BACKOFF_SECS: [u64; MAX_RETRIES as usize] = [3, 8, 20];

#[derive(Debug, Clone, PartialEq)]
pub struct PageErrorState {
    /// Automatic reloads already performed in this episode.
    pub attempts: u32,
    /// "retrying" while a reload is scheduled/performed, then
    /// "failed" once retries are exhausted.
    pub status: String,
    pub updated_at: u128,
}

impl PageErrorState {
    fn new(now: u128) -> Self {
        Self { attempts: 0, status: "retrying".into(), updated_at: now }
    }
}

/// What the host should do after an MMERROR report.
#[derive(Debug, Clone, PartialEq)]
pub enum ErrorAction {
    /// Reload after `delay_secs`; `attempt` is 1-based.
    Retry { attempt: u32, delay_secs: u64 },
    /// Retries exhausted (or already failed): stay on the error
    /// page, surface the banner, wait for the user.
    GiveUp,
    /// Duplicate report for an episode already being retried with a
    /// reload still pending — do nothing (no double scheduling).
    Ignore,
}

/// Advance the state machine for one error-page report.
/// `reload_pending` is true while a scheduled reload has not fired
/// yet; the injected script signals once per document, but a
/// re-injection or a second surface must not double-schedule.
pub fn on_error(
    state: Option<&PageErrorState>,
    reload_pending: bool,
    now: u128,
) -> (PageErrorState, ErrorAction) {
    let mut next = state.cloned().unwrap_or_else(|| PageErrorState::new(now));
    next.updated_at = now;
    if next.status == "failed" {
        return (next, ErrorAction::GiveUp);
    }
    if reload_pending {
        return (next, ErrorAction::Ignore);
    }
    if next.attempts >= MAX_RETRIES {
        next.status = "failed".into();
        return (next, ErrorAction::GiveUp);
    }
    next.attempts += 1;
    next.status = "retrying".into();
    let delay = BACKOFF_SECS[(next.attempts - 1) as usize];
    (next.clone(), ErrorAction::Retry { attempt: next.attempts, delay_secs: delay })
}

/// Serialized per-account page-error info shipped in AppState.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageErrorInfo {
    pub status: String,
    pub attempt: u32,
    pub updated_at: u128,
}

impl From<&PageErrorState> for PageErrorInfo {
    fn from(s: &PageErrorState) -> Self {
        Self { status: s.status.clone(), attempt: s.attempts, updated_at: s.updated_at }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_schedule_and_cap() {
        let (s1, a1) = on_error(None, false, 1000);
        assert_eq!(a1, ErrorAction::Retry { attempt: 1, delay_secs: 3 });
        assert_eq!(s1.status, "retrying");
        let (s2, a2) = on_error(Some(&s1), false, 2000);
        assert_eq!(a2, ErrorAction::Retry { attempt: 2, delay_secs: 8 });
        let (s3, a3) = on_error(Some(&s2), false, 3000);
        assert_eq!(a3, ErrorAction::Retry { attempt: 3, delay_secs: 20 });
        // Fourth error document: retries exhausted, give up once.
        let (s4, a4) = on_error(Some(&s3), false, 4000);
        assert_eq!(a4, ErrorAction::GiveUp);
        assert_eq!(s4.status, "failed");
        assert_eq!(s4.attempts, MAX_RETRIES);
        // Further reports stay failed, never schedule again.
        let (s5, a5) = on_error(Some(&s4), false, 5000);
        assert_eq!(a5, ErrorAction::GiveUp);
        assert_eq!(s5.attempts, MAX_RETRIES);
    }

    #[test]
    fn duplicate_report_while_reload_pending_is_ignored() {
        let (s1, _) = on_error(None, false, 1000);
        let (s2, action) = on_error(Some(&s1), true, 1500);
        assert_eq!(action, ErrorAction::Ignore);
        assert_eq!(s2.attempts, 1, "不得重复计数/重复调度");
    }

    #[test]
    fn fresh_episode_after_clear_starts_over() {
        // Host clears state on MMPAGEOK / manual refresh; the next
        // error is a brand-new episode with full retries.
        let (_, action) = on_error(None, false, 9999);
        assert_eq!(action, ErrorAction::Retry { attempt: 1, delay_secs: 3 });
    }
}
