use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use app_core::lru_cache::ByteBudgetLruCache;
use app_core::settings::{
    AppSettings, ThemeMode, default_monospace_font_family, load_settings, save_settings_atomic,
};
use desktop_integration::diagnostics::DiagnosticLogger;
use slint::{
    CloseRequestResponse, Color, ComponentHandle, Global, Image, LogicalSize, Model, ModelRc,
    Rgba8Pixel, SharedPixelBuffer, SharedString, Timer, TimerMode, VecModel,
};
use ui_kit::command_registry::{CommandEntry, CommandRegistry};
use ui_kit::timeline_state::{
    ColorGrade, GradePreset, TimelineClip, TimelineState, TrackKind, TransitionKind,
    format_timecode,
};
use ui_kit::undo_stack::UndoStack;

use crate::compositor::{
    ComposedFrame, ImageSource, build_sample_timeline, compose_frame_with_media,
    compute_audio_vu_with_media, generate_waveform_peaks,
};
use crate::exporter::{
    FfmpegBridge, export_animated_gif_range, export_mp4_via_ffmpeg_range,
    export_png_sequence_range, export_wav_mixdown_range,
};
use crate::media_io::{
    AudioSource, VideoSource, decode_gif_video, decode_video_proxy_via_ffmpeg, decode_wav_bytes,
    make_rgba_thumbnail,
};
use crate::project::{ProjectMediaAsset, SlprojDocument};
use crate::{
    CommandPaletteItem, MediaBinItem, RulerTickItem, ShortcutRowItem, TimelineClipItem,
    TimelineMarkerItem, TimelineTrackItem, UiTokens, VideoStudioWindow,
};

const INSPECTOR_UNDO_COALESCE: Duration = Duration::from_millis(800);

thread_local! {
    static ACTIVE_VS_STATE: RefCell<Option<Weak<RefCell<NleState>>>> = const { RefCell::new(None) };
}

#[cfg(feature = "wgpu-preview")]
use crate::wgpu_preview::GpuPreviewParams;

pub struct VideoStudioServices {
    pub settings_path: PathBuf,
    pub logger: DiagnosticLogger,
    pub tokio_handle: Option<tokio::runtime::Handle>,
    #[cfg(feature = "wgpu-preview")]
    pub gpu_params: Option<Arc<std::sync::Mutex<GpuPreviewParams>>>,
}

#[derive(Debug, Clone)]
enum ClipDragMode {
    Move {
        track_id: usize,
        clip_id: u64,
        drag_offset_px: f32,
    },
    TrimLeft {
        track_id: usize,
        clip_id: u64,
        start_mouse_x: f32,
        orig_start_sec: f64,
    },
    TrimRight {
        track_id: usize,
        clip_id: u64,
        start_mouse_x: f32,
        orig_end_sec: f64,
    },
    Pan {
        start_mouse_x: f32,
        orig_scroll_x_sec: f64,
    },
}

struct ClipDragSession {
    mode: ClipDragMode,
    before: TimelineState,
    moved_any: bool,
}

struct NleState {
    timeline: TimelineState,
    tracks_model: Rc<VecModel<TimelineTrackItem>>,
    media_bin_model: Rc<VecModel<MediaBinItem>>,
    active_drag: Option<ClipDragSession>,
    imported: HashMap<String, ImageSource>,
    imported_videos: HashMap<String, VideoSource>,
    imported_audios: HashMap<String, AudioSource>,
    media_assets: Vec<ProjectMediaAsset>,
    frame_cache: ByteBudgetLruCache<u64, ComposedFrame>,
    cache_epoch: u64,
    settings: AppSettings,
    settings_path: PathBuf,
    logger: DiagnosticLogger,
    tokio_handle: Option<tokio::runtime::Handle>,
    playing: bool,
    looping: bool,
    speed: f32,
    playback_last_tick: Option<Instant>,
    undo: UndoStack<TimelineState>,
    dirty: bool,
    project_path: Option<PathBuf>,
    ffplay_child: Option<(Child, PathBuf)>,
    inspector_undo_coalesce: Option<(u64, &'static str, Instant)>,
    commands: CommandRegistry,
    playback_timer: Timer,
    render_cancel: Arc<AtomicBool>,
    suppress_inspector_sync: bool,
    force_close: bool,
    #[cfg(feature = "wgpu-preview")]
    gpu_params: Option<Arc<std::sync::Mutex<GpuPreviewParams>>>,
}

pub struct VideoStudioController {
    state: Rc<RefCell<NleState>>,
}

impl VideoStudioController {
    pub fn attach(ui: &VideoStudioWindow, services: VideoStudioServices) -> Rc<Self> {
        let (mut settings, _warn) = load_settings(&services.settings_path);
        // Default NLE to dark mode if settings file does not exist yet
        if !services.settings_path.exists() {
            settings.theme = ThemeMode::Dark;
        }
        let dark = matches!(settings.theme, ThemeMode::Dark);
        ui.set_dark_mode(dark);
        ui.invoke_apply_color_scheme(dark);
        let init_lang = if settings.language == "en" { "en" } else { "ja" };
        let _ = slint::select_bundled_translation(init_lang);
        ui.set_locale_code(init_lang.into());
        crate::UiI18n::get(ui).set_lang(init_lang.into());

        let ffmpeg = FfmpegBridge::detect();
        ui.set_ffmpeg_available(ffmpeg.available);
        ui.set_ffmpeg_status_text(ffmpeg.status_label.into());
        if ffmpeg.available {
            ui.set_export_format("mp4".into());
        }

        let mut commands = CommandRegistry::new();
        for (id, title, cat, shortcut, desc) in [
            ("play-pause", "Play / Pause Timeline", "Transport", "Space", "Toggle preview playback"),
            ("split", "Split Selected Clip at Playhead", "Edit", "S", "Cut clip at current playhead"),
            ("duplicate", "Duplicate Selected Clip", "Edit", "", "Clone selected clip on track"),
            ("delete", "Delete Selected Clip", "Edit", "Del", "Remove selected clip"),
            ("ripple-delete", "Ripple Delete Selected Clip", "Edit", "Shift+Del", "Delete clip and close gap"),
            ("export-dialog", "Export Settings (MP4 / GIF / PNG / WAV)", "Export", "", "Configure resolution, FPS and format"),
            ("export-gif", "Export Animated GIF", "Export", "", "Pure-Rust gif 0.14 background export"),
            ("export-png", "Export PNG Sequence", "Export", "", "Numbered RGBA8 PNG frames"),
            ("export-wav", "Export Stereo WAV Audio", "Export", "", "44.1 kHz 16-bit PCM mixdown"),
            ("undo", "Undo Timeline Edit", "Edit", "Ctrl+Z", "Revert last timeline change"),
            ("redo", "Redo Timeline Edit", "Edit", "Ctrl+Y", "Re-apply undone change"),
            ("toggle-theme", "Toggle Dark / Light Theme", "View", "", "Switch NLE color scheme"),
            ("toggle-locale", "Switch Language (JA / EN)", "View", "", "Toggle Slint @tr locale"),
            ("about", "About & Slint License", "Help", "", "Show attribution modal"),
        ] {
            commands.register(CommandEntry::new(id, title, cat, shortcut, [title, desc], desc));
        }

        let bin_items = vec![
            MediaBinItem {
                source_id: "scene_cyber".into(),
                label: "Cyber Grid 60fps".into(),
                kind: "Video".into(),
                duration_text: "4.0s".into(),
                meta_text: "Procedural • 4.0s".into(),
                color_swatch: parse_color("#2563eb"),
                thumbnail: Image::default(),
                has_thumbnail: false,
            },
            MediaBinItem {
                source_id: "scene_sunset".into(),
                label: "Sunset Wave".into(),
                kind: "Video".into(),
                duration_text: "4.0s".into(),
                meta_text: "Procedural • 4.0s".into(),
                color_swatch: parse_color("#ea580c"),
                thumbnail: Image::default(),
                has_thumbnail: false,
            },
            MediaBinItem {
                source_id: "scene_aurora".into(),
                label: "Aurora Pulse".into(),
                kind: "Video".into(),
                duration_text: "4.0s".into(),
                meta_text: "Procedural • 4.0s".into(),
                color_swatch: parse_color("#059669"),
                thumbnail: Image::default(),
                has_thumbnail: false,
            },
            MediaBinItem {
                source_id: "scene_pip".into(),
                label: "PiP Scope Overlay".into(),
                kind: "Overlay".into(),
                duration_text: "4.0s".into(),
                meta_text: "PiP • 4.0s".into(),
                color_swatch: parse_color("#7c3aed"),
                thumbnail: Image::default(),
                has_thumbnail: false,
            },
            MediaBinItem {
                source_id: "title".into(),
                label: "Lower-Third Title".into(),
                kind: "Title".into(),
                duration_text: "3.0s".into(),
                meta_text: "Overlay • 3.0s".into(),
                color_swatch: parse_color("#0891b2"),
                thumbnail: Image::default(),
                has_thumbnail: false,
            },
            MediaBinItem {
                source_id: "audio_pad".into(),
                label: "Synth Pad Audio".into(),
                kind: "Audio".into(),
                duration_text: "5.0s".into(),
                meta_text: "Synth • 5.0s".into(),
                color_swatch: parse_color("#16a34a"),
                thumbnail: Image::default(),
                has_thumbnail: false,
            },
        ];
        let media_bin_model = Rc::new(VecModel::from(bin_items));
        ui.set_media_bin(ModelRc::from(media_bin_model.clone()));

        let tracks_model = Rc::new(VecModel::default());
        ui.set_tracks(ModelRc::from(tracks_model.clone()));

        UiTokens::get(ui).set_font_mono(default_monospace_font_family().into());
        ui.set_left_pane_width(settings.pane_width_or("left", 230.0, 160.0, 400.0));
        ui.set_right_pane_width(settings.pane_width_or("right", 286.0, 210.0, 480.0));
        ui.set_timeline_pane_height(settings.pane_width_or("timeline", 292.0, 200.0, 520.0));
        Self::sync_shortcut_items(ui, &commands);

        let state = Rc::new(RefCell::new(NleState {
            timeline: build_sample_timeline(),
            tracks_model,
            media_bin_model,
            active_drag: None,
            imported: HashMap::new(),
            imported_videos: HashMap::new(),
            imported_audios: HashMap::new(),
            media_assets: Vec::new(),
            frame_cache: ByteBudgetLruCache::new(32 * 1024 * 1024, 48),
            cache_epoch: 1,
            settings,
            settings_path: services.settings_path,
            logger: services.logger,
            tokio_handle: services.tokio_handle,
            playing: false,
            looping: true,
            speed: 1.0,
            playback_last_tick: None,
            undo: UndoStack::new(128),
            dirty: false,
            project_path: None,
            ffplay_child: None,
            inspector_undo_coalesce: None,
            commands,
            playback_timer: Timer::default(),
            render_cancel: Arc::new(AtomicBool::new(false)),
            suppress_inspector_sync: false,
            force_close: false,
            #[cfg(feature = "wgpu-preview")]
            gpu_params: services.gpu_params,
        }));

        ACTIVE_VS_STATE.with(|slot| {
            *slot.borrow_mut() = Some(Rc::downgrade(&state));
        });

        Self::wire_callbacks(ui, &state);
        Self::refresh_commands(ui, &state, "");
        Self::sync_all(ui, &state);

        Rc::new(Self { state })
    }

    pub fn restore_window_size(&self, ui: &VideoStudioWindow) {
        let st = self.state.borrow();
        ui.window()
            .set_size(LogicalSize::new(st.settings.window_width, st.settings.window_height));
    }

    pub fn has_unsaved_changes(&self) -> bool {
        let s = self.state.borrow();
        s.dirty || s.undo.can_undo()
    }

    pub fn request_close(&self, ui: &VideoStudioWindow) -> CloseRequestResponse {
        let should_prompt = !self.state.borrow().force_close && self.has_unsaved_changes();
        if should_prompt {
            ui.set_close_confirm_open(true);
            ui.invoke_focus_close_confirm();
            CloseRequestResponse::KeepWindowShown
        } else {
            Self::stop_ffplay_audio(&self.state);
            Self::persist_layout_settings(ui, &self.state);
            CloseRequestResponse::HideWindow
        }
    }

