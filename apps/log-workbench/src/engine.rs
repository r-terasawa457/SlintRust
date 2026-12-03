//! Pure-Rust log parsing, indexing, async-cancellable regex/facet search,
//! incremental tail append, bookmarking, and filtered export engine.

use std::collections::HashSet;
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use app_core::file_watch::{FileChangeDetector, FileChangeKind};
use regex::{Regex, RegexBuilder};

pub const ALL_LEVELS_MASK: u8 = 0b1111;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeverityLevel {
    Debug,
    Info,
    Warn,
    Error,
}

impl SeverityLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Debug => "DEBUG",
            Self::Info => "INFO",
            Self::Warn => "WARN",
            Self::Error => "ERROR",
        }
    }

    pub fn bit(self) -> u8 {
        match self {
            Self::Debug => 1 << 0,
            Self::Info => 1 << 1,
            Self::Warn => 1 << 2,
            Self::Error => 1 << 3,
        }
    }

    pub fn from_token(tok: &str) -> Self {
        match tok.trim().to_ascii_uppercase().as_str() {
            "ERROR" | "ERR" | "FATAL" | "CRIT" | "CRITICAL" => Self::Error,
            "WARN" | "WARNING" => Self::Warn,
            "DEBUG" | "TRACE" => Self::Debug,
            _ => Self::Info,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ParsedLogEntry {
    pub seq: u64,
    pub timestamp: String,
    pub level: SeverityLevel,
    pub module: String,
    pub message: String,
    pub raw: String,
    pub extra_lines: Vec<String>,
    pub json_fields: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogFilterSpec {
    pub level_mask: u8,
    pub module_filter: Option<String>,
    pub query: String,
    pub exclude_query: String,
    pub time_from: String,
    pub time_to: String,
    pub use_regex: bool,
    pub case_sensitive: bool,
    pub bookmarks_only: bool,
}

impl Default for LogFilterSpec {
    fn default() -> Self {
        Self {
            level_mask: ALL_LEVELS_MASK,
            module_filter: None,
            query: String::new(),
            exclude_query: String::new(),
            time_from: String::new(),
            time_to: String::new(),
            use_regex: true,
            case_sensitive: false,
            bookmarks_only: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SearchOutcome {
    pub generation: u64,
    pub visible_indices: Vec<usize>,
    pub elapsed_ms: f64,
    pub regex_error: Option<String>,
    pub cancelled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Log,
    Jsonl,
    Csv,
}

/// Auto-parse either structured JSONL or plaintext/syslog line.
pub fn parse_log_line(seq: u64, raw: &str) -> ParsedLogEntry {
    let trimmed = raw.trim();
    if trimmed.starts_with('{') && trimmed.ends_with('}')
        && let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(trimmed)
    {
        let timestamp = map
            .get("ts")
            .or_else(|| map.get("timestamp"))
            .or_else(|| map.get("time"))
            .and_then(|v| v.as_str())
            .unwrap_or("00:00:00.000")
            .to_string();
        let level = SeverityLevel::from_token(
            map.get("level")
                .or_else(|| map.get("severity"))
                .and_then(|v| v.as_str())
                .unwrap_or("INFO"),
        );
        let module = map
            .get("module")
            .or_else(|| map.get("service"))
            .or_else(|| map.get("target"))
            .and_then(|v| v.as_str())
            .unwrap_or("json")
            .to_string();
        let message = map
            .get("msg")
            .or_else(|| map.get("message"))
            .and_then(|v| v.as_str())
            .map(ToString::to_string)
            .unwrap_or_else(|| trimmed.to_string());

        let mut fields: Vec<(String, String)> = map
            .into_iter()
            .map(|(k, v)| {
                let s = match v {
                    serde_json::Value::String(st) => st,
                    other => other.to_string(),
                };
                (k, s)
            })
            .collect();
        fields.sort_by(|a, b| a.0.cmp(&b.0));

        return ParsedLogEntry {
            seq,
            timestamp,
            level,
            module,
            message,
            raw: raw.to_string(),
            extra_lines: Vec::new(),
            json_fields: fields,
        };
    }

    // Plaintext format: `HH:MM:SS.mmm [LEVEL] module: message` or free-form
    let parts: Vec<&str> = trimmed.splitn(4, ' ').collect();
    if parts.len() >= 4 && parts[1].starts_with('[') && parts[1].ends_with(']') {
        let timestamp = parts[0].to_string();
        let level = SeverityLevel::from_token(&parts[1][1..parts[1].len() - 1]);
        let module = parts[2].trim_end_matches(':').to_string();
        let message = parts[3].to_string();
        return ParsedLogEntry {
            seq,
            timestamp,
            level,
            module,
            message,
            raw: raw.to_string(),
            extra_lines: Vec::new(),
            json_fields: Vec::new(),
        };
    }

    // Fallback free-form heuristic
    let upper = trimmed.to_ascii_uppercase();
    let level = if upper.contains("ERROR") || upper.contains("FATAL") {
        SeverityLevel::Error
    } else if upper.contains("WARN") {
        SeverityLevel::Warn
    } else if upper.contains("DEBUG") {
        SeverityLevel::Debug
    } else {
        SeverityLevel::Info
    };

    ParsedLogEntry {
        seq,
        timestamp: format!("L{seq:06}"),
        level,
        module: "plain".to_string(),
        message: trimmed.to_string(),
        raw: raw.to_string(),
        extra_lines: Vec::new(),
        json_fields: Vec::new(),
    }
}

/// Detect stack trace / multi-line continuation lines (Java, Rust, Python, indented blocks).
pub fn is_continuation_line(line: &str) -> bool {
    if line.starts_with(' ') || line.starts_with('\t') {
        return true;
    }
    let trimmed = line.trim_start();
    trimmed.starts_with("at ")
        || trimmed.starts_with("Caused by:")
        || trimmed.starts_with("Traceback")
        || trimmed.starts_with("stack backtrace:")
        || trimmed.starts_with("File \"")
}

/// Parse a sequence of lines while bundling multi-line stack traces onto the preceding entry.
pub fn parse_log_lines_multiline<I, S>(lines: I, start_seq: u64) -> Vec<ParsedLogEntry>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut entries: Vec<ParsedLogEntry> = Vec::new();
    let mut next_seq = start_seq;
    for raw_line in lines {
        let line = raw_line.as_ref().trim_end_matches(['\r', '\n']);
        if line.trim().is_empty() {
            continue;
        }
        if let Some(last) = entries.last_mut()
            && last.json_fields.is_empty()
            && is_continuation_line(line)
        {
            last.extra_lines.push(line.to_string());
            last.raw.push('\n');
            last.raw.push_str(line);
            continue;
        }
        entries.push(parse_log_line(next_seq, line));
        next_seq += 1;
    }
    entries
}

fn read_lossy_lines<R: BufRead>(mut reader: R) -> Result<Vec<String>, String> {
    let mut lines = Vec::new();
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let n = reader
            .read_until(b'\n', &mut buf)
            .map_err(|e| format!("ログファイルの読み込みに失敗しました: {e}"))?;
        if n == 0 {
            break;
        }
        let s = String::from_utf8_lossy(&buf)
            .trim_end_matches(['\r', '\n'])
            .to_string();
        lines.push(s);
    }
    Ok(lines)
}

fn text_matches_query(
    entry: &ParsedLogEntry,
    compiled_regex: Option<&Regex>,
    query_cmp: &str,
    case_sensitive: bool,
) -> bool {
    if let Some(re) = compiled_regex {
        return re.is_match(&entry.message) || re.is_match(&entry.module) || re.is_match(&entry.raw);
    }
    if query_cmp.is_empty() {
        return true;
    }
    if case_sensitive {
        entry.message.contains(query_cmp)
            || entry.module.contains(query_cmp)
            || entry.raw.contains(query_cmp)
    } else {
        entry.message.to_lowercase().contains(query_cmp)
            || entry.module.to_lowercase().contains(query_cmp)
            || entry.raw.to_lowercase().contains(query_cmp)
    }
}

/// Check if a log timestamp falls within optional `[from, to]` bounds.
/// Supports both `HH:MM:SS(.mmm)` and ISO-8601 (`YYYY-MM-DDTHH:MM:SS...`) formats gracefully.
pub fn timestamp_in_range(ts: &str, from: &str, to: &str) -> bool {
    let f = from.trim();
    let t = to.trim();
    if f.is_empty() && t.is_empty() {
        return true;
    }
    let ts_trim = ts.trim();
    if ts_trim.is_empty() {
        return false;
    }
    let bound_is_tod = |b: &str| b.contains(':') && !b.contains('-') && !b.contains('T');
    fn extract_tod(s: &str) -> &str {
        let after_t = s.split_once('T').map(|(_, r)| r).unwrap_or(s);
        let after_space = after_t.split_once(' ').map(|(_, r)| r).unwrap_or(after_t);
        after_space
            .trim_end_matches('Z')
            .split_once('+')
            .map(|(l, _)| l)
            .unwrap_or(after_space.trim_end_matches('Z'))
    }
    let check_lower = |bound: &str| -> bool {
        if bound.is_empty() {
            return true;
        }
        let target = if bound_is_tod(bound) {
            extract_tod(ts_trim)
        } else {
            ts_trim
        };
        if !target.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            return false;
        }
        target >= bound
    };
    let check_upper = |bound: &str| -> bool {
        if bound.is_empty() {
            return true;
        }
        let target = if bound_is_tod(bound) {
            extract_tod(ts_trim)
        } else {
            ts_trim
        };
        if !target.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            return false;
        }
        // Prefix-friendly upper bound: e.g. "10:05" matches "10:05:59.999"
        if target.starts_with(bound) {
            return true;
        }
        target <= bound
    };
    check_lower(f) && check_upper(t)
}

/// Evaluate whether a single entry satisfies `filter` and optional compiled include/exclude regexes.
pub fn entry_matches(
    entry: &ParsedLogEntry,
    filter: &LogFilterSpec,
    compiled_regex: Option<&Regex>,
    query_cmp: &str,
    compiled_exclude: Option<&Regex>,
    exclude_cmp: &str,
    bookmarks: &HashSet<u64>,
) -> bool {
    if filter.bookmarks_only && !bookmarks.contains(&entry.seq) {
        return false;
    }
    if (filter.level_mask & entry.level.bit()) == 0 {
        return false;
    }
    if let Some(mod_f) = &filter.module_filter
        && !mod_f.is_empty()
        && !entry.module.eq_ignore_ascii_case(mod_f)
    {
        return false;
    }
    if !timestamp_in_range(&entry.timestamp, &filter.time_from, &filter.time_to) {
        return false;
    }
    if !text_matches_query(entry, compiled_regex, query_cmp, filter.case_sensitive) {
        return false;
    }
    if (compiled_exclude.is_some() || !exclude_cmp.is_empty())
        && text_matches_query(entry, compiled_exclude, exclude_cmp, filter.case_sensitive)
    {
        return false;
    }
    true
}

/// Compile a regex pattern with case sensitivity and safety size limit.
pub fn compile_pattern_regex(
    pattern: &str,
    use_regex: bool,
    case_sensitive: bool,
) -> Result<Option<Regex>, String> {
    let q = pattern.trim();
    if !use_regex || q.is_empty() {
        return Ok(None);
    }
    RegexBuilder::new(q)
        .case_insensitive(!case_sensitive)
        .size_limit(2 * 1024 * 1024)
        .build()
        .map(Some)
        .map_err(|e| format!("正規表現エラー: {e}"))
}

/// Compile filter query into optional regex.
pub fn compile_filter_regex(filter: &LogFilterSpec) -> Result<Option<Regex>, String> {
    compile_pattern_regex(&filter.query, filter.use_regex, filter.case_sensitive)
}

/// Compile exclude filter query into optional regex.
pub fn compile_exclude_regex(filter: &LogFilterSpec) -> Result<Option<Regex>, String> {
    compile_pattern_regex(&filter.exclude_query, filter.use_regex, filter.case_sensitive)
}

/// Find visible row indices matching a Find-in-View query without hiding non-matching rows.
pub fn find_matching_visible_rows(
    entries: &[ParsedLogEntry],
    visible_indices: &[usize],
    query: &str,
    use_regex: bool,
    case_sensitive: bool,
) -> Result<Vec<usize>, String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let compiled = compile_pattern_regex(trimmed, use_regex, case_sensitive)?;
    let cmp = if use_regex {
        String::new()
    } else if case_sensitive {
        trimmed.to_string()
    } else {
        trimmed.to_lowercase()
    };
    let mut hits = Vec::new();
    for (vrow, &raw_idx) in visible_indices.iter().enumerate() {
        if let Some(entry) = entries.get(raw_idx)
            && text_matches_query(entry, compiled.as_ref(), &cmp, case_sensitive)
        {
            hits.push(vrow);
        }
    }
    Ok(hits)
}

/// Run filter/search across an entry slice with cooperative generation cancellation every 4,096 lines.
pub fn execute_search(
    entries: &[ParsedLogEntry],
    filter: &LogFilterSpec,
    bookmarks: &HashSet<u64>,
    generation: u64,
    active_gen: &AtomicU64,
) -> SearchOutcome {
    let t0 = Instant::now();
    let compiled_regex = match compile_filter_regex(filter) {
        Ok(re) => re,
        Err(err) => {
            return SearchOutcome {
                generation,
                visible_indices: Vec::new(),
                elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
                regex_error: Some(err),
                cancelled: false,
            };
        }
    };
    let compiled_exclude = match compile_exclude_regex(filter) {
        Ok(re) => re,
        Err(err) => {
            return SearchOutcome {
                generation,
                visible_indices: Vec::new(),
                elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
                regex_error: Some(err),
                cancelled: false,
            };
        }
    };

    let query_cmp = if filter.use_regex {
        String::new()
    } else if filter.case_sensitive {
        filter.query.trim().to_string()
    } else {
        filter.query.trim().to_lowercase()
    };
    let exclude_cmp = if filter.use_regex {
        String::new()
    } else if filter.case_sensitive {
        filter.exclude_query.trim().to_string()
    } else {
        filter.exclude_query.trim().to_lowercase()
    };

    let mut visible = Vec::with_capacity(entries.len().min(4096));
    for (idx, entry) in entries.iter().enumerate() {
        if idx.is_multiple_of(4096) && active_gen.load(Ordering::Relaxed) != generation {
            return SearchOutcome {
                generation,
                visible_indices: Vec::new(),
                elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
                regex_error: None,
                cancelled: true,
            };
        }
        if entry_matches(
            entry,
            filter,
            compiled_regex.as_ref(),
            &query_cmp,
            compiled_exclude.as_ref(),
            &exclude_cmp,
            bookmarks,
        ) {
            visible.push(idx);
        }
    }

    SearchOutcome {
        generation,
        visible_indices: visible,
        elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
        regex_error: None,
        cancelled: false,
    }
}

/// Generate realistic mixed JSONL + plaintext telemetry logs (Japanese + English).
pub fn generate_synthetic_logs(count: usize, start_seq: u64) -> Vec<ParsedLogEntry> {
    let modules = ["wayland", "skia-gpu", "tokio-io", "auth-gw", "sqlite-wal", "ime-fcitx"];
    let messages_plain = [
        "Frame presented within 16.6ms budget (vsync=ok)",
        "Wayland 分数スケーリング 1.25x 適用完了",
        "Tokio worker pool queue drained in 0.42ms",
        "日本語 IME 変換確定イベントを正常処理 (preedit cleared)",
        "WAL checkpoint completed: 128 pages synced",
        "Slow query warning: scan exceeded 45ms threshold on table orders",
    ];

    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let seq = start_seq + i as u64;
        let level = match seq % 29 {
            0 => SeverityLevel::Error,
            1 | 7 | 17 => SeverityLevel::Warn,
            2 | 11 => SeverityLevel::Debug,
            _ => SeverityLevel::Info,
        };
        let sec = (seq / 50) % 60;
        let min = (seq / 3000) % 60;
        let ms = (seq * 19) % 1000;
        let ts = format!("14:{min:02}:{sec:02}.{ms:03}");
        let module = modules[(seq as usize) % modules.len()];

        // Mix 50% structured JSONL and 50% plaintext
        let raw = if seq.is_multiple_of(2) {
            let latency = 1.2 + ((seq % 97) as f64) * 0.75;
            let region = if seq.is_multiple_of(4) { "ap-northeast-1" } else { "eu-central-1" };
            let msg = match level {
                SeverityLevel::Error => format!("RPC タイムアウト発生: upstream={module} retry=3 [ev#{seq:06}]"),
                SeverityLevel::Warn => format!("高レイテンシ検知 latency_ms={latency:.1} module={module} [ev#{seq:06}]"),
                SeverityLevel::Debug => format!("Recycle virtual ListView delegate slot={} [ev#{seq:06}]", seq % 24),
                SeverityLevel::Info => format!("Request completed cleanly ({region}) [ev#{seq:06}]"),
            };
            format!(
                r#"{{"ts":"{ts}","level":"{}","module":"{module}","msg":"{msg}","latency_ms":{latency:.1},"region":"{region}","trace_id":"tr-{seq:08x}"}}"#,
                level.as_str()
            )
        } else {
            let base = messages_plain[(seq as usize) % messages_plain.len()];
            format!("{ts} [{}] {module}: {base} [ev#{seq:06}]", level.as_str())
        };

        out.push(parse_log_line(seq, &raw));
    }
    out
}

