//! Controller and custom `LazyLogModel` (using `ModelNotify::row_added` for flicker-free
//! live tail appends) wiring `LogWorkbenchWindow` to `engine.rs`, `app-core`, `ui-kit`,
//! and `desktop-integration`.

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use app_core::settings::{
    AppSettings, ThemeMode, default_monospace_font_family, load_settings, save_settings_atomic,
};
use desktop_integration::clipboard::ClipboardBackend;
use desktop_integration::diagnostics::DiagnosticLogger;
use slint::{
    CloseRequestResponse, Color, ComponentHandle, Global, Image, LogicalSize, Model, ModelNotify,
    ModelRc, ModelTracker, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer, TimerMode, VecModel,
};
use ui_kit::command_registry::{CommandEntry, CommandRegistry};
use ui_kit::realtime_plot::{PlotSeriesConfig, RealtimePlotEngine};
use ui_kit::toast_manager::{ToastManager, ToastSeverity};

use crate::engine::{
    ALL_LEVELS_MASK, ExportFormat, LogTabSession, SeverityLevel, execute_search,
    find_matching_visible_rows, generate_synthetic_logs,
};
use crate::{
    CommandPaletteItem, InspectorFieldItem, LogRowView, LogWorkbenchWindow, PlotLegendItem,
    ShortcutRowItem, TabBarItem, ToastItemData, UiTokens,
};

thread_local! {
    static ACTIVE_LW_STATE: RefCell<Option<std::rc::Weak<RefCell<ControllerState>>>> = const { RefCell::new(None) };
}

pub const PLOT_WIDTH: u32 = 640;
pub const PLOT_HEIGHT: u32 = 104;

pub struct WorkbenchServices {
    pub settings_path: PathBuf,
    pub clipboard: Arc<dyn ClipboardBackend>,
    pub logger: DiagnosticLogger,
    pub tokio_handle: Option<tokio::runtime::Handle>,
    pub initial_sample_lines: usize,
    pub initial_file: Option<PathBuf>,
}

/// Custom `slint::Model` that lazily reads from the active `LogTabSession` without cloning
/// 100,000+ rows into a `VecModel`. Supports incremental `ModelNotify::row_added` for
/// flicker-free live tail appends!
pub struct LazyLogModel {
    tabs: Rc<RefCell<Vec<LogTabSession>>>,
    active_tab: Rc<RefCell<usize>>,
    find_hit_set: Rc<RefCell<HashSet<usize>>>,
    selection_range: Rc<RefCell<Option<(usize, usize)>>>,
    notify: ModelNotify,
}

impl LazyLogModel {
    fn new(
        tabs: Rc<RefCell<Vec<LogTabSession>>>,
        active_tab: Rc<RefCell<usize>>,
        find_hit_set: Rc<RefCell<HashSet<usize>>>,
        selection_range: Rc<RefCell<Option<(usize, usize)>>>,
    ) -> Self {
        Self {
            tabs,
            active_tab,
            find_hit_set,
            selection_range,
            notify: ModelNotify::default(),
        }
    }

    pub fn notify_reset(&self) {
        self.notify.reset();
    }

    pub fn notify_rows_added(&self, old_len: usize, count: usize) {
        if count > 0 {
            self.notify.row_added(old_len, count);
        }
    }

    pub fn notify_row_changed(&self, row: usize) {
        self.notify.row_changed(row);
    }
}

impl Model for LazyLogModel {
    type Data = LogRowView;

    fn row_count(&self) -> usize {
        let tabs = self.tabs.borrow();
        let idx = *self.active_tab.borrow();
        tabs.get(idx).map(|t| t.visible_indices.len()).unwrap_or(0)
    }

