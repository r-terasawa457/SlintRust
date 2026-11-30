//! Tier 2 Pro tools pure-Rust models: 100k LogViewer, LCS Diff Viewer, Charts, and PropertyGrid.

use std::time::Instant;

// --- 1. 100,000-row Real-time Log Viewer ---

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Warn,
    Error,
}

impl LogLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Info => "INFO",
            Self::Warn => "WARN",
            Self::Error => "ERROR",
        }
    }
}

#[derive(Debug, Clone)]
pub struct LogLine {
    pub seq: u64,
    pub timestamp: String,
    pub level: LogLevel,
    pub module: String,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct LogBufferState {
    lines: Vec<LogLine>,
    visible_indices: Vec<usize>,
    level_filter: Option<LogLevel>,
    query: String,
    last_filter_us: u128,
}

impl LogBufferState {
    pub fn from_generated(count: usize) -> Self {
        let modules = ["winit", "skia", "wayland", "accesskit", "ui-kit", "tokio"];
        let msgs = [
            "Frame presented cleanly within 16.6ms budget",
            "Wayland fractional scale factor applied (1.25x)",
            "AT-SPI2 node tree synchronized with AccessKit",
            "Virtual ListView recycled 18 visible row delegates",
            "IME pre-edit commit accepted without focus loss",
            "Backdrop blur pass skipped on software fallback",
            "Portal settings changed: color-scheme=prefer-dark",
        ];

        let mut lines = Vec::with_capacity(count);
        for i in 0..count {
            let level = match i % 23 {
                0 => LogLevel::Error,
                1 | 7 | 15 => LogLevel::Warn,
                _ => LogLevel::Info,
            };
            let sec = (i / 100) % 60;
            let min = (i / 6000) % 60;
            let ms = (i * 17) % 1000;
            lines.push(LogLine {
                seq: (i + 1) as u64,
                timestamp: format!("01:{min:02}:{sec:02}.{ms:03}"),
                level,
                module: modules[i % modules.len()].to_string(),
                message: format!("{} [ev#{:06}]", msgs[i % msgs.len()], i + 1),
            });
        }

        let mut state = Self {
            lines,
            visible_indices: Vec::with_capacity(count),
            level_filter: None,
            query: String::new(),
            last_filter_us: 0,
        };
        state.rebuild_visible();
        state
    }

    pub fn total_len(&self) -> usize {
        self.lines.len()
    }

    pub fn visible_len(&self) -> usize {
        self.visible_indices.len()
    }

    pub fn get_visible(&self, row: usize) -> Option<&LogLine> {
        let &idx = self.visible_indices.get(row)?;
        self.lines.get(idx)
    }

    pub fn level_filter(&self) -> Option<LogLevel> {
        self.level_filter
    }

    pub fn last_filter_us(&self) -> u128 {
        self.last_filter_us
    }

    pub fn set_level_filter(&mut self, level: Option<LogLevel>) {
        self.level_filter = level;
        self.rebuild_visible();
    }

    pub fn set_query(&mut self, query: &str) {
        self.query = query.trim().to_string();
        self.rebuild_visible();
    }

    pub fn append_live_batch(&mut self, n: usize) {
        let start_seq = self.lines.len() as u64 + 1;
        for i in 0..n {
            let seq = start_seq + i as u64;
            let level = if seq.is_multiple_of(5) {
                LogLevel::Warn
            } else {
                LogLevel::Info
            };
            self.lines.push(LogLine {
                seq,
                timestamp: format!("01:59:{:02}.{:03}", (seq % 60), (seq * 31) % 1000),
                level,
                module: "live-stream".into(),
                message: format!("Live appended telemetry event #{seq:06}"),
            });
        }
        self.rebuild_visible();
    }

    fn rebuild_visible(&mut self) {
        let t0 = Instant::now();
        let q_lc = self.query.to_lowercase();
        self.visible_indices.clear();

        for (idx, line) in self.lines.iter().enumerate() {
            if let Some(lvl) = self.level_filter
                && line.level != lvl
            {
                continue;
            }
            if !q_lc.is_empty()
                && !line.message.to_lowercase().contains(&q_lc)
                && !line.module.to_lowercase().contains(&q_lc)
            {
                continue;
            }
            self.visible_indices.push(idx);
        }
        self.last_filter_us = t0.elapsed().as_micros();
    }
}

// --- 2. Pure-Rust LCS Diff Viewer (Unified + Split) ---

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffKind {
    Equal,
    Added,
    Removed,
}

impl DiffKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Equal => "equal",
            Self::Added => "added",
            Self::Removed => "removed",
        }
    }
}

