use std::cell::Cell;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementQuery};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, Global, LogicalPosition, Model, PhysicalSize, SharedString};

use crate::{ShowcaseWindow, UiI18n};
use crate::controller::ShowcaseController;
use crate::pro_controller::ProController;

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

fn setup_showcase(width: u32, height: u32) -> (ShowcaseWindow, ShowcaseController, ProController) {
    ensure_test_platform();
    let ui = ShowcaseWindow::new().expect("create ShowcaseWindow");
    let controller = ShowcaseController::attach(&ui);
    let pro = ProController::attach(&ui);
    ui.show().expect("show ShowcaseWindow");
    ui.window().set_size(PhysicalSize::new(width, height));
    tick();
    ui.invoke_focus_root();
    tick();
    (ui, controller, pro)
}

fn center_of(elem: &ElementHandle) -> LogicalPosition {
    let pos = elem.absolute_position();
    let sz = elem.size();
    LogicalPosition::new(pos.x + sz.width / 2.0, pos.y + sz.height / 2.0)
}

fn click_elem(elem: &ElementHandle) {
    elem.mock_single_click(PointerEventButton::Left);
    tick();
}

fn click_pos(ui: &ShowcaseWindow, pos: LogicalPosition) {
    let win = ui.window();
    win.dispatch_event(WindowEvent::PointerMoved { position: pos });
    win.dispatch_event(WindowEvent::PointerPressed {
        position: pos,
        button: PointerEventButton::Left,
    });
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(30));
    win.dispatch_event(WindowEvent::PointerReleased {
        position: pos,
        button: PointerEventButton::Left,
    });
    tick();
}

fn double_click_elem(ui: &ShowcaseWindow, elem: &ElementHandle) {
    let pos = center_of(elem);
    let win = ui.window();
    win.dispatch_event(WindowEvent::PointerMoved { position: pos });
    win.dispatch_event(WindowEvent::PointerPressed {
        position: pos,
        button: PointerEventButton::Left,
    });
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(20));
    win.dispatch_event(WindowEvent::PointerReleased {
        position: pos,
        button: PointerEventButton::Left,
    });
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(30));
    win.dispatch_event(WindowEvent::PointerPressed {
        position: pos,
        button: PointerEventButton::Left,
    });
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(20));
    win.dispatch_event(WindowEvent::PointerReleased {
        position: pos,
        button: PointerEventButton::Left,
    });
    tick();
}

fn drag_elem_by(elem: &ElementHandle, dx: f32, dy: f32) {
    let c = center_of(elem);
    elem.mock_drag(LogicalPosition::new(c.x + dx, c.y + dy), PointerEventButton::Left);
    tick();
}

fn drag_elem_to(from: &ElementHandle, to: &ElementHandle) {
    let target = center_of(to);
    from.mock_drag(target, PointerEventButton::Left);
    tick();
}

fn send_key(ui: &ShowcaseWindow, text: impl Into<SharedString>) {
    let t = text.into();
    ui.window().dispatch_event(WindowEvent::KeyPressed { text: t.clone() });
    ui.window().dispatch_event(WindowEvent::KeyReleased { text: t });
    tick();
}

fn send_chord(ui: &ShowcaseWindow, modifier: Key, key: &str) {
    let win = ui.window();
    let mod_text: SharedString = modifier.into();
    let key_text: SharedString = key.into();
    win.dispatch_event(WindowEvent::KeyPressed {
        text: mod_text.clone(),
    });
    win.dispatch_event(WindowEvent::KeyPressed {
        text: key_text.clone(),
    });
    win.dispatch_event(WindowEvent::KeyReleased { text: key_text });
    win.dispatch_event(WindowEvent::KeyReleased { text: mod_text });
    tick();
}

fn type_text(ui: &ShowcaseWindow, text: &str) {
    let win = ui.window();
    for ch in text.chars() {
        let s: SharedString = ch.into();
        win.dispatch_event(WindowEvent::KeyPressed { text: s.clone() });
        win.dispatch_event(WindowEvent::KeyReleased { text: s });
    }
    tick();
}

fn clear_and_type(ui: &ShowcaseWindow, text: &str) {
    send_chord(ui, Key::Control, "a");
    send_key(ui, Key::Backspace);
    type_text(ui, text);
}

fn find_by_id(ui: &ShowcaseWindow, id: &str) -> Vec<ElementHandle> {
    ElementHandle::find_by_element_id(ui, id).collect()
}

fn find_first_by_id(ui: &ShowcaseWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(ui, id)
        .next()
        .unwrap_or_else(|| panic!("element id `{id}` not found"))
}

fn find_button(ui: &ShowcaseWindow, label_contains: &str) -> ElementHandle {
    let want = label_contains.to_string();
    ElementQuery::from_root(ui)
        .match_accessible_role(AccessibleRole::Button)
        .match_predicate(move |e| {
            e.accessible_label()
                .is_some_and(|l| l.as_str().contains(&want))
        })
        .find_first()
        .unwrap_or_else(|| panic!("button containing `{label_contains}` not found"))
}

fn find_tab(ui: &ShowcaseWindow, label_contains: &str) -> ElementHandle {
    let want = label_contains.to_string();
    ElementQuery::from_root(ui)
        .match_accessible_role(AccessibleRole::Tab)
        .match_predicate(move |e| {
            e.accessible_label()
                .is_some_and(|l| l.as_str().contains(&want))
        })
        .find_first()
        .unwrap_or_else(|| panic!("tab containing `{label_contains}` not found"))
}

fn find_line_edit_by_placeholder(ui: &ShowcaseWindow, placeholder_contains: &str) -> ElementHandle {
    let want = placeholder_contains.to_string();
    ElementQuery::from_root(ui)
        .match_inherits("LineEdit")
        .match_predicate(move |e| {
            e.accessible_placeholder_text()
                .is_some_and(|p| p.as_str().contains(&want))
        })
        .find_first()
        .or_else(|| {
            let want2 = placeholder_contains.to_string();
            ElementQuery::from_root(ui)
                .match_accessible_role(AccessibleRole::TextInput)
                .match_predicate(move |e| {
                    e.accessible_placeholder_text()
                        .is_some_and(|p| p.as_str().contains(&want2))
                })
                .find_first()
        })
        .unwrap_or_else(|| panic!("LineEdit with placeholder containing `{placeholder_contains}` not found"))
}

