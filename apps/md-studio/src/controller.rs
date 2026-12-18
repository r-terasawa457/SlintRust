//! Controller wiring `MdStudioWindow` to `VaultState`, `pulldown-cmark` structured preview,
//! `UndoStack` with `doc_revision` feedback-loop guard, external file conflict detection,
//! Command Palette / Quick Switcher, and i18n.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use app_core::settings::{
    AppSettings, ThemeMode, default_monospace_font_family, load_settings, save_settings_atomic,
};
use desktop_integration::clipboard::ClipboardBackend;
use desktop_integration::diagnostics::DiagnosticLogger;
use slint::{
    CloseRequestResponse, ComponentHandle, Global, Image, LogicalSize, Model, ModelRc,
    SharedString, StyledText, Timer, TimerMode, VecModel,
};
use ui_kit::command_registry::{CommandEntry, CommandRegistry};
use ui_kit::pro_models::DiffModelState;
use ui_kit::toast_manager::{ToastManager, ToastSeverity};

use crate::markdown::{PreviewBlockKind, toggle_task_checkbox_in_source};
use crate::vault::VaultState;
use crate::{
    BacklinkItemView, CommandPaletteItem, FrontmatterItem, MdStudioWindow, NoteListItem,
    OutlineItemView, PreviewBlockView, ShortcutRowItem, SplitDiffItem, ToastItemData, UiTokens,
    UnifiedDiffItem,
};

thread_local! {
    static ACTIVE_MD_STATE: RefCell<Option<std::rc::Weak<RefCell<ControllerState>>>> = const { RefCell::new(None) };
}

pub struct StudioServices {
    pub settings_path: PathBuf,
    pub clipboard: Arc<dyn ClipboardBackend>,
    pub logger: DiagnosticLogger,
    pub initial_vault_dir: Option<PathBuf>,
    pub tokio_handle: Option<tokio::runtime::Handle>,
}

struct ControllerState {
    settings: AppSettings,
    settings_path: PathBuf,
    vault: VaultState,
    search_query: String,
    collapsed_folders: HashSet<String>,
    highlighted_block: Option<usize>,
    /// Wall 5 guard: suppresses feedback loop when Rust updates `editor-text` programmatically
    /// (switching notes, Undo/Redo, interactive checkbox toggle, reload from disk).
    suppress_editor_change: bool,
    ignore_next_editor_scroll: bool,
    find_matches: Vec<(usize, usize)>,
    find_cursor: usize,
    wikilink_span: Option<(usize, usize)>,
    note_model: Rc<VecModel<NoteListItem>>,
    recent_vaults_model: Rc<VecModel<SharedString>>,
    frontmatter_model: Rc<VecModel<FrontmatterItem>>,
    preview_model: Rc<VecModel<PreviewBlockView>>,
    outline_model: Rc<VecModel<OutlineItemView>>,
    backlink_model: Rc<VecModel<BacklinkItemView>>,
    tags_model: Rc<VecModel<SharedString>>,
    wikilink_candidates_model: Rc<VecModel<SharedString>>,
    diff_unified_model: Rc<VecModel<UnifiedDiffItem>>,
    diff_split_model: Rc<VecModel<SplitDiffItem>>,
    command_model: Rc<VecModel<CommandPaletteItem>>,
    shortcut_model: Rc<VecModel<ShortcutRowItem>>,
    toast_model: Rc<VecModel<ToastItemData>>,
    toasts: ToastManager,
    toast_timer: Timer,
    preview_debounce_timer: Timer,
    auto_save_timer: Timer,
    last_parse_at: Option<Instant>,
    last_edit_at: Option<Instant>,
    force_close: bool,
    commands: CommandRegistry,
    command_ids: Vec<String>,
    clipboard: Arc<dyn ClipboardBackend>,
    logger: DiagnosticLogger,
    tokio_handle: Option<tokio::runtime::Handle>,
}

pub struct StudioController {
    state: Rc<RefCell<ControllerState>>,
}

impl StudioController {
    pub fn attach(ui: &MdStudioWindow, services: StudioServices) -> Self {
        let (mut settings, _) = load_settings(&services.settings_path);
        let initial_dir_str = services
            .initial_vault_dir
            .as_ref()
            .map(|d| d.display().to_string());
        let vault = services
            .initial_vault_dir
            .and_then(|dir| VaultState::load_directory(dir).ok())
            .unwrap_or_else(VaultState::sample_vault);
        if let Some(ref d) = initial_dir_str
            && vault.root_dir.is_some()
        {
            settings.record_recent_file(d);
            let _ = save_settings_atomic(&services.settings_path, &settings);
        }

        let note_model = Rc::new(VecModel::default());
        let recent_vaults_model = Rc::new(VecModel::default());
        let frontmatter_model = Rc::new(VecModel::default());
        let preview_model = Rc::new(VecModel::default());
        let outline_model = Rc::new(VecModel::default());
        let backlink_model = Rc::new(VecModel::default());
        let tags_model = Rc::new(VecModel::default());
        let wikilink_candidates_model = Rc::new(VecModel::default());
        let diff_unified_model = Rc::new(VecModel::default());
        let diff_split_model = Rc::new(VecModel::default());
        let command_model = Rc::new(VecModel::default());
        let shortcut_model = Rc::new(VecModel::default());
        let toast_model = Rc::new(VecModel::default());

        UiTokens::get(ui).set_font_mono(default_monospace_font_family().into());
        ui.set_left_pane_width(settings.pane_width_or("left", 248.0, 160.0, 440.0));
        ui.set_right_pane_width(settings.pane_width_or("right", 244.0, 180.0, 480.0));

        ui.set_note_items(ModelRc::from(note_model.clone()));
        ui.set_recent_vaults(ModelRc::from(recent_vaults_model.clone()));
        ui.set_frontmatter_items(ModelRc::from(frontmatter_model.clone()));
        ui.set_preview_blocks(ModelRc::from(preview_model.clone()));
        ui.set_outline_items(ModelRc::from(outline_model.clone()));
        ui.set_backlink_items(ModelRc::from(backlink_model.clone()));
        ui.set_active_tags(ModelRc::from(tags_model.clone()));
        ui.set_wikilink_candidates(ModelRc::from(wikilink_candidates_model.clone()));
        ui.set_diff_unified_lines(ModelRc::from(diff_unified_model.clone()));
        ui.set_diff_split_rows(ModelRc::from(diff_split_model.clone()));
        ui.set_command_results(ModelRc::from(command_model.clone()));
        ui.set_shortcut_items(ModelRc::from(shortcut_model.clone()));
        ui.set_active_toasts(ModelRc::from(toast_model.clone()));

        let mut logger = services.logger;
        logger.record("INFO", "boot", "MdStudioController initialized");

        let initial_lang = settings.language.clone();
        let initial_theme = settings.theme;
        let initial_auto_save = settings.auto_save_on_change;
        let commands = build_command_registry(&vault);
        sync_shortcut_items(&commands, &shortcut_model);

        let state = Rc::new(RefCell::new(ControllerState {
            settings,
            settings_path: services.settings_path,
            vault,
            search_query: String::new(),
            collapsed_folders: HashSet::new(),
            highlighted_block: None,
            suppress_editor_change: false,
            ignore_next_editor_scroll: false,
            find_matches: Vec::new(),
            find_cursor: 0,
            wikilink_span: None,
            note_model,
            recent_vaults_model,
            frontmatter_model,
            preview_model,
            outline_model,
            backlink_model,
            tags_model,
            wikilink_candidates_model,
            diff_unified_model,
            diff_split_model,
            command_model,
            shortcut_model,
            toast_model,
            toasts: ToastManager::new(),
            toast_timer: Timer::default(),
            preview_debounce_timer: Timer::default(),
            auto_save_timer: Timer::default(),
            last_parse_at: None,
            last_edit_at: None,
            force_close: false,
            commands,
            command_ids: Vec::new(),
            clipboard: services.clipboard,
            logger,
            tokio_handle: services.tokio_handle,
        }));

        ACTIVE_MD_STATE.with(|c| {
            *c.borrow_mut() = Some(Rc::downgrade(&state));
        });

        ui.set_auto_save_enabled(initial_auto_save);
        apply_language(ui, &state, &initial_lang, false);
        apply_theme(ui, &state, initial_theme, false);
        sync_recent_vaults(&state);
        sync_vault_list(ui, &state);
        sync_active_note(ui, &state, true);
        refresh_command_results(&state, "");

        wire_callbacks(ui, &state);
        Self { state }
    }

