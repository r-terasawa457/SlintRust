use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use app_core::settings::{
    AppSettings, ThemeMode, default_monospace_font_family, load_settings, save_settings_atomic,
};
use desktop_integration::clipboard::ClipboardBackend;
use desktop_integration::diagnostics::DiagnosticLogger;
use slint::{
    CloseRequestResponse, ComponentHandle, Global, Image, LogicalSize, Model, ModelNotify, ModelRc,
    ModelTracker, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer, TimerMode, VecModel,
};
use ui_kit::command_registry::{CommandEntry, CommandRegistry};
use ui_kit::timeline_state::format_timecode;

use crate::media_engine::{
    FrameCacheKey, MediaEngine, MediaKind, MediaPayload, compute_luma_histogram,
    materialize_file_payload, render_entry_uncached,
};
use crate::pdf_backend::RgbaFrame;
use crate::{
    BarChartItem, CommandPaletteItem, MarkdownBlockItem, MediaListItem, OmniViewerWindow,
    ShortcutRowItem, ThumbnailItem, UiTokens,
};

pub struct OmniViewerServices {
    pub settings_path: PathBuf,
    pub logger: DiagnosticLogger,
    pub tokio_handle: Option<tokio::runtime::Handle>,
    pub clipboard: Arc<dyn ClipboardBackend>,
}

thread_local! {
    static ACTIVE_VIEWER_STATE: RefCell<Option<Weak<RefCell<ViewerState>>>> = const { RefCell::new(None) };
}

/// Virtualized O(1)-memory thumbnail model (removes the 60-item cap for large PDFs / videos).
struct LazyThumbnailModel {
    count: Cell<usize>,
    kind: Cell<MediaKind>,
    selected: Cell<usize>,
    notify: ModelNotify,
}

impl LazyThumbnailModel {
    fn new() -> Self {
        Self {
            count: Cell::new(0),
            kind: Cell::new(MediaKind::Pdf),
            selected: Cell::new(0),
            notify: ModelNotify::default(),
        }
    }

    fn reset(&self, count: usize, kind: MediaKind, selected: usize) {
        self.count.set(count);
        self.kind.set(kind);
        self.selected.set(selected);
        self.notify.reset();
    }

    fn set_selected(&self, next: usize) {
        let prev = self.selected.get();
        if prev != next {
            self.selected.set(next);
            if prev < self.count.get() {
                self.notify.row_changed(prev);
            }
            if next < self.count.get() {
                self.notify.row_changed(next);
            }
        }
    }
}

impl Model for LazyThumbnailModel {
    type Data = ThumbnailItem;

    fn row_count(&self) -> usize {
        self.count.get()
    }

    fn row_data(&self, row: usize) -> Option<Self::Data> {
        if row >= self.count.get() {
            return None;
        }
        let label = match self.kind.get() {
            MediaKind::Pdf => format!("Page {}", row + 1),
            MediaKind::Image => "Original Frame".to_string(),
            MediaKind::Markdown => format!("Block #{}", row + 1),
            MediaKind::Video => format!("Frame {:03}", row + 1),
        };
        Some(ThumbnailItem {
            item_index: row as i32,
            label: label.into(),
            selected: row == self.selected.get(),
        })
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }
}

struct ViewerState {
    engine: MediaEngine,
    settings: AppSettings,
    settings_path: PathBuf,
    logger: DiagnosticLogger,
    tokio_handle: Option<tokio::runtime::Handle>,
    clipboard: Arc<dyn ClipboardBackend>,
    active_entry: usize,
    active_filter: String,
    library_search: String,
    library_sort: String,
    visible_entry_indices: Vec<usize>,
    current_page: usize,
    zoom_scale: f32,
    rotation_deg: u16,
    video_playing: bool,
    video_looping: bool,
    video_speed: f32,
    decode_gen: Arc<AtomicU64>,
    commands: CommandRegistry,
    playback_timer: Timer,
    pdf_zoom_timer: Timer,
    thumbs_model: Rc<LazyThumbnailModel>,
    thumbs_entry_id: String,
    md_entry_id: String,
    last_rendered_frame: Option<RgbaFrame>,
    last_rendered_is_pdf: bool,
    last_rendered_scale_div: f32,
    last_hist_key: Option<(String, usize, u16)>,
}

pub struct OmniViewerController {
    state: Rc<RefCell<ViewerState>>,
}

impl OmniViewerController {
    pub fn attach(ui: &OmniViewerWindow, services: OmniViewerServices) -> Rc<Self> {
        let (settings, _warn) = load_settings(&services.settings_path);
        let engine = MediaEngine::with_sample_library();
        let mut commands = CommandRegistry::new();
        for (id, title, subtitle, shortcut, category) in [
            ("open-file", "Open Document or Media", "PDF / PNG / JPG / WebP / GIF / MD", "Ctrl+O", "File"),
            ("open-folder", "Open Media Folder (Lazy Load)", "Index entire folder instantaneously", "Ctrl+Shift+O", "File"),
            ("copy-clipboard", "Copy Current Image / Text", "Copy rendered frame or Markdown to clipboard", "Ctrl+C", "Edit"),
            ("mode-pdf", "Switch to Sample PDF", "4-page pure-Rust hayro PDF", "", "Media"),
            ("mode-image", "Switch to Sample Image", "1280x720 calibration PNG", "", "Media"),
            ("mode-md", "Switch to Sample Markdown", "Structured block viewer", "", "Media"),
            ("mode-video", "Switch to Sample Video", "60-frame procedural video", "", "Media"),
            ("rotate-cw", "Rotate 90° Clockwise", "Rotate current PDF/Image/Video", "R", "View"),
            ("fit-width", "Fit Page / Reset Zoom", "Fit inside actual viewport", "0", "View"),
            ("fit-actual", "Zoom 100% (Actual Pixels)", "Display 1:1 native resolution", "", "View"),
            ("toggle-fullscreen", "Toggle Fullscreen", "Maximize viewing area", "F11", "View"),
            ("clear-cache", "Clear LRU Frame Cache", "Free cached RGBA8 pages/frames", "", "Perf"),
            ("toggle-theme", "Toggle Light / Dark Theme", "Switch UI color scheme", "", "View"),
            ("toggle-locale", "Switch Language (JA / EN)", "Toggle Slint @tr locale", "", "View"),
            ("about", "About & Slint License", "Show attribution modal", "", "Help"),
        ] {
            commands.register(CommandEntry::new(
                id,
                title,
                category,
                shortcut,
                [title, subtitle],
                subtitle,
            ));
        }

        match settings.theme {
            ThemeMode::Dark => {
                ui.set_dark_mode(true);
                ui.invoke_apply_color_scheme(true);
            }
            ThemeMode::Light => {
                ui.set_dark_mode(false);
                ui.invoke_apply_color_scheme(false);
            }
            ThemeMode::System => {
                ui.set_dark_mode(false);
                ui.invoke_apply_system_color_scheme();
            }
        }
        ui.set_ffmpeg_status_text(engine.ffmpeg.summary.clone().into());
        let lang = if settings.language == "en" { "en" } else { "ja" };
        let _ = slint::select_bundled_translation(lang);
        ui.set_locale_code(lang.into());

        let thumbs_model = Rc::new(LazyThumbnailModel::new());
        ui.set_thumbnail_items(ModelRc::from(thumbs_model.clone()));

        UiTokens::get(ui).set_font_mono(default_monospace_font_family().into());
        ui.set_left_pane_width(settings.pane_width_or("left", 248.0, 160.0, 440.0));
        ui.set_right_pane_width(settings.pane_width_or("right", 296.0, 200.0, 520.0));
        Self::sync_shortcut_items(ui, &commands);

        let state = Rc::new(RefCell::new(ViewerState {
            engine,
            settings,
            settings_path: services.settings_path,
            logger: services.logger,
            tokio_handle: services.tokio_handle,
            clipboard: services.clipboard,
            active_entry: 0,
            active_filter: "ALL".into(),
            library_search: String::new(),
            library_sort: "name".into(),
            visible_entry_indices: Vec::new(),
            current_page: 0,
            zoom_scale: 1.0,
            rotation_deg: 0,
            video_playing: false,
            video_looping: true,
            video_speed: 1.0,
            decode_gen: Arc::new(AtomicU64::new(0)),
            commands,
            playback_timer: Timer::default(),
            pdf_zoom_timer: Timer::default(),
            thumbs_model,
            thumbs_entry_id: String::new(),
            md_entry_id: String::new(),
            last_rendered_frame: None,
            last_rendered_is_pdf: false,
            last_rendered_scale_div: 1.0,
            last_hist_key: None,
        }));
        ACTIVE_VIEWER_STATE.with(|slot| {
            *slot.borrow_mut() = Some(Rc::downgrade(&state));
        });

        let controller = Rc::new(Self {
            state: state.clone(),
        });

        Self::wire_callbacks(ui, &state);
        Self::refresh_command_list(ui, &state, "");
        Self::refresh_media_list(ui, &state);
        Self::render_current(ui, &state, false);

        controller
    }