#[test]
fn ui_01_workspace_shell_tabs_split_theme_and_responsive() {
    let (ui, _controller, _pro) = setup_showcase(1280, 800);

    // 1. ActivityBar click switches active activity & section; clicking active toggles sidebar
    let act_items = find_by_id(&ui, "ActivityBar::ta");
    assert!(act_items.len() >= 3, "expected ActivityBar items");
    click_elem(&act_items[1]);
    assert_eq!(ui.get_active_activity_index(), 1);
    assert_eq!(ui.get_active_section_id().as_str(), "data");
    // Clicking already-active activity item toggles sidebar visibility
    click_elem(&act_items[1]);
    assert!(!ui.get_sidebar_open(), "clicking active ActivityBar item should toggle sidebar off");
    click_elem(&act_items[1]);
    assert!(ui.get_sidebar_open(), "clicking active ActivityBar item again should toggle sidebar on");
    // Switch back to workspace activity (0)
    click_elem(&act_items[0]);
    assert_eq!(ui.get_active_activity_index(), 0);
    assert_eq!(ui.get_active_section_id().as_str(), "workspace");

    // 2. NavigationRail collapse toggle & section selection
    assert!(!ui.get_nav_collapsed());
    click_elem(&find_first_by_id(&ui, "NavigationRail::collapse-ta"));
    assert!(ui.get_nav_collapsed(), "nav should collapse on click");
    click_elem(&find_first_by_id(&ui, "NavigationRail::collapse-ta"));
    assert!(!ui.get_nav_collapsed(), "nav should expand back");

    // Click About section in NavigationRail
    let about_btn = find_button(&ui, "About");
    click_elem(&about_btn);
    assert_eq!(ui.get_active_section_id().as_str(), "about");
    assert_eq!(ui.get_active_tab_category().as_str(), "about");
    // Verify AboutSlint widget is rendered in About section
    assert!(
        ElementHandle::find_by_element_type_name(&ui, "AboutSlint")
            .next()
            .is_some(),
        "AboutSlint widget should be present in About section"
    );

    // 3. MultiTabBar: new tab (+), select tab, close unpinned tab
    let tabs_before = ui.get_tabs().row_count();
    click_elem(&find_first_by_id(&ui, "MultiTabBar::add-ta"));
    assert_eq!(ui.get_tabs().row_count(), tabs_before + 1);

    let tab_tas = find_by_id(&ui, "MultiTabBar::tab-ta");
    assert!(tab_tas.len() >= 2);
    click_elem(&tab_tas[0]);
    assert_eq!(ui.get_active_tab_index(), 0);

    // Close an unpinned tab via close-ta
    let close_tas = find_by_id(&ui, "MultiTabBar::close-ta");
    assert!(!close_tas.is_empty(), "expected at least one closable tab");
    let tabs_before_close = ui.get_tabs().row_count();
    click_elem(&close_tas[close_tas.len() - 1]);
    assert_eq!(ui.get_tabs().row_count(), tabs_before_close - 1);

    // 4. BreadcrumbBar segment click
    let logs_before = ui.get_log_entries().row_count();
    let seg_tas = find_by_id(&ui, "BreadcrumbBar::seg-ta");
    assert!(!seg_tas.is_empty());
    click_elem(&seg_tas[0]);
    assert!(
        ui.get_log_entries().row_count() >= logs_before,
        "breadcrumb click should log or navigate"
    );

    // 5. SplitHandles: sidebar, inspector, bottom panel
    let v_handles = find_by_id(&ui, "VerticalSplitHandle::ta");
    assert_eq!(v_handles.len(), 2, "expected sidebar + inspector VerticalSplitHandles");
    let sb_before = ui.get_sidebar_width();
    drag_elem_by(&v_handles[0], 40.0, 0.0);
    assert!(
        ui.get_sidebar_width() > sb_before,
        "sidebar width should increase after dragging right ({} vs {})",
        ui.get_sidebar_width(),
        sb_before
    );

    let insp_before = ui.get_inspector_width();
    let v_handles2 = find_by_id(&ui, "VerticalSplitHandle::ta");
    drag_elem_by(&v_handles2[1], -40.0, 0.0);
    assert!(
        ui.get_inspector_width() > insp_before,
        "inspector width should increase after dragging left ({} vs {})",
        ui.get_inspector_width(),
        insp_before
    );

    let h_handle = find_first_by_id(&ui, "HorizontalSplitHandle::ta");
    let bp_before = ui.get_bottom_panel_height();
    drag_elem_by(&h_handle, 0.0, -35.0);
    assert!(
        ui.get_bottom_panel_height() > bp_before,
        "bottom panel height should increase after dragging up ({} vs {})",
        ui.get_bottom_panel_height(),
        bp_before
    );

    // 6. Inspector Theme buttons & Switches
    click_elem(&find_button(&ui, "Dark"));
    assert_eq!(ui.get_theme_label().as_str(), "Dark");
    click_elem(&find_button(&ui, "Light"));
    assert_eq!(ui.get_theme_label().as_str(), "Light");
    click_elem(&find_button(&ui, "Auto"));
    assert_eq!(ui.get_theme_label().as_str(), "System");
    click_elem(&find_button(&ui, "Light"));

    let switches: Vec<_> = ElementHandle::find_by_element_type_name(&ui, "Switch").collect();
    assert!(switches.len() >= 3, "expected 3 panel switches in Inspector");
    let sb_open = ui.get_sidebar_open();
    click_elem(&switches[0]);
    assert_ne!(ui.get_sidebar_open(), sb_open, "sidebar switch should toggle");
    click_elem(&switches[0]);
    assert_eq!(ui.get_sidebar_open(), sb_open);

    // 7. Bottom Log Panel clear & close
    click_elem(&find_first_by_id(&ui, "ShowcaseWindow::clear-ta"));
    assert_eq!(ui.get_log_entries().row_count(), 1);
    assert!(
        ui.get_log_entries()
            .row_data(0)
            .unwrap()
            .as_str()
            .contains("cleared")
    );
    click_elem(&find_first_by_id(&ui, "ShowcaseWindow::hide-bp-ta"));
    assert!(!ui.get_bottom_panel_open());

    // 8. StatusBar interactive triggers
    let sync_before = ui.get_sync_state();
    click_elem(&find_first_by_id(&ui, "StatusBar::sync-ta"));
    assert_ne!(ui.get_sync_state(), sync_before);

    click_elem(&find_first_by_id(&ui, "StatusBar::theme-ta"));
    assert_ne!(ui.get_theme_label().as_str(), "Light");

    click_elem(&find_first_by_id(&ui, "StatusBar::notif-ta"));
    assert!(ui.get_notification_drawer_open());
    click_elem(&find_first_by_id(&ui, "Drawer::close-ta"));
    assert!(!ui.get_notification_drawer_open());

    click_elem(&find_first_by_id(&ui, "StatusBar::cmd-ta"));
    assert!(ui.get_command_palette_open());
    send_key(&ui, Key::Escape);
    assert!(!ui.get_command_palette_open());

    click_elem(&find_first_by_id(&ui, "StatusBar::key-ta"));
    assert!(ui.get_shortcut_overlay_open());
    send_key(&ui, Key::Escape);
    assert!(!ui.get_shortcut_overlay_open());

    // 9. Responsive width adaptation: Compact (820) auto-hides inspector, Wide (1280) restores it
    ui.window().set_size(PhysicalSize::new(820, 680));
    tick();
    assert!(
        ElementHandle::find_by_accessible_label(&ui, "INSPECTOR")
            .next()
            .is_none(),
        "Inspector should auto-hide at Compact width 820px"
    );
    ui.window().set_size(PhysicalSize::new(1280, 800));
    tick();
    assert!(
        find_by_id(&ui, "VerticalSplitHandle::ta").len() == 2,
        "Inspector should be visible again at Wide width 1280px"
    );
}

