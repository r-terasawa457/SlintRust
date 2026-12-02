use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

pub const CONFIG_PATH_ENV: &str = "SLINTRUST_CONFIG_PATH";

/// Returns a sensible platform default monospace font family for code/SQL/log editors.
pub fn default_monospace_font_family() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "Consolas"
    }
    #[cfg(target_os = "macos")]
    {
        "Menlo"
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        "monospace"
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub fn to_index(self) -> i32 {
        match self {
            Self::System => 0,
            Self::Light => 1,
            Self::Dark => 2,
        }
    }

    pub fn from_index(idx: i32) -> Self {
        match idx {
            1 => Self::Light,
            2 => Self::Dark,
            _ => Self::System,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub theme: ThemeMode,
    pub auto_save_on_change: bool,
    pub max_recent_files: usize,
    pub recent_files: Vec<String>,
    pub last_notes: String,
    pub window_width: f32,
    pub window_height: f32,
    pub language: String,
    pub minimize_to_tray: bool,
    pub pane_widths: BTreeMap<String, f32>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            auto_save_on_change: true,
            max_recent_files: 5,
            recent_files: Vec::new(),
            last_notes: String::new(),
            window_width: 1060.0,
            window_height: 700.0,
            language: "ja".to_string(),
            minimize_to_tray: true,
            pane_widths: BTreeMap::new(),
        }
    }
}

impl AppSettings {
    pub fn record_recent_file(&mut self, path: &str) {
        let trimmed = path.trim();
        if trimmed.is_empty() {
            return;
        }
        self.recent_files.retain(|p| p != trimmed);
        self.recent_files.insert(0, trimmed.to_string());
        let limit = self.max_recent_files.max(1);
        self.recent_files.truncate(limit);
    }

    pub fn set_max_recent_files(&mut self, limit: usize) {
        let clamped = limit.clamp(1, 20);
        self.max_recent_files = clamped;
        self.recent_files.truncate(clamped);
    }

    pub fn set_window_size(&mut self, width: f32, height: f32) {
        if width.is_finite() && height.is_finite() && width > 100.0 && height > 100.0 {
            self.window_width = width.round().clamp(820.0, 3840.0);
            self.window_height = height.round().clamp(540.0, 2160.0);
        }
    }

    pub fn pane_width_or(&self, key: &str, default_px: f32, min_px: f32, max_px: f32) -> f32 {
        let lo = min_px.min(max_px);
        let hi = min_px.max(max_px);
        match self.pane_widths.get(key).copied() {
            Some(v) if v.is_finite() => v.round().clamp(lo, hi),
            _ => default_px.round().clamp(lo, hi),
        }
    }

    pub fn set_pane_width(&mut self, key: impl Into<String>, width_px: f32, min_px: f32, max_px: f32) {
        if width_px.is_finite() {
            let lo = min_px.min(max_px);
            let hi = min_px.max(max_px);
            self.pane_widths
                .insert(key.into(), width_px.round().clamp(lo, hi));
        }
    }
}

pub fn resolve_settings_path() -> PathBuf {
    resolve_app_settings_path("DesktopPatterns", "settings.toml")
}

pub fn resolve_app_settings_path(app_qualifier_name: &str, file_name: &str) -> PathBuf {
    if let Ok(override_path) = std::env::var(CONFIG_PATH_ENV)
        && !override_path.trim().is_empty()
    {
        return PathBuf::from(override_path);
    }

    if let Some(proj_dirs) = ProjectDirs::from("dev", "SlintRust", app_qualifier_name) {
        return proj_dirs.config_dir().join(file_name);
    }

    PathBuf::from(file_name)
}

pub fn load_settings(path: &Path) -> (AppSettings, Option<String>) {
    if !path.exists() {
        return (AppSettings::default(), None);
    }

    match fs::read_to_string(path) {
        Ok(raw) => match toml::from_str::<AppSettings>(&raw) {
            Ok(mut parsed) => {
                let limit = parsed.max_recent_files.clamp(1, 20);
                parsed.max_recent_files = limit;
                parsed.recent_files.truncate(limit);
                let (w, h) = (parsed.window_width, parsed.window_height);
                parsed.window_width = 1060.0;
                parsed.window_height = 700.0;
                parsed.set_window_size(w, h);
                (parsed, None)
            }
            Err(err) => (
                AppSettings::default(),
                Some(format!(
                    "設定ファイルの解析に失敗したため既定値にフォールバックしました: {err}"
                )),
            ),
        },
        Err(err) => (
            AppSettings::default(),
            Some(format!(
                "設定ファイルの読み込みに失敗したため既定値にフォールバックしました: {err}"
            )),
        ),
    }
}

pub fn save_settings_atomic(path: &Path, settings: &AppSettings) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|e| format!("設定ディレクトリの作成に失敗しました: {e}"))?;
    }

    let serialized = toml::to_string_pretty(settings)
        .map_err(|e| format!("設定の TOML シリアライズに失敗しました: {e}"))?;

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("settings.toml");
    let tmp_name = format!("{file_name}.tmp.{}", std::process::id());
    let tmp_path = path.with_file_name(tmp_name);

    {
        let mut file = fs::File::create(&tmp_path)
            .map_err(|e| format!("一時設定ファイルの作成に失敗しました: {e}"))?;
        file.write_all(serialized.as_bytes())
            .map_err(|e| format!("一時設定ファイルの書き込みに失敗しました: {e}"))?;
        file.flush()
            .map_err(|e| format!("一時設定ファイルのフラッシュに失敗しました: {e}"))?;
    }

    fs::rename(&tmp_path, path)
        .map_err(|e| format!("設定ファイルの原子的置換に失敗しました: {e}"))?;
    Ok(())
}
