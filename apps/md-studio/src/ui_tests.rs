use std::cell::Cell;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use desktop_integration::clipboard::{ClipboardBackend, MemoryClipboard};
use desktop_integration::diagnostics::DiagnosticLogger;
use i_slint_backend_testing::ElementHandle;
use slint::platform::{Key, WindowEvent};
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

fn setup_studio_with_clip(
    tag: &str,
) -> (MdStudioWindow, StudioController, std::sync::Arc<MemoryClipboard>, PathBuf) {
    ensure_test_platform();
    let dir = unique_test_dir(tag);
    let clipboard = std::sync::Arc::new(MemoryClipboard::new(""));
    let ui = MdStudioWindow::new().expect("create MdStudioWindow");
    let ctrl = StudioController::attach(
        &ui,
        StudioServices {
            settings_path: dir.join("md-studio.toml"),
            clipboard: clipboard.clone(),
            logger: DiagnosticLogger::new(dir.join("diag.log"), 4096, 64),
            initial_vault_dir: None,
            tokio_handle: None,
        },
    );
    ui.show().expect("show MdStudioWindow");
    ui.window().set_size(PhysicalSize::new(1320, 840));
    tick();
    (ui, ctrl, clipboard, dir)
}

fn setup_studio(tag: &str) -> (MdStudioWindow, StudioController, PathBuf) {
    let (ui, ctrl, _clip, dir) = setup_studio_with_clip(tag);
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

    // External file watch on real temp vault:
    // (a) Clean note auto-reloads seamlessly without conflict banner
    let vault_dir = dir.join("real_vault");
    std::fs::create_dir_all(&vault_dir).unwrap();
    let note_path = vault_dir.join("conflict.md");
    std::fs::write(&note_path, "# Initial\n").unwrap();
    ctrl.load_vault_dir_for_test(&ui, vault_dir).unwrap();
    assert!(!ui.get_external_conflict());

    std::fs::write(&note_path, "# Auto Reloaded Cleanly\n").unwrap();
    ctrl.poll_external_changes(&ui);
    tick();
    assert!(!ui.get_external_conflict(), "clean note must auto-reload without conflict banner");
    assert!(ui.get_editor_text().as_str().contains("Auto Reloaded Cleanly"));

    // (b) Dirty note raises conflict banner + DiffViewer modal
    ui.invoke_editor_text_changed("# Local Unsaved Edit\n".into());
    tick();
    std::fs::write(&note_path, "# Modified Externally\nExtra body\n").unwrap();
    ctrl.poll_external_changes(&ui);
    assert!(ui.get_external_conflict());

    ui.invoke_open_diff_modal_clicked();
    tick();
    assert!(ui.get_diff_modal_open());
    assert!(ui.get_diff_unified_lines().row_count() >= 2);
    ui.invoke_close_diff_modal();
    tick();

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

fn send_ctrl_chord(ui: &MdStudioWindow, key: &str) {
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: key.into(),
    });
    ui.window().dispatch_event(WindowEvent::KeyReleased {
        text: key.into(),
    });
    ui.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
    tick();
}