#[test]
fn ui_02_keyboard_shortcuts_command_palette_and_shortcut_overlay() {
    let (ui, _controller, _pro) = setup_showcase(1280, 800);

    // 1. Global KeyBindings on root-scope
    let sb = ui.get_sidebar_open();
    send_chord(&ui, Key::Control, "b");
    assert_ne!(ui.get_sidebar_open(), sb, "Ctrl+B should toggle sidebar");
    send_chord(&ui, Key::Control, "b");
    assert_eq!(ui.get_sidebar_open(), sb);

    let bp = ui.get_bottom_panel_open();
    send_chord(&ui, Key::Control, "j");
    assert_ne!(ui.get_bottom_panel_open(), bp, "Ctrl+J should toggle bottom panel");

    let tabs_before = ui.get_tabs().row_count();
    send_chord(&ui, Key::Control, "t");
    assert_eq!(ui.get_tabs().row_count(), tabs_before + 1, "Ctrl+T should open new tab");
    send_chord(&ui, Key::Control, "w");
    assert_eq!(ui.get_tabs().row_count(), tabs_before, "Ctrl+W should close active unpinned tab");

    // 2. Ctrl+K opens CommandPalette, typing filters, arrows navigate, Return executes
    send_chord(&ui, Key::Control, "k");
    assert!(ui.get_command_palette_open(), "Ctrl+K should open CommandPalette");
    let total_cmds = ui.get_command_results().row_count();
    assert!(total_cmds > 5);

    type_text(&ui, "テーマ");
    let filtered_cmds = ui.get_command_results().row_count();
    assert!(
        filtered_cmds > 0 && filtered_cmds < total_cmds,
        "Japanese query should filter commands (got {filtered_cmds} / {total_cmds})"
    );

    if filtered_cmds >= 2 {
        assert_eq!(ui.get_command_selected_index(), 0);
        send_key(&ui, Key::DownArrow);
        assert_eq!(ui.get_command_selected_index(), 1);
        send_key(&ui, Key::UpArrow);
        assert_eq!(ui.get_command_selected_index(), 0);
    }

    let exec_before = ui.get_command_exec_count();
    send_key(&ui, Key::Return);
    assert_eq!(ui.get_command_exec_count(), exec_before + 1);
    assert!(!ui.get_command_palette_open(), "CommandPalette should close after Return");

    // 3. Backdrop click dismisses CommandPalette
    send_chord(&ui, Key::Control, "k");
    assert!(ui.get_command_palette_open());
    click_pos(&ui, LogicalPosition::new(15.0, 15.0));
    assert!(!ui.get_command_palette_open(), "backdrop click should dismiss CommandPalette");

    // 4. Escape dismisses CommandPalette
    send_chord(&ui, Key::Control, "k");
    assert!(ui.get_command_palette_open());
    send_key(&ui, Key::Escape);
    assert!(!ui.get_command_palette_open(), "Escape should dismiss CommandPalette");

    // 5. `?` opens ShortcutOverlay, Escape closes it
    ui.invoke_focus_root();
    tick();
    send_key(&ui, "?");
    assert!(ui.get_shortcut_overlay_open(), "`?` should open ShortcutOverlay");
    assert!(ui.get_shortcut_items().row_count() > 0);
    send_key(&ui, Key::Escape);
    assert!(!ui.get_shortcut_overlay_open(), "Escape should close ShortcutOverlay");
}