    /// Direct project save helper (also callable from tests without native file dialog).
    #[allow(dead_code)]
    pub fn save_project_direct(&self, ui: &VideoStudioWindow, path: &Path) -> Result<(), String> {
        Self::save_project_impl(ui, &self.state, path)
    }

    /// Direct project load helper (also callable from tests without native file dialog).
    #[allow(dead_code)]
    pub fn load_project_direct(&self, ui: &VideoStudioWindow, path: &Path) -> Result<(), String> {
        Self::load_project_impl(ui, &self.state, path)
    }

    fn sync_shortcut_items(ui: &VideoStudioWindow, commands: &CommandRegistry) {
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

    fn persist_layout_settings(ui: &VideoStudioWindow, state: &Rc<RefCell<NleState>>) {
        let sf = ui.window().scale_factor().max(0.5);
        let phys = ui.window().size();
        let mut st = state.borrow_mut();
        st.settings
            .set_window_size(phys.width as f32 / sf, phys.height as f32 / sf);
        st.settings
            .set_pane_width("left", ui.get_left_pane_width(), 160.0, 400.0);
        st.settings
            .set_pane_width("right", ui.get_right_pane_width(), 210.0, 480.0);
        st.settings
            .set_pane_width("timeline", ui.get_timeline_pane_height(), 200.0, 520.0);
        let _ = save_settings_atomic(&st.settings_path, &st.settings);
    }

    pub fn set_theme_direct(&self, ui: &VideoStudioWindow, mode: ThemeMode) {
        let dark = matches!(mode, ThemeMode::Dark);
        self.state.borrow_mut().settings.theme = mode;
        ui.set_dark_mode(dark);
        ui.invoke_apply_color_scheme(dark);
    }

    pub fn step_probe_frame(&self, ui: &VideoStudioWindow) {
        {
            let mut s = self.state.borrow_mut();
            let dur = s.timeline.total_duration_sec().max(1.0);
            let next = s.timeline.playhead_sec + 1.0 / 30.0;
            s.timeline.set_playhead(if next >= dur { 0.0 } else { next });
        }
        Self::sync_playhead_and_preview(ui, &self.state);
    }

    fn record_coalesced_inspector_undo(
        s: &mut NleState,
        clip_id: u64,
        tag: &'static str,
        label: &str,
        before: TimelineState,
    ) {
        let now = Instant::now();
        let should_push = !matches!(
            s.inspector_undo_coalesce,
            Some((last_cid, last_tag, last_at))
                if last_cid == clip_id
                    && last_tag == tag
                    && now.duration_since(last_at) <= INSPECTOR_UNDO_COALESCE
        );
        if should_push {
            let after = s.timeline.clone();
            s.undo.push(label, before, after);
        }
        s.inspector_undo_coalesce = Some((clip_id, tag, now));
    }

    fn max_scroll_sec(ui: &VideoStudioWindow, tl: &TimelineState) -> f64 {
        let view_w = ui.get_timeline_lane_width().max(640.0) as f64;
        let view_sec = (view_w / tl.px_per_sec.max(1.0) as f64).max(1.0);
        let span = (tl.total_duration_sec() + 6.0).max(view_sec);
        (span - view_sec).max(0.0)
    }

    fn wire_callbacks(ui: &VideoStudioWindow, state: &Rc<RefCell<NleState>>) {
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
                crate::UiI18n::get(&ui).set_lang(next.into());
                let mut s = st.borrow_mut();
                s.settings.language = next.to_string();
                let _ = save_settings_atomic(&s.settings_path, &s.settings);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_open_project(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let Some(handle) = st.borrow().tokio_handle.clone() else {
                    return;
                };
                let parent = ui.window().window_handle();
                let dialog = rfd::AsyncFileDialog::new()
                    .set_title("Open Video Studio Project (.slproj)")
                    .set_parent(&parent)
                    .add_filter("SlintRust Video Project", &["slproj", "json"]);
                let ui_w2 = ui_w.clone();
                handle.spawn(async move {
                    if let Some(file) = dialog.pick_file().await {
                        let path = file.path().to_path_buf();
                        let _ = slint::invoke_from_event_loop(move || {
                            let Some(ui) = ui_w2.upgrade() else { return };
                            let Some(st_rc) = ACTIVE_VS_STATE
                                .with(|slot| slot.borrow().as_ref().and_then(|w| w.upgrade()))
                            else {
                                return;
                            };
                            if let Err(e) = Self::load_project_impl(&ui, &st_rc, &path) {
                                ui.set_status_text(e.into());
                            }
                        });
                    }
                });
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_save_project(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let existing = st.borrow().project_path.clone();
                if let Some(path) = existing {
                    if let Err(e) = Self::save_project_impl(&ui, &st, &path) {
                        ui.set_status_text(e.into());
                    }
                    return;
                }
                let Some(handle) = st.borrow().tokio_handle.clone() else {
                    return;
                };
                let parent = ui.window().window_handle();
                let dialog = rfd::AsyncFileDialog::new()
                    .set_title("Save Video Studio Project")
                    .set_parent(&parent)
                    .add_filter("SlintRust Video Project", &["slproj"])
                    .set_file_name("project.slproj");
                let ui_w2 = ui_w.clone();
                handle.spawn(async move {
                    if let Some(file) = dialog.save_file().await {
                        let path = file.path().to_path_buf();
                        let _ = slint::invoke_from_event_loop(move || {
                            let Some(ui) = ui_w2.upgrade() else { return };
                            let Some(st_rc) = ACTIVE_VS_STATE
                                .with(|slot| slot.borrow().as_ref().and_then(|w| w.upgrade()))
                            else {
                                return;
                            };
                            if let Err(e) = Self::save_project_impl(&ui, &st_rc, &path) {
                                ui.set_status_text(e.into());
                            }
                        });
                    }
                });
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_save_project_as(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                st.borrow_mut().project_path = None;
                ui.invoke_save_project();
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_open_recent_project(move |p| {
                let Some(ui) = ui_w.upgrade() else { return };
                let path = PathBuf::from(p.as_str());
                if let Err(e) = Self::load_project_impl(&ui, &st, &path) {
                    ui.set_status_text(e.into());
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_undo(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let rec = st.borrow_mut().undo.undo();
                if let Some(r) = rec {
                    {
                        let mut s = st.borrow_mut();
                        let ph = s.timeline.playhead_sec;
                        let zoom = s.timeline.px_per_sec;
                        let scroll = s.timeline.scroll_x_sec;
                        let snap = s.timeline.snap_enabled;
                        s.timeline = r.before;
                        s.timeline.px_per_sec = zoom;
                        s.timeline.scroll_x_sec = scroll;
                        s.timeline.snap_enabled = snap;
                        s.timeline.set_playhead(ph);
                        s.inspector_undo_coalesce = None;
                        s.cache_epoch += 1;
                        s.frame_cache.clear();
                    }
                    Self::sync_all(&ui, &st);
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_redo(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let rec = st.borrow_mut().undo.redo();
                if let Some(r) = rec {
                    {
                        let mut s = st.borrow_mut();
                        let ph = s.timeline.playhead_sec;
                        let zoom = s.timeline.px_per_sec;
                        let scroll = s.timeline.scroll_x_sec;
                        let snap = s.timeline.snap_enabled;
                        s.timeline = r.after;
                        s.timeline.px_per_sec = zoom;
                        s.timeline.scroll_x_sec = scroll;
                        s.timeline.snap_enabled = snap;
                        s.timeline.set_playhead(ph);
                        s.inspector_undo_coalesce = None;
                        s.cache_epoch += 1;
                        s.frame_cache.clear();
                    }
                    Self::sync_all(&ui, &st);
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_import_media_file(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let Some(handle) = st.borrow().tokio_handle.clone() else {
                    return;
                };
                let parent = ui.window().window_handle();
                let dialog = rfd::AsyncFileDialog::new()
                    .set_title("Import Media (Image / GIF / WAV / Video)")
                    .set_parent(&parent)
                    .add_filter(
                        "Media Files",
                        &["png", "jpg", "jpeg", "webp", "bmp", "gif", "wav", "mp4", "mov", "mkv", "webm", "avi"],
                    );
                let ui_w2 = ui_w.clone();
                handle.spawn(async move {
                    if let Some(file) = dialog.pick_file().await {
                        let path = file.path().to_path_buf();
                        let _ = slint::invoke_from_event_loop(move || {
                            let Some(ui) = ui_w2.upgrade() else { return };
                            let Some(st_rc) = ACTIVE_VS_STATE
                                .with(|slot| slot.borrow().as_ref().and_then(|w| w.upgrade()))
                            else {
                                return;
                            };
                            match Self::import_media_path_impl(&ui, &st_rc, &path) {
                                Ok(msg) => ui.set_status_text(msg.into()),
                                Err(e) => ui.set_status_text(format!("Import error: {e}").into()),
                            }
                        });
                    }
                });
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_add_bin_clip(move |src_id, kind| {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let target_kind = match kind.as_str() {
                        "Title" => TrackKind::Overlay,
                        "Audio" => TrackKind::Audio,
                        _ => TrackKind::Video,
                    };
                    let Some(track_id) = resolve_target_track_id(&s.timeline, target_kind, kind.as_str() == "Overlay") else {
                        ui.set_status_text("No unlocked track of matching kind — add or unlock a track".into());
                        return;
                    };
                    let (dur, color, peaks, overlay_text) = match kind.as_str() {
                        "Overlay" => (4.0, "#7c3aed", Vec::new(), String::new()),
                        "Title" => (3.0, "#0891b2", Vec::new(), "日本語タイトルテロップ".into()),
                        "Audio" => {
                            if let Some(audio) = s.imported_audios.get(src_id.as_str()) {
                                (
                                    audio.duration_sec,
                                    "#16a34a",
                                    audio.waveform_peaks.clone(),
                                    String::new(),
                                )
                            } else {
                                (
                                    5.0,
                                    "#16a34a",
                                    generate_waveform_peaks(src_id.as_str(), 24),
                                    String::new(),
                                )
                            }
                        }
                        _ => {
                            let d = s
                                .imported_videos
                                .get(src_id.as_str())
                                .map(|v| v.duration_sec)
                                .unwrap_or(4.0);
                            (d, "#2563eb", Vec::new(), String::new())
                        }
                    };
                    let before = s.timeline.clone();
                    let req_start = s.timeline.playhead_sec;
                    let cid = s.timeline.add_clip(TimelineClip {
                        id: 0,
                        track_id,
                        label: format!("Clip {}", src_id),
                        source_id: src_id.to_string(),
                        start_sec: req_start,
                        duration_sec: dur,
                        source_offset_sec: 0.0,
                        color_hex: color.into(),
                        transition_in: TransitionKind::Crossfade,
                        transition_dur_sec: 0.5,
                        grade: ColorGrade::default(),
                        overlay_text,
                        opacity: if kind.as_str() == "Overlay" { 0.88 } else { 1.0 },
                        volume: 0.8,
                        waveform_peaks: peaks,
                    });
                    if let Some(id) = cid {
                        s.timeline.move_clip(id, req_start);
                        s.timeline.select_clip(Some(id));
                    }
                    let after = s.timeline.clone();
                    s.undo.push("Add clip", before, after);
                    s.dirty = true;
                    s.cache_epoch += 1;
                    s.frame_cache.clear();
                }
                Self::sync_all(&ui, &st);
            });
        }

        // Transport
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_toggle_play(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let (now_playing, rewound) = {
                    let mut s = st.borrow_mut();
                    s.playing = !s.playing;
                    let mut rewound = false;
                    if s.playing {
                        s.playback_last_tick = Some(Instant::now());
                        let dur = s.timeline.total_duration_sec().max(1.0);
                        let half_frame = 0.5 / s.timeline.fps.max(1.0);
                        if s.timeline.playhead_sec >= dur - half_frame {
                            s.timeline.set_playhead(0.0);
                            rewound = true;
                        }
                    } else {
                        s.playback_last_tick = None;
                    }
                    (s.playing, rewound)
                };
                ui.set_playing(now_playing);
                if rewound {
                    Self::sync_playhead_and_preview(&ui, &st);
                }
                if now_playing {
                    Self::start_playback_timer(&ui, &st);
                } else {
                    st.borrow_mut().playback_timer.stop();
                    Self::stop_ffplay_audio(&st);
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_shuttle_j(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let speed = {
                    let mut s = st.borrow_mut();
                    s.speed = if !s.playing || s.speed > 0.0 {
                        -1.0
                    } else if s.speed > -1.5 {
                        -2.0
                    } else {
                        -4.0
                    };
                    s.playing = true;
                    s.playback_last_tick = Some(Instant::now());
                    s.speed
                };
                ui.set_playing(true);
                ui.set_speed_label(format!("{speed:.1}x").into());
                Self::stop_ffplay_audio(&st);
                Self::start_playback_timer(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_shuttle_k(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    s.playing = false;
                    s.speed = 1.0;
                    s.playback_last_tick = None;
                    s.playback_timer.stop();
                }
                Self::stop_ffplay_audio(&st);
                ui.set_playing(false);
                ui.set_speed_label("1.0x".into());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_shuttle_l(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let speed = {
                    let mut s = st.borrow_mut();
                    s.speed = if !s.playing || s.speed < 0.0 {
                        1.0
                    } else if s.speed < 1.5 {
                        2.0
                    } else {
                        4.0
                    };
                    s.playing = true;
                    s.playback_last_tick = Some(Instant::now());
                    s.speed
                };
                ui.set_playing(true);
                ui.set_speed_label(format!("{speed:.1}x").into());
                Self::start_playback_timer(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_jump_start(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                st.borrow_mut().timeline.set_playhead(0.0);
                Self::sync_playhead_and_preview(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_step_back(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                st.borrow_mut().timeline.step_frames(-1);
                Self::sync_playhead_and_preview(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_step_forward(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                st.borrow_mut().timeline.step_frames(1);
                Self::sync_playhead_and_preview(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_jump_end(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let dur = s.timeline.total_duration_sec();
                    s.timeline.set_playhead(dur);
                }
                Self::sync_playhead_and_preview(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_seek_ratio(move |ratio| {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let dur = s.timeline.total_duration_sec().max(1.0);
                    s.timeline.set_playhead(ratio.clamp(0.0, 1.0) as f64 * dur);
                }
                Self::sync_playhead_and_preview(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_seek_time_px(move |x_px| {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let sec = (x_px.max(0.0) / s.timeline.px_per_sec.max(1.0)) as f64
                        + s.timeline.scroll_x_sec;
                    s.timeline.set_playhead(sec);
                }
                Self::sync_playhead_and_preview(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_cycle_speed(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let (spd, playing) = {
                    let mut s = st.borrow_mut();
                    s.speed = if (s.speed - 1.0).abs() < 0.05 {
                        2.0
                    } else if (s.speed - 2.0).abs() < 0.05 {
                        0.5
                    } else {
                        1.0
                    };
                    (s.speed, s.playing)
                };
                ui.set_speed_label(format!("{spd:.1}x").into());
                if playing {
                    Self::start_playback_timer(&ui, &st);
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_toggle_loop(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let looping = {
                    let mut s = st.borrow_mut();
                    s.looping = !s.looping;
                    s.looping
                };
                ui.set_looping(looping);
            });
        }

        // Timeline zoom, scroll & pan
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_set_zoom(move |z| {
                let Some(ui) = ui_w.upgrade() else { return };
                let ph_x = {
                    let mut s = st.borrow_mut();
                    s.timeline.set_zoom(z);
                    // Preserve scroll_x_sec == 0.0 (keeps existing playhead_x = t * pps behavior).
                    if s.timeline.scroll_x_sec > 0.0 {
                        let max_s = Self::max_scroll_sec(&ui, &s.timeline);
                        s.timeline.scroll_x_sec = s.timeline.scroll_x_sec.clamp(0.0, max_s);
                    }
                    ((s.timeline.playhead_sec - s.timeline.scroll_x_sec) as f32)
                        * s.timeline.px_per_sec
                };
                ui.set_playhead_x(ph_x);
                Self::sync_timeline_ui(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_scroll_timeline_sec(move |sec| {
                let Some(ui) = ui_w.upgrade() else { return };
                let ph_x = {
                    let mut s = st.borrow_mut();
                    let max_s = Self::max_scroll_sec(&ui, &s.timeline);
                    s.timeline.scroll_x_sec = (sec as f64).clamp(0.0, max_s);
                    ((s.timeline.playhead_sec - s.timeline.scroll_x_sec) as f32)
                        * s.timeline.px_per_sec
                };
                ui.set_playhead_x(ph_x);
                Self::sync_timeline_ui(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_zoom_timeline_at(move |delta_y, mouse_x| {
                let Some(ui) = ui_w.upgrade() else { return };
                let ph_x = {
                    let mut s = st.borrow_mut();
                    let old_pps = s.timeline.px_per_sec.max(1.0);
                    let anchor_t = s.timeline.scroll_x_sec + (mouse_x.max(0.0) / old_pps) as f64;
                    let factor = if delta_y > 0.0 { 1.18 } else { 1.0 / 1.18 };
                    let next_pps = (old_pps * factor).clamp(28.0, 180.0);
                    s.timeline.set_zoom(next_pps);
                    let desired_scroll = anchor_t - (mouse_x.max(0.0) / next_pps) as f64;
                    let max_s = Self::max_scroll_sec(&ui, &s.timeline);
                    s.timeline.scroll_x_sec = desired_scroll.clamp(0.0, max_s);
                    ((s.timeline.playhead_sec - s.timeline.scroll_x_sec) as f32)
                        * s.timeline.px_per_sec
                };
                ui.set_playhead_x(ph_x);
                Self::sync_timeline_ui(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_toggle_snap(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let snap = {
                    let mut s = st.borrow_mut();
                    s.timeline.snap_enabled = !s.timeline.snap_enabled;
                    s.timeline.snap_enabled
                };
                ui.set_snap_enabled(snap);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_select_clip(move |id| {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    s.timeline.selected_clip_id = if id >= 0 { Some(id as u64) } else { None };
                    s.inspector_undo_coalesce = None;
                }
                Self::sync_timeline_ui(&ui, &st);
                Self::sync_inspector(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_timeline_lane_hover(move |track_id, mouse_x| {
                let Some(ui) = ui_w.upgrade() else { return };
                if track_id < 0 {
                    return;
                }
                let (on_edge, on_clip) = {
                    let s = st.borrow();
                    let scroll_x = s.timeline.scroll_x_sec;
                    let pps = s.timeline.px_per_sec;
                    let mut edge = false;
                    let mut inside = false;
                    if let Some(tr) = s.timeline.tracks.get(track_id as usize)
                        && !tr.locked
                    {
                        for c in tr.clips.iter().rev() {
                            let cx = ((c.start_sec - scroll_x) as f32) * pps;
                            let cw = ((c.duration_sec as f32) * pps).max(24.0);
                            if mouse_x >= cx && mouse_x <= cx + cw {
                                inside = true;
                                let edge_px = (cw * 0.25).clamp(6.0, 10.0);
                                if mouse_x <= cx + edge_px || mouse_x >= cx + cw - edge_px {
                                    edge = true;
                                }
                                break;
                            }
                        }
                    }
                    (edge, inside)
                };
                if ui.get_hover_edge_resize() != on_edge {
                    ui.set_hover_edge_resize(on_edge);
                }
                if ui.get_hover_clip_move() != on_clip {
                    ui.set_hover_clip_move(on_clip);
                }
            });
        }
        {
            let st = state.clone();
            ui.on_timeline_lane_middle_down(move |mouse_x| {
                let mut s = st.borrow_mut();
                let before = s.timeline.clone();
                let orig_scroll = s.timeline.scroll_x_sec;
                s.active_drag = Some(ClipDragSession {
                    mode: ClipDragMode::Pan {
                        start_mouse_x: mouse_x,
                        orig_scroll_x_sec: orig_scroll,
                    },
                    before,
                    moved_any: false,
                });
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_timeline_lane_pointer_down(move |track_id, mouse_x| {
                let Some(ui) = ui_w.upgrade() else { return };
                if track_id < 0 {
                    return;
                }
                let tid = track_id as usize;
                let mut locked_msg = false;
                {
                    let mut s = st.borrow_mut();
                    s.active_drag = None;
                    let scroll_x = s.timeline.scroll_x_sec;
                    let px_per_sec = s.timeline.px_per_sec;
                    let hit = s.timeline.tracks.get(tid).and_then(|tr| {
                        let locked = tr.locked;
                        tr.clips.iter().rev().find_map(|c| {
                            let cx = ((c.start_sec - scroll_x) as f32) * px_per_sec;
                            let cw = ((c.duration_sec as f32) * px_per_sec).max(24.0);
                            if mouse_x >= cx && mouse_x <= cx + cw {
                                Some((c.id, cx, cw, c.start_sec, c.end_sec(), locked))
                            } else {
                                None
                            }
                        })
                    });
                    if let Some((cid, cx, cw, start_sec, end_sec, locked)) = hit {
                        let ctrl = ui.get_ctrl_held();
                        let shift = ui.get_shift_held();
                        if ctrl {
                            s.timeline.toggle_select_clip(cid);
                        } else if shift && let Some(anchor) = s.timeline.selected_clip_id {
                            s.timeline.select_clip_range(anchor, cid);
                        } else {
                            s.timeline.select_clip(Some(cid));
                        }
                        s.timeline.selected_track_id = tid;
                        s.inspector_undo_coalesce = None;
                        if locked {
                            locked_msg = true;
                        } else if !ctrl && !shift {
                            let edge_px = (cw * 0.25).clamp(6.0, 10.0);
                            let before = s.timeline.clone();
                            let mode = if mouse_x <= cx + edge_px {
                                ClipDragMode::TrimLeft {
                                    track_id: tid,
                                    clip_id: cid,
                                    start_mouse_x: mouse_x,
                                    orig_start_sec: start_sec,
                                }
                            } else if mouse_x >= cx + cw - edge_px {
                                ClipDragMode::TrimRight {
                                    track_id: tid,
                                    clip_id: cid,
                                    start_mouse_x: mouse_x,
                                    orig_end_sec: end_sec,
                                }
                            } else {
                                ClipDragMode::Move {
                                    track_id: tid,
                                    clip_id: cid,
                                    drag_offset_px: mouse_x - cx,
                                }
                            };
                            s.active_drag = Some(ClipDragSession {
                                mode,
                                before,
                                moved_any: false,
                            });
                        }
                    } else {
                        s.timeline.clear_selection();
                        s.timeline.selected_track_id = tid;
                    }
                }
                Self::sync_timeline_ui(&ui, &st);
                Self::sync_inspector(&ui, &st);
                if locked_msg {
                    ui.set_status_text("Track is locked — unlock (L) to move clips".into());
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_timeline_lane_pointer_move(move |mouse_x| {
                let Some(ui) = ui_w.upgrade() else { return };
                Self::handle_lane_pointer_move(&ui, &st, mouse_x, 27.0);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_timeline_lane_pointer_move_xy(move |mouse_x, mouse_y| {
                let Some(ui) = ui_w.upgrade() else { return };
                Self::handle_lane_pointer_move(&ui, &st, mouse_x, mouse_y);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_timeline_lane_pointer_up(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                ui.set_snap_guide_visible(false);
                let action_label = {
                    let mut s = st.borrow_mut();
                    if let Some(drag) = s.active_drag.take()
                        && drag.moved_any
                    {
                        let label = match drag.mode {
                            ClipDragMode::Move { .. } => "Move clip",
                            ClipDragMode::TrimLeft { .. } => "Trim clip left",
                            ClipDragMode::TrimRight { .. } => "Trim clip right",
                            ClipDragMode::Pan { .. } => return,
                        };
                        let after = s.timeline.clone();
                        s.undo.push(label, drag.before, after);
                        Some(label)
                    } else {
                        None
                    }
                };
                if let Some(label) = action_label {
                    Self::sync_timeline_ui(&ui, &st);
                    let s = st.borrow();
                    ui.set_can_undo(s.undo.can_undo());
                    ui.set_can_redo(s.undo.can_redo());
                    ui.set_status_text(format!("{label} completed").into());
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_move_clip_px(move |id, new_x_px| {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let sec = (new_x_px.max(0.0) / s.timeline.px_per_sec.max(1.0)) as f64
                        + s.timeline.scroll_x_sec;
                    if s.timeline.move_clip(id as u64, sec) {
                        s.cache_epoch += 1;
                        s.frame_cache.clear();
                    }
                }
                Self::sync_all(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_trim_clip_left(move |id, delta| {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let before = s.timeline.clone();
                    if s.timeline.trim_clip_left(id as u64, delta as f64) {
                        let after = s.timeline.clone();
                        s.undo.push("Trim left", before, after);
                        s.cache_epoch += 1;
                        s.frame_cache.clear();
                    }
                }
                Self::sync_all(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_trim_clip_right(move |id, delta| {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let before = s.timeline.clone();
                    if s.timeline.trim_clip_right(id as u64, delta as f64) {
                        let after = s.timeline.clone();
                        s.undo.push("Trim right", before, after);
                        s.cache_epoch += 1;
                        s.frame_cache.clear();
                    }
                }
                Self::sync_all(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_split_at_playhead(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let outcome = {
                    let mut s = st.borrow_mut();
                    let is_locked = s.timeline.selected_clip().is_some_and(|c| {
                        s.timeline.tracks.get(c.track_id).is_some_and(|t| t.locked)
                    });
                    if is_locked {
                        Err("Track is locked — unlock (L) to split clip")
                    } else {
                        let before = s.timeline.clone();
                        if s.timeline.split_selected_at_playhead().is_some() {
                            let after = s.timeline.clone();
                            s.undo.push("Split clip", before, after);
                            s.cache_epoch += 1;
                            s.frame_cache.clear();
                            Ok(())
                        } else {
                            Err("Move playhead inside the selected clip to split")
                        }
                    }
                };
                match outcome {
                    Ok(()) => {
                        Self::sync_all(&ui, &st);
                        ui.set_status_text("Split selected clip at playhead".into());
                    }
                    Err(msg) => {
                        ui.set_status_text(msg.into());
                    }
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_duplicate_selected(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    if let Some(cid) = s.timeline.selected_clip_id {
                        let before = s.timeline.clone();
                        if s.timeline.duplicate_clip(cid).is_some() {
                            let after = s.timeline.clone();
                            s.undo.push("Duplicate clip", before, after);
                            s.cache_epoch += 1;
                            s.frame_cache.clear();
                        }
                    }
                }
                Self::sync_all(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_delete_selected(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let before = s.timeline.clone();
                    if s.timeline.delete_selected_clips() > 0 {
                        let after = s.timeline.clone();
                        s.undo.push("Delete clip(s)", before, after);
                        s.dirty = true;
                        s.cache_epoch += 1;
                        s.frame_cache.clear();
                    }
                }
                Self::sync_all(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_ripple_delete_selected_clip(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let removed = {
                    let mut s = st.borrow_mut();
                    let before = s.timeline.clone();
                    let n = s.timeline.ripple_delete_selected_clips();
                    if n > 0 {
                        let after = s.timeline.clone();
                        s.undo.push("Ripple delete clip(s)", before, after);
                        s.dirty = true;
                        s.cache_epoch += 1;
                        s.frame_cache.clear();
                    }
                    n
                };
                if removed > 0 {
                    Self::sync_all(&ui, &st);
                    ui.set_status_text(
                        format!("Ripple-deleted {removed} clip(s) and closed gap").into(),
                    );
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_toggle_track_mute(move |tid| {
                let Some(ui) = ui_w.upgrade() else { return };
                if tid >= 0 {
                    let mut s = st.borrow_mut();
                    s.timeline.toggle_track_mute(tid as usize);
                    s.cache_epoch += 1;
                    s.frame_cache.clear();
                }
                Self::sync_all(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_toggle_track_solo(move |tid| {
                let Some(ui) = ui_w.upgrade() else { return };
                if tid >= 0 {
                    let mut s = st.borrow_mut();
                    s.timeline.toggle_track_solo(tid as usize);
                    s.cache_epoch += 1;
                    s.frame_cache.clear();
                }
                Self::sync_all(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_toggle_track_lock(move |tid| {
                let Some(ui) = ui_w.upgrade() else { return };
                if tid >= 0 {
                    st.borrow_mut().timeline.toggle_track_lock(tid as usize);
                }
                Self::sync_timeline_ui(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_select_track(move |tid| {
                let Some(ui) = ui_w.upgrade() else { return };
                if tid >= 0 {
                    let mut s = st.borrow_mut();
                    if (tid as usize) < s.timeline.tracks.len() {
                        s.timeline.selected_track_id = tid as usize;
                    }
                }
                Self::sync_timeline_ui(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_add_track(move |kind_str| {
                let Some(ui) = ui_w.upgrade() else { return };
                let label = {
                    let mut s = st.borrow_mut();
                    let kind = match kind_str.as_str() {
                        "overlay" => TrackKind::Overlay,
                        "audio" => TrackKind::Audio,
                        _ => TrackKind::Video,
                    };
                    let count_same = s.timeline.tracks.iter().filter(|t| t.kind == kind).count();
                    let prefix = match kind {
                        TrackKind::Video => "V",
                        TrackKind::Overlay => "T",
                        TrackKind::Audio => "A",
                    };
                    let name = format!("{prefix}{}", count_same + 1);
                    let before = s.timeline.clone();
                    let tid = s.timeline.add_track(name.clone(), kind);
                    s.timeline.selected_track_id = tid;
                    let after = s.timeline.clone();
                    s.undo.push("Add track", before, after);
                    s.dirty = true;
                    s.cache_epoch += 1;
                    s.frame_cache.clear();
                    name
                };
                Self::sync_all(&ui, &st);
                ui.set_status_text(format!("Added track {label}").into());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_remove_track(move |tid| {
                let Some(ui) = ui_w.upgrade() else { return };
                if tid < 0 {
                    return;
                }
                let removed = {
                    let mut s = st.borrow_mut();
                    let before = s.timeline.clone();
                    if s.timeline.remove_track(tid as usize) {
                        let after = s.timeline.clone();
                        s.undo.push("Remove track", before, after);
                        s.dirty = true;
                        s.cache_epoch += 1;
                        s.frame_cache.clear();
                        true
                    } else {
                        false
                    }
                };
                if removed {
                    Self::sync_all(&ui, &st);
                    ui.set_status_text("Removed track".into());
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_move_track(move |tid, delta| {
                let Some(ui) = ui_w.upgrade() else { return };
                if tid < 0 {
                    return;
                }
                let target = tid + delta;
                if target < 0 {
                    return;
                }
                let moved = {
                    let mut s = st.borrow_mut();
                    let before = s.timeline.clone();
                    if s.timeline.move_track(tid as usize, target as usize) {
                        let after = s.timeline.clone();
                        s.undo.push("Reorder track", before, after);
                        s.dirty = true;
                        s.cache_epoch += 1;
                        s.frame_cache.clear();
                        true
                    } else {
                        false
                    }
                };
                if moved {
                    Self::sync_all(&ui, &st);
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_toggle_marker(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let added = {
                    let mut s = st.borrow_mut();
                    let before = s.timeline.clone();
                    let added = s.timeline.toggle_marker_at_playhead();
                    let after = s.timeline.clone();
                    s.undo.push(
                        if added { "Add marker" } else { "Remove marker" },
                        before,
                        after,
                    );
                    s.dirty = true;
                    added
                };
                Self::sync_all(&ui, &st);
                ui.set_status_text(
                    if added { "Added timeline marker" } else { "Removed timeline marker" }.into(),
                );
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_jump_prev_marker(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let jumped = {
                    let mut s = st.borrow_mut();
                    let t = s.timeline.playhead_sec;
                    if let Some(prev) = s.timeline.prev_marker_time(t) {
                        s.timeline.set_playhead(prev);
                        true
                    } else {
                        false
                    }
                };
                if jumped {
                    Self::sync_playhead_and_preview(&ui, &st);
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_jump_next_marker(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let jumped = {
                    let mut s = st.borrow_mut();
                    let t = s.timeline.playhead_sec;
                    if let Some(next) = s.timeline.next_marker_time(t) {
                        s.timeline.set_playhead(next);
                        true
                    } else {
                        false
                    }
                };
                if jumped {
                    Self::sync_playhead_and_preview(&ui, &st);
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_set_in_point(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let ph = s.timeline.playhead_sec;
                    s.timeline.set_in_point(ph);
                }
                Self::sync_timeline_ui(&ui, &st);
                ui.set_status_text("Set In point at playhead".into());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_set_out_point(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let ph = s.timeline.playhead_sec;
                    s.timeline.set_out_point(ph);
                }
                Self::sync_timeline_ui(&ui, &st);
                ui.set_status_text("Set Out point at playhead".into());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_clear_in_out(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                st.borrow_mut().timeline.clear_in_out();
                ui.set_export_in_out_only(false);
                Self::sync_timeline_ui(&ui, &st);
                ui.set_status_text("Cleared In/Out range".into());
            });
        }

        // Inspector updates (all wired with Undo coalescing)
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_set_transition(move |idx| {
                let Some(ui) = ui_w.upgrade() else { return };
                if idx < 0 {
                    return;
                }
                let locked = {
                    let mut s = st.borrow_mut();
                    let is_locked = s.timeline.selected_clip().is_some_and(|c| {
                        s.timeline.tracks.get(c.track_id).is_some_and(|t| t.locked)
                    });
                    if is_locked {
                        true
                    } else {
                        let before = s.timeline.clone();
                        if let Some(cid) = s.timeline.selected_clip_id
                            && let Some(clip) = s.timeline.find_clip_mut(cid)
                        {
                            clip.transition_in = TransitionKind::from_index(idx as usize);
                            if clip.transition_in != TransitionKind::None
                                && clip.transition_dur_sec < 0.2
                            {
                                clip.transition_dur_sec = 0.8;
                            }
                            let after = s.timeline.clone();
                            s.undo.push("Set transition", before, after);
                            s.inspector_undo_coalesce = None;
                            s.cache_epoch += 1;
                            s.frame_cache.clear();
                        }
                        false
                    }
                };
                if locked {
                    ui.set_status_text("Track is locked — unlock (L) to edit clip".into());
                } else {
                    Self::sync_all(&ui, &st);
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_update_transition_dur(move |dur| {
                let Some(ui) = ui_w.upgrade() else { return };
                let changed = {
                    let mut s = st.borrow_mut();
                    if s.suppress_inspector_sync {
                        return;
                    }
                    if let Some(cid) = s.timeline.selected_clip_id {
                        let before = s.timeline.clone();
                        if let Some(clip) = s.timeline.find_clip_mut(cid) {
                            clip.transition_dur_sec = (dur as f64).clamp(0.0, 2.0);
                            Self::record_coalesced_inspector_undo(
                                &mut s,
                                cid,
                                "trans_dur",
                                "Adjust transition duration",
                                before,
                            );
                            s.cache_epoch += 1;
                            s.frame_cache.clear();
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                };
                if changed {
                    let s = st.borrow();
                    ui.set_can_undo(s.undo.can_undo());
                    ui.set_can_redo(s.undo.can_redo());
                    drop(s);
                    Self::sync_playhead_and_preview(&ui, &st);
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_set_grade_preset(move |idx| {
                let Some(ui) = ui_w.upgrade() else { return };
                if idx < 0 {
                    return;
                }
                let locked = {
                    let mut s = st.borrow_mut();
                    let is_locked = s.timeline.selected_clip().is_some_and(|c| {
                        s.timeline.tracks.get(c.track_id).is_some_and(|t| t.locked)
                    });
                    if is_locked {
                        true
                    } else {
                        let before = s.timeline.clone();
                        if let Some(cid) = s.timeline.selected_clip_id
                            && let Some(clip) = s.timeline.find_clip_mut(cid)
                        {
                            clip.grade =
                                ColorGrade::from_preset(GradePreset::from_index(idx as usize));
                            let after = s.timeline.clone();
                            s.undo.push("Set color grade", before, after);
                            s.inspector_undo_coalesce = None;
                            s.cache_epoch += 1;
                            s.frame_cache.clear();
                        }
                        false
                    }
                };
                if locked {
                    ui.set_status_text("Track is locked — unlock (L) to edit clip".into());
                } else {
                    Self::sync_all(&ui, &st);
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_update_grade(move |br, ct, sat, temp, vig| {
                let Some(ui) = ui_w.upgrade() else { return };
                let locked = {
                    let mut s = st.borrow_mut();
                    if s.suppress_inspector_sync {
                        return;
                    }
                    let is_locked = s.timeline.selected_clip().is_some_and(|c| {
                        s.timeline.tracks.get(c.track_id).is_some_and(|t| t.locked)
                    });
                    if is_locked {
                        true
                    } else {
                        if let Some(cid) = s.timeline.selected_clip_id {
                            let before = s.timeline.clone();
                            if let Some(clip) = s.timeline.find_clip_mut(cid) {
                                clip.grade.brightness = br;
                                clip.grade.contrast = ct;
                                clip.grade.saturation = sat;
                                clip.grade.temperature = temp;
                                clip.grade.vignette = vig;
                                Self::record_coalesced_inspector_undo(
                                    &mut s,
                                    cid,
                                    "grade",
                                    "Adjust color grade",
                                    before,
                                );
                                s.cache_epoch += 1;
                                s.frame_cache.clear();
                            }
                        }
                        false
                    }
                };
                if locked {
                    Self::sync_inspector(&ui, &st);
                    ui.set_status_text("Track is locked — unlock (L) to edit clip".into());
                } else {
                    let s = st.borrow();
                    ui.set_can_undo(s.undo.can_undo());
                    ui.set_can_redo(s.undo.can_redo());
                    drop(s);
                    Self::sync_playhead_and_preview(&ui, &st);
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_update_clip_opacity(move |op| {
                let Some(ui) = ui_w.upgrade() else { return };
                let changed = {
                    let mut s = st.borrow_mut();
                    if s.suppress_inspector_sync {
                        return;
                    }
                    if let Some(cid) = s.timeline.selected_clip_id {
                        let before = s.timeline.clone();
                        if let Some(clip) = s.timeline.find_clip_mut(cid) {
                            clip.opacity = op.clamp(0.0, 1.0);
                            Self::record_coalesced_inspector_undo(
                                &mut s,
                                cid,
                                "opacity",
                                "Adjust clip opacity",
                                before,
                            );
                            s.cache_epoch += 1;
                            s.frame_cache.clear();
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                };
                if changed {
                    let s = st.borrow();
                    ui.set_can_undo(s.undo.can_undo());
                    ui.set_can_redo(s.undo.can_redo());
                    drop(s);
                    Self::sync_playhead_and_preview(&ui, &st);
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_update_clip_volume(move |vol| {
                let Some(ui) = ui_w.upgrade() else { return };
                let changed = {
                    let mut s = st.borrow_mut();
                    if s.suppress_inspector_sync {
                        return;
                    }
                    if let Some(cid) = s.timeline.selected_clip_id {
                        let before = s.timeline.clone();
                        if let Some(clip) = s.timeline.find_clip_mut(cid) {
                            clip.volume = vol.clamp(0.0, 2.0);
                            Self::record_coalesced_inspector_undo(
                                &mut s,
                                cid,
                                "volume",
                                "Adjust audio volume",
                                before,
                            );
                            s.cache_epoch += 1;
                            s.frame_cache.clear();
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                };
                if changed {
                    let s = st.borrow();
                    ui.set_can_undo(s.undo.can_undo());
                    ui.set_can_redo(s.undo.can_redo());
                    drop(s);
                    Self::sync_playhead_and_preview(&ui, &st);
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_update_overlay_text(move |txt| {
                let Some(ui) = ui_w.upgrade() else { return };
                let locked = {
                    let mut s = st.borrow_mut();
                    if s.suppress_inspector_sync {
                        return;
                    }
                    let is_locked = s.timeline.selected_clip().is_some_and(|c| {
                        s.timeline.tracks.get(c.track_id).is_some_and(|t| t.locked)
                    });
                    if is_locked {
                        true
                    } else {
                        if let Some(cid) = s.timeline.selected_clip_id {
                            let before = s.timeline.clone();
                            if let Some(clip) = s.timeline.find_clip_mut(cid) {
                                clip.overlay_text = txt.to_string();
                                Self::record_coalesced_inspector_undo(
                                    &mut s,
                                    cid,
                                    "overlay_text",
                                    "Edit title text",
                                    before,
                                );
                                s.cache_epoch += 1;
                                s.frame_cache.clear();
                            }
                        }
                        false
                    }
                };
                if locked {
                    Self::sync_inspector(&ui, &st);
                    ui.set_status_text("Track is locked — unlock (L) to edit clip".into());
                } else {
                    let s = st.borrow();
                    ui.set_can_undo(s.undo.can_undo());
                    ui.set_can_redo(s.undo.can_redo());
                    drop(s);
                    Self::sync_playhead_and_preview(&ui, &st);
                }
            });
        }

        // Background Exporters (configured modal + quick buttons)
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_start_configured_export(move |fmt, res_idx, fps_val| {
                let Some(ui) = ui_w.upgrade() else { return };
                let Some(handle) = st.borrow().tokio_handle.clone() else {
                    return;
                };
                let (w, h) = match res_idx {
                    0 => (480u32, 270u32),
                    2 => (1280u32, 720u32),
                    3 => (1920u32, 1080u32),
                    _ => (640u32, 360u32),
                };
                let fps = (fps_val.clamp(12, 30)) as u16;
                let parent = ui.window().window_handle();
                let fmt_str = fmt.to_string();
                let dialog = match fmt_str.as_str() {
                    "mp4" => rfd::AsyncFileDialog::new()
                        .set_title("Export MP4 Video (H.264 / FFmpeg)")
                        .set_parent(&parent)
                        .add_filter("MP4 Video", &["mp4"])
                        .set_file_name("video-studio-render.mp4"),
                    "png" => rfd::AsyncFileDialog::new()
                        .set_title("Export PNG Sequence Folder")
                        .set_parent(&parent),
                    "wav" => rfd::AsyncFileDialog::new()
                        .set_title("Export Stereo WAV Audio")
                        .set_parent(&parent)
                        .add_filter("WAV Audio", &["wav"])
                        .set_file_name("video-studio-mixdown.wav"),
                    _ => rfd::AsyncFileDialog::new()
                        .set_title("Export Animated GIF")
                        .set_parent(&parent)
                        .add_filter("Animated GIF", &["gif"])
                        .set_file_name("video-studio-render.gif"),
                };
                let ui_w2 = ui_w.clone();
                handle.spawn(async move {
                    let job_opt = match fmt_str.as_str() {
                        "mp4" => dialog.save_file().await.map(|f| RenderJobKind::Mp4 {
                            path: f.path().to_path_buf(),
                            width: w,
                            height: h,
                            fps,
                        }),
                        "png" => dialog.pick_folder().await.map(|d| RenderJobKind::PngSeq {
                            dir: d.path().to_path_buf(),
                            width: w,
                            height: h,
                            fps,
                        }),
                        "wav" => dialog
                            .save_file()
                            .await
                            .map(|f| RenderJobKind::Wav(f.path().to_path_buf())),
                        _ => dialog.save_file().await.map(|f| RenderJobKind::Gif {
                            path: f.path().to_path_buf(),
                            width: w.min(1280) as u16,
                            height: h.min(720) as u16,
                            fps,
                        }),
                    };
                    if let Some(job) = job_opt {
                        let _ = slint::invoke_from_event_loop(move || {
                            let Some(ui) = ui_w2.upgrade() else { return };
                            let Some(st_rc) = ACTIVE_VS_STATE
                                .with(|slot| slot.borrow().as_ref().and_then(|w| w.upgrade()))
                            else {
                                return;
                            };
                            Self::spawn_render_job(&ui, &st_rc, job);
                        });
                    }
                });
            });
        }
        {
            let ui_w = ui.as_weak();
            ui.on_export_gif(move || {
                if let Some(ui) = ui_w.upgrade() {
                    ui.invoke_start_configured_export("gif".into(), 0, 12);
                }
            });
        }
        {
            let ui_w = ui.as_weak();
            ui.on_export_png_seq(move || {
                if let Some(ui) = ui_w.upgrade() {
                    ui.invoke_start_configured_export("png".into(), 1, 15);
                }
            });
        }
        {
            let ui_w = ui.as_weak();
            ui.on_export_wav(move || {
                if let Some(ui) = ui_w.upgrade() {
                    ui.invoke_start_configured_export("wav".into(), 1, 15);
                }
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
                    "left" => (160.0, 400.0),
                    "right" => (210.0, 480.0),
                    "timeline" => (200.0, 520.0),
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
                st.borrow_mut().force_close = true;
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
            ui.on_cancel_render(move || {
                st.borrow().render_cancel.store(true, Ordering::SeqCst);
            });
        }

        // Command palette
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_update_command_query(move |q| {
                let Some(ui) = ui_w.upgrade() else { return };
                Self::refresh_commands(&ui, &st, q.as_str());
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
                Self::refresh_commands(&ui, &st, ui.get_command_query().as_str());
                match id.as_str() {
                    "play-pause" => ui.invoke_toggle_play(),
                    "split" => ui.invoke_split_at_playhead(),
                    "duplicate" => ui.invoke_duplicate_selected(),
                    "delete" => ui.invoke_delete_selected(),
                    "ripple-delete" => ui.invoke_ripple_delete_selected_clip(),
                    "export-dialog" => ui.set_export_dialog_open(true),
                    "export-gif" => ui.invoke_export_gif(),
                    "export-png" => ui.invoke_export_png_seq(),
                    "export-wav" => ui.invoke_export_wav(),
                    "undo" => ui.invoke_undo(),
                    "redo" => ui.invoke_redo(),
                    "toggle-theme" => ui.invoke_toggle_theme(),
                    "toggle-locale" => ui.invoke_toggle_locale(),
                    "about" => ui.set_about_open(true),
                    _ => {}
                }
            });
        }
    }

    fn stop_ffplay_audio(state: &Rc<RefCell<NleState>>) {
        if let Some((mut child, tmp_wav)) = state.borrow_mut().ffplay_child.take() {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(tmp_wav);
        }
    }

    fn maybe_start_ffplay_audio(state: &Rc<RefCell<NleState>>) {
        Self::stop_ffplay_audio(state);
        let (tl, audios, handle_present, start_sec, speed) = {
            let s = state.borrow();
            (
                s.timeline.clone(),
                s.imported_audios.clone(),
                s.tokio_handle.is_some(),
                s.timeline.playhead_sec,
                s.speed,
            )
        };
        // Skip spawning external audio player in headless test mode or reverse/fast shuttle.
        if !handle_present || (speed - 1.0).abs() > 0.05 {
            return;
        }
        let has_audio = tl
            .tracks
            .iter()
            .any(|t| t.kind == TrackKind::Audio && tl.is_track_active(t.id) && !t.clips.is_empty());
        if !has_audio {
            return;
        }
        let tmp_wav = std::env::temp_dir().join(format!(
            "slintrust_vs_preview_{}.wav",
            std::process::id()
        ));
        let cancel = Arc::new(AtomicBool::new(false));
        let end_sec = tl.in_out_range().map(|(_, o)| o).unwrap_or_else(|| tl.total_duration_sec().max(1.0));
        if end_sec <= start_sec + 0.05 {
            return;
        }
        if export_wav_mixdown_range(
            &tl,
            &audios,
            Some((start_sec, end_sec)),
            &tmp_wav,
            22_050,
            &cancel,
            |_, _, _| {},
        )
        .is_err()
        {
            return;
        }
        if let Ok(child) = Command::new("ffplay")
            .args(["-nodisp", "-autoexit", "-loglevel", "quiet"])
            .arg(&tmp_wav)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            state.borrow_mut().ffplay_child = Some((child, tmp_wav));
        } else {
            let _ = std::fs::remove_file(&tmp_wav);
        }
    }

    fn handle_lane_pointer_move(
        ui: &VideoStudioWindow,
        state: &Rc<RefCell<NleState>>,
        mouse_x: f32,
        mouse_y: f32,
    ) {
        let mode_opt = state.borrow().active_drag.as_ref().map(|d| d.mode.clone());
        let Some(mode) = mode_opt else {
            return;
        };

        if let ClipDragMode::Pan {
            start_mouse_x,
            orig_scroll_x_sec,
        } = mode
        {
            let ph_x = {
                let mut s = state.borrow_mut();
                let delta_sec =
                    ((start_mouse_x - mouse_x) / s.timeline.px_per_sec.max(1.0)) as f64;
                let max_s = Self::max_scroll_sec(ui, &s.timeline);
                s.timeline.scroll_x_sec = (orig_scroll_x_sec + delta_sec).clamp(0.0, max_s);
                ((s.timeline.playhead_sec - s.timeline.scroll_x_sec) as f32) * s.timeline.px_per_sec
            };
            ui.set_playhead_x(ph_x);
            Self::sync_timeline_ui(ui, state);
            return;
        }

        let (changed_track, cross_track, snap_guide_x): (Option<usize>, bool, Option<f32>) = {
            let mut s = state.borrow_mut();
            let pps = s.timeline.px_per_sec.max(1.0);
            let scroll_x = s.timeline.scroll_x_sec;
            let mut cross = false;
            let (tid, snap_res) = match mode {
                ClipDragMode::Move {
                    track_id,
                    clip_id,
                    drag_offset_px,
                } => {
                    let target_x = (mouse_x - drag_offset_px).max(0.0);
                    let sec = (target_x / pps) as f64 + scroll_x;
                    // Cross-track move when vertical drag leaves the 54px lane bounds
                    let track_delta = ((mouse_y - 27.0) / 54.0).round() as isize;
                    let desired_tid = (track_id as isize + track_delta)
                        .clamp(0, s.timeline.tracks.len().saturating_sub(1) as isize)
                        as usize;
                    let cur_tid = s
                        .timeline
                        .find_clip(clip_id)
                        .map(|c| c.track_id)
                        .unwrap_or(track_id);
                    let res = if desired_tid != cur_tid {
                        let r = s.timeline.move_clip_to_track(clip_id, desired_tid, sec);
                        if r.changed {
                            cross = true;
                            r
                        } else {
                            s.timeline.move_clip_snapped(clip_id, sec)
                        }
                    } else {
                        s.timeline.move_clip_snapped(clip_id, sec)
                    };
                    (cur_tid, res)
                }
                ClipDragMode::TrimLeft {
                    track_id,
                    clip_id,
                    start_mouse_x,
                    orig_start_sec,
                } => {
                    let desired_start = orig_start_sec + ((mouse_x - start_mouse_x) / pps) as f64;
                    let cur_start = s
                        .timeline
                        .find_clip(clip_id)
                        .map(|c| c.start_sec)
                        .unwrap_or(orig_start_sec);
                    let res = s
                        .timeline
                        .trim_clip_left_snapped(clip_id, desired_start - cur_start);
                    (track_id, res)
                }
                ClipDragMode::TrimRight {
                    track_id,
                    clip_id,
                    start_mouse_x,
                    orig_end_sec,
                } => {
                    let desired_end = orig_end_sec + ((mouse_x - start_mouse_x) / pps) as f64;
                    let cur_end = s
                        .timeline
                        .find_clip(clip_id)
                        .map(|c| c.end_sec())
                        .unwrap_or(orig_end_sec);
                    let res = s
                        .timeline
                        .trim_clip_right_snapped(clip_id, desired_end - cur_end);
                    (track_id, res)
                }
                ClipDragMode::Pan { .. } => unreachable!(),
            };

            let guide_px = snap_res
                .snap_guide_sec
                .map(|g| ((g - scroll_x) as f32) * pps);

            if snap_res.changed {
                if let Some(d) = s.active_drag.as_mut() {
                    d.moved_any = true;
                }
                s.dirty = true;
                s.cache_epoch += 1;
                s.frame_cache.clear();
                (Some(tid), cross, guide_px)
            } else {
                (None, false, guide_px)
            }
        };

        if let Some(gx) = snap_guide_x {
            ui.set_snap_guide_x(gx);
            ui.set_snap_guide_visible(true);
        } else {
            ui.set_snap_guide_visible(false);
        }

        if let Some(tid) = changed_track {
            if cross_track {
                Self::sync_timeline_ui(ui, state);
            } else {
                Self::sync_single_track_row(ui, state, tid);
            }
            Self::sync_inspector(ui, state);
            Self::sync_playhead_and_preview(ui, state);
        }
    }

    fn save_project_impl(
        ui: &VideoStudioWindow,
        state: &Rc<RefCell<NleState>>,
        path: &Path,
    ) -> Result<(), String> {
        let doc = {
            let s = state.borrow();
            SlprojDocument::from_state(&s.timeline, s.media_assets.clone())
        };
        doc.save_to_path(path)?;
        {
            let mut s = state.borrow_mut();
            s.project_path = Some(path.to_path_buf());
            s.dirty = false;
            s.undo = UndoStack::new(128);
            s.settings.record_recent_file(&path.display().to_string());
            let _ = save_settings_atomic(&s.settings_path, &s.settings);
        }
        Self::sync_all(ui, state);
        ui.set_status_text(format!("Saved project: {}", path.display()).into());
        Ok(())
    }

    fn load_project_impl(
        ui: &VideoStudioWindow,
        state: &Rc<RefCell<NleState>>,
        path: &Path,
    ) -> Result<(), String> {
        let doc = SlprojDocument::load_from_path(path)?;
        let (tl, assets) = doc.into_timeline_and_assets();
        {
            let mut s = state.borrow_mut();
            s.timeline = tl;
            s.project_path = Some(path.to_path_buf());
            s.dirty = false;
            s.undo = UndoStack::new(128);
            s.cache_epoch += 1;
            s.frame_cache.clear();
            s.settings.record_recent_file(&path.display().to_string());
            let _ = save_settings_atomic(&s.settings_path, &s.settings);
        }
        // Re-hydrate any referenced external media files gracefully
        for asset in assets {
            if let Some(ref fpath) = asset.file_path {
                let p = PathBuf::from(fpath);
                if p.exists() {
                    let _ = Self::register_media_into_bin(state, &p, Some(asset.source_id.clone()));
                } else {
                    state.borrow_mut().logger.record(
                        "WARN",
                        "project",
                        &format!("Missing external media asset: {}", p.display()),
                    );
                }
            }
        }
        Self::sync_all(ui, state);
        ui.set_status_text(format!("Opened project: {}", path.display()).into());
        Ok(())
    }

    fn register_media_into_bin(
        state: &Rc<RefCell<NleState>>,
        path: &Path,
        override_source_id: Option<String>,
    ) -> Result<(String, String, String, f64, Vec<f32>), String> {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Media")
            .to_string();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        if ext == "wav" {
            let raw = std::fs::read(path).map_err(|e| format!("WAV read error: {e}"))?;
            let audio = decode_wav_bytes(&raw)?;
            let src_id = override_source_id.unwrap_or_else(|| format!("wav_{name}"));
            let dur = audio.duration_sec;
            let peaks = audio.waveform_peaks.clone();
            let meta = format!("{}Hz WAV • {:.1}s", audio.sample_rate, dur);
            let mut s = state.borrow_mut();
            let exists = s.imported_audios.contains_key(&src_id);
            s.imported_audios.insert(src_id.clone(), audio);
            if !exists {
                s.media_bin_model.push(MediaBinItem {
                    source_id: src_id.clone().into(),
                    label: name.clone().into(),
                    kind: "Audio".into(),
                    duration_text: format!("{dur:.1}s").into(),
                    meta_text: meta.clone().into(),
                    color_swatch: parse_color("#16a34a"),
                    thumbnail: Image::default(),
                    has_thumbnail: false,
                });
                s.media_assets.push(ProjectMediaAsset {
                    source_id: src_id.clone(),
                    label: name.clone(),
                    kind: "Audio".into(),
                    duration_sec: dur,
                    color_hex: "#16a34a".into(),
                    meta_text: meta,
                    file_path: Some(path.display().to_string()),
                });
            }
            return Ok((src_id, name, "Audio".into(), dur, peaks));
        }

        if ext == "gif" {
            let raw = std::fs::read(path).map_err(|e| format!("GIF read error: {e}"))?;
            let video = decode_gif_video(&raw)?;
            let src_id = override_source_id.unwrap_or_else(|| format!("gif_{name}"));
            let dur = video.duration_sec;
            let meta = format!("{}x{} GIF • {:.1}s", video.width, video.height, dur);
            let thumb_img = video
                .frames
                .first()
                .map(|f| rgba_source_to_slint_image(&make_rgba_thumbnail(f, 64, 48)))
                .unwrap_or_default();
            let mut s = state.borrow_mut();
            let exists = s.imported_videos.contains_key(&src_id);
            s.imported_videos.insert(src_id.clone(), video);
            if !exists {
                s.media_bin_model.push(MediaBinItem {
                    source_id: src_id.clone().into(),
                    label: name.clone().into(),
                    kind: "Video".into(),
                    duration_text: format!("{dur:.1}s").into(),
                    meta_text: meta.clone().into(),
                    color_swatch: parse_color("#9333ea"),
                    thumbnail: thumb_img,
                    has_thumbnail: true,
                });
                s.media_assets.push(ProjectMediaAsset {
                    source_id: src_id.clone(),
                    label: name.clone(),
                    kind: "Video".into(),
                    duration_sec: dur,
                    color_hex: "#9333ea".into(),
                    meta_text: meta,
                    file_path: Some(path.display().to_string()),
                });
            }
            return Ok((src_id, name, "Video".into(), dur, Vec::new()));
        }

        if matches!(ext.as_str(), "mp4" | "mov" | "mkv" | "webm" | "avi") {
            let video = decode_video_proxy_via_ffmpeg(path)?;
            let src_id = override_source_id.unwrap_or_else(|| format!("vid_{name}"));
            let dur = video.duration_sec;
            let meta = format!("Proxy {}f • {:.1}s", video.frames.len(), dur);
            let thumb_img = video
                .frames
                .first()
                .map(|f| rgba_source_to_slint_image(&make_rgba_thumbnail(f, 64, 48)))
                .unwrap_or_default();
            let mut s = state.borrow_mut();
            let exists = s.imported_videos.contains_key(&src_id);
            s.imported_videos.insert(src_id.clone(), video);
            if !exists {
                s.media_bin_model.push(MediaBinItem {
                    source_id: src_id.clone().into(),
                    label: name.clone().into(),
                    kind: "Video".into(),
                    duration_text: format!("{dur:.1}s").into(),
                    meta_text: meta.clone().into(),
                    color_swatch: parse_color("#0284c7"),
                    thumbnail: thumb_img,
                    has_thumbnail: true,
                });
                s.media_assets.push(ProjectMediaAsset {
                    source_id: src_id.clone(),
                    label: name.clone(),
                    kind: "Video".into(),
                    duration_sec: dur,
                    color_hex: "#0284c7".into(),
                    meta_text: meta,
                    file_path: Some(path.display().to_string()),
                });
            }
            return Ok((src_id, name, "Video".into(), dur, Vec::new()));
        }

        // Static image (PNG/JPG/WebP/BMP)
        let raw = std::fs::read(path).map_err(|e| format!("Image read error: {e}"))?;
        let img = image::load_from_memory(&raw).map_err(|e| format!("Image decode error: {e}"))?;
        let rgba = img.to_rgba8();
        let (w, h) = rgba.dimensions();
        let img_src = ImageSource {
            width: w,
            height: h,
            rgba: rgba.into_raw(),
        };
        let thumb_img = rgba_source_to_slint_image(&make_rgba_thumbnail(&img_src, 64, 48));
        let src_id = override_source_id.unwrap_or_else(|| format!("img_{name}"));
        let meta = format!("{w}x{h} • 4.0s");
        let mut s = state.borrow_mut();
        let exists = s.imported.contains_key(&src_id);
        s.imported.insert(src_id.clone(), img_src);
        if !exists {
            s.media_bin_model.push(MediaBinItem {
                source_id: src_id.clone().into(),
                label: name.clone().into(),
                kind: "Video".into(),
                duration_text: "4.0s".into(),
                meta_text: meta.clone().into(),
                color_swatch: parse_color("#db2777"),
                thumbnail: thumb_img,
                has_thumbnail: true,
            });
            s.media_assets.push(ProjectMediaAsset {
                source_id: src_id.clone(),
                label: name.clone(),
                kind: "Video".into(),
                duration_sec: 4.0,
                color_hex: "#db2777".into(),
                meta_text: meta,
                file_path: Some(path.display().to_string()),
            });
        }
        Ok((src_id, name, "Video".into(), 4.0, Vec::new()))
    }

    fn import_media_path_impl(
        ui: &VideoStudioWindow,
        state: &Rc<RefCell<NleState>>,
        path: &Path,
    ) -> Result<String, String> {
        let (src_id, name, kind, dur, peaks) = Self::register_media_into_bin(state, path, None)?;
        let target_kind = if kind == "Audio" {
            TrackKind::Audio
        } else {
            TrackKind::Video
        };
        {
            let mut s = state.borrow_mut();
            if let Some(tid) = resolve_target_track_id(&s.timeline, target_kind, false) {
                let start = s.timeline.playhead_sec;
                let before = s.timeline.clone();
                let cid = s.timeline.add_clip(TimelineClip {
                    id: 0,
                    track_id: tid,
                    label: name.clone(),
                    source_id: src_id,
                    start_sec: start,
                    duration_sec: dur,
                    source_offset_sec: 0.0,
                    color_hex: if kind == "Audio" { "#16a34a" } else { "#db2777" }.into(),
                    transition_in: TransitionKind::Crossfade,
                    transition_dur_sec: 0.5,
                    grade: ColorGrade::default(),
                    overlay_text: String::new(),
                    opacity: 1.0,
                    volume: 1.0,
                    waveform_peaks: peaks,
                });
                if let Some(id) = cid {
                    s.timeline.move_clip(id, start);
                    s.timeline.select_clip(Some(id));
                }
                let after = s.timeline.clone();
                s.undo.push("Import media clip", before, after);
                s.dirty = true;
                s.cache_epoch += 1;
                s.frame_cache.clear();
            }
        }
        Self::sync_all(ui, state);
        Ok(format!("Imported {name} ({kind}) to Media Bin & Timeline"))
    }

    fn start_playback_timer(ui: &VideoStudioWindow, state: &Rc<RefCell<NleState>>) {
        Self::maybe_start_ffplay_audio(state);
        let interval_ms = {
            let mut s = state.borrow_mut();
            s.playback_last_tick = Some(Instant::now());
            ((1000.0 / (s.timeline.fps * s.speed.abs().max(0.25) as f64)).round() as u64)
                .clamp(16, 60)
        };
        let st = state.clone();
        let ui_w = ui.as_weak();
        state.borrow_mut().playback_timer.start(
            TimerMode::Repeated,
            Duration::from_millis(interval_ms),
            move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let (stop_now, scrolled) = {
                    let mut s = st.borrow_mut();
                    let now = Instant::now();
                    let elapsed = s
                        .playback_last_tick
                        .map(|prev| now.duration_since(prev).as_secs_f64())
                        .unwrap_or(1.0 / s.timeline.fps)
                        .clamp(0.001, 0.25);
                    s.playback_last_tick = Some(now);
                    let dt = elapsed * s.speed as f64;
                    let dur = s.timeline.total_duration_sec().max(1.0);
                    let (range_lo, range_hi) = s.timeline.in_out_range().unwrap_or((0.0, dur));
                    let next = s.timeline.playhead_sec + dt;
                    let stop = if dt >= 0.0 {
                        if next < range_hi {
                            s.timeline.set_playhead(next);
                            false
                        } else if s.looping {
                            s.timeline.set_playhead(range_lo);
                            false
                        } else {
                            s.timeline.set_playhead(range_hi);
                            s.playing = false;
                            s.playback_last_tick = None;
                            true
                        }
                    } else if next > range_lo {
                        s.timeline.set_playhead(next);
                        false
                    } else if s.looping {
                        s.timeline.set_playhead(range_hi);
                        false
                    } else {
                        s.timeline.set_playhead(range_lo);
                        s.playing = false;
                        s.playback_last_tick = None;
                        true
                    };

                    // Auto-scroll timeline horizontally if playhead leaves visible viewport
                    let view_w = ui.get_timeline_lane_width().max(640.0) as f64;
                    let view_sec = (view_w / s.timeline.px_per_sec.max(1.0) as f64).max(1.0);
                    let ph = s.timeline.playhead_sec;
                    let mut scrolled = false;
                    if ph > s.timeline.scroll_x_sec + view_sec * 0.92 {
                        let max_s = Self::max_scroll_sec(&ui, &s.timeline);
                        s.timeline.scroll_x_sec = (ph - view_sec * 0.15).clamp(0.0, max_s);
                        scrolled = true;
                    } else if ph < s.timeline.scroll_x_sec {
                        s.timeline.scroll_x_sec = ph.max(0.0);
                        scrolled = true;
                    }
                    (stop, scrolled)
                };
                if scrolled {
                    Self::sync_timeline_ui(&ui, &st);
                }
                if stop_now {
                    ui.set_playing(false);
                    st.borrow_mut().playback_timer.stop();
                    Self::stop_ffplay_audio(&st);
                    Self::sync_playhead_and_preview(&ui, &st);
                } else {
                    Self::sync_playhead_and_preview(&ui, &st);
                }
            },
        );
    }

    fn spawn_render_job(
        ui: &VideoStudioWindow,
        state: &Rc<RefCell<NleState>>,
        job: RenderJobKind,
    ) {
        if ui.get_rendering() {
            ui.set_status_text("Export already in progress".into());
            return;
        }
        let use_in_out = ui.get_export_in_out_only();
        let (tl, imported, imported_videos, imported_audios, export_range, handle_opt, cancel) = {
            let s = state.borrow();
            s.render_cancel.store(false, Ordering::SeqCst);
            let range = if use_in_out {
                s.timeline.in_out_range()
            } else {
                None
            };
            (
                s.timeline.clone(),
                s.imported.clone(),
                s.imported_videos.clone(),
                s.imported_audios.clone(),
                range,
                s.tokio_handle.clone(),
                s.render_cancel.clone(),
            )
        };

        let Some(handle) = handle_opt else {
            ui.set_status_text("Background runtime unavailable in headless mode".into());
            return;
        };

        state
            .borrow_mut()
            .logger
            .record("INFO", "export", "Starting background render job");
        ui.set_rendering(true);
        ui.set_render_progress(0.0);
        ui.set_render_status_text("Rendering...".into());

        let ui_w = ui.as_weak();
        handle.spawn_blocking(move || {
            let ui_prog = ui_w.clone();
            let result: Result<String, String> = match job {
                RenderJobKind::Mp4 {
                    path,
                    width,
                    height,
                    fps,
                } => export_mp4_via_ffmpeg_range(
                    &tl,
                    &imported,
                    &imported_videos,
                    &imported_audios,
                    export_range,
                    &path,
                    width,
                    height,
                    fps,
                    &cancel,
                    |p, cur, tot| {
                        let w = ui_prog.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = w.upgrade() {
                                ui.set_render_progress(p);
                                ui.set_render_status_text(
                                    format!("MP4 frame {cur}/{tot} ({:.0}%)", p * 100.0).into(),
                                );
                            }
                        });
                    },
                )
                .map(|n| format!("Exported {n} MP4 (H.264) frames to {}", path.display())),
                RenderJobKind::Gif {
                    path,
                    width,
                    height,
                    fps,
                } => export_animated_gif_range(
                    &tl,
                    &imported,
                    &imported_videos,
                    &imported_audios,
                    export_range,
                    &path,
                    width,
                    height,
                    fps,
                    &cancel,
                    |p, cur, tot| {
                        let w = ui_prog.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = w.upgrade() {
                                ui.set_render_progress(p);
                                ui.set_render_status_text(
                                    format!("GIF frame {cur}/{tot} ({:.0}%)", p * 100.0).into(),
                                );
                            }
                        });
                    },
                )
                .map(|n| format!("Exported {n} GIF frames to {}", path.display())),
                RenderJobKind::PngSeq {
                    dir,
                    width,
                    height,
                    fps,
                } => export_png_sequence_range(
                    &tl,
                    &imported,
                    &imported_videos,
                    &imported_audios,
                    export_range,
                    &dir,
                    width,
                    height,
                    fps,
                    0,
                    &cancel,
                    |p, cur, tot| {
                        let w = ui_prog.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = w.upgrade() {
                                ui.set_render_progress(p);
                                ui.set_render_status_text(
                                    format!("PNG frame {cur}/{tot} ({:.0}%)", p * 100.0).into(),
                                );
                            }
                        });
                    },
                )
                .map(|n| format!("Exported {n} PNG frames to {}", dir.display())),
                RenderJobKind::Wav(path) => export_wav_mixdown_range(
                    &tl,
                    &imported_audios,
                    export_range,
                    &path,
                    44_100,
                    &cancel,
                    |p, _, _| {
                        let w = ui_prog.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = w.upgrade() {
                                ui.set_render_progress(p);
                                ui.set_render_status_text(
                                    format!("WAV mixdown ({:.0}%)", p * 100.0).into(),
                                );
                            }
                        });
                    },
                )
                .map(|samples| format!("Exported {samples} stereo samples to {}", path.display())),
            };

            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = ui_w.upgrade() {
                    ui.set_rendering(false);
                    match result {
                        Ok(msg) => {
                            ui.set_render_progress(1.0);
                            ui.set_render_status_text("Render complete".into());
                            ui.set_status_text(msg.into());
                        }
                        Err(err) => {
                            ui.set_render_status_text(err.clone().into());
                            ui.set_status_text(err.into());
                        }
                    }
                }
            });
        });
    }

    fn refresh_commands(ui: &VideoStudioWindow, state: &Rc<RefCell<NleState>>, query: &str) {
        let items: Vec<CommandPaletteItem> = state
            .borrow()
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

    fn sync_all(ui: &VideoStudioWindow, state: &Rc<RefCell<NleState>>) {
        Self::sync_timeline_ui(ui, state);
        Self::sync_inspector(ui, state);
        Self::sync_playhead_and_preview(ui, state);
        let s = state.borrow();
        ui.set_can_undo(s.undo.can_undo());
        ui.set_can_redo(s.undo.can_redo());
        let proj_name = s
            .project_path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("Untitled.slproj");
        let is_dirty = s.dirty || s.undo.can_undo();
        ui.set_project_label(
            if is_dirty {
                format!("{proj_name} *")
            } else {
                proj_name.to_string()
            }
            .into(),
        );
        let recents: Vec<SharedString> = s
            .settings
            .recent_files
            .iter()
            .filter(|p| p.ends_with(".slproj") || p.ends_with(".json"))
            .cloned()
            .map(SharedString::from)
            .collect();
        ui.set_recent_projects(ModelRc::new(VecModel::from(recents)));
    }

    fn build_track_item(
        tl: &TimelineState,
        tr: &ui_kit::timeline_state::TimelineTrack,
        vis_start: f64,
        vis_end: f64,
    ) -> TimelineTrackItem {
        let clips: Vec<TimelineClipItem> = tr
            .clips
            .iter()
            .filter(|c| c.end_sec() >= vis_start && c.start_sec <= vis_end)
            .map(|c| {
                let x_px = ((c.start_sec - tl.scroll_x_sec) as f32) * tl.px_per_sec;
                let w_px = (c.duration_sec as f32) * tl.px_per_sec;
                let badge = match c.transition_in {
                    TransitionKind::None => "",
                    TransitionKind::Crossfade => "FADE",
                    TransitionKind::WipeLeft => "WIPE",
                    TransitionKind::WipeUp => "UP",
                    TransitionKind::DipToBlack => "DIP",
                };
                TimelineClipItem {
                    clip_id: c.id as i32,
                    label: c.label.clone().into(),
                    x_px,
                    w_px,
                    clip_color: parse_color(&c.color_hex),
                    selected: tl.is_clip_selected(c.id),
                    transition_badge: badge.into(),
                    is_audio: tr.kind == TrackKind::Audio,
                    waveform_bars: ModelRc::new(VecModel::from(c.waveform_peaks.clone())),
                }
            })
            .collect();
        TimelineTrackItem {
            track_id: tr.id as i32,
            name: tr.name.clone().into(),
            kind: tr.kind.as_str().into(),
            muted: tr.muted,
            solo: tr.solo,
            locked: tr.locked,
            selected: tl.selected_track_id == tr.id,
            clips: ModelRc::new(VecModel::from(clips)),
        }
    }

    fn sync_single_track_row(
        ui: &VideoStudioWindow,
        state: &Rc<RefCell<NleState>>,
        track_id: usize,
    ) {
        let view_w = ui.get_timeline_lane_width().max(1100.0);
        let s = state.borrow();
        let tl = &s.timeline;
        let view_sec = (view_w as f64) / (tl.px_per_sec.max(1.0) as f64);
        let vis_start = (tl.scroll_x_sec - 0.5).max(0.0);
        let vis_end = tl.scroll_x_sec + view_sec + 0.5;
        if let Some(tr) = tl.tracks.get(track_id)
            && track_id < s.tracks_model.row_count()
        {
            let item = Self::build_track_item(tl, tr, vis_start, vis_end);
            s.tracks_model.set_row_data(track_id, item);
        }
        ui.set_total_duration_sec(tl.total_duration_sec() as f32);
    }

    fn sync_timeline_ui(ui: &VideoStudioWindow, state: &Rc<RefCell<NleState>>) {
        let view_w = ui.get_timeline_lane_width().max(1100.0);
        let s = state.borrow();
        let tl = &s.timeline;
        ui.set_px_per_sec(tl.px_per_sec);
        ui.set_scroll_x_sec(tl.scroll_x_sec as f32);
        ui.set_total_duration_sec(tl.total_duration_sec() as f32);
        ui.set_snap_enabled(tl.snap_enabled);
        ui.set_selected_clip_count(tl.selected_clip_ids.len() as i32);

        let markers: Vec<TimelineMarkerItem> = tl
            .markers
            .iter()
            .map(|m| TimelineMarkerItem {
                marker_id: m.id as i32,
                x_px: ((m.time_sec - tl.scroll_x_sec) as f32) * tl.px_per_sec,
                label: m.label.clone().into(),
                color: parse_color(&m.color_hex),
            })
            .collect();
        ui.set_timeline_markers(ModelRc::new(VecModel::from(markers)));

        if let Some((in_s, out_s)) = tl.in_out_range() {
            ui.set_in_out_active(true);
            ui.set_in_x_px(((in_s - tl.scroll_x_sec) as f32) * tl.px_per_sec);
            ui.set_out_x_px(((out_s - tl.scroll_x_sec) as f32) * tl.px_per_sec);
            ui.set_in_out_label(
                format!(
                    "{} - {}",
                    format_timecode(in_s, tl.fps),
                    format_timecode(out_s, tl.fps)
                )
                .into(),
            );
        } else {
            ui.set_in_out_active(false);
            ui.set_in_out_label("".into());
        }

        let ticks: Vec<RulerTickItem> = tl
            .ruler_ticks(view_w)
            .into_iter()
            .map(|tk| RulerTickItem {
                x_px: tk.x_px,
                label: tk.label.into(),
                is_major: tk.is_major,
            })
            .collect();
        ui.set_ruler_ticks(ModelRc::new(VecModel::from(ticks)));

        let view_sec = (view_w as f64) / (tl.px_per_sec.max(1.0) as f64);
        let vis_start = (tl.scroll_x_sec - 0.5).max(0.0);
        let vis_end = tl.scroll_x_sec + view_sec + 0.5;

        let track_items: Vec<TimelineTrackItem> = tl
            .tracks
            .iter()
            .map(|tr| Self::build_track_item(tl, tr, vis_start, vis_end))
            .collect();
        if s.tracks_model.row_count() == track_items.len() {
            for (i, item) in track_items.into_iter().enumerate() {
                s.tracks_model.set_row_data(i, item);
            }
        } else {
            s.tracks_model.set_vec(track_items);
        }
    }

    fn sync_inspector(ui: &VideoStudioWindow, state: &Rc<RefCell<NleState>>) {
        let (clip_opt, track_kind_str) = {
            let s = state.borrow();
            let c = s.timeline.selected_clip().cloned();
            let kind = c
                .as_ref()
                .and_then(|cl| s.timeline.tracks.get(cl.track_id))
                .map(|tr| tr.kind.as_str())
                .unwrap_or("");
            (c, kind)
        };
        state.borrow_mut().suppress_inspector_sync = true;
        if let Some(c) = clip_opt {
            ui.set_selected_clip_id(c.id as i32);
            ui.set_sel_clip_track_kind(track_kind_str.into());
            ui.set_sel_clip_label(c.label.into());
            ui.set_sel_clip_timing(
                format!(
                    "Start: {:.2}s  |  Dur: {:.2}s  |  Track #{}",
                    c.start_sec, c.duration_sec, c.track_id
                )
                .into(),
            );
            ui.set_sel_transition_idx(c.transition_in.to_index() as i32);
            ui.set_sel_transition_dur(c.transition_dur_sec as f32);
            ui.set_sel_grade_preset_idx(c.grade.preset.to_index() as i32);
            ui.set_sel_brightness(c.grade.brightness);
            ui.set_sel_contrast(c.grade.contrast);
            ui.set_sel_saturation(c.grade.saturation);
            ui.set_sel_temperature(c.grade.temperature);
            ui.set_sel_vignette(c.grade.vignette);
            ui.set_sel_opacity(c.opacity);
            ui.set_sel_volume(c.volume);
            ui.set_sel_clip_overlay_text(c.overlay_text.into());
        } else {
            ui.set_selected_clip_id(-1);
            ui.set_sel_clip_track_kind("".into());
            ui.set_sel_clip_label("No clip selected".into());
            ui.set_sel_clip_timing("Click any clip on the timeline".into());
            ui.set_sel_transition_idx(0);
            ui.set_sel_transition_dur(0.0);
            ui.set_sel_grade_preset_idx(0);
            ui.set_sel_brightness(0.0);
            ui.set_sel_contrast(1.0);
            ui.set_sel_saturation(1.0);
            ui.set_sel_temperature(0.0);
            ui.set_sel_vignette(0.0);
            ui.set_sel_opacity(1.0);
            ui.set_sel_volume(0.8);
            ui.set_sel_clip_overlay_text("".into());
        }
        state.borrow_mut().suppress_inspector_sync = false;
    }

    fn sync_playhead_and_preview(ui: &VideoStudioWindow, state: &Rc<RefCell<NleState>>) {
        let wgpu_active = ui.get_wgpu_active();
        let (t, dur, fps, playhead_x, vu_l, vu_r, cpu_frame) = {
            let mut s = state.borrow_mut();
            let t = s.timeline.playhead_sec;
            let dur = s.timeline.total_duration_sec().max(1.0);
            let fps = s.timeline.fps;
            let playhead_x = ((t - s.timeline.scroll_x_sec) as f32) * s.timeline.px_per_sec;

            // Update WGPU shader params if feature enabled (dynamic bottom-most Video track, no hardcoded track_id)
            #[cfg(feature = "wgpu-preview")]
            if let Some(ref gpu_arc) = s.gpu_params {
                let active = s.timeline.active_clips_at(t);
                let main_v = active
                    .iter()
                    .filter(|a| a.track_kind == TrackKind::Video)
                    .max_by_key(|a| a.track_id);
                let mut gp = gpu_arc.lock().unwrap();
                gp.time_sec = main_v.map(|a| a.local_time_sec as f32).unwrap_or(t as f32);
                if let Some(v) = main_v {
                    gp.brightness = v.clip.grade.brightness;
                    gp.contrast = v.clip.grade.contrast;
                    gp.saturation = v.clip.grade.saturation;
                    gp.temperature = v.clip.grade.temperature;
                    gp.vignette = v.clip.grade.vignette;
                    gp.transition_progress = v.transition_progress;
                    gp.scene_index = match v.clip.source_id.as_str() {
                        "scene_sunset" => 1.0,
                        "scene_aurora" => 2.0,
                        _ => 0.0,
                    };
                } else {
                    gp.brightness = 0.0;
                    gp.contrast = 1.0;
                    gp.saturation = 1.0;
                    gp.temperature = 0.0;
                    gp.vignette = 0.0;
                    gp.transition_progress = 0.0;
                }
            }

            if wgpu_active {
                // Skip redundant CPU full-frame synthesis when WGPU shader preview is active!
                let (vl, vr) = compute_audio_vu_with_media(&s.timeline, t, &s.imported_audios);
                (t, dur, fps, playhead_x, vl, vr, None)
            } else {
                let frame_bucket = ((t * fps).round() as u64) | (s.cache_epoch << 32);
                if let Some(hit) = s.frame_cache.get(&frame_bucket).cloned() {
                    let (vl, vr) = (hit.vu_left, hit.vu_right);
                    (t, dur, fps, playhead_x, vl, vr, Some((hit, true)))
                } else {
                    let composed = compose_frame_with_media(
                        &s.timeline,
                        t,
                        640,
                        360,
                        &s.imported,
                        &s.imported_videos,
                        &s.imported_audios,
                    );
                    let (vl, vr) = (composed.vu_left, composed.vu_right);
                    let bytes = composed.rgba.len();
                    s.frame_cache.insert(frame_bucket, composed.clone(), bytes);
                    (t, dur, fps, playhead_x, vl, vr, Some((composed, false)))
                }
            }
        };

        ui.set_playhead_x(playhead_x);
        ui.set_position_ratio((t / dur).clamp(0.0, 1.0) as f32);
        ui.set_current_timecode(format_timecode(t, fps).into());
        ui.set_total_timecode(format_timecode(dur, fps).into());
        ui.set_vu_left(vu_l);
        ui.set_vu_right(vu_r);

        if let Some((frame, from_cache)) = cpu_frame {
            let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(frame.width, frame.height);
            buf.make_mut_bytes().copy_from_slice(&frame.rgba);
            ui.set_preview_image(Image::from_rgba8(buf));
            let tag = if from_cache { "LRU HIT" } else { "CPU RGBA8" };
            ui.set_preview_hud_text(
                format!(
                    "{}x{} | {} ({:.2} ms)",
                    frame.width, frame.height, tag, frame.render_ms
                )
                .into(),
            );
        } else {
            ui.set_preview_hud_text("640x360 | WGPU 30 WGSL Zero-Copy Shader".into());
            ui.window().request_redraw();
        }
    }
}

enum RenderJobKind {
    Mp4 {
        path: PathBuf,
        width: u32,
        height: u32,
        fps: u16,
    },
    Gif {
        path: PathBuf,
        width: u16,
        height: u16,
        fps: u16,
    },
    PngSeq {
        dir: PathBuf,
        width: u32,
        height: u32,
        fps: u16,
    },
    Wav(PathBuf),
}

fn resolve_target_track_id(
    timeline: &TimelineState,
    kind: TrackKind,
    prefer_top: bool,
) -> Option<usize> {
    if let Some(sel) = timeline.tracks.get(timeline.selected_track_id)
        && sel.kind == kind
        && !sel.locked
    {
        return Some(sel.id);
    }
    let matching = timeline
        .tracks
        .iter()
        .filter(|t| t.kind == kind && !t.locked);
    if prefer_top {
        matching.min_by_key(|t| t.id).map(|t| t.id)
    } else {
        matching.max_by_key(|t| t.id).map(|t| t.id)
    }
}

fn rgba_source_to_slint_image(src: &ImageSource) -> Image {
    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(src.width.max(1), src.height.max(1));
    let dst = buf.make_mut_bytes();
    let copy_len = dst.len().min(src.rgba.len());
    dst[..copy_len].copy_from_slice(&src.rgba[..copy_len]);
    Image::from_rgba8(buf)
}

fn parse_color(hex: &str) -> Color {
    let h = hex.trim().strip_prefix('#').unwrap_or("2563eb");
    if h.len() >= 6 {
        let r = u8::from_str_radix(&h[0..2], 16).unwrap_or(37);
        let g = u8::from_str_radix(&h[2..4], 16).unwrap_or(99);
        let b = u8::from_str_radix(&h[4..6], 16).unwrap_or(235);
        Color::from_rgb_u8(r, g, b)
    } else {
        Color::from_rgb_u8(37, 99, 235)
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
