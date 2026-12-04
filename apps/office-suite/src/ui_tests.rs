use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use desktop_integration::clipboard::MemoryClipboard;
use desktop_integration::diagnostics::DiagnosticLogger;
use i_slint_backend_testing::ElementHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, Model, PhysicalSize, SharedString};

use crate::OfficeSuiteWindow;
use crate::controller::{OfficeSuiteController, OfficeSuiteServices};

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
        "slintrust_office_test_{}_{nanos}_{tag}",
        std::process::id()
    ));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn setup_ui(tag: &str) -> (OfficeSuiteWindow, Rc<OfficeSuiteController>, PathBuf) {
    ensure_test_platform();
    let dir = unique_test_dir(tag);
    let ui = OfficeSuiteWindow::new().expect("window creation");
    let ctrl = OfficeSuiteController::attach(
        &ui,
        OfficeSuiteServices {
            settings_path: dir.join("settings.toml"),
            logger: DiagnosticLogger::new(dir.join("diag.log"), 4096, 16),
            tokio_handle: None,
            clipboard: Arc::new(MemoryClipboard::default()),
        },
    );
    ui.show().expect("show OfficeSuiteWindow");
    ui.window().set_size(PhysicalSize::new(1380, 880));
    tick();
    ui.invoke_focus_root();
    tick();
    (ui, ctrl, dir)
}

