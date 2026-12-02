use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use app_core::lru_cache::ByteBudgetLruCache;
use app_core::settings::{
    AppSettings, ThemeMode, default_monospace_font_family, load_settings, save_settings_atomic,
};
use desktop_integration::diagnostics::DiagnosticLogger;
use slint::{
    CloseRequestResponse, Color, ComponentHandle, Global, Image, LogicalSize, Model, ModelRc,
    Rgba8Pixel, SharedPixelBuffer, Timer, TimerMode, VecModel,
};
use ui_kit::command_registry::{CommandEntry, CommandRegistry};
use ui_kit::timeline_state::{
    ColorGrade, GradePreset, TimelineClip, TimelineState, TrackKind, TransitionKind,
    format_timecode,
};
use ui_kit::undo_stack::UndoStack;

use crate::compositor::{
    ComposedFrame, ImageSource, build_sample_timeline, compose_frame, generate_waveform_peaks,
};
use crate::exporter::{
    FfmpegBridge, export_animated_gif, export_png_sequence, export_wav_mixdown,
};
use crate::{
    CommandPaletteItem, MediaBinItem, RulerTickItem, ShortcutRowItem, TimelineClipItem,
    TimelineTrackItem, UiTokens, VideoStudioWindow,
};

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

struct ClipDragSession {
    clip_id: u64,
    drag_offset_px: f32,
    before: TimelineState,
    moved_any: bool,
}

struct NleState {
    timeline: TimelineState,
    tracks_model: Rc<VecModel<TimelineTrackItem>>,
    active_drag: Option<ClipDragSession>,
    imported: HashMap<String, ImageSource>,
    frame_cache: ByteBudgetLruCache<u64, ComposedFrame>,
    cache_epoch: u64,
    settings: AppSettings,
    settings_path: PathBuf,
    logger: DiagnosticLogger,
    tokio_handle: Option<tokio::runtime::Handle>,
    playing: bool,
    looping: bool,
    speed: f32,
    undo: UndoStack<TimelineState>,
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
        let _ = slint::select_bundled_translation("ja");

        let ffmpeg = FfmpegBridge::detect();
        ui.set_ffmpeg_status_text(ffmpeg.status_label.into());