#[derive(Debug, Clone)]
pub struct UnifiedDiffLine {
    pub old_line: String,
    pub new_line: String,
    pub kind: DiffKind,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct SplitDiffRow {
    pub left_no: String,
    pub left_text: String,
    pub left_kind: DiffKind,
    pub right_no: String,
    pub right_text: String,
    pub right_kind: DiffKind,
}

#[derive(Debug, Clone)]
pub struct DiffModelState {
    pub unified: Vec<UnifiedDiffLine>,
    pub split: Vec<SplitDiffRow>,
    pub added_count: usize,
    pub removed_count: usize,
}

impl DiffModelState {
    pub fn compute(old_text: &str, new_text: &str) -> Self {
        let a: Vec<&str> = old_text.lines().collect();
        let b: Vec<&str> = new_text.lines().collect();
        let n = a.len();
        let m = b.len();

        let mut dp = vec![vec![0usize; m + 1]; n + 1];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                dp[i][j] = if a[i] == b[j] {
                    dp[i + 1][j + 1] + 1
                } else {
                    dp[i + 1][j].max(dp[i][j + 1])
                };
            }
        }

        let mut unified = Vec::new();
        let mut split = Vec::new();
        let mut added_count = 0usize;
        let mut removed_count = 0usize;

        let (mut i, mut j) = (0usize, 0usize);
        while i < n || j < m {
            if i < n && j < m && a[i] == b[j] {
                unified.push(UnifiedDiffLine {
                    old_line: (i + 1).to_string(),
                    new_line: (j + 1).to_string(),
                    kind: DiffKind::Equal,
                    text: a[i].to_string(),
                });
                split.push(SplitDiffRow {
                    left_no: (i + 1).to_string(),
                    left_text: a[i].to_string(),
                    left_kind: DiffKind::Equal,
                    right_no: (j + 1).to_string(),
                    right_text: b[j].to_string(),
                    right_kind: DiffKind::Equal,
                });
                i += 1;
                j += 1;
            } else if j < m && (i == n || dp[i][j + 1] >= dp[i + 1][j]) {
                added_count += 1;
                unified.push(UnifiedDiffLine {
                    old_line: String::new(),
                    new_line: (j + 1).to_string(),
                    kind: DiffKind::Added,
                    text: b[j].to_string(),
                });
                split.push(SplitDiffRow {
                    left_no: String::new(),
                    left_text: String::new(),
                    left_kind: DiffKind::Equal,
                    right_no: (j + 1).to_string(),
                    right_text: b[j].to_string(),
                    right_kind: DiffKind::Added,
                });
                j += 1;
            } else {
                removed_count += 1;
                unified.push(UnifiedDiffLine {
                    old_line: (i + 1).to_string(),
                    new_line: String::new(),
                    kind: DiffKind::Removed,
                    text: a[i].to_string(),
                });
                split.push(SplitDiffRow {
                    left_no: (i + 1).to_string(),
                    left_text: a[i].to_string(),
                    left_kind: DiffKind::Removed,
                    right_no: String::new(),
                    right_text: String::new(),
                    right_kind: DiffKind::Equal,
                });
                i += 1;
            }
        }

        Self {
            unified,
            split,
            added_count,
            removed_count,
        }
    }

    pub fn from_sample() -> Self {
        let old = "\
[profile.release]
opt-level = 3
lto = false
strip = false

// UI table rendering (old)
StandardTableView {
    columns: [\"ID\", \"Name\", \"Status\"];
    rows: root.rows;
}
// Note: Fluent header has 6px right offset";

        let new = "\
[profile.release-thin]
inherits = \"release\"
lto = \"thin\"
strip = true

// UI table rendering (Phase 4-2b virtualized)
DataGrid {
    rows: root.live-10k-model;
    sort-column: root.sort-col;
    // Unified 16px right padding eliminates scrollbar offset
}";

        Self::compute(old, new)
    }
}

// --- 3. PropertyGrid / Inspector Model ---