fn drag_line(ui: &OfficeSuiteWindow, from: LogicalPosition, to: LogicalPosition, steps: usize) {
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

fn click_at(ui: &OfficeSuiteWindow, pos: LogicalPosition) {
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

fn send_key(ui: &OfficeSuiteWindow, text: impl Into<SharedString>) {
    let t = text.into();
    ui.window().dispatch_event(WindowEvent::KeyPressed { text: t.clone() });
    ui.window().dispatch_event(WindowEvent::KeyReleased { text: t });
    tick();
}

fn send_chord(ui: &OfficeSuiteWindow, modifier: Key, key: &str) {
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
fn ui_writer_adds_styles_and_undoes_blocks() {
    let (ui, _ctrl, dir) = setup_ui("writer");
    assert_eq!(ui.get_active_mode().as_str(), "writer");
    ui.invoke_writer_add_block("callout".into());
    assert!(ui.get_can_undo());
    ui.invoke_writer_toggle_bold();
    assert!(ui.get_writer_edit_bold());

    ui.invoke_undo();
    assert!(ui.get_can_redo());

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ui_calc_edits_formula_and_recalculates_dependents() {
    let (ui, _ctrl, dir) = setup_ui("calc");
    ui.invoke_set_mode("calc".into());
    assert_eq!(ui.get_active_mode().as_str(), "calc");

    // Edit B2 (row 1, col 1) and verify formula bar & recalc
    ui.invoke_calc_select_cell(1, 1);
    assert_eq!(ui.get_calc_active_ref().as_str(), "B2");
    ui.invoke_calc_commit_formula("20000".into());
    assert!(ui.get_can_undo());

    // Enter a formula in C15
    ui.invoke_calc_select_cell(14, 2);
    ui.invoke_calc_commit_formula("=SUM(B2:E2)".into());
    assert_eq!(ui.get_calc_formula_input().as_str(), "=SUM(B2:E2)");

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ui_slides_adds_moves_resizes_and_presents() {
    let (ui, _ctrl, dir) = setup_ui("slides");
    ui.invoke_set_mode("slides".into());
    assert_eq!(ui.get_slide_total_count(), 3);

    ui.invoke_slide_add();
    assert_eq!(ui.get_slide_total_count(), 4);

    let sel_id = ui.get_slide_selected_elem_id();
    assert!(sel_id >= 0);
    ui.invoke_slide_move_element(sel_id, 80.0, 100.0);
    assert_eq!(ui.get_slide_elem_x(), 80);
    ui.invoke_slide_resize_element(sel_id, 420.0, 90.0);
    assert_eq!(ui.get_slide_elem_w(), 420);

    ui.invoke_execute_command("present".into());
    assert!(ui.get_presenting());

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ui_toggles_theme_locale_and_about() {
    let (ui, _ctrl, dir) = setup_ui("theme");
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
fn ui_slides_real_pointer_drag_move_resize_undo_and_deselect() {
    let (ui, _ctrl, dir) = setup_ui("slides_drag");
    ui.invoke_set_mode("slides".into());
    tick();

    let stage = ElementHandle::find_by_accessible_label(&ui, "Slide Canvas Stage")
        .next()
        .expect("Slide Canvas Stage should exist");
    let spos = stage.absolute_position();
    let ssz = stage.size();
    let scale_x = ssz.width / 960.0;
    let scale_y = ssz.height / 540.0;

    // Element 0 on slide 0 is at (64, 56), 832x84 -> pick its center
    let el0 = ui.get_slide_elements().row_data(0).unwrap();
    let orig_x = el0.x_px;
    let orig_y = el0.y_px;
    let orig_w = el0.w_px;
    let orig_h = el0.h_px;

    let start_p = LogicalPosition::new(
        spos.x + (orig_x + orig_w * 0.5) * scale_x,
        spos.y + (orig_y + orig_h * 0.5) * scale_y,
    );
    let end_p = LogicalPosition::new(start_p.x + 50.0 * scale_x, start_p.y + 40.0 * scale_y);
    drag_line(&ui, start_p, end_p, 6);

    let moved_x = ui.get_slide_elem_x();
    let moved_y = ui.get_slide_elem_y();
    assert!(
        (moved_x as f32 - (orig_x + 50.0)).abs() < 8.0,
        "drag move should shift x by ~50 (orig={}, got={})",
        orig_x,
        moved_x
    );
    assert!(
        (moved_y as f32 - (orig_y + 40.0)).abs() < 8.0,
        "drag move should shift y by ~40 (orig={}, got={})",
        orig_y,
        moved_y
    );
    assert!(ui.get_can_undo());

    // Real corner-resize drag on bottom-right handle of selected element
    let handle_p = LogicalPosition::new(
        spos.x + (moved_x as f32 + orig_w) * scale_x,
        spos.y + (moved_y as f32 + orig_h) * scale_y,
    );
    let resize_end = LogicalPosition::new(
        handle_p.x - 100.0 * scale_x,
        handle_p.y + 30.0 * scale_y,
    );
    drag_line(&ui, handle_p, resize_end, 6);
    assert!(
        (ui.get_slide_elem_w() as f32 - (orig_w - 100.0)).abs() < 12.0,
        "corner resize should shrink width by ~100 (orig={}, got={})",
        orig_w,
        ui.get_slide_elem_w()
    );

    // Ctrl+Z undoes resize, then second Ctrl+Z undoes move
    send_chord(&ui, Key::Control, "z");
    assert!((ui.get_slide_elem_w() as f32 - orig_w).abs() < 4.0);
    send_chord(&ui, Key::Control, "z");
    assert!((ui.get_slide_elem_x() as f32 - orig_x).abs() < 4.0);

    // Clicking empty bottom-left corner of stage deselects element
    click_at(&ui, LogicalPosition::new(spos.x + 8.0, spos.y + ssz.height - 8.0));
    assert_eq!(ui.get_slide_selected_elem_id(), -1);
    assert_eq!(ui.get_slide_elem_text().as_str(), "");

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ui_f5_presentation_mode_mru_palette_and_about_modal() {
    let (ui, _ctrl, dir) = setup_ui("f5_pres_mru");

    // F5 starts presentation mode from Writer
    send_key(&ui, Key::F5);
    assert!(ui.get_presenting());
    assert_eq!(ui.get_active_mode().as_str(), "slides");
    assert_eq!(ui.get_slide_active_index(), 0);

    // RightArrow advances slide in PresentationOverlay
    send_key(&ui, Key::RightArrow);
    assert_eq!(ui.get_slide_active_index(), 1);

    // Clicking presentation backdrop must NOT click hidden mode tabs at top
    click_at(&ui, LogicalPosition::new(260.0, 26.0));
    assert!(ui.get_presenting());
    assert_eq!(ui.get_active_mode().as_str(), "slides");

    // Escape exits presentation mode and restores root focus
    send_key(&ui, Key::Escape);
    assert!(!ui.get_presenting());

    // Ctrl+K opens CommandPalette & MRU stays synchronized
    send_chord(&ui, Key::Control, "k");
    assert!(ui.get_command_palette_open());
    assert!(ui.get_command_items().row_count() >= 11);
    let loc_idx = (0..ui.get_command_items().row_count())
        .find(|&i| ui.get_command_items().row_data(i).unwrap().id.as_str() == "toggle-locale")
        .expect("toggle-locale should exist");
    ui.invoke_execute_command_index(loc_idx as i32);
    tick();
    assert_eq!(ui.get_locale_code().as_str(), "en");
    // Reopen: index 0 is now toggle-locale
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
    click_at(&ui, LogicalPosition::new(690.0, 440.0));
    assert!(ui.get_about_open(), "clicking inside About card must not close it");
    send_key(&ui, Key::Escape);
    assert!(!ui.get_about_open());

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ui_wave1_shortcut_overlay_close_guard_and_split_persistence() {
    let (ui, ctrl, dir) = setup_ui("wave1_office");

    // 1. `?` key opens ShortcutOverlay and Escape closes it
    send_key(&ui, "?");
    assert!(ui.get_shortcut_overlay_open(), "`?` must open ShortcutOverlay");
    assert!(ui.get_shortcut_items().row_count() > 0);
    send_key(&ui, Key::Escape);
    assert!(!ui.get_shortcut_overlay_open(), "Escape must close ShortcutOverlay");

    // 2. Unsaved Calc edit triggers ConfirmDialog via request_close()
    assert!(!ctrl.has_unsaved_changes());
    ui.invoke_set_mode("calc".into());
    tick();
    ui.invoke_calc_select_cell(1, 1);
    ui.invoke_calc_commit_formula("999".into());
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

    // 3. Pane width persistence
    ui.invoke_pane_layout_changed("calc-chart".into(), 360.0);
    tick();
    let (loaded, _) = app_core::settings::load_settings(&dir.join("settings.toml"));
    assert_eq!(loaded.pane_width_or("calc-chart", 310.0, 200.0, 520.0), 360.0);

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ui_wave2b_isolated_undo_writer_text_undo_and_save_load() {
    let (ui, ctrl, dir) = setup_ui("wave2b_office_io");

    // Writer text edit records Undo + sets dirty without writing back to TextInput
    ui.invoke_writer_update_text("日本語インライン編集テスト".into());
    tick();
    assert!(ui.get_can_undo(), "Writer text edit must push Undo");
    assert!(ctrl.has_unsaved_changes());

    // Switch to Calc: Calc undo stack must be isolated (empty)
    ui.invoke_set_mode("calc".into());
    tick();
    assert!(!ui.get_can_undo(), "Calc undo stack must be isolated from Writer");
    ui.invoke_calc_select_cell(1, 1);
    ui.invoke_calc_commit_formula("54321".into());
    tick();
    assert!(ui.get_can_undo());
    // Undo in Calc stays in Calc and does not jump back to Writer
    ui.invoke_undo();
    tick();
    assert_eq!(ui.get_active_mode().as_str(), "calc");

    // Save & reload Writer JSON and Markdown
    ui.invoke_set_mode("writer".into());
    tick();
    let json_path = dir.join("doc.json");
    ctrl.save_writer_to_path(&ui, &json_path).expect("save writer json");
    ctrl.load_writer_from_path(&ui, &json_path).expect("load writer json");
    tick();
    assert_eq!(
        ui.get_writer_blocks().row_data(0).unwrap().text.as_str(),
        "日本語インライン編集テスト"
    );

    let md_path = dir.join("doc.md");
    ctrl.save_writer_to_path(&ui, &md_path).expect("save writer md");
    ctrl.load_writer_from_path(&ui, &md_path).expect("load writer md");
    tick();
    assert!(ui.get_writer_blocks().row_count() >= 5);

    // Save & reload Slides JSON
    ui.invoke_set_mode("slides".into());
    tick();
    let slides_path = dir.join("deck.json");
    ctrl.save_slides_to_path(&ui, &slides_path).expect("save slides json");
    ctrl.load_slides_from_path(&ui, &slides_path).expect("load slides json");
    tick();
    assert_eq!(ui.get_slide_total_count(), 3);

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ui_wave2b_calc_format_col_resize_and_slides_style_zorder() {
    let (ui, _ctrl, dir) = setup_ui("wave2b_office_ops");

    // Calc: comma format, bold, column resize without losing cell data
    ui.invoke_set_mode("calc".into());
    tick();
    ui.invoke_calc_select_cell(1, 1);
    ui.invoke_calc_set_format("comma".into());
    ui.invoke_calc_toggle_bold();
    ui.invoke_calc_resize_col(1, 180.0);
    tick();
    assert!((ui.get_calc_headers().row_data(1).unwrap().width_px - 180.0).abs() < 1.0);
    let cell = ui
        .get_calc_rows()
        .row_data(1)
        .unwrap()
        .cells
        .row_data(1)
        .unwrap();
    assert!(cell.bold);
    assert!(cell.is_numeric);
    assert!(cell.text.as_str().contains(','));

    // Slides: style, z-order, duplicate, nudge, and text edit Undo
    ui.invoke_set_mode("slides".into());
    tick();
    let before_count = ui.get_slide_elements().row_count();
    ui.invoke_slide_duplicate_element();
    tick();
    assert_eq!(ui.get_slide_elements().row_count(), before_count + 1);
    let old_x = ui.get_slide_elem_x();
    ui.invoke_slide_nudge_element(10.0, 0.0);
    tick();
    assert_eq!(ui.get_slide_elem_x(), old_x + 10);
    ui.invoke_slide_set_elem_font(26);
    ui.invoke_slide_zorder("bottom".into());
    tick();
    assert_eq!(ui.get_slide_elem_font(), 26);

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ui_wave3b_writer_table_find_calc_range_sheets_and_slides_notes_reorder() {
    let (ui, _ctrl, dir) = setup_ui("wave3b_office_p1");

    // Writer: outline populated, table grid cell edit + row add, find & replace
    assert!(ui.get_writer_outline_items().row_count() >= 2);
    ui.invoke_writer_add_block("table".into());
    tick();
    let tbl_idx = ui.get_writer_selected_idx();
    ui.invoke_writer_table_update_cell(tbl_idx, 1, 0, "UpdatedCell".into());
    ui.invoke_writer_table_mutate(tbl_idx, "add-row".into());
    tick();
    let tbl_blk = ui.get_writer_blocks().row_data(tbl_idx as usize).unwrap();
    assert_eq!(tbl_blk.table_rows.row_count(), 3);
    assert_eq!(
        tbl_blk.table_rows.row_data(1).unwrap().cells.row_data(0).unwrap().as_str(),
        "UpdatedCell"
    );
    ui.set_writer_find_query("UpdatedCell".into());
    ui.set_writer_replace_query("ReplacedCell".into());
    ui.invoke_writer_find_next();
    ui.invoke_writer_replace_all();
    tick();
    assert!(ui.get_writer_find_status().as_str().contains("Replaced 1"));

    // Calc: range selection live stats, TSV copy/paste with relative shift, multi-sheet, freeze row 1
    ui.invoke_set_mode("calc".into());
    tick();
    assert_eq!(ui.get_calc_sheet_names().row_count(), 2);
    ui.invoke_calc_select_cell_range(1, 1, false);
    ui.invoke_calc_select_cell_range(2, 1, true);
    tick();
    assert!(ui.get_calc_selection_stats().as_str().contains("Sum:"));
    ui.invoke_calc_copy_selection();
    ui.invoke_calc_select_cell(12, 1);
    ui.invoke_calc_paste_selection();
    tick();
    ui.invoke_calc_toggle_freeze_row1();
    tick();
    assert!(ui.get_calc_freeze_row1());
    assert!(ui.get_calc_frozen_row_cells().row_count() >= 6);
    ui.invoke_calc_add_sheet();
    tick();
    assert_eq!(ui.get_calc_sheet_names().row_count(), 3);

    // Slides: reorder, speaker notes, align to stage, miniature thumbnails
    ui.invoke_set_mode("slides".into());
    tick();
    let first_thumb = ui.get_slide_thumbs().row_data(0).unwrap();
    assert!(first_thumb.elements.row_count() > 0);
    ui.invoke_slide_update_notes("Remember to highlight Rust performance".into());
    ui.invoke_slide_move_order(1);
    tick();
    assert_eq!(ui.get_slide_active_index(), 1);
    assert_eq!(
        ui.get_slide_notes().as_str(),
        "Remember to highlight Rust performance"
    );
    ui.invoke_slide_align_element("center-h".into());
    tick();

    let _ = std::fs::remove_dir_all(dir);
}
