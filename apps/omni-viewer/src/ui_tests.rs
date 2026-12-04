use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use desktop_integration::clipboard::{ClipboardBackend, MemoryClipboard};
use desktop_integration::diagnostics::DiagnosticLogger;
use i_slint_backend_testing::ElementHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, Model, PhysicalSize, SharedString};

use crate::OmniViewerWindow;
use crate::controller::{OmniViewerController, OmniViewerServices};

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
        "slintrust_omni_test_{}_{nanos}_{tag}",
        std::process::id()
    ));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn setup_test_ui_with_clipboard(
    tag: &str,
) -> (
    OmniViewerWindow,
    Rc<OmniViewerController>,
    PathBuf,
    Arc<MemoryClipboard>,
) {
    ensure_test_platform();
    let dir = unique_test_dir(tag);
    let clipboard = Arc::new(MemoryClipboard::new(""));
    let ui = OmniViewerWindow::new().expect("window creation");
    let ctrl = OmniViewerController::attach(
        &ui,
        OmniViewerServices {
            settings_path: dir.join("settings.toml"),
            logger: DiagnosticLogger::new(dir.join("diag.log"), 4096, 16),
            tokio_handle: None,
            clipboard: clipboard.clone(),
        },
    );
    ui.show().expect("show OmniViewerWindow");
    ui.window().set_size(PhysicalSize::new(1360, 860));
    tick();
    ui.invoke_focus_root();
    tick();
    (ui, ctrl, dir, clipboard)
}

fn setup_test_ui(tag: &str) -> (OmniViewerWindow, Rc<OmniViewerController>, PathBuf) {
    let (ui, ctrl, dir, _cb) = setup_test_ui_with_clipboard(tag);
    (ui, ctrl, dir)
}

