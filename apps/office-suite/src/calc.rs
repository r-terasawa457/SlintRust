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
}

impl FormulaError {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cycle => "#CYCLE!",
            Self::DivZero => "#DIV/0!",
            Self::Ref => "#REF!",
            Self::Syntax => "#ERROR!",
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
    pub fn linked_chart_items(&self) -> Vec<(String, f64)> {
        let mut out = Vec::new();
        for r in 1..=6 {
            let label = self.display_at(CellCoord { row: r, col: 0 });
            if label.is_empty() {
                continue;
            }
            let val = self
                .get_cell(CellCoord { row: r, col: 5 })
                .and_then(|c| c.value.as_number())
                .unwrap_or(0.0);
            out.push((label, val.max(0.0)));
        }
        out
    }

    /// Export workbook to a real `.xlsx` file using pure-Rust `rust_xlsxwriter 0.105`.
    pub fn export_xlsx(&self, path: &Path) -> Result<(), String> {
        let mut workbook = Workbook::new();
        let worksheet = workbook.add_worksheet();
        let _ = worksheet.set_name(self.name.chars().take(31).collect::<String>());
        let bold_fmt = Format::new().set_bold();

        let mut coords: Vec<CellCoord> = self.cells.keys().copied().collect();
        coords.sort();

        for coord in coords {
            let Some(cell) = self.cells.get(&coord) else { continue };
            let r = coord.row as u32;
            let c = coord.col as u16;
            if cell.raw.trim_start().starts_with('=') {
                let formula_str = cell.raw.trim_start();
                let res = if cell.bold {
                    worksheet.write_formula_with_format(r, c, formula_str, &bold_fmt)
                } else {
                    worksheet.write_formula(r, c, formula_str)
                };
                res.map_err(|e| format!("XLSX formula write error: {e}"))?;
            } else {
                match &cell.value {
                    CellValue::Number(n) => {
                        let res = if cell.bold {
                            worksheet.write_number_with_format(r, c, *n, &bold_fmt)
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
                        let res = if cell.bold {
                            worksheet.write_string_with_format(r, c, &cell.raw, &bold_fmt)
                        } else {
                            worksheet.write_string(r, c, &cell.raw)
                        };
                        res.map_err(|e| format!("XLSX string write error: {e}"))?;
                    }
                }
            }
        }

        workbook
            .save(path)
            .map_err(|e| format!("XLSX save error: {e}"))
    }

    /// Import the first worksheet of an `.xlsx`/`.xls`/`.ods` file via pure-Rust `calamine 0.38`.
    pub fn import_xlsx(path: &Path) -> Result<Self, String> {
        let mut workbook =
            open_workbook_auto(path).map_err(|e| format!("XLSX open error: {e}"))?;
        let sheet_name = workbook
            .sheet_names()
            .first()
            .cloned()
            .ok_or_else(|| "Workbook has no worksheets".to_string())?;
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
        let mut sheet = Self::new(sheet_name, max_r.max(60), max_c.max(12));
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
        Ok(sheet)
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
        let left = self.parse_add_sub()?;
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
        let right = self.parse_add_sub()?;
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

        let mut args: Vec<Vec<CellValue>> = Vec::new();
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
                    let mut vals = Vec::new();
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
                    args.push(vals);
                } else {
                    let val = self.parse_comparison()?;
                    args.push(vec![val]);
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
                .flat_map(|g| g.iter())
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
                    .flat_map(|g| g.iter())
                    .map(value_to_plain_string)
                    .collect();
                Ok(CellValue::Text(joined))
            }
            _ => Err(FormulaError::Syntax),
        }
    }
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
}