pub struct LogTabSession {
    pub id: String,
    pub title: String,
    pub file_path: Option<PathBuf>,
    pub detector: Option<FileChangeDetector>,
    pub entries: Arc<Vec<ParsedLogEntry>>,
    pub visible_indices: Vec<usize>,
    pub bookmarks: HashSet<u64>,
    pub filter: LogFilterSpec,
    pub selected_visible_row: Option<usize>,
    pub last_search_ms: f64,
    pub regex_error: Option<String>,
    pub warn_count: usize,
    pub error_count: usize,
}

impl LogTabSession {
    pub fn from_synthetic(id: impl Into<String>, title: impl Into<String>, count: usize) -> Self {
        let entries = generate_synthetic_logs(count, 1);
        let warn_count = entries.iter().filter(|e| e.level == SeverityLevel::Warn).count();
        let error_count = entries.iter().filter(|e| e.level == SeverityLevel::Error).count();
        let visible_indices: Vec<usize> = (0..entries.len()).collect();
        Self {
            id: id.into(),
            title: title.into(),
            file_path: None,
            detector: None,
            entries: Arc::new(entries),
            visible_indices,
            bookmarks: HashSet::new(),
            filter: LogFilterSpec::default(),
            selected_visible_row: (count > 0).then_some(0),
            last_search_ms: 0.0,
            regex_error: None,
            warn_count,
            error_count,
        }
    }

