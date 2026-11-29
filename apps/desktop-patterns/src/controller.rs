use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use app_core::document::{load_text_file, save_text_file};
use app_core::settings::{
    AppSettings, ThemeMode, load_settings, resolve_settings_path, save_settings_atomic,
};
use app_core::state::{AppCommand, AppEvent, AppState};
use app_core::tasks::AsyncTaskManager;
use slint::{
    CloseRequestResponse, ComponentHandle, LogicalSize, ModelRc, SharedString, Timer, TimerMode,
    VecModel,
};

use crate::{AppWindow, ConfirmCloseDialog, InspectorWindow, LogRowItem, SettingsWindow};

const EDITOR_DEBOUNCE_MS: u64 = 300;

thread_local! {
    static ACTIVE_CONTROLLER: RefCell<Option<std::rc::Weak<AppController>>> = const { RefCell::new(None) };
}

fn dispatch_event_to_ui(event: AppEvent) {
    let _ = slint::invoke_from_event_loop(move || {
        let ctrl = ACTIVE_CONTROLLER.with(|slot| slot.borrow().as_ref().and_then(|w| w.upgrade()));
        if let Some(ctrl) = ctrl {
            ctrl.handle_event(event);
        }
    });
}

fn dispatch_command_to_ui(cmd: AppCommand) {
    let _ = slint::invoke_from_event_loop(move || {
        let ctrl = ACTIVE_CONTROLLER.with(|slot| slot.borrow().as_ref().and_then(|w| w.upgrade()));
        if let Some(ctrl) = ctrl {
            ctrl.dispatch(cmd);
        }
    });
}

pub struct AppController {
    runtime: Arc<tokio::runtime::Runtime>,
    state: Rc<RefCell<AppState>>,
    tasks: Rc<RefCell<AsyncTaskManager>>,
    main_weak: slint::Weak<AppWindow>,
    settings_win: Rc<RefCell<Option<SettingsWindow>>>,
    inspector_win: Rc<RefCell<Option<InspectorWindow>>>,
    confirm_close_win: Rc<RefCell<Option<ConfirmCloseDialog>>>,
    debounce_timer: Timer,
    force_closing: Cell<bool>,
    pending_close_after_save: Cell<bool>,
}

impl AppController {
    pub fn attach(ui: &AppWindow, runtime: Arc<tokio::runtime::Runtime>) -> Rc<Self> {
        let settings_path = resolve_settings_path();
        let (settings, load_warn) = load_settings(&settings_path);
        let restored_w = settings.window_width;
        let restored_h = settings.window_height;

        let mut initial_state = AppState::new(settings, settings_path);
        if let Some(warn) = load_warn {
            initial_state.status_banner = warn.clone();
            initial_state.push_log("WARN", warn);
        }

        // Restore persisted logical window size (Wayland/Win32 DPI-aware via LogicalSize)
        ui.window()
            .set_size(LogicalSize::new(restored_w, restored_h));

        let controller = Rc::new(Self {
            runtime,
            state: Rc::new(RefCell::new(initial_state)),
            tasks: Rc::new(RefCell::new(AsyncTaskManager::new())),
            main_weak: ui.as_weak(),
            settings_win: Rc::new(RefCell::new(None)),
            inspector_win: Rc::new(RefCell::new(None)),
            confirm_close_win: Rc::new(RefCell::new(None)),
            debounce_timer: Timer::default(),
            force_closing: Cell::new(false),
            pending_close_after_save: Cell::new(false),
        });

        ACTIVE_CONTROLLER.with(|slot| {
            *slot.borrow_mut() = Some(Rc::downgrade(&controller));
        });

        controller.wire_main_window(ui);
        controller.sync_all_windows();
        controller
    }

