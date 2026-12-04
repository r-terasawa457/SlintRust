use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use desktop_integration::diagnostics::DiagnosticLogger;
use i_slint_backend_testing::ElementHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, Model, PhysicalSize, SharedString};

use crate::VideoStudioWindow;
use crate::controller::{VideoStudioController, VideoStudioServices};

fn ensure_test_platform() {
    thread_local! {
        static INITIALIZED: Cell<bool> = const { Cell::new(false) };
    }
    INITIALIZED.with(|init| {
        if !init.get() {
            i_slint_backend_testing::init_no_event_loop();
            init.set(true);
        }
    });
}

fn tick() {
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(20));
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(20));
}

fn unique_test_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "slintrust_video_test_{}_{nanos}_{tag}",
        std::process::id()
    ));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn setup_ui(tag: &str) -> (VideoStudioWindow, Rc<VideoStudioController>, PathBuf) {
    ensure_test_platform();
    let dir = unique_test_dir(tag);
    let ui = VideoStudioWindow::new().expect("window creation");
    let ctrl = VideoStudioController::attach(
        &ui,
        VideoStudioServices {
            settings_path: dir.join("settings.toml"),
            logger: DiagnosticLogger::new(dir.join("diag.log"), 4096, 16),
            tokio_handle: None,
            #[cfg(feature = "wgpu-preview")]
            gpu_params: None,
        },
    );
    ui.show().expect("show VideoStudioWindow");
    ui.window().set_size(PhysicalSize::new(1400, 890));
    tick();
    ui.invoke_focus_root();
    tick();
    (ui, ctrl, dir)
}

fn drag_line(ui: &VideoStudioWindow, from: LogicalPosition, to: LogicalPosition, steps: usize) {
    let win = ui.window();
    win.dispatch_event(WindowEvent::PointerMoved { position: from });
    win.dispatch_event(WindowEvent::PointerPressed {
        position: from,
        button: PointerEventButton::Left,
    });
    tick();
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let p = LogicalPosition::new(
            from.x + (to.x - from.x) * t,
            from.y + (to.y - from.y) * t,
        );
        win.dispatch_event(WindowEvent::PointerMoved { position: p });
        tick();
    }
    win.dispatch_event(WindowEvent::PointerReleased {
        position: to,
        button: PointerEventButton::Left,
    });
    tick();
}

fn send_key(ui: &VideoStudioWindow, text: impl Into<SharedString>) {
    let t = text.into();
    ui.window().dispatch_event(WindowEvent::KeyPressed { text: t.clone() });
    ui.window().dispatch_event(WindowEvent::KeyReleased { text: t });
    tick();
}

fn send_chord(ui: &VideoStudioWindow, modifier: Key, key: &str) {
    let win = ui.window();
    let m: SharedString = modifier.into();
    let k: SharedString = key.into();
    win.dispatch_event(WindowEvent::KeyPressed { text: m.clone() });
    win.dispatch_event(WindowEvent::KeyPressed { text: k.clone() });
    win.dispatch_event(WindowEvent::KeyReleased { text: k });
    win.dispatch_event(WindowEvent::KeyReleased { text: m });
    tick();
}

