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
}

#[derive(Debug, Default, Clone)]
pub struct ToastManager {
    next_id: u64,
    active: Vec<ToastEntry>,
    history: VecDeque<ToastEntry>,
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
}