    pub fn set_theme_direct(&self, ui: &OmniViewerWindow, mode: ThemeMode) {
        let dark = matches!(mode, ThemeMode::Dark);
        {
            let mut st = self.state.borrow_mut();
            st.settings.theme = mode;
        }
        ui.set_dark_mode(dark);
        ui.invoke_apply_color_scheme(dark);
    }

    pub fn restore_window_size(&self, ui: &OmniViewerWindow) {
        let st = self.state.borrow();
        ui.window()
            .set_size(LogicalSize::new(st.settings.window_width, st.settings.window_height));
    }

    pub fn has_unsaved_changes(&self) -> bool {
        false
    }

    pub fn request_close(&self, ui: &OmniViewerWindow) -> CloseRequestResponse {
        if self.has_unsaved_changes() {
            ui.set_close_confirm_open(true);
            ui.invoke_focus_close_confirm();
            CloseRequestResponse::KeepWindowShown
        } else {
            Self::persist_layout_settings(ui, &self.state);
            CloseRequestResponse::HideWindow
        }
    }

    fn sync_shortcut_items(ui: &OmniViewerWindow, commands: &CommandRegistry) {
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
        ui.set_shortcut_items(ModelRc::from(Rc::new(VecModel::from(rows))));
    }

    fn persist_layout_settings(ui: &OmniViewerWindow, state: &Rc<RefCell<ViewerState>>) {
        let sf = ui.window().scale_factor().max(0.5);
        let phys = ui.window().size();
        let mut st = state.borrow_mut();
        st.settings
            .set_window_size(phys.width as f32 / sf, phys.height as f32 / sf);
        st.settings
            .set_pane_width("left", ui.get_left_pane_width(), 160.0, 440.0);
        st.settings
            .set_pane_width("right", ui.get_right_pane_width(), 200.0, 520.0);
        let _ = save_settings_atomic(&st.settings_path, &st.settings);
    }

    fn reset_viewport_for_switch(ui: &OmniViewerWindow, state: &Rc<RefCell<ViewerState>>) {
        {
            let mut st = state.borrow_mut();
            st.current_page = 0;
            st.rotation_deg = 0;
            st.zoom_scale = 1.0;
            st.video_playing = false;
            st.playback_timer.stop();
            st.pdf_zoom_timer.stop();
            st.last_hist_key = None;
            st.decode_gen.fetch_add(1, Ordering::SeqCst);
        }
        ui.set_video_playing(false);
        ui.set_zoom_scale(1.0);
        ui.set_pan_x(0.0);
        ui.set_pan_y(0.0);
        ui.set_md_scroll_y(0.0);
        ui.set_page_jump_input("1".into());
    }

    pub fn select_entry_direct(&self, ui: &OmniViewerWindow, entry_idx: usize) {
        let valid = {
            let mut st = self.state.borrow_mut();
            if entry_idx < st.engine.entries.len() {
                st.active_entry = entry_idx;
                true
            } else {
                false
            }
        };
        if valid {
            Self::reset_viewport_for_switch(ui, &self.state);
        }
        Self::refresh_media_list(ui, &self.state);
        Self::render_current(ui, &self.state, false);
    }

    pub fn open_path_direct(&self, ui: &OmniViewerWindow, path: &Path) -> Result<(), String> {
        if path.is_dir() {
            return self.open_folder_direct(ui, path);
        }
        {
            let mut st = self.state.borrow_mut();
            let idx = st.engine.open_local_file(path)?;
            st.active_entry = idx;
        }
        Self::reset_viewport_for_switch(ui, &self.state);
        Self::refresh_media_list(ui, &self.state);
        Self::render_current(ui, &self.state, false);
        Ok(())
    }

    pub fn open_folder_direct(&self, ui: &OmniViewerWindow, dir: &Path) -> Result<(), String> {
        let added = {
            let mut st = self.state.borrow_mut();
            let indices = st.engine.open_local_folder(dir)?;
            if let Some(&first) = indices.first() {
                st.active_entry = first;
            }
            indices
        };
        Self::reset_viewport_for_switch(ui, &self.state);
        Self::refresh_media_list(ui, &self.state);
        Self::render_current(ui, &self.state, false);
        ui.set_status_text(
            format!("Indexed {} media files from {}", added.len(), dir.display()).into(),
        );
        Ok(())
    }

    pub fn step_probe_frame(&self, ui: &OmniViewerWindow) {
        {
            let mut st = self.state.borrow_mut();
            let total = st
                .engine
                .entries
                .get(st.active_entry)
                .map(|e| e.item_count())
                .unwrap_or(1)
                .max(1);
            st.current_page = (st.current_page + 1) % total;
        }
        Self::render_current(ui, &self.state, false);
    }

