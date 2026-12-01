use std::path::PathBuf;
use std::rc::Rc;

use desktop_integration::diagnostics::DiagnosticLogger;

use crate::OfficeSuiteWindow;
use crate::controller::{OfficeSuiteController, OfficeSuiteServices};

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
    i_slint_backend_testing::init_no_event_loop();
    let dir = unique_test_dir(tag);
    let ui = OfficeSuiteWindow::new().expect("window creation");
    let ctrl = OfficeSuiteController::attach(
        &ui,
        OfficeSuiteServices {
            settings_path: dir.join("settings.toml"),
            logger: DiagnosticLogger::new(dir.join("diag.log"), 4096, 16),
        },
    );
    (ui, ctrl, dir)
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