    fn wire_main_window(self: &Rc<Self>, ui: &AppWindow) {
        {
            let ctrl = self.clone();
            ui.on_theme_selected(move |idx| {
                ctrl.dispatch(AppCommand::SetTheme(ThemeMode::from_index(idx)));
            });
        }
        {
            let ctrl = self.clone();
            ui.on_editor_text_edited(move |text| {
                ctrl.dispatch(AppCommand::UpdateEditorText(text.to_string()));
            });
        }
        {
            let ctrl = self.clone();
            ui.on_start_job_clicked(move || {
                ctrl.dispatch(AppCommand::StartAsyncJob {
                    total_steps: 20,
                    step_delay_ms: 150,
                });
            });
        }
        {
            let ctrl = self.clone();
            ui.on_scan_folder_clicked(move || {
                ctrl.spawn_pick_and_scan_folder();
            });
        }
        {
            let ctrl = self.clone();
            ui.on_cancel_job_clicked(move || {
                ctrl.dispatch(AppCommand::CancelAsyncJob);
            });
        }
        {
            let ctrl = self.clone();
            ui.on_open_file_clicked(move || {
                ctrl.spawn_open_file_dialog();
            });
        }
        {
            let ctrl = self.clone();
            ui.on_save_clicked(move || {
                ctrl.save_current_or_prompt(false);
            });
        }
        {
            let ctrl = self.clone();
            ui.on_save_as_clicked(move || {
                ctrl.spawn_save_file_dialog(false);
            });
        }
        {
            let ctrl = self.clone();
            ui.on_open_recent_file(move |path| {
                ctrl.spawn_load_path(PathBuf::from(path.as_str()));
            });
        }
        {
            let ctrl = self.clone();
            ui.on_clear_recent_files(move || {
                ctrl.dispatch(AppCommand::ClearRecentFiles);
            });
        }
        {
            let ctrl = self.clone();
            ui.on_open_settings_clicked(move || {
                ctrl.open_settings_window();
            });
        }
        {
            let ctrl = self.clone();
            ui.on_open_inspector_clicked(move || {
                ctrl.open_inspector_window();
            });
        }
        {
            let ctrl = self.clone();
            ui.on_quit_clicked(move || {
                if matches!(ctrl.request_close(), CloseRequestResponse::HideWindow) {
                    let _ = slint::quit_event_loop();
                }
            });
        }
        {
            let ctrl = self.clone();
            ui.window().on_close_requested(move || ctrl.request_close());
        }
    }

    pub fn dispatch(self: &Rc<Self>, cmd: AppCommand) {
        let mut should_auto_save = false;

        match cmd {
            AppCommand::SetTheme(mode) => {
                let mut st = self.state.borrow_mut();
                st.settings.theme = mode;
                st.status_banner = format!("テーマを {} に変更しました", mode.label());
                st.push_log("INFO", format!("テーマ変更: {}", mode.label()));
                should_auto_save = st.settings.auto_save_on_change;
            }
            AppCommand::SetAutoSave(enabled) => {
                let mut st = self.state.borrow_mut();
                st.settings.auto_save_on_change = enabled;
                st.push_log(
                    "INFO",
                    format!("自動保存設定: {}", if enabled { "ON" } else { "OFF" }),
                );
                should_auto_save = true;
            }
            AppCommand::SetMaxRecent(limit) => {
                let mut st = self.state.borrow_mut();
                st.settings.set_max_recent_files(limit);
                let new_limit = st.settings.max_recent_files;
                st.push_log("INFO", format!("履歴上限を {new_limit} 件に変更しました"));
                should_auto_save = st.settings.auto_save_on_change;
            }
            AppCommand::SaveWindowSize { width, height } => {
                let mut st = self.state.borrow_mut();
                st.settings.set_window_size(width, height);
                should_auto_save = st.settings.auto_save_on_change;
            }
            AppCommand::SaveSettingsNow => {
                self.capture_current_window_size();
                self.persist_settings("設定ファイルへ手動保存しました");
            }
            AppCommand::ResetSettings => {
                {
                    let mut st = self.state.borrow_mut();
                    st.settings = AppSettings::default();
                    st.status_banner = "設定を初期値にリセットしました".to_string();
                    st.push_log("WARN", "設定を初期値へリセットしました");
                }
                self.persist_settings("初期設定をファイルへ保存しました");
            }
            AppCommand::UpdateEditorText(text) => {
                {
                    let mut st = self.state.borrow_mut();
                    st.set_editor_text(text);
                    st.settings.last_notes = st.editor_text.clone();
                }
                // Debounce draft auto-save so rapid typing does not trigger disk I/O per keystroke
                let ctrl = self.clone();
                self.debounce_timer.start(
                    TimerMode::SingleShot,
                    Duration::from_millis(EDITOR_DEBOUNCE_MS),
                    move || {
                        if ctrl.state.borrow().settings.auto_save_on_change {
                            ctrl.persist_settings("編集ドラフトをデバウンス自動保存しました (300ms)");
                            ctrl.sync_all_windows();
                        }
                    },
                );
            }
            AppCommand::ClearRecentFiles => {
                let mut st = self.state.borrow_mut();
                st.settings.recent_files.clear();
                st.status_banner = "最近のファイル履歴をクリアしました".to_string();
                st.push_log("INFO", "最近のファイル履歴をクリアしました");
                should_auto_save = st.settings.auto_save_on_change;
            }
            AppCommand::StartAsyncJob {
                total_steps,
                step_delay_ms,
            } => {
                {
                    let mut st = self.state.borrow_mut();
                    st.push_log(
                        "INFO",
                        format!("Tokio 非同期タスク開始 ({total_steps} ステップ)"),
                    );
                }
                let handle = self.runtime.handle().clone();
                self.tasks.borrow_mut().start_cancellable_job(
                    &handle,
                    total_steps,
                    step_delay_ms,
                    dispatch_event_to_ui,
                );
            }
            AppCommand::StartDirectoryScan(root_dir) => {
                {
                    let mut st = self.state.borrow_mut();
                    st.push_log(
                        "INFO",
                        format!("spawn_blocking フォルダ解析開始: {}", root_dir.display()),
                    );
                }
                let handle = self.runtime.handle().clone();
                self.tasks.borrow_mut().start_directory_scan_job(
                    &handle,
                    root_dir,
                    dispatch_event_to_ui,
                );
            }
            AppCommand::CancelAsyncJob => {
                let cancelled = self.tasks.borrow_mut().cancel_current();
                if !cancelled {
                    let mut st = self.state.borrow_mut();
                    st.status_banner = "実行中の非同期タスクはありません".to_string();
                }
            }
        }

        if should_auto_save {
            self.persist_settings("設定を自動保存しました");
        }
        self.sync_all_windows();
    }