#[test]
fn ui_03_data_view_tree_facet_filter_and_10k_datagrid() {
    let (ui, _controller, _pro) = setup_showcase(1280, 840);
    // Close inspector & bottom panel for comfortable DataView space
    click_elem(&find_first_by_id(&ui, "ShowcaseWindow::hide-bp-ta"));
    let nav_data = find_button(&ui, "Tree & DataGrid");
    click_elem(&nav_data);
    assert_eq!(ui.get_active_tab_category().as_str(), "data");

    // 1. TreeView: collapse-all, expand-all, chevron toggle, filter, 10k bench mode, keyboard nav
    click_elem(&find_first_by_id(&ui, "TreeView::exp-ta"));
    let expanded_count = ui.get_tree_rows().row_count();
    click_elem(&find_first_by_id(&ui, "TreeView::col-ta"));
    let collapsed_count = ui.get_tree_rows().row_count();
    assert!(
        expanded_count > collapsed_count,
        "expand-all ({expanded_count}) should show more rows than collapse-all ({collapsed_count})"
    );

    // Click first chevron to collapse root folder (4 -> 1), then click again to re-expand (1 -> 4)
    let chevrons = find_by_id(&ui, "TreeView::chevron-ta");
    assert!(!chevrons.is_empty());
    click_elem(&chevrons[0]);
    let after_collapse_root = ui.get_tree_rows().row_count();
    assert!(
        after_collapse_root < collapsed_count,
        "clicking expanded root chevron should collapse it ({after_collapse_root} vs {collapsed_count})"
    );
    let chevrons2 = find_by_id(&ui, "TreeView::chevron-ta");
    click_elem(&chevrons2[0]);
    assert_eq!(
        ui.get_tree_rows().row_count(),
        collapsed_count,
        "clicking collapsed root chevron should re-expand it"
    );

    // Filter TreeView via LineEdit
    let tree_filter = find_line_edit_by_placeholder(&ui, "ツリーを絞り込み");
    click_elem(&tree_filter);
    type_text(&ui, "ui-kit");
    let filtered_tree = ui.get_tree_rows().row_count();
    assert!(filtered_tree > 0 && filtered_tree <= expanded_count);
    clear_and_type(&ui, "");

    // Toggle 10k benchmark mode
    assert!(!ui.get_tree_benchmark_mode());
    click_elem(&find_first_by_id(&ui, "TreeView::bench-ta"));
    assert!(ui.get_tree_benchmark_mode());
    assert!(
        ui.get_tree_count_label().as_str().contains("10000")
            || ui.get_tree_count_label().as_str().contains("10,000"),
        "expected 10k count label, got {}",
        ui.get_tree_count_label()
    );
    click_elem(&find_first_by_id(&ui, "TreeView::bench-ta"));
    assert!(!ui.get_tree_benchmark_mode());

    // Keyboard navigation in TreeView
    let tree_rows = find_by_id(&ui, "TreeView::row-ta");
    assert!(!tree_rows.is_empty());
    click_elem(&tree_rows[0]);
    send_key(&ui, Key::DownArrow);
    send_key(&ui, Key::UpArrow);
    send_key(&ui, Key::LeftArrow);
    send_key(&ui, Key::RightArrow);

    // 2. FacetFilterBar: status + priority chips, remove chip, search query, clear all
    assert_eq!(ui.get_grid_rows().row_count(), 10_000);
    let facet_btns = find_by_id(&ui, "QuickFacetBtn::ta");
    assert!(facet_btns.len() >= 4, "expected 4 QuickFacetBtn items");
    click_elem(&facet_btns[0]); // Open
    assert_eq!(ui.get_grid_active_status().as_str(), "Open");
    click_elem(&facet_btns[3]); // High priority
    assert_eq!(ui.get_grid_active_priority().as_str(), "High");
    assert_eq!(ui.get_grid_filter_chips().row_count(), 2);
    let filtered_grid = ui.get_grid_rows().row_count();
    assert!(filtered_grid > 0 && filtered_grid < 10_000);

    // Remove one chip via rm-ta
    let rm_chips = find_by_id(&ui, "FacetFilterBar::rm-ta");
    assert_eq!(rm_chips.len(), 2);
    click_elem(&rm_chips[0]);
    assert_eq!(ui.get_grid_filter_chips().row_count(), 1);

    // Search query in FacetFilterBar
    let grid_search = find_line_edit_by_placeholder(&ui, "10,000 行を全文検索");
    click_elem(&grid_search);
    type_text(&ui, "Skia");
    let search_count = ui.get_grid_rows().row_count();
    assert!(search_count < 10_000);

    // Clear all filters
    click_elem(&find_first_by_id(&ui, "FacetFilterBar::clr-ta"));
    assert_eq!(ui.get_grid_rows().row_count(), 10_000);
    assert_eq!(ui.get_grid_filter_chips().row_count(), 0);

    // 3. DataGrid: column sort, column resize, row select, select-all, double-click inline edit
    let sort_headers = find_by_id(&ui, "HeaderCell::sort-ta");
    assert!(sort_headers.len() >= 6);
    click_elem(&sort_headers[5]); // Latency column
    assert_eq!(ui.get_grid_sort_column(), 5);
    assert_eq!(ui.get_grid_sort_direction(), 1);
    click_elem(&sort_headers[5]);
    assert_eq!(ui.get_grid_sort_direction(), 2);

    // Column resize handle drag
    let res_handles = find_by_id(&ui, "HeaderCell::res-ta");
    assert!(!res_handles.is_empty());
    let col0_before = ui.get_col0_width();
    drag_elem_by(&res_handles[0], 24.0, 0.0);
    assert!(
        ui.get_col0_width() > col0_before,
        "col0 width should increase after resize drag ({} vs {})",
        ui.get_col0_width(),
        col0_before
    );

    // Row click selection
    let grid_row_tas = find_by_id(&ui, "DataGrid::row-ta");
    assert!(!grid_row_tas.is_empty());
    click_elem(&grid_row_tas[0]);
    assert_eq!(ui.get_grid_selected_count(), 1);

    // Wait beyond click_interval so the following double-click is a fresh gesture (not triple-click)
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(600));

    // Double-click row 0 to start inline edit, edit text, commit with Return
    let first_row_before = ui.get_grid_rows().row_data(0).unwrap();
    double_click_elem(&ui, &grid_row_tas[0]);
    assert_eq!(
        ui.get_grid_editing_row_id(),
        first_row_before.id,
        "double-click should enter inline edit mode"
    );

    // Find the inline edit LineEdit inside DataGrid
    let grid_elem = ElementHandle::find_by_element_type_name(&ui, "DataGrid")
        .next()
        .expect("DataGrid element");
    let inline_le = grid_elem
        .query_descendants()
        .match_inherits("LineEdit")
        .find_first()
        .expect("DataGrid inline LineEdit should appear when editing");
    click_elem(&inline_le);
    clear_and_type(&ui, "Updated Task Name");
    send_key(&ui, Key::Return);
    assert_eq!(ui.get_grid_editing_row_id(), -1, "Return should commit & exit inline edit");
    let first_row_after = ui.get_grid_rows().row_data(0).unwrap();
    assert_eq!(first_row_after.name.as_str(), "Updated Task Name");
    assert!(first_row_after.dirty, "edited row should be marked dirty");
}

#[test]
fn ui_04_inputs_view_all_controls() {
    // Use tall viewport so all cards inside InputsView ScrollView are visible without scrolling
    let (ui, _controller, _pro) = setup_showcase(1280, 1080);
    click_elem(&find_first_by_id(&ui, "ShowcaseWindow::hide-bp-ta"));
    click_elem(&find_button(&ui, "Advanced Inputs"));
    assert_eq!(ui.get_active_tab_category().as_str(), "inputs");

    // 1. AutoSuggestBox: type query -> dropdown opens -> DownArrow + Return selects
    let suggest_le = find_line_edit_by_placeholder(&ui, "レンダラ・コンポーネントを検索");
    click_elem(&suggest_le);
    type_text(&ui, "Skia");
    assert!(ui.get_suggest_open(), "typing should open AutoSuggest dropdown");
    assert!(ui.get_suggest_items().row_count() > 0);
    send_key(&ui, Key::DownArrow);
    send_key(&ui, Key::Return);
    assert!(!ui.get_suggest_open(), "Return on highlighted suggestion should close dropdown");
    assert!(
        ui.get_suggest_text().as_str().contains("Skia"),
        "expected selected suggestion to contain Skia, got {}",
        ui.get_suggest_text()
    );

    // 2. TagInput: preset click, custom tag Return, chip delete
    let tags_before = ui.get_selected_tags().row_count();
    let presets = find_by_id(&ui, "TagInput::pre-ta");
    assert!(!presets.is_empty());
    click_elem(&presets[0]);
    assert!(
        ui.get_selected_tags().row_count() >= tags_before,
        "preset click should add tag (if not already present)"
    );

    let tag_le = find_line_edit_by_placeholder(&ui, "タグを入力 + Enter");
    let count_before_custom = ui.get_selected_tags().row_count();
    click_elem(&tag_le);
    type_text(&ui, "CustomTag42");
    send_key(&ui, Key::Return);
    assert_eq!(
        ui.get_selected_tags().row_count(),
        count_before_custom + 1,
        "Return in TagInput should add CustomTag42"
    );

    let del_tas = find_by_id(&ui, "TagInput::del-ta");
    assert!(!del_tas.is_empty());
    let count_before_del = ui.get_selected_tags().row_count();
    click_elem(&del_tas[del_tas.len() - 1]);
    assert_eq!(ui.get_selected_tags().row_count(), count_before_del - 1);

    // 3. SegmentedControl: click Compact (0) and Comfortable (2)
    click_elem(&find_tab(&ui, "Compact"));
    assert_eq!(ui.get_density_index(), 0);
    click_elem(&find_tab(&ui, "Comfortable"));
    assert_eq!(ui.get_density_index(), 2);

    // 4. RangeSlider: drag low-ta right, high-ta left
    let low_before = ui.get_latency_low();
    let high_before = ui.get_latency_high();
    drag_elem_by(&find_first_by_id(&ui, "RangeSlider::low-ta"), 40.0, 0.0);
    assert!(
        ui.get_latency_low() > low_before,
        "low thumb drag right should increase latency_low ({} vs {})",
        ui.get_latency_low(),
        low_before
    );
    drag_elem_by(&find_first_by_id(&ui, "RangeSlider::high-ta"), -40.0, 0.0);
    assert!(
        ui.get_latency_high() < high_before,
        "high thumb drag left should decrease latency_high ({} vs {})",
        ui.get_latency_high(),
        high_before
    );
    assert!(ui.get_latency_low() < ui.get_latency_high());

    // 5. InlineEdit: click -> edit & Return commits; click -> edit & Escape cancels
    let inline_view = find_first_by_id(&ui, "InlineEdit::view-ta");
    click_elem(&inline_view);
    let inline_root = ElementHandle::find_by_element_type_name(&ui, "InlineEdit")
        .next()
        .expect("InlineEdit element");
    let inline_le = inline_root
        .query_descendants()
        .match_inherits("LineEdit")
        .find_first()
        .expect("InlineEdit LineEdit should appear after click");
    click_elem(&inline_le);
    clear_and_type(&ui, "Edited Showcase Title");
    send_key(&ui, Key::Return);
    assert_eq!(ui.get_project_title().as_str(), "Edited Showcase Title");

    // Re-enter edit mode and press Escape to cancel
    click_elem(&find_first_by_id(&ui, "InlineEdit::view-ta"));
    let inline_le2 = inline_root
        .query_descendants()
        .match_inherits("LineEdit")
        .find_first()
        .expect("InlineEdit LineEdit should reappear");
    click_elem(&inline_le2);
    type_text(&ui, "ShouldNotSave");
    send_key(&ui, Key::Escape);
    assert_eq!(
        ui.get_project_title().as_str(),
        "Edited Showcase Title",
        "Escape should cancel InlineEdit without changing value"
    );

    // 6. ColorPicker: SV plane click/drag, Hue bar click, Swatch click, Hex LineEdit submit
    let sv_ta = find_first_by_id(&ui, "ColorPicker::sv-ta");
    let sv_pos = sv_ta.absolute_position();
    let sv_sz = sv_ta.size();
    click_pos(
        &ui,
        LogicalPosition::new(sv_pos.x + sv_sz.width * 0.25, sv_pos.y + sv_sz.height * 0.30),
    );
    assert!((ui.get_sat_ratio() - 0.25).abs() < 0.08);
    assert!((ui.get_val_ratio() - 0.70).abs() < 0.08);

    let hue_ta = find_first_by_id(&ui, "ColorPicker::hue-ta");
    let hue_pos = hue_ta.absolute_position();
    let hue_sz = hue_ta.size();
    click_pos(
        &ui,
        LogicalPosition::new(hue_pos.x + hue_sz.width * 0.33, hue_pos.y + hue_sz.height * 0.5),
    );
    assert!((ui.get_hue_ratio() - 0.33).abs() < 0.08);

    // Submit Hex directly via ColorPicker's LineEdit
    let cp_root = ElementHandle::find_by_element_type_name(&ui, "ColorPicker")
        .next()
        .expect("ColorPicker element");
    let hex_le = cp_root
        .query_descendants()
        .match_inherits("LineEdit")
        .find_first()
        .expect("ColorPicker Hex LineEdit");
    click_elem(&hex_le);
    clear_and_type(&ui, "#10B981");
    send_key(&ui, Key::Return);
    assert_eq!(ui.get_picked_hex().as_str(), "#10B981");
}

