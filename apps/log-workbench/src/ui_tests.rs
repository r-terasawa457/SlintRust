use std::cell::Cell;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use desktop_integration::clipboard::{ClipboardBackend, MemoryClipboard};
use desktop_integration::diagnostics::DiagnosticLogger;
use i_slint_backend_testing::ElementHandle;
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, Model, PhysicalSize, SharedString};

use crate::LogWorkbenchWindow;
use crate::controller::{WorkbenchController, WorkbenchServices};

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
        "slintrust_logwb_ui_{}_{nanos}_{tag}",
        std::process::id()
    ))
}

fn setup_workbench(
    tag: &str,
) -> (
    LogWorkbenchWindow,
    WorkbenchController,
    Arc<MemoryClipboard>,
    PathBuf,
) {
    ensure_test_platform();
    let dir = unique_test_dir(tag);
    let clipboard = Arc::new(MemoryClipboard::new(""));
    let ui = LogWorkbenchWindow::new().expect("create LogWorkbenchWindow");
    let ctrl = WorkbenchController::attach(
        &ui,
        WorkbenchServices {
            settings_path: dir.join("log-workbench.toml"),
            clipboard: clipboard.clone(),
            logger: DiagnosticLogger::new(dir.join("diag.log"), 4096, 64),
            tokio_handle: None,
            initial_sample_lines: 2_000,
            initial_file: None,
        },
    );
    ui.show().expect("show LogWorkbenchWindow");
    ui.window().set_size(PhysicalSize::new(1280, 820));
    tick();
    ui.invoke_focus_root();
    tick();
    (ui, ctrl, clipboard, dir)
}