    pub fn from_file(id: impl Into<String>, path: PathBuf) -> Result<Self, String> {
        let file = File::open(&path)
            .map_err(|e| format!("ログファイルの読み込みに失敗しました: {e}"))?;
        let lines = read_lossy_lines(BufReader::new(file))?;
        let entries = parse_log_lines_multiline(lines, 1);
        let warn_count = entries.iter().filter(|e| e.level == SeverityLevel::Warn).count();
        let error_count = entries.iter().filter(|e| e.level == SeverityLevel::Error).count();
        let visible_indices: Vec<usize> = (0..entries.len()).collect();
        let initial_sel = if visible_indices.is_empty() { None } else { Some(0) };
        let title = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("log")
            .to_string();
        let detector = Some(FileChangeDetector::new(&path));
        Ok(Self {
            id: id.into(),
            title,
            file_path: Some(path),
            detector,
            entries: Arc::new(entries),
            visible_indices,
            bookmarks: HashSet::new(),
            filter: LogFilterSpec::default(),
            selected_visible_row: initial_sel,
            last_search_ms: 0.0,
            regex_error: None,
            warn_count,
            error_count,
        })
    }

    /// Incrementally append new entries and return `(old_visible_len, newly_added_visible_count)`.
    /// Enables calling `ModelNotify::row_added` instead of `reset()` to eliminate ListView flicker.
    pub fn append_entries(&mut self, new_entries: Vec<ParsedLogEntry>) -> (usize, usize) {
        if new_entries.is_empty() {
            return (self.visible_indices.len(), 0);
        }
        let regex_compile_res = compile_filter_regex(&self.filter);
        let exclude_compile_res = compile_exclude_regex(&self.filter);
        let regex_invalid = regex_compile_res.is_err() || exclude_compile_res.is_err();
        let compiled_regex = regex_compile_res.ok().flatten();
        let compiled_exclude = exclude_compile_res.ok().flatten();
        let query_cmp = if self.filter.use_regex {
            String::new()
        } else if self.filter.case_sensitive {
            self.filter.query.trim().to_string()
        } else {
            self.filter.query.trim().to_lowercase()
        };
        let exclude_cmp = if self.filter.use_regex {
            String::new()
        } else if self.filter.case_sensitive {
            self.filter.exclude_query.trim().to_string()
        } else {
            self.filter.exclude_query.trim().to_lowercase()
        };

        let entries_mut = Arc::make_mut(&mut self.entries);
        let old_vis_len = self.visible_indices.len();
        let mut added_vis = 0usize;

        for entry in new_entries {
            match entry.level {
                SeverityLevel::Warn => self.warn_count += 1,
                SeverityLevel::Error => self.error_count += 1,
                _ => {}
            }
            let raw_idx = entries_mut.len();
            let matches = if regex_invalid {
                false
            } else {
                entry_matches(
                    &entry,
                    &self.filter,
                    compiled_regex.as_ref(),
                    &query_cmp,
                    compiled_exclude.as_ref(),
                    &exclude_cmp,
                    &self.bookmarks,
                )
            };
            entries_mut.push(entry);
            if matches {
                self.visible_indices.push(raw_idx);
                added_vis += 1;
            }
        }
        (old_vis_len, added_vis)
    }

