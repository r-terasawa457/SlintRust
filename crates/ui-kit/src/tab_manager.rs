//! Dynamic multi-tab state management (open, focus, close, pin, cycle).

/// Metadata for a single tab managed by [`TabManager`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabItem {
    pub id: String,
    pub title: String,
    pub category: String,
    pub closable: bool,
    pub pinned: bool,
    pub dirty: bool,
}

impl TabItem {
    pub fn new(
        id: impl Into<String>,
        title: impl Into<String>,
        category: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            category: category.into(),
            closable: true,
            pinned: false,
            dirty: false,
        }
    }
}

/// Manages open tabs, active selection, pin ordering, and close protection.
#[derive(Debug, Default, Clone)]
pub struct TabManager {
    tabs: Vec<TabItem>,
    active_index: usize,
}

impl TabManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn tabs(&self) -> &[TabItem] {
        &self.tabs
    }

    pub fn active_index(&self) -> usize {
        self.active_index
    }

    pub fn active_tab(&self) -> Option<&TabItem> {
        self.tabs.get(self.active_index)
    }

    /// Activates an existing tab with the same `id`, or inserts and activates it.
    pub fn open_or_focus(&mut self, item: TabItem) -> usize {
        if let Some(pos) = self.tabs.iter().position(|t| t.id == item.id) {
            self.active_index = pos;
            return pos;
        }
        self.open_new(item)
    }

    /// Always appends a new tab and activates it.
    pub fn open_new(&mut self, item: TabItem) -> usize {
        let idx = if item.pinned {
            let insert_at = self.tabs.iter().take_while(|t| t.pinned).count();
            self.tabs.insert(insert_at, item);
            insert_at
        } else {
            self.tabs.push(item);
            self.tabs.len() - 1
        };
        self.active_index = idx;
        idx
    }

    pub fn activate(&mut self, index: usize) -> bool {
        if index < self.tabs.len() {
            self.active_index = index;
            true
        } else {
            false
        }
    }

    /// Closes a tab unless it is pinned, non-closable, or the last remaining tab.
    pub fn close(&mut self, index: usize) -> bool {
        let Some(tab) = self.tabs.get(index) else {
            return false;
        };
        if !tab.closable || tab.pinned || self.tabs.len() <= 1 {
            return false;
        }
        self.tabs.remove(index);
        if self.active_index >= self.tabs.len() {
            self.active_index = self.tabs.len().saturating_sub(1);
        } else if index < self.active_index {
            self.active_index -= 1;
        }
        true
    }

    /// Toggles pin state and keeps pinned tabs grouped at the left.
    pub fn toggle_pin(&mut self, index: usize) -> Option<usize> {
        if index >= self.tabs.len() {
            return None;
        }
        let active_id = self.active_tab().map(|t| t.id.clone());
        let mut item = self.tabs.remove(index);
        item.pinned = !item.pinned;

        let target_idx = self.tabs.iter().take_while(|t| t.pinned).count();
        self.tabs.insert(target_idx, item);

        if let Some(active_id) = active_id
            && let Some(new_active) = self.tabs.iter().position(|t| t.id == active_id)
        {
            self.active_index = new_active;
        }
        Some(target_idx)
    }

    pub fn next_tab(&mut self) -> usize {
        if !self.tabs.is_empty() {
            self.active_index = (self.active_index + 1) % self.tabs.len();
        }
        self.active_index
    }

    pub fn prev_tab(&mut self) -> usize {
        if !self.tabs.is_empty() {
            self.active_index = (self.active_index + self.tabs.len() - 1) % self.tabs.len();
        }
        self.active_index
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_or_focus_reuses_existing_tab() {
        let mut mgr = TabManager::new();
        mgr.open_or_focus(TabItem::new("ws", "Workspace", "workspace"));
        mgr.open_or_focus(TabItem::new("data", "Data", "data"));
        assert_eq!(mgr.active_index(), 1);

        let idx = mgr.open_or_focus(TabItem::new("ws", "Workspace", "workspace"));
        assert_eq!(idx, 0);
        assert_eq!(mgr.tabs().len(), 2);
    }

    #[test]
    fn pinned_tab_moves_left_and_cannot_be_closed() {
        let mut mgr = TabManager::new();
        mgr.open_new(TabItem::new("a", "A", "workspace"));
        mgr.open_new(TabItem::new("b", "B", "data"));
        let new_pos = mgr.toggle_pin(1).unwrap();
        assert_eq!(new_pos, 0);
        assert!(mgr.tabs()[0].pinned);
        assert!(!mgr.close(0));
        assert!(mgr.close(1));
        assert_eq!(mgr.tabs().len(), 1);
    }

    #[test]
    fn cycle_next_and_prev_wraps_around() {
        let mut mgr = TabManager::new();
        mgr.open_new(TabItem::new("a", "A", "workspace"));
        mgr.open_new(TabItem::new("b", "B", "data"));
        mgr.open_new(TabItem::new("c", "C", "about"));
        mgr.activate(2);
        assert_eq!(mgr.next_tab(), 0);
        assert_eq!(mgr.prev_tab(), 2);
    }
}
