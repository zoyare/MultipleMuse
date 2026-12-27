//! New-message reminders (v0.12.3): pure decision logic over the
//! unread signal the injected script already reports (page-title
//! count / badge presence — never message content).
//!
//! A reminder fires when an account's unread count *increases*
//! (0 -> some, or N -> more) while the user is not looking at that
//! account, at most once per account per debounce window so a burst
//! of messages does not spam notifications. The tracker always
//! records the latest count, even when reminders are disabled or
//! the account is being viewed, so re-enabling / switching away
//! never replays stale unread as a "new" message.

use std::collections::HashMap;

/// Minimum gap between two reminders for the same account.
pub const DEBOUNCE_MS: u128 = 30_000;

#[derive(Default)]
pub struct UnreadTracker {
    /// Last observed unread count per account (badge-only = 1).
    counts: HashMap<String, u32>,
    /// Last reminder time per account (ms), for debounce.
    last_notified_ms: HashMap<String, u128>,
}

impl UnreadTracker {
    /// Observe a fresh unread count. Returns true when a reminder
    /// should fire now.
    pub fn observe(
        &mut self,
        account_id: &str,
        count: u32,
        now_ms: u128,
        enabled: bool,
        viewing: bool,
    ) -> bool {
        let prev = self.counts.get(account_id).copied().unwrap_or(0);
        self.counts.insert(account_id.to_string(), count);
        if !enabled || viewing || count <= prev {
            return false;
        }
        if let Some(&last) = self.last_notified_ms.get(account_id) {
            if now_ms.saturating_sub(last) < DEBOUNCE_MS {
                return false;
            }
        }
        self.last_notified_ms.insert(account_id.to_string(), now_ms);
        true
    }

    pub fn counts(&self) -> HashMap<String, u32> {
        self.counts
            .iter()
            .filter(|(_, &c)| c > 0)
            .map(|(id, &c)| (id.clone(), c))
            .collect()
    }

    /// The user opened/focused the account: its unread marker is
    /// cleared in the UI, so the baseline resets. The debounce
    /// timestamp is kept, so a page that immediately re-reports the
    /// same unread cannot re-notify within the window.
    pub fn reset_count(&mut self, account_id: &str) {
        self.counts.insert(account_id.to_string(), 0);
    }

    pub fn clear_all(&mut self) {
        self.counts.clear();
        self.last_notified_ms.clear();
    }
}

/// Stable positive notification id per account, so a notification
/// click can be mapped back to the account to open. FNV-1a over the
/// account id, folded into i32 range with a tag bit to avoid
/// colliding with ids other notifications might use (0/1...).
pub fn notification_id(account_id: &str) -> i32 {
    let mut hash: u32 = 0x811c_9dc5;
    for b in account_id.bytes() {
        hash ^= b as u32;
        hash = hash.wrapping_mul(0x0100_0193);
    }
    ((hash & 0x3fff_ffff) | 0x4000_0000) as i32
}

/// Notification body text: account name + count only, never content.
/// A badge-only signal reports 1 (= at least one), so only counts
/// above 1 are stated as a number.
pub fn notification_body(account_name: &str, count: u32) -> String {
    if count > 1 {
        format!("{account_name} 有 {count} 条未读消息")
    } else {
        format!("{account_name} 有新消息")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fires_on_increase_only() {
        let mut t = UnreadTracker::default();
        assert!(!t.observe("a", 0, 0, true, false));
        assert!(t.observe("a", 1, 1_000, true, false)); // 0 -> 1
        assert!(!t.observe("a", 1, 40_000, true, false)); // same
        assert!(t.observe("a", 3, 41_000, true, false)); // increase
        assert!(!t.observe("a", 2, 80_000, true, false)); // decrease
        assert!(t.observe("a", 5, 81_000, true, false));
    }

    #[test]
    fn debounces_bursts_per_account() {
        let mut t = UnreadTracker::default();
        assert!(t.observe("a", 1, 0, true, false));
        assert!(!t.observe("a", 2, 5_000, true, false));
        assert!(!t.observe("a", 4, 29_999, true, false));
        // Other accounts are not debounced by a's reminder.
        assert!(t.observe("b", 1, 5_000, true, false));
        // After the window, a further increase reminds again.
        assert!(t.observe("a", 6, 30_000, true, false));
    }

    #[test]
    fn viewing_account_never_reminds_and_no_replay() {
        let mut t = UnreadTracker::default();
        assert!(!t.observe("a", 2, 0, true, true));
        // Switching away with the same count must not replay.
        assert!(!t.observe("a", 2, 60_000, true, false));
        assert!(t.observe("a", 3, 61_000, true, false));
    }

    #[test]
    fn disabled_never_reminds_and_no_burst_on_enable() {
        let mut t = UnreadTracker::default();
        assert!(!t.observe("a", 3, 0, false, false));
        assert!(!t.observe("a", 3, 60_000, true, false));
        assert!(t.observe("a", 4, 61_000, true, false));
    }

    #[test]
    fn reset_count_keeps_debounce() {
        let mut t = UnreadTracker::default();
        assert!(t.observe("a", 1, 0, true, false));
        t.reset_count("a");
        assert!(!t.counts().contains_key("a"));
        // Page re-reports same unread right after focus: debounced.
        assert!(!t.observe("a", 1, 1_000, true, false));
        t.reset_count("a");
        assert!(t.observe("a", 1, 31_000, true, false));
    }

    #[test]
    fn notification_id_stable_positive_distinct() {
        assert_eq!(notification_id("acct-1"), notification_id("acct-1"));
        assert!(notification_id("acct-1") > 0);
        assert_ne!(notification_id("acct-1"), notification_id("acct-2"));
    }

    #[test]
    fn body_uses_name_and_count_only() {
        assert_eq!(notification_body("Pengu", 1), "Pengu 有新消息");
        assert_eq!(notification_body("Pengu", 3), "Pengu 有 3 条未读消息");
    }
}