#[derive(Debug, Clone)]
pub struct PropEntry {
    pub id: String,
    pub group: String,
    pub label: String,
    pub kind: String,
    pub bool_val: bool,
    pub num_val: i32,
    pub text_val: String,
    pub enum_options: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct PropertyGridState {
    entries: Vec<PropEntry>,
}

impl Default for PropertyGridState {
    fn default() -> Self {
        Self::from_sample()
    }
}

impl PropertyGridState {
    pub fn from_sample() -> Self {
        Self {
            entries: vec![
                PropEntry {
                    id: "renderer".into(),
                    group: "Graphics".into(),
                    label: "Renderer Backend".into(),
                    kind: "enum".into(),
                    bool_val: false,
                    num_val: 0,
                    text_val: "Skia OpenGL".into(),
                    enum_options: vec![
                        "Skia OpenGL".into(),
                        "Skia WGPU".into(),
                        "FemtoVG".into(),
                        "Software".into(),
                    ],
                },
                PropEntry {
                    id: "blur".into(),
                    group: "Graphics".into(),
                    label: "Backdrop Blur".into(),
                    kind: "bool".into(),
                    bool_val: true,
                    num_val: 0,
                    text_val: String::new(),
                    enum_options: Vec::new(),
                },
                PropEntry {
                    id: "fps_cap".into(),
                    group: "Performance".into(),
                    label: "Target Refresh (Hz)".into(),
                    kind: "number".into(),
                    bool_val: false,
                    num_val: 60,
                    text_val: String::new(),
                    enum_options: Vec::new(),
                },
                PropEntry {
                    id: "row_height".into(),
                    group: "Layout".into(),
                    label: "Grid Row Height (px)".into(),
                    kind: "number".into(),
                    bool_val: false,
                    num_val: 34,
                    text_val: String::new(),
                    enum_options: Vec::new(),
                },
                PropEntry {
                    id: "a11y".into(),
                    group: "Accessibility".into(),
                    label: "AT-SPI2 / AccessKit".into(),
                    kind: "bool".into(),
                    bool_val: true,
                    num_val: 0,
                    text_val: String::new(),
                    enum_options: Vec::new(),
                },
                PropEntry {
                    id: "window_title".into(),
                    group: "Window".into(),
                    label: "Workspace Name".into(),
                    kind: "text".into(),
                    bool_val: false,
                    num_val: 0,
                    text_val: "SlintRust Studio".into(),
                    enum_options: Vec::new(),
                },
            ],
        }
    }

    pub fn entries(&self) -> &[PropEntry] {
        &self.entries
    }

    pub fn toggle_bool(&mut self, id: &str) {
        if let Some(e) = self.entries.iter_mut().find(|p| p.id == id) {
            e.bool_val = !e.bool_val;
        }
    }

    pub fn step_number(&mut self, id: &str, delta: i32) {
        if let Some(e) = self.entries.iter_mut().find(|p| p.id == id) {
            e.num_val = (e.num_val + delta).clamp(12, 240);
        }
    }

    pub fn cycle_enum(&mut self, id: &str) {
        if let Some(e) = self.entries.iter_mut().find(|p| p.id == id)
            && !e.enum_options.is_empty()
        {
            let cur = e
                .enum_options
                .iter()
                .position(|opt| opt == &e.text_val)
                .unwrap_or(0);
            let next = (cur + 1) % e.enum_options.len();
            e.text_val = e.enum_options[next].clone();
        }
    }

    pub fn set_text(&mut self, id: &str, val: String) {
        if let Some(e) = self.entries.iter_mut().find(|p| p.id == id) {
            e.text_val = val;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_buffer_handles_100k_lines_and_level_filter() {
        let mut logs = LogBufferState::from_generated(100_000);
        assert_eq!(logs.total_len(), 100_000);
        assert_eq!(logs.visible_len(), 100_000);

        logs.set_level_filter(Some(LogLevel::Error));
        assert!(logs.visible_len() > 0 && logs.visible_len() < 10_000);
        assert_eq!(logs.get_visible(0).unwrap().level, LogLevel::Error);

        logs.append_live_batch(5);
        assert_eq!(logs.total_len(), 100_005);
    }

    #[test]
    fn diff_computes_added_and_removed_lines() {
        let diff = DiffModelState::from_sample();
        assert!(diff.added_count > 0);
        assert!(diff.removed_count > 0);
        assert!(!diff.unified.is_empty());
        assert!(!diff.split.is_empty());
    }

    #[test]
    fn property_grid_updates_typed_values() {
        let mut props = PropertyGridState::from_sample();
        props.toggle_bool("blur");
        assert!(!props.entries().iter().find(|p| p.id == "blur").unwrap().bool_val);
        props.step_number("fps_cap", 60);
        assert_eq!(props.entries().iter().find(|p| p.id == "fps_cap").unwrap().num_val, 120);
        props.cycle_enum("renderer");
        assert_eq!(
            props.entries().iter().find(|p| p.id == "renderer").unwrap().text_val,
            "Skia WGPU"
        );
    }
}
