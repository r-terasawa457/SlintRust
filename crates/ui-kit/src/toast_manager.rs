//! Stackable Toast queue + Notification Center history ring buffer.

use std::collections::VecDeque;

const MAX_ACTIVE_TOASTS: usize = 4;
const MAX_HISTORY_ITEMS: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastSeverity {
    Info,
    Success,
    Warning,
    Error,
}

impl ToastSeverity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Success => "success",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }

    pub fn default_ttl_ms(self) -> u64 {
        match self {
            Self::Info => 4_000,
            Self::Success => 4_000,
            Self::Warning => 6_000,
            Self::Error => 8_000,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastEntry {
    pub id: u64,
    pub severity: ToastSeverity,
    pub title: String,
    pub message: String,
    pub action_label: String,
    pub undo_token: String,
    pub read: bool,
    pub seq_label: String,
    pub ttl_ms: u64,
    pub remaining_ms: u64,
}

#[derive(Debug, Default, Clone)]
pub struct ToastManager {
    next_id: u64,
    active: Vec<ToastEntry>,
    history: VecDeque<ToastEntry>,
    paused: bool,
}

impl ToastManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(
        &mut self,
        severity: ToastSeverity,
        title: impl Into<String>,
        message: impl Into<String>,
        action_label: impl Into<String>,
        undo_token: impl Into<String>,
    ) -> u64 {
        self.push_with_ttl(
            severity,
            title,
            message,
            action_label,
            undo_token,
            severity.default_ttl_ms(),
        )
    }

    pub fn push_with_ttl(
        &mut self,
        severity: ToastSeverity,
        title: impl Into<String>,
        message: impl Into<String>,
        action_label: impl Into<String>,
        undo_token: impl Into<String>,
        ttl_ms: u64,
    ) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        let entry = ToastEntry {
            id,
            severity,
            title: title.into(),
            message: message.into(),
            action_label: action_label.into(),
            undo_token: undo_token.into(),
            read: false,
            seq_label: format!("#{id:03}"),
            ttl_ms,
            remaining_ms: ttl_ms,
        };

        self.active.push(entry.clone());
        while self.active.len() > MAX_ACTIVE_TOASTS {
            self.active.remove(0);
        }

        self.history.push_front(entry);
        while self.history.len() > MAX_HISTORY_ITEMS {
            self.history.pop_back();
        }
        id
    }

    pub fn dismiss_active(&mut self, id: u64) {
        self.active.retain(|t| t.id != id);
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn has_active(&self) -> bool {
        !self.active.is_empty()
    }

    /// Advances active toast TTLs by `elapsed_ms`. Returns `true` if any toast expired.
    /// Does nothing while `paused` (e.g., pointer hovering over a toast).
    pub fn tick(&mut self, elapsed_ms: u64) -> bool {
        if self.paused || self.active.is_empty() || elapsed_ms == 0 {
            return false;
        }
        let before = self.active.len();
        for item in &mut self.active {
            if item.ttl_ms > 0 {
                item.remaining_ms = item.remaining_ms.saturating_sub(elapsed_ms);
            }
        }
        self.active.retain(|item| item.ttl_ms == 0 || item.remaining_ms > 0);
        self.active.len() != before
    }

    pub fn mark_all_read(&mut self) {
        for item in &mut self.history {
            item.read = true;
        }
    }

    pub fn clear_history(&mut self) {
        self.history.clear();
    }

    pub fn unread_count(&self) -> usize {
        self.history.iter().filter(|h| !h.read).count()
    }

    pub fn active_toasts(&self) -> &[ToastEntry] {
        &self.active
    }

    pub fn history(&self) -> &VecDeque<ToastEntry> {
        &self.history
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_queue_caps_at_four_and_tracks_unread() {
        let mut mgr = ToastManager::new();
        for i in 0..6 {
            mgr.push(ToastSeverity::Info, format!("T{i}"), "msg", "", "");
        }
        assert_eq!(mgr.active_toasts().len(), 4);
        assert_eq!(mgr.history().len(), 6);
        assert_eq!(mgr.unread_count(), 6);

        mgr.mark_all_read();
        assert_eq!(mgr.unread_count(), 0);
    }

    #[test]
    fn ttl_auto_dismisses_and_respects_hover_pause() {
        let mut mgr = ToastManager::new();
        mgr.push(ToastSeverity::Info, "Info", "4s ttl", "", "");
        mgr.push(ToastSeverity::Error, "Err", "8s ttl", "", "");
        assert!(mgr.has_active());
        assert_eq!(mgr.active_toasts().len(), 2);

        // Paused while hovering: nothing expires
        mgr.set_paused(true);
        assert!(mgr.is_paused());
        assert!(!mgr.tick(10_000));
        assert_eq!(mgr.active_toasts().len(), 2);

        // Resume: Info expires at 4_000ms, Error remains until 8_000ms
        mgr.set_paused(false);
        assert!(!mgr.tick(3_500));
        assert_eq!(mgr.active_toasts().len(), 2);
        assert!(mgr.tick(500));
        assert_eq!(mgr.active_toasts().len(), 1);
        assert_eq!(mgr.active_toasts()[0].severity, ToastSeverity::Error);

        assert!(mgr.tick(4_000));
        assert!(!mgr.has_active());
        // History stays intact
        assert_eq!(mgr.history().len(), 2);
    }
}