    pub fn handle_event(self: &Rc<Self>, event: AppEvent) {
        let saved_ok = matches!(event, AppEvent::DocumentSaved { .. });
        let should_save_recent = matches!(
            event,
            AppEvent::DocumentLoaded(_) | AppEvent::DocumentSaved { .. }
        );
        self.state.borrow_mut().apply_event(event);
        if should_save_recent && self.state.borrow().settings.auto_save_on_change {
            self.persist_settings("最近のファイル履歴を保存しました");
        }
        self.sync_all_windows();

        if saved_ok && self.pending_close_after_save.replace(false) {
            self.force_quit();
        }
    }

    fn capture_current_window_size(&self) {
        if let Some(ui) = self.main_weak.upgrade() {
            let phys = ui.window().size();
            let sf = ui.window().scale_factor().max(0.5);
            if phys.width > 0 && phys.height > 0 {
                let logical_w = phys.width as f32 / sf;
                let logical_h = phys.height as f32 / sf;
                self.state
                    .borrow_mut()
                    .settings
                    .set_window_size(logical_w, logical_h);
            }
        }
    }

    fn persist_settings(&self, ok_message: &str) {
        let (path, settings) = {
            let st = self.state.borrow();
            (st.settings_path.clone(), st.settings.clone())
        };
        match save_settings_atomic(&path, &settings) {
            Ok(()) => {
                let mut st = self.state.borrow_mut();
                st.status_banner = format!("{ok_message} ({})", path.display());
                st.push_log("INFO", format!("{ok_message}: {}", path.display()));
            }
            Err(err) => {
                let mut st = self.state.borrow_mut();
                st.status_banner = err.clone();
                st.push_log("ERROR", err);
            }
        }
    }

    /// Builds an `rfd::AsyncFileDialog` anchored to the main Slint window via `raw-window-handle-06`.
    /// Must be constructed on the UI thread before moving the `Send` builder onto Tokio.
    fn build_file_dialog(&self, title: &str) -> rfd::AsyncFileDialog {
        let mut dialog = rfd::AsyncFileDialog::new().set_title(title);
        if let Some(ui) = self.main_weak.upgrade() {
            let handle = ui.window().window_handle();
            dialog = dialog.set_parent(&handle);
        }
        dialog
    }

    fn spawn_open_file_dialog(self: &Rc<Self>) {
        let dialog = self
            .build_file_dialog("テキストファイルを開く")
            .add_filter("Text / Markdown / Rust", &["txt", "md", "toml", "rs", "json"])
            .add_filter("All Files", &["*"]);

        self.runtime.spawn(async move {
            if let Some(handle) = dialog.pick_file().await {
                let path = handle.path().to_path_buf();
                let event = match load_text_file(path).await {
                    Ok(doc) => AppEvent::DocumentLoaded(doc),
                    Err(err) => AppEvent::ErrorOccurred(err),
                };
                dispatch_event_to_ui(event);
            }
        });
    }