    /// Poll backing file (if any) for `tail -f` appends or log rotation.
    /// Returns `(old_visible_len, added_visible, rotated, raw_total, raw_warn, raw_err)`.
    pub fn poll_file_tail(&mut self) -> Result<(usize, usize, bool, usize, usize, usize), String> {
        let Some(path) = self.file_path.clone() else {
            return Ok((self.visible_indices.len(), 0, false, 0, 0, 0));
        };
        let Some(det) = self.detector.as_mut() else {
            return Ok((self.visible_indices.len(), 0, false, 0, 0, 0));
        };

        match det.poll() {
            FileChangeKind::Unchanged | FileChangeKind::Missing => {
                Ok((self.visible_indices.len(), 0, false, 0, 0, 0))
            }
            FileChangeKind::Appended { old_len, .. } => {
                let mut file = File::open(&path).map_err(|e| e.to_string())?;
                file.seek(SeekFrom::Start(old_len))
                    .map_err(|e| e.to_string())?;
                let next_seq = self.entries.last().map(|e| e.seq + 1).unwrap_or(1);
                let lines = read_lossy_lines(BufReader::new(file))?;
                let batch = parse_log_lines_multiline(lines, next_seq);
                let raw_total = batch.len();
                let raw_warn = batch.iter().filter(|e| e.level == SeverityLevel::Warn).count();
                let raw_err = batch.iter().filter(|e| e.level == SeverityLevel::Error).count();
                let (old_vis, added) = self.append_entries(batch);
                Ok((old_vis, added, false, raw_total, raw_warn, raw_err))
            }
            FileChangeKind::ModifiedOrRotated { .. } => {
                let reloaded = Self::from_file(self.id.clone(), path)?;
                self.entries = reloaded.entries;
                self.warn_count = reloaded.warn_count;
                self.error_count = reloaded.error_count;
                let dummy_gen = AtomicU64::new(1);
                let outcome = execute_search(
                    &self.entries,
                    &self.filter,
                    &self.bookmarks,
                    1,
                    &dummy_gen,
                );
                self.visible_indices = outcome.visible_indices;
                self.regex_error = outcome.regex_error;
                Ok((0, self.visible_indices.len(), true, 0, 0, 0))
            }
        }
    }