#[test]
fn ui_scrubs_playhead_and_splits_clip_with_undo() {
    let (ui, _ctrl, dir) = setup_ui("split");
    assert!(ui.get_selected_clip_id() >= 0);

    ui.invoke_seek_ratio(0.15);
    ui.invoke_split_at_playhead();
    assert!(ui.get_can_undo());

    ui.invoke_undo();
    assert!(ui.get_can_redo());

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ui_applies_color_grade_preset_and_transition() {
    let (ui, _ctrl, dir) = setup_ui("grade");
    ui.invoke_set_grade_preset(2); // Noir
    assert_eq!(ui.get_sel_grade_preset_idx(), 2);
    assert!(ui.get_sel_saturation() < 0.05);

    ui.invoke_set_transition(3); // WipeUp
    assert_eq!(ui.get_sel_transition_idx(), 3);

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ui_adds_clip_from_media_bin_and_toggles_theme_locale() {
    let (ui, _ctrl, dir) = setup_ui("bin");
    ui.invoke_add_bin_clip("scene_aurora".into(), "Video".into());
    assert!(ui.get_can_undo());

    let dark_before = ui.get_dark_mode();
    ui.invoke_toggle_theme();
    assert_eq!(ui.get_dark_mode(), !dark_before);

    ui.invoke_toggle_locale();
    assert_eq!(ui.get_locale_code().as_str(), "en");

    ui.invoke_execute_command("about".into());
    assert!(ui.get_about_open());

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ui_pointer_drags_timeline_clip_records_undo_and_respects_lock() {
    let (ui, _ctrl, dir) = setup_ui("pointer_drag");

    // Disable snap so drag delta is exact
    ui.invoke_toggle_snap();
    tick();

    // Find Track Lane V2 Overlay (track 0 has a single clip at start=1.5s, dur=4.0s -> x=96px)
    let lane = ElementHandle::find_by_accessible_label(&ui, "Track Lane V2 Overlay")
        .next()
        .expect("Track Lane V2 Overlay should exist");
    let lane_pos = lane.absolute_position();
    let lane_sz = lane.size();

    let clip_before = ui
        .get_tracks()
        .row_data(0)
        .unwrap()
        .clips
        .row_data(0)
        .unwrap();
    let start_x_before = clip_before.x_px;
    let start_pt = LogicalPosition::new(
        lane_pos.x + start_x_before + 30.0,
        lane_pos.y + lane_sz.height * 0.5,
    );
    let end_pt = LogicalPosition::new(start_pt.x + 128.0, start_pt.y);

    // Real multi-step pointer drag (+128px = +2.0s)
    drag_line(&ui, start_pt, end_pt, 8);

    let clip_after = ui
        .get_tracks()
        .row_data(0)
        .unwrap()
        .clips
        .row_data(0)
        .unwrap();
    assert!(
        clip_after.x_px > start_x_before + 100.0,
        "clip should move right on real pointer drag (before={}, after={})",
        start_x_before,
        clip_after.x_px
    );
    assert!(ui.get_can_undo(), "drag commit should push 1 Undo record");

    // Ctrl+Z restores original position
    send_chord(&ui, Key::Control, "z");
    let clip_undone = ui
        .get_tracks()
        .row_data(0)
        .unwrap()
        .clips
        .row_data(0)
        .unwrap();
    assert!(
        (clip_undone.x_px - start_x_before).abs() < 1.0,
        "Ctrl+Z should restore clip x_px (expected {}, got {})",
        start_x_before,
        clip_undone.x_px
    );

    // Lock track 0 -> dragging must NOT move clip
    ui.invoke_toggle_track_lock(0);
    tick();
    drag_line(&ui, start_pt, end_pt, 5);
    let clip_locked = ui
        .get_tracks()
        .row_data(0)
        .unwrap()
        .clips
        .row_data(0)
        .unwrap();
    assert!(
        (clip_locked.x_px - start_x_before).abs() < 1.0,
        "locked track clip must not move on drag"
    );

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ui_ruler_scrub_zoom_playhead_sync_and_keyboard_shortcuts() {
    let (ui, _ctrl, dir) = setup_ui("shortcuts_ruler");

    // Real pointer click on Timeline Ruler seeks playhead
    let ruler = ElementHandle::find_by_accessible_label(&ui, "Timeline Ruler")
        .next()
        .expect("Timeline Ruler should exist");
    let rpos = ruler.absolute_position();
    let rsz = ruler.size();
    let click_p = LogicalPosition::new(rpos.x + 192.0, rpos.y + rsz.height * 0.5);
    ui.window().dispatch_event(WindowEvent::PointerMoved { position: click_p });
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position: click_p,
        button: PointerEventButton::Left,
    });
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position: click_p,
        button: PointerEventButton::Left,
    });
    tick();
    assert!((ui.get_playhead_x() - 192.0).abs() < 4.0);

    // Zooming must keep playhead-x synchronized
    let old_ph = ui.get_playhead_x();
    ui.invoke_set_zoom(128.0);
    tick();
    assert!(
        (ui.get_playhead_x() - old_ph * 2.0).abs() < 6.0,
        "playhead-x should scale with zoom (old={}, new={})",
        old_ph,
        ui.get_playhead_x()
    );

    // Space toggles playback
    assert!(!ui.get_playing());
    send_key(&ui, " ");
    assert!(ui.get_playing());
    send_key(&ui, " ");
    assert!(!ui.get_playing());

    // Ctrl+K opens CommandPalette and MRU execution runs displayed item (no desync)
    send_chord(&ui, Key::Control, "k");
    assert!(ui.get_command_palette_open());
    assert!(ui.get_command_items().row_count() >= 12);
    // Execute "toggle-locale" via command palette -> verify locale flips
    let locale_idx = (0..ui.get_command_items().row_count())
        .find(|&i| ui.get_command_items().row_data(i).unwrap().id.as_str() == "toggle-locale")
        .expect("toggle-locale should be visible in palette");
    ui.invoke_execute_command_index(locale_idx as i32);
    tick();
    assert_eq!(ui.get_locale_code().as_str(), "en");
    // Reopen with Ctrl+K: index 0 is now "toggle-locale" (MRU synced!), executing index 0 flips back to "ja"
    send_chord(&ui, Key::Control, "k");
    assert_eq!(
        ui.get_command_items().row_data(0).unwrap().id.as_str(),
        "toggle-locale"
    );
    ui.invoke_execute_command_index(0);
    tick();
    assert_eq!(ui.get_locale_code().as_str(), "ja");

    // About modal interior click must NOT dismiss modal
    ui.set_about_open(true);
    tick();
    let center = LogicalPosition::new(700.0, 445.0);
    ui.window().dispatch_event(WindowEvent::PointerMoved { position: center });
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position: center,
        button: PointerEventButton::Left,
    });
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position: center,
        button: PointerEventButton::Left,
    });
    tick();
    assert!(ui.get_about_open(), "clicking inside About card must not close it");

    // Escape closes About modal
    send_key(&ui, Key::Escape);
    assert!(!ui.get_about_open());

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ui_wave1_shortcut_overlay_close_guard_and_split_persistence() {
    let (ui, ctrl, dir) = setup_ui("wave1_video");

    // 1. `?` key opens ShortcutOverlay and Escape closes it
    send_key(&ui, "?");
    assert!(ui.get_shortcut_overlay_open(), "`?` must open ShortcutOverlay");
    assert!(ui.get_shortcut_items().row_count() > 0);
    send_key(&ui, Key::Escape);
    assert!(!ui.get_shortcut_overlay_open(), "Escape must close ShortcutOverlay");

    // 2. Unsaved timeline edit triggers ConfirmDialog via request_close()
    assert!(!ctrl.has_unsaved_changes());
    ui.invoke_add_bin_clip("scene_cyber".into(), "Video".into());
    tick();
    assert!(ctrl.has_unsaved_changes());
    assert_eq!(ctrl.request_close(&ui), slint::CloseRequestResponse::KeepWindowShown);
    assert!(ui.get_close_confirm_open());
    ui.invoke_close_confirm_cancel();
    tick();
    assert!(!ui.get_close_confirm_open());
    ui.invoke_close_confirm_discard();
    tick();
    assert_eq!(ctrl.request_close(&ui), slint::CloseRequestResponse::HideWindow);

    // 3. Timeline height persistence
    ui.invoke_pane_layout_changed("timeline".into(), 340.0);
    tick();
    let (loaded, _) = app_core::settings::load_settings(&dir.join("settings.toml"));
    assert_eq!(loaded.pane_width_or("timeline", 292.0, 200.0, 520.0), 340.0);

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ui_wave2b_edge_trim_scroll_cursor_zoom_ripple_and_inspector_undo() {
    let (ui, _ctrl, dir) = setup_ui("wave2b_video");

    // 1. Zoom in so timeline exceeds viewport, then horizontal scroll & cursor-anchored zoom
    ui.invoke_set_zoom(128.0);
    tick();
    ui.invoke_scroll_timeline_sec(2.5);
    tick();
    assert!((ui.get_scroll_x_sec() - 2.5).abs() < 0.05);
    let old_pps = ui.get_px_per_sec();
    ui.invoke_zoom_timeline_at(120.0, 240.0);
    tick();
    assert!(ui.get_px_per_sec() > old_pps);
    ui.invoke_scroll_timeline_sec(0.0);
    ui.invoke_set_zoom(64.0);
    tick();

    // 2. Direct right-edge trim on Track 0 (V2 Overlay) records Undo
    let tr0 = ui.get_tracks().row_data(0).unwrap();
    let clip0 = tr0.clips.row_data(0).unwrap();
    let orig_w = clip0.w_px;
    let right_edge_x = clip0.x_px + clip0.w_px - 2.0;
    ui.invoke_timeline_lane_pointer_down(0, right_edge_x);
    ui.invoke_timeline_lane_pointer_move(right_edge_x - 64.0);
    ui.invoke_timeline_lane_pointer_up();
    tick();
    let trimmed_w = ui.get_tracks().row_data(0).unwrap().clips.row_data(0).unwrap().w_px;
    assert!(trimmed_w < orig_w - 40.0, "right-edge drag must shorten clip: {orig_w} -> {trimmed_w}");
    assert!(ui.get_can_undo());
    ui.invoke_undo();
    tick();

    // 3. Inspector slider update records coalesced Undo
    ui.invoke_update_grade(0.2, 1.2, 1.1, 0.1, 0.2);
    tick();
    assert!(ui.get_can_undo(), "inspector grade edit must record Undo");

    // 4. Selecting T1 title clip switches inspector kind to overlay & supports Japanese title
    let tr2 = ui.get_tracks().row_data(2).unwrap();
    let title_cid = tr2.clips.row_data(0).unwrap().clip_id;
    ui.invoke_select_clip(title_cid);
    tick();
    assert_eq!(ui.get_sel_clip_track_kind().as_str(), "overlay");
    ui.invoke_update_overlay_text("日本語テロップ描画テスト".into());
    tick();

    // 5. Ripple delete works on selected clip
    let before_t2_count = ui.get_tracks().row_data(2).unwrap().clips.row_count();
    ui.invoke_ripple_delete_selected_clip();
    tick();
    assert_eq!(
        ui.get_tracks().row_data(2).unwrap().clips.row_count(),
        before_t2_count.saturating_sub(1)
    );

    // 6. Export dialog opens and closes via Escape
    ui.set_export_dialog_open(true);
    tick();
    assert!(ui.get_export_dialog_open());
    send_key(&ui, Key::Escape);
    assert!(!ui.get_export_dialog_open());

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ui_wave3b_dynamic_tracks_solo_shuttle_markers_in_out_project_and_locale_persist() {
    let (ui, ctrl, dir) = setup_ui("wave3b_video_p1");

    // 1. Dynamic track add / solo / reorder / remove
    let initial_tracks = ui.get_tracks().row_count();
    ui.invoke_add_track("video".into());
    tick();
    assert_eq!(ui.get_tracks().row_count(), initial_tracks + 1);
    ui.invoke_toggle_track_solo(0);
    tick();
    assert!(ui.get_tracks().row_data(0).unwrap().solo);
    ui.invoke_move_track(initial_tracks as i32, -1);
    tick();
    ui.invoke_remove_track((initial_tracks - 1) as i32);
    tick();
    assert_eq!(ui.get_tracks().row_count(), initial_tracks);

    // 2. J / K / L shuttle playback
    ui.invoke_shuttle_l();
    tick();
    assert!(ui.get_playing());
    assert_eq!(ui.get_speed_label().as_str(), "1.0x");
    ui.invoke_shuttle_l();
    assert_eq!(ui.get_speed_label().as_str(), "2.0x");
    ui.invoke_shuttle_j();
    assert_eq!(ui.get_speed_label().as_str(), "-1.0x");
    ui.invoke_shuttle_k();
    assert!(!ui.get_playing());
    assert_eq!(ui.get_speed_label().as_str(), "1.0x");

    // 3. Markers + In/Out range
    ui.invoke_toggle_marker();
    tick();
    assert_eq!(ui.get_timeline_markers().row_count(), 1);
    ui.invoke_set_in_point();
    ui.invoke_step_forward();
    ui.invoke_step_forward();
    ui.invoke_set_out_point();
    tick();
    assert!(ui.get_in_out_active());
    assert!(!ui.get_in_out_label().as_str().is_empty());

    // 4. Project save/load (.slproj) clears dirty & restores markers
    let proj_path = dir.join("demo.slproj");
    ctrl.save_project_direct(&ui, &proj_path)
        .expect("save slproj");
    assert!(!ctrl.has_unsaved_changes());
    ui.invoke_clear_in_out();
    assert!(!ui.get_in_out_active());
    ctrl.load_project_direct(&ui, &proj_path)
        .expect("load slproj");
    assert!(ui.get_in_out_active());
    assert_eq!(ui.get_timeline_markers().row_count(), 1);

    // 5. Locale persistence to settings.toml
    ui.invoke_toggle_locale();
    tick();
    let (loaded, _) = app_core::settings::load_settings(&dir.join("settings.toml"));
    assert_eq!(loaded.language, ui.get_locale_code().as_str());

    let _ = std::fs::remove_dir_all(dir);
}