    pub fn save_current_or_prompt(self: &Rc<Self>, close_after_save: bool) {
        let current_path = self.state.borrow().current_file.clone();
        if let Some(path) = current_path {
            self.pending_close_after_save.set(close_after_save);
            let content = self.state.borrow().editor_text.clone();
            self.runtime.spawn(async move {
                let event = match save_text_file(path.clone(), content).await {
                    Ok(stats) => AppEvent::DocumentSaved { path, stats },
                    Err(err) => AppEvent::ErrorOccurred(err),
                };
                dispatch_event_to_ui(event);
            });
        } else {
            self.spawn_save_file_dialog(close_after_save);
        }
    }

    fn spawn_save_file_dialog(self: &Rc<Self>, close_after_save: bool) {
        self.pending_close_after_save.set(close_after_save);
        let content = self.state.borrow().editor_text.clone();
        let dialog = self
            .build_file_dialog("名前を付けて保存")
            .set_file_name("notes.txt")
            .add_filter("Text / Markdown", &["txt", "md"]);

        self.runtime.spawn(async move {
            if let Some(handle) = dialog.save_file().await {
                let path = handle.path().to_path_buf();
                let event = match save_text_file(path.clone(), content).await {
                    Ok(stats) => AppEvent::DocumentSaved { path, stats },
                    Err(err) => AppEvent::ErrorOccurred(err),
                };
                dispatch_event_to_ui(event);
            } else {
                // User cancelled save dialog -> clear pending close flag
                let _ = slint::invoke_from_event_loop(|| {
                    let ctrl = ACTIVE_CONTROLLER
                        .with(|slot| slot.borrow().as_ref().and_then(|w| w.upgrade()));
                    if let Some(ctrl) = ctrl {
                        ctrl.pending_close_after_save.set(false);
                    }
                });
            }
        });
    }

    fn spawn_pick_and_scan_folder(self: &Rc<Self>) {
        let dialog = self.build_file_dialog("解析するフォルダを選択 (spawn_blocking)");
        self.runtime.spawn(async move {
            if let Some(handle) = dialog.pick_folder().await {
                dispatch_command_to_ui(AppCommand::StartDirectoryScan(
                    handle.path().to_path_buf(),
                ));
            }
        });
    }

    fn spawn_load_path(self: &Rc<Self>, path: PathBuf) {
        self.runtime.spawn(async move {
            let event = match load_text_file(path).await {
                Ok(doc) => AppEvent::DocumentLoaded(doc),
                Err(err) => AppEvent::ErrorOccurred(err),
            };
            dispatch_event_to_ui(event);
        });
    }

    pub fn request_close(self: &Rc<Self>) -> CloseRequestResponse {
        if self.force_closing.get() || !self.state.borrow().dirty {
            self.capture_current_window_size();
            if self.state.borrow().settings.auto_save_on_change {
                self.persist_settings("終了時にウィンドウサイズ・設定を保存しました");
            }
            self.shutdown_all();
            return CloseRequestResponse::HideWindow;
        }

        self.open_confirm_close_dialog();
        CloseRequestResponse::KeepWindowShown
    }