    fn row_data(&self, row: usize) -> Option<Self::Data> {
        let tabs = self.tabs.borrow();
        let idx = *self.active_tab.borrow();
        let tab = tabs.get(idx)?;
        let &raw_idx = tab.visible_indices.get(row)?;
        let entry = tab.entries.get(raw_idx)?;
        let in_range = self
            .selection_range
            .borrow()
            .is_some_and(|(lo, hi)| row >= lo && row <= hi);
        Some(LogRowView {
            seq: entry.seq as i32,
            timestamp: entry.timestamp.clone().into(),
            level: entry.level.as_str().into(),
            module: entry.module.clone().into(),
            message: entry.message.clone().into(),
            extra_lines_count: entry.extra_lines.len() as i32,
            find_matched: self.find_hit_set.borrow().contains(&row),
            bookmarked: tab.bookmarks.contains(&entry.seq),
            selected: tab.selected_visible_row == Some(row),
            in_range,
        })
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct ControllerState {
    settings: AppSettings,
    settings_path: PathBuf,
    tabs: Rc<RefCell<Vec<LogTabSession>>>,
    active_tab: Rc<RefCell<usize>>,
    log_model: Rc<LazyLogModel>,
    tab_bar_model: Rc<VecModel<TabBarItem>>,
    recent_files_model: Rc<VecModel<SharedString>>,
    inspector_fields_model: Rc<VecModel<InspectorFieldItem>>,
    command_model: Rc<VecModel<CommandPaletteItem>>,
    shortcut_model: Rc<VecModel<ShortcutRowItem>>,
    legend_model: Rc<VecModel<PlotLegendItem>>,
    toast_model: Rc<VecModel<ToastItemData>>,
    toasts: ToastManager,
    toast_timer: Timer,
    force_close: bool,
    commands: CommandRegistry,
    command_ids: Vec<String>,
    plot: RealtimePlotEngine,
    plot_paused: bool,
    hover_ratio: Option<f32>,
    live_tail_active: bool,
    auto_follow: bool,
    find_mode: bool,
    find_query: String,
    find_hits: Vec<usize>,
    find_hit_set: Rc<RefCell<HashSet<usize>>>,
    find_cursor: usize,
    selection_anchor: Option<usize>,
    selection_range: Rc<RefCell<Option<(usize, usize)>>>,
    inspector_tab: i32,
    search_gen: Arc<AtomicU64>,
    clipboard: Arc<dyn ClipboardBackend>,
    logger: DiagnosticLogger,
    tokio_handle: Option<tokio::runtime::Handle>,
    next_tab_seq: usize,
    tick_counter: u64,
}

pub struct WorkbenchController {
    state: Rc<RefCell<ControllerState>>,
}

impl WorkbenchController {
    pub fn attach(ui: &LogWorkbenchWindow, services: WorkbenchServices) -> Self {
        let (mut settings, _) = load_settings(&services.settings_path);

        let mut init_err: Option<String> = None;
        let initial_tabs = if let Some(path) = services.initial_file {
            let path_str = path.display().to_string();
            match LogTabSession::from_file("cli-file-1", path) {
                Ok(session) => {
                    settings.record_recent_file(&path_str);
                    let _ = save_settings_atomic(&services.settings_path, &settings);
                    vec![session]
                }
                Err(err) => {
                    init_err = Some(err);
                    vec![
                        LogTabSession::from_synthetic(
                            "telemetry-main",
                            "telemetry-100k.jsonl",
                            services.initial_sample_lines,
                        ),
                        LogTabSession::from_synthetic("incident-stream", "incident-sample.log", 2_000),
                    ]
                }
            }
        } else {
            vec![
                LogTabSession::from_synthetic(
                    "telemetry-main",
                    "telemetry-100k.jsonl",
                    services.initial_sample_lines,
                ),
                LogTabSession::from_synthetic("incident-stream", "incident-sample.log", 2_000),
            ]
        };

        let tabs = Rc::new(RefCell::new(initial_tabs));
        let active_tab = Rc::new(RefCell::new(0usize));
        let find_hit_set = Rc::new(RefCell::new(HashSet::new()));
        let selection_range = Rc::new(RefCell::new(None));
        let log_model = Rc::new(LazyLogModel::new(
            tabs.clone(),
            active_tab.clone(),
            find_hit_set.clone(),
            selection_range.clone(),
        ));
        let tab_bar_model = Rc::new(VecModel::default());
        let recent_files_model = Rc::new(VecModel::default());
        let inspector_fields_model = Rc::new(VecModel::default());
        let command_model = Rc::new(VecModel::default());
        let shortcut_model = Rc::new(VecModel::default());
        let legend_model = Rc::new(VecModel::default());
        let toast_model = Rc::new(VecModel::default());

        UiTokens::get(ui).set_font_mono(default_monospace_font_family().into());
        ui.set_right_pane_width(settings.pane_width_or("right", 360.0, 240.0, 640.0));
        ui.set_plot_fps_text("Idle".into());

        ui.set_log_rows(ModelRc::from(log_model.clone()));
        ui.set_tabs(ModelRc::from(tab_bar_model.clone()));
        ui.set_recent_files(ModelRc::from(recent_files_model.clone()));
        ui.set_inspector_fields(ModelRc::from(inspector_fields_model.clone()));
        ui.set_command_results(ModelRc::from(command_model.clone()));
        ui.set_shortcut_items(ModelRc::from(shortcut_model.clone()));
        ui.set_plot_legend(ModelRc::from(legend_model.clone()));
        ui.set_active_toasts(ModelRc::from(toast_model.clone()));

        let plot = RealtimePlotEngine::new(
            vec![
                PlotSeriesConfig::new("Total/s", "", [59, 130, 246, 255]),
                PlotSeriesConfig::new("WARN/s", "", [245, 158, 11, 255]),
                PlotSeriesConfig::new("ERROR/s", "", [239, 68, 68, 255]),
            ],
            120,
        );

        let commands = build_command_registry();
        sync_shortcut_items(&commands, &shortcut_model);
        let mut logger = services.logger;
        logger.record("INFO", "boot", "LogWorkbenchController initialized");

        let initial_lang = settings.language.clone();
        let initial_theme = settings.theme;

        let state = Rc::new(RefCell::new(ControllerState {
            settings,
            settings_path: services.settings_path,
            tabs,
            active_tab,
            log_model,
            tab_bar_model,
            recent_files_model,
            inspector_fields_model,
            command_model,
            shortcut_model,
            legend_model,
            toast_model,
            toasts: ToastManager::new(),
            toast_timer: Timer::default(),
            force_close: false,
            commands,
            command_ids: Vec::new(),
            plot,
            plot_paused: false,
            hover_ratio: None,
            live_tail_active: false,
            auto_follow: true,
            find_mode: false,
            find_query: String::new(),
            find_hits: Vec::new(),
            find_hit_set,
            find_cursor: 0,
            selection_anchor: None,
            selection_range,
            inspector_tab: 0,
            search_gen: Arc::new(AtomicU64::new(0)),
            clipboard: services.clipboard,
            logger,
            tokio_handle: services.tokio_handle,
            next_tab_seq: 3,
            tick_counter: 0,
        }));

        ACTIVE_LW_STATE.with(|c| {
            *c.borrow_mut() = Some(Rc::downgrade(&state));
        });

        apply_language(ui, &state, &initial_lang, false);
        apply_theme(ui, &state, initial_theme, false);
        sync_recent_files(&state);
        sync_tabs_ui(ui, &state);
        sync_active_tab_metrics(ui, &state);
        sync_inspector(ui, &state);
        render_plot(ui, &state);
        refresh_command_results(&state, "");
        if let Some(err) = init_err {
            let mut st = state.borrow_mut();
            push_toast(&mut st, ToastSeverity::Error, "Open CLI File Failed", err);
        }

        wire_callbacks(ui, &state);
        Self { state }
    }

    pub fn restore_window_size(&self, ui: &LogWorkbenchWindow) {
        let st = self.state.borrow();
        ui.window()
            .set_size(LogicalSize::new(st.settings.window_width, st.settings.window_height));
    }

    pub fn has_unsaved_changes(&self) -> bool {
        let st = self.state.borrow();
        let has_bookmarks = st.tabs.borrow().iter().any(|t| !t.bookmarks.is_empty());
        st.live_tail_active || has_bookmarks
    }

    pub fn request_close(&self, ui: &LogWorkbenchWindow) -> CloseRequestResponse {
        let should_prompt = !self.state.borrow().force_close && self.has_unsaved_changes();
        if should_prompt {
            ui.set_close_confirm_open(true);
            ui.invoke_focus_close_confirm();
            CloseRequestResponse::KeepWindowShown
        } else {
            persist_layout_settings(ui, &self.state);
            CloseRequestResponse::HideWindow
        }
    }

    pub fn is_live_tail_active(&self) -> bool {
        self.state.borrow().live_tail_active
    }

    /// Periodic tick (live tail polling / synthetic stream + ingestion rate graph update).
    /// When `live_tail_active` is false, does NOT synthesize fake sine-wave telemetry.
    pub fn step_live_tick(&self, ui: &LogWorkbenchWindow) {
        let (should_scroll, did_update) = {
            let mut st = self.state.borrow_mut();
            let live = st.live_tail_active;
            if !live {
                return;
            }
            st.tick_counter += 1;
            let mut added_total = 0usize;
            let mut added_warn = 0usize;
            let mut added_err = 0usize;
            let mut auto_scroll = false;

            let idx = *st.active_tab.borrow();
            let mut tabs = st.tabs.borrow_mut();
            if let Some(tab) = tabs.get_mut(idx) {
                if tab.file_path.is_some() {
                    if let Ok((old_vis, added, rotated, raw_total, raw_warn, raw_err)) =
                        tab.poll_file_tail()
                    {
                        added_total = raw_total;
                        added_warn = raw_warn;
                        added_err = raw_err;
                        if rotated {
                            st.log_model.notify_reset();
                        } else if added > 0 {
                            st.log_model.notify_rows_added(old_vis, added);
                            auto_scroll = st.auto_follow;
                        }
                    }
                } else {
                    let start_seq = tab.entries.last().map(|e| e.seq + 1).unwrap_or(1);
                    let batch = generate_synthetic_logs(24, start_seq);
                    added_total = batch.len();
                    added_warn = batch.iter().filter(|e| e.level == SeverityLevel::Warn).count();
                    added_err = batch.iter().filter(|e| e.level == SeverityLevel::Error).count();
                    let (old_vis, added_vis) = tab.append_entries(batch);
                    if added_vis > 0 {
                        // Wall 1 solution: incremental row_added instead of full reset!
                        st.log_model.notify_rows_added(old_vis, added_vis);
                        auto_scroll = st.auto_follow;
                    }
                }
            }
            drop(tabs);

            if !st.plot_paused {
                let total_rate = (added_total * 4) as f32;
                let warn_rate = (added_warn * 4) as f32;
                let err_rate = (added_err * 4) as f32;
                st.plot.push_frame(&[total_rate, warn_rate, err_rate]);
            }
            (auto_scroll, true)
        };

        if did_update {
            sync_active_tab_metrics(ui, &self.state);
            render_plot(ui, &self.state);
            if should_scroll {
                ui.invoke_scroll_to_bottom();
            }
        }
    }

    pub fn set_theme_direct(&self, ui: &LogWorkbenchWindow, mode: ThemeMode) {
        apply_theme(ui, &self.state, mode, false);
        render_plot(ui, &self.state);
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn open_file_path(&self, ui: &LogWorkbenchWindow, path: PathBuf) -> Result<(), String> {
        let mut st = self.state.borrow_mut();
        let path_str = path.display().to_string();
        let id = format!("file-{}", st.next_tab_seq);
        st.next_tab_seq += 1;
        let session = LogTabSession::from_file(id, path)?;
        st.settings.record_recent_file(&path_str);
        let _ = save_settings_atomic(&st.settings_path, &st.settings);
        let new_idx = {
            let mut tabs = st.tabs.borrow_mut();
            tabs.push(session);
            tabs.len() - 1
        };
        *st.active_tab.borrow_mut() = new_idx;
        st.selection_anchor = None;
        *st.selection_range.borrow_mut() = None;
        st.log_model.notify_reset();
        drop(st);

        ui.set_selected_range_count(0);
        sync_recent_files(&self.state);
        sync_tabs_ui(ui, &self.state);
        sync_filter_controls_from_tab(ui, &self.state);
        sync_active_tab_metrics(ui, &self.state);
        sync_inspector(ui, &self.state);
        recompute_find_hits(ui, &self.state, false);
        Ok(())
    }
}

fn build_command_registry() -> CommandRegistry {
    let mut reg = CommandRegistry::new();
    for entry in [
        CommandEntry::new(
            "toggle-tail",
            "ライブ監視 (tail -f) を切替 / Toggle Live Tail",
            "Stream",
            "Ctrl+L",
            ["tail", "live", "stream", "監視"],
            "Start or pause incremental log tailing",
        ),
        CommandEntry::new(
            "filter-errors",
            "ERROR ログのみ表示 / Filter Errors Only",
            "Filter",
            "",
            ["error", "エラー", "filter"],
            "Show only ERROR severity lines",
        ),
        CommandEntry::new(
            "clear-filters",
            "フィルタをリセット / Clear All Filters",
            "Filter",
            "",
            ["clear", "reset", "クリア"],
            "Reset level, query, and bookmark filters",
        ),
        CommandEntry::new(
            "append-batch",
            "250 行のライブバッチを追記 / Append +250 Lines",
            "Stream",
            "",
            ["append", "batch", "追記"],
            "Incrementally append 250 mixed JSONL/text lines via row_added",
        ),
        CommandEntry::new(
            "toggle-theme",
            "テーマを切替 / Cycle Theme (System/Light/Dark)",
            "View",
            "",
            ["theme", "dark", "light", "テーマ"],
            "Switch color scheme",
        ),
        CommandEntry::new(
            "switch-lang",
            "言語を切替 / Switch Language (JA/EN)",
            "View",
            "",
            ["lang", "i18n", "言語", "japanese", "english"],
            "Toggle Japanese and English UI",
        ),
        CommandEntry::new(
            "open-about",
            "ライセンス・AboutSlint を表示 / Show About & License",
            "Help",
            "",
            ["about", "license", "slint", "ライセンス"],
            "Display MIT license and Slint Royalty-Free attribution",
        ),
    ] {
        reg.register(entry);
    }
    reg
}

fn wire_callbacks(ui: &LogWorkbenchWindow, state: &Rc<RefCell<ControllerState>>) {
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_switch_language(move |lang| {
            let Some(ui) = ui_weak.upgrade() else { return };
            apply_language(&ui, &state, lang.as_str(), true);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_set_theme(move |mode| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let parsed = match mode.as_str() {
                "light" => ThemeMode::Light,
                "dark" => ThemeMode::Dark,
                _ => ThemeMode::System,
            };
            apply_theme(&ui, &state, parsed, true);
            render_plot(&ui, &state);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_tab_selected(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let st = state.borrow();
                let len = st.tabs.borrow().len();
                if (idx as usize) < len {
                    st.search_gen.fetch_add(1, Ordering::SeqCst);
                    *st.active_tab.borrow_mut() = idx as usize;
                    st.log_model.notify_reset();
                }
            }
            ui.set_search_in_progress(false);
            sync_tabs_ui(&ui, &state);
            sync_filter_controls_from_tab(&ui, &state);
            sync_active_tab_metrics(&ui, &state);
            sync_inspector(&ui, &state);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_tab_closed(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let st = state.borrow();
                let mut tabs = st.tabs.borrow_mut();
                if tabs.len() > 1 && (idx as usize) < tabs.len() {
                    st.search_gen.fetch_add(1, Ordering::SeqCst);
                    let closed = idx as usize;
                    tabs.remove(closed);
                    let mut active = st.active_tab.borrow_mut();
                    if closed < *active {
                        *active -= 1;
                    } else if *active >= tabs.len() {
                        *active = tabs.len() - 1;
                    }
                    drop(tabs);
                    st.log_model.notify_reset();
                }
            }
            ui.set_search_in_progress(false);
            sync_tabs_ui(&ui, &state);
            sync_filter_controls_from_tab(&ui, &state);
            sync_active_tab_metrics(&ui, &state);
            sync_inspector(&ui, &state);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_add_sample_tab(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let mut st = state.borrow_mut();
                let seq = st.next_tab_seq;
                st.next_tab_seq += 1;
                let mut tabs = st.tabs.borrow_mut();
                tabs.push(LogTabSession::from_synthetic(
                    format!("sample-{seq}"),
                    format!("stream-{seq}.jsonl"),
                    5_000,
                ));
                *st.active_tab.borrow_mut() = tabs.len() - 1;
                drop(tabs);
                st.log_model.notify_reset();
            }
            sync_tabs_ui(&ui, &state);
            sync_filter_controls_from_tab(&ui, &state);
            sync_active_tab_metrics(&ui, &state);
            sync_inspector(&ui, &state);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_open_file_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let Some(handle) = state.borrow().tokio_handle.clone() else {
                return;
            };
            let parent = ui.window().window_handle();
            let dialog = rfd::AsyncFileDialog::new()
                .set_title("Open Log / JSONL File")
                .set_parent(&parent)
                .add_filter("Logs / JSONL", &["log", "jsonl", "txt", "json"]);
            let ui_weak2 = ui_weak.clone();
            handle.spawn(async move {
                if let Some(file) = dialog.pick_file().await {
                    let path = file.path().to_path_buf();
                    let _ = slint::invoke_from_event_loop(move || {
                        let Some(ui) = ui_weak2.upgrade() else { return };
                        let Some(st_rc) = ACTIVE_LW_STATE
                            .with(|c| c.borrow().as_ref().and_then(|w| w.upgrade()))
                        else {
                            return;
                        };
                        open_log_file_path(&ui, &st_rc, path);
                    });
                }
            });
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_export_filtered_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let Some(handle) = state.borrow().tokio_handle.clone() else {
                return;
            };
            let parent = ui.window().window_handle();
            let dialog = rfd::AsyncFileDialog::new()
                .set_title("Export Filtered Logs")
                .set_parent(&parent)
                .set_file_name("filtered-logs.jsonl")
                .add_filter("JSONL", &["jsonl"])
                .add_filter("CSV", &["csv"])
                .add_filter("Log", &["log", "txt"]);
            let ui_weak2 = ui_weak.clone();
            handle.spawn(async move {
                if let Some(file) = dialog.save_file().await {
                    let path = file.path().to_path_buf();
                    let _ = slint::invoke_from_event_loop(move || {
                        let Some(ui) = ui_weak2.upgrade() else { return };
                        let Some(st_rc) = ACTIVE_LW_STATE
                            .with(|c| c.borrow().as_ref().and_then(|w| w.upgrade()))
                        else {
                            return;
                        };
                        export_filtered_path(&ui, &st_rc, &path);
                    });
                }
            });
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_level_selected(move |lvl| {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let st = state.borrow();
                let idx = *st.active_tab.borrow();
                if let Some(tab) = st.tabs.borrow_mut().get_mut(idx) {
                    tab.filter.level_mask = match lvl.as_str() {
                        "DEBUG" => SeverityLevel::Debug.bit(),
                        "INFO" => SeverityLevel::Info.bit(),
                        "WARN" => SeverityLevel::Warn.bit(),
                        "ERROR" => SeverityLevel::Error.bit(),
                        _ => ALL_LEVELS_MASK,
                    };
                }
            }
            sync_filter_controls_from_tab(&ui, &state);
            trigger_search(&ui, &state, false);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_toggle_level(move |lvl| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let bit = match lvl.as_str() {
                "DEBUG" => SeverityLevel::Debug.bit(),
                "INFO" => SeverityLevel::Info.bit(),
                "WARN" => SeverityLevel::Warn.bit(),
                "ERROR" => SeverityLevel::Error.bit(),
                _ => ALL_LEVELS_MASK,
            };
            {
                let st = state.borrow();
                let idx = *st.active_tab.borrow();
                if let Some(tab) = st.tabs.borrow_mut().get_mut(idx) {
                    let toggled = tab.filter.level_mask ^ bit;
                    tab.filter.level_mask = if toggled == 0 { ALL_LEVELS_MASK } else { toggled };
                }
            }
            sync_filter_controls_from_tab(&ui, &state);
            trigger_search(&ui, &state, false);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_search_query_changed(move |query| {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let st = state.borrow();
                let idx = *st.active_tab.borrow();
                if let Some(tab) = st.tabs.borrow_mut().get_mut(idx) {
                    tab.filter.query = query.to_string();
                }
            }
            trigger_search(&ui, &state, true);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_exclude_query_changed(move |query| {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let st = state.borrow();
                let idx = *st.active_tab.borrow();
                if let Some(tab) = st.tabs.borrow_mut().get_mut(idx) {
                    tab.filter.exclude_query = query.to_string();
                }
            }
            trigger_search(&ui, &state, true);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_toggle_regex(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let next = {
                let st = state.borrow();
                let idx = *st.active_tab.borrow();
                let mut tabs = st.tabs.borrow_mut();
                if let Some(tab) = tabs.get_mut(idx) {
                    tab.filter.use_regex = !tab.filter.use_regex;
                    tab.filter.use_regex
                } else {
                    true
                }
            };
            ui.set_regex_enabled(next);
            trigger_search(&ui, &state, false);
            recompute_find_hits(&ui, &state, false);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_toggle_case_sensitive(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let next = {
                let st = state.borrow();
                let idx = *st.active_tab.borrow();
                let mut tabs = st.tabs.borrow_mut();
                if let Some(tab) = tabs.get_mut(idx) {
                    tab.filter.case_sensitive = !tab.filter.case_sensitive;
                    tab.filter.case_sensitive
                } else {
                    false
                }
            };
            ui.set_case_sensitive(next);
            trigger_search(&ui, &state, false);
            recompute_find_hits(&ui, &state, false);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_clear_module_filter(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let st = state.borrow();
                let idx = *st.active_tab.borrow();
                if let Some(tab) = st.tabs.borrow_mut().get_mut(idx) {
                    tab.filter.module_filter = None;
                }
            }
            ui.set_active_module_filter("".into());
            trigger_search(&ui, &state, false);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_toggle_find_mode(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let next = {
                let mut st = state.borrow_mut();
                st.find_mode = !st.find_mode;
                st.find_mode
            };
            ui.set_find_mode(next);
            recompute_find_hits(&ui, &state, false);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_find_query_changed(move |q| {
            let Some(ui) = ui_weak.upgrade() else { return };
            state.borrow_mut().find_query = q.to_string();
            recompute_find_hits(&ui, &state, true);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_find_step(move |forward| {
            let Some(ui) = ui_weak.upgrade() else { return };
            step_find_cursor(&ui, &state, forward);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_filter_by_field(move |key, val, include| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let key_s = key.as_str();
            let val_s = val.as_str();
            {
                let st = state.borrow();
                let idx = *st.active_tab.borrow();
                if let Some(tab) = st.tabs.borrow_mut().get_mut(idx) {
                    if include && (key_s == "module" || key_s == "service" || key_s == "target") {
                        tab.filter.module_filter = Some(val_s.to_string());
                    } else if include {
                        tab.filter.query = val_s.to_string();
                    } else {
                        tab.filter.exclude_query = val_s.to_string();
                    }
                }
            }
            sync_filter_controls_from_tab(&ui, &state);
            trigger_search(&ui, &state, false);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_inspector_tab_selected(move |tab_idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            state.borrow_mut().inspector_tab = tab_idx;
            ui.set_inspector_tab(tab_idx);
            sync_inspector(&ui, &state);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_log_scrolled_up(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            if st.live_tail_active && st.auto_follow {
                st.auto_follow = false;
                ui.set_auto_follow(false);
                ui.set_tail_follow_paused(true);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_resume_auto_follow(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            state.borrow_mut().auto_follow = true;
            ui.set_auto_follow(true);
            ui.set_tail_follow_paused(false);
            ui.invoke_scroll_to_bottom();
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_toggle_bookmarks_only(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let next = {
                let st = state.borrow();
                let idx = *st.active_tab.borrow();
                let mut tabs = st.tabs.borrow_mut();
                if let Some(tab) = tabs.get_mut(idx) {
                    tab.filter.bookmarks_only = !tab.filter.bookmarks_only;
                    tab.filter.bookmarks_only
                } else {
                    false
                }
            };
            ui.set_bookmarks_only(next);
            trigger_search(&ui, &state, false);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_toggle_live_tail(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let (next, auto_follow, paused) = {
                let mut st = state.borrow_mut();
                st.live_tail_active = !st.live_tail_active;
                (st.live_tail_active, st.auto_follow, st.plot_paused)
            };
            ui.set_live_tail_active(next);
            ui.set_tail_follow_paused(next && !auto_follow);
            ui.set_plot_fps_text(
                if !next {
                    "Idle"
                } else if paused {
                    "Paused"
                } else {
                    "Live"
                }
                .into(),
            );
            ui.set_status_text(if next { "Live tail started" } else { "Live tail paused" }.into());
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_toggle_auto_follow(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let (next, live) = {
                let mut st = state.borrow_mut();
                st.auto_follow = !st.auto_follow;
                (st.auto_follow, st.live_tail_active)
            };
            ui.set_auto_follow(next);
            ui.set_tail_follow_paused(live && !next);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_append_live_batch_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            append_batch_inner(&ui, &state, 250);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_jump_bookmark(move |forward| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let jumped = {
                let st = state.borrow();
                let idx = *st.active_tab.borrow();
                let mut tabs = st.tabs.borrow_mut();
                if let Some(tab) = tabs.get_mut(idx) {
                    if let Some(next_row) = tab.find_adjacent_bookmark(tab.selected_visible_row, forward) {
                        let prev = tab.selected_visible_row;
                        tab.selected_visible_row = Some(next_row);
                        drop(tabs);
                        if let Some(p) = prev {
                            st.log_model.notify_row_changed(p);
                        }
                        st.log_model.notify_row_changed(next_row);
                        Some(next_row)
                    } else {
                        None
                    }
                } else {
                    None
                }
            };
            if let Some(r) = jumped {
                ui.invoke_scroll_to_row(r as i32);
                sync_inspector(&ui, &state);
                ui.set_status_text(format!("Jumped to bookmark row #{r}").into());
            } else {
                ui.set_status_text("No bookmarks in current filter".into());
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_row_selected(move |vis_row| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let r = vis_row.max(0) as usize;
            {
                let mut st = state.borrow_mut();
                let had_range = st.selection_range.borrow().is_some();
                st.selection_anchor = Some(r);
                *st.selection_range.borrow_mut() = Some((r, r));
                let idx = *st.active_tab.borrow();
                let mut tabs = st.tabs.borrow_mut();
                if let Some(tab) = tabs.get_mut(idx) {
                    let prev = tab.selected_visible_row;
                    tab.selected_visible_row = Some(r);
                    drop(tabs);
                    if had_range {
                        st.log_model.notify_reset();
                    } else {
                        if let Some(p) = prev {
                            st.log_model.notify_row_changed(p);
                        }
                        st.log_model.notify_row_changed(r);
                    }
                }
            }
            ui.set_selected_range_count(1);
            sync_inspector(&ui, &state);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_row_range_selected(move |vis_row| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let r = vis_row.max(0) as usize;
            let range_len = {
                let mut st = state.borrow_mut();
                let idx = *st.active_tab.borrow();
                let anchor = st.selection_anchor.unwrap_or_else(|| {
                    st.tabs
                        .borrow()
                        .get(idx)
                        .and_then(|t| t.selected_visible_row)
                        .unwrap_or(r)
                });
                let (lo, hi) = (anchor.min(r), anchor.max(r));
                st.selection_anchor = Some(anchor);
                *st.selection_range.borrow_mut() = Some((lo, hi));
                if let Some(tab) = st.tabs.borrow_mut().get_mut(idx) {
                    tab.selected_visible_row = Some(r);
                }
                st.log_model.notify_reset();
                hi - lo + 1
            };
            ui.set_selected_range_count(range_len as i32);
            ui.set_status_text(format!("Selected {range_len} rows (Ctrl+C to copy)").into());
            sync_inspector(&ui, &state);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_navigate_row(move |delta| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let target = {
                let mut st = state.borrow_mut();
                let idx = *st.active_tab.borrow();
                let (len, cur) = {
                    let tabs = st.tabs.borrow();
                    let Some(tab) = tabs.get(idx) else { return };
                    (tab.visible_indices.len(), tab.selected_visible_row)
                };
                if len == 0 {
                    return;
                }
                let next = match cur {
                    None => 0,
                    Some(c) => {
                        if delta <= -999_000 {
                            0
                        } else if delta >= 999_000 {
                            len - 1
                        } else {
                            (c as isize + delta as isize).clamp(0, (len - 1) as isize) as usize
                        }
                    }
                };
                st.selection_anchor = Some(next);
                *st.selection_range.borrow_mut() = Some((next, next));
                next
            };
            ui.set_selected_range_count(1);
            select_and_scroll_row(&ui, &state, target);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_copy_selected_rows_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            copy_selected_rows_to_clipboard(&ui, &state);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_toggle_selected_bookmark_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let sel = {
                let st = state.borrow();
                let idx = *st.active_tab.borrow();
                st.tabs.borrow().get(idx).and_then(|t| t.selected_visible_row)
            };
            if let Some(vis_row) = sel {
                ui.invoke_row_bookmark_toggled(vis_row as i32);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_time_range_changed(move |from, to| {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let mut st = state.borrow_mut();
                st.selection_anchor = None;
                *st.selection_range.borrow_mut() = None;
                let idx = *st.active_tab.borrow();
                if let Some(tab) = st.tabs.borrow_mut().get_mut(idx) {
                    tab.filter.time_from = from.to_string();
                    tab.filter.time_to = to.to_string();
                }
            }
            ui.set_selected_range_count(0);
            trigger_search(&ui, &state, false);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_reload_tab_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let res = {
                let mut st = state.borrow_mut();
                st.selection_anchor = None;
                *st.selection_range.borrow_mut() = None;
                let idx = *st.active_tab.borrow();
                let mut tabs = st.tabs.borrow_mut();
                tabs.get_mut(idx)
                    .map(|t| t.reload_from_disk())
                    .unwrap_or_else(|| Err("No active tab".into()))
            };
            match res {
                Ok(n) => {
                    state.borrow().log_model.notify_reset();
                    ui.set_selected_range_count(0);
                    sync_active_tab_metrics(&ui, &state);
                    sync_inspector(&ui, &state);
                    recompute_find_hits(&ui, &state, false);
                    let mut st = state.borrow_mut();
                    push_toast(
                        &mut st,
                        ToastSeverity::Success,
                        "Reloaded",
                        format!("Reloaded {n} log entries from disk"),
                    );
                    ui.set_status_text(format!("Reloaded {n} entries from disk").into());
                }
                Err(err) => {
                    let mut st = state.borrow_mut();
                    push_toast(&mut st, ToastSeverity::Info, "Reload", err);
                }
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_open_recent_file(move |path_str| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let path = PathBuf::from(path_str.as_str());
            if !path.exists() {
                let mut st = state.borrow_mut();
                push_toast(
                    &mut st,
                    ToastSeverity::Warning,
                    "File Not Found",
                    format!("Recent log file no longer exists: {}", path.display()),
                );
                return;
            }
            open_log_file_path(&ui, &state, path);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_row_context_action(move |vis_row, action| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let r = vis_row.max(0) as usize;
            match action.as_str() {
                "copy-line" => {
                    let raw_opt = {
                        let st = state.borrow();
                        let idx = *st.active_tab.borrow();
                        st.tabs.borrow().get(idx).and_then(|t| {
                            t.visible_indices
                                .get(r)
                                .and_then(|&raw_idx| t.entries.get(raw_idx))
                                .map(|e| e.raw.clone())
                        })
                    };
                    if let Some(raw) = raw_opt {
                        let mut st = state.borrow_mut();
                        let _ = st.clipboard.set_text(&raw);
                        push_toast(&mut st, ToastSeverity::Success, "Copied", "Copied log line");
                    }
                }
                "copy-range" => {
                    let has_multi = state
                        .borrow()
                        .selection_range
                        .borrow()
                        .is_some_and(|(lo, hi)| hi > lo);
                    if !has_multi {
                        ui.invoke_row_selected(vis_row);
                    }
                    copy_selected_rows_to_clipboard(&ui, &state);
                }
                "toggle-bookmark" => {
                    ui.invoke_row_bookmark_toggled(vis_row);
                }
                "filter-module" => {
                    let module_opt = {
                        let st = state.borrow();
                        let idx = *st.active_tab.borrow();
                        st.tabs.borrow().get(idx).and_then(|t| {
                            t.visible_indices
                                .get(r)
                                .and_then(|&raw_idx| t.entries.get(raw_idx))
                                .map(|e| e.module.clone())
                        })
                    };
                    if let Some(m) = module_opt {
                        ui.invoke_filter_by_field("module".into(), m.into(), true);
                    }
                }
                "exclude-module" => {
                    let module_opt = {
                        let st = state.borrow();
                        let idx = *st.active_tab.borrow();
                        st.tabs.borrow().get(idx).and_then(|t| {
                            t.visible_indices
                                .get(r)
                                .and_then(|&raw_idx| t.entries.get(raw_idx))
                                .map(|e| e.module.clone())
                        })
                    };
                    if let Some(m) = module_opt {
                        ui.invoke_filter_by_field("module".into(), m.into(), false);
                    }
                }
                _ => {}
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_row_bookmark_toggled(move |vis_row| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let bookmarks_only = {
                let st = state.borrow();
                let idx = *st.active_tab.borrow();
                let mut tabs = st.tabs.borrow_mut();
                if let Some(tab) = tabs.get_mut(idx) {
                    let _ = tab.toggle_bookmark_on_visible(vis_row as usize);
                    let bm_only = tab.filter.bookmarks_only;
                    drop(tabs);
                    st.log_model.notify_row_changed(vis_row as usize);
                    bm_only
                } else {
                    false
                }
            };
            if bookmarks_only {
                trigger_search(&ui, &state, false);
            } else {
                sync_active_tab_metrics(&ui, &state);
                sync_inspector(&ui, &state);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_copy_raw_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let raw = ui.get_inspector_raw().to_string();
            if raw.is_empty() {
                return;
            }
            let mut st = state.borrow_mut();
            match st.clipboard.set_text(&raw) {
                Ok(()) => {
                    push_toast(&mut st, ToastSeverity::Success, "Copied Raw", "Log line copied to clipboard");
                    ui.set_status_text("Copied raw log line".into());
                }
                Err(e) => push_toast(&mut st, ToastSeverity::Error, "Clipboard Error", e.to_string()),
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_copy_json_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            let idx = *st.active_tab.borrow();
            let payload = {
                let tabs = st.tabs.borrow();
                tabs.get(idx).and_then(|t| {
                    let vis = t.selected_visible_row?;
                    let &raw_idx = t.visible_indices.get(vis)?;
                    let e = t.entries.get(raw_idx)?;
                    Some(serde_json::to_string_pretty(&serde_json::json!({
                        "seq": e.seq,
                        "timestamp": e.timestamp,
                        "level": e.level.as_str(),
                        "module": e.module,
                        "message": e.message,
                        "fields": e.json_fields,
                    })).unwrap_or_else(|_| e.raw.clone()))
                })
            };
            if let Some(json_text) = payload {
                match st.clipboard.set_text(&json_text) {
                    Ok(()) => {
                        push_toast(&mut st, ToastSeverity::Success, "Copied JSON", "Pretty JSON copied");
                        ui.set_status_text("Copied structured JSON".into());
                    }
                    Err(e) => push_toast(&mut st, ToastSeverity::Error, "Clipboard Error", e.to_string()),
                }
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_toggle_inspector(move || {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_show_inspector(!ui.get_show_inspector());
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_toggle_plot(move || {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_show_plot(!ui.get_show_plot());
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_toggle_plot_pause(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            st.plot_paused = !st.plot_paused;
            ui.set_plot_paused(st.plot_paused);
            ui.set_plot_fps_text(if st.plot_paused { "Paused" } else { "Live" }.into());
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_reset_plot(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let mut st = state.borrow_mut();
                st.plot.clear();
                st.hover_ratio = None;
            }
            ui.set_plot_hover_readout("".into());
            render_plot(&ui, &state);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_plot_hover_changed(move |ratio| {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let mut st = state.borrow_mut();
                st.hover_ratio = if ratio >= 0.0 { Some(ratio) } else { None };
            }
            render_plot(&ui, &state);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_open_command_palette(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            ui.set_command_query("".into());
            ui.set_command_selected_index(0);
            refresh_command_results(&state, "");
            ui.set_command_palette_open(true);
            ui.invoke_focus_command_palette();
        });
    }
    {
        let state = state.clone();
        ui.on_command_query_changed(move |q| {
            refresh_command_results(&state, q.as_str());
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_execute_command(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let cmd_id = state.borrow().command_ids.get(idx as usize).cloned();
            ui.set_command_palette_open(false);
            if let Some(id) = cmd_id {
                state.borrow_mut().commands.record_used(&id);
                match id.as_str() {
                    "toggle-tail" => ui.invoke_toggle_live_tail(),
                    "filter-errors" => ui.invoke_level_selected("ERROR".into()),
                    "clear-filters" => {
                        {
                            let st = state.borrow();
                            let t_idx = *st.active_tab.borrow();
                            if let Some(tab) = st.tabs.borrow_mut().get_mut(t_idx) {
                                tab.filter = Default::default();
                            }
                        }
                        sync_filter_controls_from_tab(&ui, &state);
                        trigger_search(&ui, &state, false);
                    }
                    "append-batch" => append_batch_inner(&ui, &state, 250),
                    "toggle-theme" => {
                        let next = match ui.get_theme_label().as_str() {
                            "System" => "light",
                            "Light" => "dark",
                            _ => "system",
                        };
                        ui.invoke_set_theme(next.into());
                    }
                    "switch-lang" => {
                        let next = if ui.get_current_language().as_str() == "ja" { "en" } else { "ja" };
                        ui.invoke_switch_language(next.into());
                    }
                    "open-about" => ui.set_about_open(true),
                    _ => {}
                }
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_open_shortcuts(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let st = state.borrow();
                sync_shortcut_items(&st.commands, &st.shortcut_model);
            }
            ui.set_command_palette_open(false);
            ui.set_about_open(false);
            ui.set_shortcut_overlay_open(true);
            ui.invoke_focus_shortcut_overlay();
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_dismiss_overlays(move || {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_command_palette_open(false);
                ui.set_shortcut_overlay_open(false);
                ui.set_close_confirm_open(false);
                ui.set_about_open(false);
                ui.invoke_focus_root();
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_close_confirm_discard(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            ui.set_close_confirm_open(false);
            state.borrow_mut().force_close = true;
            persist_layout_settings(&ui, &state);
            let _ = ui.hide();
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_close_confirm_cancel(move || {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_close_confirm_open(false);
                ui.invoke_focus_root();
            }
        });
    }
    {
        let state = state.clone();
        ui.on_pane_layout_changed(move |key, width_px| {
            let mut st = state.borrow_mut();
            st.settings
                .set_pane_width(key.as_str(), width_px, 240.0, 640.0);
            let _ = save_settings_atomic(&st.settings_path, &st.settings);
        });
    }
    {
        let state = state.clone();
        ui.on_toast_dismissed(move |id| {
            let mut st = state.borrow_mut();
            st.toasts.dismiss_active(id as u64);
            sync_toasts(&st);
            if !st.toasts.has_active() {
                st.toast_timer.stop();
            }
        });
    }
    {
        let state = state.clone();
        ui.on_toast_action_clicked(move |id, _| {
            let mut st = state.borrow_mut();
            st.toasts.dismiss_active(id as u64);
            sync_toasts(&st);
            if !st.toasts.has_active() {
                st.toast_timer.stop();
            }
        });
    }
    {
        let state = state.clone();
        ui.on_toast_hover_changed(move |paused| {
            state.borrow_mut().toasts.set_paused(paused);
        });
    }
}

fn sync_shortcut_items(commands: &CommandRegistry, model: &Rc<VecModel<ShortcutRowItem>>) {
    let mut rows = Vec::new();
    for (cat, entries) in commands.grouped_shortcuts() {
        for e in entries {
            rows.push(ShortcutRowItem {
                category: cat.clone().into(),
                title: e.title.into(),
                shortcut: e.shortcut.into(),
            });
        }
    }
    model.set_vec(rows);
}

fn persist_layout_settings(ui: &LogWorkbenchWindow, state: &Rc<RefCell<ControllerState>>) {
    let sf = ui.window().scale_factor().max(0.5);
    let phys = ui.window().size();
    let mut st = state.borrow_mut();
    st.settings
        .set_window_size(phys.width as f32 / sf, phys.height as f32 / sf);
    st.settings
        .set_pane_width("right", ui.get_right_pane_width(), 240.0, 640.0);
    let _ = save_settings_atomic(&st.settings_path, &st.settings);
}

fn open_log_file_path(
    ui: &LogWorkbenchWindow,
    state: &Rc<RefCell<ControllerState>>,
    path: PathBuf,
) {
    let (tokio_opt, id) = {
        let mut st = state.borrow_mut();
        let id = format!("file-{}", st.next_tab_seq);
        st.next_tab_seq += 1;
        (st.tokio_handle.clone(), id)
    };
    if let Some(handle) = tokio_opt {
        let ui_weak = ui.as_weak();
        let path_str = path.display().to_string();
        ui.set_status_text(format!("Loading {}...", path.display()).into());
        handle.spawn(async move {
            let res = tokio::task::spawn_blocking(move || LogTabSession::from_file(id, path))
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = ui_weak.upgrade() else { return };
                let Some(st_rc) =
                    ACTIVE_LW_STATE.with(|c| c.borrow().as_ref().and_then(|w| w.upgrade()))
                else {
                    return;
                };
                finish_open_log_file(&ui, &st_rc, &path_str, res);
            });
        });
    } else {
        let path_str = path.display().to_string();
        let res = LogTabSession::from_file(id, path);
        finish_open_log_file(ui, state, &path_str, res);
    }
}

fn finish_open_log_file(
    ui: &LogWorkbenchWindow,
    state: &Rc<RefCell<ControllerState>>,
    path_str: &str,
    res: Result<LogTabSession, String>,
) {
    let mut st = state.borrow_mut();
    match res {
        Ok(session) => {
            st.settings.record_recent_file(path_str);
            let _ = save_settings_atomic(&st.settings_path, &st.settings);
            let mut tabs = st.tabs.borrow_mut();
            tabs.push(session);
            *st.active_tab.borrow_mut() = tabs.len() - 1;
            drop(tabs);
            st.selection_anchor = None;
            *st.selection_range.borrow_mut() = None;
            st.log_model.notify_reset();
            drop(st);
            ui.set_selected_range_count(0);
            sync_recent_files(state);
            sync_tabs_ui(ui, state);
            sync_filter_controls_from_tab(ui, state);
            sync_active_tab_metrics(ui, state);
            sync_inspector(ui, state);
            recompute_find_hits(ui, state, false);
        }
        Err(err) => {
            push_toast(&mut st, ToastSeverity::Error, "Open Failed", err);
        }
    }
}

fn export_filtered_path(
    ui: &LogWorkbenchWindow,
    state: &Rc<RefCell<ControllerState>>,
    path: &Path,
) {
    let fmt = match path.extension().and_then(|e| e.to_str()) {
        Some("csv") => ExportFormat::Csv,
        Some("log") | Some("txt") => ExportFormat::Log,
        _ => ExportFormat::Jsonl,
    };
    let mut st = state.borrow_mut();
    let idx = *st.active_tab.borrow();
    let res = st
        .tabs
        .borrow()
        .get(idx)
        .map(|t| t.export_filtered(path, fmt));
    match res {
        Some(Ok(n)) => {
            let msg = format!("Exported {n} rows -> {}", path.display());
            push_toast(&mut st, ToastSeverity::Success, "Export Complete", msg.clone());
            ui.set_status_text(msg.into());
        }
        Some(Err(err)) => {
            push_toast(&mut st, ToastSeverity::Error, "Export Error", err);
        }
        None => {}
    }
}

fn append_batch_inner(
    ui: &LogWorkbenchWindow,
    state: &Rc<RefCell<ControllerState>>,
    count: usize,
) {
    let auto_scroll = {
        let st = state.borrow();
        let idx = *st.active_tab.borrow();
        let mut tabs = st.tabs.borrow_mut();
        if let Some(tab) = tabs.get_mut(idx) {
            let start_seq = tab.entries.last().map(|e| e.seq + 1).unwrap_or(1);
            let batch = generate_synthetic_logs(count, start_seq);
            let (old_vis, added_vis) = tab.append_entries(batch);
            drop(tabs);
            if added_vis > 0 {
                st.log_model.notify_rows_added(old_vis, added_vis);
            }
            st.auto_follow && added_vis > 0
        } else {
            false
        }
    };
    sync_active_tab_metrics(ui, state);
    if auto_scroll {
        ui.invoke_scroll_to_bottom();
    }
}

/// Wall 2 solution: When Tokio handle is present (live GUI), debounce + offload regex search
/// to `spawn_blocking` with atomic generation cancellation. When absent (deterministic headless
/// UI tests), execute synchronously so tests observe immediate state transitions.
fn trigger_search(
    ui: &LogWorkbenchWindow,
    state: &Rc<RefCell<ControllerState>>,
    debounce: bool,
) {
    let (tokio_opt, gen_arc, generation, tab_id, entries, filter, bookmarks) = {
        let st = state.borrow();
        let generation = st.search_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let tab_idx = *st.active_tab.borrow();
        let tabs = st.tabs.borrow();
        let Some(tab) = tabs.get(tab_idx) else {
            return;
        };
        (
            st.tokio_handle.clone(),
            st.search_gen.clone(),
            generation,
            tab.id.clone(),
            tab.entries.clone(),
            tab.filter.clone(),
            tab.bookmarks.clone(),
        )
    };

    if let Some(handle) = tokio_opt {
        ui.set_search_in_progress(true);
        let ui_weak = ui.as_weak();
        handle.spawn(async move {
            if debounce {
                tokio::time::sleep(Duration::from_millis(90)).await;
                if gen_arc.load(Ordering::Relaxed) != generation {
                    return;
                }
            }
            let gen_for_worker = gen_arc.clone();
            let outcome = tokio::task::spawn_blocking(move || {
                execute_search(&entries, &filter, &bookmarks, generation, &gen_for_worker)
            })
            .await;

            if let Ok(outcome) = outcome {
                if outcome.cancelled || gen_arc.load(Ordering::Relaxed) != generation {
                    return;
                }
                let _ = slint::invoke_from_event_loop(move || {
                    PENDING_SEARCH.with(|cell| {
                        *cell.borrow_mut() = Some((tab_id, outcome));
                    });
                    if let Some(ui) = ui_weak.upgrade() {
                        apply_pending_search(&ui);
                    }
                });
            }
        });
    } else {
        let outcome = execute_search(&entries, &filter, &bookmarks, generation, &gen_arc);
        apply_search_outcome(ui, state, &tab_id, outcome);
    }
}

thread_local! {
    static PENDING_SEARCH: RefCell<Option<(String, crate::engine::SearchOutcome)>> = const { RefCell::new(None) };
    static ACTIVE_CONTROLLER_STATE: RefCell<Option<std::rc::Weak<RefCell<ControllerState>>>> = const { RefCell::new(None) };
}

fn apply_pending_search(ui: &LogWorkbenchWindow) {
    let pending = PENDING_SEARCH.with(|c| c.borrow_mut().take());
    let Some((tab_id, outcome)) = pending else {
        return;
    };
    let state_opt = ACTIVE_CONTROLLER_STATE.with(|c| c.borrow().as_ref().and_then(|w| w.upgrade()));
    if let Some(state) = state_opt {
        apply_search_outcome(ui, &state, &tab_id, outcome);
    }
}

fn apply_search_outcome(
    ui: &LogWorkbenchWindow,
    state: &Rc<RefCell<ControllerState>>,
    tab_id: &str,
    outcome: crate::engine::SearchOutcome,
) {
    ui.set_search_in_progress(false);
    {
        let mut st = state.borrow_mut();
        if st.search_gen.load(Ordering::SeqCst) != outcome.generation {
            return;
        }
        let current_tab = *st.active_tab.borrow();
        let active_matches = st
            .tabs
            .borrow()
            .get(current_tab)
            .is_some_and(|t| t.id == tab_id);
        if !active_matches {
            return;
        }
        st.logger.record(
            "INFO",
            "search",
            &format!(
                "gen={} hits={} elapsed_ms={:.2}",
                outcome.generation,
                outcome.visible_indices.len(),
                outcome.elapsed_ms
            ),
        );
        let mut tabs = st.tabs.borrow_mut();
        if let Some(tab) = tabs.get_mut(current_tab) {
            tab.last_search_ms = outcome.elapsed_ms;
            tab.regex_error = outcome.regex_error.clone();
            // Keep last valid visible rows when regex syntax is temporarily invalid while typing!
            if outcome.regex_error.is_none() {
                tab.visible_indices = outcome.visible_indices;
                tab.selected_visible_row = if tab.visible_indices.is_empty() {
                    None
                } else {
                    Some(0)
                };
                drop(tabs);
                st.log_model.notify_reset();
            }
        }
    }
    sync_active_tab_metrics(ui, state);
    sync_inspector(ui, state);
    recompute_find_hits(ui, state, false);
}

fn recompute_find_hits(
    ui: &LogWorkbenchWindow,
    state: &Rc<RefCell<ControllerState>>,
    jump_to_first: bool,
) {
    let (hits, err_opt) = {
        let st = state.borrow();
        if !st.find_mode || st.find_query.trim().is_empty() {
            (Vec::new(), None)
        } else {
            let idx = *st.active_tab.borrow();
            let tabs = st.tabs.borrow();
            if let Some(tab) = tabs.get(idx) {
                match find_matching_visible_rows(
                    &tab.entries,
                    &tab.visible_indices,
                    &st.find_query,
                    tab.filter.use_regex,
                    tab.filter.case_sensitive,
                ) {
                    Ok(h) => (h, None),
                    Err(e) => (Vec::new(), Some(e)),
                }
            } else {
                (Vec::new(), None)
            }
        }
    };

    if let Some(err) = err_opt {
        ui.set_regex_error(err.into());
        ui.set_find_match_text("0 / 0".into());
        return;
    }

    let first_target = {
        let mut st = state.borrow_mut();
        st.find_hits = hits;
        {
            let mut set = st.find_hit_set.borrow_mut();
            set.clear();
            for &r in &st.find_hits {
                set.insert(r);
            }
        }
        st.find_cursor = 0;
        let first = if jump_to_first {
            st.find_hits.first().copied()
        } else {
            None
        };
        let label = if st.find_hits.is_empty() {
            "0 / 0".to_string()
        } else {
            format!("1 / {}", st.find_hits.len())
        };
        ui.set_find_match_text(label.into());
        st.log_model.notify_reset();
        first
    };

    if let Some(row) = first_target {
        select_and_scroll_row(ui, state, row);
    }
}

fn step_find_cursor(
    ui: &LogWorkbenchWindow,
    state: &Rc<RefCell<ControllerState>>,
    forward: bool,
) {
    let target = {
        let mut st = state.borrow_mut();
        if st.find_hits.is_empty() {
            ui.set_find_match_text("0 / 0".into());
            None
        } else {
            let len = st.find_hits.len();
            st.find_cursor = if forward {
                (st.find_cursor + 1) % len
            } else {
                (st.find_cursor + len - 1) % len
            };
            ui.set_find_match_text(format!("{} / {}", st.find_cursor + 1, len).into());
            Some(st.find_hits[st.find_cursor])
        }
    };
    if let Some(row) = target {
        select_and_scroll_row(ui, state, row);
    }
}

fn select_and_scroll_row(
    ui: &LogWorkbenchWindow,
    state: &Rc<RefCell<ControllerState>>,
    vis_row: usize,
) {
    {
        let st = state.borrow();
        let idx = *st.active_tab.borrow();
        let mut tabs = st.tabs.borrow_mut();
        if let Some(tab) = tabs.get_mut(idx) {
            let prev = tab.selected_visible_row;
            tab.selected_visible_row = Some(vis_row);
            drop(tabs);
            if let Some(p) = prev {
                st.log_model.notify_row_changed(p);
            }
            st.log_model.notify_row_changed(vis_row);
        }
    }
    ui.invoke_scroll_to_row(vis_row as i32);
    sync_inspector(ui, state);
}

fn sync_tabs_ui(ui: &LogWorkbenchWindow, state: &Rc<RefCell<ControllerState>>) {
    let st = state.borrow();
    let active = *st.active_tab.borrow();
    let items: Vec<TabBarItem> = st
        .tabs
        .borrow()
        .iter()
        .enumerate()
        .map(|(i, t)| TabBarItem {
            id: t.id.clone().into(),
            title: t.title.clone().into(),
            closable: i != 0,
            pinned: i == 0,
            dirty: false,
        })
        .collect();
    let is_file = st
        .tabs
        .borrow()
        .get(active)
        .is_some_and(|t| t.file_path.is_some());
    st.tab_bar_model.set_vec(items);
    ui.set_active_tab_index(active as i32);
    ui.set_active_tab_is_file(is_file);
    // Keep thread-local weak handle registered for async search delivery
    ACTIVE_CONTROLLER_STATE.with(|c| {
        *c.borrow_mut() = Some(Rc::downgrade(state));
    });
}

fn sync_recent_files(state: &Rc<RefCell<ControllerState>>) {
    let st = state.borrow();
    let items: Vec<SharedString> = st
        .settings
        .recent_files
        .iter()
        .map(SharedString::from)
        .collect();
    st.recent_files_model.set_vec(items);
}

fn copy_selected_rows_to_clipboard(
    ui: &LogWorkbenchWindow,
    state: &Rc<RefCell<ControllerState>>,
) {
    let (lines, count) = {
        let st = state.borrow();
        let idx = *st.active_tab.borrow();
        let tabs = st.tabs.borrow();
        let Some(tab) = tabs.get(idx) else { return };
        let range = st.selection_range.borrow().or_else(|| {
            tab.selected_visible_row.map(|r| (r, r))
        });
        let Some((lo, hi)) = range else { return };
        let mut out = Vec::new();
        for vis in lo..=hi {
            if let Some(&raw_idx) = tab.visible_indices.get(vis)
                && let Some(e) = tab.entries.get(raw_idx)
            {
                if e.extra_lines.is_empty() {
                    out.push(e.raw.clone());
                } else {
                    out.push(format!("{}\n{}", e.raw, e.extra_lines.join("\n")));
                }
            }
        }
        let c = out.len();
        (out.join("\n"), c)
    };
    if count == 0 {
        return;
    }
    let mut st = state.borrow_mut();
    match st.clipboard.set_text(&lines) {
        Ok(()) => {
            push_toast(
                &mut st,
                ToastSeverity::Success,
                "Copied Logs",
                format!("Copied {count} lines to clipboard"),
            );
            ui.set_status_text(format!("Copied {count} log lines").into());
        }
        Err(e) => push_toast(&mut st, ToastSeverity::Error, "Clipboard Error", e.to_string()),
    }
}

fn sync_filter_controls_from_tab(ui: &LogWorkbenchWindow, state: &Rc<RefCell<ControllerState>>) {
    let st = state.borrow();
    let idx = *st.active_tab.borrow();
    if let Some(tab) = st.tabs.borrow().get(idx) {
        let mask = tab.filter.level_mask;
        ui.set_level_debug((mask & SeverityLevel::Debug.bit()) != 0);
        ui.set_level_info((mask & SeverityLevel::Info.bit()) != 0);
        ui.set_level_warn((mask & SeverityLevel::Warn.bit()) != 0);
        ui.set_level_error((mask & SeverityLevel::Error.bit()) != 0);
        let active_label = if mask == ALL_LEVELS_MASK {
            "ALL"
        } else if mask == SeverityLevel::Debug.bit() {
            "DEBUG"
        } else if mask == SeverityLevel::Info.bit() {
            "INFO"
        } else if mask == SeverityLevel::Warn.bit() {
            "WARN"
        } else if mask == SeverityLevel::Error.bit() {
            "ERROR"
        } else {
            "MULTI"
        };
        ui.set_active_level(active_label.into());
        ui.set_search_query(tab.filter.query.clone().into());
        ui.set_exclude_query(tab.filter.exclude_query.clone().into());
        ui.set_time_from(tab.filter.time_from.clone().into());
        ui.set_time_to(tab.filter.time_to.clone().into());
        ui.set_regex_enabled(tab.filter.use_regex);
        ui.set_case_sensitive(tab.filter.case_sensitive);
        ui.set_active_module_filter(
            tab.filter
                .module_filter
                .clone()
                .unwrap_or_default()
                .into(),
        );
        ui.set_bookmarks_only(tab.filter.bookmarks_only);
    }
}

fn sync_active_tab_metrics(ui: &LogWorkbenchWindow, state: &Rc<RefCell<ControllerState>>) {
    let st = state.borrow();
    let idx = *st.active_tab.borrow();
    if let Some(tab) = st.tabs.borrow().get(idx) {
        ui.set_summary_text(
            format!("{} / {} 行", tab.visible_indices.len(), tab.entries.len()).into(),
        );
        ui.set_kpi_total_text(tab.entries.len().to_string().into());
        ui.set_kpi_warn_text(tab.warn_count.to_string().into());
        ui.set_kpi_error_text(tab.error_count.to_string().into());
        ui.set_kpi_bookmark_text(tab.bookmarks.len().to_string().into());
        ui.set_kpi_search_ms(format!("{:.2} ms", tab.last_search_ms).into());
        ui.set_regex_error(tab.regex_error.clone().unwrap_or_default().into());
    }
}

fn sync_inspector(ui: &LogWorkbenchWindow, state: &Rc<RefCell<ControllerState>>) {
    let st = state.borrow();
    let idx = *st.active_tab.borrow();
    let tabs = st.tabs.borrow();
    let Some(tab) = tabs.get(idx) else {
        return;
    };
    if let Some(vis_row) = tab.selected_visible_row
        && let Some(&raw_idx) = tab.visible_indices.get(vis_row)
        && let Some(entry) = tab.entries.get(raw_idx)
    {
        ui.set_inspector_header(
            format!("#{} {} [{}]", entry.seq, entry.timestamp, entry.level.as_str()).into(),
        );
        ui.set_inspector_raw(entry.raw.clone().into());
        ui.set_inspector_extra_count(entry.extra_lines.len() as i32);
        let display_text = match st.inspector_tab {
            1 => {
                let trimmed = entry.raw.trim();
                serde_json::from_str::<serde_json::Value>(trimmed)
                    .ok()
                    .and_then(|v| serde_json::to_string_pretty(&v).ok())
                    .unwrap_or_else(|| {
                        serde_json::to_string_pretty(&serde_json::json!({
                            "seq": entry.seq,
                            "timestamp": entry.timestamp,
                            "level": entry.level.as_str(),
                            "module": entry.module,
                            "message": entry.message,
                            "extra_lines": entry.extra_lines,
                        }))
                        .unwrap_or_else(|_| entry.raw.clone())
                    })
            }
            2 => {
                if entry.extra_lines.is_empty() {
                    "(スタックトレース / 継続行なし)".to_string()
                } else {
                    format!("{}\n{}", entry.message, entry.extra_lines.join("\n"))
                }
            }
            _ => entry.raw.clone(),
        };
        ui.set_inspector_display_text(display_text.into());
        ui.set_inspector_bookmarked(tab.bookmarks.contains(&entry.seq));
        let fields: Vec<InspectorFieldItem> = entry
            .json_fields
            .iter()
            .map(|(k, v)| InspectorFieldItem {
                key: k.clone().into(),
                val: v.clone().into(),
            })
            .collect();
        st.inspector_fields_model.set_vec(fields);
    } else {
        ui.set_inspector_header("No line selected".into());
        ui.set_inspector_raw("".into());
        ui.set_inspector_display_text("".into());
        ui.set_inspector_extra_count(0);
        ui.set_inspector_bookmarked(false);
        st.inspector_fields_model.set_vec(Vec::new());
    }
}

fn render_plot(ui: &LogWorkbenchWindow, state: &Rc<RefCell<ControllerState>>) {
    let dark_mode = ui.get_effective_dark_mode();
    let (rgba, legend_rows, hover_text) = {
        let st = state.borrow();
        let rgba = st
            .plot
            .render_rgba(PLOT_WIDTH, PLOT_HEIGHT, dark_mode, st.hover_ratio);
        let latest = st.plot.latest_values();
        let legend_rows: Vec<PlotLegendItem> = st
            .plot
            .series_configs()
            .iter()
            .enumerate()
            .map(|(i, cfg)| PlotLegendItem {
                label: cfg.name.clone().into(),
                value_text: format!("{:.0}", latest.get(i).copied().unwrap_or(0.0)).into(),
                swatch: Color::from_argb_u8(cfg.color[3], cfg.color[0], cfg.color[1], cfg.color[2]),
            })
            .collect();
        let hover_text = st
            .hover_ratio
            .and_then(|r| st.plot.inspect_at_ratio(r))
            .map(|info| {
                info.values
                    .iter()
                    .map(|(n, v, _)| format!("{n}: {v:.0}"))
                    .collect::<Vec<_>>()
                    .join(" | ")
            })
            .unwrap_or_default();
        (rgba, legend_rows, hover_text)
    };
    let buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&rgba, PLOT_WIDTH, PLOT_HEIGHT);
    ui.set_plot_image(Image::from_rgba8(buf));
    ui.set_plot_hover_readout(hover_text.into());
    state.borrow().legend_model.set_vec(legend_rows);
}

fn refresh_command_results(state: &Rc<RefCell<ControllerState>>, query: &str) {
    let mut st = state.borrow_mut();
    let matches = st.commands.search(query);
    st.command_ids = matches.iter().map(|c| c.id.clone()).collect();
    let rows: Vec<CommandPaletteItem> = matches
        .into_iter()
        .map(|c| CommandPaletteItem {
            id: c.id.into(),
            title: c.title.into(),
            category: c.category.into(),
            shortcut: c.shortcut.into(),
            description: c.description.into(),
        })
        .collect();
    st.command_model.set_vec(rows);
}

fn apply_language(
    ui: &LogWorkbenchWindow,
    state: &Rc<RefCell<ControllerState>>,
    lang: &str,
    persist: bool,
) {
    let normalized = if lang == "en" { "en" } else { "ja" };
    let _ = slint::select_bundled_translation(normalized);
    crate::UiI18n::get(ui).set_lang(normalized.into());
    let mut st = state.borrow_mut();
    st.settings.language = normalized.to_string();
    ui.set_current_language(normalized.into());
    if persist {
        let _ = save_settings_atomic(&st.settings_path, &st.settings);
    }
}

fn apply_theme(
    ui: &LogWorkbenchWindow,
    state: &Rc<RefCell<ControllerState>>,
    mode: ThemeMode,
    persist: bool,
) {
    let mode_str = match mode {
        ThemeMode::System => "system",
        ThemeMode::Light => "light",
        ThemeMode::Dark => "dark",
    };
    ui.invoke_apply_color_scheme(mode_str.into());
    ui.set_theme_label(mode.label().into());
    let mut st = state.borrow_mut();
    st.settings.theme = mode;
    if persist {
        let _ = save_settings_atomic(&st.settings_path, &st.settings);
    }
}

fn push_toast(
    st: &mut ControllerState,
    severity: ToastSeverity,
    title: impl Into<String>,
    message: impl Into<String>,
) {
    st.toasts.push(severity, title, message, "", "");
    sync_toasts(st);
    if !st.toast_timer.running() {
        st.toast_timer
            .start(TimerMode::Repeated, Duration::from_millis(500), move || {
                let Some(st_rc) =
                    ACTIVE_LW_STATE.with(|c| c.borrow().as_ref().and_then(|w| w.upgrade()))
                else {
                    return;
                };
                let mut st = st_rc.borrow_mut();
                if st.toasts.tick(500) {
                    sync_toasts(&st);
                }
                if !st.toasts.has_active() {
                    st.toast_timer.stop();
                }
            });
    }
}

fn sync_toasts(st: &ControllerState) {
    let rows: Vec<ToastItemData> = st
        .toasts
        .active_toasts()
        .iter()
        .map(|t| ToastItemData {
            id: t.id as i32,
            severity: t.severity.as_str().into(),
            title: t.title.clone().into(),
            message: t.message.clone().into(),
            action_label: t.action_label.clone().into(),
            undo_token: t.undo_token.clone().into(),
            seq_label: format!("#{}", t.id).into(),
        })
        .collect();
    st.toast_model.set_vec(rows);
}

#[cfg(target_os = "linux")]
pub fn read_process_rss_mib() -> Option<f64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kb: f64 = rest.split_whitespace().next()?.parse().ok()?;
            return Some(kb / 1024.0);
        }
    }
    None
}

#[cfg(not(target_os = "linux"))]
pub fn read_process_rss_mib() -> Option<f64> {
    None
}
