use std::path::PathBuf;

use crate::document::{DocumentStats, LoadedDocument, analyze_text};
use crate::settings::{AppSettings, ThemeMode};

const MAX_LOG_ENTRIES: usize = 200;

#[derive(Debug, Clone, PartialEq)]
pub enum JobStatus {
    Idle,
    Running {
        step: u32,
        total: u32,
        progress: f32,
        label: String,
    },
    Completed {
        summary: String,
    },
    Cancelled,
    Failed(String),
}

impl JobStatus {
    pub fn is_running(&self) -> bool {
        matches!(self, Self::Running { .. })
    }

    pub fn progress_value(&self) -> f32 {
        match self {
            Self::Idle | Self::Cancelled | Self::Failed(_) => 0.0,
            Self::Running { progress, .. } => *progress,
            Self::Completed { .. } => 1.0,
        }
    }

    pub fn summary_text(&self) -> String {
        match self {
            Self::Idle => "待機中（Tokio 非同期タスク未実行）".to_string(),
            Self::Running {
                step, total, label, ..
            } => format!("実行中 [{step}/{total}]: {label}"),
            Self::Completed { summary } => format!("完了: {summary}"),
            Self::Cancelled => "キャンセルされました（即時中断）".to_string(),
            Self::Failed(err) => format!("エラー: {err}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    pub seq: u64,
    pub level: String,
    pub message: String,
}

#[derive(Debug, Clone)]
pub enum AppCommand {
    SetTheme(ThemeMode),
    SetAutoSave(bool),
    SetMaxRecent(usize),
    SaveWindowSize { width: f32, height: f32 },
    SaveSettingsNow,
    ResetSettings,
    UpdateEditorText(String),
    ClearRecentFiles,
    StartAsyncJob { total_steps: u32, step_delay_ms: u64 },
    StartDirectoryScan(PathBuf),
    CancelAsyncJob,
}

#[derive(Debug, Clone)]
pub enum AppEvent {
    StateUpdated,
    JobProgress {
        step: u32,
        total: u32,
        progress: f32,
        label: String,
    },
    JobFinished {
        summary: String,
    },
    JobCancelled,
    DocumentLoaded(LoadedDocument),
    DocumentSaved {
        path: PathBuf,
        stats: DocumentStats,
    },
    LogAdded(LogEntry),
    ErrorOccurred(String),
}

#[derive(Debug, Clone)]
pub struct AppState {
    pub settings: AppSettings,
    pub settings_path: PathBuf,
    pub current_file: Option<PathBuf>,
    pub editor_text: String,
    pub editor_stats: DocumentStats,
    pub dirty: bool,
    pub job_status: JobStatus,
    pub status_banner: String,
    pub logs: Vec<LogEntry>,
    next_log_seq: u64,
}

impl AppState {
    pub fn new(settings: AppSettings, settings_path: PathBuf) -> Self {
        let initial_text = if settings.last_notes.is_empty() {
            "Slint + Rust 実践デスクトップアプリパターン（Phase 3-2）\n\n- Tokio 非同期ランタイム統合 & 即時キャンセル\n- rfd による XDG Desktop Portal / Win32 ネイティブファイルダイアログ\n- serde + toml + directories による設定永続化（原子的保存）\n- マルチウィンドウ（設定・インスペクタ）の状態同期とクリーン終了".to_string()
        } else {
            settings.last_notes.clone()
        };
        let editor_stats = analyze_text(&initial_text);
        let mut state = Self {
            settings,
            settings_path,
            current_file: None,
            editor_text: initial_text,
            editor_stats,
            dirty: false,
            job_status: JobStatus::Idle,
            status_banner: "準備完了".to_string(),
            logs: Vec::new(),
            next_log_seq: 1,
        };
        state.push_log("INFO", "AppState を初期化しました");
        state
    }

    pub fn push_log(&mut self, level: &str, message: impl Into<String>) -> LogEntry {
        let entry = LogEntry {
            seq: self.next_log_seq,
            level: level.to_string(),
            message: message.into(),
        };
        self.next_log_seq += 1;
        self.logs.push(entry.clone());
        if self.logs.len() > MAX_LOG_ENTRIES {
            let excess = self.logs.len() - MAX_LOG_ENTRIES;
            self.logs.drain(0..excess);
        }
        entry
    }

    pub fn set_editor_text(&mut self, text: String) {
        self.editor_stats = analyze_text(&text);
        self.editor_text = text;
        self.dirty = true;
    }

    pub fn apply_document_loaded(&mut self, doc: LoadedDocument) {
        let path_str = doc.path.display().to_string();
        self.settings.record_recent_file(&path_str);
        self.current_file = Some(doc.path);
        self.editor_text = doc.content;
        self.editor_stats = doc.stats;
        self.dirty = false;
        self.status_banner = format!("読み込み完了: {path_str}");
        self.push_log("INFO", format!("ファイルを開きました: {path_str}"));
    }

    pub fn apply_document_saved(&mut self, path: PathBuf, stats: DocumentStats) {
        let path_str = path.display().to_string();
        self.settings.record_recent_file(&path_str);
        self.current_file = Some(path);
        self.editor_stats = stats;
        self.dirty = false;
        self.status_banner = format!("保存完了: {path_str}");
        self.push_log("INFO", format!("ファイルを保存しました: {path_str}"));
    }

    pub fn apply_event(&mut self, event: AppEvent) {
        match event {
            AppEvent::StateUpdated => {}
            AppEvent::JobProgress {
                step,
                total,
                progress,
                label,
            } => {
                self.job_status = JobStatus::Running {
                    step,
                    total,
                    progress,
                    label: label.clone(),
                };
                self.status_banner = format!("非同期タスク実行中 ({step}/{total}): {label}");
            }
            AppEvent::JobFinished { summary } => {
                self.job_status = JobStatus::Completed {
                    summary: summary.clone(),
                };
                self.status_banner = format!("非同期タスク完了: {summary}");
                self.push_log("INFO", format!("タスク完了: {summary}"));
            }
            AppEvent::JobCancelled => {
                self.job_status = JobStatus::Cancelled;
                self.status_banner = "非同期タスクを即時キャンセルしました".to_string();
                self.push_log("WARN", "非同期タスクがキャンセルされました");
            }
            AppEvent::DocumentLoaded(doc) => self.apply_document_loaded(doc),
            AppEvent::DocumentSaved { path, stats } => self.apply_document_saved(path, stats),
            AppEvent::LogAdded(entry) => {
                self.push_log(&entry.level, entry.message);
            }
            AppEvent::ErrorOccurred(msg) => {
                self.status_banner = format!("エラー: {msg}");
                self.push_log("ERROR", msg);
            }
        }
    }
}
