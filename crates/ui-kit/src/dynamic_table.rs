//! Schema-agnostic pure-Rust dynamic-column table state controller (zero external dependencies).
//!
//! Solves Slint's fixed-struct-field DataGrid limitation by storing arbitrary runtime columns
//! (`DynamicColumnSpec`) and typed cell values (`CellValue`), supporting:
//! - Arbitrary N columns (discovered at runtime from SQLite / CSV / JSON)
//! - Type-aware ASC/DESC sorting
//! - Column filters (`Contains`, `Eq`, `Gt`, `Lt`, `IsNull`)
//! - Live column width resizing with min/max clamping
//! - Inline cell editing with dirty-cell tracking & Undo support
//! - Numeric column summary stats (min, max, avg, median, null count) & 8-bin histogram

use std::cmp::Ordering;
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnTypeTag {
    Integer,
    Real,
    Text,
    Blob,
    Any,
}

impl ColumnTypeTag {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Integer => "INT",
            Self::Real => "REAL",
            Self::Text => "TEXT",
            Self::Blob => "BLOB",
            Self::Any => "ANY",
        }
    }

    pub fn is_numeric(self) -> bool {
        matches!(self, Self::Integer | Self::Real)
    }

    pub fn from_sql_type(decl: &str) -> Self {
        let up = decl.to_ascii_uppercase();
        if up.contains("INT") {
            Self::Integer
        } else if up.contains("REAL") || up.contains("FLOA") || up.contains("DOUB") || up.contains("NUM") {
            Self::Real
        } else if up.contains("BLOB") {
            Self::Blob
        } else if up.contains("CHAR") || up.contains("TEXT") || up.contains("CLOB") {
            Self::Text
        } else {
            Self::Any
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DynamicColumnSpec {
    pub name: String,
    pub type_tag: ColumnTypeTag,
    pub width_px: f32,
}

impl DynamicColumnSpec {
    pub fn new(name: impl Into<String>, type_tag: ColumnTypeTag, width_px: f32) -> Self {
        Self {
            name: name.into(),
            type_tag,
            width_px: width_px.clamp(64.0, 520.0),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum CellValue {
    Null,
    Int(i64),
    Float(f64),
    Text(String),
    Blob(Vec<u8>),
}

impl CellValue {
    pub fn display_text(&self) -> String {
        match self {
            Self::Null => "NULL".to_string(),
            Self::Int(v) => v.to_string(),
            Self::Float(v) => {
                if (v.fract()).abs() < 1e-9 && v.abs() < 1e12 {
                    format!("{v:.1}")
                } else {
                    format!("{v:.3}")
                }
            }
            Self::Text(s) => s.clone(),
            Self::Blob(bytes) => format!("<BLOB {}B>", bytes.len()),
        }
    }

    /// Full-precision text representation used when opening an inline editor or Cell Inspector.
    pub fn edit_text(&self) -> String {
        match self {
            Self::Null => String::new(),
            Self::Int(v) => v.to_string(),
            Self::Float(v) => v.to_string(),
            Self::Text(s) => s.clone(),
            Self::Blob(bytes) => format!("<BLOB {}B>", bytes.len()),
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    pub fn is_blob(&self) -> bool {
        matches!(self, Self::Blob(_))
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Int(v) => Some(*v as f64),
            Self::Float(v) if v.is_finite() => Some(*v),
            Self::Text(s) => s.trim().parse::<f64>().ok().filter(|v| v.is_finite()),
            Self::Null | Self::Float(_) | Self::Blob(_) => None,
        }
    }

    pub fn parse_for_type(raw: &str, tag: ColumnTypeTag) -> Self {
        let trimmed = raw.trim();
        if trimmed.eq_ignore_ascii_case("NULL") {
            return Self::Null;
        }
        match tag {
            ColumnTypeTag::Integer => trimmed
                .parse::<i64>()
                .map(Self::Int)
                .unwrap_or_else(|_| Self::Text(raw.to_string())),
            ColumnTypeTag::Real => trimmed
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .map(Self::Float)
                .unwrap_or_else(|| Self::Text(raw.to_string())),
            _ => Self::Text(raw.to_string()),
        }
    }

    pub fn cmp_typed(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Null, Self::Null) => Ordering::Equal,
            (Self::Null, _) => Ordering::Less,
            (_, Self::Null) => Ordering::Greater,
            (Self::Int(a), Self::Int(b)) => a.cmp(b),
            (Self::Float(a), Self::Float(b)) => a.total_cmp(b),
            (Self::Int(a), Self::Float(b)) => (*a as f64).total_cmp(b),
            (Self::Float(a), Self::Int(b)) => a.total_cmp(&(*b as f64)),
            _ => self.display_text().to_lowercase().cmp(&other.display_text().to_lowercase()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DynamicSortDirection {
    None,
    Ascending,
    Descending,
}

impl DynamicSortDirection {
    pub fn as_i32(self) -> i32 {
        match self {
            Self::None => 0,
            Self::Ascending => 1,
            Self::Descending => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterOperator {
    Contains,
    Equals,
    GreaterThan,
    LessThan,
    IsNull,
    NotEquals,
    GreaterOrEqual,
    LessOrEqual,
    IsNotNull,
}

impl FilterOperator {
    pub fn from_index(idx: i32) -> Self {
        match idx {
            1 => Self::Equals,
            2 => Self::GreaterThan,
            3 => Self::LessThan,
            4 => Self::IsNull,
            5 => Self::NotEquals,
            6 => Self::GreaterOrEqual,
            7 => Self::LessOrEqual,
            8 => Self::IsNotNull,
            _ => Self::Contains,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Contains => "contains",
            Self::Equals => "=",
            Self::GreaterThan => ">",
            Self::LessThan => "<",
            Self::IsNull => "IS NULL",
            Self::NotEquals => "!=",
            Self::GreaterOrEqual => ">=",
            Self::LessOrEqual => "<=",
            Self::IsNotNull => "IS NOT NULL",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ColumnFilter {
    pub col_index: usize,
    pub op: FilterOperator,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CellEditUndo {
    pub raw_row: usize,
    pub col_index: usize,
    pub old_value: CellValue,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HistogramBin {
    pub label: String,
    pub count: usize,
    pub ratio: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ColumnStats {
    pub column_name: String,
    pub total_rows: usize,
    pub non_null_count: usize,
    pub null_count: usize,
    pub numeric_count: usize,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub avg: Option<f64>,
    pub median: Option<f64>,
    pub bins: Vec<HistogramBin>,
}

#[derive(Debug, Clone)]
pub struct DynamicTableState {
    columns: Vec<DynamicColumnSpec>,
    rows: Vec<Vec<CellValue>>,
    rowids: Vec<Option<i64>>,
    visible_indices: Vec<usize>,
    sort_col: Option<usize>,
    sort_dir: DynamicSortDirection,
    filters: Vec<ColumnFilter>,
    selected_visible_row: Option<usize>,
    dirty_cells: HashSet<(usize, usize)>,
    undo_history: Vec<CellEditUndo>,
}

impl Default for DynamicTableState {
    fn default() -> Self {
        Self::empty()
    }
}

impl DynamicTableState {
    pub fn empty() -> Self {
        Self {
            columns: Vec::new(),
            rows: Vec::new(),
            rowids: Vec::new(),
            visible_indices: Vec::new(),
            sort_col: None,
            sort_dir: DynamicSortDirection::None,
            filters: Vec::new(),
            selected_visible_row: None,
            dirty_cells: HashSet::new(),
            undo_history: Vec::new(),
        }
    }

    pub fn from_data(
        columns: Vec<DynamicColumnSpec>,
        rows: Vec<Vec<CellValue>>,
        rowids: Vec<Option<i64>>,
    ) -> Self {
        let len = rows.len();
        let normalized_rowids = if rowids.len() == len {
            rowids
        } else {
            vec![None; len]
        };
        let visible_indices: Vec<usize> = (0..len).collect();
        Self {
            columns,
            rows,
            rowids: normalized_rowids,
            visible_indices,
            sort_col: None,
            sort_dir: DynamicSortDirection::None,
            filters: Vec::new(),
            selected_visible_row: None,
            dirty_cells: HashSet::new(),
            undo_history: Vec::new(),
        }
    }

    pub fn columns(&self) -> &[DynamicColumnSpec] {
        &self.columns
    }

    pub fn col_count(&self) -> usize {
        self.columns.len()
    }

    pub fn total_rows(&self) -> usize {
        self.rows.len()
    }

    pub fn visible_rows(&self) -> usize {
        self.visible_indices.len()
    }

    pub fn sort_column(&self) -> Option<usize> {
        self.sort_col
    }

    pub fn sort_direction(&self) -> DynamicSortDirection {
        self.sort_dir
    }

    pub fn selected_visible_row(&self) -> Option<usize> {
        self.selected_visible_row
    }

    pub fn select_visible_row(&mut self, row: Option<usize>) {
        self.selected_visible_row = row.filter(|&r| r < self.visible_indices.len());
    }

    pub fn total_width_px(&self) -> f32 {
        56.0 + self.columns.iter().map(|c| c.width_px).sum::<f32>()
    }

    pub fn get_visible_row(&self, visible_row: usize) -> Option<(usize, Option<i64>, &[CellValue])> {
        let &raw_idx = self.visible_indices.get(visible_row)?;
        let cells = self.rows.get(raw_idx)?;
        let rowid = self.rowids.get(raw_idx).copied().flatten();
        Some((raw_idx, rowid, cells.as_slice()))
    }

    pub fn is_cell_dirty(&self, raw_row: usize, col_index: usize) -> bool {
        self.dirty_cells.contains(&(raw_row, col_index))
    }

    pub fn dirty_count(&self) -> usize {
        self.dirty_cells.len()
    }

    pub fn resize_column(&mut self, col_index: usize, delta_px: f32) -> bool {
        let Some(col) = self.columns.get_mut(col_index) else {
            return false;
        };
        let next = (col.width_px + delta_px).clamp(64.0, 520.0);
        if (next - col.width_px).abs() < 0.5 {
            return false;
        }
        col.width_px = next;
        true
    }

    pub fn toggle_sort(&mut self, col_index: usize) {
        if col_index >= self.columns.len() {
            return;
        }
        if self.sort_col == Some(col_index) {
            self.sort_dir = match self.sort_dir {
                DynamicSortDirection::None => DynamicSortDirection::Ascending,
                DynamicSortDirection::Ascending => DynamicSortDirection::Descending,
                DynamicSortDirection::Descending => {
                    self.sort_col = None;
                    DynamicSortDirection::None
                }
            };
        } else {
            self.sort_col = Some(col_index);
            self.sort_dir = DynamicSortDirection::Ascending;
        }
        self.rebuild_visible();
    }

    pub fn set_filter(&mut self, filter: Option<ColumnFilter>) {
        self.filters.clear();
        if let Some(f) = filter {
            self.filters.push(f);
        }
        self.selected_visible_row = None;
        self.rebuild_visible();
    }

    pub fn active_filter(&self) -> Option<&ColumnFilter> {
        self.filters.first()
    }

    pub fn filters(&self) -> &[ColumnFilter] {
        &self.filters
    }

    pub fn add_filter(&mut self, filter: ColumnFilter) {
        if let Some(existing) = self
            .filters
            .iter_mut()
            .find(|f| f.col_index == filter.col_index && f.op == filter.op)
        {
            existing.value = filter.value;
        } else {
            self.filters.push(filter);
        }
        self.selected_visible_row = None;
        self.rebuild_visible();
    }

    pub fn remove_filter(&mut self, index: usize) {
        if index < self.filters.len() {
            self.filters.remove(index);
            self.selected_visible_row = None;
            self.rebuild_visible();
        }
    }

    pub fn clear_filters(&mut self) {
        self.filters.clear();
        self.selected_visible_row = None;
        self.rebuild_visible();
    }

    /// Append a new row to the table and rebuild visible indices.
    pub fn append_row(&mut self, row: Vec<CellValue>, rowid: Option<i64>) -> usize {
        let raw_idx = self.rows.len();
        self.rows.push(row);
        self.rowids.push(rowid);
        self.rebuild_visible();
        raw_idx
    }

    /// Remove a visible row, adjusting `dirty_cells` and `undo_history` raw-row indices.
    pub fn remove_visible_row(
        &mut self,
        visible_row: usize,
    ) -> Option<(usize, Vec<CellValue>, Option<i64>)> {
        let &raw_row = self.visible_indices.get(visible_row)?;
        let removed_row = self.rows.remove(raw_row);
        let removed_rowid = self.rowids.remove(raw_row);

        let updated_dirty: HashSet<(usize, usize)> = self
            .dirty_cells
            .iter()
            .filter_map(|&(r, c)| {
                if r == raw_row {
                    None
                } else if r > raw_row {
                    Some((r - 1, c))
                } else {
                    Some((r, c))
                }
            })
            .collect();
        self.dirty_cells = updated_dirty;

        self.undo_history.retain_mut(|u| {
            if u.raw_row == raw_row {
                false
            } else {
                if u.raw_row > raw_row {
                    u.raw_row -= 1;
                }
                true
            }
        });

        self.rebuild_visible();
        if self.visible_indices.is_empty() {
            self.selected_visible_row = None;
        } else if let Some(sel) = self.selected_visible_row {
            self.selected_visible_row = Some(sel.min(self.visible_indices.len() - 1));
        }
        Some((raw_row, removed_row, removed_rowid))
    }

    /// Remove a row by its SQLite `rowid`, adjusting `dirty_cells` and `undo_history`.
    pub fn remove_by_rowid(&mut self, target_rowid: i64) -> Option<(usize, Vec<CellValue>)> {
        let raw_row = self.rowids.iter().position(|r| *r == Some(target_rowid))?;
        let removed_row = self.rows.remove(raw_row);
        self.rowids.remove(raw_row);

        let updated_dirty: HashSet<(usize, usize)> = self
            .dirty_cells
            .iter()
            .filter_map(|&(r, c)| {
                if r == raw_row {
                    None
                } else if r > raw_row {
                    Some((r - 1, c))
                } else {
                    Some((r, c))
                }
            })
            .collect();
        self.dirty_cells = updated_dirty;

        self.undo_history.retain_mut(|u| {
            if u.raw_row == raw_row {
                false
            } else {
                if u.raw_row > raw_row {
                    u.raw_row -= 1;
                }
                true
            }
        });

        self.rebuild_visible();
        if self.visible_indices.is_empty() {
            self.selected_visible_row = None;
        } else if let Some(sel) = self.selected_visible_row {
            self.selected_visible_row = Some(sel.min(self.visible_indices.len() - 1));
        }
        Some((raw_row, removed_row))
    }

    /// Re-insert a previously removed row at `raw_row`, shifting `dirty_cells` & `undo_history` up.
    pub fn reinsert_raw_row(
        &mut self,
        raw_row: usize,
        row: Vec<CellValue>,
        rowid: Option<i64>,
    ) {
        let pos = raw_row.min(self.rows.len());
        self.rows.insert(pos, row);
        self.rowids.insert(pos, rowid);

        let updated_dirty: HashSet<(usize, usize)> = self
            .dirty_cells
            .iter()
            .map(|&(r, c)| if r >= pos { (r + 1, c) } else { (r, c) })
            .collect();
        self.dirty_cells = updated_dirty;

        for u in &mut self.undo_history {
            if u.raw_row >= pos {
                u.raw_row += 1;
            }
        }
        self.rebuild_visible();
    }

    /// Edit a cell at `(visible_row, col_index)` and return `(raw_row, rowid, new_value)`.
    pub fn edit_cell(
        &mut self,
        visible_row: usize,
        col_index: usize,
        new_raw_text: &str,
    ) -> Option<(usize, Option<i64>, CellValue)> {
        let &raw_row = self.visible_indices.get(visible_row)?;
        let col_tag = self.columns.get(col_index)?.type_tag;
        let row = self.rows.get_mut(raw_row)?;
        if col_index >= row.len() {
            return None;
        }
        // Never overwrite binary BLOB cells with text edits.
        if row[col_index].is_blob() {
            return None;
        }
        // Pressing Enter on an untouched NULL cell (which opens as "") must remain a no-op.
        if row[col_index].is_null() && new_raw_text.is_empty() {
            return None;
        }
        let parsed = CellValue::parse_for_type(new_raw_text, col_tag);
        if row[col_index] == parsed {
            return None;
        }
        let old_value = std::mem::replace(&mut row[col_index], parsed.clone());
        self.dirty_cells.insert((raw_row, col_index));
        self.undo_history.push(CellEditUndo {
            raw_row,
            col_index,
            old_value,
        });
        let rowid = self.rowids.get(raw_row).copied().flatten();
        Some((raw_row, rowid, parsed))
    }

    /// Explicitly set a cell to `NULL` (refuses BLOB cells or cells that are already NULL).
    pub fn set_cell_null(
        &mut self,
        visible_row: usize,
        col_index: usize,
    ) -> Option<(usize, Option<i64>, CellValue)> {
        let &raw_row = self.visible_indices.get(visible_row)?;
        let row = self.rows.get_mut(raw_row)?;
        if col_index >= row.len() || row[col_index].is_blob() || row[col_index].is_null() {
            return None;
        }
        let old_value = std::mem::replace(&mut row[col_index], CellValue::Null);
        self.dirty_cells.insert((raw_row, col_index));
        self.undo_history.push(CellEditUndo {
            raw_row,
            col_index,
            old_value,
        });
        let rowid = self.rowids.get(raw_row).copied().flatten();
        Some((raw_row, rowid, CellValue::Null))
    }

    pub fn undo_last_edit(&mut self) -> Option<(usize, Option<i64>, usize, CellValue)> {
        let edit = self.undo_history.pop()?;
        let row = self.rows.get_mut(edit.raw_row)?;
        if edit.col_index < row.len() {
            row[edit.col_index] = edit.old_value.clone();
            let still_dirty = self
                .undo_history
                .iter()
                .any(|e| e.raw_row == edit.raw_row && e.col_index == edit.col_index);
            if !still_dirty {
                self.dirty_cells.remove(&(edit.raw_row, edit.col_index));
            }
        }
        let rowid = self.rowids.get(edit.raw_row).copied().flatten();
        Some((edit.raw_row, rowid, edit.col_index, edit.old_value))
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_history.is_empty()
    }

    /// Compute summary statistics & an 8-bin histogram for the specified column over visible rows.
    pub fn compute_column_stats(&self, col_index: usize, bin_count: usize) -> Option<ColumnStats> {
        let col = self.columns.get(col_index)?;
        let bins_n = bin_count.clamp(2, 16);
        let mut null_count = 0usize;
        let mut nums = Vec::new();

        for &raw_idx in &self.visible_indices {
            if let Some(cell) = self.rows.get(raw_idx).and_then(|r| r.get(col_index)) {
                if cell.is_null() {
                    null_count += 1;
                } else if let Some(v) = cell.as_f64() {
                    nums.push(v);
                }
            }
        }

        let total_rows = self.visible_indices.len();
        let non_null_count = total_rows.saturating_sub(null_count);
        let numeric_count = nums.len();

        if nums.is_empty() {
            return Some(ColumnStats {
                column_name: col.name.clone(),
                total_rows,
                non_null_count,
                null_count,
                numeric_count: 0,
                min: None,
                max: None,
                avg: None,
                median: None,
                bins: Vec::new(),
            });
        }

        nums.sort_by(|a, b| a.total_cmp(b));
        let min = nums[0];
        let max = nums[nums.len() - 1];
        let sum: f64 = nums.iter().sum();
        let avg = sum / nums.len() as f64;
        let median = if nums.len().is_multiple_of(2) {
            (nums[nums.len() / 2 - 1] + nums[nums.len() / 2]) / 2.0
        } else {
            nums[nums.len() / 2]
        };

        let span = (max - min).max(1e-9);
        let mut counts = vec![0usize; bins_n];
        for &v in &nums {
            let norm = ((v - min) / span).clamp(0.0, 1.0);
            let idx = ((norm * bins_n as f64).floor() as usize).min(bins_n - 1);
            counts[idx] += 1;
        }
        let max_count = counts.iter().copied().max().unwrap_or(1).max(1);
        let bins = counts
            .into_iter()
            .enumerate()
            .map(|(i, count)| {
                let lo = min + (span * i as f64) / bins_n as f64;
                let hi = min + (span * (i + 1) as f64) / bins_n as f64;
                HistogramBin {
                    label: format!("{lo:.0}-{hi:.0}"),
                    count,
                    ratio: count as f32 / max_count as f32,
                }
            })
            .collect();

        Some(ColumnStats {
            column_name: col.name.clone(),
            total_rows,
            non_null_count,
            null_count,
            numeric_count,
            min: Some(min),
            max: Some(max),
            avg: Some(avg),
            median: Some(median),
            bins,
        })
    }

    fn rebuild_visible(&mut self) {
        self.visible_indices.clear();
        for (idx, row) in self.rows.iter().enumerate() {
            if !self.filters.iter().all(|f| row_matches_filter(row, f)) {
                continue;
            }
            self.visible_indices.push(idx);
        }

        if let Some(col_idx) = self.sort_col
            && self.sort_dir != DynamicSortDirection::None
        {
            let desc = self.sort_dir == DynamicSortDirection::Descending;
            self.visible_indices.sort_by(|&a, &b| {
                let ca = self.rows[a].get(col_idx).unwrap_or(&CellValue::Null);
                let cb = self.rows[b].get(col_idx).unwrap_or(&CellValue::Null);
                let ord = ca.cmp_typed(cb);
                if desc { ord.reverse() } else { ord }
            });
        }
    }
}

fn row_matches_filter(row: &[CellValue], filter: &ColumnFilter) -> bool {
    let cell = row.get(filter.col_index).unwrap_or(&CellValue::Null);
    match filter.op {
        FilterOperator::IsNull => cell.is_null(),
        FilterOperator::IsNotNull => !cell.is_null(),
        FilterOperator::Contains => {
            let needle = filter.value.trim().to_lowercase();
            if needle.is_empty() {
                return true;
            }
            cell.display_text().to_lowercase().contains(&needle)
        }
        FilterOperator::Equals => {
            let needle = filter.value.trim();
            if needle.is_empty() {
                return true;
            }
            if let (Some(cv), Ok(nv)) = (cell.as_f64(), needle.parse::<f64>()) {
                return (cv - nv).abs() < 1e-9;
            }
            cell.display_text().eq_ignore_ascii_case(needle)
        }
        FilterOperator::NotEquals => {
            let needle = filter.value.trim();
            if needle.is_empty() {
                return true;
            }
            if let (Some(cv), Ok(nv)) = (cell.as_f64(), needle.parse::<f64>()) {
                return (cv - nv).abs() >= 1e-9;
            }
            !cell.display_text().eq_ignore_ascii_case(needle)
        }
        FilterOperator::GreaterThan => {
            let needle = filter.value.trim();
            if let Ok(threshold) = needle.parse::<f64>() {
                return cell.as_f64().is_some_and(|v| v > threshold);
            }
            if needle.is_empty() {
                return true;
            }
            !cell.is_null() && cell.display_text().as_str() > needle
        }
        FilterOperator::GreaterOrEqual => {
            let needle = filter.value.trim();
            if let Ok(threshold) = needle.parse::<f64>() {
                return cell.as_f64().is_some_and(|v| v >= threshold);
            }
            if needle.is_empty() {
                return true;
            }
            !cell.is_null() && cell.display_text().as_str() >= needle
        }
        FilterOperator::LessThan => {
            let needle = filter.value.trim();
            if let Ok(threshold) = needle.parse::<f64>() {
                return cell.as_f64().is_some_and(|v| v < threshold);
            }
            if needle.is_empty() {
                return true;
            }
            !cell.is_null() && cell.display_text().as_str() < needle
        }
        FilterOperator::LessOrEqual => {
            let needle = filter.value.trim();
            if let Ok(threshold) = needle.parse::<f64>() {
                return cell.as_f64().is_some_and(|v| v <= threshold);
            }
            if needle.is_empty() {
                return true;
            }
            !cell.is_null() && cell.display_text().as_str() <= needle
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_table() -> DynamicTableState {
        let cols = vec![
            DynamicColumnSpec::new("id", ColumnTypeTag::Integer, 72.0),
            DynamicColumnSpec::new("name", ColumnTypeTag::Text, 160.0),
            DynamicColumnSpec::new("score", ColumnTypeTag::Real, 96.0),
        ];
        let rows = vec![
            vec![CellValue::Int(1), CellValue::Text("東京サーバー".into()), CellValue::Float(85.5)],
            vec![CellValue::Int(2), CellValue::Text("大阪ノード".into()), CellValue::Null],
            vec![CellValue::Int(3), CellValue::Text("札幌エッジ".into()), CellValue::Float(42.0)],
            vec![CellValue::Int(4), CellValue::Text("福岡ノード".into()), CellValue::Float(98.2)],
        ];
        DynamicTableState::from_data(cols, rows, vec![Some(1), Some(2), Some(3), Some(4)])
    }

    #[test]
    fn sorts_filters_edits_and_undoes_dynamically() {
        let mut table = sample_table();
        assert_eq!(table.col_count(), 3);
        assert_eq!(table.visible_rows(), 4);

        // Sort by score descending
        table.toggle_sort(2); // Asc
        table.toggle_sort(2); // Desc
        let (_, _, first) = table.get_visible_row(0).unwrap();
        assert_eq!(first[0], CellValue::Int(4));

        // Filter > 50
        table.set_filter(Some(ColumnFilter {
            col_index: 2,
            op: FilterOperator::GreaterThan,
            value: "50".into(),
        }));
        assert_eq!(table.visible_rows(), 2);

        // Edit inline & undo
        let edited = table.edit_cell(0, 1, "福岡プライマリ").unwrap();
        assert_eq!(edited.1, Some(4));
        assert!(table.is_cell_dirty(edited.0, 1));
        assert!(table.can_undo());

        table.undo_last_edit().unwrap();
        assert!(!table.is_cell_dirty(edited.0, 1));
    }

    #[test]
    fn computes_numeric_histogram_and_null_counts() {
        let table = sample_table();
        let stats = table.compute_column_stats(2, 4).unwrap();
        assert_eq!(stats.total_rows, 4);
        assert_eq!(stats.null_count, 1);
        assert_eq!(stats.numeric_count, 3);
        assert!((stats.min.unwrap() - 42.0).abs() < 1e-6);
        assert!((stats.max.unwrap() - 98.2).abs() < 1e-6);
        assert_eq!(stats.bins.len(), 4);
    }

    #[test]
    fn resizes_columns_within_bounds() {
        let mut table = sample_table();
        assert!(table.resize_column(1, 50.0));
        assert_eq!(table.columns()[1].width_px, 210.0);
        assert!(table.resize_column(1, -500.0));
        assert_eq!(table.columns()[1].width_px, 64.0);
    }

    #[test]
    fn noop_edit_returns_none_and_double_edit_undo_keeps_dirty_marker() {
        let mut table = sample_table();
        let initial = table.get_visible_row(0).unwrap().2[1].display_text();
        // Editing with identical value returns None
        assert!(table.edit_cell(0, 1, &initial).is_none());
        assert!(!table.can_undo());

        // Two edits to the same cell, undo once -> still dirty!
        let e1 = table.edit_cell(0, 1, "編集1").unwrap();
        let _e2 = table.edit_cell(0, 1, "編集2").unwrap();
        assert!(table.is_cell_dirty(e1.0, 1));

        table.undo_last_edit().unwrap();
        assert!(table.is_cell_dirty(e1.0, 1));

        table.undo_last_edit().unwrap();
        assert!(!table.is_cell_dirty(e1.0, 1));
    }

    #[test]
    fn blob_is_protected_float_edit_text_keeps_precision_and_null_empty_is_noop() {
        let cols = vec![
            DynamicColumnSpec::new("id", ColumnTypeTag::Integer, 72.0),
            DynamicColumnSpec::new("ratio", ColumnTypeTag::Real, 96.0),
            DynamicColumnSpec::new("payload", ColumnTypeTag::Blob, 120.0),
            DynamicColumnSpec::new("note", ColumnTypeTag::Text, 120.0),
        ];
        let rows = vec![vec![
            CellValue::Int(1),
            CellValue::Float(std::f64::consts::PI),
            CellValue::Blob(vec![0xDE, 0xAD, 0xBE, 0xEF]),
            CellValue::Null,
        ]];
        let mut table = DynamicTableState::from_data(cols, rows, vec![Some(1)]);

        // Float edit_text preserves full f64 precision while display_text rounds to 3 decimals
        let (_, _, cells) = table.get_visible_row(0).unwrap();
        assert_eq!(cells[1].display_text(), "3.142");
        assert!(cells[1].edit_text().starts_with("3.1415926535"));
        assert!(cells[2].is_blob());
        assert_eq!(cells[2].display_text(), "<BLOB 4B>");

        // BLOB refuses edit_cell and set_cell_null
        assert!(table.edit_cell(0, 2, "corrupt").is_none());
        assert!(table.set_cell_null(0, 2).is_none());

        // NULL + "" is a no-op
        assert!(table.edit_cell(0, 3, "").is_none());
        assert!(!table.can_undo());

        // Setting non-null cell to NULL works and can be undone
        let nulled = table.set_cell_null(0, 1).unwrap();
        assert_eq!(nulled.2, CellValue::Null);
        assert!(table.get_visible_row(0).unwrap().2[1].is_null());
        table.undo_last_edit().unwrap();
        assert!(!table.get_visible_row(0).unwrap().2[1].is_null());
    }

    #[test]
    fn multi_column_and_filters_extended_operators_and_row_crud_preserve_indices() {
        let mut table = sample_table();

        // Multi-filter AND: score IS NOT NULL AND score >= 85.5 AND name != "東京サーバー"
        table.add_filter(ColumnFilter {
            col_index: 2,
            op: FilterOperator::IsNotNull,
            value: String::new(),
        });
        assert_eq!(table.visible_rows(), 3);

        table.add_filter(ColumnFilter {
            col_index: 2,
            op: FilterOperator::GreaterOrEqual,
            value: "85.5".into(),
        });
        assert_eq!(table.visible_rows(), 2);

        table.add_filter(ColumnFilter {
            col_index: 1,
            op: FilterOperator::NotEquals,
            value: "東京サーバー".into(),
        });
        assert_eq!(table.visible_rows(), 1);
        assert_eq!(table.get_visible_row(0).unwrap().2[0], CellValue::Int(4));

        // Removing middle filter restores 2 rows (score IS NOT NULL & name != 東京)
        table.remove_filter(1);
        assert_eq!(table.visible_rows(), 2);
        table.clear_filters();
        assert_eq!(table.visible_rows(), 4);

        // Edit row 3 (福岡ノード), then delete row 0 (東京サーバー) -> dirty & undo index shifts 3 -> 2
        let edited = table.edit_cell(3, 1, "福岡改").unwrap();
        assert_eq!(edited.0, 3);
        assert!(table.is_cell_dirty(3, 1));

        let (raw, removed_cells, removed_rowid) = table.remove_visible_row(0).unwrap();
        assert_eq!(raw, 0);
        assert_eq!(table.total_rows(), 3);
        assert!(table.is_cell_dirty(2, 1));

        // Re-insert row 0 -> dirty index shifts back 2 -> 3
        table.reinsert_raw_row(raw, removed_cells, removed_rowid);
        assert_eq!(table.total_rows(), 4);
        assert!(table.is_cell_dirty(3, 1));

        // Append a new row
        let appended = table.append_row(
            vec![CellValue::Int(5), CellValue::Text("仙台".into()), CellValue::Float(77.0)],
            Some(5),
        );
        assert_eq!(appended, 4);
        assert_eq!(table.total_rows(), 5);
    }
}
