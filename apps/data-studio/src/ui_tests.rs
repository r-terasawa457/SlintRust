use std::cell::Cell;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use desktop_integration::clipboard::{ClipboardBackend, MemoryClipboard};
use desktop_integration::diagnostics::DiagnosticLogger;
use i_slint_backend_testing::ElementHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, Model, PhysicalSize, SharedString};

use crate::DataStudioWindow;
use crate::controller::{DataStudioController, DataStudioServices};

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
        "slintrust_datastudio_ui_{}_{nanos}_{tag}",
        std::process::id()
    ))
}

fn setup_data_studio(
    tag: &str,
) -> (
    DataStudioWindow,
    DataStudioController,
    Arc<MemoryClipboard>,
    PathBuf,
) {
    ensure_test_platform();
    let dir = unique_test_dir(tag);
    let clipboard = Arc::new(MemoryClipboard::new(""));
    let ui = DataStudioWindow::new().expect("create DataStudioWindow");
    let ctrl = DataStudioController::attach(
        &ui,
        DataStudioServices {
            settings_path: dir.join("data-studio.toml"),
            clipboard: clipboard.clone(),
            logger: DiagnosticLogger::new(dir.join("diag.log"), 4096, 64),
            tokio_handle: None,
        },
    );
    ui.show().expect("show DataStudioWindow");
    ui.window().set_size(PhysicalSize::new(1340, 850));
    tick();
    ui.invoke_focus_root();
    tick();
    (ui, ctrl, clipboard, dir)
}

fn send_key(ui: &DataStudioWindow, text: impl Into<SharedString>) {
    let t = text.into();
    ui.window().dispatch_event(WindowEvent::KeyPressed { text: t.clone() });
    ui.window().dispatch_event(WindowEvent::KeyReleased { text: t });
    tick();
}

fn send_chord(ui: &DataStudioWindow, modifier: Key, key: &str) {
    let win = ui.window();
    let m: SharedString = modifier.into();
    let k: SharedString = key.into();
    win.dispatch_event(WindowEvent::KeyPressed { text: m.clone() });
    win.dispatch_event(WindowEvent::KeyPressed { text: k.clone() });
    win.dispatch_event(WindowEvent::KeyReleased { text: k });
    win.dispatch_event(WindowEvent::KeyReleased { text: m });
    tick();
}

fn double_click_pos(ui: &DataStudioWindow, pos: LogicalPosition) {
    let win = ui.window();
    win.dispatch_event(WindowEvent::PointerMoved { position: pos });
    win.dispatch_event(WindowEvent::PointerPressed {
        position: pos,
        button: PointerEventButton::Left,
    });
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(15));
    win.dispatch_event(WindowEvent::PointerReleased {
        position: pos,
        button: PointerEventButton::Left,
    });
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(25));
    win.dispatch_event(WindowEvent::PointerPressed {
        position: pos,
        button: PointerEventButton::Left,
    });
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(15));
    win.dispatch_event(WindowEvent::PointerReleased {
        position: pos,
        button: PointerEventButton::Left,
    });
    tick();
}

