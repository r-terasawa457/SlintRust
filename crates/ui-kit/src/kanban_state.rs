//! State controllers for ReorderableList (with Optimistic Delete) and 3-column KanbanBoard.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReorderItem {
    pub id: String,
    pub title: String,
    pub tag: String,
}

#[derive(Debug, Clone)]
pub struct ReorderableListState {
    items: Vec<ReorderItem>,
}

impl Default for ReorderableListState {
    fn default() -> Self {
        Self::from_sample()
    }
}

impl ReorderableListState {
    pub fn from_sample() -> Self {
        Self {
            items: vec![
                ReorderItem {
                    id: "r1".into(),
                    title: "Skia バックエンド起動計測".into(),
                    tag: "Perf".into(),
                },
                ReorderItem {
                    id: "r2".into(),
                    title: "日本語 IME インライン変換確認".into(),
                    tag: "IME".into(),
                },
                ReorderItem {
                    id: "r3".into(),
                    title: "AccessKit / AT-SPI2 ツリー検証".into(),
                    tag: "A11y".into(),
                },
                ReorderItem {
                    id: "r4".into(),
                    title: "Wayland 分数スケーリング検証".into(),
                    tag: "HiDPI".into(),
                },
                ReorderItem {
                    id: "r5".into(),
                    title: "LTO + strip バイナリサイズ比較".into(),
                    tag: "Build".into(),
                },
            ],
        }
    }

    pub fn items(&self) -> &[ReorderItem] {
        &self.items
    }

    pub fn move_by_id(&mut self, drag_id: &str, target_id: &str) -> bool {
        if drag_id == target_id {
            return false;
        }
        let Some(from) = self.items.iter().position(|i| i.id == drag_id) else {
            return false;
        };
        let Some(to) = self.items.iter().position(|i| i.id == target_id) else {
            return false;
        };
        let item = self.items.remove(from);
        self.items.insert(to, item);
        true
    }

    pub fn move_up(&mut self, index: usize) -> bool {
        if index == 0 || index >= self.items.len() {
            return false;
        }
        self.items.swap(index, index - 1);
        true
    }

    pub fn move_down(&mut self, index: usize) -> bool {
        if index + 1 >= self.items.len() {
            return false;
        }
        self.items.swap(index, index + 1);
        true
    }

    pub fn delete_optimistic(&mut self, id: &str) -> Option<(usize, ReorderItem)> {
        let pos = self.items.iter().position(|i| i.id == id)?;
        Some((pos, self.items.remove(pos)))
    }

    pub fn restore_at(&mut self, index: usize, item: ReorderItem) {
        let pos = index.min(self.items.len());
        self.items.insert(pos, item);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KanbanCard {
    pub id: String,
    pub title: String,
    pub tag: String,
    /// 0 = Backlog, 1 = In Progress, 2 = Done
    pub column: usize,
}

#[derive(Debug, Clone)]
pub struct KanbanState {
    cards: Vec<KanbanCard>,
}

impl Default for KanbanState {
    fn default() -> Self {
        Self::from_sample()
    }
}

impl KanbanState {
    pub fn from_sample() -> Self {
        Self {
            cards: vec![
                KanbanCard {
                    id: "k1".into(),
                    title: "Windows 11 MS-IME 実機検証".into(),
                    tag: "Win11".into(),
                    column: 0,
                },
                KanbanCard {
                    id: "k2".into(),
                    title: "AppImage / .deb 配布検証".into(),
                    tag: "Package".into(),
                    column: 0,
                },
                KanbanCard {
                    id: "k3".into(),
                    title: "DragArea / DropArea 列間移動".into(),
                    tag: "DnD".into(),
                    column: 1,
                },
                KanbanCard {
                    id: "k4".into(),
                    title: "100k 行 LogViewer 仮想化".into(),
                    tag: "Perf".into(),
                    column: 1,
                },
                KanbanCard {
                    id: "k5".into(),
                    title: "10k DataGrid + TreeView".into(),
                    tag: "UI-Kit".into(),
                    column: 2,
                },
                KanbanCard {
                    id: "k6".into(),
                    title: "Command Palette (Ctrl+K)".into(),
                    tag: "UX".into(),
                    column: 2,
                },
            ],
        }
    }

    pub fn snapshot(&self) -> Vec<KanbanCard> {
        self.cards.clone()
    }

    pub fn restore(&mut self, cards: Vec<KanbanCard>) {
        self.cards = cards;
    }

    pub fn cards_in_column(&self, column: usize) -> Vec<&KanbanCard> {
        self.cards.iter().filter(|c| c.column == column).collect()
    }

    pub fn move_card(&mut self, card_id: &str, target_column: usize) -> bool {
        if target_column > 2 {
            return false;
        }
        let Some(card) = self.cards.iter_mut().find(|c| c.id == card_id) else {
            return false;
        };
        if card.column == target_column {
            return false;
        }
        card.column = target_column;
        true
    }

    pub fn shift_card(&mut self, card_id: &str, delta: isize) -> bool {
        let Some(card) = self.cards.iter().find(|c| c.id == card_id) else {
            return false;
        };
        let next = card.column as isize + delta;
        if !(0..=2).contains(&next) {
            return false;
        }
        self.move_card(card_id, next as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reorder_and_optimistic_delete_restore_work() {
        let mut list = ReorderableListState::from_sample();
        assert!(list.move_by_id("r1", "r3"));
        assert_eq!(list.items()[2].id, "r1");

        let (idx, removed) = list.delete_optimistic("r2").unwrap();
        assert_eq!(list.items().len(), 4);
        list.restore_at(idx, removed);
        assert_eq!(list.items().len(), 5);
    }

    #[test]
    fn kanban_moves_card_between_columns() {
        let mut board = KanbanState::from_sample();
        assert!(board.move_card("k1", 1));
        assert!(board.cards_in_column(1).iter().any(|c| c.id == "k1"));
        assert!(board.shift_card("k1", 1));
        assert!(board.cards_in_column(2).iter().any(|c| c.id == "k1"));
    }
}