#[test]
fn ui_05_overlays_toasts_drawer_popover_accordion_skeleton() {
    let (ui, _controller, pro) = setup_showcase(1280, 1000);
    click_elem(&find_first_by_id(&ui, "ShowcaseWindow::hide-bp-ta"));
    pro.clear_active_toasts(&ui);
    tick();

    click_elem(&find_button(&ui, "Overlays & States"));
    assert_eq!(ui.get_active_tab_category().as_str(), "overlays");

    // 1. InfoBar: action button opens Notification Drawer, close button hides an InfoBar
    let infobars: Vec<_> = ElementHandle::find_by_element_type_name(&ui, "InfoBar").collect();
    assert_eq!(infobars.len(), 4, "expected 4 InfoBars in OverlaysView");
    let infobar_cls = find_by_id(&ui, "InfoBar::cls-ta");
    let cls_before = infobar_cls.len();
    assert_eq!(cls_before, 3, "expected all 3 closable InfoBars to be visible within viewport");
    click_elem(&find_first_by_id(&ui, "InfoBar::act-ta"));
    assert!(ui.get_notification_drawer_open(), "InfoBar action should open Notification Drawer");

    // 2. Notification Center Drawer: clear history + close
    click_elem(&find_button(&ui, "履歴をクリア"));
    assert_eq!(ui.get_notification_history().row_count(), 0);
    click_elem(&find_first_by_id(&ui, "Drawer::close-ta"));
    assert!(!ui.get_notification_drawer_open());

    // Close a closable InfoBar via cls-ta and verify it collapses
    let infobar_cls2 = find_by_id(&ui, "InfoBar::cls-ta");
    click_elem(&infobar_cls2[infobar_cls2.len() - 1]);
    assert_eq!(
        find_by_id(&ui, "InfoBar::cls-ta").len(),
        cls_before - 1,
        "closing an InfoBar should remove its close button from visible tree"
    );

    // 3. ToastOverlay + Optimistic Undo + Dismiss
    click_elem(&find_button(&ui, "Success Toast"));
    assert_eq!(ui.get_active_toasts().row_count(), 1);
    assert_eq!(ui.get_notification_history().row_count(), 1);

    click_elem(&find_button(&ui, "Optimistic Undo Toast"));
    assert_eq!(ui.get_active_toasts().row_count(), 2);
    // Click the Undo action on ToastOverlay -> dismisses Undo toast & pushes confirmation toast
    let toast_act = find_first_by_id(&ui, "ToastOverlay::act-ta");
    click_elem(&toast_act);
    assert!(
        find_by_id(&ui, "ToastOverlay::act-ta").is_empty(),
        "Undo action toast should be dismissed after clicking Undo"
    );
    let newest_toast = ui
        .get_active_toasts()
        .row_data(ui.get_active_toasts().row_count() - 1)
        .unwrap();
    assert!(
        newest_toast.title.as_str().contains("Undo"),
        "expected Undo confirmation toast, got {}",
        newest_toast.title
    );

    // Dismiss all remaining toasts via ×
    while ui.get_active_toasts().row_count() > 0 {
        let before = ui.get_active_toasts().row_count();
        click_elem(&find_first_by_id(&ui, "ToastOverlay::cls-ta"));
        assert_eq!(ui.get_active_toasts().row_count(), before - 1);
    }

    // 4. SyncPill cycles state
    let sync_before = ui.get_sync_state();
    let sync_pill = ElementHandle::find_by_element_type_name(&ui, "SyncPill")
        .next()
        .expect("SyncPill element");
    click_elem(&sync_pill);
    assert_ne!(ui.get_sync_state(), sync_before);

    // 5. AnchoredPopover: open below, dismiss via backdrop, open bottom-edge flip
    click_elem(&find_button(&ui, "Popover（下配置）"));
    assert!(ui.get_demo_popover_open());
    // Dismiss by clicking outside popover card (top-left corner of OverlaysView)
    let popover = ElementHandle::find_by_element_type_name(&ui, "AnchoredPopover")
        .next()
        .expect("AnchoredPopover");
    let pop_pos = popover.absolute_position();
    click_pos(&ui, LogicalPosition::new(pop_pos.x + 10.0, pop_pos.y + 10.0));
    assert!(!ui.get_demo_popover_open(), "backdrop click should dismiss AnchoredPopover");

    click_elem(&find_button(&ui, "Popover（画面下端フリップ）"));
    assert!(ui.get_demo_popover_open());
    // Verify flipped card stays within window height
    let flip_text = ElementQuery::from_root(&ui)
        .match_accessible_label("▲ 上方向フリップ")
        .find_first();
    assert!(
        flip_text.is_some(),
        "bottom-edge Popover should auto-flip upward"
    );
    click_pos(&ui, LogicalPosition::new(pop_pos.x + 10.0, pop_pos.y + 10.0));
    assert!(!ui.get_demo_popover_open());

    // 6. AccordionItem: expand collapsed item & collapse expanded item
    let acc_items: Vec<_> = ElementHandle::find_by_element_type_name(&ui, "AccordionItem").collect();
    assert_eq!(acc_items.len(), 2);
    let h0_before = acc_items[0].size().height;
    let h1_before = acc_items[1].size().height;
    assert!(h0_before > h1_before, "item 0 starts expanded, item 1 collapsed");

    let acc_hdrs = find_by_id(&ui, "AccordionItem::hdr-ta");
    click_elem(&acc_hdrs[1]);
    assert!(
        acc_items[1].size().height > h1_before,
        "clicking collapsed AccordionItem header should expand it"
    );
    click_elem(&acc_hdrs[0]);
    assert!(
        acc_items[0].size().height < h0_before,
        "clicking expanded AccordionItem header should collapse it"
    );

    // 7. SkeletonLoader & EmptyState
    assert!(ui.get_skeleton_loading());
    click_elem(&find_button(&ui, "読込完了"));
    assert!(!ui.get_skeleton_loading());
    // EmptyState action button triggers toast
    let toasts_before = ui.get_active_toasts().row_count();
    click_elem(&find_button(&ui, "新規アイテムを作成"));
    assert_eq!(ui.get_active_toasts().row_count(), toasts_before + 1);
    // Toggle EmptyState OFF
    click_elem(&find_button(&ui, "空状態OFF"));
    assert!(!ui.get_show_empty_state());
}

