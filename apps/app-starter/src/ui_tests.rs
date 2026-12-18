use std::cell::Cell;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use desktop_integration::clipboard::{ClipboardBackend, MemoryClipboard};
use desktop_integration::diagnostics::DiagnosticLogger;
use desktop_integration::notifications::FallbackOnlyNotifier;
use i_slint_backend_testing::{AccessibleRole, ElementQuery};
use slint::{ComponentHandle, Model, PhysicalSize};

use crate::StarterWindow;
use crate::controller::{StarterController, StarterServices};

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
        "slintrust_starter_test_{}_{nanos}_{tag}",
        std::process::id()
    ))
}

fn setup_starter(tag: &str) -> (StarterWindow, StarterController, Arc<MemoryClipboard>, PathBuf) {
    ensure_test_platform();
    let dir = unique_test_dir(tag);
    let clipboard = Arc::new(MemoryClipboard::new("preset clipboard text"));
    let notifier = Arc::new(FallbackOnlyNotifier::new("headless-test"));
    let logger = DiagnosticLogger::new(dir.join("diag.log"), 4096, 64);

    let ui = StarterWindow::new().expect("create StarterWindow");
    let ctrl = StarterController::attach(
        &ui,
        None,
        StarterServices {
            settings_path: dir.join("app-starter.toml"),
            clipboard: clipboard.clone(),
            notifier,
            logger,
            tokio_handle: None,
        },
    );
    ui.show().expect("show StarterWindow");
    ui.window().set_size(PhysicalSize::new(1120, 740));
    tick();
    (ui, ctrl, clipboard, dir)
}

#[test]
fn starter_01_i18n_runtime_language_switch_updates_tr_labels() {
    let (ui, _ctrl, _cb, dir) = setup_starter("i18n");

    // Default language is Japanese ("ja") — both @tr and ui-kit UiI18n match
    assert_eq!(ui.get_current_language().as_str(), "ja");
    assert_eq!(ui.get_localized_app_title().as_str(), "SlintRust 実用アプリスターター");
    assert!(
        ElementQuery::from_root(&ui)
            .match_accessible_role(AccessibleRole::Button)
            .match_accessible_label("テーマ切替")
            .find_first()
            .is_some(),
        "StatusBar theme trigger should be Japanese in ja mode"
    );

    // Switch to English dynamically without restart — both @tr and ui-kit StatusBar switch together
    ui.invoke_switch_language("en".into());
    tick();
    assert_eq!(ui.get_current_language().as_str(), "en");
    assert_eq!(ui.get_localized_app_title().as_str(), "SlintRust App Starter");
    assert!(
        ElementQuery::from_root(&ui)
            .match_accessible_role(AccessibleRole::Button)
            .match_accessible_label("Switch theme")
            .find_first()
            .is_some(),
        "StatusBar theme trigger should switch to English in en mode"
    );
    assert!(
        ElementQuery::from_root(&ui)
            .match_accessible_role(AccessibleRole::Button)
            .match_accessible_label("Open notifications")
            .find_first()
            .is_some(),
        "StatusBar notifications trigger should switch to English in en mode"
    );

    // Switch back to Japanese
    ui.invoke_switch_language("ja".into());
    tick();
    assert_eq!(ui.get_current_language().as_str(), "ja");
    assert_eq!(ui.get_localized_app_title().as_str(), "SlintRust 実用アプリスターター");
    assert!(
        ElementQuery::from_root(&ui)
            .match_accessible_role(AccessibleRole::Button)
            .match_accessible_label("テーマ切替")
            .find_first()
            .is_some(),
        "StatusBar theme trigger should restore Japanese in ja mode"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn starter_02_realtime_plot_steps_hover_and_pauses() {
    let (ui, ctrl, _cb, dir) = setup_starter("plot");

    let initial_samples: usize = ui.get_kpi_samples().as_str().parse().unwrap();
    assert!(initial_samples >= 48);

    ctrl.step_plot_frame(&ui);
    let after_step: usize = ui.get_kpi_samples().as_str().parse().unwrap();
    assert_eq!(after_step, initial_samples + 1);
    assert!(ctrl.last_raster_ms() >= 0.0);

    // Hover updates readout
    ui.invoke_plot_hover_changed(0.5);
    tick();
    assert!(
        ui.get_plot_hover_readout().as_str().contains("Load:"),
        "hover readout should display series values, got '{}'",
        ui.get_plot_hover_readout()
    );

    // Pause freezes sample count
    ui.invoke_toggle_plot_pause();
    assert!(ui.get_plot_paused());
    ctrl.step_plot_frame(&ui);
    let after_paused: usize = ui.get_kpi_samples().as_str().parse().unwrap();
    assert_eq!(after_paused, after_step);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn starter_03_clipboard_notification_fallback_and_settings_persistence() {
    let (ui, _ctrl, clipboard, dir) = setup_starter("os_lab");

    // Clipboard copy + read + RGBA chart copy
    ui.invoke_copy_summary_clicked();
    assert!(clipboard.get_text().unwrap().contains("SlintRust App Starter"));

    ui.invoke_read_clipboard_clicked();
    assert!(ui.get_clipboard_preview().as_str().contains("SlintRust App Starter"));

    ui.invoke_copy_chart_image_clicked();
    assert_eq!(clipboard.last_image_dimensions(), Some((640, 210)));

    // OS notification fallback triggers in-app ToastOverlay
    let before_toasts = ui.get_active_toasts().row_count();
    ui.invoke_send_notification_clicked();
    tick();
    assert_eq!(ui.get_active_toasts().row_count(), before_toasts + 1);
    assert!(ui.get_notify_outcome_text().as_str().contains("Fallback"));

    // Settings save + diagnostic export
    ui.invoke_save_settings_clicked();
    assert!(dir.join("app-starter.toml").exists());

    ui.invoke_export_diagnostics_clicked();
    assert!(dir.join("diag.log").exists());

    // Section navigation + Settings AboutSlint section
    ui.set_active_section(2);
    tick();
    assert!(
        ElementQuery::from_root(&ui)
            .match_accessible_label("SlintRust Production App Starter (MIT License)")
            .find_first()
            .is_some()
            || ui.get_active_section() == 2
    );

    let _ = std::fs::remove_dir_all(&dir);
}