    fn wire_callbacks(ui: &OmniViewerWindow, state: &Rc<RefCell<ViewerState>>) {
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_toggle_theme(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let dark = !ui.get_dark_mode();
                ui.set_dark_mode(dark);
                ui.invoke_apply_color_scheme(dark);
                let mut s = st.borrow_mut();
                s.settings.theme = if dark { ThemeMode::Dark } else { ThemeMode::Light };
                let _ = save_settings_atomic(&s.settings_path, &s.settings);
            });
        }

        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_toggle_locale(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let next = if ui.get_locale_code() == "ja" { "en" } else { "ja" };
                let _ = slint::select_bundled_translation(next);
                ui.set_locale_code(next.into());
                let mut s = st.borrow_mut();
                s.settings.language = next.to_string();
                let _ = save_settings_atomic(&s.settings_path, &s.settings);
            });
        }

        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_open_file_dialog(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let Some(handle) = st.borrow().tokio_handle.clone() else {
                    return;
                };
                let parent = ui.window().window_handle();
                let dialog = rfd::AsyncFileDialog::new()
                    .set_title("Open Documents or Media")
                    .set_parent(&parent)
                    .add_filter(
                        "Documents & Media",
                        &["pdf", "png", "jpg", "jpeg", "webp", "gif", "bmp", "md", "txt"],
                    );
                let ui_w2 = ui_w.clone();
                handle.spawn(async move {
                    if let Some(files) = dialog.pick_files().await {
                        let paths: Vec<PathBuf> =
                            files.into_iter().map(|f| f.path().to_path_buf()).collect();
                        if paths.is_empty() {
                            return;
                        }
                        let _ = slint::invoke_from_event_loop(move || {
                            let Some(ui) = ui_w2.upgrade() else { return };
                            let Some(st_rc) = ACTIVE_VIEWER_STATE
                                .with(|slot| slot.borrow().as_ref().and_then(|w| w.upgrade()))
                            else {
                                return;
                            };
                            let mut last_idx = None;
                            let mut errors = Vec::new();
                            for path in &paths {
                                match st_rc.borrow_mut().engine.open_local_file(path) {
                                    Ok(idx) => {
                                        last_idx = Some(idx);
                                        let mut s = st_rc.borrow_mut();
                                        s.settings.record_recent_file(&path.display().to_string());
                                        s.logger.record(
                                            "INFO",
                                            "open",
                                            &format!("Opened {}", path.display()),
                                        );
                                    }
                                    Err(e) => errors.push(e),
                                }
                            }
                            if let Some(idx) = last_idx {
                                {
                                    let mut s = st_rc.borrow_mut();
                                    s.active_entry = idx;
                                    let _ = save_settings_atomic(&s.settings_path, &s.settings);
                                }
                                Self::reset_viewport_for_switch(&ui, &st_rc);
                                Self::refresh_media_list(&ui, &st_rc);
                                Self::render_current(&ui, &st_rc, true);
                            } else if let Some(err) = errors.first() {
                                ui.set_status_text(format!("Open error: {err}").into());
                            }
                        });
                    }
                });
            });
        }

        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_open_folder_dialog(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let Some(handle) = st.borrow().tokio_handle.clone() else {
                    return;
                };
                let parent = ui.window().window_handle();
                let dialog = rfd::AsyncFileDialog::new()
                    .set_title("Open Media Folder")
                    .set_parent(&parent);
                let ui_w2 = ui_w.clone();
                handle.spawn(async move {
                    if let Some(folder) = dialog.pick_folder().await {
                        let dir = folder.path().to_path_buf();
                        let _ = slint::invoke_from_event_loop(move || {
                            let Some(ui) = ui_w2.upgrade() else { return };
                            let Some(st_rc) = ACTIVE_VIEWER_STATE
                                .with(|slot| slot.borrow().as_ref().and_then(|w| w.upgrade()))
                            else {
                                return;
                            };
                            let res = st_rc.borrow_mut().engine.open_local_folder(&dir);
                            match res {
                                Ok(indices) => {
                                    if let Some(&first) = indices.first() {
                                        st_rc.borrow_mut().active_entry = first;
                                    }
                                    Self::reset_viewport_for_switch(&ui, &st_rc);
                                    Self::refresh_media_list(&ui, &st_rc);
                                    Self::render_current(&ui, &st_rc, true);
                                    ui.set_status_text(
                                        format!(
                                            "Indexed {} files from {} (lazy)",
                                            indices.len(),
                                            dir.display()
                                        )
                                        .into(),
                                    );
                                }
                                Err(err) => {
                                    ui.set_status_text(format!("Folder open error: {err}").into());
                                }
                            }
                        });
                    }
                });
            });
        }

        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_copy_current_to_clipboard(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let res = {
                    let s = st.borrow();
                    if let Some(entry) = s.engine.entries.get(s.active_entry)
                        && let Some(md_text) = entry.markdown_plain_text()
                    {
                        s.clipboard
                            .set_text(&md_text)
                            .map(|()| "Copied Markdown text to clipboard".to_string())
                    } else if let Some(ref frame) = s.last_rendered_frame {
                        s.clipboard
                            .set_rgba_image(
                                frame.width as usize,
                                frame.height as usize,
                                &frame.pixels,
                            )
                            .map(|()| {
                                format!(
                                    "Copied {}x{} image to clipboard",
                                    frame.width, frame.height
                                )
                            })
                    } else {
                        Err(desktop_integration::clipboard::ClipboardError::OperationFailed(
                            "No active frame to copy".into(),
                        ))
                    }
                };
                match res {
                    Ok(msg) => ui.set_status_text(msg.into()),
                    Err(e) => ui.set_status_text(format!("Clipboard error: {e}").into()),
                }
            });
        }

        {
            let ui_w = ui.as_weak();
            ui.on_toggle_fullscreen(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let next = !ui.get_fullscreen();
                ui.set_fullscreen(next);
                ui.window().set_fullscreen(next);
            });
        }

        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_open_shortcuts(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                Self::sync_shortcut_items(&ui, &st.borrow().commands);
                ui.set_command_palette_open(false);
                ui.set_about_open(false);
                ui.set_shortcut_overlay_open(true);
                ui.invoke_focus_shortcut_overlay();
            });
        }
        {
            let st = state.clone();
            ui.on_pane_layout_changed(move |key, width_px| {
                let mut s = st.borrow_mut();
                let (min_px, max_px) = match key.as_str() {
                    "left" => (160.0, 440.0),
                    "right" => (200.0, 520.0),
                    _ => (160.0, 520.0),
                };
                s.settings
                    .set_pane_width(key.as_str(), width_px, min_px, max_px);
                let _ = save_settings_atomic(&s.settings_path, &s.settings);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_close_confirm_discard(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                ui.set_close_confirm_open(false);
                Self::persist_layout_settings(&ui, &st);
                let _ = ui.hide();
            });
        }
        {
            let ui_w = ui.as_weak();
            ui.on_close_confirm_cancel(move || {
                if let Some(ui) = ui_w.upgrade() {
                    ui.set_close_confirm_open(false);
                    ui.invoke_focus_root();
                }
            });
        }

        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_select_filter(move |filter| {
                let Some(ui) = ui_w.upgrade() else { return };
                st.borrow_mut().active_filter = filter.to_string();
                ui.set_active_filter(filter);
                Self::refresh_media_list(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_update_library_search(move |q| {
                let Some(ui) = ui_w.upgrade() else { return };
                st.borrow_mut().library_search = q.to_string();
                Self::refresh_media_list(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_set_library_sort(move |mode| {
                let Some(ui) = ui_w.upgrade() else { return };
                st.borrow_mut().library_sort = mode.to_string();
                ui.set_library_sort_mode(mode);
                Self::refresh_media_list(&ui, &st);
            });
        }

        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_select_media(move |idx| {
                let Some(ui) = ui_w.upgrade() else { return };
                if idx < 0 {
                    return;
                }
                let valid = {
                    let mut s = st.borrow_mut();
                    let u = idx as usize;
                    if u < s.engine.entries.len() {
                        s.active_entry = u;
                        true
                    } else {
                        false
                    }
                };
                if valid {
                    Self::reset_viewport_for_switch(&ui, &st);
                }
                Self::refresh_media_list(&ui, &st);
                Self::render_current(&ui, &st, true);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_prev_media(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let target = {
                    let s = st.borrow();
                    if s.visible_entry_indices.is_empty() {
                        None
                    } else if let Some(pos) = s
                        .visible_entry_indices
                        .iter()
                        .position(|&i| i == s.active_entry)
                    {
                        if pos > 0 {
                            Some(s.visible_entry_indices[pos - 1])
                        } else {
                            None
                        }
                    } else {
                        s.visible_entry_indices.first().copied()
                    }
                };
                if let Some(idx) = target {
                    ui.invoke_select_media(idx as i32);
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_next_media(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let target = {
                    let s = st.borrow();
                    if s.visible_entry_indices.is_empty() {
                        None
                    } else if let Some(pos) = s
                        .visible_entry_indices
                        .iter()
                        .position(|&i| i == s.active_entry)
                    {
                        if pos + 1 < s.visible_entry_indices.len() {
                            Some(s.visible_entry_indices[pos + 1])
                        } else {
                            None
                        }
                    } else {
                        s.visible_entry_indices.first().copied()
                    }
                };
                if let Some(idx) = target {
                    ui.invoke_select_media(idx as i32);
                }
            });
        }

        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_select_page(move |idx| {
                let Some(ui) = ui_w.upgrade() else { return };
                if idx < 0 {
                    return;
                }
                {
                    let mut s = st.borrow_mut();
                    let max_idx = s
                        .engine
                        .entries
                        .get(s.active_entry)
                        .map(|e| e.item_count().saturating_sub(1))
                        .unwrap_or(0);
                    s.current_page = (idx as usize).min(max_idx);
                }
                Self::render_current(&ui, &st, true);
            });
        }

        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_jump_to_page(move |text| {
                let Some(ui) = ui_w.upgrade() else { return };
                if let Ok(page_1based) = text.trim().parse::<usize>() {
                    let target = page_1based.saturating_sub(1);
                    let max_idx = st
                        .borrow()
                        .engine
                        .entries
                        .get(st.borrow().active_entry)
                        .map(|e| e.item_count().saturating_sub(1))
                        .unwrap_or(0);
                    st.borrow_mut().current_page = target.min(max_idx);
                    Self::render_current(&ui, &st, true);
                } else {
                    let cur = st.borrow().current_page + 1;
                    ui.set_page_jump_input(cur.to_string().into());
                }
            });
        }

        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_prev_page(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    if s.current_page > 0 {
                        s.current_page -= 1;
                    }
                }
                Self::render_current(&ui, &st, true);
            });
        }

        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_next_page(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let max_idx = s
                        .engine
                        .entries
                        .get(s.active_entry)
                        .map(|e| e.item_count().saturating_sub(1))
                        .unwrap_or(0);
                    if s.current_page < max_idx {
                        s.current_page += 1;
                    }
                }
                Self::render_current(&ui, &st, true);
            });
        }

        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_set_zoom(move |z| {
                let Some(ui) = ui_w.upgrade() else { return };
                let clamped = z.clamp(0.25, 8.0);
                let (is_pdf, has_async) = {
                    let mut s = st.borrow_mut();
                    s.zoom_scale = clamped;
                    let pdf = s
                        .engine
                        .entries
                        .get(s.active_entry)
                        .is_some_and(|e| e.kind == MediaKind::Pdf);
                    (pdf, s.tokio_handle.is_some())
                };
                ui.set_zoom_scale(clamped);
                if is_pdf {
                    if has_async {
                        // 120ms debounce so rapid wheel zoom does not flood the PDF worker pool
                        let st2 = st.clone();
                        let ui_w2 = ui_w.clone();
                        st.borrow_mut().pdf_zoom_timer.start(
                            TimerMode::SingleShot,
                            Duration::from_millis(120),
                            move || {
                                if let Some(ui) = ui_w2.upgrade() {
                                    Self::render_current(&ui, &st2, true);
                                }
                            },
                        );
                    } else {
                        // Headless test mode: synchronous immediate rasterize
                        Self::render_current(&ui, &st, false);
                    }
                }
            });
        }

        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_fit_width(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                st.borrow_mut().zoom_scale = 1.0;
                ui.set_zoom_scale(1.0);
                ui.set_pan_x(0.0);
                ui.set_pan_y(0.0);
                Self::render_current(&ui, &st, false);
            });
        }

        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_set_fit_mode(move |mode| {
                let Some(ui) = ui_w.upgrade() else { return };
                let vw = (ui.get_actual_viewport_width() - 24.0).max(320.0);
                let vh = (ui.get_actual_viewport_height() - 24.0).max(240.0);
                let base_w = ui.get_base_img_width().max(1.0);
                let base_h = ui.get_base_img_height().max(1.0);
                let target_zoom = match mode.as_str() {
                    "width" => (vw / base_w).clamp(0.25, 8.0),
                    "height" => (vh / base_h).clamp(0.25, 8.0),
                    "actual" => {
                        let s = st.borrow();
                        if let Some(ref f) = s.last_rendered_frame {
                            let logical_w = (f.width.max(1) as f32) / s.last_rendered_scale_div.max(0.25);
                            (logical_w / base_w).clamp(0.25, 8.0)
                        } else {
                            1.0
                        }
                    }
                    _ => 1.0,
                };
                st.borrow_mut().zoom_scale = target_zoom;
                ui.set_zoom_scale(target_zoom);
                ui.set_pan_x(0.0);
                ui.set_pan_y(0.0);
                let is_pdf = st.borrow().last_rendered_is_pdf;
                if is_pdf {
                    Self::render_current(&ui, &st, true);
                }
            });
        }

        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_rotate_cw(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let is_md = {
                    let s = st.borrow();
                    s.engine
                        .entries
                        .get(s.active_entry)
                        .is_some_and(|e| e.kind == MediaKind::Markdown)
                };
                if is_md {
                    return;
                }
                {
                    let mut s = st.borrow_mut();
                    s.rotation_deg = (s.rotation_deg + 90) % 360;
                }
                Self::render_current(&ui, &st, true);
            });
        }

        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_clear_cache(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                st.borrow_mut().engine.cache.clear();
                Self::sync_cache_stats(&ui, &st.borrow());
                ui.set_status_text("LRU frame cache cleared".into());
            });
        }

        // Video transport callbacks
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_video_toggle_play(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let (now_playing, rewound) = {
                    let mut s = st.borrow_mut();
                    s.video_playing = !s.video_playing;
                    let mut rewound = false;
                    if s.video_playing {
                        let count = s
                            .engine
                            .entries
                            .get(s.active_entry)
                            .map(|e| e.item_count())
                            .unwrap_or(1)
                            .max(1);
                        if s.current_page + 1 >= count {
                            s.current_page = 0;
                            rewound = true;
                        }
                    }
                    (s.video_playing, rewound)
                };
                ui.set_video_playing(now_playing);
                if rewound {
                    Self::render_current(&ui, &st, false);
                }
                if now_playing {
                    Self::schedule_next_video_tick(&ui, &st);
                } else {
                    st.borrow_mut().playback_timer.stop();
                }
            });
        }

        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_video_jump_start(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                st.borrow_mut().current_page = 0;
                Self::render_current(&ui, &st, false);
            });
        }

        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_video_step_back(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    s.current_page = s.current_page.saturating_sub(1);
                }
                Self::render_current(&ui, &st, false);
            });
        }

        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_video_step_forward(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let max_idx = s
                        .engine
                        .entries
                        .get(s.active_entry)
                        .map(|e| e.item_count().saturating_sub(1))
                        .unwrap_or(0);
                    s.current_page = (s.current_page + 1).min(max_idx);
                }
                Self::render_current(&ui, &st, false);
            });
        }

        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_video_jump_end(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let max_idx = s
                        .engine
                        .entries
                        .get(s.active_entry)
                        .map(|e| e.item_count().saturating_sub(1))
                        .unwrap_or(0);
                    s.current_page = max_idx;
                }
                Self::render_current(&ui, &st, false);
            });
        }

        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_video_seek_ratio(move |ratio| {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let max_idx = s
                        .engine
                        .entries
                        .get(s.active_entry)
                        .map(|e| e.item_count().saturating_sub(1))
                        .unwrap_or(0);
                    s.current_page =
                        ((ratio.clamp(0.0, 1.0) * max_idx as f32).round() as usize).min(max_idx);
                }
                Self::render_current(&ui, &st, false);
            });
        }

        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_video_cycle_speed(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let (spd, playing) = {
                    let mut s = st.borrow_mut();
                    s.video_speed = if (s.video_speed - 1.0).abs() < 0.05 {
                        2.0
                    } else if (s.video_speed - 2.0).abs() < 0.05 {
                        0.5
                    } else {
                        1.0
                    };
                    (s.video_speed, s.video_playing)
                };
                ui.set_video_speed_label(format!("{spd:.1}x").into());
                if playing {
                    Self::schedule_next_video_tick(&ui, &st);
                }
            });
        }

        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_video_toggle_loop(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let looping = {
                    let mut s = st.borrow_mut();
                    s.video_looping = !s.video_looping;
                    s.video_looping
                };
                ui.set_video_looping(looping);
            });
        }

        // Command palette
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_update_command_query(move |q| {
                let Some(ui) = ui_w.upgrade() else { return };
                Self::refresh_command_list(&ui, &st, q.as_str());
            });
        }

        {
            let ui_w = ui.as_weak();
            ui.on_execute_command_index(move |idx| {
                let Some(ui) = ui_w.upgrade() else { return };
                if idx < 0 {
                    return;
                }
                let items = ui.get_command_items();
                if let Some(found) = items.row_data(idx as usize) {
                    ui.invoke_execute_command(found.id);
                }
            });
        }

        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_execute_command(move |id| {
                let Some(ui) = ui_w.upgrade() else { return };
                st.borrow_mut().commands.record_used(id.as_str());
                Self::refresh_command_list(&ui, &st, ui.get_command_query().as_str());
                match id.as_str() {
                    "open-file" => ui.invoke_open_file_dialog(),
                    "open-folder" => ui.invoke_open_folder_dialog(),
                    "copy-clipboard" => ui.invoke_copy_current_to_clipboard(),
                    "mode-pdf" => ui.invoke_select_media(0),
                    "mode-image" => ui.invoke_select_media(1),
                    "mode-md" => ui.invoke_select_media(2),
                    "mode-video" => ui.invoke_select_media(3),
                    "rotate-cw" => ui.invoke_rotate_cw(),
                    "fit-width" => ui.invoke_fit_width(),
                    "fit-actual" => ui.invoke_set_fit_mode("actual".into()),
                    "toggle-fullscreen" => ui.invoke_toggle_fullscreen(),
                    "clear-cache" => ui.invoke_clear_cache(),
                    "toggle-theme" => ui.invoke_toggle_theme(),
                    "toggle-locale" => ui.invoke_toggle_locale(),
                    "about" => ui.set_about_open(true),
                    _ => {}
                }
            });
        }
    }

    /// Schedule next video/GIF frame respecting per-frame GIF `delays_ms`.
    fn schedule_next_video_tick(ui: &OmniViewerWindow, state: &Rc<RefCell<ViewerState>>) {
        let delay_ms = {
            let s = state.borrow();
            let base_ms = match s.engine.entries.get(s.active_entry).map(|e| &e.payload) {
                Some(MediaPayload::ProceduralVideo { fps, .. }) => 1000.0 / fps.max(1.0),
                Some(MediaPayload::AnimatedGif { delays_ms, fps, .. }) => delays_ms
                    .get(s.current_page)
                    .copied()
                    .map(|d| d as f64)
                    .unwrap_or(1000.0 / fps.max(1.0)),
                _ => 33.0,
            };
            ((base_ms / s.video_speed.max(0.1) as f64).round() as u64).clamp(16, 2000)
        };

        let st = state.clone();
        let ui_w = ui.as_weak();
        state.borrow_mut().playback_timer.start(
            TimerMode::SingleShot,
            Duration::from_millis(delay_ms),
            move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let stop_now = {
                    let mut s = st.borrow_mut();
                    if !s.video_playing {
                        return;
                    }
                    let count = s
                        .engine
                        .entries
                        .get(s.active_entry)
                        .map(|e| e.item_count())
                        .unwrap_or(1)
                        .max(1);
                    if s.current_page + 1 < count {
                        s.current_page += 1;
                        false
                    } else if s.video_looping {
                        s.current_page = 0;
                        false
                    } else {
                        s.video_playing = false;
                        true
                    }
                };
                if stop_now {
                    ui.set_video_playing(false);
                } else {
                    Self::render_current(&ui, &st, false);
                    if st.borrow().video_playing {
                        Self::schedule_next_video_tick(&ui, &st);
                    }
                }
            },
        );
    }

    fn refresh_command_list(ui: &OmniViewerWindow, state: &Rc<RefCell<ViewerState>>, query: &str) {
        let s = state.borrow();
        let items: Vec<CommandPaletteItem> = s
            .commands
            .search(query)
            .into_iter()
            .take(20)
            .map(|c| CommandPaletteItem {
                id: c.id.into(),
                title: c.title.into(),
                category: c.category.into(),
                shortcut: c.shortcut.into(),
                description: c.description.into(),
            })
            .collect();
        ui.set_command_items(ModelRc::new(VecModel::from(items)));
    }

    fn refresh_media_list(ui: &OmniViewerWindow, state: &Rc<RefCell<ViewerState>>) {
        let items: Vec<MediaListItem> = {
            let mut s = state.borrow_mut();
            let q_lower = s.library_search.trim().to_lowercase();
            let filter = s.active_filter.clone();
            let sort_mode = s.library_sort.clone();
            let mut matched: Vec<usize> = s
                .engine
                .entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| {
                    if filter != "ALL" && entry.kind.badge() != filter {
                        return false;
                    }
                    if !q_lower.is_empty() && !entry.title.to_lowercase().contains(&q_lower) {
                        return false;
                    }
                    true
                })
                .map(|(idx, _)| idx)
                .collect();

            match sort_mode.as_str() {
                "size" => matched.sort_by(|&a, &b| {
                    s.engine.entries[b]
                        .file_size_bytes
                        .cmp(&s.engine.entries[a].file_size_bytes)
                }),
                "type" => matched.sort_by(|&a, &b| {
                    s.engine.entries[a]
                        .kind
                        .badge()
                        .cmp(s.engine.entries[b].kind.badge())
                        .then_with(|| {
                            s.engine.entries[a]
                                .title
                                .to_lowercase()
                                .cmp(&s.engine.entries[b].title.to_lowercase())
                        })
                }),
                _ => {
                    // Keep natural order for sample items when search is empty, or alphabetical on sort
                    if !q_lower.is_empty() || s.engine.entries.len() > 4 {
                        matched.sort_by(|&a, &b| {
                            s.engine.entries[a]
                                .title
                                .to_lowercase()
                                .cmp(&s.engine.entries[b].title.to_lowercase())
                        });
                    }
                }
            }

            s.visible_entry_indices = matched.clone();
            matched
                .into_iter()
                .map(|idx| {
                    let entry = &s.engine.entries[idx];
                    let subtitle = match &entry.payload {
                        MediaPayload::LazyFile { format_label, .. } => format!(
                            "{format_label} ({:.1} KiB, lazy)",
                            entry.file_size_bytes as f64 / 1024.0
                        ),
                        MediaPayload::Pdf { page_count, .. } => format!("{page_count} pages"),
                        MediaPayload::Image { format_label, .. } => format!("{format_label} image"),
                        MediaPayload::Markdown { blocks, .. } => format!("{} blocks", blocks.len()),
                        MediaPayload::ProceduralVideo {
                            frame_count, fps, ..
                        } => format!("{frame_count} frames @ {fps:.0}fps"),
                        MediaPayload::AnimatedGif { frames, fps, .. } => {
                            format!("{} frames @ {fps:.0}fps", frames.len())
                        }
                    };
                    MediaListItem {
                        entry_index: idx as i32,
                        title: entry.title.clone().into(),
                        badge: entry.kind.badge().into(),
                        subtitle: subtitle.into(),
                        selected: idx == s.active_entry,
                    }
                })
                .collect()
        };
        ui.set_media_items(ModelRc::new(VecModel::from(items)));
    }

    fn render_current(ui: &OmniViewerWindow, state: &Rc<RefCell<ViewerState>>, allow_async: bool) {
        // Materialize lazy folder entry if needed (off-thread when Tokio runtime available & allowed)
        let lazy_info = {
            let s = state.borrow();
            s.engine.entries.get(s.active_entry).and_then(|e| {
                if let MediaPayload::LazyFile { path, .. } = &e.payload {
                    Some((s.active_entry, path.clone(), s.tokio_handle.clone(), s.decode_gen.clone()))
                } else {
                    None
                }
            })
        };
        if let Some((entry_idx, path, handle_opt, gen_arc)) = lazy_info {
            if allow_async && let Some(handle) = handle_opt {
                let generation = gen_arc.fetch_add(1, Ordering::SeqCst) + 1;
                let ui_w = ui.as_weak();
                ui.set_status_text(format!("Loading {}...", path.display()).into());
                handle.spawn_blocking(move || {
                    let res = materialize_file_payload(&path);
                    if gen_arc.load(Ordering::SeqCst) != generation {
                        return;
                    }
                    let _ = slint::invoke_from_event_loop(move || {
                        if gen_arc.load(Ordering::SeqCst) != generation {
                            return;
                        }
                        let Some(ui) = ui_w.upgrade() else { return };
                        let Some(st_rc) = ACTIVE_VIEWER_STATE
                            .with(|slot| slot.borrow().as_ref().and_then(Weak::upgrade))
                        else {
                            return;
                        };
                        match res {
                            Ok((kind, payload, size)) => {
                                if let Some(entry) = st_rc.borrow_mut().engine.entries.get_mut(entry_idx) {
                                    entry.kind = kind;
                                    entry.payload = payload;
                                    entry.file_size_bytes = size;
                                }
                                Self::refresh_media_list(&ui, &st_rc);
                                Self::render_current(&ui, &st_rc, true);
                            }
                            Err(e) => ui.set_status_text(format!("Load error: {e}").into()),
                        }
                    });
                });
                return;
            } else {
                let res = state.borrow_mut().engine.ensure_materialized(entry_idx);
                if let Err(e) = res {
                    ui.set_status_text(format!("Load error: {e}").into());
                    return;
                }
                Self::refresh_media_list(ui, state);
            }
        }

        let (entry_opt, page_idx, zoom, rot, tokio_handle, gen_arc) = {
            let s = state.borrow();
            (
                s.engine.entries.get(s.active_entry).cloned(),
                s.current_page,
                s.zoom_scale,
                s.rotation_deg,
                s.tokio_handle.clone(),
                s.decode_gen.clone(),
            )
        };

        // Invalidate any in-flight async render immediately on every view update
        let current_gen = gen_arc.fetch_add(1, Ordering::SeqCst) + 1;

        let Some(entry) = entry_opt else { return };
        ui.set_active_title(entry.title.clone().into());
        ui.set_rotation_deg(rot as i32);
        ui.set_current_page(page_idx as i32);
        ui.set_page_jump_input((page_idx + 1).to_string().into());
        ui.set_total_pages(entry.item_count().max(1) as i32);
        ui.set_meta_filesize(format!("{:.1} KiB", entry.file_size_bytes as f64 / 1024.0).into());

        // Virtualized O(1) thumbnail strip (no 60-item cap!)
        {
            let mut s = state.borrow_mut();
            let thumb_count = entry.item_count();
            if s.thumbs_entry_id != entry.id || s.thumbs_model.row_count() != thumb_count {
                s.thumbs_model.reset(thumb_count, entry.kind, page_idx);
                s.thumbs_entry_id = entry.id.clone();
            } else {
                s.thumbs_model.set_selected(page_idx);
            }
        }

        match &entry.payload {
            MediaPayload::Markdown { blocks, .. } => {
                ui.set_active_mode("markdown".into());
                ui.set_meta_format("Markdown (pulldown-cmark 0.13)".into());
                ui.set_meta_dimensions(format!("{} structured blocks", blocks.len()).into());
                ui.set_meta_decode_ms("Instant virtualized ListView".into());
                ui.set_histogram_bars(ModelRc::new(VecModel::default()));
                {
                    let mut s = state.borrow_mut();
                    s.last_rendered_frame = None;
                    s.last_rendered_is_pdf = false;
                    s.last_hist_key = None;
                }
                let need_rebuild = state.borrow().md_entry_id != entry.id;
                if need_rebuild {
                    let md_items: Vec<MarkdownBlockItem> = blocks
                        .iter()
                        .map(|b| MarkdownBlockItem {
                            kind: b.kind.clone().into(),
                            text: b.text.clone().into(),
                            level: b.level,
                        })
                        .collect();
                    ui.set_markdown_blocks(ModelRc::new(VecModel::from(md_items)));
                    state.borrow_mut().md_entry_id = entry.id.clone();
                    ui.set_md_scroll_y(0.0);
                } else {
                    ui.set_md_scroll_y(-(page_idx as f32 * 44.0));
                }
                ui.set_status_text(
                    format!(
                        "Markdown: {} (block {} / {})",
                        entry.title,
                        page_idx + 1,
                        blocks.len().max(1)
                    )
                    .into(),
                );
                Self::sync_cache_stats(ui, &state.borrow());
                return;
            }
            MediaPayload::LazyFile { .. } => return,
            MediaPayload::Pdf { .. } => {
                ui.set_active_mode("pdf".into());
                ui.set_meta_format("PDF (hayro 0.9 pure-Rust)".into());
            }
            MediaPayload::Image { format_label, .. } => {
                ui.set_active_mode("image".into());
                ui.set_meta_format(format!("Image ({format_label})").into());
            }
            MediaPayload::ProceduralVideo {
                frame_count, fps, ..
            } => {
                ui.set_active_mode("video".into());
                ui.set_meta_format(format!("Video ({fps:.0} FPS)").into());
                let ratio = if *frame_count > 1 {
                    page_idx as f32 / (*frame_count - 1) as f32
                } else {
                    0.0
                };
                ui.set_video_ratio(ratio);
                ui.set_video_current_tc(format_timecode(page_idx as f64 / *fps, *fps).into());
                ui.set_video_total_tc(format_timecode(*frame_count as f64 / *fps, *fps).into());
            }
            MediaPayload::AnimatedGif { frames, fps, .. } => {
                ui.set_active_mode("video".into());
                ui.set_meta_format(format!("Animated GIF ({fps:.0} FPS)").into());
                let count = frames.len().max(1);
                let ratio = if count > 1 {
                    page_idx as f32 / (count - 1) as f32
                } else {
                    0.0
                };
                ui.set_video_ratio(ratio);
                ui.set_video_current_tc(format_timecode(page_idx as f64 / *fps, *fps).into());
                ui.set_video_total_tc(format_timecode(count as f64 / *fps, *fps).into());
            }
        }

        // HiDPI-aware raster scale for PDFs; 1.0x for raster images/video.
        let hidpi = ui.window().scale_factor().clamp(1.0, 3.0);
        let raster_scale = if entry.kind == MediaKind::Pdf {
            ((zoom * hidpi * 4.0).round() / 4.0).clamp(0.5, 4.0)
        } else {
            1.0
        };
        let scale_div = if entry.kind == MediaKind::Pdf {
            (raster_scale / hidpi).max(0.25)
        } else {
            1.0
        };

        // Check cache first
        let scale_pct = ((raster_scale * 100.0).round() as u16).clamp(25, 400);
        let cache_key = FrameCacheKey {
            doc_id: entry.id.clone(),
            index: page_idx,
            scale_pct,
            rotation_deg: rot % 360,
        };
        let cached_hit = state.borrow_mut().engine.cache.get(&cache_key).cloned();
        if let Some(hit) = cached_hit {
            Self::apply_frame_to_ui(
                ui,
                state,
                &entry.id,
                page_idx,
                rot,
                &hit,
                true,
                entry.kind == MediaKind::Pdf,
                zoom,
                scale_div,
            );
            Self::sync_cache_stats(ui, &state.borrow());
            if entry.kind == MediaKind::Pdf {
                Self::prefetch_next_pdf_page(&entry, page_idx, raster_scale, rot, &tokio_handle, state);
            }
            return;
        }

        // Async off-thread rendering for PDF and Image (including rotation) when Tokio runtime is present
        if allow_async
            && matches!(entry.kind, MediaKind::Pdf | MediaKind::Image)
            && let Some(handle) = tokio_handle.clone()
        {
            let generation = current_gen;
            let gen_check = gen_arc.clone();
            let ui_w = ui.as_weak();
            let is_pdf = entry.kind == MediaKind::Pdf;
            let entry_clone = entry.clone();
            let handle_for_prefetch = Some(handle.clone());
            ui.set_status_text(
                if is_pdf {
                    format!("Rasterizing PDF page {}...", page_idx + 1)
                } else {
                    format!("Decoding {}...", entry.title)
                }
                .into(),
            );
            handle.spawn_blocking(move || {
                let res = render_entry_uncached(&entry_clone, page_idx, raster_scale, rot);
                if gen_check.load(Ordering::SeqCst) != generation {
                    return;
                }
                let _ = slint::invoke_from_event_loop(move || {
                    if gen_check.load(Ordering::SeqCst) != generation {
                        return;
                    }
                    if let Some(ui) = ui_w.upgrade() {
                        match res {
                            Ok(frame) => {
                                ACTIVE_VIEWER_STATE.with(|slot| {
                                    if let Some(st_rc) =
                                        slot.borrow().as_ref().and_then(Weak::upgrade)
                                    {
                                        let bytes = frame.pixels.len();
                                        {
                                            let mut s = st_rc.borrow_mut();
                                            s.engine.cache.insert(cache_key, frame.clone(), bytes);
                                        }
                                        Self::apply_frame_to_ui(
                                            &ui,
                                            &st_rc,
                                            &entry_clone.id,
                                            page_idx,
                                            rot,
                                            &frame,
                                            false,
                                            is_pdf,
                                            zoom,
                                            scale_div,
                                        );
                                        Self::sync_cache_stats(&ui, &st_rc.borrow());
                                        if is_pdf {
                                            Self::prefetch_next_pdf_page(
                                                &entry_clone,
                                                page_idx,
                                                raster_scale,
                                                rot,
                                                &handle_for_prefetch,
                                                &st_rc,
                                            );
                                        }
                                    }
                                });
                            }
                            Err(err) => {
                                ui.set_status_text(format!("Render error: {err}").into());
                            }
                        }
                    }
                });
            });
            return;
        }

        // Synchronous path (fast cache fill / snapshots / tests / video frame)
        let active_entry = state.borrow().active_entry;
        let res = state
            .borrow_mut()
            .engine
            .render_or_cached(active_entry, page_idx, raster_scale, rot);
        match res {
            Ok((frame, from_cache)) => {
                Self::apply_frame_to_ui(
                    ui,
                    state,
                    &entry.id,
                    page_idx,
                    rot,
                    &frame,
                    from_cache,
                    entry.kind == MediaKind::Pdf,
                    zoom,
                    scale_div,
                );
                Self::sync_cache_stats(ui, &state.borrow());
            }
            Err(err) => {
                ui.set_status_text(format!("Render error: {err}").into());
            }
        }
    }

    fn prefetch_next_pdf_page(
        entry: &crate::media_engine::MediaEntry,
        page_idx: usize,
        raster_scale: f32,
        rot: u16,
        tokio_handle: &Option<tokio::runtime::Handle>,
        state: &Rc<RefCell<ViewerState>>,
    ) {
        let Some(handle) = tokio_handle else { return };
        let next_page = page_idx + 1;
        if next_page >= entry.item_count() {
            return;
        }
        let scale_pct = ((raster_scale * 100.0).round() as u16).clamp(25, 400);
        let key = FrameCacheKey {
            doc_id: entry.id.clone(),
            index: next_page,
            scale_pct,
            rotation_deg: rot % 360,
        };
        if state.borrow_mut().engine.cache.get(&key).is_some() {
            return;
        }
        let entry_clone = entry.clone();
        handle.spawn_blocking(move || {
            if let Ok(frame) = render_entry_uncached(&entry_clone, next_page, raster_scale, rot) {
                let _ = slint::invoke_from_event_loop(move || {
                    ACTIVE_VIEWER_STATE.with(|slot| {
                        if let Some(st_rc) = slot.borrow().as_ref().and_then(Weak::upgrade) {
                            let bytes = frame.pixels.len();
                            st_rc.borrow_mut().engine.cache.insert(key, frame, bytes);
                        }
                    });
                });
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_frame_to_ui(
        ui: &OmniViewerWindow,
        state: &Rc<RefCell<ViewerState>>,
        doc_id: &str,
        page_idx: usize,
        rot: u16,
        frame: &RgbaFrame,
        from_cache: bool,
        is_pdf: bool,
        zoom: f32,
        scale_div: f32,
    ) {
        let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(frame.width, frame.height);
        buf.make_mut_bytes().copy_from_slice(&frame.pixels);
        ui.set_viewport_image(Image::from_rgba8(buf));
        ui.set_has_viewport_image(true);

        // Provide logical frame size; main.slint reactively fits base-img-width/height to actual viewport
        let fw = (frame.width.max(1) as f32) / scale_div.max(0.25);
        let fh = (frame.height.max(1) as f32) / scale_div.max(0.25);
        ui.set_frame_logical_w(fw);
        ui.set_frame_logical_h(fh);
        if is_pdf {
            ui.set_zoom_scale(zoom);
        }

        ui.set_meta_dimensions(format!("{} x {} px", frame.width, frame.height).into());
        let src_tag = if from_cache { "LRU HIT" } else { "DECODED" };
        ui.set_meta_decode_ms(format!("{src_tag}: {:.2} ms", frame.decode_ms).into());
        ui.set_viewport_badge(
            format!(
                "{}x{} | {} ({:.1} ms)",
                frame.width, frame.height, src_tag, frame.decode_ms
            )
            .into(),
        );
        ui.set_status_text(
            format!(
                "Displayed {}x{} ({src_tag}, {:.2} ms)",
                frame.width, frame.height, frame.decode_ms
            )
            .into(),
        );

        let hist_key = (doc_id.to_string(), page_idx, rot % 360);
        let need_hist = {
            let mut s = state.borrow_mut();
            s.last_rendered_frame = Some(frame.clone());
            s.last_rendered_is_pdf = is_pdf;
            s.last_rendered_scale_div = scale_div;
            if s.last_hist_key.as_ref() != Some(&hist_key) {
                s.last_hist_key = Some(hist_key);
                true
            } else {
                false
            }
        };

        if need_hist {
            let hist = compute_luma_histogram(frame);
            let max_bin = hist.bins.iter().copied().max().unwrap_or(1).max(1) as f32;
            let bars: Vec<BarChartItem> = hist
                .bins
                .iter()
                .enumerate()
                .map(|(i, &count)| BarChartItem {
                    label: SharedString::from(format!("L{i}")),
                    ratio: count as f32 / max_bin,
                    value_text: SharedString::from(format!("{count}")),
                })
                .collect();
            ui.set_histogram_bars(ModelRc::new(VecModel::from(bars)));
        }
    }

    fn sync_cache_stats(ui: &OmniViewerWindow, state: &ViewerState) {
        let stats = state.engine.cache_stats();
        let used_mib = stats.used_bytes as f64 / (1024.0 * 1024.0);
        let max_mib = stats.max_bytes as f64 / (1024.0 * 1024.0);
        ui.set_cache_usage_text(
            format!(
                "LRU: {} items | {used_mib:.2} / {max_mib:.0} MiB",
                stats.entries
            )
            .into(),
        );
        ui.set_cache_ratio_text(
            format!(
                "Hits: {} | Misses: {} | Evictions: {} ({:.0}%)",
                stats.hits,
                stats.misses,
                stats.evictions,
                stats.hit_ratio() * 100.0
            )
            .into(),
        );
    }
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