#[test]
fn ui_06_dnd_reorderable_list_kanban_and_undo_redo() {
    let (ui, _controller, pro) = setup_showcase(1280, 840);
    click_elem(&find_first_by_id(&ui, "ShowcaseWindow::hide-bp-ta"));
    click_elem(&find_first_by_id(&ui, "NavigationRail::collapse-ta"));
    pro.clear_active_toasts(&ui);
    tick();

    click_elem(&find_button(&ui, "DnD & Kanban"));
    assert_eq!(ui.get_active_tab_category().as_str(), "dnd");

    // 1. ReorderableList Drag & Drop via ElementHandle
    let before_ids: Vec<String> = (0..ui.get_reorder_items().row_count())
        .map(|i| ui.get_reorder_items().row_data(i).unwrap().id.to_string())
        .collect();
    assert!(before_ids.len() >= 3);

    let drag_rows = find_by_id(&ui, "ReorderableList::drag-area");
    let drop_rows = find_by_id(&ui, "ReorderableList::drop-area");
    assert_eq!(drag_rows.len(), before_ids.len());
    drag_elem_to(&drag_rows[0], &drop_rows[2]);

    let after_drag_ids: Vec<String> = (0..ui.get_reorder_items().row_count())
        .map(|i| ui.get_reorder_items().row_data(i).unwrap().id.to_string())
        .collect();
    assert_ne!(after_drag_ids, before_ids, "drag-and-drop should reorder list");
    assert_ne!(after_drag_ids[0], before_ids[0]);

    // 2. ReorderableList keyboard-fallback ↓ and ↑ buttons
    let dn_btns = find_by_id(&ui, "ReorderableList::dn-ta");
    let first_before_dn = ui.get_reorder_items().row_data(0).unwrap().id.to_string();
    click_elem(&dn_btns[0]);
    assert_eq!(
        ui.get_reorder_items().row_data(1).unwrap().id.as_str(),
        first_before_dn,
        "↓ button should move row 0 to index 1"
    );

    let up_btns = find_by_id(&ui, "ReorderableList::up-ta");
    click_elem(&up_btns[1]);
    assert_eq!(
        ui.get_reorder_items().row_data(0).unwrap().id.as_str(),
        first_before_dn,
        "↑ button should move row 1 back to index 0"
    );

    // 3. ReorderableList Optimistic Delete + Undo Toast restore
    let count_before_del = ui.get_reorder_items().row_count();
    let del_btns = find_by_id(&ui, "ReorderableList::del-ta");
    click_elem(&del_btns[0]);
    assert_eq!(ui.get_reorder_items().row_count(), count_before_del - 1);
    assert!(ui.get_active_toasts().row_count() >= 1);
    click_elem(&find_first_by_id(&ui, "ToastOverlay::act-ta"));
    assert_eq!(
        ui.get_reorder_items().row_count(),
        count_before_del,
        "Undo toast should restore optimistically deleted row"
    );

    // 4. KanbanBoard Drag & Drop from Backlog (col 0) to In Progress (col 1)
    let backlog_before = ui.get_backlog_cards().row_count();
    let progress_before = ui.get_progress_cards().row_count();
    let lanes = find_by_id(&ui, "KanbanColumnLane::lane-drop");
    assert_eq!(lanes.len(), 3, "expected 3 Kanban lanes");
    let cards = find_by_id(&ui, "KanbanColumnLane::card-drag");
    assert!(!cards.is_empty());
    // First card in DOM order belongs to lane 0 (Backlog)
    drag_elem_to(&cards[0], &lanes[1]);
    assert_eq!(ui.get_backlog_cards().row_count(), backlog_before - 1);
    assert_eq!(ui.get_progress_cards().row_count(), progress_before + 1);
    assert!(ui.get_can_undo(), "Kanban drag should push onto UndoStack");

    // 5. KanbanBoard → button shift + Undo / Redo buttons
    let right_btns = find_by_id(&ui, "KanbanColumnLane::right-ta");
    assert!(!right_btns.is_empty());
    let backlog_mid = ui.get_backlog_cards().row_count();
    click_elem(&right_btns[0]);
    assert_ne!(ui.get_backlog_cards().row_count(), backlog_mid);

    let backlog_before_undo = ui.get_backlog_cards().row_count();
    click_elem(&find_button(&ui, "元に戻す"));
    assert_eq!(ui.get_backlog_cards().row_count(), backlog_before_undo + 1);
    assert!(ui.get_can_redo());

    click_elem(&find_button(&ui, "やり直す"));
    assert_eq!(ui.get_backlog_cards().row_count(), backlog_before_undo);
}