    /// Manually reload this file-backed tab from disk, refreshing `FileChangeDetector` and filters.
    pub fn reload_from_disk(&mut self) -> Result<usize, String> {
        let Some(path) = self.file_path.clone() else {
            return Err("This tab is not backed by a file on disk".into());
        };
        let reloaded = Self::from_file(self.id.clone(), path)?;
        let total = reloaded.entries.len();
        self.entries = reloaded.entries;
        self.detector = reloaded.detector;
        self.warn_count = reloaded.warn_count;
        self.error_count = reloaded.error_count;
        let dummy_gen = AtomicU64::new(1);
        let outcome = execute_search(
            &self.entries,
            &self.filter,
            &self.bookmarks,
            1,
            &dummy_gen,
        );
        self.visible_indices = outcome.visible_indices;
        self.regex_error = outcome.regex_error;
        self.selected_visible_row = self
            .selected_visible_row
            .filter(|&r| r < self.visible_indices.len());
        Ok(total)
    }

    pub fn toggle_bookmark_on_visible(&mut self, visible_row: usize) -> Option<bool> {
        let &raw_idx = self.visible_indices.get(visible_row)?;
        let seq = self.entries.get(raw_idx)?.seq;
        if self.bookmarks.contains(&seq) {
            self.bookmarks.remove(&seq);
            Some(false)
        } else {
            self.bookmarks.insert(seq);
            Some(true)
        }
    }