fn drag_line(ui: &DataStudioWindow, from: LogicalPosition, to: LogicalPosition, steps: usize) {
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

#[test]
fn ds_01_dynamic_column_schema_switch_resize_sort_and_scroll() {
    let (ui, _ctrl, _cb, dir) = setup_data_studio("dynamic_cols");

    // Initial table is `orders` (6 columns, 500 rows)
    assert_eq!(ui.get_schema_tables().row_count(), 4);
    assert_eq!(ui.get_grid_columns().row_count(), 6);
    assert_eq!(ui.get_grid_rows().row_count(), 500);

    // Switch dynamically to 16-column wide table!
    ui.invoke_schema_table_selected("wide_analytics_16col".into());
    tick();
    assert_eq!(ui.get_grid_columns().row_count(), 16);
    assert_eq!(ui.get_grid_rows().row_count(), 200);
    assert!(ui.get_total_table_width() > 1400.0);

    // Synchronized horizontal scroll & column resize
    ui.set_grid_scroll_x(200.0);
    assert!((ui.get_grid_scroll_x() - 200.0).abs() < 1e-3);

    let col1_before = ui.get_grid_columns().row_data(1).unwrap().width;
    ui.invoke_column_resized(1, 40.0);
    tick();
    assert!(ui.get_grid_columns().row_data(1).unwrap().width > col1_before);

    // Sort by column 4 (p50_ms)
    ui.invoke_sort_column_clicked(4);
    tick();
    assert_eq!(ui.get_grid_columns().row_data(4).unwrap().sort_direction, 1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ds_02_sql_execution_error_handling_inline_edit_undo_filter_and_clipboard() {
    let (ui, _ctrl, clipboard, dir) = setup_data_studio("sql_edit");

    // Inline cell edit on orders row 0, col 5 (status) -> persisted to SQLite + Undo
    let before_val = ui
        .get_grid_rows()
        .row_data(0)
        .unwrap()
        .cells
        .row_data(5)
        .unwrap()
        .text
        .to_string();
    ui.invoke_cell_edit_committed(0, 5, "Approved".into());
    tick();
    assert_eq!(
        ui.get_grid_rows()
            .row_data(0)
            .unwrap()
            .cells
            .row_data(5)
            .unwrap()
            .text
            .as_str(),
        "Approved"
    );
    assert!(ui.get_can_undo_edit());

    ui.invoke_undo_edit_clicked();
    tick();
    assert_eq!(
        ui.get_grid_rows()
            .row_data(0)
            .unwrap()
            .cells
            .row_data(5)
            .unwrap()
            .text
            .as_str(),
        before_val.as_str()
    );

    // Copy selected row as JSON to mock clipboard
    ui.invoke_row_selected(0);
    ui.invoke_copy_selected_row_clicked();
    assert!(clipboard.get_text().unwrap().contains("\"customer\""));

    // Column filter + histogram update
    ui.set_filter_column_index(4); // amount
    ui.set_filter_op_index(2); // >
    ui.set_filter_value("30000".into());
    ui.invoke_apply_filter_clicked();
    tick();
    let filtered = ui.get_grid_rows().row_count();
    assert!((1..500).contains(&filtered));
    assert!(ui.get_histogram_bars().row_count() > 0);

    // Execute GROUP BY SQL query
    ui.set_sql_text(
        "SELECT category, COUNT(*) AS cnt FROM orders GROUP BY category ORDER BY cnt DESC;".into(),
    );
    ui.invoke_run_sql_clicked();
    tick();
    assert_eq!(ui.get_grid_columns().row_count(), 2);
    assert_eq!(ui.get_grid_rows().row_count(), 4);
    assert!(ui.get_query_error().as_str().is_empty());

    // Invalid SQL shows non-fatal error banner & logs to history
    ui.set_sql_text("SELECT * FROM nonexistent_table_xyz;".into());
    ui.invoke_run_sql_clicked();
    tick();
    assert!(!ui.get_query_error().as_str().is_empty());
    assert!(ui.get_query_history().row_count() >= 3);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ds_03_command_palette_i18n_and_about_slint() {
    let (ui, _ctrl, _cb, dir) = setup_data_studio("i18n_about");

    // Command Palette
    ui.invoke_open_command_palette();
    tick();
    assert!(ui.get_command_palette_open());
    assert!(ui.get_command_results().row_count() >= 6);
    ui.invoke_dismiss_overlays();
    tick();
    assert!(!ui.get_command_palette_open());

    // Runtime i18n JA <-> EN
    assert_eq!(
        ui.get_localized_app_title().as_str(),
        "SlintRust SQLite / CSV / JSON データスタジオ"
    );
    ui.invoke_switch_language("en".into());
    tick();
    assert_eq!(ui.get_localized_app_title().as_str(), "SlintRust Data Studio");
    ui.invoke_switch_language("ja".into());
    tick();
    assert_eq!(
        ui.get_localized_app_title().as_str(),
        "SlintRust SQLite / CSV / JSON データスタジオ"
    );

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
fn ds_04_real_mouse_double_click_edit_column_resize_drag_and_shortcuts() {
    let (ui, _ctrl, _cb, dir) = setup_data_studio("real_pointer");

    // 1. Real mouse double-click on an UNSELECTED row cell opens auto-focused LineEdit & commits on Enter
    let grid = ElementHandle::find_by_element_type_name(&ui, "DynamicDataGrid")
        .next()
        .expect("DynamicDataGrid should exist");
    let gpos = grid.absolute_position();
    // Row 1 (y = header 34 + row0 30 + half row1 15 = 79), Col 1 (x = gutter 56 + col0_w + 30)
    let col0_w = ui.get_grid_columns().row_data(0).unwrap().width;
    let cell_pt = LogicalPosition::new(gpos.x + 56.0 + col0_w + 30.0, gpos.y + 34.0 + 30.0 + 15.0);
    double_click_pos(&ui, cell_pt);
    assert_eq!(ui.get_grid_editing_row(), 1, "double-click must enter edit mode on unselected row");
    assert_eq!(ui.get_grid_editing_col(), 1);

    // LineEdit is auto-focused: Ctrl+A, Backspace, type new value, Enter commits
    send_chord(&ui, Key::Control, "a");
    send_key(&ui, Key::Backspace);
    for ch in "RealEdit".chars() {
        send_key(&ui, ch.to_string());
    }
    send_key(&ui, Key::Return);
    assert_eq!(ui.get_grid_editing_row(), -1, "Enter should close inline editor");
    assert_eq!(
        ui.get_grid_rows()
            .row_data(1)
            .unwrap()
            .cells
            .row_data(1)
            .unwrap()
            .text
            .as_str(),
        "RealEdit"
    );

    // 2. Real mouse drag on column 0 resize handle smoothly increases column 0 width across multiple steps
    let w0_before = ui.get_grid_columns().row_data(0).unwrap().width;
    let handle_pt = LogicalPosition::new(gpos.x + 56.0 + w0_before - 2.0, gpos.y + 17.0);
    drag_line(
        &ui,
        handle_pt,
        LogicalPosition::new(handle_pt.x + 60.0, handle_pt.y),
        6,
    );
    let w0_after = ui.get_grid_columns().row_data(0).unwrap().width;
    assert!(
        w0_after > w0_before + 40.0,
        "column resize drag must survive multi-step move (before={}, after={})",
        w0_before,
        w0_after
    );

    // 3. Startup Ctrl+K opens & toggles CommandPalette; Ctrl+Enter is ignored while palette is open
    ui.invoke_focus_root();
    tick();
    send_chord(&ui, Key::Control, "k");
    assert!(ui.get_command_palette_open());
    let hist_before = ui.get_query_history().row_count();
    send_chord(&ui, Key::Control, &SharedString::from(Key::Return));
    assert_eq!(
        ui.get_query_history().row_count(),
        hist_before,
        "Ctrl+Enter must not run SQL behind open CommandPalette"
    );
    send_chord(&ui, Key::Control, "k");
    assert!(!ui.get_command_palette_open(), "Ctrl+K should toggle CommandPalette closed");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ds_05_wave1_shortcut_overlay_close_guard_and_split_persistence() {
    let (ui, ctrl, _clip, dir) = setup_data_studio("ds05_wave1");

    // 1. StatusBar `?` shortcut button opens ShortcutOverlay, Escape closes it
    let key_btn = i_slint_backend_testing::ElementHandle::find_by_element_id(&ui, "StatusBar::key-ta")
        .next()
        .expect("StatusBar::key-ta should exist");
    let kpos = key_btn.absolute_position();
    let ksz = key_btn.size();
    let kpt = LogicalPosition::new(kpos.x + ksz.width / 2.0, kpos.y + ksz.height / 2.0);
    ui.window().dispatch_event(WindowEvent::PointerMoved { position: kpt });
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position: kpt,
        button: PointerEventButton::Left,
    });
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position: kpt,
        button: PointerEventButton::Left,
    });
    tick();
    assert!(ui.get_shortcut_overlay_open(), "StatusBar `?` must open ShortcutOverlay");
    assert!(ui.get_shortcut_items().row_count() > 0);
    send_key(&ui, Key::Escape);
    assert!(!ui.get_shortcut_overlay_open(), "Escape must close ShortcutOverlay");

    // 2. VerticalSplitHandle drag resizes left pane and persists into settings.toml
    let before_w = ui.get_left_pane_width();
    let handle = i_slint_backend_testing::ElementHandle::find_by_element_id(&ui, "VerticalSplitHandle::ta")
        .next()
        .expect("VerticalSplitHandle::ta should exist");
    let pos = handle.absolute_position();
    let sz = handle.size();
    let start = LogicalPosition::new(pos.x + sz.width / 2.0, pos.y + sz.height / 2.0);
    ui.window().dispatch_event(WindowEvent::PointerMoved { position: start });
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position: start,
        button: PointerEventButton::Left,
    });
    for step in 1..=4 {
        let p = LogicalPosition::new(start.x + (step as f32) * 12.0, start.y);
        ui.window().dispatch_event(WindowEvent::PointerMoved { position: p });
        tick();
    }
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position: LogicalPosition::new(start.x + 48.0, start.y),
        button: PointerEventButton::Left,
    });
    tick();
    assert!(
        ui.get_left_pane_width() > before_w + 20.0,
        "left pane should widen on VerticalSplitHandle drag (before={}, after={})",
        before_w,
        ui.get_left_pane_width()
    );
    let (loaded, _) = app_core::settings::load_settings(&dir.join("data-studio.toml"));
    assert!(loaded.pane_width_or("left", 236.0, 160.0, 460.0) > before_w + 20.0);

    // 3. Unsaved edit triggers ConfirmDialog via request_close()
    assert!(!ctrl.has_unsaved_changes());
    ui.invoke_cell_edit_committed(0, 1, "EditedValue".into());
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

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ds_06_wave2a_grid_keyboard_nav_cell_inspector_sql_tabs_and_paging() {
    let (ui, _ctrl, clip, dir) = setup_data_studio("ds06_wave2a");

    // 1. Grid keyboard navigation (Arrows / Tab / End / Home / Ctrl+C)
    ui.invoke_cell_selected(0, 1);
    ui.invoke_focus_grid();
    tick();
    assert_eq!((ui.get_selected_row(), ui.get_selected_col()), (0, 1));
    send_key(&ui, Key::RightArrow);
    assert_eq!((ui.get_selected_row(), ui.get_selected_col()), (0, 2));
    send_key(&ui, Key::DownArrow);
    assert_eq!((ui.get_selected_row(), ui.get_selected_col()), (1, 2));
    send_key(&ui, Key::End);
    assert_eq!(
        ui.get_selected_col(),
        ui.get_grid_columns().row_count() as i32 - 1
    );
    send_key(&ui, Key::Home);
    assert_eq!(ui.get_selected_col(), 0);
    send_chord(&ui, Key::Control, "c");
    assert!(
        clip.get_text().map(|t| !t.is_empty()).unwrap_or(false),
        "Ctrl+C in grid must copy active cell value"
    );

    // 2. Cell Inspector Apply & Set NULL
    ui.invoke_cell_selected(0, 1);
    tick();
    assert!(ui.get_inspector_can_edit());
    ui.set_inspector_text("Wave2a顧客".into());
    ui.invoke_inspector_apply_clicked();
    tick();
    let updated_cell = ui
        .get_grid_rows()
        .row_data(0)
        .unwrap()
        .cells
        .row_data(1)
        .unwrap();
    assert_eq!(updated_cell.text.as_str(), "Wave2a顧客");

    // Set NULL on nullable column in telemetry_metrics (frame_ms)
    ui.invoke_schema_table_selected("telemetry_metrics".into());
    tick();
    assert!(ui.get_paging_enabled());
    assert_eq!(ui.get_page_index(), 0);
    assert_eq!(ui.get_page_count(), 2, "telemetry_metrics has 1,000 rows -> 2 pages of 500");
    ui.invoke_next_page_clicked();
    tick();
    assert_eq!(ui.get_page_index(), 1);
    ui.invoke_prev_page_clicked();
    tick();
    assert_eq!(ui.get_page_index(), 0);

    ui.invoke_cell_selected(0, 4); // frame_ms (nullable)
    tick();
    ui.invoke_inspector_set_null_clicked();
    tick();
    assert!(ui.get_inspector_is_null());

    // 3. Multi-SQL tabs & dirty SQL tab protection when clicking schema tables
    assert_eq!(ui.get_sql_tabs().row_count(), 1);
    ui.invoke_new_sql_tab_clicked();
    tick();
    assert_eq!(ui.get_sql_tabs().row_count(), 2);
    let custom_sql = "SELECT COUNT(*) AS total FROM orders;";
    ui.set_sql_text(custom_sql.into());
    ui.invoke_sql_text_edited(custom_sql.into());
    tick();
    ui.invoke_schema_table_selected("customers".into());
    tick();
    assert_eq!(
        ui.get_sql_text().as_str(),
        custom_sql,
        "Clicking a table in Schema Explorer must NOT overwrite a user-edited SQL tab"
    );
    ui.invoke_sql_tab_closed(1);
    tick();
    assert_eq!(ui.get_sql_tabs().row_count(), 1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ds_07_wave3a_row_crud_type_inference_multifilter_schema_tree_and_history() {
    let (ui, _ctrl, clip, dir) = setup_data_studio("ds07");

    // 1. Expandable Schema Tree & identifier insertion
    assert_eq!(ui.get_schema_tree_rows().row_count(), 4);
    ui.invoke_schema_tree_toggled("orders".into());
    tick();
    assert_eq!(
        ui.get_schema_tree_rows().row_count(),
        10,
        "expanding orders adds its 6 columns"
    );
    ui.invoke_schema_identifier_inserted("amount".into());
    tick();
    assert!(ui.get_sql_text().as_str().ends_with("amount"));

    // 2. Row INSERT & DELETE with Undo
    let rows_before = ui.get_grid_rows().row_count();
    ui.invoke_insert_row_clicked();
    tick();
    assert_eq!(ui.get_grid_rows().row_count(), rows_before + 1);
    assert!(ui.get_can_undo_edit());

    // Copy newly inserted row as TSV via ContextMenu callback
    ui.invoke_copy_row_requested(rows_before as i32);
    tick();
    assert!(clip.get_text().unwrap().contains('\t'));

    // Undo insert removes the row
    ui.invoke_undo_edit_clicked();
    tick();
    assert_eq!(ui.get_grid_rows().row_count(), rows_before);

    // Delete row 0 & Undo restores it
    ui.invoke_delete_row_clicked(0);
    tick();
    assert_eq!(ui.get_grid_rows().row_count(), rows_before - 1);
    ui.invoke_undo_edit_clicked();
    tick();
    assert_eq!(ui.get_grid_rows().row_count(), rows_before);

    // 3. Multi-column AND filter + independent histogram + median
    ui.set_stats_column_index(4); // amount
    ui.invoke_stats_column_changed(4);
    tick();
    assert!(
        ui.get_stats_summary().as_str().contains("med "),
        "histogram summary must include median: {}",
        ui.get_stats_summary()
    );

    // Filter #1: amount >= 20000 (op index 6)
    ui.set_filter_column_index(4);
    ui.set_filter_op_index(6);
    ui.set_filter_value("20000".into());
    ui.invoke_apply_filter_clicked();
    tick();
    let after_f1 = ui.get_grid_rows().row_count();
    assert!(after_f1 > 0 && after_f1 < rows_before);
    assert_eq!(ui.get_active_filters().row_count(), 1);

    // Filter #2 (AND): status != Shipped (op index 5)
    ui.set_filter_column_index(5);
    ui.set_filter_op_index(5);
    ui.set_filter_value("Shipped".into());
    ui.invoke_apply_filter_clicked();
    tick();
    let after_f2 = ui.get_grid_rows().row_count();
    assert!(after_f2 <= after_f1);
    assert_eq!(ui.get_active_filters().row_count(), 2);
    // Independent stats column stays at 4 (amount)
    assert_eq!(ui.get_stats_column_index(), 4);

    // Remove filter #2
    ui.invoke_remove_filter_clicked(1);
    tick();
    assert_eq!(ui.get_active_filters().row_count(), 1);
    assert_eq!(ui.get_grid_rows().row_count(), after_f1);
    ui.invoke_clear_filter_clicked();
    tick();
    assert_eq!(ui.get_grid_rows().row_count(), rows_before);

    // 4. Query history load-only vs run separation & persistence
    let hist_before = ui.get_query_history().row_count();
    ui.invoke_history_item_clicked("SELECT 42 AS answer;".into());
    tick();
    assert_eq!(ui.get_sql_text().as_str(), "SELECT 42 AS answer;");
    assert_eq!(
        ui.get_query_history().row_count(),
        hist_before,
        "clicking history item must load SQL without executing"
    );
    ui.invoke_history_run_clicked("SELECT 42 AS answer;".into());
    tick();
    assert_eq!(ui.get_query_history().row_count(), hist_before + 1);
    assert_eq!(ui.get_grid_rows().row_count(), 1);
    assert!(dir.join("query-history.json").exists());

    let _ = std::fs::remove_dir_all(&dir);
}