#[test]
fn ui_07_pro_view_log100k_diff_charts_props_and_blur() {
    let (ui, _controller, _pro) = setup_showcase(1280, 960);
    click_elem(&find_first_by_id(&ui, "ShowcaseWindow::hide-bp-ta"));
    click_elem(&find_button(&ui, "Pro & Data Viz"));
    assert_eq!(ui.get_active_tab_category().as_str(), "pro");

    // 1. Sub-tab 0: 100k LogViewer (level pills, search query, +50 append, ALL reset)
    assert_eq!(ui.get_pro_sub_tab(), 0);
    let total_logs = ui.get_pro_log_lines().row_count();
    assert_eq!(total_logs, 100_000);

    let level_pills = find_by_id(&ui, "LevelPill::ta");
    assert_eq!(level_pills.len(), 4); // ALL, INFO, WARN, ERROR
    click_elem(&level_pills[3]); // ERROR
    assert_eq!(ui.get_pro_log_level().as_str(), "ERROR");
    let error_count = ui.get_pro_log_lines().row_count();
    assert!(error_count > 0 && error_count < 100_000);

    let log_search = find_line_edit_by_placeholder(&ui, "100,000 行ログを検索");
    click_elem(&log_search);
    type_text(&ui, "timeout");
    let query_count = ui.get_pro_log_lines().row_count();
    assert!(query_count <= error_count);
    clear_and_type(&ui, "");

    click_elem(&level_pills[0]); // ALL
    assert_eq!(ui.get_pro_log_lines().row_count(), 100_000);

    click_elem(&find_button(&ui, "+50 追記"));
    assert_eq!(ui.get_pro_log_lines().row_count(), 100_050);

    // 2. Sub-tab 1: DiffViewer (Unified / Split toggle)
    click_elem(&find_tab(&ui, "Diff Viewer"));
    assert_eq!(ui.get_pro_sub_tab(), 1);
    assert_eq!(ui.get_pro_diff_mode(), 1);
    click_elem(&find_tab(&ui, "Unified"));
    assert_eq!(ui.get_pro_diff_mode(), 0);
    click_elem(&find_tab(&ui, "Split"));
    assert_eq!(ui.get_pro_diff_mode(), 1);

    // 3. Sub-tab 2: Charts & PropertyGrid (bool, number, enum, text)
    click_elem(&find_tab(&ui, "Charts & Props"));
    assert_eq!(ui.get_pro_sub_tab(), 2);
    assert!(ui.get_pro_chart_bars().row_count() > 0);
    let prop_grid = ElementHandle::find_by_element_type_name(&ui, "PropertyGrid")
        .next()
        .expect("PropertyGrid element");

    // 3a. Bool switch inside PropertyGrid
    let bool_idx = (0..ui.get_pro_property_items().row_count())
        .find(|&i| ui.get_pro_property_items().row_data(i).unwrap().kind == "bool")
        .expect("bool property");
    let bool_before = ui.get_pro_property_items().row_data(bool_idx).unwrap().bool_val;
    let pg_switch = prop_grid
        .query_descendants()
        .match_inherits("Switch")
        .find_first()
        .expect("PropertyGrid Switch");
    click_elem(&pg_switch);
    assert_ne!(
        ui.get_pro_property_items().row_data(bool_idx).unwrap().bool_val,
        bool_before,
        "PropertyGrid bool switch should toggle value"
    );

    // 3b. Number +/- inside PropertyGrid
    let num_idx = (0..ui.get_pro_property_items().row_count())
        .find(|&i| ui.get_pro_property_items().row_data(i).unwrap().kind == "number")
        .expect("number property");
    let num_before = ui.get_pro_property_items().row_data(num_idx).unwrap().num_val;
    click_elem(&find_first_by_id(&ui, "PropertyGrid::inc-ta"));
    assert!(
        ui.get_pro_property_items().row_data(num_idx).unwrap().num_val > num_before,
        "PropertyGrid + should increment number"
    );
    click_elem(&find_first_by_id(&ui, "PropertyGrid::dec-ta"));
    assert_eq!(
        ui.get_pro_property_items().row_data(num_idx).unwrap().num_val,
        num_before,
        "PropertyGrid - should decrement number back"
    );

    // 3c. Enum cycle inside PropertyGrid
    let enum_idx = (0..ui.get_pro_property_items().row_count())
        .find(|&i| ui.get_pro_property_items().row_data(i).unwrap().kind == "enum")
        .expect("enum property");
    let enum_before = ui
        .get_pro_property_items()
        .row_data(enum_idx)
        .unwrap()
        .text_val
        .to_string();
    click_elem(&find_first_by_id(&ui, "PropertyGrid::enum-ta"));
    assert_ne!(
        ui.get_pro_property_items()
            .row_data(enum_idx)
            .unwrap()
            .text_val
            .as_str(),
        enum_before,
        "PropertyGrid enum click should cycle value"
    );

    // 3d. Text LineEdit inside PropertyGrid
    let text_idx = (0..ui.get_pro_property_items().row_count())
        .find(|&i| ui.get_pro_property_items().row_data(i).unwrap().kind == "text")
        .expect("text property");
    let pg_le = prop_grid
        .query_descendants()
        .match_inherits("LineEdit")
        .find_first()
        .expect("PropertyGrid text LineEdit");
    click_elem(&pg_le);
    clear_and_type(&ui, "SlintRust-Pro");
    send_key(&ui, Key::Return);
    assert_eq!(
        ui.get_pro_property_items()
            .row_data(text_idx)
            .unwrap()
            .text_val
            .as_str(),
        "SlintRust-Pro"
    );

    // 4. Sub-tab 3: BackdropBlur Switch + StyledText
    click_elem(&find_tab(&ui, "Blur & MD"));
    assert_eq!(ui.get_pro_sub_tab(), 3);
    assert!(
        ElementQuery::from_root(&ui)
            .match_accessible_label("Blur ON (14px)")
            .find_first()
            .is_some()
    );
    let pro_view = ElementHandle::find_by_element_type_name(&ui, "ProView")
        .next()
        .expect("ProView");
    let blur_switch = pro_view
        .query_descendants()
        .match_inherits("Switch")
        .find_first()
        .expect("Blur Switch");
    click_elem(&blur_switch);
    assert!(
        ElementQuery::from_root(&ui)
            .match_accessible_label("Blur OFF")
            .find_first()
            .is_some(),
        "clicking Blur Switch should toggle label to Blur OFF"
    );
    assert!(
        ElementHandle::find_by_element_type_name(&ui, "StyledText")
            .next()
            .is_some(),
        "StyledText should be visible in Blur & MD sub-tab"
    );
}

#[test]
fn ui_08_xdg_app_id_sets_cleanly() {
    ensure_test_platform();
    let _ui = ShowcaseWindow::new().expect("create ShowcaseWindow");
    assert!(
        slint::set_xdg_app_id("dev.slintrust.ui-showcase").is_ok(),
        "slint::set_xdg_app_id should succeed once Slint context exists"
    );
}

