use std::path::PathBuf;
use std::rc::Rc;

use desktop_integration::diagnostics::DiagnosticLogger;

use crate::VideoStudioWindow;
use crate::controller::{VideoStudioController, VideoStudioServices};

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
    i_slint_backend_testing::init_no_event_loop();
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
    (ui, ctrl, dir)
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
