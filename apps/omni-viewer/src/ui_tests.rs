use std::path::PathBuf;
use std::rc::Rc;

use desktop_integration::diagnostics::DiagnosticLogger;

use crate::OmniViewerWindow;
use crate::controller::{OmniViewerController, OmniViewerServices};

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

fn setup_test_ui(tag: &str) -> (OmniViewerWindow, Rc<OmniViewerController>, PathBuf) {
    i_slint_backend_testing::init_no_event_loop();
    let dir = unique_test_dir(tag);
    let ui = OmniViewerWindow::new().expect("window creation");
    let ctrl = OmniViewerController::attach(
        &ui,
        OmniViewerServices {
            settings_path: dir.join("settings.toml"),
            logger: DiagnosticLogger::new(dir.join("diag.log"), 4096, 16),
            tokio_handle: None,
        },
    );
    (ui, ctrl, dir)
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