    /// Find next or previous visible row index that is bookmarked.
    pub fn find_adjacent_bookmark(&self, from_visible: Option<usize>, forward: bool) -> Option<usize> {
        if self.visible_indices.is_empty() || self.bookmarks.is_empty() {
            return None;
        }
        let len = self.visible_indices.len();
        let (start, range_start) = match from_visible {
            Some(v) => (v.min(len - 1), 1usize),
            None => (0usize, 0usize),
        };
        for step in range_start..=len {
            let idx = if forward {
                (start + step) % len
            } else {
                (start + len - (step % len)) % len
            };
            let raw_idx = self.visible_indices[idx];
            if self.bookmarks.contains(&self.entries[raw_idx].seq) {
                return Some(idx);
            }
        }
        None
    }

    pub fn export_filtered(&self, out_path: &Path, fmt: ExportFormat) -> Result<usize, String> {
        let mut file = File::create(out_path)
            .map_err(|e| format!("エクスポートファイルの作成に失敗しました: {e}"))?;
        if fmt == ExportFormat::Csv {
            writeln!(file, "seq,timestamp,level,module,message").map_err(|e| e.to_string())?;
        }
        for &raw_idx in &self.visible_indices {
            let e = &self.entries[raw_idx];
            match fmt {
                ExportFormat::Log => {
                    writeln!(file, "{}", e.raw).map_err(|err| err.to_string())?;
                }
                ExportFormat::Jsonl => {
                    let obj = serde_json::json!({
                        "seq": e.seq,
                        "timestamp": e.timestamp,
                        "level": e.level.as_str(),
                        "module": e.module,
                        "message": e.message,
                        "bookmarked": self.bookmarks.contains(&e.seq),
                    });
                    writeln!(file, "{obj}").map_err(|err| err.to_string())?;
                }
                ExportFormat::Csv => {
                    let esc = |s: &str| -> String {
                        let cleaned = s.replace(['\r', '\n'], " ").replace('"', "\"\"");
                        format!("\"{cleaned}\"")
                    };
                    writeln!(
                        file,
                        "{},{},{},{},{}",
                        e.seq,
                        esc(&e.timestamp),
                        esc(e.level.as_str()),
                        esc(&e.module),
                        esc(&e.message),
                    )
                    .map_err(|err| err.to_string())?;
                }
            }
        }
        file.flush().map_err(|e| e.to_string())?;
        Ok(self.visible_indices.len())
    }
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    fn temp_log_path(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "slintrust_logwb_{}_{nanos}_{tag}.log",
            std::process::id()
        ))
    }

    #[test]
    fn parses_jsonl_and_plaintext_logs() {
        let jsonl = r#"{"ts":"12:00:01.123","level":"ERROR","module":"auth-gw","msg":"認証失敗","user_id":42}"#;
        let parsed = parse_log_line(1, jsonl);
        assert_eq!(parsed.level, SeverityLevel::Error);
        assert_eq!(parsed.module, "auth-gw");
        assert_eq!(parsed.message, "認証失敗");
        assert!(parsed.json_fields.iter().any(|(k, v)| k == "user_id" && v == "42"));

        let plain = "12:00:02.456 [WARN] wayland: 分数スケーリング警告";
        let parsed2 = parse_log_line(2, plain);
        assert_eq!(parsed2.level, SeverityLevel::Warn);
        assert_eq!(parsed2.module, "wayland");
        assert!(parsed2.message.contains("分数スケーリング"));
    }

    #[test]
    fn regex_search_cancellation_and_invalid_regex() {
        let entries = generate_synthetic_logs(10_000, 1);
        let bookmarks = HashSet::new();
        let active_gen = AtomicU64::new(5);

        let filter = LogFilterSpec {
            level_mask: SeverityLevel::Error.bit(),
            query: "タイムアウト|timeout".into(),
            use_regex: true,
            ..Default::default()
        };
        let res = execute_search(&entries, &filter, &bookmarks, 5, &active_gen);
        assert!(!res.cancelled);
        assert!(res.regex_error.is_none());
        assert!(!res.visible_indices.is_empty());

        // Invalid regex returns non-fatal error
        let bad_filter = LogFilterSpec {
            query: "[unclosed".into(),
            use_regex: true,
            ..Default::default()
        };
        let bad_res = execute_search(&entries, &bad_filter, &bookmarks, 5, &active_gen);
        assert!(bad_res.regex_error.is_some());

        // Stale generation cancels immediately
        let cancelled = execute_search(&entries, &filter, &bookmarks, 4, &active_gen);
        assert!(cancelled.cancelled);
    }

    #[test]
    fn multiline_stacktrace_lossy_utf8_level_mask_exclude_and_find() {
        let path = temp_log_path("multiline_lossy");
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"12:00:01.000 [ERROR] worker: Panic occurred\n");
        bytes.extend_from_slice(b"    at worker::run (src/worker.rs:42)\n");
        bytes.extend_from_slice(b"Caused by: invalid byte \xff\xfe in payload\n");
        bytes.extend_from_slice(b"12:00:02.000 [WARN] worker: Retrying job\n");
        bytes.extend_from_slice(b"12:00:03.000 [INFO] health: HealthCheck OK\n");
        std::fs::write(&path, &bytes).unwrap();

        let tab = LogTabSession::from_file("ml", path.clone()).unwrap();
        assert_eq!(tab.entries.len(), 3, "stack trace lines must bundle into entry #1");
        assert_eq!(tab.entries[0].extra_lines.len(), 2);
        assert!(tab.entries[0].raw.contains("Caused by:"));

        // Multi-level mask (WARN | ERROR) + exclude "Retrying"
        let active_gen = AtomicU64::new(1);
        let filter = LogFilterSpec {
            level_mask: SeverityLevel::Warn.bit() | SeverityLevel::Error.bit(),
            exclude_query: "Retrying".into(),
            use_regex: false,
            ..Default::default()
        };
        let out = execute_search(&tab.entries, &filter, &HashSet::new(), 1, &active_gen);
        assert_eq!(out.visible_indices, vec![0]);

        // Case-sensitive Find-in-View
        let vis = vec![0, 1, 2];
        let cs_hits =
            find_matching_visible_rows(&tab.entries, &vis, "HealthCheck", false, true).unwrap();
        assert_eq!(cs_hits, vec![2]);
        let cs_miss =
            find_matching_visible_rows(&tab.entries, &vis, "healthcheck", false, true).unwrap();
        assert!(cs_miss.is_empty());

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn incremental_tail_append_bookmarks_and_export() {
        let path = temp_log_path("tail");
        std::fs::write(&path, "10:00:00.001 [INFO] app: boot\n").unwrap();

        let mut tab = LogTabSession::from_file("t1", path.clone()).unwrap();
        assert_eq!(tab.entries.len(), 1);

        // Append two lines externally
        {
            let mut f = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
            writeln!(f, "10:00:01.000 [ERROR] db: connection lost").unwrap();
            writeln!(f, "10:00:02.000 [INFO] db: recovered").unwrap();
        }
        let (old_vis, added, rotated, raw_total, raw_warn, raw_err) = tab.poll_file_tail().unwrap();
        assert!(!rotated);
        assert_eq!(old_vis, 1);
        assert_eq!(added, 2);
        assert_eq!((raw_total, raw_warn, raw_err), (2, 0, 1));
        assert_eq!(tab.entries.len(), 3);

        // Bookmark row 1 and navigate
        assert_eq!(tab.toggle_bookmark_on_visible(1), Some(true));
        assert_eq!(tab.find_adjacent_bookmark(Some(0), true), Some(1));

        // Export CSV
        let csv_path = temp_log_path("export");
        let count = tab.export_filtered(&csv_path, ExportFormat::Csv).unwrap();
        assert_eq!(count, 3);
        let csv_body = std::fs::read_to_string(&csv_path).unwrap();
        assert!(csv_body.contains("connection lost"));

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&csv_path);
    }

    #[test]
    fn time_range_filter_and_manual_reload_from_disk() {
        assert!(timestamp_in_range("10:05:12.000", "10:00", "10:10"));
        assert!(!timestamp_in_range("09:59:59.999", "10:00", "10:10"));
        assert!(timestamp_in_range("2026-12-03T10:05:12Z", "10:00", "10:10"));
        assert!(!timestamp_in_range("L000001", "10:00", ""));

        let path = temp_log_path("reload_time");
        std::fs::write(
            &path,
            "10:00:00.000 [INFO] app: early\n10:05:00.000 [WARN] app: middle\n10:15:00.000 [ERROR] app: late\n",
        )
        .unwrap();
        let mut tab = LogTabSession::from_file("rt1", path.clone()).unwrap();
        tab.filter.time_from = "10:02".into();
        tab.filter.time_to = "10:10".into();
        let search_gen = AtomicU64::new(1);
        let out = execute_search(&tab.entries, &tab.filter, &tab.bookmarks, 1, &search_gen);
        assert_eq!(out.visible_indices.len(), 1);
        assert_eq!(tab.entries[out.visible_indices[0]].message, "middle");

        // Overwrite file on disk and call reload_from_disk
        std::fs::write(&path, "10:06:00.000 [INFO] app: refreshed\n").unwrap();
        let reloaded_cnt = tab.reload_from_disk().unwrap();
        assert_eq!(reloaded_cnt, 1);
        assert_eq!(tab.visible_indices.len(), 1);
        assert_eq!(tab.entries[0].message, "refreshed");

        let _ = std::fs::remove_file(&path);
    }
}