    fn open_confirm_close_dialog(self: &Rc<Self>) {
        if let Some(win) = self.confirm_close_win.borrow().as_ref() {
            let _ = win.show();
            return;
        }

        match ConfirmCloseDialog::new() {
            Ok(dlg) => {
                let doc_label = self
                    .state
                    .borrow()
                    .current_file
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "（無題ドキュメント）".to_string());
                dlg.set_document_label(SharedString::from(doc_label));

                {
                    let ctrl = self.clone();
                    dlg.on_save_and_close(move || {
                        if let Some(d) = ctrl.confirm_close_win.borrow_mut().take() {
                            let _ = d.hide();
                        }
                        ctrl.save_current_or_prompt(true);
                    });
                }
                {
                    let ctrl = self.clone();
                    dlg.on_discard_and_close(move || {
                        ctrl.force_quit();
                    });
                }
                {
                    let ctrl = self.clone();
                    dlg.on_cancel_close(move || {
                        if let Some(d) = ctrl.confirm_close_win.borrow_mut().take() {
                            let _ = d.hide();
                        }
                    });
                }
                {
                    let ctrl = self.clone();
                    dlg.window().on_close_requested(move || {
                        ctrl.confirm_close_win.borrow_mut().take();
                        CloseRequestResponse::HideWindow
                    });
                }

                let _ = dlg.show();
                *self.confirm_close_win.borrow_mut() = Some(dlg);
                self.state
                    .borrow_mut()
                    .push_log("WARN", "未保存の変更があるため終了確認ダイアログを表示しました");
                self.sync_all_windows();
            }
            Err(err) => {
                self.state
                    .borrow_mut()
                    .push_log("ERROR", format!("終了確認ダイアログ生成エラー: {err}"));
                self.force_quit();
            }
        }
    }

    fn force_quit(&self) {
        self.force_closing.set(true);
        self.capture_current_window_size();
        if self.state.borrow().settings.auto_save_on_change {
            self.persist_settings("終了時にウィンドウサイズ・設定を保存しました");
        }
        self.shutdown_all();
        if let Some(main_ui) = self.main_weak.upgrade() {
            let _ = main_ui.hide();
        }
        let _ = slint::quit_event_loop();
    }

    pub fn open_settings_window(self: &Rc<Self>) {
        if let Some(win) = self.settings_win.borrow().as_ref() {
            let _ = win.show();
            self.sync_all_windows();
            return;
        }

        match SettingsWindow::new() {
            Ok(win) => {
                {
                    let ctrl = self.clone();
                    win.on_theme_selected(move |idx| {
                        ctrl.dispatch(AppCommand::SetTheme(ThemeMode::from_index(idx)));
                    });
                }
                {
                    let ctrl = self.clone();
                    win.on_auto_save_toggled(move |enabled| {
                        ctrl.dispatch(AppCommand::SetAutoSave(enabled));
                    });
                }
                {
                    let ctrl = self.clone();
                    win.on_max_recent_changed(move |val| {
                        ctrl.dispatch(AppCommand::SetMaxRecent(val.max(1) as usize));
                    });
                }
                {
                    let ctrl = self.clone();
                    win.on_save_now_clicked(move || {
                        ctrl.dispatch(AppCommand::SaveSettingsNow);
                    });
                }
                {
                    let ctrl = self.clone();
                    win.on_reset_clicked(move || {
                        ctrl.dispatch(AppCommand::ResetSettings);
                    });
                }
                {
                    let ctrl = self.clone();
                    win.on_close_clicked(move || {
                        if let Some(w) = ctrl.settings_win.borrow_mut().take() {
                            let _ = w.hide();
                        }
                        ctrl.sync_all_windows();
                    });
                }
                {
                    let ctrl = self.clone();
                    win.window().on_close_requested(move || {
                        ctrl.settings_win.borrow_mut().take();
                        ctrl.sync_all_windows();
                        CloseRequestResponse::HideWindow
                    });
                }

                let _ = win.show();
                *self.settings_win.borrow_mut() = Some(win);
                self.state
                    .borrow_mut()
                    .push_log("INFO", "設定ウィンドウを開きました");
                self.sync_all_windows();
            }
            Err(err) => {
                self.state
                    .borrow_mut()
                    .push_log("ERROR", format!("設定ウィンドウ生成エラー: {err}"));
                self.sync_all_windows();
            }
        }
    }

    pub fn open_inspector_window(self: &Rc<Self>) {
        if let Some(win) = self.inspector_win.borrow().as_ref() {
            let _ = win.show();
            self.sync_all_windows();
            return;
        }

        match InspectorWindow::new() {
            Ok(win) => {
                {
                    let ctrl = self.clone();
                    win.on_close_clicked(move || {
                        if let Some(w) = ctrl.inspector_win.borrow_mut().take() {
                            let _ = w.hide();
                        }
                        ctrl.sync_all_windows();
                    });
                }
                {
                    let ctrl = self.clone();
                    win.window().on_close_requested(move || {
                        ctrl.inspector_win.borrow_mut().take();
                        ctrl.sync_all_windows();
                        CloseRequestResponse::HideWindow
                    });
                }

                let _ = win.show();
                *self.inspector_win.borrow_mut() = Some(win);
                self.state
                    .borrow_mut()
                    .push_log("INFO", "インスペクタウィンドウを開きました");
                self.sync_all_windows();
            }
            Err(err) => {
                self.state
                    .borrow_mut()
                    .push_log("ERROR", format!("インスペクタ生成エラー: {err}"));
                self.sync_all_windows();
            }
        }
    }

    pub fn shutdown_all(&self) {
        self.debounce_timer.stop();
        self.tasks.borrow_mut().cancel_current();
        if let Some(w) = self.confirm_close_win.borrow_mut().take() {
            let _ = w.hide();
        }
        if let Some(w) = self.settings_win.borrow_mut().take() {
            let _ = w.hide();
        }
        if let Some(w) = self.inspector_win.borrow_mut().take() {
            let _ = w.hide();
        }
    }

    pub fn sync_all_windows(&self) {
        let st = self.state.borrow();
        let theme_idx = st.settings.theme.to_index();
        let file_label = st
            .current_file
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "（無題ドキュメント）".to_string());
        let stats_label = format!(
            "{} 文字 | {} 行 | {} 語 | {} bytes",
            st.editor_stats.chars,
            st.editor_stats.lines,
            st.editor_stats.words,
            st.editor_stats.bytes
        );

        let open_count = 1
            + usize::from(self.settings_win.borrow().is_some())
            + usize::from(self.inspector_win.borrow().is_some())
            + usize::from(self.confirm_close_win.borrow().is_some());

        if let Some(main_ui) = self.main_weak.upgrade() {
            main_ui.invoke_apply_theme_index(theme_idx);
            main_ui.set_current_file_label(SharedString::from(file_label.clone()));
            main_ui.set_editor_dirty(st.dirty);
            if main_ui.get_editor_text().as_str() != st.editor_text.as_str() {
                main_ui.set_editor_text(SharedString::from(st.editor_text.clone()));
            }
            main_ui.set_editor_stats_label(SharedString::from(stats_label));
            main_ui.set_job_running(st.job_status.is_running());
            main_ui.set_job_progress(st.job_status.progress_value());
            main_ui.set_job_status_label(SharedString::from(st.job_status.summary_text()));
            main_ui.set_status_banner(SharedString::from(st.status_banner.clone()));

            let recent: Vec<SharedString> = st
                .settings
                .recent_files
                .iter()
                .map(|s| SharedString::from(s.clone()))
                .collect();
            main_ui.set_recent_files(ModelRc::new(VecModel::from(recent)));
        }

        if let Some(settings_ui) = self.settings_win.borrow().as_ref() {
            settings_ui.set_theme_index(theme_idx);
            settings_ui.set_auto_save_enabled(st.settings.auto_save_on_change);
            settings_ui.set_max_recent_files(st.settings.max_recent_files as i32);
            settings_ui.set_settings_path(SharedString::from(st.settings_path.display().to_string()));
            settings_ui.set_window_size_label(SharedString::from(format!(
                "{:.0} x {:.0} px（論理サイズ）",
                st.settings.window_width, st.settings.window_height
            )));
            settings_ui.set_save_feedback(SharedString::from(st.status_banner.clone()));
        }

        if let Some(inspector_ui) = self.inspector_win.borrow().as_ref() {
            inspector_ui.set_theme_label(SharedString::from(st.settings.theme.label()));
            inspector_ui.set_job_summary(SharedString::from(st.job_status.summary_text()));
            inspector_ui.set_current_file_label(SharedString::from(file_label));
            inspector_ui.set_editor_dirty(st.dirty);
            inspector_ui.set_open_window_count(open_count as i32);

            if let Some(main_ui) = self.main_weak.upgrade() {
                let sf = main_ui.window().scale_factor().max(0.5);
                let phys = main_ui.window().size();
                let logical_w = (phys.width as f32 / sf).round();
                let logical_h = (phys.height as f32 / sf).round();
                let bg = main_ui.get_resolved_background_brush().color();
                let lum_sum = u16::from(bg.red()) + u16::from(bg.green()) + u16::from(bg.blue());
                let effective = if lum_sum < 384 { "Dark" } else { "Light" };
                inspector_ui.set_display_metrics_label(SharedString::from(format!(
                    "Scale: {:.2}x | 物理: {}x{} | 論理: {:.0}x{:.0} | 実効テーマ: {} (bg #{:02X}{:02X}{:02X})",
                    sf,
                    phys.width,
                    phys.height,
                    logical_w,
                    logical_h,
                    effective,
                    bg.red(),
                    bg.green(),
                    bg.blue(),
                )));
            }

            let rows: Vec<LogRowItem> = st
                .logs
                .iter()
                .rev()
                .map(|entry| LogRowItem {
                    seq: entry.seq as i32,
                    level: SharedString::from(entry.level.clone()),
                    message: SharedString::from(entry.message.clone()),
                })
                .collect();
            inspector_ui.set_log_items(ModelRc::new(VecModel::from(rows)));
        }
    }
}