    pub fn restore_window_size(&self, ui: &MdStudioWindow) {
        let st = self.state.borrow();
        ui.window()
            .set_size(LogicalSize::new(st.settings.window_width, st.settings.window_height));
    }

    pub fn has_unsaved_changes(&self) -> bool {
        self.state.borrow().vault.notes.iter().any(|n| n.is_dirty())
    }

    pub fn request_close(&self, ui: &MdStudioWindow) -> CloseRequestResponse {
        let should_prompt = !self.state.borrow().force_close && self.has_unsaved_changes();
        if should_prompt {
            ui.set_close_confirm_open(true);
            ui.invoke_focus_close_confirm();
            CloseRequestResponse::KeepWindowShown
        } else {
            persist_layout_settings(ui, &self.state);
            CloseRequestResponse::HideWindow
        }
    }

    pub fn poll_external_changes(&self, ui: &MdStudioWindow) {
        let (active_reloaded, active_conflict, reloaded_titles) = {
            let mut st = self.state.borrow_mut();
            let active_idx = st.vault.active_note_idx;
            let events = st.vault.poll_all_external_changes();
            let mut active_reloaded = false;
            let mut active_conflict = false;
            let mut reloaded_titles = Vec::new();
            for ev in events {
                if ev.auto_reloaded {
                    reloaded_titles.push(ev.title);
                    if ev.note_index == active_idx {
                        active_reloaded = true;
                    }
                }
                if ev.conflict_detected && ev.note_index == active_idx {
                    active_conflict = true;
                }
            }
            (active_reloaded, active_conflict, reloaded_titles)
        };
        if active_reloaded {
            sync_vault_list(ui, &self.state);
            sync_active_note(ui, &self.state, true);
            ui.set_status_text("Auto-reloaded clean note modified externally".into());
        } else if !reloaded_titles.is_empty() {
            sync_vault_list(ui, &self.state);
        }
        if !reloaded_titles.is_empty() {
            let mut st = self.state.borrow_mut();
            push_toast(
                &mut st,
                ToastSeverity::Info,
                "Vault Auto-Reloaded",
                format!("Reloaded externally updated notes: {}", reloaded_titles.join(", ")),
                "",
                "",
            );
        }
        if active_conflict {
            ui.set_external_conflict(true);
            ui.set_status_text("External file change detected on dirty note — Compare Diff or Reload".into());
        }
    }

    pub fn set_theme_direct(&self, ui: &MdStudioWindow, mode: ThemeMode) {
        apply_theme(ui, &self.state, mode, false);
    }

    #[cfg(test)]
    pub fn load_vault_dir_for_test(&self, ui: &MdStudioWindow, dir: PathBuf) -> Result<(), String> {
        let vault = VaultState::load_directory(dir)?;
        {
            let mut st = self.state.borrow_mut();
            st.commands = build_command_registry(&vault);
            st.vault = vault;
            st.highlighted_block = None;
        }
        sync_vault_list(ui, &self.state);
        sync_active_note(ui, &self.state, true);
        Ok(())
    }
}

fn build_command_registry(vault: &VaultState) -> CommandRegistry {
    let mut reg = CommandRegistry::new();
    for entry in [
        CommandEntry::new(
            "new-note",
            "新規ノートを作成 / Create New Note",
            "Note",
            "",
            ["new", "create", "note", "新規"],
            "Create a new Markdown note in the vault",
        ),
        CommandEntry::new(
            "save-note",
            "現在のノートを保存 / Save Current Note",
            "Note",
            "Ctrl+S",
            ["save", "write", "保存"],
            "Persist active note to disk",
        ),
        CommandEntry::new(
            "mode-edit",
            "編集専用モード / Edit Only Mode",
            "View",
            "Ctrl+1",
            ["edit", "mode", "編集"],
            "Focus on Markdown editor",
        ),
        CommandEntry::new(
            "mode-split",
            "スプリットビュー / Split View (Editor + Preview)",
            "View",
            "Ctrl+2",
            ["split", "preview", "分割"],
            "Show editor and structured block preview side-by-side",
        ),
        CommandEntry::new(
            "mode-preview",
            "プレビュー専用モード / Preview Only Mode",
            "View",
            "Ctrl+3",
            ["preview", "read", "プレビュー"],
            "Show structured block preview full-width",
        ),
        CommandEntry::new(
            "format-bold",
            "太字を挿入 / Insert Bold",
            "Format",
            "Ctrl+B",
            ["bold", "format", "太字"],
            "Insert **bold** Markdown syntax",
        ),
        CommandEntry::new(
            "format-italic",
            "斜体を挿入 / Insert Italic",
            "Format",
            "Ctrl+I",
            ["italic", "format", "斜体"],
            "Insert *italic* Markdown syntax",
        ),
        CommandEntry::new(
            "toggle-sidebar",
            "サイドバー切替 / Toggle Vault Sidebar",
            "View",
            "Ctrl+\\",
            ["sidebar", "vault", "サイドバー"],
            "Show or hide the left Vault Explorer sidebar",
        ),
        CommandEntry::new(
            "toggle-theme",
            "テーマ切替 / Cycle Theme",
            "View",
            "",
            ["theme", "dark", "light", "テーマ"],
            "Switch color scheme",
        ),
        CommandEntry::new(
            "switch-lang",
            "言語切替 / Switch Language (JA/EN)",
            "View",
            "",
            ["lang", "i18n", "言語"],
            "Toggle Japanese and English UI",
        ),
        CommandEntry::new(
            "open-about",
            "ライセンス・AboutSlint / Show About & License",
            "Help",
            "",
            ["about", "license", "slint", "ライセンス"],
            "Show MIT license and Slint Royalty-Free attribution",
        ),
    ] {
        reg.register(entry);
    }

    // Quick Switcher entries for every note in the vault!
    for note in &vault.notes {
        reg.register(CommandEntry::new(
            format!("open-note:{}", note.id),
            format!("ノートを開く: {}", note.title),
            "Quick Switcher",
            "",
            [note.folder.as_str(), note.title.as_str()],
            format!("Jump to {}/{}", note.folder, note.title),
        ));
    }
    reg
}