fn drag_line(ui: &OmniViewerWindow, from: LogicalPosition, to: LogicalPosition, steps: usize) {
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

fn click_at(ui: &OmniViewerWindow, pos: LogicalPosition) {
    let win = ui.window();
    win.dispatch_event(WindowEvent::PointerMoved { position: pos });
    win.dispatch_event(WindowEvent::PointerPressed {
        position: pos,
        button: PointerEventButton::Left,
    });
    win.dispatch_event(WindowEvent::PointerReleased {
        position: pos,
        button: PointerEventButton::Left,
    });
    tick();
}

fn send_key(ui: &OmniViewerWindow, text: impl Into<SharedString>) {
    let t = text.into();
    ui.window().dispatch_event(WindowEvent::KeyPressed { text: t.clone() });
    ui.window().dispatch_event(WindowEvent::KeyReleased { text: t });
    tick();
}

fn send_chord(ui: &OmniViewerWindow, modifier: Key, key: &str) {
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
fn ui_boots_with_rendered_pdf_and_navigates_pages() {
    let (ui, _ctrl, dir) = setup_test_ui("pdf_nav");
    assert_eq!(ui.get_active_mode().as_str(), "pdf");
    assert!(ui.get_has_viewport_image());
    assert_eq!(ui.get_total_pages(), 4);
    assert_eq!(ui.get_current_page(), 0);

    ui.invoke_next_page();
    assert_eq!(ui.get_current_page(), 1);
    ui.invoke_prev_page();
    assert_eq!(ui.get_current_page(), 0);

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ui_switches_formats_between_image_markdown_and_video() {
    let (ui, _ctrl, dir) = setup_test_ui("switch_formats");
    ui.invoke_select_media(1);
    assert_eq!(ui.get_active_mode().as_str(), "image");
    assert!(ui.get_has_viewport_image());

    ui.invoke_select_media(2);
    assert_eq!(ui.get_active_mode().as_str(), "markdown");

    ui.invoke_select_media(3);
    assert_eq!(ui.get_active_mode().as_str(), "video");
    ui.invoke_video_seek_ratio(0.5);
    assert!(ui.get_current_page() > 20);

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ui_rotates_and_clears_lru_cache() {
    let (ui, _ctrl, dir) = setup_test_ui("rotate_cache");
    ui.invoke_select_media(1);
    assert_eq!(ui.get_rotation_deg(), 0);
    ui.invoke_rotate_cw();
    assert_eq!(ui.get_rotation_deg(), 90);

    ui.invoke_clear_cache();
    assert!(ui.get_cache_usage_text().as_str().contains("0 items"));

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ui_toggles_theme_locale_and_command_palette() {
    let (ui, _ctrl, dir) = setup_test_ui("theme_locale");
    let before = ui.get_dark_mode();
    ui.invoke_toggle_theme();
    assert_eq!(ui.get_dark_mode(), !before);

    ui.invoke_toggle_locale();
    assert_eq!(ui.get_locale_code().as_str(), "en");

    ui.invoke_execute_command("about".into());
    assert!(ui.get_about_open());

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ui_viewport_pan_toolbar_absorb_pdf_zoom_continuity_and_switch_reset() {
    let (ui, _ctrl, dir) = setup_test_ui("viewport_pan");

    // 1. PDF zoom continuity: base_img_height must NOT shrink when zoom drops to 0.5
    let base_h_1x = ui.get_base_img_height();
    ui.invoke_set_zoom(0.5);
    tick();
    let base_h_half = ui.get_base_img_height();
    assert!(
        (base_h_half - base_h_1x).abs() < 4.0,
        "PDF base height must stay continuous at 0.5x (1.0x={}, 0.5x={})",
        base_h_1x,
        base_h_half
    );

    // 2. Real pointer drag on ZoomableViewport pans pan-x / pan-y
    let vp = ElementHandle::find_by_element_type_name(&ui, "ZoomableViewport")
        .next()
        .expect("ZoomableViewport should exist");
    let vpos = vp.absolute_position();
    let vsz = vp.size();
    let center = LogicalPosition::new(vpos.x + vsz.width * 0.5, vpos.y + vsz.height * 0.5);
    drag_line(&ui, center, LogicalPosition::new(center.x + 60.0, center.y + 40.0), 5);
    assert!((ui.get_pan_x() - 60.0).abs() < 4.0);
    assert!((ui.get_pan_y() - 40.0).abs() < 4.0);

    // 3. Dragging on floating zoom toolbar padding must NOT leak pan to viewport
    let pan_before = ui.get_pan_x();
    let tb_pad = LogicalPosition::new(vpos.x + vsz.width - 14.0, vpos.y + vsz.height - 14.0);
    drag_line(&ui, tb_pad, LogicalPosition::new(tb_pad.x - 40.0, tb_pad.y), 4);
    assert!(
        (ui.get_pan_x() - pan_before).abs() < 1.0,
        "floating zoom toolbar must absorb pointer drags"
    );

    // 4. Switching media resets zoom=1.0, pan=0, video_playing=false
    ui.invoke_select_media(1);
    tick();
    assert!((ui.get_zoom_scale() - 1.0).abs() < 1e-3);
    assert!(ui.get_pan_x().abs() < 1e-3);
    assert!(ui.get_pan_y().abs() < 1e-3);

    // Switching to Markdown clears histogram-bars
    ui.invoke_select_media(2);
    tick();
    assert_eq!(ui.get_histogram_bars().row_count(), 0);

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ui_shortcuts_mru_palette_about_modal_and_non_looping_video_restart() {
    let (ui, _ctrl, dir) = setup_test_ui("shortcuts_video");

    // Keyboard RightArrow/LeftArrow navigate PDF pages
    assert_eq!(ui.get_current_page(), 0);
    send_key(&ui, Key::RightArrow);
    assert_eq!(ui.get_current_page(), 1);
    send_key(&ui, Key::LeftArrow);
    assert_eq!(ui.get_current_page(), 0);

    // 'R' rotates 90 deg, '0' resets zoom/pan
    send_key(&ui, "r");
    assert_eq!(ui.get_rotation_deg(), 90);
    ui.invoke_set_zoom(2.0);
    tick();
    send_key(&ui, "0");
    assert!((ui.get_zoom_scale() - 1.0).abs() < 1e-3);

    // Ctrl+K CommandPalette MRU sync & all 11 commands visible
    send_chord(&ui, Key::Control, "k");
    assert!(ui.get_command_palette_open());
    assert!(ui.get_command_items().row_count() >= 11);
    let loc_idx = (0..ui.get_command_items().row_count())
        .find(|&i| ui.get_command_items().row_data(i).unwrap().id.as_str() == "toggle-locale")
        .expect("toggle-locale should exist");
    ui.invoke_execute_command_index(loc_idx as i32);
    tick();
    assert_eq!(ui.get_locale_code().as_str(), "en");
    send_chord(&ui, Key::Control, "k");
    assert_eq!(
        ui.get_command_items().row_data(0).unwrap().id.as_str(),
        "toggle-locale"
    );
    ui.invoke_execute_command_index(0);
    tick();
    assert_eq!(ui.get_locale_code().as_str(), "ja");

    // About modal interior click does NOT dismiss
    ui.set_about_open(true);
    tick();
    click_at(&ui, LogicalPosition::new(680.0, 430.0));
    assert!(ui.get_about_open());
    send_key(&ui, Key::Escape);
    assert!(!ui.get_about_open());

    // Non-looping video at last frame restarts from frame 0 when Play is toggled
    ui.invoke_select_media(3);
    tick();
    ui.invoke_video_toggle_loop(); // looping = false
    ui.invoke_video_jump_end();
    tick();
    assert_eq!(ui.get_current_page(), ui.get_total_pages() - 1);
    ui.invoke_video_toggle_play();
    assert!(ui.get_video_playing());
    assert_eq!(ui.get_current_page(), 0, "should rewind to frame 0 on Play from end");
    tick();
    assert!(ui.get_video_playing());
    assert!(ui.get_current_page() >= 1, "playback timer should advance from frame 0");
    ui.invoke_video_toggle_play(); // stop timer cleanly

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ui_wave1_cursor_zoom_8x_pan_clamp_shortcuts_and_split_persistence() {
    let (ui, ctrl, dir) = setup_test_ui("wave1_viewport_shortcuts");

    // 1. `?` key opens ShortcutOverlay and Escape closes it
    ui.invoke_focus_root();
    tick();
    send_key(&ui, "?");
    assert!(ui.get_shortcut_overlay_open(), "`?` must open ShortcutOverlay");
    assert!(ui.get_shortcut_items().row_count() > 0);
    send_key(&ui, Key::Escape);
    assert!(!ui.get_shortcut_overlay_open(), "Escape must close ShortcutOverlay");

    // 2. ZoomableViewport supports up to 8.0x and cursor-anchored wheel zoom shifts pan
    ui.invoke_select_media(1); // Image
    tick();
    ui.invoke_set_zoom(8.0);
    tick();
    assert!((ui.get_zoom_scale() - 8.0).abs() < 1e-3, "zoom should allow up to 8.0x");
    ui.invoke_fit_width();
    tick();

    let off_center = LogicalPosition::new(820.0, 340.0);
    ui.window().dispatch_event(WindowEvent::PointerMoved { position: off_center });
    ui.window().dispatch_event(WindowEvent::PointerScrolled {
        position: off_center,
        delta_x: 0.0,
        delta_y: 120.0,
    });
    tick();
    assert!(ui.get_zoom_scale() > 1.05, "wheel up must zoom in");
    assert!(
        ui.get_pan_x().abs() > 1.0,
        "cursor-anchored zoom off-center must adjust pan_x (got {})",
        ui.get_pan_x()
    );

    // 3. Pane width persists & read-only viewer closes cleanly without prompt
    ui.set_left_pane_width(300.0);
    ui.invoke_pane_layout_changed("left".into(), 300.0);
    tick();
    assert_eq!(ctrl.request_close(&ui), slint::CloseRequestResponse::HideWindow);
    let (loaded, _) = app_core::settings::load_settings(&dir.join("settings.toml"));
    assert_eq!(loaded.pane_width_or("left", 248.0, 160.0, 440.0), 300.0);

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ui_wave2b_lazy_folder_search_sort_fit_mode_and_image_arrow_nav() {
    let (ui, ctrl, dir) = setup_test_ui("wave2b_folder");
    let folder = dir.join("gallery");
    std::fs::create_dir_all(&folder).unwrap();

    let png_small = crate::sample_assets::generate_sample_image_png(320, 200);
    let png_large = crate::sample_assets::generate_sample_image_png(1200, 800);
    std::fs::write(folder.join("b_photo.png"), &png_large).unwrap();
    std::fs::write(folder.join("a_photo.png"), &png_small).unwrap();
    std::fs::write(folder.join("c_notes.md"), "# Hello Wave 2b\n\nBody text.\n").unwrap();

    ctrl.open_folder_direct(&ui, &folder).expect("open folder");
    tick();

    // Search filters visible list
    ui.invoke_update_library_search("photo".into());
    tick();
    assert_eq!(ui.get_media_items().row_count(), 2);

    // Sort by name puts a_photo before b_photo
    ui.invoke_set_library_sort("name".into());
    tick();
    let first_item = ui.get_media_items().row_data(0).unwrap();
    let second_item = ui.get_media_items().row_data(1).unwrap();
    assert_eq!(first_item.title.as_str(), "a_photo.png");
    assert_eq!(second_item.title.as_str(), "b_photo.png");

    // Select first image by library index and navigate to next image via RightArrow
    ui.invoke_select_media(first_item.entry_index);
    tick();
    assert_eq!(ui.get_active_mode().as_str(), "image");
    assert_eq!(ui.get_active_title().as_str(), "a_photo.png");
    ui.invoke_focus_root();
    tick();
    send_key(&ui, Key::RightArrow);
    assert_eq!(ui.get_active_title().as_str(), "b_photo.png");
    send_key(&ui, Key::LeftArrow);
    assert_eq!(ui.get_active_title().as_str(), "a_photo.png");

    // Real-viewport fit modes: 100% actual vs Fit Page
    ui.invoke_select_media(second_item.entry_index); // b_photo.png (1200x800)
    tick();
    ui.invoke_set_fit_mode("actual".into());
    tick();
    assert!(
        ui.get_zoom_scale() > 1.01,
        "1200x800 image at 100% actual should zoom > 1.0 in ~860px viewport (got {})",
        ui.get_zoom_scale()
    );
    ui.invoke_set_fit_mode("fit".into());
    tick();
    assert!((ui.get_zoom_scale() - 1.0).abs() < 1e-3);

    // Clear search restores full list
    ui.invoke_update_library_search("".into());
    tick();
    assert!(ui.get_media_items().row_count() >= 7);

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ui_wave2b_pdf_jump_clipboard_pane_collapse_and_fullscreen() {
    let (ui, _ctrl, dir, clipboard) = setup_test_ui_with_clipboard("wave2b_pdf_clip");

    // PDF direct page jump ("3" -> 0-based page 2)
    assert_eq!(ui.get_active_mode().as_str(), "pdf");
    ui.invoke_jump_to_page("3".into());
    tick();
    assert_eq!(ui.get_current_page(), 2);

    // Ctrl+C copies rendered RGBA frame on PDF mode, and plain text on Markdown mode
    ui.invoke_focus_root();
    tick();
    send_chord(&ui, Key::Control, "c");
    assert!(
        clipboard.last_image_dimensions().is_some(),
        "Ctrl+C on PDF should copy rendered RGBA frame to clipboard"
    );
    ui.invoke_select_media(2); // Sample Markdown
    tick();
    ui.invoke_focus_root();
    tick();
    send_chord(&ui, Key::Control, "c");
    let copied = clipboard.get_text().unwrap_or_default();
    assert!(
        !copied.is_empty(),
        "Ctrl+C on Markdown should copy plain text to clipboard"
    );

    // Pane collapse toggles via Ctrl+B / Ctrl+I
    assert!(!ui.get_left_pane_collapsed());
    send_chord(&ui, Key::Control, "b");
    assert!(ui.get_left_pane_collapsed());
    send_chord(&ui, Key::Control, "b");
    assert!(!ui.get_left_pane_collapsed());

    assert!(!ui.get_right_pane_collapsed());
    send_chord(&ui, Key::Control, "i");
    assert!(ui.get_right_pane_collapsed());
    send_chord(&ui, Key::Control, "i");
    assert!(!ui.get_right_pane_collapsed());

    // F11 / toggle-fullscreen toggles fullscreen mode
    assert!(!ui.get_fullscreen());
    ui.invoke_toggle_fullscreen();
    assert!(ui.get_fullscreen());
    ui.invoke_toggle_fullscreen();
    assert!(!ui.get_fullscreen());

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn media_engine_wave2b_gif_disposal_and_delays() {
    let mut gif_bytes = Vec::new();
    {
        let mut encoder = gif::Encoder::new(&mut gif_bytes, 4, 4, &[255, 0, 0, 0, 255, 0, 0, 0, 255])
            .expect("gif encoder");
        let mut f1 = gif::Frame::from_indexed_pixels(4, 4, vec![0u8; 16], None);
        f1.delay = 5; // 50ms
        f1.dispose = gif::DisposalMethod::Background;
        encoder.write_frame(&f1).unwrap();

        let mut f2 = gif::Frame::from_indexed_pixels(2, 2, vec![1u8; 4], None);
        f2.left = 0;
        f2.top = 0;
        f2.delay = 12; // 120ms
        f2.dispose = gif::DisposalMethod::Keep;
        encoder.write_frame(&f2).unwrap();
    }

    let (frames, delays_ms) =
        crate::media_engine::decode_animated_gif(&gif_bytes).expect("decode gif");
    assert_eq!(frames.len(), 2);
    assert_eq!(delays_ms, vec![50, 120]);
    // Frame 1 (0,0) is red (255,0,0,255)
    assert_eq!(&frames[0].pixels[0..4], &[255, 0, 0, 255]);
    // Frame 2 (0,0) is green (0,255,0,255), while (3,3) was cleared by DisposalMethod::Background
    assert_eq!(&frames[1].pixels[0..4], &[0, 255, 0, 255]);
    let idx_3_3 = (3 * 4 + 3) * 4;
    assert_eq!(
        frames[1].pixels[idx_3_3 + 3],
        0,
        "DisposalMethod::Background must clear previous frame region outside frame 2"
    );
}

#[test]
fn ui_wave3b_pdf_outlines_find_continuous_md_copy_gallery_video_volume_and_recents() {
    let (ui, ctrl, dir, clipboard) = setup_test_ui_with_clipboard("wave3b_omni");

    // 1. Sample PDF exposes 4-chapter outlines & outline click jumps pages
    assert_eq!(ui.get_active_mode().as_str(), "pdf");
    assert_eq!(ui.get_outline_items().row_count(), 4);
    let ch3 = ui.get_outline_items().row_data(2).unwrap();
    ui.invoke_select_outline_item(ch3.target_index, ch3.target_y_px);
    tick();
    assert_eq!(ui.get_current_page(), 2);

    // 2. PDF Ctrl+F search finds matches and jumps across pages
    ui.invoke_find_query_changed("hayro".into());
    tick();
    let status = ui.get_find_status_text().to_string();
    assert!(
        status.contains('/'),
        "PDF search should report match counter like 1/N, got '{status}'"
    );
    ui.invoke_find_next();
    tick();
    ui.invoke_close_find();

    // 3. PDF Continuous Scroll mode populates 4 page items
    assert!(!ui.get_pdf_continuous_mode());
    ui.invoke_toggle_pdf_continuous();
    tick();
    assert!(ui.get_pdf_continuous_mode());
    assert_eq!(ui.get_pdf_continuous_pages().row_count(), 4);
    ui.invoke_toggle_pdf_continuous();

    // 4. Markdown mode: headings outline, search highlight, and code-block copy
    ui.invoke_select_media(2);
    tick();
    assert_eq!(ui.get_active_mode().as_str(), "markdown");
    assert!(ui.get_outline_items().row_count() >= 1);
    let code_idx = (0..ui.get_markdown_blocks().row_count())
        .find(|&i| ui.get_markdown_blocks().row_data(i).unwrap().kind.as_str() == "code")
        .expect("sample markdown should include a code block");
    ui.invoke_copy_code_block(code_idx as i32);
    assert!(
        !clipboard.get_text().unwrap_or_default().is_empty(),
        "Copy button on Markdown code block must copy text to clipboard"
    );
    ui.invoke_find_query_changed("Slint".into());
    tick();
    assert!(ui.get_find_status_text().as_str().contains('/'));
    ui.invoke_close_find();

    // 5. 4-column Grid Gallery toggle populates gallery rows
    ui.invoke_toggle_gallery_view();
    tick();
    assert!(ui.get_gallery_view_open());
    assert!(ui.get_gallery_rows().row_count() >= 1);
    ui.invoke_toggle_gallery_view();

    // 6. Video volume & mute controls
    ui.invoke_select_media(3);
    tick();
    assert_eq!(ui.get_active_mode().as_str(), "video");
    assert!(!ui.get_video_muted());
    ui.invoke_video_toggle_mute();
    assert!(ui.get_video_muted());
    assert_eq!(ui.get_video_audio_status().as_str(), "Muted");
    ui.invoke_video_set_volume(0.5);
    assert!(!ui.get_video_muted());
    assert!((ui.get_video_volume() - 0.5).abs() < 0.02);

    // 7. Opening a local file records Recent Paths and Clear empties it
    let sample_md = dir.join("recent_note.md");
    std::fs::write(&sample_md, "# Recent Note\n\nHello.\n").unwrap();
    ctrl.open_path_direct(&ui, &sample_md).expect("open recent note");
    tick();
    assert!(ui.get_recent_paths().row_count() >= 1);
    ui.invoke_clear_recent_paths();
    assert_eq!(ui.get_recent_paths().row_count(), 0);

    let _ = std::fs::remove_dir_all(dir);
}