fn send_chord(ui: &LogWorkbenchWindow, modifier: Key, key: &str) {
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
fn logwb_01_facet_regex_and_japanese_search_with_invalid_regex_recovery() {
    let (ui, _ctrl, _cb, dir) = setup_workbench("search");
    assert_eq!(ui.get_log_rows().row_count(), 2_000);

    // Filter by ERROR level
    ui.invoke_level_selected("ERROR".into());
    tick();
    let err_rows = ui.get_log_rows().row_count();
    assert!(err_rows > 0 && err_rows < 2_000);

    // Japanese regex search
    ui.invoke_search_query_changed("タイムアウト|スケーリング".into());
    tick();
    let jp_hits = ui.get_log_rows().row_count();
    assert!(jp_hits > 0 && jp_hits <= err_rows);
    assert!(ui.get_regex_error().as_str().is_empty());

    // Invalid regex must show non-fatal error while preserving last valid rows
    ui.invoke_search_query_changed("[unclosed(".into());
    tick();
    assert!(!ui.get_regex_error().as_str().is_empty());
    assert_eq!(ui.get_log_rows().row_count(), jp_hits);

    // Clearing restores valid state
    ui.invoke_search_query_changed("".into());
    tick();
    assert!(ui.get_regex_error().as_str().is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn logwb_02_inspector_json_fields_clipboard_bookmarks_and_incremental_append() {
    let (ui, _ctrl, clipboard, dir) = setup_workbench("inspector");

    // Select JSONL row (even seq -> index 1 has seq=2 which is JSONL)
    ui.invoke_row_selected(1);
    tick();
    assert!(!ui.get_inspector_raw().as_str().is_empty());
    assert!(ui.get_inspector_fields().row_count() >= 4);

    // Copy raw & JSON to mock clipboard
    ui.invoke_copy_raw_clicked();
    assert!(clipboard.get_text().unwrap().contains("trace_id"));

    ui.invoke_copy_json_clicked();
    assert!(clipboard.get_text().unwrap().contains("\"level\""));

    // Bookmark toggle + bookmarks-only filter
    ui.invoke_row_bookmark_toggled(1);
    tick();
    assert_eq!(ui.get_kpi_bookmark_text().as_str(), "1");

    ui.invoke_toggle_bookmarks_only();
    tick();
    assert_eq!(ui.get_log_rows().row_count(), 1);

    // Disable bookmarks-only and test incremental row_added batch append
    ui.invoke_toggle_bookmarks_only();
    tick();
    let before_append = ui.get_log_rows().row_count();
    ui.invoke_append_live_batch_clicked();
    tick();
    assert_eq!(ui.get_log_rows().row_count(), before_append + 250);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn logwb_03_tabs_command_palette_i18n_and_about_slint() {
    let (ui, _ctrl, _cb, dir) = setup_workbench("i18n_about");

    // Switch tab
    assert_eq!(ui.get_tabs().row_count(), 2);
    ui.invoke_tab_selected(1);
    tick();
    assert_eq!(ui.get_active_tab_index(), 1);

    // Command palette open & filter
    ui.invoke_open_command_palette();
    tick();
    assert!(ui.get_command_palette_open());
    assert!(ui.get_command_results().row_count() >= 5);
    ui.invoke_dismiss_overlays();
    tick();
    assert!(!ui.get_command_palette_open());

    // Runtime i18n JA <-> EN
    assert_eq!(ui.get_localized_app_title().as_str(), "SlintRust ログ＆テレメトリワークベンチ");
    ui.invoke_switch_language("en".into());
    tick();
    assert_eq!(ui.get_localized_app_title().as_str(), "SlintRust Log Workbench");
    ui.invoke_switch_language("ja".into());
    tick();
    assert_eq!(ui.get_localized_app_title().as_str(), "SlintRust ログ＆テレメトリワークベンチ");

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

#[test]
fn logwb_04_shortcuts_bookmark_scroll_tab_close_and_invalid_regex_tail() {
    let (ui, _ctrl, _cb, dir) = setup_workbench("e2e_fixes");

    // 1. Startup Ctrl+K opens palette; Ctrl+L must NOT toggle live tail behind palette; Ctrl+K toggles closed
    send_chord(&ui, Key::Control, "k");
    assert!(ui.get_command_palette_open());
    assert!(!ui.get_live_tail_active());
    send_chord(&ui, Key::Control, "l");
    assert!(!ui.get_live_tail_active(), "Ctrl+L must be ignored behind open CommandPalette");
    send_chord(&ui, Key::Control, "k");
    assert!(!ui.get_command_palette_open());

    // 2. Bookmark jump to row 500 scrolls log-list (updates log-viewport-y < 0)
    ui.invoke_row_bookmark_toggled(500);
    tick();
    ui.invoke_jump_bookmark(true);
    tick();
    assert!(
        ui.get_log_viewport_y() < -5000.0,
        "bookmark jump to row 500 should scroll log-list (got {})",
        ui.get_log_viewport_y()
    );

    // 3. Closing a tab BEFORE active tab preserves active tab identity (decrements active index)
    ui.invoke_add_sample_tab();
    tick();
    assert_eq!(ui.get_tabs().row_count(), 3);
    assert_eq!(ui.get_active_tab_index(), 2);
    let active_title_before = ui.get_tabs().row_data(2).unwrap().title.to_string();
    ui.invoke_tab_closed(0);
    tick();
    assert_eq!(ui.get_active_tab_index(), 1);
    assert_eq!(
        ui.get_tabs().row_data(1).unwrap().title.as_str(),
        active_title_before.as_str()
    );

    // 4. Invalid regex during live append must NOT flood visible rows
    let rows_before = ui.get_log_rows().row_count();
    ui.invoke_search_query_changed("[unclosed(".into());
    tick();
    ui.invoke_append_live_batch_clicked();
    tick();
    assert_eq!(
        ui.get_log_rows().row_count(),
        rows_before,
        "appended rows must not bypass invalid regex filter"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn logwb_05_wave1_shortcut_overlay_close_guard_and_split_persistence() {
    let (ui, ctrl, _clip, dir) = setup_workbench("logwb05_wave1");

    // 1. StatusBar `?` shortcut button opens ShortcutOverlay, Escape closes it
    let key_btn = i_slint_backend_testing::ElementHandle::find_by_element_id(&ui, "StatusBar::key-ta")
        .next()
        .expect("StatusBar::key-ta should exist");
    let kpos = key_btn.absolute_position();
    let ksz = key_btn.size();
    let kpt = slint::LogicalPosition::new(kpos.x + ksz.width / 2.0, kpos.y + ksz.height / 2.0);
    ui.window().dispatch_event(WindowEvent::PointerMoved { position: kpt });
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position: kpt,
        button: slint::platform::PointerEventButton::Left,
    });
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position: kpt,
        button: slint::platform::PointerEventButton::Left,
    });
    tick();
    assert!(ui.get_shortcut_overlay_open(), "StatusBar `?` must open ShortcutOverlay");
    assert!(ui.get_shortcut_items().row_count() > 0);
    let esc: SharedString = Key::Escape.into();
    ui.window().dispatch_event(WindowEvent::KeyPressed { text: esc.clone() });
    ui.window().dispatch_event(WindowEvent::KeyReleased { text: esc });
    tick();
    assert!(!ui.get_shortcut_overlay_open(), "Escape must close ShortcutOverlay");

    // 2. Active live tail or bookmark triggers ConfirmDialog via request_close()
    assert!(!ctrl.has_unsaved_changes());
    ui.invoke_toggle_live_tail();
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

    // 3. Right pane width persists into log-workbench.toml
    ui.invoke_pane_layout_changed("right".into(), 420.0);
    tick();
    let (loaded, _) = app_core::settings::load_settings(&dir.join("log-workbench.toml"));
    assert_eq!(loaded.pane_width_or("right", 360.0, 240.0, 640.0), 420.0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn logwb_06_wave2a_level_mask_exclude_find_multiline_and_idle_plot() {
    let (ui, ctrl, _clip, dir) = setup_workbench("logwb06_wave2a");

    // 1. Idle step_live_tick must NOT synthesize fake plot frames when live tail is OFF
    assert!(!ctrl.is_live_tail_active());
    let rows_before = ui.get_log_rows().row_count();
    ctrl.step_live_tick(&ui);
    tick();
    assert_eq!(ui.get_log_rows().row_count(), rows_before);

    // 2. Multi-level toggle_level (disable INFO + DEBUG, leaving WARN + ERROR)
    ui.invoke_toggle_level("INFO".into());
    ui.invoke_toggle_level("DEBUG".into());
    tick();
    assert!(!ui.get_level_info());
    assert!(!ui.get_level_debug());
    assert!(ui.get_level_warn());
    assert!(ui.get_level_error());
    let warn_err_count = ui.get_log_rows().row_count();
    assert!(warn_err_count > 0 && warn_err_count < rows_before);

    // 3. Exclude filter narrows visible rows further
    ui.invoke_exclude_query_changed("タイムアウト".into());
    tick();
    assert!(ui.get_log_rows().row_count() < warn_err_count);

    // Reset filters
    ui.invoke_level_selected("ALL".into());
    ui.invoke_exclude_query_changed("".into());
    tick();

    // 4. Separate Find-in-View mode highlights without hiding rows
    let all_rows = ui.get_log_rows().row_count();
    ui.invoke_toggle_find_mode();
    ui.invoke_find_query_changed("wayland".into());
    tick();
    assert_eq!(
        ui.get_log_rows().row_count(),
        all_rows,
        "Find mode must not hide non-matching rows"
    );
    assert_ne!(ui.get_find_match_text().as_str(), "0 / 0");
    ui.invoke_find_step(true);
    tick();

    // 5. Multiline stack trace file load + Stack tab in Inspector + Auto-Follow pause/resume
    std::fs::create_dir_all(&dir).unwrap();
    let log_path = dir.join("stack.log");
    std::fs::write(
        &log_path,
        "10:00:01.000 [ERROR] worker: Boom\n    at worker::run (worker.rs:10)\nCaused by: io timeout\n10:00:02.000 [INFO] worker: Recovered\n",
    )
    .unwrap();
    ctrl.open_file_path(&ui, log_path).unwrap();
    tick();
    assert_eq!(ui.get_log_rows().row_count(), 2);
    assert_eq!(ui.get_log_rows().row_data(0).unwrap().extra_lines_count, 2);
    ui.invoke_inspector_tab_selected(2); // Stack tab
    tick();
    assert!(ui.get_inspector_display_text().as_str().contains("Caused by: io timeout"));

    // Auto-follow pauses on upward scroll during live tail and resumes cleanly
    ui.invoke_toggle_live_tail();
    tick();
    ui.invoke_log_scrolled_up();
    tick();
    assert!(!ui.get_auto_follow());
    assert!(ui.get_tail_follow_paused());
    ui.invoke_resume_auto_follow();
    tick();
    assert!(ui.get_auto_follow());
    assert!(!ui.get_tail_follow_paused());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn logwb_07_wave3a_keyboard_range_copy_time_filter_reload_and_cli_skip() {
    let (ui, _ctrl, clip, dir) = setup_workbench("lw07");

    // 1. Keyboard navigation (Down / End / Home) & B bookmark toggle (tab starts at row 0)
    ui.invoke_navigate_row(1);
    tick();
    assert!(ui.get_log_rows().row_data(1).unwrap().selected);
    ui.invoke_navigate_row(1);
    tick();
    assert!(ui.get_log_rows().row_data(2).unwrap().selected);
    ui.invoke_toggle_selected_bookmark_clicked();
    tick();
    assert!(ui.get_log_rows().row_data(2).unwrap().bookmarked);

    // 2. Shift+Click multi-row range selection & batch copy
    ui.invoke_row_selected(2);
    tick();
    ui.invoke_row_range_selected(5);
    tick();
    assert_eq!(ui.get_selected_range_count(), 4);
    assert!(ui.get_log_rows().row_data(3).unwrap().in_range);
    ui.invoke_copy_selected_rows_clicked();
    tick();
    let copied = clip.get_text().unwrap();
    assert_eq!(copied.lines().count(), 4);

    // 3. Context menu action: filter by module
    ui.invoke_row_context_action(0, "filter-module".into());
    tick();
    assert!(!ui.get_active_module_filter().is_empty());
    ui.invoke_clear_module_filter();
    tick();

    // 4. CLI initial_file skips synthetic 100k tab generation + time range + Reload + recent_files
    let cli_dir = unique_test_dir("lw07_cli");
    std::fs::create_dir_all(&cli_dir).unwrap();
    let log_path = cli_dir.join("prod.log");
    std::fs::write(
        &log_path,
        "10:00:00.000 [INFO] api: req1\n10:05:00.000 [WARN] api: req2\n10:15:00.000 [ERROR] api: req3\n",
    )
    .unwrap();
    let cli_ui = LogWorkbenchWindow::new().expect("create cli window");
    let _cli_ctrl = WorkbenchController::attach(
        &cli_ui,
        WorkbenchServices {
            settings_path: cli_dir.join("lw.toml"),
            clipboard: Arc::new(MemoryClipboard::new("")),
            logger: DiagnosticLogger::new(cli_dir.join("diag.log"), 4096, 32),
            tokio_handle: None,
            initial_sample_lines: 100_000,
            initial_file: Some(log_path.clone()),
        },
    );
    tick();
    assert_eq!(cli_ui.get_tabs().row_count(), 1, "CLI file launch must skip synthetic tabs");
    assert_eq!(cli_ui.get_log_rows().row_count(), 3);
    assert!(cli_ui.get_active_tab_is_file());
    assert_eq!(cli_ui.get_recent_files().row_count(), 1);

    // Time range filter
    cli_ui.invoke_time_range_changed("10:02".into(), "10:10".into());
    tick();
    assert_eq!(cli_ui.get_log_rows().row_count(), 1);
    cli_ui.invoke_time_range_changed("".into(), "".into());
    tick();
    assert_eq!(cli_ui.get_log_rows().row_count(), 3);

    // Manual reload after external edit
    std::fs::write(&log_path, "10:20:00.000 [INFO] api: reloaded_only\n").unwrap();
    cli_ui.invoke_reload_tab_clicked();
    tick();
    assert_eq!(cli_ui.get_log_rows().row_count(), 1);

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&cli_dir);
}