#[test]
fn ui_09_inspector_switches_have_accessible_labels() {
    let (ui, _controller, _pro) = setup_showcase(1280, 820);
    for label in [
        "左サイドバー表示切替",
        "ナビゲーション折りたたみ切替",
        "ボトムログパネル表示切替",
    ] {
        let found = ElementQuery::from_root(&ui)
            .match_accessible_label(label)
            .find_first();
        assert!(
            found.is_some(),
            "Inspector Switch must expose accessible-label '{label}'"
        );
    }
}

#[test]
fn ui_10_uikit_i18n_runtime_switch_ja_en() {
    let (ui, _controller, _pro) = setup_showcase(1280, 820);

    // Default Japanese labels on ui-kit shell components
    for label in [
        "同期状態を切替",
        "通知センターを開く",
        "コマンドパレットを開く",
        "ショートカット一覧を開く",
        "テーマ切替",
        "新しいタブを開く",
        "ナビゲーションを折りたたむ",
    ] {
        assert!(
            ElementQuery::from_root(&ui)
                .match_accessible_label(label)
                .find_first()
                .is_some(),
            "Default ja label '{label}' should be present"
        );
    }

    // Switch ui-kit runtime locale to English
    UiI18n::get(&ui).set_lang("en".into());
    tick();

    for label in [
        "Cycle sync state",
        "Open notifications",
        "Open command palette",
        "Open keyboard shortcuts",
        "Switch theme",
        "Open new tab",
        "Collapse navigation",
    ] {
        assert!(
            ElementQuery::from_root(&ui)
                .match_accessible_label(label)
                .find_first()
                .is_some(),
            "Switched en label '{label}' should be present"
        );
    }

    // Open CommandPalette and verify English accessible search label
    ui.set_command_palette_open(true);
    tick();
    assert!(
        ElementQuery::from_root(&ui)
            .match_accessible_label("Search commands")
            .find_first()
            .is_some(),
        "CommandPalette search input should use English accessible-label in en mode"
    );
    ui.set_command_palette_open(false);
    tick();

    // Switch back to Japanese
    UiI18n::get(&ui).set_lang("ja".into());
    tick();
    assert!(
        ElementQuery::from_root(&ui)
            .match_accessible_label("コマンドパレットを開く")
            .find_first()
            .is_some(),
        "Switching back to ja should restore Japanese accessible-label"
    );
}

#[test]
fn ui_11_uikit_accessibility_roles_and_default_actions() {
    let (ui, _controller, _pro) = setup_showcase(1280, 820);

    // Landmarks & TabLists
    assert!(
        ElementQuery::from_root(&ui)
            .match_accessible_role(AccessibleRole::ContentInfo)
            .match_accessible_label("ステータスバー")
            .find_first()
            .is_some(),
        "StatusBar must expose ContentInfo landmark"
    );
    assert!(
        ElementQuery::from_root(&ui)
            .match_accessible_role(AccessibleRole::TabList)
            .match_accessible_label("アクティビティバー")
            .find_first()
            .is_some(),
        "ActivityBar must expose TabList role"
    );
    assert!(
        ElementQuery::from_root(&ui)
            .match_accessible_role(AccessibleRole::Navigation)
            .match_accessible_label("パンくずリスト")
            .find_first()
            .is_some(),
        "BreadcrumbBar must expose Navigation landmark"
    );
    assert!(
        ElementQuery::from_root(&ui)
            .match_accessible_role(AccessibleRole::TabList)
            .match_accessible_label("タブバー")
            .find_first()
            .is_some(),
        "MultiTabBar must expose TabList role"
    );

    // StatusBar default action opens CommandPalette
    let cmd_btn = ElementQuery::from_root(&ui)
        .match_accessible_role(AccessibleRole::Button)
        .match_accessible_label("コマンドパレットを開く")
        .find_first()
        .expect("StatusBar command palette button");
    cmd_btn.invoke_accessible_default_action();
    tick();
    assert!(
        ui.get_command_palette_open(),
        "StatusBar command palette button default action should open CommandPalette"
    );
    ui.set_command_palette_open(false);
    tick();

    // MultiTabBar '+' default action creates a new tab
    let tabs_before = ui.get_tabs().row_count();
    let new_tab_btn = ElementQuery::from_root(&ui)
        .match_accessible_role(AccessibleRole::Button)
        .match_accessible_label("新しいタブを開く")
        .find_first()
        .expect("MultiTabBar new tab button");
    new_tab_btn.invoke_accessible_default_action();
    tick();
    assert_eq!(
        ui.get_tabs().row_count(),
        tabs_before + 1,
        "MultiTabBar '+' default action should add a new tab"
    );

    // NavigationRail collapse button exposes expanded state and toggles on default action
    let nav_collapse_btn = ElementQuery::from_root(&ui)
        .match_accessible_role(AccessibleRole::Button)
        .match_accessible_label("ナビゲーションを折りたたむ")
        .find_first()
        .expect("NavigationRail collapse button");
    assert_eq!(nav_collapse_btn.accessible_expanded(), Some(true));
    nav_collapse_btn.invoke_accessible_default_action();
    tick();
    assert!(ui.get_nav_collapsed());
    let nav_expand_btn = ElementQuery::from_root(&ui)
        .match_accessible_role(AccessibleRole::Button)
        .match_accessible_label("ナビゲーションを展開")
        .find_first()
        .expect("NavigationRail expand button after collapse");
    assert_eq!(nav_expand_btn.accessible_expanded(), Some(false));
    nav_expand_btn.invoke_accessible_default_action();
    tick();
    assert!(!ui.get_nav_collapsed());

    // Advanced Inputs: RangeSlider exposes Slider role and supports increment/decrement
    click_elem(&find_button(&ui, "Advanced Inputs"));
    tick();
    let low_before = ui.get_latency_low();
    let low_slider = ElementQuery::from_root(&ui)
        .match_accessible_role(AccessibleRole::Slider)
        .match_accessible_label("最小値スライダー")
        .find_first()
        .expect("RangeSlider low thumb");
    low_slider.invoke_accessible_increment_action();
    tick();
    assert!(
        ui.get_latency_low() > low_before,
        "RangeSlider low thumb increment action should increase latency_low"
    );

    // Overlays & States: AccordionItem exposes expanded state and toggles via default action
    click_elem(&find_button(&ui, "Overlays & States"));
    tick();
    let overlays_view = ElementHandle::find_by_element_type_name(&ui, "OverlaysView")
        .next()
        .expect("OverlaysView");
    let accordion_btn = overlays_view
        .query_descendants()
        .match_accessible_role(AccessibleRole::Button)
        .find_all()
        .into_iter()
        .find(|e| e.accessible_expanded().is_some())
        .expect("AccordionItem header button with accessible_expanded");
    let exp_before = accordion_btn.accessible_expanded().unwrap();
    accordion_btn.invoke_accessible_default_action();
    tick();
    assert_ne!(
        accordion_btn.accessible_expanded(),
        Some(exp_before),
        "AccordionItem default action should toggle accessible_expanded"
    );
}
