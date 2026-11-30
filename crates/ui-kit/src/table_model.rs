//! High-performance 10,000+ row DataGrid state with facet filtering, sorting, multi-select, column resize, and inline edit.

use std::collections::BTreeSet;
use std::time::Instant;

pub const DEFAULT_COLUMN_WIDTHS: [f32; 6] = [72.0, 260.0, 116.0, 108.0, 92.0, 96.0];
const MIN_COLUMN_WIDTH: f32 = 64.0;
const MAX_COLUMN_WIDTH: f32 = 420.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDirection {
    None,
    Ascending,
    Descending,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataRecord {
    pub id: u32,
    pub name: String,
    pub category: String,
    pub status: String,
    pub priority: String,
    pub latency_ms: u32,
    pub owner: String,
    pub dirty: bool,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TableFilter {
    pub query: String,
    pub status: Option<String>,
    pub priority: Option<String>,
    pub category: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DataGridState {
    records: Vec<DataRecord>,
    visible_indices: Vec<usize>,
    filter: TableFilter,
    sort_column: Option<usize>,
    sort_direction: SortDirection,
    column_widths: [f32; 6],
    selected_ids: BTreeSet<u32>,
    selection_anchor: Option<usize>,
    last_query_us: u128,
}

impl DataGridState {
    pub fn from_generated(count: usize) -> Self {
        let categories = ["Renderer", "UI-Kit", "IME", "Wayland", "AccessKit", "Perf"];
        let statuses = ["Open", "In Progress", "Done", "Blocked"];
        let priorities = ["High", "Medium", "Low"];
        let owners = ["Tanaka", "Sato", "Suzuki", "Alex", "Mika", "Ken"];
        let verbs = [
            "仮想化スクロール最適化",
            "日本語 IME 変換確定検証",
            "HiDPI 分数スケーリング調整",
            "Dark モードコントラスト修正",
            "AT-SPI2 ロール公開対応",
            "Wayland フォーカス遷移調査",
            "Skia バックエンド計測",
            "LTO バイナリサイズ削減",
        ];

        let mut records = Vec::with_capacity(count);
        for i in 0..count {
            let id = (i + 1) as u32;
            let cat = categories[i % categories.len()];
            let status = statuses[(i * 7 + 1) % statuses.len()];
            let priority = priorities[(i * 5 + 2) % priorities.len()];
            let owner = owners[(i * 3) % owners.len()];
            let verb = verbs[i % verbs.len()];
            let latency_ms = ((i * 37 + 13) % 480 + 4) as u32;

            records.push(DataRecord {
                id,
                name: format!("{verb} #{id:05}"),
                category: cat.to_string(),
                status: status.to_string(),
                priority: priority.to_string(),
                latency_ms,
                owner: owner.to_string(),
                dirty: false,
            });
        }

        let mut state = Self {
            records,
            visible_indices: Vec::with_capacity(count),
            filter: TableFilter::default(),
            sort_column: None,
            sort_direction: SortDirection::None,
            column_widths: DEFAULT_COLUMN_WIDTHS,
            selected_ids: BTreeSet::new(),
            selection_anchor: None,
            last_query_us: 0,
        };
        state.rebuild_view();
        state
    }

    pub fn total_len(&self) -> usize {
        self.records.len()
    }

    pub fn visible_len(&self) -> usize {
        self.visible_indices.len()
    }

    pub fn get_visible(&self, visible_row: usize) -> Option<&DataRecord> {
        let &rec_idx = self.visible_indices.get(visible_row)?;
        self.records.get(rec_idx)
    }

    pub fn filter(&self) -> &TableFilter {
        &self.filter
    }

    pub fn sort_column(&self) -> Option<usize> {
        self.sort_column
    }

    pub fn sort_direction(&self) -> SortDirection {
        self.sort_direction
    }

    pub fn column_widths(&self) -> [f32; 6] {
        self.column_widths
    }

    pub fn last_query_duration_us(&self) -> u128 {
        self.last_query_us
    }

    pub fn set_query(&mut self, query: &str) {
        self.filter.query = query.trim().to_string();
        self.rebuild_view();
    }

    pub fn toggle_status_filter(&mut self, status: &str) {
        if self.filter.status.as_deref() == Some(status) {
            self.filter.status = None;
        } else {
            self.filter.status = Some(status.to_string());
        }
        self.rebuild_view();
    }

    pub fn toggle_priority_filter(&mut self, priority: &str) {
        if self.filter.priority.as_deref() == Some(priority) {
            self.filter.priority = None;
        } else {
            self.filter.priority = Some(priority.to_string());
        }
        self.rebuild_view();
    }

    pub fn toggle_category_filter(&mut self, category: &str) {
        if self.filter.category.as_deref() == Some(category) {
            self.filter.category = None;
        } else {
            self.filter.category = Some(category.to_string());
        }
        self.rebuild_view();
    }

    pub fn remove_filter_by_key(&mut self, key: &str) {
        match key {
            "status" => self.filter.status = None,
            "priority" => self.filter.priority = None,
            "category" => self.filter.category = None,
            "query" => self.filter.query.clear(),
            _ => return,
        }
        self.rebuild_view();
    }

    pub fn clear_filters(&mut self) {
        self.filter = TableFilter::default();
        self.rebuild_view();
    }

    pub fn active_filter_chips(&self) -> Vec<(String, String)> {
        let mut chips = Vec::new();
        if let Some(ref s) = self.filter.status {
            chips.push(("status".to_string(), format!("status: {s}")));
        }
        if let Some(ref p) = self.filter.priority {
            chips.push(("priority".to_string(), format!("priority: {p}")));
        }
        if let Some(ref c) = self.filter.category {
            chips.push(("category".to_string(), format!("category: {c}")));
        }
        if !self.filter.query.is_empty() {
            chips.push(("query".to_string(), format!("query: {}", self.filter.query)));
        }
        chips
    }

    pub fn toggle_sort(&mut self, col: usize) {
        if col >= self.column_widths.len() {
            return;
        }
        if self.sort_column == Some(col) {
            self.sort_direction = match self.sort_direction {
                SortDirection::None => SortDirection::Ascending,
                SortDirection::Ascending => SortDirection::Descending,
                SortDirection::Descending => SortDirection::None,
            };
            if self.sort_direction == SortDirection::None {
                self.sort_column = None;
            }
        } else {
            self.sort_column = Some(col);
            self.sort_direction = SortDirection::Ascending;
        }
        self.rebuild_view();
    }

    pub fn resize_column(&mut self, col: usize, delta: f32) -> f32 {
        if col >= self.column_widths.len() {
            return 0.0;
        }
        self.column_widths[col] =
            (self.column_widths[col] + delta).clamp(MIN_COLUMN_WIDTH, MAX_COLUMN_WIDTH);
        self.column_widths[col]
    }

    pub fn toggle_row_selection(&mut self, visible_row: usize, range_extend: bool, additive: bool) {
        let Some(&rec_idx) = self.visible_indices.get(visible_row) else {
            return;
        };
        let target_id = self.records[rec_idx].id;

        if range_extend && let Some(anchor) = self.selection_anchor {
            let start = anchor.min(visible_row);
            let end = anchor.max(visible_row).min(self.visible_indices.len() - 1);
            if !additive {
                self.selected_ids.clear();
            }
            for row in start..=end {
                let id = self.records[self.visible_indices[row]].id;
                self.selected_ids.insert(id);
            }
            return;
        }

        if additive {
            if !self.selected_ids.remove(&target_id) {
                self.selected_ids.insert(target_id);
            }
        } else {
            self.selected_ids.clear();
            self.selected_ids.insert(target_id);
        }
        self.selection_anchor = Some(visible_row);
    }

    pub fn select_all_visible(&mut self) {
        for &rec_idx in &self.visible_indices {
            self.selected_ids.insert(self.records[rec_idx].id);
        }
    }

    pub fn clear_selection(&mut self) {
        self.selected_ids.clear();
        self.selection_anchor = None;
    }

    pub fn selected_count(&self) -> usize {
        self.selected_ids.len()
    }

    pub fn is_selected(&self, record_id: u32) -> bool {
        self.selected_ids.contains(&record_id)
    }

    pub fn update_record_name(&mut self, record_id: u32, new_name: String) -> bool {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return false;
        }
        if let Some(rec) = self.records.iter_mut().find(|r| r.id == record_id) {
            rec.name = trimmed.to_string();
            rec.dirty = true;
            return true;
        }
        false
    }

    fn rebuild_view(&mut self) {
        let t0 = Instant::now();
        let query_lc = self.filter.query.to_lowercase();

        self.visible_indices.clear();
        for (idx, rec) in self.records.iter().enumerate() {
            if let Some(ref s) = self.filter.status
                && rec.status != *s
            {
                continue;
            }
            if let Some(ref p) = self.filter.priority
                && rec.priority != *p
            {
                continue;
            }
            if let Some(ref c) = self.filter.category
                && rec.category != *c
            {
                continue;
            }
            if !query_lc.is_empty()
                && !rec.name.to_lowercase().contains(&query_lc)
                && !rec.category.to_lowercase().contains(&query_lc)
                && !rec.owner.to_lowercase().contains(&query_lc)
                && !rec.id.to_string().contains(&query_lc)
            {
                continue;
            }
            self.visible_indices.push(idx);
        }

        if let Some(col) = self.sort_column
            && self.sort_direction != SortDirection::None
        {
            let records = &self.records;
            let asc = self.sort_direction == SortDirection::Ascending;
            self.visible_indices.sort_unstable_by(|&a, &b| {
                let ra = &records[a];
                let rb = &records[b];
                let ord = match col {
                    0 => ra.id.cmp(&rb.id),
                    1 => ra.name.cmp(&rb.name),
                    2 => ra.category.cmp(&rb.category),
                    3 => ra.status.cmp(&rb.status),
                    4 => ra.priority.cmp(&rb.priority),
                    5 => ra.latency_ms.cmp(&rb.latency_ms),
                    _ => ra.id.cmp(&rb.id),
                };
                if asc { ord } else { ord.reverse() }
            });
        }

        self.last_query_us = t0.elapsed().as_micros();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_10k_rows_and_filters_accurately() {
        let mut grid = DataGridState::from_generated(10_000);
        assert_eq!(grid.total_len(), 10_000);
        assert_eq!(grid.visible_len(), 10_000);

        grid.toggle_status_filter("Open");
        grid.toggle_priority_filter("High");
        assert!(grid.visible_len() > 0 && grid.visible_len() < 10_000);
        assert_eq!(grid.active_filter_chips().len(), 2);

        for i in 0..grid.visible_len().min(20) {
            let rec = grid.get_visible(i).unwrap();
            assert_eq!(rec.status, "Open");
            assert_eq!(rec.priority, "High");
        }
    }

    #[test]
    fn numeric_sort_and_multi_selection_work() {
        let mut grid = DataGridState::from_generated(200);
        grid.toggle_sort(5); // latency ascending
        assert!(grid.get_visible(0).unwrap().latency_ms <= grid.get_visible(1).unwrap().latency_ms);

        grid.toggle_sort(5); // latency descending
        assert!(grid.get_visible(0).unwrap().latency_ms >= grid.get_visible(1).unwrap().latency_ms);

        grid.toggle_row_selection(2, false, false);
        grid.toggle_row_selection(6, true, false);
        assert_eq!(grid.selected_count(), 5);
    }

    #[test]
    fn inline_edit_and_column_resize_clamp() {
        let mut grid = DataGridState::from_generated(10);
        assert!(grid.update_record_name(1, "更新後タスク名".into()));
        assert!(grid.get_visible(0).unwrap().dirty);
        assert_eq!(grid.get_visible(0).unwrap().name, "更新後タスク名");

        assert_eq!(grid.resize_column(1, -1000.0), MIN_COLUMN_WIDTH);
        assert_eq!(grid.resize_column(1, 1000.0), MAX_COLUMN_WIDTH);
    }
}