        let mut commands = CommandRegistry::new();
        for (id, title, cat, shortcut, desc) in [
            ("play-pause", "Play / Pause Timeline", "Transport", "Space", "Toggle preview playback"),
            ("split", "Split Selected Clip at Playhead", "Edit", "S", "Cut clip at current playhead"),
            ("duplicate", "Duplicate Selected Clip", "Edit", "", "Clone selected clip on track"),
            ("delete", "Delete Selected Clip", "Edit", "Del", "Remove selected clip"),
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
                color_swatch: parse_color("#2563eb"),
            },
            MediaBinItem {
                source_id: "scene_sunset".into(),
                label: "Sunset Wave".into(),
                kind: "Video".into(),
                duration_text: "4.0s".into(),
                color_swatch: parse_color("#ea580c"),
            },
            MediaBinItem {
                source_id: "scene_aurora".into(),
                label: "Aurora Pulse".into(),
                kind: "Video".into(),
                duration_text: "4.0s".into(),
                color_swatch: parse_color("#059669"),
            },
            MediaBinItem {
                source_id: "scene_pip".into(),
                label: "PiP Scope Overlay".into(),
                kind: "Overlay".into(),
                duration_text: "4.0s".into(),
                color_swatch: parse_color("#7c3aed"),
            },
            MediaBinItem {
                source_id: "title".into(),
                label: "Lower-Third Title".into(),
                kind: "Title".into(),
                duration_text: "3.0s".into(),
                color_swatch: parse_color("#0891b2"),
            },
            MediaBinItem {
                source_id: "audio_pad".into(),
                label: "Synth Pad Audio".into(),
                kind: "Audio".into(),
                duration_text: "5.0s".into(),
                color_swatch: parse_color("#16a34a"),
            },
        ];
        ui.set_media_bin(ModelRc::new(VecModel::from(bin_items)));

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
            active_drag: None,
            imported: HashMap::new(),
            frame_cache: ByteBudgetLruCache::new(32 * 1024 * 1024, 48),
            cache_epoch: 1,
            settings,
            settings_path: services.settings_path,
            logger: services.logger,
            tokio_handle: services.tokio_handle,
            playing: false,
            looping: true,
            speed: 1.0,
            undo: UndoStack::new(128),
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
        self.state.borrow().undo.can_undo()
    }

    pub fn request_close(&self, ui: &VideoStudioWindow) -> CloseRequestResponse {
        let should_prompt = !self.state.borrow().force_close && self.has_unsaved_changes();
        if should_prompt {
            ui.set_close_confirm_open(true);
            ui.invoke_focus_close_confirm();
            CloseRequestResponse::KeepWindowShown
        } else {
            Self::persist_layout_settings(ui, &self.state);
            CloseRequestResponse::HideWindow
        }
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
            let ui_w = ui.as_weak();
            ui.on_toggle_locale(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let next = if ui.get_locale_code() == "ja" { "en" } else { "ja" };
                let _ = slint::select_bundled_translation(next);
                ui.set_locale_code(next.into());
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
                    .set_title("Import Image Media")
                    .set_parent(&parent)
                    .add_filter("Images (PNG/JPG/WebP)", &["png", "jpg", "jpeg", "webp", "bmp"]);
                let ui_w2 = ui_w.clone();
                handle.spawn(async move {
                    if let Some(file) = dialog.pick_file().await {
                        let path = file.path().to_path_buf();
                        let loaded = std::fs::read(&path).and_then(|raw| {
                            image::load_from_memory(&raw)
                                .map_err(|e| std::io::Error::other(e.to_string()))
                        });
                        let _ = slint::invoke_from_event_loop(move || {
                            let Some(ui) = ui_w2.upgrade() else { return };
                            let Some(st_rc) = ACTIVE_VS_STATE
                                .with(|slot| slot.borrow().as_ref().and_then(|w| w.upgrade()))
                            else {
                                return;
                            };
                            match loaded {
                                Ok(img) => {
                                    let rgba = img.to_rgba8();
                                    let (w, h) = rgba.dimensions();
                                    let name = path
                                        .file_name()
                                        .and_then(|n| n.to_str())
                                        .unwrap_or("Image")
                                        .to_string();
                                    let src_id = format!("img_{name}");
                                    {
                                        let mut s = st_rc.borrow_mut();
                                        s.imported.insert(
                                            src_id.clone(),
                                            ImageSource {
                                                width: w,
                                                height: h,
                                                rgba: rgba.into_raw(),
                                            },
                                        );
                                        if s.timeline.tracks.get(1).is_some_and(|t| t.locked) {
                                            ui.set_status_text("Track V1 is locked — unlock (L) to import".into());
                                            return;
                                        }
                                        let start = s.timeline.total_duration_sec();
                                        let before = s.timeline.clone();
                                        let cid = s.timeline.add_clip(TimelineClip {
                                            id: 0,
                                            track_id: 1,
                                            label: name,
                                            source_id: src_id,
                                            start_sec: start,
                                            duration_sec: 4.0,
                                            source_offset_sec: 0.0,
                                            color_hex: "#db2777".into(),
                                            transition_in: TransitionKind::Crossfade,
                                            transition_dur_sec: 0.6,
                                            grade: ColorGrade::default(),
                                            overlay_text: String::new(),
                                            opacity: 1.0,
                                            volume: 1.0,
                                            waveform_peaks: Vec::new(),
                                        });
                                        s.timeline.selected_clip_id = cid;
                                        let after = s.timeline.clone();
                                        s.undo.push("Import image clip", before, after);
                                        s.cache_epoch += 1;
                                        s.frame_cache.clear();
                                        s.settings.record_recent_file(&path.display().to_string());
                                        let _ = save_settings_atomic(&s.settings_path, &s.settings);
                                    }
                                    Self::sync_all(&ui, &st_rc);
                                    ui.set_status_text("Imported image onto V1 timeline".into());
                                }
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
                    let (track_id, dur, color, peaks, overlay_text) = match kind.as_str() {
                        "Overlay" => (0, 4.0, "#7c3aed", Vec::new(), String::new()),
                        "Title" => (2, 3.0, "#0891b2", Vec::new(), "NEW LOWER-THIRD TITLE".into()),
                        "Audio" => (3, 5.0, "#16a34a", generate_waveform_peaks(src_id.as_str(), 24), String::new()),
                        _ => (1, 4.0, "#2563eb", Vec::new(), String::new()),
                    };
                    if s.timeline.tracks.get(track_id).is_some_and(|t| t.locked) {
                        ui.set_status_text("Target track is locked — unlock (L) to add clips".into());
                        return;
                    }
                    let before = s.timeline.clone();
                    let start = s
                        .timeline
                        .tracks
                        .get(track_id)
                        .and_then(|t| t.clips.last())
                        .map(|c| c.end_sec())
                        .unwrap_or(0.0);
                    let cid = s.timeline.add_clip(TimelineClip {
                        id: 0,
                        track_id,
                        label: format!("Clip {}", src_id),
                        source_id: src_id.to_string(),
                        start_sec: start,
                        duration_sec: dur,
                        source_offset_sec: 0.0,
                        color_hex: color.into(),
                        transition_in: TransitionKind::Crossfade,
                        transition_dur_sec: 0.5,
                        grade: ColorGrade::default(),
                        overlay_text,
                        opacity: if track_id == 0 { 0.88 } else { 1.0 },
                        volume: 0.8,
                        waveform_peaks: peaks,
                    });
                    s.timeline.selected_clip_id = cid;
                    let after = s.timeline.clone();
                    s.undo.push("Add clip", before, after);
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
                        let dur = s.timeline.total_duration_sec().max(1.0);
                        let half_frame = 0.5 / s.timeline.fps.max(1.0);
                        if s.timeline.playhead_sec >= dur - half_frame {
                            s.timeline.set_playhead(0.0);
                            rewound = true;
                        }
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
                }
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
                    let sec = (x_px.max(0.0) / s.timeline.px_per_sec.max(1.0)) as f64 + s.timeline.scroll_x_sec;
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

        // Timeline editing
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_set_zoom(move |z| {
                let Some(ui) = ui_w.upgrade() else { return };
                let ph_x = {
                    let mut s = st.borrow_mut();
                    s.timeline.set_zoom(z);
                    ((s.timeline.playhead_sec - s.timeline.scroll_x_sec) as f32) * s.timeline.px_per_sec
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
                st.borrow_mut().timeline.selected_clip_id = if id >= 0 { Some(id as u64) } else { None };
                Self::sync_timeline_ui(&ui, &st);
                Self::sync_inspector(&ui, &st);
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
                let mut locked_msg = false;
                {
                    let mut s = st.borrow_mut();
                    s.active_drag = None;
                    let scroll_x = s.timeline.scroll_x_sec;
                    let px_per_sec = s.timeline.px_per_sec;
                    let hit = s.timeline.tracks.get(track_id as usize).and_then(|tr| {
                        let locked = tr.locked;
                        tr.clips.iter().rev().find_map(|c| {
                            let cx = ((c.start_sec - scroll_x) as f32) * px_per_sec;
                            let cw = ((c.duration_sec as f32) * px_per_sec).max(24.0);
                            if mouse_x >= cx && mouse_x <= cx + cw {
                                Some((c.id, cx, locked))
                            } else {
                                None
                            }
                        })
                    });
                    if let Some((cid, cx, locked)) = hit {
                        s.timeline.selected_clip_id = Some(cid);
                        if locked {
                            locked_msg = true;
                        } else {
                            let before = s.timeline.clone();
                            s.active_drag = Some(ClipDragSession {
                                clip_id: cid,
                                drag_offset_px: mouse_x - cx,
                                before,
                                moved_any: false,
                            });
                        }
                    } else {
                        s.timeline.selected_clip_id = None;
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
                let changed = {
                    let mut s = st.borrow_mut();
                    let Some(drag_info) = s
                        .active_drag
                        .as_ref()
                        .map(|d| (d.clip_id, d.drag_offset_px))
                    else {
                        return;
                    };
                    let target_x = (mouse_x - drag_info.1).max(0.0);
                    let sec = (target_x / s.timeline.px_per_sec.max(1.0)) as f64
                        + s.timeline.scroll_x_sec;
                    let prev_start = s.timeline.find_clip(drag_info.0).map(|c| c.start_sec);
                    if s.timeline.move_clip(drag_info.0, sec) {
                        let new_start = s.timeline.find_clip(drag_info.0).map(|c| c.start_sec);
                        let actually_moved = match (prev_start, new_start) {
                            (Some(a), Some(b)) => (a - b).abs() > 1e-6,
                            _ => false,
                        };
                        if actually_moved {
                            if let Some(d) = s.active_drag.as_mut() {
                                d.moved_any = true;
                            }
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
                    Self::sync_timeline_ui(&ui, &st);
                    Self::sync_inspector(&ui, &st);
                    Self::sync_playhead_and_preview(&ui, &st);
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_timeline_lane_pointer_up(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let pushed = {
                    let mut s = st.borrow_mut();
                    if let Some(drag) = s.active_drag.take()
                        && drag.moved_any
                    {
                        let after = s.timeline.clone();
                        s.undo.push("Move clip", drag.before, after);
                        true
                    } else {
                        false
                    }
                };
                if pushed {
                    let s = st.borrow();
                    ui.set_can_undo(s.undo.can_undo());
                    ui.set_can_redo(s.undo.can_redo());
                    ui.set_status_text("Moved clip on timeline".into());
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
                    let sec = (new_x_px.max(0.0) / s.timeline.px_per_sec.max(1.0)) as f64 + s.timeline.scroll_x_sec;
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
                if id < 0 { return; }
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
                if id < 0 { return; }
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
                    let locked = s.timeline.selected_clip().is_some_and(|c| {
                        s.timeline
                            .tracks
                            .get(c.track_id)
                            .is_some_and(|t| t.locked)
                    });
                    if locked {
                        Err("Selected clip's track is locked")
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
                    if let Some(cid) = s.timeline.selected_clip_id {
                        let before = s.timeline.clone();
                        if s.timeline.delete_clip(cid) {
                            let after = s.timeline.clone();
                            s.undo.push("Delete clip", before, after);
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
            ui.on_toggle_track_lock(move |tid| {
                let Some(ui) = ui_w.upgrade() else { return };
                if tid >= 0 {
                    st.borrow_mut().timeline.toggle_track_lock(tid as usize);
                }
                Self::sync_timeline_ui(&ui, &st);
            });
        }

        // Inspector updates
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_set_transition(move |idx| {
                let Some(ui) = ui_w.upgrade() else { return };
                if idx < 0 { return; }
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
                            if clip.transition_in != TransitionKind::None && clip.transition_dur_sec < 0.2 {
                                clip.transition_dur_sec = 0.8;
                            }
                            let after = s.timeline.clone();
                            s.undo.push("Set transition", before, after);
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
            ui.on_set_grade_preset(move |idx| {
                let Some(ui) = ui_w.upgrade() else { return };
                if idx < 0 { return; }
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
                            clip.grade = ColorGrade::from_preset(GradePreset::from_index(idx as usize));
                            let after = s.timeline.clone();
                            s.undo.push("Set color grade", before, after);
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
                        if let Some(cid) = s.timeline.selected_clip_id
                            && let Some(clip) = s.timeline.find_clip_mut(cid)
                        {
                            clip.grade.brightness = br;
                            clip.grade.contrast = ct;
                            clip.grade.saturation = sat;
                            clip.grade.temperature = temp;
                            clip.grade.vignette = vig;
                            s.cache_epoch += 1;
                            s.frame_cache.clear();
                        }
                        false
                    }
                };
                if locked {
                    Self::sync_inspector(&ui, &st);
                    ui.set_status_text("Track is locked — unlock (L) to edit clip".into());
                } else {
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
                        if let Some(cid) = s.timeline.selected_clip_id
                            && let Some(clip) = s.timeline.find_clip_mut(cid)
                        {
                            clip.overlay_text = txt.to_string();
                            s.cache_epoch += 1;
                            s.frame_cache.clear();
                        }
                        false
                    }
                };
                if locked {
                    Self::sync_inspector(&ui, &st);
                    ui.set_status_text("Track is locked — unlock (L) to edit clip".into());
                } else {
                    Self::sync_playhead_and_preview(&ui, &st);
                }
            });
        }

        // Background Exporters
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_export_gif(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let Some(handle) = st.borrow().tokio_handle.clone() else {
                    return;
                };
                let parent = ui.window().window_handle();
                let dialog = rfd::AsyncFileDialog::new()
                    .set_title("Export Animated GIF")
                    .set_parent(&parent)
                    .add_filter("Animated GIF", &["gif"])
                    .set_file_name("video-studio-render.gif");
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
                            Self::spawn_render_job(&ui, &st_rc, RenderJobKind::Gif(path));
                        });
                    }
                });
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_export_png_seq(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let Some(handle) = st.borrow().tokio_handle.clone() else {
                    return;
                };
                let parent = ui.window().window_handle();
                let dialog = rfd::AsyncFileDialog::new()
                    .set_title("Export PNG Sequence Folder")
                    .set_parent(&parent);
                let ui_w2 = ui_w.clone();
                handle.spawn(async move {
                    if let Some(dir) = dialog.pick_folder().await {
                        let path = dir.path().to_path_buf();
                        let _ = slint::invoke_from_event_loop(move || {
                            let Some(ui) = ui_w2.upgrade() else { return };
                            let Some(st_rc) = ACTIVE_VS_STATE
                                .with(|slot| slot.borrow().as_ref().and_then(|w| w.upgrade()))
                            else {
                                return;
                            };
                            Self::spawn_render_job(&ui, &st_rc, RenderJobKind::PngSeq(path));
                        });
                    }
                });
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_export_wav(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let Some(handle) = st.borrow().tokio_handle.clone() else {
                    return;
                };
                let parent = ui.window().window_handle();
                let dialog = rfd::AsyncFileDialog::new()
                    .set_title("Export Stereo WAV Audio")
                    .set_parent(&parent)
                    .add_filter("WAV Audio", &["wav"])
                    .set_file_name("video-studio-mixdown.wav");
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
                            Self::spawn_render_job(&ui, &st_rc, RenderJobKind::Wav(path));
                        });
                    }
                });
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
                if idx < 0 { return; }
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

    fn start_playback_timer(ui: &VideoStudioWindow, state: &Rc<RefCell<NleState>>) {
        let interval_ms = {
            let s = state.borrow();
            ((1000.0 / (s.timeline.fps * s.speed as f64)).round() as u64).clamp(16, 120)
        };
        let st = state.clone();
        let ui_w = ui.as_weak();
        state.borrow_mut().playback_timer.start(
            TimerMode::Repeated,
            Duration::from_millis(interval_ms),
            move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let stop_now = {
                    let mut s = st.borrow_mut();
                    let dt = 1.0 / s.timeline.fps;
                    let dur = s.timeline.total_duration_sec().max(1.0);
                    let next = s.timeline.playhead_sec + dt;
                    if next < dur {
                        s.timeline.set_playhead(next);
                        false
                    } else if s.looping {
                        s.timeline.set_playhead(0.0);
                        false
                    } else {
                        s.timeline.set_playhead(dur);
                        s.playing = false;
                        true
                    }
                };
                if stop_now {
                    ui.set_playing(false);
                    st.borrow_mut().playback_timer.stop();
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
        let (tl, imported, handle_opt, cancel) = {
            let s = state.borrow();
            s.render_cancel.store(false, Ordering::SeqCst);
            (
                s.timeline.clone(),
                s.imported.clone(),
                s.tokio_handle.clone(),
                s.render_cancel.clone(),
            )
        };

        let Some(handle) = handle_opt else {
            ui.set_status_text("Background runtime unavailable in headless mode".into());
            return;
        };

        state.borrow_mut().logger.record("INFO", "export", "Starting background render job");
        ui.set_rendering(true);
        ui.set_render_progress(0.0);
        ui.set_render_status_text("Rendering...".into());

        let ui_w = ui.as_weak();
        handle.spawn_blocking(move || {
            let ui_prog = ui_w.clone();
            let result: Result<String, String> = match job {
                RenderJobKind::Gif(path) => export_animated_gif(
                    &tl,
                    &imported,
                    &path,
                    480,
                    270,
                    12,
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
                RenderJobKind::PngSeq(dir) => export_png_sequence(
                    &tl,
                    &imported,
                    &dir,
                    640,
                    360,
                    15,
                    180,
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
                RenderJobKind::Wav(path) => export_wav_mixdown(&tl, &path, 44_100, &cancel)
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
    }

    fn sync_timeline_ui(ui: &VideoStudioWindow, state: &Rc<RefCell<NleState>>) {
        let s = state.borrow();
        let tl = &s.timeline;
        ui.set_px_per_sec(tl.px_per_sec);
        ui.set_snap_enabled(tl.snap_enabled);

        let ticks: Vec<RulerTickItem> = tl
            .ruler_ticks(2400.0)
            .into_iter()
            .map(|tk| RulerTickItem {
                x_px: tk.x_px,
                label: tk.label.into(),
                is_major: tk.is_major,
            })
            .collect();
        ui.set_ruler_ticks(ModelRc::new(VecModel::from(ticks)));

        let track_items: Vec<TimelineTrackItem> = tl
            .tracks
            .iter()
            .map(|tr| {
                let clips: Vec<TimelineClipItem> = tr
                    .clips
                    .iter()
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
                            selected: tl.selected_clip_id == Some(c.id),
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
                    locked: tr.locked,
                    clips: ModelRc::new(VecModel::from(clips)),
                }
            })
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
        let clip_opt = state.borrow().timeline.selected_clip().cloned();
        state.borrow_mut().suppress_inspector_sync = true;
        if let Some(c) = clip_opt {
            ui.set_selected_clip_id(c.id as i32);
            ui.set_sel_clip_label(c.label.into());
            ui.set_sel_clip_timing(
                format!(
                    "Start: {:.2}s  |  Dur: {:.2}s  |  Track #{}",
                    c.start_sec, c.duration_sec, c.track_id
                )
                .into(),
            );
            ui.set_sel_transition_idx(c.transition_in.to_index() as i32);
            ui.set_sel_grade_preset_idx(c.grade.preset.to_index() as i32);
            ui.set_sel_brightness(c.grade.brightness);
            ui.set_sel_contrast(c.grade.contrast);
            ui.set_sel_saturation(c.grade.saturation);
            ui.set_sel_temperature(c.grade.temperature);
            ui.set_sel_vignette(c.grade.vignette);
            ui.set_sel_clip_overlay_text(c.overlay_text.into());
        } else {
            ui.set_selected_clip_id(-1);
            ui.set_sel_clip_label("No clip selected".into());
            ui.set_sel_clip_timing("Click any clip on the timeline".into());
            ui.set_sel_transition_idx(0);
            ui.set_sel_grade_preset_idx(0);
            ui.set_sel_brightness(0.0);
            ui.set_sel_contrast(1.0);
            ui.set_sel_saturation(1.0);
            ui.set_sel_temperature(0.0);
            ui.set_sel_vignette(0.0);
            ui.set_sel_clip_overlay_text("".into());
        }
        state.borrow_mut().suppress_inspector_sync = false;
    }

    fn sync_playhead_and_preview(ui: &VideoStudioWindow, state: &Rc<RefCell<NleState>>) {
        let (t, dur, fps, playhead_x, frame, from_cache) = {
            let mut s = state.borrow_mut();
            let t = s.timeline.playhead_sec;
            let dur = s.timeline.total_duration_sec().max(1.0);
            let fps = s.timeline.fps;
            let playhead_x = ((t - s.timeline.scroll_x_sec) as f32) * s.timeline.px_per_sec;

            // Update WGPU shader params if feature enabled
            #[cfg(feature = "wgpu-preview")]
            if let Some(ref gpu_arc) = s.gpu_params {
                let active = s.timeline.active_clips_at(t);
                let main_v = active.iter().find(|a| a.track_id == 1);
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

            let frame_bucket = ((t * fps).round() as u64) | (s.cache_epoch << 32);
            if let Some(hit) = s.frame_cache.get(&frame_bucket).cloned() {
                (t, dur, fps, playhead_x, hit, true)
            } else {
                let composed = compose_frame(&s.timeline, t, 640, 360, &s.imported);
                let bytes = composed.rgba.len();
                s.frame_cache.insert(frame_bucket, composed.clone(), bytes);
                (t, dur, fps, playhead_x, composed, false)
            }
        };

        ui.set_playhead_x(playhead_x);
        ui.set_position_ratio((t / dur).clamp(0.0, 1.0) as f32);
        ui.set_current_timecode(format_timecode(t, fps).into());
        ui.set_total_timecode(format_timecode(dur, fps).into());
        ui.set_vu_left(frame.vu_left);
        ui.set_vu_right(frame.vu_right);

        if !ui.get_wgpu_active() {
            let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(frame.width, frame.height);
            buf.make_mut_bytes().copy_from_slice(&frame.rgba);
            ui.set_preview_image(Image::from_rgba8(buf));
            let tag = if from_cache { "LRU HIT" } else { "CPU RGBA8" };
            ui.set_preview_hud_text(
                format!("{}x{} | {} ({:.2} ms)", frame.width, frame.height, tag, frame.render_ms)
                    .into(),
            );
        } else {
            ui.set_preview_hud_text("640x360 | WGPU 30 WGSL Zero-Copy Shader".into());
            ui.window().request_redraw();
        }
    }
}

enum RenderJobKind {
    Gif(PathBuf),
    PngSeq(PathBuf),
    Wav(PathBuf),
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
