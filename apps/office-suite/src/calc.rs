//! Calc (Excel-like) 2D spreadsheet model, recursive-descent formula parser,
//! topological dependency-graph recalculator with cycle detection, and real XLSX / CSV I/O.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use calamine::{Data, Reader, open_workbook_auto};
use rust_xlsxwriter::{Format, Workbook};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CellCoord {
    pub row: usize,
    pub col: usize,
}

impl CellCoord {
    pub fn to_a1(self) -> String {
        format!("{}{}", col_index_to_letters(self.col), self.row + 1)
    }

    pub fn parse_a1(s: &str) -> Option<Self> {
        let s = s.trim().to_ascii_uppercase();
        let s = s.strip_prefix('$').unwrap_or(&s);
        let split = s.find(|c: char| c.is_ascii_digit() || c == '$')?;
        let letters = &s[..split];
        let rest = &s[split..];
        let digits = rest.strip_prefix('$').unwrap_or(rest);
        if letters.is_empty() || !letters.chars().all(|c| c.is_ascii_uppercase()) {
            return None;
        }
        let col = letters_to_col_index(letters)?;
        let row_1: usize = digits.parse().ok()?;
        if row_1 == 0 {
            return None;
        }
        Some(Self {
            row: row_1 - 1,
            col,
        })
    }
}

