use std::cell::Cell;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use desktop_integration::diagnostics::DiagnosticLogger;
use i_slint_backend_testing::ElementHandle;
use slint::{ComponentHandle, Model, PhysicalSize};

use crate::MdStudioWindow;
use crate::controller::{StudioController, StudioServices};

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
}

fn unique_test_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "slintrust_mdstudio_ui_{}_{nanos}_{tag}",
        std::process::id()
    ))
}

fn setup_studio(tag: &str) -> (MdStudioWindow, StudioController, PathBuf) {
    ensure_test_platform();
    let dir = unique_test_dir(tag);
    let ui = MdStudioWindow::new().expect("create MdStudioWindow");
    let ctrl = StudioController::attach(
        &ui,
        StudioServices {
            settings_path: dir.join("md-studio.toml"),
            logger: DiagnosticLogger::new(dir.join("diag.log"), 4096, 64),
            initial_vault_dir: None,
        },
    );
    ui.show().expect("show MdStudioWindow");
    ui.window().set_size(PhysicalSize::new(1320, 840));
    tick();
    (ui, ctrl, dir)
}

#[test]
fn md_01_note_selection_preview_blocks_task_toggle_and_undo_redo() {
    let (ui, _ctrl, dir) = setup_studio("edit_task");

    // Sample vault loads welcome note with structured preview blocks, outline, and backlinks
    assert!(ui.get_note_items().row_count() >= 5);
    assert!(ui.get_preview_blocks().row_count() >= 8);
    assert!(ui.get_outline_items().row_count() >= 2);
    assert!(ui.get_backlink_items().row_count() >= 2);

    // Toggle task checkbox #2 (Windows 11 task) in preview -> mutates Markdown source!
    let before_md = ui.get_editor_text().to_string();
    assert!(before_md.contains("- [ ] Windows 11"));
    ui.invoke_task_checkbox_toggled(2);
    tick();
    assert!(ui.get_editor_text().as_str().contains("- [x] Windows 11"));
    assert!(ui.get_active_note_dirty());
    assert!(ui.get_can_undo());

    // Undo restores previous Markdown source
    ui.invoke_undo_clicked();
    tick();
    assert!(ui.get_editor_text().as_str().contains("- [ ] Windows 11"));
    assert!(ui.get_can_redo());

    // Redo re-applies checked state
    ui.invoke_redo_clicked();
    tick();
    assert!(ui.get_editor_text().as_str().contains("- [x] Windows 11"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn md_02_vault_search_backlink_navigation_and_external_conflict_banner() {
    let (ui, ctrl, dir) = setup_studio("search_conflict");

    // Japanese full-text search
    ui.invoke_vault_search_changed("日本語 IME".into());
    tick();
    let hits = ui.get_note_items().row_count();
    assert!((1..5).contains(&hits));

    // Clear search & navigate via backlink
    ui.invoke_vault_search_changed("".into());
    tick();
    let first_bl = ui.get_backlink_items().row_data(0).expect("backlink");
    ui.invoke_backlink_clicked(first_bl.source_id.clone());
    tick();
    assert_eq!(ui.get_active_note_title().as_str(), first_bl.source_title.as_str());

    // External file conflict detection on real temp vault
    let vault_dir = dir.join("real_vault");
    std::fs::create_dir_all(&vault_dir).unwrap();
    let note_path = vault_dir.join("conflict.md");
    std::fs::write(&note_path, "# Initial\n").unwrap();
    ctrl.load_vault_dir_for_test(&ui, vault_dir).unwrap();
    assert!(!ui.get_external_conflict());

    std::fs::write(&note_path, "# Modified Externally\nExtra body\n").unwrap();
    ctrl.poll_external_changes(&ui);
    assert!(ui.get_external_conflict());

    ui.invoke_reload_from_disk_clicked();
    tick();
    assert!(!ui.get_external_conflict());
    assert!(ui.get_editor_text().as_str().contains("Modified Externally"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn md_03_view_modes_command_palette_i18n_and_about_slint() {
    let (ui, _ctrl, dir) = setup_studio("modes_i18n");

    // View modes: Edit (0), Split (1), Preview (2)
    ui.set_view_mode(0);
    tick();
    assert_eq!(ui.get_view_mode(), 0);
    ui.set_view_mode(2);
    tick();
    assert_eq!(ui.get_view_mode(), 2);

    // Command Palette / Quick Switcher
    ui.invoke_open_command_palette();
    tick();
    assert!(ui.get_command_palette_open());
    assert!(ui.get_command_results().row_count() >= 8);
    ui.invoke_dismiss_overlays();
    tick();
    assert!(!ui.get_command_palette_open());

    // Runtime i18n JA <-> EN
    assert_eq!(ui.get_localized_app_title().as_str(), "SlintRust Markdown ナレッジスタジオ");
    ui.invoke_switch_language("en".into());
    tick();
    assert_eq!(ui.get_localized_app_title().as_str(), "SlintRust Markdown Studio");
    ui.invoke_switch_language("ja".into());
    tick();
    assert_eq!(ui.get_localized_app_title().as_str(), "SlintRust Markdown ナレッジスタジオ");

    // AboutSlint attribution widget
    ui.set_about_open(true);
    tick();
    assert!(
        ElementHandle::find_by_element_type_name(&ui, "AboutSlint")
            .next()
            .is_some(),
        "AboutSlint must be rendered in About modal"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