#[test]
fn md_04_preview_mode_shortcuts_outline_scroll_and_vault_integrity() {
    let (ui, _ctrl, dir) = setup_studio("e2e_interactions");

    // 1. Real Ctrl+3 enters Preview-only mode (unmounting TextEdit); shortcuts must still work!
    send_ctrl_chord(&ui, "3");
    assert_eq!(ui.get_view_mode(), 2, "Ctrl+3 must switch to Preview mode");
    send_ctrl_chord(&ui, "2");
    assert_eq!(
        ui.get_view_mode(),
        1,
        "Ctrl+2 must still work after TextEdit unmounted in Preview mode"
    );

    // 2. Command Palette open: Ctrl+S must be ignored behind modal; Ctrl+K toggles it closed.
    ui.invoke_task_checkbox_toggled(2);
    tick();
    assert!(ui.get_active_note_dirty());
    send_ctrl_chord(&ui, "k");
    assert!(ui.get_command_palette_open(), "Ctrl+K must open Command Palette");
    send_ctrl_chord(&ui, "s");
    assert!(
        ui.get_active_note_dirty(),
        "Ctrl+S must be ignored while Command Palette is open"
    );
    send_ctrl_chord(&ui, "k");
    assert!(
        !ui.get_command_palette_open(),
        "Second Ctrl+K must toggle Command Palette closed"
    );

    // 3. Delete + Edit other note + Restore + Undo must NOT corrupt restored note
    let deleted_title = ui.get_active_note_title().to_string();
    let deleted_body = ui.get_editor_text().to_string();
    ui.invoke_delete_note_clicked();
    tick();
    assert_ne!(ui.get_active_note_title().as_str(), deleted_title.as_str());
    let other_body = ui.get_editor_text().to_string();
    ui.invoke_editor_text_changed(format!("{other_body}\nEdited on other note").into());
    tick();
    assert!(ui.get_can_undo());

    let toasts = ui.get_active_toasts();
    let restore_toast = (0..toasts.row_count())
        .filter_map(|i| toasts.row_data(i))
        .find(|t| t.undo_token.as_str() == "restore-note")
        .expect("restore toast");
    ui.invoke_toast_action_clicked(restore_toast.id, restore_toast.undo_token);
    tick();
    assert_eq!(ui.get_active_note_title().as_str(), deleted_title.as_str());
    assert!(
        !ui.get_can_undo(),
        "Restoring a deleted note must reset Undo stack so other note edits cannot corrupt it"
    );
    ui.invoke_undo_clicked();
    tick();
    assert_eq!(ui.get_editor_text().as_str(), deleted_body.as_str());

    // 4. Delete + Create new notes must never collide on note IDs
    ui.invoke_new_note_clicked();
    tick();
    let first_created_title = ui.get_active_note_title().to_string();
    ui.invoke_delete_note_clicked();
    tick();
    ui.invoke_new_note_clicked();
    tick();
    let second_created_title = ui.get_active_note_title().to_string();
    assert_ne!(
        first_created_title, second_created_title,
        "Monotonic next_note_seq must prevent title/ID collisions after Delete + Create"
    );

    // 5. Outline click in Edit-only mode switches to Split, highlights block, scrolls, and note switch resets scroll
    ui.invoke_note_selected("welcome".into());
    tick();
    let mut tall_md = String::from("# Top Heading\n\n");
    for i in 0..30 {
        tall_md.push_str(&format!("Paragraph line {i} with enough content to overflow viewport.\n\n"));
    }
    tall_md.push_str("## Bottom Target Heading\n\nFinal paragraph.\n");
    ui.invoke_editor_text_changed(tall_md.into());
    tick();
    ui.set_view_mode(0);
    tick();
    let outline_count = ui.get_outline_items().row_count();
    assert!(outline_count >= 2);
    let last_heading = ui.get_outline_items().row_data(outline_count - 1).unwrap();
    ui.invoke_outline_clicked(last_heading.target_block);
    tick();
    assert_eq!(
        ui.get_view_mode(),
        1,
        "Clicking Outline in Edit-only mode must reveal Preview (Split mode)"
    );
    let target_row = ui
        .get_preview_blocks()
        .row_data(last_heading.target_block as usize)
        .unwrap();
    assert!(target_row.highlighted, "Target preview block must be highlighted");
    assert!(
        ui.get_preview_scroll_y() < 0.0,
        "Outline click must scroll preview to target heading, got {}",
        ui.get_preview_scroll_y()
    );

    ui.invoke_note_selected("slint-walls".into());
    tick();
    assert_eq!(
        ui.get_preview_scroll_y(),
        0.0,
        "Switching notes must reset preview scroll position to 0"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn md_05_wave1_shortcut_overlay_unsaved_close_guard_and_split_persistence() {
    let (ui, ctrl, dir) = setup_studio("md05_wave1");

    // 1. `?` key opens ShortcutOverlay and Escape closes it
    ui.invoke_focus_root();
    tick();
    ui.window().dispatch_event(WindowEvent::KeyPressed { text: "?".into() });
    ui.window().dispatch_event(WindowEvent::KeyReleased { text: "?".into() });
    tick();
    assert!(ui.get_shortcut_overlay_open(), "`?` must open ShortcutOverlay");
    assert!(ui.get_shortcut_items().row_count() > 0);
    let esc: slint::SharedString = Key::Escape.into();
    ui.window().dispatch_event(WindowEvent::KeyPressed { text: esc.clone() });
    ui.window().dispatch_event(WindowEvent::KeyReleased { text: esc });
    tick();
    assert!(!ui.get_shortcut_overlay_open(), "Escape must close ShortcutOverlay");

    // 2. Unsaved edit triggers ConfirmDialog via request_close()
    ui.invoke_editor_text_changed("# Unsaved Draft\n\nBody text".into());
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

    // 3. Pane layout callback persists into md-studio.toml
    ui.invoke_pane_layout_changed("left".into(), 312.0);
    tick();
    let (loaded, _) = app_core::settings::load_settings(&dir.join("md-studio.toml"));
    assert_eq!(loaded.pane_width_or("left", 248.0, 160.0, 440.0), 312.0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn md_06_wave2a_frontmatter_styled_wikilink_disk_delete_and_formatting() {
    let (ui, ctrl, dir) = setup_studio("md06_wave2a");

    // 1. YAML Frontmatter card + StyledText inline formatting
    let md_with_fm = "\
---
title: Wave2aテスト
status: verified
---

# 見出し

これは **太字** と [[存在しないノート]] のテストです。
";
    ui.invoke_editor_text_changed(md_with_fm.into());
    tick();
    assert_eq!(ui.get_frontmatter_items().row_count(), 2);
    let para_block = ui.get_preview_blocks().row_data(1).expect("paragraph block");
    assert!(para_block.has_styled, "Paragraph should render with StyledText");

    // 2. Wikilink click auto-creates missing note and navigates to it
    ui.invoke_preview_link_clicked("wikilink://存在しないノート".into());
    tick();
    assert_eq!(ui.get_active_note_title().as_str(), "存在しないノート");

    // 3. Formatting toolbar & Ctrl+B insert Markdown syntax (no longer toggles sidebar)
    assert!(ui.get_sidebar_open());
    send_ctrl_chord(&ui, "b");
    assert!(ui.get_sidebar_open(), "Ctrl+B must format bold instead of toggling sidebar");
    assert!(ui.get_editor_text().as_str().contains("**太字**"));

    // 4. Nested folder tree collapse/expand
    let rows_open = ui.get_note_items().row_count();
    ui.invoke_toggle_folder("guides".into());
    tick();
    assert!(ui.get_note_items().row_count() < rows_open);
    ui.invoke_toggle_folder("guides".into());
    tick();
    assert_eq!(ui.get_note_items().row_count(), rows_open);

    // 5. Real disk vault: rename + delete confirmation dialog + disk delete + toast restore
    let vault_dir = dir.join("disk_vault");
    std::fs::create_dir_all(&vault_dir).unwrap();
    let f1 = vault_dir.join("note_a.md");
    let f2 = vault_dir.join("note_b.md");
    std::fs::write(&f1, "# Note A\n").unwrap();
    std::fs::write(&f2, "# Note B\n").unwrap();
    ctrl.load_vault_dir_for_test(&ui, vault_dir.clone()).unwrap();
    tick();

    ui.invoke_rename_note_submitted("note_renamed".into());
    tick();
    let f1_renamed = vault_dir.join("note_renamed.md");
    assert!(f1_renamed.exists() && !f1.exists());

    ui.invoke_delete_note_clicked();
    tick();
    assert!(
        ui.get_delete_confirm_open(),
        "Deleting a real disk .md file must open ConfirmDialog"
    );
    ui.invoke_confirm_delete_note();
    tick();
    assert!(!ui.get_delete_confirm_open());
    assert!(!f1_renamed.exists(), "Confirmed disk delete must remove file");

    let toasts = ui.get_active_toasts();
    let restore_toast = (0..toasts.row_count())
        .filter_map(|i| toasts.row_data(i))
        .find(|t| t.undo_token.as_str() == "restore-note")
        .expect("restore toast");
    ui.invoke_toast_action_clicked(restore_toast.id, restore_toast.undo_token);
    tick();
    assert!(f1_renamed.exists(), "Toast restore must recreate deleted file on disk");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn md_07_wave3a_find_replace_tags_snippets_tables_lists_image_paste_diff_and_sync_scroll() {
    let (ui, _ctrl, clip, dir) = setup_studio_with_clip("md07");

    // 1. Search snippet & clickable #tag filter chip
    ui.invoke_tag_clicked("slint".into());
    tick();
    assert_eq!(ui.get_vault_search_query().as_str(), "#slint");
    assert!(ui.get_note_items().row_count() >= 1);
    let first_hit = ui.get_note_items().row_data(0).unwrap();
    assert!(!first_hit.snippet.is_empty(), "search results must expose snippet");
    ui.invoke_vault_search_changed("".into());
    tick();

    // 2. In-note Find & Replace
    let base_md = "# Alpha\n\nfoo bar foo\n\n1. First\n   - Sub\n\n| K | V |\n| - | - |\n| a | b |\n\n```rust\nlet x = 1;\n```\n";
    ui.invoke_editor_text_changed(base_md.into());
    tick();
    ui.set_find_bar_open(true);
    ui.set_replace_bar_open(true);
    ui.set_find_query("foo".into());
    ui.invoke_find_query_changed("foo".into());
    tick();
    assert_eq!(ui.get_find_status_text().as_str(), "1 / 2");
    ui.set_replace_query("baz".into());
    ui.invoke_replace_all_clicked();
    tick();
    assert!(ui.get_editor_text().as_str().contains("baz bar baz"));
    assert_eq!(ui.get_find_status_text().as_str(), "0 / 0");

    // 3. Preview upgrades: true grid table cells, nested/ordered list, code block copy
    let blocks = ui.get_preview_blocks();
    let thead = (0..blocks.row_count())
        .filter_map(|i| blocks.row_data(i))
        .find(|b| b.kind.as_str() == "thead")
        .expect("thead block");
    assert_eq!(thead.cells.row_count(), 2);
    let nested_list = (0..blocks.row_count())
        .filter_map(|i| blocks.row_data(i))
        .find(|b| b.kind.as_str() == "list" && b.depth == 1)
        .expect("nested list block");
    assert_eq!(nested_list.meta.as_str(), "◦");
    ui.invoke_copy_code_block("let x = 1;".into());
    tick();
    assert_eq!(clip.get_text().unwrap(), "let x = 1;");

    // 4. [[ Wikilink autocomplete popup
    let cur = ui.get_editor_text().to_string();
    ui.invoke_editor_text_changed(format!("{cur}\n[[Slint").into());
    tick();
    assert!(ui.get_wikilink_popup_open());
    let cand = ui.get_wikilink_candidates().row_data(0).unwrap();
    ui.invoke_wikilink_candidate_selected(cand.clone());
    tick();
    assert!(!ui.get_wikilink_popup_open());
    assert!(ui.get_editor_text().as_str().contains(&format!("[[{cand}]]")));

    // 5. Clipboard RGBA image paste -> PNG asset + Image preview block
    let rgba = vec![200u8; 4 * 4 * 4];
    clip.set_rgba_image(4, 4, &rgba).unwrap();
    ui.invoke_paste_image_clicked();
    tick();
    assert!(ui.get_editor_text().as_str().contains("![pasted]("));
    let has_img_block = (0..ui.get_preview_blocks().row_count())
        .filter_map(|i| ui.get_preview_blocks().row_data(i))
        .any(|b| b.kind.as_str() == "image" && b.has_image);
    assert!(has_img_block, "pasted PNG image must render as an Image preview block");

    // 6. Sync scroll (on tall note so preview ListView has scrollable overflow) & right panel toggle
    let mut tall = String::from("# Top\n\n");
    for i in 0..35 {
        tall.push_str(&format!("Paragraph line {i} for synchronized scroll verification.\n\n"));
    }
    ui.invoke_editor_text_changed(tall.into());
    tick();
    ui.invoke_editor_scrolled(-150.0, 600.0, 200.0);
    tick();
    assert!(ui.get_preview_scroll_y() < 0.0);
    ui.set_right_panel_open(false);
    assert!(!ui.get_right_panel_open());

    let _ = std::fs::remove_dir_all(&dir);
}