pub fn col_index_to_letters(mut col: usize) -> String {
    let mut chars = Vec::new();
    loop {
        let rem = col % 26;
        chars.push((b'A' + rem as u8) as char);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    chars.into_iter().rev().collect()
}

pub fn letters_to_col_index(s: &str) -> Option<usize> {
    let mut acc: usize = 0;
    for ch in s.chars() {
        if !ch.is_ascii_uppercase() {
            return None;
        }
        acc = acc.checked_mul(26)?.checked_add((ch as u8 - b'A') as usize + 1)?;
    }
    acc.checked_sub(1)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormulaError {
    Cycle,
    DivZero,
    Ref,
    Syntax,
    Na,
    Value,
}

impl FormulaError {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cycle => "#CYCLE!",
            Self::DivZero => "#DIV/0!",
            Self::Ref => "#REF!",
            Self::Syntax => "#ERROR!",
            Self::Na => "#N/A",
            Self::Value => "#VALUE!",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum CellValue {
    Empty,
    Number(f64),
    Text(String),
    Bool(bool),
    Error(FormulaError),
}

impl CellValue {
    pub fn as_number(&self) -> Option<f64> {
        match self {
            Self::Number(v) => Some(*v),
            Self::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NumberFormat {
    #[default]
    General,
    Comma,
    Currency,
    Percent,
    Fixed2,
}

fn format_int_commas(n: i64) -> String {
    let neg = n < 0;
    let digits = n.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    if neg {
        out.push('-');
    }
    let len = digits.len();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn format_float_commas(n: f64, decimals: usize) -> String {
    if !n.is_finite() {
        return n.to_string();
    }
    let formatted = format!("{:.*}", decimals, n.abs());
    let mut parts = formatted.split('.');
    let int_part = parts.next().unwrap_or("0");
    let frac_part = parts.next();
    let mut out = String::with_capacity(formatted.len() + int_part.len() / 3 + 2);
    if n < 0.0 && formatted != "0" && formatted != "0.00" {
        out.push('-');
    }
    let len = int_part.len();
    for (i, ch) in int_part.chars().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    if let Some(f) = frac_part {
        out.push('.');
        out.push_str(f);
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct SheetCell {
    pub raw: String,
    pub value: CellValue,
    pub format: NumberFormat,
    pub bold: bool,
}

impl Default for SheetCell {
    fn default() -> Self {
        Self {
            raw: String::new(),
            value: CellValue::Empty,
            format: NumberFormat::General,
            bold: false,
        }
    }
}

impl SheetCell {
    pub fn display_text(&self) -> String {
        match &self.value {
            CellValue::Empty => String::new(),
            CellValue::Text(s) => s.clone(),
            CellValue::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
            CellValue::Error(e) => e.as_str().into(),
            CellValue::Number(n) => match self.format {
                NumberFormat::General => {
                    if (n - n.round()).abs() < 1e-9 && n.abs() < 1e12 {
                        format!("{}", n.round() as i64)
                    } else {
                        format!("{n:.2}")
                    }
                }
                NumberFormat::Comma => {
                    if (n - n.round()).abs() < 1e-9 && n.abs() < 1e12 {
                        format_int_commas(n.round() as i64)
                    } else {
                        format_float_commas(*n, 2)
                    }
                }
                NumberFormat::Currency => format!("¥{}", format_int_commas(n.round() as i64)),
                NumberFormat::Percent => format!("{:.1}%", n * 100.0),
                NumberFormat::Fixed2 => format_float_commas(*n, 2),
            },
        }
    }
}

/// 2D spreadsheet with reverse-dependency incremental recalculation.
#[derive(Debug, Clone)]
pub struct CalcSheet {
    pub name: String,
    pub rows: usize,
    pub cols: usize,
    pub cells: HashMap<CellCoord, SheetCell>,
    pub col_widths: Vec<f32>,
    deps: HashMap<CellCoord, HashSet<CellCoord>>,
    rev_deps: HashMap<CellCoord, HashSet<CellCoord>>,
    pub last_recalc_ms: f64,
    pub last_eval_count: usize,
}

impl CalcSheet {
    pub fn new(name: impl Into<String>, rows: usize, cols: usize) -> Self {
        Self {
            name: name.into(),
            rows,
            cols,
            cells: HashMap::new(),
            col_widths: vec![108.0; cols],
            deps: HashMap::new(),
            rev_deps: HashMap::new(),
            last_recalc_ms: 0.0,
            last_eval_count: 0,
        }
    }

    pub fn col_width(&self, col: usize) -> f32 {
        self.col_widths.get(col).copied().unwrap_or(108.0)
    }

    pub fn set_col_width(&mut self, col: usize, width: f32) -> bool {
        if col >= self.cols {
            return false;
        }
        if self.col_widths.len() < self.cols {
            self.col_widths.resize(self.cols, 108.0);
        }
        let clamped = width.clamp(56.0, 360.0);
        if (self.col_widths[col] - clamped).abs() < 0.25 {
            return false;
        }
        self.col_widths[col] = clamped;
        true
    }

    pub fn sample_financial_sheet() -> Self {
        let mut s = Self::new("Q1-Q4 KPI & Budget", 80, 12);

        // Headers
        for (c, h) in [
            "Product / Region",
            "Q1 Revenue",
            "Q2 Revenue",
            "Q3 Revenue",
            "Q4 Revenue",
            "Total",
            "Average",
            "Target",
            "Achieve %",
            "Status",
        ]
        .iter()
        .enumerate()
        {
            s.set_raw_no_recalc(CellCoord { row: 0, col: c }, (*h).into(), NumberFormat::General, true);
        }

        let rows_data = [
            ("Desktop Pro (JP)", 12500.0, 14800.0, 16200.0, 19400.0, 58000.0),
            ("Desktop Pro (US)", 18200.0, 19500.0, 21100.0, 24600.0, 80000.0),
            ("Embedded SDK", 9400.0, 10200.0, 11800.0, 13900.0, 42000.0),
            ("Enterprise Support", 6800.0, 7400.0, 8100.0, 9200.0, 30000.0),
            ("Training & Audit", 3100.0, 3600.0, 4200.0, 5100.0, 17500.0),
            ("Cloud Telemetry", 4200.0, 5100.0, 6400.0, 7800.0, 22000.0),
        ];

        for (i, (label, q1, q2, q3, q4, target)) in rows_data.iter().enumerate() {
            let r = i + 1;
            let r1 = r + 1; // 1-based Excel row
            s.set_raw_no_recalc(CellCoord { row: r, col: 0 }, (*label).into(), NumberFormat::General, false);
            s.set_raw_no_recalc(CellCoord { row: r, col: 1 }, q1.to_string(), NumberFormat::Currency, false);
            s.set_raw_no_recalc(CellCoord { row: r, col: 2 }, q2.to_string(), NumberFormat::Currency, false);
            s.set_raw_no_recalc(CellCoord { row: r, col: 3 }, q3.to_string(), NumberFormat::Currency, false);
            s.set_raw_no_recalc(CellCoord { row: r, col: 4 }, q4.to_string(), NumberFormat::Currency, false);
            s.set_raw_no_recalc(CellCoord { row: r, col: 5 }, format!("=SUM(B{r1}:E{r1})"), NumberFormat::Currency, true);
            s.set_raw_no_recalc(CellCoord { row: r, col: 6 }, format!("=AVERAGE(B{r1}:E{r1})"), NumberFormat::Currency, false);
            s.set_raw_no_recalc(CellCoord { row: r, col: 7 }, target.to_string(), NumberFormat::Currency, false);
            s.set_raw_no_recalc(CellCoord { row: r, col: 8 }, format!("=F{r1}/H{r1}"), NumberFormat::Percent, false);
            s.set_raw_no_recalc(CellCoord { row: r, col: 9 }, format!("=IF(F{r1}>=H{r1}, \"ON TRACK\", \"WATCH\")"), NumberFormat::General, true);
        }

        // Summary row (row 7 => Excel row 8)
        s.set_raw_no_recalc(CellCoord { row: 7, col: 0 }, "GRAND TOTAL".into(), NumberFormat::General, true);
        for c in 1..=5 {
            let col_l = col_index_to_letters(c);
            s.set_raw_no_recalc(CellCoord { row: 7, col: c }, format!("=SUM({col_l}2:{col_l}7)"), NumberFormat::Currency, true);
        }
        s.set_raw_no_recalc(CellCoord { row: 7, col: 6 }, "=AVERAGE(G2:G7)".into(), NumberFormat::Currency, true);
        s.set_raw_no_recalc(CellCoord { row: 7, col: 7 }, "=SUM(H2:H7)".into(), NumberFormat::Currency, true);
        s.set_raw_no_recalc(CellCoord { row: 7, col: 8 }, "=F8/H8".into(), NumberFormat::Percent, true);
        s.set_raw_no_recalc(CellCoord { row: 7, col: 9 }, "=IF(F8>=H8, \"GOAL MET\", \"GAP\")".into(), NumberFormat::General, true);

        // Stats rows
        s.set_raw_no_recalc(CellCoord { row: 9, col: 0 }, "Max Line Total".into(), NumberFormat::General, false);
        s.set_raw_no_recalc(CellCoord { row: 9, col: 1 }, "=MAX(F2:F7)".into(), NumberFormat::Currency, true);
        s.set_raw_no_recalc(CellCoord { row: 10, col: 0 }, "Min Line Total".into(), NumberFormat::General, false);
        s.set_raw_no_recalc(CellCoord { row: 10, col: 1 }, "=MIN(F2:F7)".into(), NumberFormat::Currency, true);
        s.set_raw_no_recalc(CellCoord { row: 11, col: 0 }, "Active Lines".into(), NumberFormat::General, false);
        s.set_raw_no_recalc(CellCoord { row: 11, col: 1 }, "=COUNT(F2:F7)".into(), NumberFormat::General, true);

        s.recalculate_all();
        s
    }

    pub fn set_raw_no_recalc(
        &mut self,
        coord: CellCoord,
        raw: String,
        format: NumberFormat,
        bold: bool,
    ) {
        if raw.is_empty() {
            self.cells.remove(&coord);
            return;
        }
        let entry = self.cells.entry(coord).or_default();
        entry.raw = raw;
        entry.format = format;
        entry.bold = bold;
    }

    #[cfg(test)]
    pub fn set_cell_input(&mut self, coord: CellCoord, raw: String) {
        let _ = self.set_cell_input_incremental(coord, raw);
    }

    pub fn set_cell_input_incremental(&mut self, coord: CellCoord, raw: String) -> Vec<usize> {
        if raw.trim().is_empty() {
            self.cells.remove(&coord);
        } else {
            let entry = self.cells.entry(coord).or_default();
            entry.raw = raw;
        }
        self.update_cell_deps(coord);
        self.recalculate_from(coord)
    }

    #[allow(dead_code)]
    pub fn set_cell_snapshot(&mut self, coord: CellCoord, cell: Option<SheetCell>) {
        let _ = self.set_cell_snapshot_incremental(coord, cell);
    }

    pub fn set_cell_snapshot_incremental(
        &mut self,
        coord: CellCoord,
        cell: Option<SheetCell>,
    ) -> Vec<usize> {
        match cell {
            Some(c) => {
                self.cells.insert(coord, c);
            }
            None => {
                self.cells.remove(&coord);
            }
        }
        self.update_cell_deps(coord);
        self.recalculate_from(coord)
    }

    pub fn set_cell_format(&mut self, coord: CellCoord, fmt: NumberFormat) -> Vec<usize> {
        if let Some(cell) = self.cells.get_mut(&coord) {
            cell.format = fmt;
            return vec![coord.row];
        }
        Vec::new()
    }

    pub fn toggle_cell_bold(&mut self, coord: CellCoord) -> Vec<usize> {
        if let Some(cell) = self.cells.get_mut(&coord) {
            cell.bold = !cell.bold;
            return vec![coord.row];
        }
        Vec::new()
    }

    fn update_cell_deps(&mut self, coord: CellCoord) {
        if let Some(old_deps) = self.deps.remove(&coord) {
            for dep in old_deps {
                if let Some(set) = self.rev_deps.get_mut(&dep) {
                    set.remove(&coord);
                    if set.is_empty() {
                        self.rev_deps.remove(&dep);
                    }
                }
            }
        }
        if let Some(cell) = self.cells.get(&coord) {
            let new_deps = extract_formula_references(&cell.raw, self.rows, self.cols);
            if !new_deps.is_empty() {
                for &dep in &new_deps {
                    self.rev_deps.entry(dep).or_default().insert(coord);
                }
                self.deps.insert(coord, new_deps);
            }
        }
    }

    fn rebuild_dependency_graph(&mut self) {
        self.deps.clear();
        self.rev_deps.clear();
        let coords: Vec<CellCoord> = self.cells.keys().copied().collect();
        for coord in coords {
            self.update_cell_deps(coord);
        }
    }

    /// Incrementally recalculate `root` and all transitive dependents via `rev_deps` BFS.
    /// Returns a sorted, deduplicated list of affected row indices for `ModelNotify::row_changed`.
    fn recalculate_from(&mut self, root: CellCoord) -> Vec<usize> {
        let t0 = std::time::Instant::now();
        let mut affected: HashSet<CellCoord> = HashSet::new();
        let mut queue = std::collections::VecDeque::new();
        affected.insert(root);
        queue.push_back(root);

        while let Some(cur) = queue.pop_front() {
            if let Some(dependents) = self.rev_deps.get(&cur) {
                for &dep in dependents {
                    if affected.insert(dep) {
                        queue.push_back(dep);
                    }
                }
            }
        }

        // Seed memo with cached values of unaffected cells so we only re-evaluate `affected`.
        let raw_map: HashMap<CellCoord, String> = self
            .cells
            .iter()
            .map(|(&k, v)| (k, v.raw.clone()))
            .collect();
        let mut memo: HashMap<CellCoord, CellValue> = HashMap::with_capacity(self.cells.len());
        for (&k, v) in &self.cells {
            if !affected.contains(&k) {
                memo.insert(k, v.value.clone());
            }
        }

        let mut visiting: HashSet<CellCoord> = HashSet::new();
        let mut eval_count = 0usize;
        for &coord in &affected {
            if self.cells.contains_key(&coord) {
                let val = eval_cell_recursive(coord, &raw_map, &mut memo, &mut visiting);
                if let Some(cell) = self.cells.get_mut(&coord) {
                    cell.value = val;
                }
                eval_count += 1;
            }
        }

        self.last_eval_count = eval_count;
        self.last_recalc_ms = t0.elapsed().as_secs_f64() * 1000.0;

        let mut rows: Vec<usize> = affected.into_iter().map(|c| c.row).collect();
        rows.sort_unstable();
        rows.dedup();
        rows
    }

    pub fn get_cell(&self, coord: CellCoord) -> Option<&SheetCell> {
        self.cells.get(&coord)
    }

    pub fn display_at(&self, coord: CellCoord) -> String {
        self.cells
            .get(&coord)
            .map(SheetCell::display_text)
            .unwrap_or_default()
    }

    pub fn raw_at(&self, coord: CellCoord) -> String {
        self.cells
            .get(&coord)
            .map(|c| c.raw.clone())
            .unwrap_or_default()
    }

    /// Recalculate all cells using DFS memoization with explicit cycle detection (`#CYCLE!`).
    pub fn recalculate_all(&mut self) {
        let t0 = std::time::Instant::now();
        let coords: Vec<CellCoord> = self.cells.keys().copied().collect();
        let raw_map: HashMap<CellCoord, String> = self
            .cells
            .iter()
            .map(|(&k, v)| (k, v.raw.clone()))
            .collect();

        let mut memo: HashMap<CellCoord, CellValue> = HashMap::with_capacity(coords.len());
        let mut visiting: HashSet<CellCoord> = HashSet::new();

        for coord in &coords {
            let _ = eval_cell_recursive(*coord, &raw_map, &mut memo, &mut visiting);
        }

        for (coord, val) in memo {
            if let Some(cell) = self.cells.get_mut(&coord) {
                cell.value = val;
            }
        }
        self.last_eval_count = coords.len();
        self.last_recalc_ms = t0.elapsed().as_secs_f64() * 1000.0;
        self.rebuild_dependency_graph();
    }

    /// Extract chart series (`label`, `value`) from rows `1..=6` (`A` label, `F` total).
    #[allow(dead_code)]
    pub fn linked_chart_items(&self) -> Vec<(String, f64)> {
        self.linked_chart_items_for_range("A2:A7", "F2:F7")
    }

    /// Extract chart series (`label`, `value`) from two A1 range expressions (e.g. `"A2:A7"`, `"F2:F7"`).
    pub fn linked_chart_items_for_range(
        &self,
        label_range: &str,
        value_range: &str,
    ) -> Vec<(String, f64)> {
        let labels = parse_a1_range_coords(label_range);
        let values = parse_a1_range_coords(value_range);
        if labels.is_empty() || values.is_empty() {
            return Vec::new();
        }
        let n = labels.len().min(values.len()).min(24);
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let label = self.display_at(labels[i]);
            if label.is_empty() {
                continue;
            }
            let val = self
                .get_cell(values[i])
                .and_then(|c| c.value.as_number())
                .unwrap_or(0.0);
            out.push((label, val.max(0.0)));
        }
        out
    }

    /// Compute `(non_empty_count, numeric_count, sum, avg)` over an inclusive rectangular range.
    pub fn range_stats(&self, a: CellCoord, b: CellCoord) -> (usize, usize, f64, f64) {
        let r0 = a.row.min(b.row);
        let r1 = a.row.max(b.row);
        let c0 = a.col.min(b.col);
        let c1 = a.col.max(b.col);
        let mut non_empty = 0usize;
        let mut num_count = 0usize;
        let mut sum = 0.0_f64;
        for r in r0..=r1 {
            for c in c0..=c1 {
                if let Some(cell) = self.cells.get(&CellCoord { row: r, col: c }) {
                    if cell.value != CellValue::Empty {
                        non_empty += 1;
                    }
                    if let Some(n) = cell.value.as_number() {
                        num_count += 1;
                        sum += n;
                    }
                }
            }
        }
        let avg = if num_count > 0 {
            sum / num_count as f64
        } else {
            0.0
        };
        (non_empty, num_count, sum, avg)
    }

    /// Insert a blank row at `at_row`, shifting rows `>= at_row` down and rewriting formulas.
    pub fn insert_row(&mut self, at_row: usize) {
        if at_row >= self.rows {
            return;
        }
        self.rows += 1;
        let mut next_cells = HashMap::with_capacity(self.cells.len());
        for (coord, mut cell) in self.cells.drain() {
            let new_row = if coord.row >= at_row {
                coord.row + 1
            } else {
                coord.row
            };
            if cell.raw.trim_start().starts_with('=') {
                cell.raw = rewrite_formula_on_structural_edit(&cell.raw, Some((at_row, 1)), None);
            }
            next_cells.insert(
                CellCoord {
                    row: new_row,
                    col: coord.col,
                },
                cell,
            );
        }
        self.cells = next_cells;
        self.recalculate_all();
    }

    /// Delete row `at_row`, shifting rows `> at_row` up and rewriting formulas.
    pub fn delete_row(&mut self, at_row: usize) -> bool {
        if at_row >= self.rows || self.rows <= 2 {
            return false;
        }
        self.rows -= 1;
        let mut next_cells = HashMap::with_capacity(self.cells.len());
        for (coord, mut cell) in self.cells.drain() {
            if coord.row == at_row {
                continue;
            }
            let new_row = if coord.row > at_row {
                coord.row - 1
            } else {
                coord.row
            };
            if cell.raw.trim_start().starts_with('=') {
                cell.raw = rewrite_formula_on_structural_edit(&cell.raw, Some((at_row, -1)), None);
            }
            next_cells.insert(
                CellCoord {
                    row: new_row,
                    col: coord.col,
                },
                cell,
            );
        }
        self.cells = next_cells;
        self.recalculate_all();
        true
    }

    /// Insert a blank column at `at_col`, shifting columns `>= at_col` right and rewriting formulas.
    pub fn insert_col(&mut self, at_col: usize) {
        if at_col >= self.cols {
            return;
        }
        self.cols += 1;
        if self.col_widths.len() < self.cols - 1 {
            self.col_widths.resize(self.cols - 1, 108.0);
        }
        self.col_widths.insert(at_col.min(self.col_widths.len()), 108.0);
        let mut next_cells = HashMap::with_capacity(self.cells.len());
        for (coord, mut cell) in self.cells.drain() {
            let new_col = if coord.col >= at_col {
                coord.col + 1
            } else {
                coord.col
            };
            if cell.raw.trim_start().starts_with('=') {
                cell.raw = rewrite_formula_on_structural_edit(&cell.raw, None, Some((at_col, 1)));
            }
            next_cells.insert(
                CellCoord {
                    row: coord.row,
                    col: new_col,
                },
                cell,
            );
        }
        self.cells = next_cells;
        self.recalculate_all();
    }

    /// Delete column `at_col`, shifting columns `> at_col` left and rewriting formulas.
    pub fn delete_col(&mut self, at_col: usize) -> bool {
        if at_col >= self.cols || self.cols <= 2 {
            return false;
        }
        self.cols -= 1;
        if at_col < self.col_widths.len() {
            self.col_widths.remove(at_col);
        }
        let mut next_cells = HashMap::with_capacity(self.cells.len());
        for (coord, mut cell) in self.cells.drain() {
            if coord.col == at_col {
                continue;
            }
            let new_col = if coord.col > at_col {
                coord.col - 1
            } else {
                coord.col
            };
            if cell.raw.trim_start().starts_with('=') {
                cell.raw = rewrite_formula_on_structural_edit(&cell.raw, None, Some((at_col, -1)));
            }
            next_cells.insert(
                CellCoord {
                    row: coord.row,
                    col: new_col,
                },
                cell,
            );
        }
        self.cells = next_cells;
        self.recalculate_all();
        true
    }

    /// Sort populated data rows (`start_row..=end_row`) by `col` ascending or descending.
    pub fn sort_by_column(&mut self, col: usize, ascending: bool, has_header: bool) -> bool {
        if col >= self.cols {
            return false;
        }
        let start_row = if has_header { 1 } else { 0 };
        let Some(last_row) = self
            .cells
            .keys()
            .filter(|k| k.row >= start_row)
            .map(|k| k.row)
            .max()
        else {
            return false;
        };
        if last_row <= start_row {
            return false;
        }
        let mut row_entries: Vec<(usize, Vec<(usize, SheetCell)>)> = (start_row..=last_row)
            .map(|r| {
                let row_cells: Vec<(usize, SheetCell)> = (0..self.cols)
                    .filter_map(|c| {
                        self.cells
                            .get(&CellCoord { row: r, col: c })
                            .map(|cell| (c, cell.clone()))
                    })
                    .collect();
                (r, row_cells)
            })
            .collect();

        row_entries.sort_by(|(_, a), (_, b)| {
            let va = a.iter().find(|(c, _)| *c == col).map(|(_, cell)| &cell.value);
            let vb = b.iter().find(|(c, _)| *c == col).map(|(_, cell)| &cell.value);
            let ord = match (va.and_then(CellValue::as_number), vb.and_then(CellValue::as_number)) {
                (Some(na), Some(nb)) => na.total_cmp(&nb),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => {
                    let sa = va.map(value_to_plain_string).unwrap_or_default();
                    let sb = vb.map(value_to_plain_string).unwrap_or_default();
                    sa.to_lowercase().cmp(&sb.to_lowercase())
                }
            };
            if ascending { ord } else { ord.reverse() }
        });

        for r in start_row..=last_row {
            for c in 0..self.cols {
                self.cells.remove(&CellCoord { row: r, col: c });
            }
        }
        for (offset, (_orig_r, row_cells)) in row_entries.into_iter().enumerate() {
            let target_r = start_row + offset;
            for (c, cell) in row_cells {
                self.cells.insert(CellCoord { row: target_r, col: c }, cell);
            }
        }
        self.recalculate_all();
        true
    }

    fn write_to_worksheet(&self, worksheet: &mut rust_xlsxwriter::Worksheet) -> Result<(), String> {
        let _ = worksheet.set_name(self.name.chars().take(31).collect::<String>());
        for (c, &w_px) in self.col_widths.iter().enumerate() {
            let char_w = ((w_px as f64) / 7.5).clamp(6.0, 60.0);
            let _ = worksheet.set_column_width(c as u16, char_w);
        }

        let make_fmt = |fmt: NumberFormat, bold: bool| -> Option<Format> {
            let num_fmt = match fmt {
                NumberFormat::General => None,
                NumberFormat::Comma => Some("#,##0"),
                NumberFormat::Currency => Some("¥#,##0"),
                NumberFormat::Percent => Some("0.0%"),
                NumberFormat::Fixed2 => Some("#,##0.00"),
            };
            if !bold && num_fmt.is_none() {
                return None;
            }
            let mut f = Format::new();
            if bold {
                f = f.set_bold();
            }
            if let Some(nf) = num_fmt {
                f = f.set_num_format(nf);
            }
            Some(f)
        };

        let mut coords: Vec<CellCoord> = self.cells.keys().copied().collect();
        coords.sort();

        for coord in coords {
            let Some(cell) = self.cells.get(&coord) else { continue };
            let r = coord.row as u32;
            let c = coord.col as u16;
            let fmt = make_fmt(cell.format, cell.bold);
            if cell.raw.trim_start().starts_with('=') {
                let formula_str = cell.raw.trim_start();
                let res = if let Some(ref f) = fmt {
                    worksheet.write_formula_with_format(r, c, formula_str, f)
                } else {
                    worksheet.write_formula(r, c, formula_str)
                };
                res.map_err(|e| format!("XLSX formula write error: {e}"))?;
            } else {
                match &cell.value {
                    CellValue::Number(n) => {
                        let res = if let Some(ref f) = fmt {
                            worksheet.write_number_with_format(r, c, *n, f)
                        } else {
                            worksheet.write_number(r, c, *n)
                        };
                        res.map_err(|e| format!("XLSX number write error: {e}"))?;
                    }
                    CellValue::Bool(b) => {
                        worksheet
                            .write_boolean(r, c, *b)
                            .map_err(|e| format!("XLSX bool write error: {e}"))?;
                    }
                    _ => {
                        let res = if let Some(ref f) = fmt {
                            worksheet.write_string_with_format(r, c, &cell.raw, f)
                        } else {
                            worksheet.write_string(r, c, &cell.raw)
                        };
                        res.map_err(|e| format!("XLSX string write error: {e}"))?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Export single sheet to a real `.xlsx` file using pure-Rust `rust_xlsxwriter 0.105`.
    pub fn export_xlsx(&self, path: &Path) -> Result<(), String> {
        let mut workbook = Workbook::new();
        let worksheet = workbook.add_worksheet();
        self.write_to_worksheet(worksheet)?;
        workbook
            .save(path)
            .map_err(|e| format!("XLSX save error: {e}"))
    }

    /// Import the first worksheet of an `.xlsx`/`.xls`/`.ods` file via pure-Rust `calamine 0.38`.
    pub fn import_xlsx(path: &Path) -> Result<Self, String> {
        let wb = CalcWorkbook::import_xlsx(path)?;
        wb.sheets
            .into_iter()
            .next()
            .ok_or_else(|| "Workbook has no worksheets".to_string())
    }

    pub fn export_csv(&self, path: &Path) -> Result<(), String> {
        let mut wtr = csv::Writer::from_path(path).map_err(|e| format!("CSV open error: {e}"))?;
        let max_r = self.cells.keys().map(|k| k.row).max().unwrap_or(0);
        let max_c = self.cells.keys().map(|k| k.col).max().unwrap_or(0);
        for r in 0..=max_r {
            let row: Vec<String> = (0..=max_c)
                .map(|c| self.display_at(CellCoord { row: r, col: c }))
                .collect();
            wtr.write_record(&row)
                .map_err(|e| format!("CSV write error: {e}"))?;
        }
        wtr.flush().map_err(|e| format!("CSV flush error: {e}"))
    }
}

/// Multi-sheet Calc workbook with multi-sheet XLSX export/import.
#[derive(Debug, Clone)]
pub struct CalcWorkbook {
    pub sheets: Vec<CalcSheet>,
    pub active_sheet: usize,
}

impl CalcWorkbook {
    pub fn sample_workbook() -> Self {
        let primary = CalcSheet::sample_financial_sheet();
        let mut summary = CalcSheet::new("Summary", 60, 12);
        summary.set_raw_no_recalc(CellCoord { row: 0, col: 0 }, "Metric".into(), NumberFormat::General, true);
        summary.set_raw_no_recalc(CellCoord { row: 0, col: 1 }, "Value".into(), NumberFormat::General, true);
        summary.set_raw_no_recalc(CellCoord { row: 1, col: 0 }, "Target Revenue".into(), NumberFormat::General, false);
        summary.set_raw_no_recalc(CellCoord { row: 1, col: 1 }, "300000".into(), NumberFormat::Currency, false);
        summary.set_raw_no_recalc(CellCoord { row: 2, col: 0 }, "Actual Revenue".into(), NumberFormat::General, false);
        summary.set_raw_no_recalc(CellCoord { row: 2, col: 1 }, "262600".into(), NumberFormat::Currency, false);
        summary.set_raw_no_recalc(CellCoord { row: 3, col: 0 }, "Attainment".into(), NumberFormat::General, true);
        summary.set_raw_no_recalc(CellCoord { row: 3, col: 1 }, "=IFERROR(B3/B2, 0)".into(), NumberFormat::Percent, true);
        summary.recalculate_all();
        Self {
            sheets: vec![primary, summary],
            active_sheet: 0,
        }
    }

    pub fn active(&self) -> &CalcSheet {
        &self.sheets[self.active_sheet.min(self.sheets.len().saturating_sub(1))]
    }

    #[allow(dead_code)]
    pub fn active_mut(&mut self) -> &mut CalcSheet {
        let idx = self.active_sheet.min(self.sheets.len().saturating_sub(1));
        self.active_sheet = idx;
        &mut self.sheets[idx]
    }

    pub fn add_sheet(&mut self, name: impl Into<String>) -> usize {
        let sheet = CalcSheet::new(name, 60, 12);
        self.sheets.push(sheet);
        self.active_sheet = self.sheets.len() - 1;
        self.active_sheet
    }

    pub fn remove_sheet(&mut self, idx: usize) -> bool {
        if self.sheets.len() <= 1 || idx >= self.sheets.len() {
            return false;
        }
        self.sheets.remove(idx);
        if self.active_sheet >= self.sheets.len() {
            self.active_sheet = self.sheets.len() - 1;
        }
        true
    }

    pub fn export_xlsx(&self, path: &Path) -> Result<(), String> {
        let mut workbook = Workbook::new();
        for sheet in &self.sheets {
            let worksheet = workbook.add_worksheet();
            sheet.write_to_worksheet(worksheet)?;
        }
        workbook
            .save(path)
            .map_err(|e| format!("XLSX save error: {e}"))
    }

    pub fn import_xlsx(path: &Path) -> Result<Self, String> {
        let mut workbook =
            open_workbook_auto(path).map_err(|e| format!("XLSX open error: {e}"))?;
        let names = workbook.sheet_names();
        if names.is_empty() {
            return Err("Workbook has no worksheets".to_string());
        }
        let mut sheets = Vec::with_capacity(names.len());
        for sheet_name in names {
            let range = workbook
                .worksheet_range(&sheet_name)
                .map_err(|e| format!("Worksheet read error: {e}"))?;
            let formulas = workbook.worksheet_formula(&sheet_name).ok();

            let mut max_r = 0usize;
            let mut max_c = 0usize;
            if let Some((er, ec)) = range.end() {
                max_r = max_r.max(er as usize + 1);
                max_c = max_c.max(ec as usize + 1);
            }
            if let Some(ref fr) = formulas
                && let Some((er, ec)) = fr.end()
            {
                max_r = max_r.max(er as usize + 1);
                max_c = max_c.max(ec as usize + 1);
            }
            let mut sheet = CalcSheet::new(sheet_name, max_r.max(60), max_c.max(12));
            for r in 0..max_r {
                for c in 0..max_c {
                    let coord = CellCoord { row: r, col: c };
                    if let Some(ref fr) = formulas
                        && let Some(f) = fr.get_value((r as u32, c as u32))
                        && !f.is_empty()
                    {
                        let raw = if f.starts_with('=') {
                            f.clone()
                        } else {
                            format!("={f}")
                        };
                        sheet.set_raw_no_recalc(coord, raw, NumberFormat::General, r == 0);
                        continue;
                    }
                    if let Some(val) = range.get_value((r as u32, c as u32)) {
                        let raw = match val {
                            Data::Empty => continue,
                            Data::Int(i) => i.to_string(),
                            Data::Float(f) => f.to_string(),
                            Data::String(s) => s.clone(),
                            Data::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
                            other => other.to_string(),
                        };
                        sheet.set_raw_no_recalc(coord, raw, NumberFormat::General, r == 0);
                    }
                }
            }
            sheet.recalculate_all();
            sheets.push(sheet);
        }
        Ok(Self {
            sheets,
            active_sheet: 0,
        })
    }
}

/// Parse an A1 range like `"A2:A7"` or single cell `"B2"` into a list of coordinates.
pub fn parse_a1_range_coords(expr: &str) -> Vec<CellCoord> {
    let trimmed = expr.trim();
    if let Some((a, b)) = trimmed.split_once(':') {
        let (Some(c1), Some(c2)) = (CellCoord::parse_a1(a), CellCoord::parse_a1(b)) else {
            return Vec::new();
        };
        let r0 = c1.row.min(c2.row);
        let r1 = c1.row.max(c2.row);
        let col0 = c1.col.min(c2.col);
        let col1 = c1.col.max(c2.col);
        let mut out = Vec::new();
        for r in r0..=r1 {
            for c in col0..=col1 {
                out.push(CellCoord { row: r, col: c });
            }
        }
        out
    } else if let Some(c) = CellCoord::parse_a1(trimmed) {
        vec![c]
    } else {
        Vec::new()
    }
}

/// Shift relative A1 cell references in a formula by `(d_row, d_col)`, preserving `$` absolute axes.
pub fn shift_formula_references(raw: &str, d_row: isize, d_col: isize) -> String {
    if !raw.trim_start().starts_with('=') || (d_row == 0 && d_col == 0) {
        return raw.to_string();
    }
    rewrite_a1_tokens_in_formula(raw, |abs_col, col, abs_row, row| {
        let new_col = if abs_col {
            col as isize
        } else {
            col as isize + d_col
        };
        let new_row = if abs_row {
            row as isize
        } else {
            row as isize + d_row
        };
        if new_col < 0 || new_row < 0 {
            "#REF!".to_string()
        } else {
            format!(
                "{}{}{}{}",
                if abs_col { "$" } else { "" },
                col_index_to_letters(new_col as usize),
                if abs_row { "$" } else { "" },
                new_row + 1
            )
        }
    })
}

fn rewrite_formula_on_structural_edit(
    raw: &str,
    row_edit: Option<(usize, isize)>,
    col_edit: Option<(usize, isize)>,
) -> String {
    rewrite_a1_tokens_in_formula(raw, |abs_col, col, abs_row, row| {
        let mut nc = col as isize;
        let mut nr = row as isize;
        if let Some((at, delta)) = row_edit {
            if delta > 0 && row >= at {
                nr += delta;
            } else if delta < 0 {
                if row == at {
                    return "#REF!".to_string();
                } else if row > at {
                    nr += delta;
                }
            }
        }
        if let Some((at, delta)) = col_edit {
            if delta > 0 && col >= at {
                nc += delta;
            } else if delta < 0 {
                if col == at {
                    return "#REF!".to_string();
                } else if col > at {
                    nc += delta;
                }
            }
        }
        if nc < 0 || nr < 0 {
            "#REF!".to_string()
        } else {
            format!(
                "{}{}{}{}",
                if abs_col { "$" } else { "" },
                col_index_to_letters(nc as usize),
                if abs_row { "$" } else { "" },
                nr + 1
            )
        }
    })
}

fn rewrite_a1_tokens_in_formula<F>(raw: &str, mut f: F) -> String
where
    F: FnMut(bool, usize, bool, usize) -> String,
{
    let chars: Vec<char> = raw.chars().collect();
    let mut out = String::with_capacity(raw.len() + 8);
    let mut i = 0usize;
    let mut in_str = false;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '"' {
            in_str = !in_str;
            out.push(ch);
            i += 1;
            continue;
        }
        if !in_str && (ch.is_ascii_alphabetic() || ch == '$') {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '$' || chars[i] == '_') {
                i += 1;
            }
            let ident: String = chars[start..i].iter().collect();
            let is_func_call = i < chars.len() && chars[i] == '(';
            if !is_func_call && let Some((abs_c, col, abs_r, row)) = parse_a1_with_abs(&ident) {
                out.push_str(&f(abs_c, col, abs_r, row));
            } else {
                out.push_str(&ident);
            }
            continue;
        }
        out.push(ch);
        i += 1;
    }
    out
}

fn parse_a1_with_abs(s: &str) -> Option<(bool, usize, bool, usize)> {
    let up = s.trim().to_ascii_uppercase();
    let (abs_col, rest) = match up.strip_prefix('$') {
        Some(r) => (true, r),
        None => (false, up.as_str()),
    };
    let split = rest.find(|c: char| c.is_ascii_digit() || c == '$')?;
    let letters = &rest[..split];
    let tail = &rest[split..];
    let (abs_row, digits) = match tail.strip_prefix('$') {
        Some(r) => (true, r),
        None => (false, tail),
    };
    if letters.is_empty() || !letters.chars().all(|c| c.is_ascii_uppercase()) {
        return None;
    }
    let col = letters_to_col_index(letters)?;
    let row_1: usize = digits.parse().ok()?;
    if row_1 == 0 {
        return None;
    }
    Some((abs_col, col, abs_row, row_1 - 1))
}

// --- Formula Reference Extraction (for reverse-dependency graph) ---

fn extract_formula_references(raw: &str, max_rows: usize, max_cols: usize) -> HashSet<CellCoord> {
    let mut refs = HashSet::new();
    let Some(expr) = raw.trim().strip_prefix('=') else {
        return refs;
    };
    let Ok(tokens) = tokenize(expr) else {
        return refs;
    };
    let mut i = 0;
    while i < tokens.len() {
        if let Token::Ident(ref a) = tokens[i]
            && let Some(start) = CellCoord::parse_a1(a)
        {
            if i + 2 < tokens.len()
                && tokens[i + 1] == Token::Colon
                && let Token::Ident(ref b) = tokens[i + 2]
                && let Some(end) = CellCoord::parse_a1(b)
            {
                let r0 = start.row.min(end.row);
                let r1 = start.row.max(end.row).min(max_rows.saturating_sub(1));
                let c0 = start.col.min(end.col);
                let c1 = start.col.max(end.col).min(max_cols.saturating_sub(1));
                for r in r0..=r1 {
                    for c in c0..=c1 {
                        refs.insert(CellCoord { row: r, col: c });
                    }
                }
                i += 3;
                continue;
            }
            refs.insert(start);
        }
        i += 1;
    }
    refs
}

// --- Formula Tokenizer & Recursive-Descent Evaluator ---

fn eval_cell_recursive(
    coord: CellCoord,
    raw_map: &HashMap<CellCoord, String>,
    memo: &mut HashMap<CellCoord, CellValue>,
    visiting: &mut HashSet<CellCoord>,
) -> CellValue {
    if let Some(cached) = memo.get(&coord) {
        return cached.clone();
    }
    if !visiting.insert(coord) {
        return CellValue::Error(FormulaError::Cycle);
    }

    let val = match raw_map.get(&coord) {
        None => CellValue::Empty,
        Some(raw) => {
            let trimmed = raw.trim();
            if let Some(expr) = trimmed.strip_prefix('=') {
                eval_formula_str(expr, raw_map, memo, visiting)
            } else if trimmed.eq_ignore_ascii_case("TRUE") {
                CellValue::Bool(true)
            } else if trimmed.eq_ignore_ascii_case("FALSE") {
                CellValue::Bool(false)
            } else if let Ok(num) = trimmed.parse::<f64>() {
                CellValue::Number(num)
            } else {
                CellValue::Text(raw.clone())
            }
        }
    };

    visiting.remove(&coord);
    memo.insert(coord, val.clone());
    val
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(f64),
    Str(String),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    Amp,
    LParen,
    RParen,
    Comma,
    Colon,
    Eq,
    Neq,
    Lt,
    Le,
    Gt,
    Ge,
}

fn tokenize(input: &str) -> Result<Vec<Token>, FormulaError> {
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if ch.is_ascii_digit() || (ch == '.' && i + 1 < chars.len() && chars[i + 1].is_ascii_digit())
        {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let s: String = chars[start..i].iter().collect();
            let n = s.parse::<f64>().map_err(|_| FormulaError::Syntax)?;
            out.push(Token::Number(n));
            continue;
        }
        if ch == '"' {
            i += 1;
            let start = i;
            while i < chars.len() && chars[i] != '"' {
                i += 1;
            }
            if i >= chars.len() {
                return Err(FormulaError::Syntax);
            }
            let s: String = chars[start..i].iter().collect();
            i += 1;
            out.push(Token::Str(s));
            continue;
        }
        if ch.is_ascii_alphabetic() || ch == '_' || ch == '$' {
            let start = i;
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric() || chars[i] == '_' || chars[i] == '$')
            {
                i += 1;
            }
            let s: String = chars[start..i].iter().collect();
            out.push(Token::Ident(s.to_ascii_uppercase()));
            continue;
        }
        match ch {
            '+' => { out.push(Token::Plus); i += 1; }
            '-' => { out.push(Token::Minus); i += 1; }
            '*' => { out.push(Token::Star); i += 1; }
            '/' => { out.push(Token::Slash); i += 1; }
            '&' => { out.push(Token::Amp); i += 1; }
            '(' => { out.push(Token::LParen); i += 1; }
            ')' => { out.push(Token::RParen); i += 1; }
            ',' => { out.push(Token::Comma); i += 1; }
            ':' => { out.push(Token::Colon); i += 1; }
            '=' => { out.push(Token::Eq); i += 1; }
            '<' => {
                if i + 1 < chars.len() && chars[i + 1] == '=' {
                    out.push(Token::Le); i += 2;
                } else if i + 1 < chars.len() && chars[i + 1] == '>' {
                    out.push(Token::Neq); i += 2;
                } else {
                    out.push(Token::Lt); i += 1;
                }
            }
            '>' => {
                if i + 1 < chars.len() && chars[i + 1] == '=' {
                    out.push(Token::Ge); i += 2;
                } else {
                    out.push(Token::Gt); i += 1;
                }
            }
            _ => return Err(FormulaError::Syntax),
        }
    }
    Ok(out)
}

fn eval_formula_str(
    expr: &str,
    raw_map: &HashMap<CellCoord, String>,
    memo: &mut HashMap<CellCoord, CellValue>,
    visiting: &mut HashSet<CellCoord>,
) -> CellValue {
    let tokens = match tokenize(expr) {
        Ok(t) => t,
        Err(e) => return CellValue::Error(e),
    };
    let mut parser = FormulaParser {
        tokens: &tokens,
        pos: 0,
        raw_map,
        memo,
        visiting,
    };
    match parser.parse_comparison() {
        Ok(v) if parser.pos == tokens.len() => v,
        Ok(_) => CellValue::Error(FormulaError::Syntax),
        Err(e) => CellValue::Error(e),
    }
}

struct FormulaParser<'a> {
    tokens: &'a [Token],
    pos: usize,
    raw_map: &'a HashMap<CellCoord, String>,
    memo: &'a mut HashMap<CellCoord, CellValue>,
    visiting: &'a mut HashSet<CellCoord>,
}

impl<'a> FormulaParser<'a> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn parse_comparison(&mut self) -> Result<CellValue, FormulaError> {
        let left = self.parse_concat()?;
        let Some(op) = self.peek().cloned() else {
            return Ok(left);
        };
        if !matches!(
            op,
            Token::Eq | Token::Neq | Token::Lt | Token::Le | Token::Gt | Token::Ge
        ) {
            return Ok(left);
        }
        self.pos += 1;
        let right = self.parse_concat()?;
        if let CellValue::Error(e) = left {
            return Err(e);
        }
        if let CellValue::Error(e) = right {
            return Err(e);
        }
        let res = match (left.as_number(), right.as_number()) {
            (Some(a), Some(b)) => match op {
                Token::Eq => (a - b).abs() < 1e-9,
                Token::Neq => (a - b).abs() >= 1e-9,
                Token::Lt => a < b,
                Token::Le => a <= b,
                Token::Gt => a > b,
                Token::Ge => a >= b,
                _ => false,
            },
            _ => {
                let a = value_to_plain_string(&left);
                let b = value_to_plain_string(&right);
                match op {
                    Token::Eq => a == b,
                    Token::Neq => a != b,
                    Token::Lt => a < b,
                    Token::Le => a <= b,
                    Token::Gt => a > b,
                    Token::Ge => a >= b,
                    _ => false,
                }
            }
        };
        Ok(CellValue::Bool(res))
    }

    fn parse_concat(&mut self) -> Result<CellValue, FormulaError> {
        let mut left = self.parse_add_sub()?;
        while matches!(self.peek(), Some(Token::Amp)) {
            self.pos += 1;
            let right = self.parse_add_sub()?;
            if let CellValue::Error(e) = left {
                return Err(e);
            }
            if let CellValue::Error(e) = right {
                return Err(e);
            }
            let mut joined = value_to_plain_string(&left);
            joined.push_str(&value_to_plain_string(&right));
            left = CellValue::Text(joined);
        }
        Ok(left)
    }

    fn parse_add_sub(&mut self) -> Result<CellValue, FormulaError> {
        let mut left = self.parse_mul_div()?;
        while let Some(op) = self.peek().cloned() {
            if !matches!(op, Token::Plus | Token::Minus) {
                break;
            }
            self.pos += 1;
            let right = self.parse_mul_div()?;
            let a = to_num(&left)?;
            let b = to_num(&right)?;
            left = CellValue::Number(if op == Token::Plus { a + b } else { a - b });
        }
        Ok(left)
    }

    fn parse_mul_div(&mut self) -> Result<CellValue, FormulaError> {
        let mut left = self.parse_unary()?;
        while let Some(op) = self.peek().cloned() {
            if !matches!(op, Token::Star | Token::Slash) {
                break;
            }
            self.pos += 1;
            let right = self.parse_unary()?;
            let a = to_num(&left)?;
            let b = to_num(&right)?;
            if op == Token::Slash {
                if b.abs() < 1e-12 {
                    return Err(FormulaError::DivZero);
                }
                left = CellValue::Number(a / b);
            } else {
                left = CellValue::Number(a * b);
            }
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<CellValue, FormulaError> {
        match self.peek() {
            Some(Token::Minus) => {
                self.pos += 1;
                let v = self.parse_unary()?;
                Ok(CellValue::Number(-to_num(&v)?))
            }
            Some(Token::Plus) => {
                self.pos += 1;
                self.parse_unary()
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> Result<CellValue, FormulaError> {
        let tok = self.peek().cloned().ok_or(FormulaError::Syntax)?;
        match tok {
            Token::Number(n) => {
                self.pos += 1;
                Ok(CellValue::Number(n))
            }
            Token::Str(s) => {
                self.pos += 1;
                Ok(CellValue::Text(s))
            }
            Token::LParen => {
                self.pos += 1;
                let v = self.parse_comparison()?;
                if self.peek() != Some(&Token::RParen) {
                    return Err(FormulaError::Syntax);
                }
                self.pos += 1;
                Ok(v)
            }
            Token::Ident(name) => {
                self.pos += 1;
                if self.peek() == Some(&Token::LParen) {
                    self.parse_function_call(&name)
                } else if name == "TRUE" {
                    Ok(CellValue::Bool(true))
                } else if name == "FALSE" {
                    Ok(CellValue::Bool(false))
                } else if let Some(coord) = CellCoord::parse_a1(&name) {
                    let v = eval_cell_recursive(coord, self.raw_map, self.memo, self.visiting);
                    if let CellValue::Error(e) = v {
                        Err(e)
                    } else {
                        Ok(v)
                    }
                } else {
                    Err(FormulaError::Ref)
                }
            }
            _ => Err(FormulaError::Syntax),
        }
    }

    fn skip_arg_tokens(&mut self) -> Result<(), FormulaError> {
        let mut depth = 0usize;
        while let Some(tok) = self.peek() {
            match tok {
                Token::LParen => {
                    depth += 1;
                    self.pos += 1;
                }
                Token::RParen => {
                    if depth == 0 {
                        return Ok(());
                    }
                    depth -= 1;
                    self.pos += 1;
                }
                Token::Comma if depth == 0 => return Ok(()),
                _ => {
                    self.pos += 1;
                }
            }
        }
        Err(FormulaError::Syntax)
    }

    fn parse_function_call(&mut self, name: &str) -> Result<CellValue, FormulaError> {
        // Consume '('
        self.pos += 1;

        // Lazy evaluation for IF(cond, then_expr[, else_expr]) so inactive branch cannot trigger #DIV/0!
        if name == "IF" {
            let cond_val = self.parse_comparison()?;
            if self.peek() != Some(&Token::Comma) {
                return Err(FormulaError::Syntax);
            }
            self.pos += 1;
            let cond = match cond_val {
                CellValue::Bool(b) => b,
                CellValue::Number(n) => n.abs() > 1e-12,
                CellValue::Error(e) => return Err(e),
                _ => false,
            };
            let result = if cond {
                let v = self.parse_comparison()?;
                if self.peek() == Some(&Token::Comma) {
                    self.pos += 1;
                    self.skip_arg_tokens()?;
                }
                v
            } else {
                self.skip_arg_tokens()?;
                if self.peek() == Some(&Token::Comma) {
                    self.pos += 1;
                    self.parse_comparison()?
                } else {
                    CellValue::Bool(false)
                }
            };
            if self.peek() != Some(&Token::RParen) {
                return Err(FormulaError::Syntax);
            }
            self.pos += 1;
            return Ok(result);
        }

        // Lazy evaluation for IFERROR(expr, fallback)
        if name == "IFERROR" {
            let primary = self.parse_comparison();
            let had_error = match &primary {
                Err(_) | Ok(CellValue::Error(_)) => true,
                Ok(_) => false,
            };
            if self.peek() != Some(&Token::Comma) {
                return Err(FormulaError::Syntax);
            }
            self.pos += 1;
            let result = if had_error {
                self.parse_comparison()?
            } else {
                self.skip_arg_tokens()?;
                primary.unwrap()
            };
            if self.peek() != Some(&Token::RParen) {
                return Err(FormulaError::Syntax);
            }
            self.pos += 1;
            return Ok(result);
        }

        enum FuncArg {
            Scalar(CellValue),
            Range {
                rows: usize,
                cols: usize,
                values: Vec<CellValue>,
            },
        }
        impl FuncArg {
            fn values(&self) -> &[CellValue] {
                match self {
                    Self::Scalar(v) => std::slice::from_ref(v),
                    Self::Range { values, .. } => values.as_slice(),
                }
            }
            fn first(&self) -> Option<&CellValue> {
                self.values().first()
            }
        }

        let mut args: Vec<FuncArg> = Vec::new();
        if self.peek() != Some(&Token::RParen) {
            loop {
                // Check for cell range `A1:B10`
                if let (Some(Token::Ident(start_s)), Some(Token::Colon), Some(Token::Ident(end_s))) = (
                    self.tokens.get(self.pos),
                    self.tokens.get(self.pos + 1),
                    self.tokens.get(self.pos + 2),
                ) {
                    let c1 = CellCoord::parse_a1(start_s).ok_or(FormulaError::Ref)?;
                    let c2 = CellCoord::parse_a1(end_s).ok_or(FormulaError::Ref)?;
                    self.pos += 3;
                    let r_min = c1.row.min(c2.row);
                    let r_max = c1.row.max(c2.row);
                    let c_min = c1.col.min(c2.col);
                    let c_max = c1.col.max(c2.col);
                    let rows = r_max - r_min + 1;
                    let cols = c_max - c_min + 1;
                    let mut vals = Vec::with_capacity(rows * cols);
                    for r in r_min..=r_max {
                        for c in c_min..=c_max {
                            let v = eval_cell_recursive(
                                CellCoord { row: r, col: c },
                                self.raw_map,
                                self.memo,
                                self.visiting,
                            );
                            if let CellValue::Error(e) = v {
                                return Err(e);
                            }
                            vals.push(v);
                        }
                    }
                    args.push(FuncArg::Range {
                        rows,
                        cols,
                        values: vals,
                    });
                } else {
                    let val = self.parse_comparison()?;
                    args.push(FuncArg::Scalar(val));
                }

                if self.peek() == Some(&Token::Comma) {
                    self.pos += 1;
                } else {
                    break;
                }
            }
        }
        if self.peek() != Some(&Token::RParen) {
            return Err(FormulaError::Syntax);
        }
        self.pos += 1;

        let flat_nums = || -> Vec<f64> {
            args.iter()
                .flat_map(|g| g.values().iter())
                .filter_map(CellValue::as_number)
                .collect()
        };

        match name {
            "SUM" => Ok(CellValue::Number(flat_nums().into_iter().sum())),
            "AVERAGE" | "AVG" => {
                let nums = flat_nums();
                if nums.is_empty() {
                    Err(FormulaError::DivZero)
                } else {
                    Ok(CellValue::Number(nums.iter().sum::<f64>() / nums.len() as f64))
                }
            }
            "MIN" => {
                let nums = flat_nums();
                if nums.is_empty() {
                    Ok(CellValue::Number(0.0))
                } else {
                    Ok(CellValue::Number(
                        nums.into_iter().fold(f64::INFINITY, f64::min),
                    ))
                }
            }
            "MAX" => {
                let nums = flat_nums();
                if nums.is_empty() {
                    Ok(CellValue::Number(0.0))
                } else {
                    Ok(CellValue::Number(
                        nums.into_iter().fold(f64::NEG_INFINITY, f64::max),
                    ))
                }
            }
            "COUNT" => Ok(CellValue::Number(flat_nums().len() as f64)),
            "ABS" => {
                let n = args
                    .first()
                    .and_then(|g| g.first())
                    .map(to_num)
                    .transpose()?
                    .ok_or(FormulaError::Syntax)?;
                Ok(CellValue::Number(n.abs()))
            }
            "ROUND" => {
                let n = args
                    .first()
                    .and_then(|g| g.first())
                    .map(to_num)
                    .transpose()?
                    .ok_or(FormulaError::Syntax)?;
                let digits = args
                    .get(1)
                    .and_then(|g| g.first())
                    .map(to_num)
                    .transpose()?
                    .unwrap_or(0.0) as i32;
                let factor = 10_f64.powi(digits.clamp(-6, 6));
                Ok(CellValue::Number((n * factor).round() / factor))
            }
            "AND" => {
                if args.is_empty() {
                    return Err(FormulaError::Syntax);
                }
                let mut all_true = true;
                for v in args.iter().flat_map(|g| g.values().iter()) {
                    if !cell_is_truthy(v) {
                        all_true = false;
                        break;
                    }
                }
                Ok(CellValue::Bool(all_true))
            }
            "OR" => {
                if args.is_empty() {
                    return Err(FormulaError::Syntax);
                }
                let mut any_true = false;
                for v in args.iter().flat_map(|g| g.values().iter()) {
                    if cell_is_truthy(v) {
                        any_true = true;
                        break;
                    }
                }
                Ok(CellValue::Bool(any_true))
            }
            "COUNTIF" => {
                if args.len() < 2 {
                    return Err(FormulaError::Syntax);
                }
                let crit = args[1].first().ok_or(FormulaError::Syntax)?;
                let count = args[0]
                    .values()
                    .iter()
                    .filter(|v| matches_criteria(v, crit))
                    .count();
                Ok(CellValue::Number(count as f64))
            }
            "SUMIF" => {
                if args.len() < 2 {
                    return Err(FormulaError::Syntax);
                }
                let crit = args[1].first().ok_or(FormulaError::Syntax)?;
                let crit_vals = args[0].values();
                let sum_vals = args.get(2).map(FuncArg::values).unwrap_or(crit_vals);
                let mut total = 0.0_f64;
                for (i, cv) in crit_vals.iter().enumerate() {
                    if matches_criteria(cv, crit)
                        && let Some(sv) = sum_vals.get(i)
                        && let Some(n) = sv.as_number()
                    {
                        total += n;
                    }
                }
                Ok(CellValue::Number(total))
            }
            "VLOOKUP" => {
                if args.len() < 3 {
                    return Err(FormulaError::Syntax);
                }
                let key = args[0].first().ok_or(FormulaError::Syntax)?;
                let (rows, cols, table) = match &args[1] {
                    FuncArg::Range { rows, cols, values } => (*rows, *cols, values.as_slice()),
                    FuncArg::Scalar(v) => (1, 1, std::slice::from_ref(v)),
                };
                let col_idx = args[2]
                    .first()
                    .map(to_num)
                    .transpose()?
                    .ok_or(FormulaError::Value)? as isize;
                if col_idx < 1 || (col_idx as usize) > cols {
                    return Err(FormulaError::Ref);
                }
                let col_0 = (col_idx - 1) as usize;
                let exact = args
                    .get(3)
                    .and_then(|g| g.first())
                    .map(|v| !cell_is_truthy(v))
                    .unwrap_or(true);
                let mut approx_best: Option<usize> = None;
                for r in 0..rows {
                    let row_key = &table[r * cols];
                    if cell_values_equal(row_key, key) {
                        return Ok(table[r * cols + col_0].clone());
                    }
                    if !exact
                        && let (CellValue::Number(rk), CellValue::Number(kv)) = (row_key, key)
                        && rk <= kv
                    {
                        approx_best = Some(r);
                    }
                }
                if let Some(best_r) = approx_best {
                    return Ok(table[best_r * cols + col_0].clone());
                }
                Err(FormulaError::Na)
            }
            "IF" => {
                if args.len() < 2 {
                    return Err(FormulaError::Syntax);
                }
                let cond = match args[0].first() {
                    Some(CellValue::Bool(b)) => *b,
                    Some(CellValue::Number(n)) => n.abs() > 1e-12,
                    _ => false,
                };
                if cond {
                    Ok(args[1].first().cloned().unwrap_or(CellValue::Empty))
                } else {
                    Ok(args
                        .get(2)
                        .and_then(|g| g.first())
                        .cloned()
                        .unwrap_or(CellValue::Bool(false)))
                }
            }
            "CONCAT" => {
                let joined: String = args
                    .iter()
                    .flat_map(|g| g.values().iter())
                    .map(value_to_plain_string)
                    .collect();
                Ok(CellValue::Text(joined))
            }
            _ => Err(FormulaError::Syntax),
        }
    }
}

fn cell_is_truthy(v: &CellValue) -> bool {
    match v {
        CellValue::Bool(b) => *b,
        CellValue::Number(n) => n.abs() > 1e-12,
        CellValue::Text(s) => s.eq_ignore_ascii_case("TRUE"),
        _ => false,
    }
}

fn cell_values_equal(a: &CellValue, b: &CellValue) -> bool {
    match (a.as_number(), b.as_number()) {
        (Some(na), Some(nb)) => (na - nb).abs() < 1e-9,
        _ => value_to_plain_string(a).eq_ignore_ascii_case(&value_to_plain_string(b)),
    }
}

fn matches_criteria(val: &CellValue, crit: &CellValue) -> bool {
    if let CellValue::Text(s) = crit {
        let trimmed = s.trim();
        for (op, rest) in [
            (">=", trimmed.strip_prefix(">=")),
            ("<=", trimmed.strip_prefix("<=")),
            ("<>", trimmed.strip_prefix("<>")),
            (">", trimmed.strip_prefix('>')),
            ("<", trimmed.strip_prefix('<')),
            ("=", trimmed.strip_prefix('=')),
        ] {
            if let Some(rhs) = rest {
                let rhs = rhs.trim();
                if let (Some(lv), Ok(rv)) = (val.as_number(), rhs.parse::<f64>()) {
                    return match op {
                        ">=" => lv >= rv - 1e-9,
                        "<=" => lv <= rv + 1e-9,
                        "<>" => (lv - rv).abs() >= 1e-9,
                        ">" => lv > rv + 1e-9,
                        "<" => lv < rv - 1e-9,
                        "=" => (lv - rv).abs() < 1e-9,
                        _ => false,
                    };
                }
                let ls = value_to_plain_string(val);
                return match op {
                    "<>" => !ls.eq_ignore_ascii_case(rhs),
                    "=" => ls.eq_ignore_ascii_case(rhs),
                    _ => false,
                };
            }
        }
        return value_to_plain_string(val).eq_ignore_ascii_case(trimmed);
    }
    cell_values_equal(val, crit)
}

fn to_num(v: &CellValue) -> Result<f64, FormulaError> {
    match v {
        CellValue::Number(n) => Ok(*n),
        CellValue::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        CellValue::Empty => Ok(0.0),
        CellValue::Error(e) => Err(*e),
        CellValue::Text(_) => Err(FormulaError::Syntax),
    }
}

fn value_to_plain_string(v: &CellValue) -> String {
    match v {
        CellValue::Empty => String::new(),
        CellValue::Number(n) => format!("{n}"),
        CellValue::Text(s) => s.clone(),
        CellValue::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
        CellValue::Error(e) => e.as_str().into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formula_engine_evaluates_ranges_if_and_detects_cycles() {
        let mut sheet = CalcSheet::sample_financial_sheet();
        // F8 = SUM(F2:F7) = 62900 + 83400 + 45300 + 31500 + 16000 + 23500 = 262600
        let total = sheet
            .get_cell(CellCoord { row: 7, col: 5 })
            .unwrap()
            .value
            .as_number()
            .unwrap();
        assert!((total - 262_600.0).abs() < 1e-6);

        // Introduce circular reference A20 = B20, B20 = A20
        sheet.set_cell_input(CellCoord { row: 19, col: 0 }, "=B20".into());
        sheet.set_cell_input(CellCoord { row: 19, col: 1 }, "=A20".into());
        assert_eq!(
            sheet.display_at(CellCoord { row: 19, col: 0 }),
            "#CYCLE!"
        );
    }

    #[test]
    fn xlsx_export_and_import_roundtrip_preserves_values_and_formulas() {
        let sheet = CalcSheet::sample_financial_sheet();
        let tmp = std::env::temp_dir().join(format!(
            "slintrust_calc_roundtrip_{}.xlsx",
            std::process::id()
        ));
        sheet.export_xlsx(&tmp).expect("xlsx export should succeed");
        let loaded = CalcSheet::import_xlsx(&tmp).expect("xlsx import should succeed");
        let _ = std::fs::remove_file(&tmp);

        assert_eq!(loaded.display_at(CellCoord { row: 0, col: 0 }), "Product / Region");
        let total = loaded
            .get_cell(CellCoord { row: 7, col: 5 })
            .and_then(|c| c.value.as_number())
            .unwrap_or(0.0);
        assert!((total - 262_600.0).abs() < 1e-3, "got total={total}");
    }

    #[test]
    fn formula_engine_handles_empty_min_max_lazy_if_and_absolute_refs() {
        let mut sheet = CalcSheet::new("Test", 20, 10);
        // Empty MIN / MAX must return 0, not f64::MAX / f64::MIN
        sheet.set_cell_input(CellCoord { row: 0, col: 0 }, "=MIN(D1:D5)".into());
        sheet.set_cell_input(CellCoord { row: 0, col: 1 }, "=MAX(D1:D5)".into());
        assert_eq!(sheet.display_at(CellCoord { row: 0, col: 0 }), "0");
        assert_eq!(sheet.display_at(CellCoord { row: 0, col: 1 }), "0");

        // Lazy IF must not evaluate inactive branch (1/0)
        sheet.set_cell_input(CellCoord { row: 1, col: 0 }, "=IF(0=0, 42, 1/0)".into());
        sheet.set_cell_input(CellCoord { row: 1, col: 1 }, "=IF(0=1, 1/0, 99)".into());
        assert_eq!(sheet.display_at(CellCoord { row: 1, col: 0 }), "42");
        assert_eq!(sheet.display_at(CellCoord { row: 1, col: 1 }), "99");

        // Absolute references ($B$3:$B$4)
        sheet.set_cell_input(CellCoord { row: 2, col: 1 }, "10".into());
        sheet.set_cell_input(CellCoord { row: 3, col: 1 }, "25".into());
        sheet.set_cell_input(CellCoord { row: 4, col: 1 }, "=SUM($B$3:$B$4)".into());
        assert_eq!(sheet.display_at(CellCoord { row: 4, col: 1 }), "35");
    }

    #[test]
    fn xlsx_import_preserves_offset_range_not_starting_at_a1() {
        let mut sheet = CalcSheet::new("Offset", 20, 10);
        sheet.set_cell_input(CellCoord { row: 4, col: 2 }, "123".into()); // C5
        sheet.set_cell_input(CellCoord { row: 9, col: 4 }, "=C5*2".into()); // E10
        let tmp = std::env::temp_dir().join(format!(
            "slintrust_calc_offset_{}.xlsx",
            std::process::id()
        ));
        sheet.export_xlsx(&tmp).expect("offset xlsx export");
        let loaded = CalcSheet::import_xlsx(&tmp).expect("offset xlsx import");
        let _ = std::fs::remove_file(&tmp);

        assert_eq!(loaded.display_at(CellCoord { row: 4, col: 2 }), "123");
        assert_eq!(loaded.display_at(CellCoord { row: 9, col: 4 }), "246");
    }

    #[test]
    fn wave3b_extra_functions_shift_refs_multisheet_and_structural_ops() {
        let mut sheet = CalcSheet::new("P1", 30, 10);
        sheet.set_cell_input(CellCoord { row: 0, col: 0 }, "Item".into());
        sheet.set_cell_input(CellCoord { row: 0, col: 1 }, "Amount".into());
        sheet.set_cell_input(CellCoord { row: 1, col: 0 }, "Alpha".into());
        sheet.set_cell_input(CellCoord { row: 1, col: 1 }, "100".into());
        sheet.set_cell_input(CellCoord { row: 2, col: 0 }, "Beta".into());
        sheet.set_cell_input(CellCoord { row: 2, col: 1 }, "250".into());
        sheet.set_cell_input(CellCoord { row: 3, col: 0 }, "Gamma".into());
        sheet.set_cell_input(CellCoord { row: 3, col: 1 }, "50".into());

        // SUMIF / COUNTIF / IFERROR / VLOOKUP / AND / OR / &
        sheet.set_cell_input(CellCoord { row: 5, col: 0 }, "=COUNTIF(B2:B4, \">=100\")".into());
        sheet.set_cell_input(CellCoord { row: 5, col: 1 }, "=SUMIF(B2:B4, \">=100\")".into());
        sheet.set_cell_input(CellCoord { row: 5, col: 2 }, "=IFERROR(1/0, 777)".into());
        sheet.set_cell_input(CellCoord { row: 5, col: 3 }, "=VLOOKUP(\"Beta\", A2:B4, 2, FALSE)".into());
        sheet.set_cell_input(CellCoord { row: 5, col: 4 }, "=AND(1, B2>50)".into());
        sheet.set_cell_input(CellCoord { row: 5, col: 5 }, "=OR(0, B4=50)".into());
        sheet.set_cell_input(CellCoord { row: 5, col: 6 }, "=A2 & \"-\" & B2".into());

        assert_eq!(sheet.display_at(CellCoord { row: 5, col: 0 }), "2");
        assert_eq!(sheet.display_at(CellCoord { row: 5, col: 1 }), "350");
        assert_eq!(sheet.display_at(CellCoord { row: 5, col: 2 }), "777");
        assert_eq!(sheet.display_at(CellCoord { row: 5, col: 3 }), "250");
        assert_eq!(sheet.display_at(CellCoord { row: 5, col: 4 }), "TRUE");
        assert_eq!(sheet.display_at(CellCoord { row: 5, col: 5 }), "TRUE");
        assert_eq!(sheet.display_at(CellCoord { row: 5, col: 6 }), "Alpha-100");

        // Relative reference shifting preserves $ locked axes
        assert_eq!(
            shift_formula_references("=SUM(B2:$E$2)+$A2", 2, 1),
            "=SUM(C4:$E$2)+$A4"
        );

        // Sort descending by Amount (column 1), preserving row 0 header
        let mut sortable = CalcSheet::new("Sort", 10, 4);
        sortable.set_cell_input(CellCoord { row: 0, col: 0 }, "Name".into());
        sortable.set_cell_input(CellCoord { row: 0, col: 1 }, "Score".into());
        sortable.set_cell_input(CellCoord { row: 1, col: 0 }, "Low".into());
        sortable.set_cell_input(CellCoord { row: 1, col: 1 }, "10".into());
        sortable.set_cell_input(CellCoord { row: 2, col: 0 }, "High".into());
        sortable.set_cell_input(CellCoord { row: 2, col: 1 }, "90".into());
        assert!(sortable.sort_by_column(1, false, true));
        assert_eq!(sortable.display_at(CellCoord { row: 1, col: 0 }), "High");

        // Row insert shifts formula references
        sortable.set_cell_input(CellCoord { row: 3, col: 1 }, "=B2+1".into());
        sortable.insert_row(1);
        assert_eq!(sortable.raw_at(CellCoord { row: 4, col: 1 }), "=B3+1");

        // Multi-sheet XLSX roundtrip
        let wb = CalcWorkbook::sample_workbook();
        assert_eq!(wb.sheets.len(), 2);
        let tmp = std::env::temp_dir().join(format!(
            "slintrust_calc_multisheet_{}.xlsx",
            std::process::id()
        ));
        wb.export_xlsx(&tmp).expect("multisheet xlsx export");
        let loaded_wb = CalcWorkbook::import_xlsx(&tmp).expect("multisheet xlsx import");
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(loaded_wb.sheets.len(), 2);
        assert_eq!(loaded_wb.sheets[1].name, "Summary");
    }
}