fn wire_callbacks(ui: &MdStudioWindow, state: &Rc<RefCell<ControllerState>>) {
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_switch_language(move |lang| {
            let Some(ui) = ui_weak.upgrade() else { return };
            apply_language(&ui, &state, lang.as_str(), true);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_set_theme(move |mode| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let parsed = match mode.as_str() {
                "light" => ThemeMode::Light,
                "dark" => ThemeMode::Dark,
                _ => ThemeMode::System,
            };
            apply_theme(&ui, &state, parsed, true);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_open_vault_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let Some(handle) = state.borrow().tokio_handle.clone() else {
                return;
            };
            let parent = ui.window().window_handle();
            let dialog = rfd::AsyncFileDialog::new()
                .set_title("Open Markdown Vault Folder")
                .set_parent(&parent);
            let ui_weak2 = ui_weak.clone();
            handle.spawn(async move {
                if let Some(dir) = dialog.pick_folder().await {
                    let path = dir.path().to_path_buf();
                    let _ = slint::invoke_from_event_loop(move || {
                        let Some(ui) = ui_weak2.upgrade() else { return };
                        let Some(st_rc) = ACTIVE_MD_STATE
                            .with(|c| c.borrow().as_ref().and_then(|w| w.upgrade()))
                        else {
                            return;
                        };
                        open_vault_dir(&ui, &st_rc, path);
                    });
                }
            });
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_new_note_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let mut st = state.borrow_mut();
                let n = st.vault.next_note_seq;
                st.vault.create_note(format!("新規メモ {n}"), "notes");
                st.commands = build_command_registry(&st.vault);
                st.highlighted_block = None;
            }
            ui.set_preview_scroll_y(0.0);
            sync_vault_list(&ui, &state);
            sync_active_note(&ui, &state, true);
            refresh_command_results(&state, "");
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_delete_note_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let disk_note_title = {
                let st = state.borrow();
                if st.vault.notes.len() <= 1 {
                    return;
                }
                st.vault
                    .active_note()
                    .filter(|n| n.path.is_some())
                    .map(|n| n.title.clone())
            };
            if let Some(title) = disk_note_title {
                ui.set_delete_confirm_message(
                    format!("「{title}.md」をディスクから削除します。よろしいですか？（削除直後は Toast から復元可能）").into(),
                );
                ui.set_delete_confirm_open(true);
                ui.invoke_focus_delete_confirm();
            } else {
                execute_delete_active_note(&ui, &state);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_confirm_delete_note(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            ui.set_delete_confirm_open(false);
            execute_delete_active_note(&ui, &state);
            ui.invoke_focus_root();
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_cancel_delete_note(move || {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_delete_confirm_open(false);
                ui.invoke_focus_root();
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_rename_note_submitted(move |new_title| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let res = {
                let mut st = state.borrow_mut();
                let res = st.vault.rename_active_note(new_title.as_str());
                if let Ok(ref renamed) = res {
                    st.commands = build_command_registry(&st.vault);
                    push_toast(
                        &mut st,
                        ToastSeverity::Success,
                        "ノート名を変更しました",
                        format!("新しい名前: {renamed}"),
                        "",
                        "",
                    );
                } else if let Err(ref err) = res {
                    push_toast(&mut st, ToastSeverity::Error, "名前変更エラー", err.clone(), "", "");
                }
                res
            };
            if res.is_ok() {
                sync_vault_list(&ui, &state);
                sync_active_note(&ui, &state, false);
                refresh_command_results(&state, "");
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_toggle_folder(move |folder_id| {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let mut st = state.borrow_mut();
                let key = folder_id.to_string();
                if !st.collapsed_folders.remove(&key) {
                    st.collapsed_folders.insert(key);
                }
            }
            sync_vault_list(&ui, &state);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_format_snippet_requested(move |kind| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let snippet = match kind.as_str() {
                "h1" => "\n# 見出し1\n",
                "h2" => "\n## 見出し2\n",
                "bold" => "**太字**",
                "italic" => "*斜体*",
                "code" => "`code`",
                "list" => "\n- リスト項目",
                "task" => "\n- [ ] 新しいタスク",
                "link" => "[リンク](https://slint.dev)",
                "wiki" => "[[関連ノート]]",
                _ => return,
            };
            let updated = {
                let mut st = state.borrow_mut();
                let Some(note) = st.vault.active_note() else {
                    return;
                };
                let old = note.content.clone();
                let note_id = note.id.clone();
                let mut next = old.clone();
                if !next.is_empty() && !next.ends_with('\n') && !snippet.starts_with('\n') {
                    next.push(' ');
                }
                next.push_str(snippet);
                st.vault.undo.push("format", old, next.clone());
                st.last_edit_at = None;
                if let Some(n) = st.vault.active_note_mut() {
                    n.update_content(next);
                }
                st.vault.update_backlinks_for_note(&note_id);
                st.last_parse_at = Some(Instant::now());
                true
            };
            if updated {
                sync_vault_list(&ui, &state);
                sync_active_note(&ui, &state, true);
                schedule_debounced_auto_save(&ui, &state);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_preview_link_clicked(move |url| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let raw_url = url.as_str();
            if let Some(encoded_target) = raw_url.strip_prefix("wikilink://") {
                let target = encoded_target.replace("%20", " ");
                let navigated = {
                    let mut st = state.borrow_mut();
                    st.highlighted_block = None;
                    if st.vault.select_note_by_title(&target) {
                        true
                    } else {
                        let folder = st
                            .vault
                            .active_note()
                            .map(|n| n.folder.clone())
                            .unwrap_or_else(|| "notes".to_string());
                        st.vault.create_note(target.clone(), folder);
                        st.commands = build_command_registry(&st.vault);
                        push_toast(
                            &mut st,
                            ToastSeverity::Info,
                            "新規ノートを作成しました",
                            format!("[[{target}]] のリンク先を作成して開きました"),
                            "",
                            "",
                        );
                        true
                    }
                };
                if navigated {
                    ui.set_preview_scroll_y(0.0);
                    sync_vault_list(&ui, &state);
                    sync_active_note(&ui, &state, true);
                    refresh_command_results(&state, "");
                }
            } else {
                ui.set_status_text(format!("External link: {raw_url}").into());
                let mut st = state.borrow_mut();
                push_toast(&mut st, ToastSeverity::Info, "外部リンク", raw_url.to_string(), "", "");
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_save_note_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let res = {
                let mut st = state.borrow_mut();
                st.vault.active_note_mut().map(|n| n.save_to_disk())
            };
            match res {
                Some(Ok(())) => {
                    let mut st = state.borrow_mut();
                    st.logger.record("INFO", "save", "Saved active note");
                    push_toast(&mut st, ToastSeverity::Success, "保存完了", "ノートを保存しました", "", "");
                    drop(st);
                    sync_vault_list(&ui, &state);
                    sync_active_note(&ui, &state, false);
                }
                Some(Err(err)) => {
                    let mut st = state.borrow_mut();
                    push_toast(&mut st, ToastSeverity::Error, "保存エラー", err, "", "");
                }
                None => {}
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_toggle_auto_save(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let next = !ui.get_auto_save_enabled();
            ui.set_auto_save_enabled(next);
            let mut st = state.borrow_mut();
            st.settings.auto_save_on_change = next;
            let _ = save_settings_atomic(&st.settings_path, &st.settings);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_undo_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let restored = {
                let mut st = state.borrow_mut();
                if let Some(rec) = st.vault.undo.undo() {
                    if let Some(note) = st.vault.active_note_mut() {
                        note.update_content(rec.before);
                        if ui.get_auto_save_enabled() && note.path.is_some() {
                            let _ = note.save_to_disk();
                        }
                    }
                    st.vault.rebuild_backlinks();
                    true
                } else {
                    false
                }
            };
            if restored {
                sync_vault_list(&ui, &state);
                sync_active_note(&ui, &state, true);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_redo_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let restored = {
                let mut st = state.borrow_mut();
                if let Some(rec) = st.vault.undo.redo() {
                    if let Some(note) = st.vault.active_note_mut() {
                        note.update_content(rec.after);
                        if ui.get_auto_save_enabled() && note.path.is_some() {
                            let _ = note.save_to_disk();
                        }
                    }
                    st.vault.rebuild_backlinks();
                    true
                } else {
                    false
                }
            };
            if restored {
                sync_vault_list(&ui, &state);
                sync_active_note(&ui, &state, true);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_vault_search_changed(move |q| {
            let Some(ui) = ui_weak.upgrade() else { return };
            state.borrow_mut().search_query = q.to_string();
            sync_vault_list(&ui, &state);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_note_selected(move |id| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let switched = {
                let mut st = state.borrow_mut();
                st.highlighted_block = None;
                st.vault.select_note_by_id(id.as_str())
            };
            if switched {
                state.borrow_mut().ignore_next_editor_scroll = true;
                ui.set_preview_scroll_y(0.0);
                ui.set_editor_scroll_y(0.0);
                sync_vault_list(&ui, &state);
                sync_active_note(&ui, &state, true);
                ui.set_preview_scroll_y(0.0);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_editor_text_changed(move |new_text| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let (changed, parse_now, wl_detect) = {
                let mut st = state.borrow_mut();
                if st.suppress_editor_change {
                    (false, false, None)
                } else {
                    let old_content = st
                        .vault
                        .active_note()
                        .map(|n| n.content.clone())
                        .unwrap_or_default();
                    let next_str = new_text.to_string();
                    if old_content != next_str {
                        let wl = detect_open_wikilink_prefix(&old_content, &next_str);
                        let now = Instant::now();
                        let should_coalesce = st
                            .last_edit_at
                            .is_some_and(|t| now.duration_since(t) < Duration::from_millis(800))
                            && st.vault.undo.can_undo();
                        if should_coalesce {
                            if let Some(prev) = st.vault.undo.undo() {
                                st.vault.undo.push("edit", prev.before, next_str.clone());
                            } else {
                                st.vault.undo.push("edit", old_content, next_str.clone());
                            }
                        } else {
                            st.vault.undo.push("edit", old_content, next_str.clone());
                        }
                        st.last_edit_at = Some(now);

                        let parse_now = st
                            .last_parse_at
                            .is_none_or(|t| now.duration_since(t) >= Duration::from_millis(120));
                        let note_id = st
                            .vault
                            .active_note()
                            .map(|n| n.id.clone())
                            .unwrap_or_default();
                        if let Some(note) = st.vault.active_note_mut() {
                            if parse_now {
                                note.update_content(next_str);
                            } else {
                                note.content = next_str;
                            }
                        }
                        if parse_now {
                            st.vault.update_backlinks_for_note(&note_id);
                            st.last_parse_at = Some(now);
                        }
                        (true, parse_now, wl)
                    } else {
                        (false, false, None)
                    }
                }
            };
            if changed {
                update_wikilink_autocomplete(&ui, &state, wl_detect);
                if ui.get_find_bar_open() {
                    recompute_find_matches(&ui, &state);
                }
                if parse_now {
                    state.borrow().preview_debounce_timer.stop();
                    sync_vault_list(&ui, &state);
                    sync_active_note(&ui, &state, false);
                } else {
                    let ui_weak2 = ui.as_weak();
                    let st_ref = state.borrow();
                    st_ref.preview_debounce_timer.start(
                        TimerMode::SingleShot,
                        Duration::from_millis(120),
                        move || {
                            let Some(ui) = ui_weak2.upgrade() else { return };
                            let Some(st_rc) = ACTIVE_MD_STATE
                                .with(|c| c.borrow().as_ref().and_then(|w| w.upgrade()))
                            else {
                                return;
                            };
                            {
                                let mut st = st_rc.borrow_mut();
                                let note_id = st
                                    .vault
                                    .active_note()
                                    .map(|n| n.id.clone())
                                    .unwrap_or_default();
                                if let Some(note) = st.vault.active_note_mut() {
                                    let content = note.content.clone();
                                    note.update_content(content);
                                }
                                st.vault.update_backlinks_for_note(&note_id);
                                st.last_parse_at = Some(Instant::now());
                            }
                            sync_vault_list(&ui, &st_rc);
                            sync_active_note(&ui, &st_rc, false);
                        },
                    );
                }
                schedule_debounced_auto_save(&ui, &state);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_task_checkbox_toggled(move |ordinal| {
            let Some(ui) = ui_weak.upgrade() else { return };
            if ordinal < 0 {
                return;
            }
            let updated = {
                let mut st = state.borrow_mut();
                let old = st
                    .vault
                    .active_note()
                    .map(|n| n.content.clone())
                    .unwrap_or_default();
                if let Some(next_md) = toggle_task_checkbox_in_source(&old, ordinal as usize) {
                    st.vault.undo.push("toggle-task", old, next_md.clone());
                    if let Some(note) = st.vault.active_note_mut() {
                        note.update_content(next_md);
                        if ui.get_auto_save_enabled() && note.path.is_some() {
                            let _ = note.save_to_disk();
                        }
                    }
                    st.vault.rebuild_backlinks();
                    true
                } else {
                    false
                }
            };
            if updated {
                sync_vault_list(&ui, &state);
                sync_active_note(&ui, &state, true);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_outline_clicked(move |target_block| {
            let Some(ui) = ui_weak.upgrade() else { return };
            if ui.get_view_mode() == 0 {
                ui.set_view_mode(1);
            }
            let target = target_block.max(0) as usize;
            let (scroll_y, editor_y) = {
                let mut st = state.borrow_mut();
                let prev = st.highlighted_block;
                st.highlighted_block = Some(target);
                if let Some(prev_idx) = prev
                    && prev_idx != target
                    && let Some(mut row) = st.preview_model.row_data(prev_idx)
                {
                    row.highlighted = false;
                    st.preview_model.set_row_data(prev_idx, row);
                }
                if let Some(mut row) = st.preview_model.row_data(target) {
                    row.highlighted = true;
                    st.preview_model.set_row_data(target, row);
                }
                let (py, ey) = st
                    .vault
                    .active_note()
                    .map(|n| {
                        let py = estimate_preview_y_px(&n.parsed.blocks, target);
                        let line = n
                            .parsed
                            .blocks
                            .get(target)
                            .map(|b| b.source_line)
                            .unwrap_or(0);
                        (py, line as f32 * 18.0)
                    })
                    .unwrap_or((0.0, 0.0));
                (py, ey)
            };
            state.borrow_mut().ignore_next_editor_scroll = true;
            ui.invoke_scroll_preview_to_y(scroll_y);
            ui.invoke_scroll_editor_to_y(editor_y);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_backlink_clicked(move |source_id| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let switched = {
                let mut st = state.borrow_mut();
                st.highlighted_block = None;
                st.vault.select_note_by_id(source_id.as_str())
                    || st.vault.select_note_by_title(source_id.as_str())
            };
            if switched {
                state.borrow_mut().ignore_next_editor_scroll = true;
                ui.set_preview_scroll_y(0.0);
                ui.set_editor_scroll_y(0.0);
                sync_vault_list(&ui, &state);
                sync_active_note(&ui, &state, true);
                ui.set_preview_scroll_y(0.0);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_reload_from_disk_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let res = {
                let mut st = state.borrow_mut();
                let res = st.vault.active_note_mut().map(|n| n.reload_from_disk());
                if matches!(res, Some(Ok(()))) {
                    st.vault.undo = ui_kit::undo_stack::UndoStack::new(64);
                    st.vault.rebuild_backlinks();
                }
                res
            };
            match res {
                Some(Ok(())) => {
                    sync_vault_list(&ui, &state);
                    sync_active_note(&ui, &state, true);
                    ui.set_status_text("Reloaded note from disk".into());
                }
                Some(Err(err)) => {
                    let mut st = state.borrow_mut();
                    push_toast(&mut st, ToastSeverity::Error, "読み込みエラー", err.clone(), "", "");
                    ui.set_status_text(format!("Failed to reload from disk: {err}").into());
                }
                None => {}
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_keep_local_overwrite_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let res = {
                let mut st = state.borrow_mut();
                st.vault.active_note_mut().map(|n| n.save_to_disk())
            };
            match res {
                Some(Ok(())) => {
                    sync_vault_list(&ui, &state);
                    sync_active_note(&ui, &state, false);
                    ui.set_status_text("Kept local edits and overwrote disk file".into());
                }
                Some(Err(err)) => {
                    let mut st = state.borrow_mut();
                    push_toast(&mut st, ToastSeverity::Error, "保存エラー", err.clone(), "", "");
                    ui.set_status_text(format!("Overwrite failed: {err}").into());
                }
                None => {}
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_open_command_palette(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            ui.set_command_query("".into());
            ui.set_command_selected_index(0);
            refresh_command_results(&state, "");
            ui.set_command_palette_open(true);
            ui.invoke_focus_command_palette();
        });
    }
    {
        let state = state.clone();
        ui.on_command_query_changed(move |q| {
            refresh_command_results(&state, q.as_str());
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_execute_command(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let cmd_id = if idx >= 0 {
                state
                    .borrow()
                    .command_model
                    .row_data(idx as usize)
                    .map(|r| r.id.to_string())
            } else {
                None
            };
            ui.set_command_palette_open(false);
            let mut opened_about = false;
            if let Some(id) = cmd_id {
                state.borrow_mut().commands.record_used(&id);
                refresh_command_results(&state, "");
                if let Some(note_id) = id.strip_prefix("open-note:") {
                    ui.invoke_note_selected(note_id.into());
                    ui.invoke_focus_root();
                    return;
                }
                match id.as_str() {
                    "new-note" => ui.invoke_new_note_clicked(),
                    "save-note" => ui.invoke_save_note_clicked(),
                    "mode-edit" => ui.set_view_mode(0),
                    "mode-split" => ui.set_view_mode(1),
                    "mode-preview" => ui.set_view_mode(2),
                    "format-bold" => ui.invoke_format_snippet_requested("bold".into()),
                    "format-italic" => ui.invoke_format_snippet_requested("italic".into()),
                    "toggle-sidebar" => ui.set_sidebar_open(!ui.get_sidebar_open()),
                    "toggle-theme" => {
                        let next = match ui.get_theme_label().as_str() {
                            "System" => "light",
                            "Light" => "dark",
                            _ => "system",
                        };
                        ui.invoke_set_theme(next.into());
                    }
                    "switch-lang" => {
                        let next = if ui.get_current_language().as_str() == "ja" { "en" } else { "ja" };
                        ui.invoke_switch_language(next.into());
                    }
                    "open-about" => {
                        ui.set_about_open(true);
                        opened_about = true;
                    }
                    _ => {}
                }
            }
            if !opened_about {
                ui.invoke_focus_root();
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_open_shortcuts(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let st = state.borrow();
                sync_shortcut_items(&st.commands, &st.shortcut_model);
            }
            ui.set_command_palette_open(false);
            ui.set_about_open(false);
            ui.set_shortcut_overlay_open(true);
            ui.invoke_focus_shortcut_overlay();
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_dismiss_overlays(move || {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_command_palette_open(false);
                ui.set_shortcut_overlay_open(false);
                ui.set_close_confirm_open(false);
                ui.set_delete_confirm_open(false);
                ui.set_diff_modal_open(false);
                ui.set_find_bar_open(false);
                ui.set_wikilink_popup_open(false);
                ui.set_about_open(false);
                ui.invoke_focus_root();
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_editor_scrolled(move |content_y, total_h, view_h| {
            let Some(ui) = ui_weak.upgrade() else { return };
            if !ui.get_sync_scroll_enabled() {
                return;
            }
            {
                let mut st = state.borrow_mut();
                if st.ignore_next_editor_scroll {
                    st.ignore_next_editor_scroll = false;
                    return;
                }
                if st.suppress_editor_change {
                    return;
                }
            }
            let max_ed = (total_h - view_h).max(1.0);
            let ratio = (-content_y / max_ed).clamp(0.0, 1.0);
            let total_preview_h = {
                let st = state.borrow();
                st.vault
                    .active_note()
                    .map(|n| estimate_preview_y_px(&n.parsed.blocks, n.parsed.blocks.len()))
                    .unwrap_or(0.0)
            };
            let max_preview = (total_preview_h - view_h).max(0.0);
            ui.invoke_scroll_preview_to_y(ratio * max_preview);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_find_query_changed(move |_q| {
            let Some(ui) = ui_weak.upgrade() else { return };
            recompute_find_matches(&ui, &state);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_find_step(move |delta| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let target_line = {
                let mut st = state.borrow_mut();
                if st.find_matches.is_empty() {
                    return;
                }
                let len = st.find_matches.len() as isize;
                let next = ((st.find_cursor as isize + delta as isize).rem_euclid(len)) as usize;
                st.find_cursor = next;
                let (byte_start, _) = st.find_matches[next];
                let line = st
                    .vault
                    .active_note()
                    .map(|n| {
                        let clamped = byte_start.min(n.content.len());
                        n.content[..clamped].bytes().filter(|&b| b == b'\n').count()
                    })
                    .unwrap_or(0);
                ui.set_find_status_text(format!("{} / {}", next + 1, st.find_matches.len()).into());
                line
            };
            ui.invoke_scroll_editor_to_y(target_line as f32 * 18.0);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_replace_one_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let replacement = ui.get_replace_query().to_string();
            let updated = {
                let mut st = state.borrow_mut();
                if st.find_matches.is_empty() {
                    false
                } else {
                    let cur = st.find_cursor.min(st.find_matches.len() - 1);
                    let (start, end) = st.find_matches[cur];
                    let old = st
                        .vault
                        .active_note()
                        .map(|n| n.content.clone())
                        .unwrap_or_default();
                    if start <= end && end <= old.len() && old.is_char_boundary(start) && old.is_char_boundary(end) {
                        let mut next = String::with_capacity(old.len() + replacement.len());
                        next.push_str(&old[..start]);
                        next.push_str(&replacement);
                        next.push_str(&old[end..]);
                        st.vault.undo.push("replace", old, next.clone());
                        let note_id = st
                            .vault
                            .active_note()
                            .map(|n| n.id.clone())
                            .unwrap_or_default();
                        if let Some(note) = st.vault.active_note_mut() {
                            note.update_content(next);
                        }
                        st.vault.update_backlinks_for_note(&note_id);
                        true
                    } else {
                        false
                    }
                }
            };
            if updated {
                sync_vault_list(&ui, &state);
                sync_active_note(&ui, &state, true);
                recompute_find_matches(&ui, &state);
                schedule_debounced_auto_save(&ui, &state);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_replace_all_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let replacement = ui.get_replace_query().to_string();
            let replaced_count = {
                let mut st = state.borrow_mut();
                if st.find_matches.is_empty() {
                    0
                } else {
                    let matches = st.find_matches.clone();
                    let old = st
                        .vault
                        .active_note()
                        .map(|n| n.content.clone())
                        .unwrap_or_default();
                    let mut next = String::with_capacity(old.len());
                    let mut last = 0usize;
                    let mut count = 0usize;
                    for (s, e) in matches {
                        if s >= last && e <= old.len() && old.is_char_boundary(s) && old.is_char_boundary(e) {
                            next.push_str(&old[last..s]);
                            next.push_str(&replacement);
                            last = e;
                            count += 1;
                        }
                    }
                    next.push_str(&old[last..]);
                    if count > 0 {
                        st.vault.undo.push("replace-all", old, next.clone());
                        let note_id = st
                            .vault
                            .active_note()
                            .map(|n| n.id.clone())
                            .unwrap_or_default();
                        if let Some(note) = st.vault.active_note_mut() {
                            note.update_content(next);
                        }
                        st.vault.update_backlinks_for_note(&note_id);
                        push_toast(
                            &mut st,
                            ToastSeverity::Success,
                            "Replace All",
                            format!("Replaced {count} occurrences"),
                            "",
                            "",
                        );
                    }
                    count
                }
            };
            if replaced_count > 0 {
                sync_vault_list(&ui, &state);
                sync_active_note(&ui, &state, true);
                recompute_find_matches(&ui, &state);
                schedule_debounced_auto_save(&ui, &state);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_close_find_bar(move || {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_find_bar_open(false);
                ui.set_replace_bar_open(false);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_tag_clicked(move |tag| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let query = format!("#{tag}");
            state.borrow_mut().search_query = query.clone();
            ui.set_vault_search_query(query.clone().into());
            ui.set_sidebar_open(true);
            sync_vault_list(&ui, &state);
            ui.set_status_text(format!("Filtered vault by {query}").into());
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_wikilink_candidate_selected(move |title| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let applied = {
                let mut st = state.borrow_mut();
                if let Some((start, end)) = st.wikilink_span.take() {
                    let old = st
                        .vault
                        .active_note()
                        .map(|n| n.content.clone())
                        .unwrap_or_default();
                    if start <= end && end <= old.len() && old.is_char_boundary(start) && old.is_char_boundary(end) {
                        let mut next = String::with_capacity(old.len() + title.len() + 4);
                        next.push_str(&old[..start]);
                        next.push_str("[[");
                        next.push_str(title.as_str());
                        next.push_str("]]");
                        next.push_str(&old[end..]);
                        st.vault.undo.push("wikilink-complete", old, next.clone());
                        let note_id = st
                            .vault
                            .active_note()
                            .map(|n| n.id.clone())
                            .unwrap_or_default();
                        if let Some(note) = st.vault.active_note_mut() {
                            note.update_content(next);
                        }
                        st.vault.update_backlinks_for_note(&note_id);
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            };
            ui.set_wikilink_popup_open(false);
            if applied {
                sync_vault_list(&ui, &state);
                sync_active_note(&ui, &state, true);
                schedule_debounced_auto_save(&ui, &state);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_copy_code_block(move |code| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            match st.clipboard.set_text(code.as_str()) {
                Ok(()) => {
                    push_toast(&mut st, ToastSeverity::Success, "Copied Code", "Code block copied to clipboard", "", "");
                    ui.set_status_text("Copied code block to clipboard".into());
                }
                Err(e) => push_toast(&mut st, ToastSeverity::Error, "Clipboard Error", e.to_string(), "", ""),
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_insert_image_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let tokio_opt = state.borrow().tokio_handle.clone();
            if let Some(handle) = tokio_opt {
                let ui_weak2 = ui.as_weak();
                let dialog = rfd::AsyncFileDialog::new()
                    .set_title("Insert Image into Vault")
                    .add_filter("Images", &["png", "jpg", "jpeg", "webp", "gif", "bmp"])
                    .set_parent(&ui.window().window_handle());
                handle.spawn(async move {
                    if let Some(file) = dialog.pick_file().await {
                        let path = file.path().to_path_buf();
                        let bytes_res = tokio::task::spawn_blocking(move || {
                            let ext = path
                                .extension()
                                .and_then(|e| e.to_str())
                                .unwrap_or("png")
                                .to_string();
                            let alt = path
                                .file_stem()
                                .and_then(|s| s.to_str())
                                .unwrap_or("image")
                                .to_string();
                            std::fs::read(&path)
                                .map(|b| (alt, ext, b))
                                .map_err(|e| e.to_string())
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()));
                        let _ = slint::invoke_from_event_loop(move || {
                            let Some(ui) = ui_weak2.upgrade() else { return };
                            let Some(st_rc) = ACTIVE_MD_STATE
                                .with(|c| c.borrow().as_ref().and_then(|w| w.upgrade()))
                            else {
                                return;
                            };
                            match bytes_res {
                                Ok((alt, ext, bytes)) => {
                                    insert_image_bytes_into_note(&ui, &st_rc, &alt, &ext, &bytes);
                                }
                                Err(err) => {
                                    let mut st = st_rc.borrow_mut();
                                    push_toast(&mut st, ToastSeverity::Error, "Insert Image Failed", err, "", "");
                                }
                            }
                        });
                    }
                });
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_paste_image_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let rgba_res = state.borrow().clipboard.get_rgba_image();
            match rgba_res {
                Ok((w, h, rgba)) => match encode_rgba_to_png(w as u32, h as u32, &rgba) {
                    Ok(png_bytes) => {
                        insert_image_bytes_into_note(&ui, &state, "pasted", "png", &png_bytes);
                    }
                    Err(err) => {
                        let mut st = state.borrow_mut();
                        push_toast(&mut st, ToastSeverity::Error, "PNG Encode Error", err, "", "");
                    }
                },
                Err(err) => {
                    let mut st = state.borrow_mut();
                    push_toast(
                        &mut st,
                        ToastSeverity::Warning,
                        "Paste Image",
                        format!("No image in clipboard ({err})"),
                        "",
                        "",
                    );
                }
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_open_diff_modal_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let diff_opt = {
                let st = state.borrow();
                let disk = st.vault.read_active_disk_content();
                let local = st.vault.active_note().map(|n| n.content.clone());
                match (disk, local) {
                    (Some(d), Some(l)) => Some(DiffModelState::compute(&d, &l)),
                    _ => None,
                }
            };
            if let Some(diff) = diff_opt {
                let unified: Vec<UnifiedDiffItem> = diff
                    .unified
                    .into_iter()
                    .map(|u| UnifiedDiffItem {
                        old_line: u.old_line.into(),
                        new_line: u.new_line.into(),
                        kind: u.kind.as_str().into(),
                        text: u.text.into(),
                    })
                    .collect();
                let split: Vec<SplitDiffItem> = diff
                    .split
                    .into_iter()
                    .map(|s| SplitDiffItem {
                        left_no: s.left_no.into(),
                        left_text: s.left_text.into(),
                        left_kind: s.left_kind.as_str().into(),
                        right_no: s.right_no.into(),
                        right_text: s.right_text.into(),
                        right_kind: s.right_kind.as_str().into(),
                    })
                    .collect();
                {
                    let st = state.borrow();
                    st.diff_unified_model.set_vec(unified);
                    st.diff_split_model.set_vec(split);
                }
                ui.set_diff_stats_text(
                    format!("+{} / -{} lines", diff.added_count, diff.removed_count).into(),
                );
                ui.set_diff_modal_open(true);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_close_diff_modal(move || {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_diff_modal_open(false);
                ui.invoke_focus_root();
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_note_context_action(move |note_id, action| {
            let Some(ui) = ui_weak.upgrade() else { return };
            match action.as_str() {
                "new" => ui.invoke_new_note_clicked(),
                "rename" => {
                    ui.invoke_note_selected(note_id);
                    ui.set_rename_draft(ui.get_active_note_title());
                    ui.set_rename_open(true);
                }
                "copy-path" => {
                    let path_text = {
                        let st = state.borrow();
                        st.vault
                            .notes
                            .iter()
                            .find(|n| n.id == note_id.as_str())
                            .map(|n| {
                                n.path
                                    .as_ref()
                                    .map(|p| p.display().to_string())
                                    .unwrap_or_else(|| format!("{}/{}", n.folder, n.title))
                            })
                    };
                    if let Some(text) = path_text {
                        let mut st = state.borrow_mut();
                        let _ = st.clipboard.set_text(&text);
                        push_toast(&mut st, ToastSeverity::Success, "Copied Path", text, "", "");
                    }
                }
                "delete" => {
                    ui.invoke_note_selected(note_id);
                    ui.invoke_delete_note_clicked();
                }
                _ => {}
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_open_recent_vault(move |dir_str| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let path = PathBuf::from(dir_str.as_str());
            if !path.exists() {
                let mut st = state.borrow_mut();
                push_toast(
                    &mut st,
                    ToastSeverity::Warning,
                    "Vault Not Found",
                    format!("Recent vault directory not found: {}", path.display()),
                    "",
                    "",
                );
                return;
            }
            open_vault_dir(&ui, &state, path);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_close_confirm_discard(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            ui.set_close_confirm_open(false);
            state.borrow_mut().force_close = true;
            persist_layout_settings(&ui, &state);
            let _ = ui.hide();
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_close_confirm_cancel(move || {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_close_confirm_open(false);
                ui.invoke_focus_root();
            }
        });
    }
    {
        let state = state.clone();
        ui.on_pane_layout_changed(move |key, width_px| {
            let mut st = state.borrow_mut();
            let (min_px, max_px) = match key.as_str() {
                "left" => (160.0, 440.0),
                "right" => (180.0, 480.0),
                _ => (160.0, 480.0),
            };
            st.settings
                .set_pane_width(key.as_str(), width_px, min_px, max_px);
            let _ = save_settings_atomic(&st.settings_path, &st.settings);
        });
    }
    {
        let state = state.clone();
        ui.on_toast_dismissed(move |id| {
            let mut st = state.borrow_mut();
            st.toasts.dismiss_active(id as u64);
            sync_toasts(&st);
            if !st.toasts.has_active() {
                st.toast_timer.stop();
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_toast_action_clicked(move |id, token| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let restored = {
                let mut st = state.borrow_mut();
                st.toasts.dismiss_active(id as u64);
                sync_toasts(&st);
                if !st.toasts.has_active() {
                    st.toast_timer.stop();
                }
                if token.as_str() == "restore-note" {
                    let ok = st.vault.restore_deleted_note();
                    if ok {
                        st.highlighted_block = None;
                        st.commands = build_command_registry(&st.vault);
                    }
                    ok
                } else {
                    false
                }
            };
            if restored {
                ui.set_preview_scroll_y(0.0);
                sync_vault_list(&ui, &state);
                sync_active_note(&ui, &state, true);
                refresh_command_results(&state, "");
            }
        });
    }
    {
        let state = state.clone();
        ui.on_toast_hover_changed(move |paused| {
            state.borrow_mut().toasts.set_paused(paused);
        });
    }
}

fn sync_shortcut_items(commands: &CommandRegistry, model: &Rc<VecModel<ShortcutRowItem>>) {
    let mut rows = Vec::new();
    for (cat, entries) in commands.grouped_shortcuts() {
        for e in entries {
            rows.push(ShortcutRowItem {
                category: cat.clone().into(),
                title: e.title.into(),
                shortcut: e.shortcut.into(),
            });
        }
    }
    model.set_vec(rows);
}

fn persist_layout_settings(ui: &MdStudioWindow, state: &Rc<RefCell<ControllerState>>) {
    let sf = ui.window().scale_factor().max(0.5);
    let phys = ui.window().size();
    let mut st = state.borrow_mut();
    st.settings
        .set_window_size(phys.width as f32 / sf, phys.height as f32 / sf);
    st.settings
        .set_pane_width("left", ui.get_left_pane_width(), 160.0, 440.0);
    st.settings
        .set_pane_width("right", ui.get_right_pane_width(), 180.0, 480.0);
    let _ = save_settings_atomic(&st.settings_path, &st.settings);
}

fn open_vault_dir(ui: &MdStudioWindow, state: &Rc<RefCell<ControllerState>>, dir: PathBuf) {
    let dir_str = dir.display().to_string();
    match VaultState::load_directory(dir) {
        Ok(vault) => {
            {
                let mut st = state.borrow_mut();
                st.commands = build_command_registry(&vault);
                st.vault = vault;
                st.highlighted_block = None;
                st.search_query.clear();
                st.settings.record_recent_file(&dir_str);
                let _ = save_settings_atomic(&st.settings_path, &st.settings);
            }
            ui.set_vault_search_query("".into());
            sync_recent_vaults(state);
            sync_vault_list(ui, state);
            sync_active_note(ui, state, true);
            refresh_command_results(state, "");
        }
        Err(err) => {
            let mut st = state.borrow_mut();
            push_toast(&mut st, ToastSeverity::Warning, "Open Vault", err, "", "");
        }
    }
}

fn execute_delete_active_note(ui: &MdStudioWindow, state: &Rc<RefCell<ControllerState>>) {
    let deleted_title = {
        let mut st = state.borrow_mut();
        let res = st.vault.delete_active_note();
        if let Some(ref title) = res {
            st.highlighted_block = None;
            st.commands = build_command_registry(&st.vault);
            push_toast(
                &mut st,
                ToastSeverity::Warning,
                "ノートを削除しました",
                format!("「{title}」を削除しました"),
                "元に戻す",
                "restore-note",
            );
        }
        res
    };
    if deleted_title.is_some() {
        ui.set_preview_scroll_y(0.0);
        sync_vault_list(ui, state);
        sync_active_note(ui, state, true);
        refresh_command_results(state, "");
    }
}

fn schedule_debounced_auto_save(ui: &MdStudioWindow, state: &Rc<RefCell<ControllerState>>) {
    if !ui.get_auto_save_enabled() {
        return;
    }
    let has_path = state
        .borrow()
        .vault
        .active_note()
        .is_some_and(|n| n.path.is_some());
    if !has_path {
        return;
    }
    let ui_weak = ui.as_weak();
    state.borrow().auto_save_timer.start(
        TimerMode::SingleShot,
        Duration::from_millis(1_000),
        move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            if !ui.get_auto_save_enabled() {
                return;
            }
            let Some(st_rc) =
                ACTIVE_MD_STATE.with(|c| c.borrow().as_ref().and_then(|w| w.upgrade()))
            else {
                return;
            };
            let saved = {
                let mut st = st_rc.borrow_mut();
                st.vault
                    .active_note_mut()
                    .filter(|n| n.path.is_some() && n.is_dirty())
                    .map(|n| n.save_to_disk())
            };
            if matches!(saved, Some(Ok(()))) {
                sync_vault_list(&ui, &st_rc);
                sync_active_note(&ui, &st_rc, false);
            }
        },
    );
}

fn sync_vault_list(ui: &MdStudioWindow, state: &Rc<RefCell<ControllerState>>) {
    let st = state.borrow();
    let tree_rows = st
        .vault
        .build_folder_tree(&st.search_query, &st.collapsed_folders);
    let rows: Vec<NoteListItem> = tree_rows
        .into_iter()
        .map(|r| NoteListItem {
            id: r.id.into(),
            title: r.title.into(),
            folder: r.folder.into(),
            is_folder: r.is_folder,
            depth: r.depth,
            expanded: r.expanded,
            dirty: r.dirty,
            selected: r.selected,
            meta: r.meta.into(),
            snippet: r.snippet.into(),
        })
        .collect();
    st.note_model.set_vec(rows);
    let vault_label = st
        .vault
        .root_dir
        .as_ref()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .map(|n| format!("Vault: {n}"))
        .unwrap_or_else(|| format!("Sample Vault ({})", st.vault.notes.len()));
    ui.set_vault_label(vault_label.into());
}

fn sync_active_note(
    ui: &MdStudioWindow,
    state: &Rc<RefCell<ControllerState>>,
    sync_editor_text: bool,
) {
    let (
        title,
        dirty,
        conflict,
        content,
        stats_text,
        can_undo,
        can_redo,
        frontmatter,
        outline,
        backlinks,
        tags,
    ) = {
        let st = state.borrow();
        let Some(note) = st.vault.active_note() else {
            return;
        };
        let s = &note.parsed.stats;
        let stats_text = format!(
            "{} 行 · {} 文字 (日本語 {}) · 約{}分",
            s.lines, s.chars, s.jp_chars, s.reading_minutes
        );
        let frontmatter: Vec<FrontmatterItem> = note
            .parsed
            .frontmatter
            .iter()
            .map(|(k, v)| FrontmatterItem {
                key: k.clone().into(),
                val: v.clone().into(),
            })
            .collect();
        let outline: Vec<OutlineItemView> = note
            .parsed
            .outline
            .iter()
            .map(|h| OutlineItemView {
                level: h.level as i32,
                text: h.text.clone().into(),
                target_block: h.target_block_index as i32,
            })
            .collect();
        let backlinks: Vec<BacklinkItemView> = st
            .vault
            .backlinks_for_active()
            .into_iter()
            .map(|b| BacklinkItemView {
                source_id: b.source_note_id.into(),
                source_title: b.source_title.into(),
                snippet: b.snippet.into(),
            })
            .collect();
        let tags: Vec<SharedString> = note.parsed.tags.iter().map(SharedString::from).collect();
        (
            note.title.clone(),
            note.is_dirty(),
            note.external_conflict,
            note.content.clone(),
            stats_text,
            st.vault.undo.can_undo(),
            st.vault.undo.can_redo(),
            frontmatter,
            outline,
            backlinks,
            tags,
        )
    };

    ui.set_active_note_title(title.into());
    ui.set_active_note_dirty(dirty);
    ui.set_external_conflict(conflict);
    ui.set_stats_text(stats_text.into());
    ui.set_can_undo(can_undo);
    ui.set_can_redo(can_redo);

    if sync_editor_text {
        state.borrow_mut().suppress_editor_change = true;
        ui.set_editor_text(content.into());
        state.borrow_mut().suppress_editor_change = false;
    }

    {
        let st = state.borrow();
        st.frontmatter_model.set_vec(frontmatter);
        st.outline_model.set_vec(outline);
        st.backlink_model.set_vec(backlinks);
        st.tags_model.set_vec(tags);
    }
    sync_preview_blocks(state);
}

fn estimate_preview_y_px(blocks: &[crate::markdown::PreviewBlock], target_idx: usize) -> f32 {
    let mut y = 0.0f32;
    for blk in blocks.iter().take(target_idx) {
        y += match blk.kind {
            PreviewBlockKind::Heading1 => 46.0,
            PreviewBlockKind::Heading2 => 38.0,
            PreviewBlockKind::Heading3 => 28.0,
            PreviewBlockKind::CodeBlock => {
                let lines = blk.text.lines().count().max(1) as f32;
                36.0 + lines * 16.0
            }
            PreviewBlockKind::Blockquote => {
                let lines = blk.text.lines().count().max(1) as f32;
                28.0 + lines * 18.0
            }
            PreviewBlockKind::TableHeader | PreviewBlockKind::TableRow => 34.0,
            PreviewBlockKind::ThematicBreak => 12.0,
            PreviewBlockKind::Image => 180.0,
            PreviewBlockKind::Paragraph | PreviewBlockKind::ListItem | PreviewBlockKind::TaskItem => {
                let wrapped = (blk.text.chars().count() / 56 + 1) as f32;
                12.0 + wrapped * 18.0
            }
        };
    }
    y
}

fn sync_preview_blocks(state: &Rc<RefCell<ControllerState>>) {
    let st = state.borrow();
    let Some(note) = st.vault.active_note() else {
        return;
    };
    let hl = st.highlighted_block;
    let blocks: Vec<PreviewBlockView> = note
        .parsed
        .blocks
        .iter()
        .map(|b| {
            let (styled_text, has_styled) = match b.kind {
                PreviewBlockKind::Paragraph
                | PreviewBlockKind::Blockquote
                | PreviewBlockKind::ListItem => match StyledText::from_markdown(&b.inline_markdown) {
                    Ok(st_text) => (st_text, true),
                    Err(_) => (StyledText::default(), false),
                },
                _ => (StyledText::default(), false),
            };
            let cells_rc = ModelRc::from(Rc::new(VecModel::from(
                b.cells
                    .iter()
                    .map(SharedString::from)
                    .collect::<Vec<_>>(),
            )));
            let (image_source, has_image) = if b.kind == PreviewBlockKind::Image {
                let candidate = PathBuf::from(&b.meta);
                let resolved = if candidate.is_absolute() {
                    candidate
                } else if let Some(ref root) = st.vault.root_dir {
                    root.join(&b.meta)
                } else {
                    candidate
                };
                match Image::load_from_path(&resolved) {
                    Ok(img) => (img, true),
                    Err(_) => (Image::default(), false),
                }
            } else {
                (Image::default(), false)
            };
            PreviewBlockView {
                kind: b.kind.as_str().into(),
                text: b.text.clone().into(),
                styled_text,
                has_styled,
                meta: b.meta.clone().into(),
                cells: cells_rc,
                depth: b.depth as i32,
                image_source,
                has_image,
                checked: b.checked,
                task_ordinal: b.task_ordinal,
                highlighted: hl == Some(b.block_index),
            }
        })
        .collect();
    st.preview_model.set_vec(blocks);
}

fn sync_recent_vaults(state: &Rc<RefCell<ControllerState>>) {
    let st = state.borrow();
    let items: Vec<SharedString> = st
        .settings
        .recent_files
        .iter()
        .map(SharedString::from)
        .collect();
    st.recent_vaults_model.set_vec(items);
}

fn recompute_find_matches(ui: &MdStudioWindow, state: &Rc<RefCell<ControllerState>>) {
    let query = ui.get_find_query().to_string();
    let status = {
        let mut st = state.borrow_mut();
        let mut found = Vec::new();
        if !query.is_empty()
            && let Some(note) = st.vault.active_note()
        {
            let content = &note.content;
            let hay_lc = content.to_lowercase();
            let q_lc = query.to_lowercase();
            if hay_lc.len() == content.len() {
                let mut offset = 0usize;
                while let Some(pos) = hay_lc[offset..].find(&q_lc) {
                    let abs = offset + pos;
                    found.push((abs, abs + q_lc.len()));
                    offset = abs + q_lc.len().max(1);
                }
            } else {
                let mut offset = 0usize;
                while let Some(pos) = content[offset..].find(&query) {
                    let abs = offset + pos;
                    found.push((abs, abs + query.len()));
                    offset = abs + query.len().max(1);
                }
            }
        }
        st.find_matches = found;
        st.find_cursor = 0;
        if st.find_matches.is_empty() {
            "0 / 0".to_string()
        } else {
            format!("1 / {}", st.find_matches.len())
        }
    };
    ui.set_find_status_text(status.into());
}

fn detect_open_wikilink_prefix(old: &str, new: &str) -> Option<(usize, usize, String)> {
    let ob = old.as_bytes();
    let nb = new.as_bytes();
    let mut prefix = 0usize;
    let min_len = ob.len().min(nb.len());
    while prefix < min_len && ob[prefix] == nb[prefix] {
        prefix += 1;
    }
    let mut suffix = 0usize;
    while suffix < (min_len - prefix)
        && ob[ob.len() - 1 - suffix] == nb[nb.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let mut edit_end = nb.len().saturating_sub(suffix);
    while edit_end < new.len() && !new.is_char_boundary(edit_end) {
        edit_end += 1;
    }
    let before = &new[..edit_end];
    let line_start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let line_slice = &before[line_start..];
    let open_rel = line_slice.rfind("[[")?;
    let after_open = &line_slice[open_rel + 2..];
    if after_open.contains("]]") || after_open.contains('\n') {
        return None;
    }
    Some((line_start + open_rel, edit_end, after_open.to_string()))
}

fn update_wikilink_autocomplete(
    ui: &MdStudioWindow,
    state: &Rc<RefCell<ControllerState>>,
    detected: Option<(usize, usize, String)>,
) {
    let Some((start, end, prefix)) = detected else {
        state.borrow_mut().wikilink_span = None;
        ui.set_wikilink_popup_open(false);
        return;
    };
    let q_lc = prefix.to_lowercase();
    let cands: Vec<SharedString> = {
        let mut st = state.borrow_mut();
        st.wikilink_span = Some((start, end));
        st.vault
            .notes
            .iter()
            .filter(|n| q_lc.is_empty() || n.title.to_lowercase().contains(&q_lc))
            .take(6)
            .map(|n| SharedString::from(&n.title))
            .collect()
    };
    let open = !cands.is_empty();
    state.borrow().wikilink_candidates_model.set_vec(cands);
    ui.set_wikilink_popup_open(open);
}

fn encode_rgba_to_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut buf, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(rgba).map_err(|e| e.to_string())?;
    }
    Ok(buf)
}

fn insert_image_bytes_into_note(
    ui: &MdStudioWindow,
    state: &Rc<RefCell<ControllerState>>,
    alt: &str,
    ext: &str,
    bytes: &[u8],
) {
    let save_res = state.borrow().vault.save_asset_bytes(ext, bytes);
    match save_res {
        Ok((rel_path, _full)) => {
            {
                let mut st = state.borrow_mut();
                let old = st
                    .vault
                    .active_note()
                    .map(|n| n.content.clone())
                    .unwrap_or_default();
                let mut next = old.clone();
                if !next.ends_with('\n') && !next.is_empty() {
                    next.push('\n');
                }
                next.push_str(&format!("\n![{alt}]({rel_path})\n"));
                st.vault.undo.push("insert-image", old, next.clone());
                let note_id = st
                    .vault
                    .active_note()
                    .map(|n| n.id.clone())
                    .unwrap_or_default();
                if let Some(note) = st.vault.active_note_mut() {
                    note.update_content(next);
                }
                st.vault.update_backlinks_for_note(&note_id);
                push_toast(
                    &mut st,
                    ToastSeverity::Success,
                    "Image Inserted",
                    format!("Saved to {rel_path}"),
                    "",
                    "",
                );
            }
            sync_vault_list(ui, state);
            sync_active_note(ui, state, true);
            schedule_debounced_auto_save(ui, state);
        }
        Err(err) => {
            let mut st = state.borrow_mut();
            push_toast(&mut st, ToastSeverity::Error, "Save Asset Failed", err, "", "");
        }
    }
}

fn refresh_command_results(state: &Rc<RefCell<ControllerState>>, query: &str) {
    let mut st = state.borrow_mut();
    let matches = st.commands.search(query);
    st.command_ids = matches.iter().map(|c| c.id.clone()).collect();
    let rows: Vec<CommandPaletteItem> = matches
        .into_iter()
        .map(|c| CommandPaletteItem {
            id: c.id.into(),
            title: c.title.into(),
            category: c.category.into(),
            shortcut: c.shortcut.into(),
            description: c.description.into(),
        })
        .collect();
    st.command_model.set_vec(rows);
}

fn apply_language(
    ui: &MdStudioWindow,
    state: &Rc<RefCell<ControllerState>>,
    lang: &str,
    persist: bool,
) {
    let normalized = if lang == "en" { "en" } else { "ja" };
    let _ = slint::select_bundled_translation(normalized);
    crate::UiI18n::get(ui).set_lang(normalized.into());
    let mut st = state.borrow_mut();
    st.settings.language = normalized.to_string();
    ui.set_current_language(normalized.into());
    if persist {
        let _ = save_settings_atomic(&st.settings_path, &st.settings);
    }
}

fn apply_theme(
    ui: &MdStudioWindow,
    state: &Rc<RefCell<ControllerState>>,
    mode: ThemeMode,
    persist: bool,
) {
    let mode_str = match mode {
        ThemeMode::System => "system",
        ThemeMode::Light => "light",
        ThemeMode::Dark => "dark",
    };
    ui.invoke_apply_color_scheme(mode_str.into());
    ui.set_theme_label(mode.label().into());
    let mut st = state.borrow_mut();
    st.settings.theme = mode;
    if persist {
        let _ = save_settings_atomic(&st.settings_path, &st.settings);
    }
}

fn push_toast(
    st: &mut ControllerState,
    severity: ToastSeverity,
    title: impl Into<String>,
    message: impl Into<String>,
    action_label: impl Into<String>,
    undo_token: impl Into<String>,
) {
    st.toasts
        .push(severity, title, message, action_label, undo_token);
    sync_toasts(st);
    if !st.toast_timer.running() {
        st.toast_timer
            .start(TimerMode::Repeated, Duration::from_millis(500), move || {
                let Some(st_rc) =
                    ACTIVE_MD_STATE.with(|c| c.borrow().as_ref().and_then(|w| w.upgrade()))
                else {
                    return;
                };
                let mut st = st_rc.borrow_mut();
                if st.toasts.tick(500) {
                    sync_toasts(&st);
                }
                if !st.toasts.has_active() {
                    st.toast_timer.stop();
                }
            });
    }
}

fn sync_toasts(st: &ControllerState) {
    let rows: Vec<ToastItemData> = st
        .toasts
        .active_toasts()
        .iter()
        .map(|t| ToastItemData {
            id: t.id as i32,
            severity: t.severity.as_str().into(),
            title: t.title.clone().into(),
            message: t.message.clone().into(),
            action_label: t.action_label.clone().into(),
            undo_token: t.undo_token.clone().into(),
            seq_label: format!("#{}", t.id).into(),
        })
        .collect();
    st.toast_model.set_vec(rows);
}

#[cfg(target_os = "linux")]
pub fn read_process_rss_mib() -> Option<f64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kb: f64 = rest.split_whitespace().next()?.parse().ok()?;
            return Some(kb / 1024.0);
        }
    }
    None
}

#[cfg(not(target_os = "linux"))]
pub fn read_process_rss_mib() -> Option<f64> {
    None
}
