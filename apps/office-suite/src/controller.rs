use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::{Rc, Weak};

use app_core::settings::{
    AppSettings, ThemeMode, default_monospace_font_family, load_settings, save_settings_atomic,
};
use desktop_integration::diagnostics::DiagnosticLogger;
use slint::{
    CloseRequestResponse, Color, ComponentHandle, Global, LogicalSize, Model, ModelNotify, ModelRc,
    ModelTracker, SharedString, VecModel,
};
use ui_kit::command_registry::{CommandEntry, CommandRegistry};
use ui_kit::undo_stack::UndoStack;

use crate::calc::{CalcSheet, CellCoord, CellValue, SheetCell, col_index_to_letters};
use crate::pdf_export::{export_slides_pdf_bytes, export_writer_pdf_bytes};
use crate::slides::{SlideDeck, SlideElementKind};
use crate::writer::{BlockKind, TextAlign, WriterDocument};
use crate::{
    BarChartItem, CalcCellItem, CalcHeaderItem, CalcRowItem, CommandPaletteItem,
    OfficeSuiteWindow, ShortcutRowItem, SlideElementItem, SlideThumbItem, UiTokens,
    WriterBlockItem,
};

thread_local! {
    static ACTIVE_OFFICE_STATE: RefCell<Option<Weak<RefCell<OfficeState>>>> = const { RefCell::new(None) };
}

pub struct OfficeSuiteServices {
    pub settings_path: PathBuf,
    pub logger: DiagnosticLogger,
    pub tokio_handle: Option<tokio::runtime::Handle>,
}

#[derive(Debug, Clone)]
enum OfficeAction {
    Writer(WriterDocument),
    CalcCell {
        coord: CellCoord,
        cell: Option<SheetCell>,
    },
    Slides(SlideDeck),
}

#[derive(Debug, Clone)]
enum SlideDragKind {
    Move { orig_x: f32, orig_y: f32 },
    Resize { orig_w: f32, orig_h: f32 },
}

#[derive(Debug, Clone)]
struct SlideDragSession {
    elem_id: u64,
    start_sx: f32,
    start_sy: f32,
    kind: SlideDragKind,
    before_deck: SlideDeck,
    changed: bool,
}

struct LazyCalcRowModel {
    sheet: Rc<RefCell<CalcSheet>>,
    selected: Rc<RefCell<CellCoord>>,
    notify: ModelNotify,
}

impl LazyCalcRowModel {
    fn new(sheet: Rc<RefCell<CalcSheet>>, selected: Rc<RefCell<CellCoord>>) -> Self {
        Self {
            sheet,
            selected,
            notify: ModelNotify::default(),
        }
    }

    fn reset(&self) {
        self.notify.reset();
    }

    fn row_changed(&self, row: usize) {
        self.notify.row_changed(row);
    }
}

impl Model for LazyCalcRowModel {
    type Data = CalcRowItem;

    fn row_count(&self) -> usize {
        self.sheet.borrow().rows
    }

    fn row_data(&self, row: usize) -> Option<Self::Data> {
        let sheet = self.sheet.borrow();
        if row >= sheet.rows {
            return None;
        }
        let sel = *self.selected.borrow();
        let mut cells = Vec::with_capacity(sheet.cols);
        for c in 0..sheet.cols {
            let coord = CellCoord { row, col: c };
            let cell_opt = sheet.get_cell(coord);
            let text = cell_opt.map(|cell| cell.display_text()).unwrap_or_default();
            let bold = cell_opt.map(|cell| cell.bold).unwrap_or(false);
            let is_formula = cell_opt
                .map(|cell| cell.raw.trim_start().starts_with('='))
                .unwrap_or(false);
            let is_error = cell_opt
                .map(|cell| matches!(cell.value, CellValue::Error(_)))
                .unwrap_or(false);
            cells.push(CalcCellItem {
                col_idx: c as i32,
                text: text.into(),
                bold,
                is_formula,
                is_error,
                selected: sel == coord,
            });
        }
        Some(CalcRowItem {
            row_idx: row as i32,
            row_label: format!("{}", row + 1).into(),
            cells: ModelRc::new(VecModel::from(cells)),
        })
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }
}

struct OfficeState {
    settings: AppSettings,
    settings_path: PathBuf,
    logger: DiagnosticLogger,
    tokio_handle: Option<tokio::runtime::Handle>,
    writer: WriterDocument,
    writer_selected: usize,
    writer_blocks_model: Rc<VecModel<WriterBlockItem>>,
    calc_sheet: Rc<RefCell<CalcSheet>>,
    calc_selected: Rc<RefCell<CellCoord>>,
    calc_model: Rc<LazyCalcRowModel>,
    slides: SlideDeck,
    active_slide: usize,
    selected_elem_id: Option<u64>,
    slide_elements_model: Rc<VecModel<SlideElementItem>>,
    slide_drag: Option<SlideDragSession>,
    undo: UndoStack<OfficeAction>,
    commands: CommandRegistry,
    suppress_text_sync: bool,
    is_dirty: bool,
    force_close: bool,
}

pub struct OfficeSuiteController {
    state: Rc<RefCell<OfficeState>>,
}

impl OfficeSuiteController {
    pub fn attach(ui: &OfficeSuiteWindow, services: OfficeSuiteServices) -> Rc<Self> {
        let (settings, _warn) = load_settings(&services.settings_path);
        let dark = matches!(settings.theme, ThemeMode::Dark);
        ui.set_dark_mode(dark);
        ui.invoke_apply_color_scheme(dark);
        let _ = slint::select_bundled_translation("ja");

        let calc_sheet = Rc::new(RefCell::new(CalcSheet::sample_financial_sheet()));
        let calc_selected = Rc::new(RefCell::new(CellCoord { row: 7, col: 5 }));
        let calc_model = Rc::new(LazyCalcRowModel::new(
            calc_sheet.clone(),
            calc_selected.clone(),
        ));

        let mut commands = CommandRegistry::new();
        for (id, title, cat, shortcut, desc) in [
            ("mode-writer", "Switch to Writer (Document)", "Mode", "", "Rich-block A4 editor + PDF export"),
            ("mode-calc", "Switch to Calc (Spreadsheet)", "Mode", "", "2D formula engine + XLSX + live chart"),
            ("mode-slides", "Switch to Slides (Presentation)", "Mode", "", "16:9 free-placement canvas + F5 show"),
            ("export-pdf", "Export Active Document to PDF", "File", "", "Pure-Rust pdf-writer export"),
            ("export-xlsx", "Export Calc Sheet to XLSX", "File", "", "Pure-Rust rust_xlsxwriter export"),
            ("present", "Start Slide Presentation", "Slides", "F5", "Full-window slideshow mode"),
            ("undo", "Undo Last Action", "Edit", "Ctrl+Z", "Revert last edit"),
            ("redo", "Redo Action", "Edit", "Ctrl+Y", "Re-apply undone edit"),
            ("toggle-theme", "Toggle Light / Dark Theme", "View", "", "Switch color scheme"),
            ("toggle-locale", "Switch Language (JA / EN)", "View", "", "Toggle Slint @tr locale"),
            ("about", "About & Slint License", "Help", "", "Show attribution modal"),
        ] {
            commands.register(CommandEntry::new(id, title, cat, shortcut, [title, desc], desc));
        }

        let slides = SlideDeck::sample_deck();
        let first_elem = slides.slides[0].elements.first().map(|e| e.id);
        let writer_blocks_model = Rc::new(VecModel::default());
        let slide_elements_model = Rc::new(VecModel::default());

        UiTokens::get(ui).set_font_mono(default_monospace_font_family().into());
        ui.set_writer_inspector_width(settings.pane_width_or("writer-inspector", 320.0, 220.0, 520.0));
        ui.set_calc_chart_width(settings.pane_width_or("calc-chart", 310.0, 200.0, 520.0));
        ui.set_slides_thumbs_width(settings.pane_width_or("slides-thumbs", 210.0, 150.0, 360.0));
        ui.set_slides_inspector_width(settings.pane_width_or("slides-inspector", 268.0, 200.0, 460.0));
        Self::sync_shortcut_items(ui, &commands);

        let state = Rc::new(RefCell::new(OfficeState {
            settings,
            settings_path: services.settings_path,
            logger: services.logger,
            tokio_handle: services.tokio_handle,
            writer: WriterDocument::sample_bilingual(),
            writer_selected: 0,
            writer_blocks_model: writer_blocks_model.clone(),
            calc_sheet,
            calc_selected,
            calc_model: calc_model.clone(),
            slides,
            active_slide: 0,
            selected_elem_id: first_elem,
            slide_elements_model: slide_elements_model.clone(),
            slide_drag: None,
            undo: UndoStack::new(128),
            commands,
            suppress_text_sync: false,
            is_dirty: false,
            force_close: false,
        }));

        ACTIVE_OFFICE_STATE.with(|slot| {
            *slot.borrow_mut() = Some(Rc::downgrade(&state));
        });

        ui.set_writer_blocks(ModelRc::from(writer_blocks_model));
        ui.set_calc_rows(ModelRc::from(calc_model));
        ui.set_slide_elements(ModelRc::from(slide_elements_model));

        Self::wire_callbacks(ui, &state);
        Self::refresh_commands(ui, &state, "");
        Self::sync_writer(ui, &state);
        Self::sync_calc(ui, &state);
        Self::sync_slides(ui, &state);
        Self::sync_undo_flags(ui, &state.borrow());

        Rc::new(Self { state })
    }

    pub fn restore_window_size(&self, ui: &OfficeSuiteWindow) {
        let st = self.state.borrow();
        ui.window()
            .set_size(LogicalSize::new(st.settings.window_width, st.settings.window_height));
    }

    pub fn has_unsaved_changes(&self) -> bool {
        let st = self.state.borrow();
        st.is_dirty || st.undo.can_undo()
    }

    pub fn request_close(&self, ui: &OfficeSuiteWindow) -> CloseRequestResponse {
        let should_prompt = !self.state.borrow().force_close && self.has_unsaved_changes();
        if should_prompt {
            ui.set_close_confirm_open(true);
            ui.invoke_focus_close_confirm();
            CloseRequestResponse::KeepWindowShown
        } else {
            Self::persist_layout_settings(ui, &self.state);
            CloseRequestResponse::HideWindow
        }
    }

    fn sync_shortcut_items(ui: &OfficeSuiteWindow, commands: &CommandRegistry) {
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
        ui.set_shortcut_items(ModelRc::from(Rc::new(VecModel::from(rows))));
    }

    fn persist_layout_settings(ui: &OfficeSuiteWindow, state: &Rc<RefCell<OfficeState>>) {
        let sf = ui.window().scale_factor().max(0.5);
        let phys = ui.window().size();
        let mut st = state.borrow_mut();
        st.settings
            .set_window_size(phys.width as f32 / sf, phys.height as f32 / sf);
        st.settings.set_pane_width(
            "writer-inspector",
            ui.get_writer_inspector_width(),
            220.0,
            520.0,
        );
        st.settings
            .set_pane_width("calc-chart", ui.get_calc_chart_width(), 200.0, 520.0);
        st.settings
            .set_pane_width("slides-thumbs", ui.get_slides_thumbs_width(), 150.0, 360.0);
        st.settings.set_pane_width(
            "slides-inspector",
            ui.get_slides_inspector_width(),
            200.0,
            460.0,
        );
        let _ = save_settings_atomic(&st.settings_path, &st.settings);
    }

    pub fn set_theme_direct(&self, ui: &OfficeSuiteWindow, mode: ThemeMode) {
        let dark = matches!(mode, ThemeMode::Dark);
        self.state.borrow_mut().settings.theme = mode;
        ui.set_dark_mode(dark);
        ui.invoke_apply_color_scheme(dark);
    }

    pub fn set_mode_direct(&self, ui: &OfficeSuiteWindow, mode: &str) {
        ui.set_active_mode(mode.into());
        match mode {
            "writer" => Self::sync_writer(ui, &self.state),
            "calc" => Self::sync_calc(ui, &self.state),
            "slides" => Self::sync_slides(ui, &self.state),
            _ => {}
        }
    }

    pub fn step_probe_calc(&self, ui: &OfficeSuiteWindow, tick: usize) {
        {
            let st = self.state.borrow();
            let mut sheet = st.calc_sheet.borrow_mut();
            let new_val = 12500.0 + ((tick % 20) as f64) * 350.0;
            sheet.set_cell_input(CellCoord { row: 1, col: 1 }, format!("{new_val:.0}"));
        }
        Self::sync_calc(ui, &self.state);
    }

    fn wire_callbacks(ui: &OfficeSuiteWindow, state: &Rc<RefCell<OfficeState>>) {
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_set_mode(move |mode| {
                let Some(ui) = ui_w.upgrade() else { return };
                if ui.get_presenting() {
                    ui.set_presenting(false);
                }
                ui.set_active_mode(mode.clone());
                match mode.as_str() {
                    "writer" => Self::sync_writer(&ui, &st),
                    "calc" => Self::sync_calc(&ui, &st),
                    "slides" => Self::sync_slides(&ui, &st),
                    _ => {}
                }
                ui.invoke_focus_root();
            });
        }

        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_toggle_theme(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let dark = !ui.get_dark_mode();
                ui.set_dark_mode(dark);
                ui.invoke_apply_color_scheme(dark);
                let mut s = st.borrow_mut();
                s.settings.theme = if dark { ThemeMode::Dark } else { ThemeMode::Light };
                let _ = save_settings_atomic(&s.settings_path, &s.settings);
            });
        }

        {
            let ui_w = ui.as_weak();
            ui.on_toggle_locale(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let next = if ui.get_locale_code() == "ja" { "en" } else { "ja" };
                let _ = slint::select_bundled_translation(next);
                ui.set_locale_code(next.into());
            });
        }

        // Undo / Redo
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_undo(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let rec = st.borrow_mut().undo.undo();
                if let Some(rec) = rec {
                    Self::apply_office_action(&ui, &st, rec.before);
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_redo(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let rec = st.borrow_mut().undo.redo();
                if let Some(rec) = rec {
                    Self::apply_office_action(&ui, &st, rec.after);
                }
            });
        }

        // --- Writer callbacks ---
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_writer_select_block(move |idx| {
                let Some(ui) = ui_w.upgrade() else { return };
                if idx < 0 { return; }
                st.borrow_mut().writer_selected = idx as usize;
                Self::sync_writer(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_writer_update_text(move |txt| {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    if s.suppress_text_sync {
                        return;
                    }
                    let idx = s.writer_selected;
                    if let Some(blk) = s.writer.blocks.get_mut(idx) {
                        blk.text = txt.to_string();
                    }
                }
                Self::sync_writer(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_writer_add_block(move |kind_str| {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let before = s.writer.clone();
                    let sel = s.writer_selected;
                    let new_idx = s.writer.insert_after(Some(sel), BlockKind::from_str_id(kind_str.as_str()));
                    s.writer_selected = new_idx;
                    let after = s.writer.clone();
                    s.undo.push("Add block", OfficeAction::Writer(before), OfficeAction::Writer(after));
                }
                Self::sync_writer(&ui, &st);
                Self::sync_undo_flags(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_writer_delete_block(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let before = s.writer.clone();
                    let sel = s.writer_selected;
                    if s.writer.delete_block(sel) {
                        s.writer_selected = sel.min(s.writer.blocks.len().saturating_sub(1));
                        let after = s.writer.clone();
                        s.undo.push("Delete block", OfficeAction::Writer(before), OfficeAction::Writer(after));
                    }
                }
                Self::sync_writer(&ui, &st);
                Self::sync_undo_flags(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_writer_move_block(move |delta| {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let before = s.writer.clone();
                    let sel = s.writer_selected;
                    if let Some(next_idx) = s.writer.move_block(sel, delta as isize) {
                        s.writer_selected = next_idx;
                        let after = s.writer.clone();
                        s.undo.push("Move block", OfficeAction::Writer(before), OfficeAction::Writer(after));
                    }
                }
                Self::sync_writer(&ui, &st);
                Self::sync_undo_flags(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_writer_toggle_bold(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let before = s.writer.clone();
                    let sel = s.writer_selected;
                    if let Some(blk) = s.writer.blocks.get_mut(sel) {
                        blk.bold = !blk.bold;
                        let after = s.writer.clone();
                        s.undo.push("Toggle bold", OfficeAction::Writer(before), OfficeAction::Writer(after));
                    }
                }
                Self::sync_writer(&ui, &st);
                Self::sync_undo_flags(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_writer_toggle_italic(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let before = s.writer.clone();
                    let sel = s.writer_selected;
                    if let Some(blk) = s.writer.blocks.get_mut(sel) {
                        blk.italic = !blk.italic;
                        let after = s.writer.clone();
                        s.undo.push("Toggle italic", OfficeAction::Writer(before), OfficeAction::Writer(after));
                    }
                }
                Self::sync_writer(&ui, &st);
                Self::sync_undo_flags(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_writer_set_align(move |al| {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let before = s.writer.clone();
                    let sel = s.writer_selected;
                    if let Some(blk) = s.writer.blocks.get_mut(sel) {
                        let next_align = match al.as_str() {
                            "center" => TextAlign::Center,
                            "right" => TextAlign::Right,
                            _ => TextAlign::Left,
                        };
                        if blk.align != next_align {
                            blk.align = next_align;
                            let after = s.writer.clone();
                            s.undo.push("Set alignment", OfficeAction::Writer(before), OfficeAction::Writer(after));
                        }
                    }
                }
                Self::sync_writer(&ui, &st);
                Self::sync_undo_flags(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_writer_export_pdf(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let Some(handle) = st.borrow().tokio_handle.clone() else {
                    return;
                };
                let parent = ui.window().window_handle();
                let dialog = rfd::AsyncFileDialog::new()
                    .set_title("Export Writer PDF")
                    .set_parent(&parent)
                    .add_filter("PDF Document", &["pdf"])
                    .set_file_name("writer-document.pdf");
                let ui_w2 = ui_w.clone();
                handle.spawn(async move {
                    if let Some(file) = dialog.save_file().await {
                        let path = file.path().to_path_buf();
                        let _ = slint::invoke_from_event_loop(move || {
                            let Some(ui) = ui_w2.upgrade() else { return };
                            let Some(st_rc) = ACTIVE_OFFICE_STATE
                                .with(|slot| slot.borrow().as_ref().and_then(|w| w.upgrade()))
                            else {
                                return;
                            };
                            let bytes = export_writer_pdf_bytes(&st_rc.borrow().writer);
                            match std::fs::write(&path, &bytes) {
                                Ok(()) => {
                                    let mut s = st_rc.borrow_mut();
                                    s.is_dirty = false;
                                    s.logger.record("INFO", "export", &format!("Exported Writer PDF {}", path.display()));
                                    ui.set_status_text(
                                        format!("Exported Writer PDF ({:.1} KiB)", bytes.len() as f64 / 1024.0).into(),
                                    );
                                }
                                Err(e) => ui.set_status_text(format!("PDF export error: {e}").into()),
                            }
                        });
                    }
                });
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_writer_export_markdown(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let Some(handle) = st.borrow().tokio_handle.clone() else {
                    return;
                };
                let parent = ui.window().window_handle();
                let dialog = rfd::AsyncFileDialog::new()
                    .set_title("Export Writer Markdown")
                    .set_parent(&parent)
                    .add_filter("Markdown", &["md"])
                    .set_file_name("writer-document.md");
                let ui_w2 = ui_w.clone();
                handle.spawn(async move {
                    if let Some(file) = dialog.save_file().await {
                        let path = file.path().to_path_buf();
                        let _ = slint::invoke_from_event_loop(move || {
                            let Some(ui) = ui_w2.upgrade() else { return };
                            let Some(st_rc) = ACTIVE_OFFICE_STATE
                                .with(|slot| slot.borrow().as_ref().and_then(|w| w.upgrade()))
                            else {
                                return;
                            };
                            let md = st_rc.borrow().writer.to_markdown();
                            match std::fs::write(&path, md) {
                                Ok(()) => {
                                    st_rc.borrow_mut().is_dirty = false;
                                    ui.set_status_text("Exported Writer Markdown".into());
                                }
                                Err(e) => ui.set_status_text(format!("MD export error: {e}").into()),
                            }
                        });
                    }
                });
            });
        }

        // --- Calc callbacks ---
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_calc_select_cell(move |row, col| {
                let Some(ui) = ui_w.upgrade() else { return };
                if row < 0 || col < 0 { return; }
                let new_coord = CellCoord {
                    row: row as usize,
                    col: col as usize,
                };
                let (prev, raw, model) = {
                    let s = st.borrow();
                    let prev = *s.calc_selected.borrow();
                    *s.calc_selected.borrow_mut() = new_coord;
                    let raw = s.calc_sheet.borrow().raw_at(new_coord);
                    (prev, raw, s.calc_model.clone())
                };
                ui.set_calc_selected_row(row);
                ui.set_calc_selected_col(col);
                ui.set_calc_active_ref(new_coord.to_a1().into());
                ui.set_calc_formula_input(raw.into());
                if prev.row != new_coord.row {
                    model.row_changed(prev.row);
                }
                model.row_changed(new_coord.row);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_calc_commit_formula(move |input| {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let coord = *s.calc_selected.borrow();
                    let before_cell = s.calc_sheet.borrow().get_cell(coord).cloned();
                    let before_raw = before_cell
                        .as_ref()
                        .map(|c| c.raw.clone())
                        .unwrap_or_default();
                    let after_raw = input.to_string();
                    if before_raw != after_raw {
                        s.calc_sheet.borrow_mut().set_cell_input(coord, after_raw);
                        let after_cell = s.calc_sheet.borrow().get_cell(coord).cloned();
                        s.undo.push(
                            format!("Edit {}", coord.to_a1()),
                            OfficeAction::CalcCell {
                                coord,
                                cell: before_cell,
                            },
                            OfficeAction::CalcCell {
                                coord,
                                cell: after_cell,
                            },
                        );
                    }
                }
                Self::sync_calc(&ui, &st);
                Self::sync_undo_flags(&ui, &st.borrow());
                ui.set_status_text("Formula recalculated".into());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_calc_import_xlsx(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let Some(handle) = st.borrow().tokio_handle.clone() else {
                    return;
                };
                let parent = ui.window().window_handle();
                let dialog = rfd::AsyncFileDialog::new()
                    .set_title("Import Excel Workbook")
                    .set_parent(&parent)
                    .add_filter("Excel Workbook", &["xlsx", "xls", "ods"]);
                let ui_w2 = ui_w.clone();
                handle.spawn(async move {
                    if let Some(file) = dialog.pick_file().await {
                        let path = file.path().to_path_buf();
                        let _ = slint::invoke_from_event_loop(move || {
                            let Some(ui) = ui_w2.upgrade() else { return };
                            let Some(st_rc) = ACTIVE_OFFICE_STATE
                                .with(|slot| slot.borrow().as_ref().and_then(|w| w.upgrade()))
                            else {
                                return;
                            };
                            match CalcSheet::import_xlsx(&path) {
                                Ok(loaded) => {
                                    {
                                        let mut s = st_rc.borrow_mut();
                                        *s.calc_sheet.borrow_mut() = loaded;
                                        *s.calc_selected.borrow_mut() = CellCoord { row: 0, col: 0 };
                                        s.undo = UndoStack::new(128);
                                        s.is_dirty = false;
                                        s.settings.record_recent_file(&path.display().to_string());
                                        let _ = save_settings_atomic(&s.settings_path, &s.settings);
                                    }
                                    ui.set_calc_scroll_x(0.0);
                                    Self::sync_calc(&ui, &st_rc);
                                    Self::sync_undo_flags(&ui, &st_rc.borrow());
                                    ui.set_status_text("Imported XLSX workbook".into());
                                }
                                Err(e) => ui.set_status_text(format!("XLSX import error: {e}").into()),
                            }
                        });
                    }
                });
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_calc_export_xlsx(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let Some(handle) = st.borrow().tokio_handle.clone() else {
                    return;
                };
                let parent = ui.window().window_handle();
                let dialog = rfd::AsyncFileDialog::new()
                    .set_title("Export Excel Workbook")
                    .set_parent(&parent)
                    .add_filter("Excel Workbook", &["xlsx"])
                    .set_file_name("calc-sheet.xlsx");
                let ui_w2 = ui_w.clone();
                handle.spawn(async move {
                    if let Some(file) = dialog.save_file().await {
                        let path = file.path().to_path_buf();
                        let _ = slint::invoke_from_event_loop(move || {
                            let Some(ui) = ui_w2.upgrade() else { return };
                            let Some(st_rc) = ACTIVE_OFFICE_STATE
                                .with(|slot| slot.borrow().as_ref().and_then(|w| w.upgrade()))
                            else {
                                return;
                            };
                            let res = st_rc.borrow().calc_sheet.borrow().export_xlsx(&path);
                            match res {
                                Ok(()) => {
                                    st_rc.borrow_mut().is_dirty = false;
                                    ui.set_status_text("Exported real XLSX workbook".into());
                                }
                                Err(e) => ui.set_status_text(format!("XLSX export error: {e}").into()),
                            }
                        });
                    }
                });
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_calc_export_csv(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let Some(handle) = st.borrow().tokio_handle.clone() else {
                    return;
                };
                let parent = ui.window().window_handle();
                let dialog = rfd::AsyncFileDialog::new()
                    .set_title("Export Calc CSV")
                    .set_parent(&parent)
                    .add_filter("CSV", &["csv"])
                    .set_file_name("calc-sheet.csv");
                let ui_w2 = ui_w.clone();
                handle.spawn(async move {
                    if let Some(file) = dialog.save_file().await {
                        let path = file.path().to_path_buf();
                        let _ = slint::invoke_from_event_loop(move || {
                            let Some(ui) = ui_w2.upgrade() else { return };
                            let Some(st_rc) = ACTIVE_OFFICE_STATE
                                .with(|slot| slot.borrow().as_ref().and_then(|w| w.upgrade()))
                            else {
                                return;
                            };
                            let res = st_rc.borrow().calc_sheet.borrow().export_csv(&path);
                            match res {
                                Ok(()) => {
                                    st_rc.borrow_mut().is_dirty = false;
                                    ui.set_status_text("Exported Calc CSV".into());
                                }
                                Err(e) => ui.set_status_text(format!("CSV export error: {e}").into()),
                            }
                        });
                    }
                });
            });
        }

        // --- Slides callbacks ---
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_select(move |idx| {
                let Some(ui) = ui_w.upgrade() else { return };
                if idx < 0 { return; }
                {
                    let mut s = st.borrow_mut();
                    let u = idx as usize;
                    if u < s.slides.slides.len() {
                        s.active_slide = u;
                        s.selected_elem_id = s.slides.slides[u].elements.first().map(|e| e.id);
                    }
                }
                Self::sync_slides(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_add(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let before = s.slides.clone();
                    let n = s.slides.slides.len() + 1;
                    let idx = s.slides.add_slide(format!("Slide {n}"), "#0f172a");
                    let el_id = s.slides.add_element(
                        idx,
                        SlideElementKind::TextBox,
                        60.0,
                        48.0,
                        840.0,
                        64.0,
                        format!("Slide {n} Title"),
                        28.0,
                        "#00000000",
                        "#f8fafc",
                        "#00000000",
                    );
                    s.active_slide = idx;
                    s.selected_elem_id = el_id;
                    let after = s.slides.clone();
                    s.undo.push("Add slide", OfficeAction::Slides(before), OfficeAction::Slides(after));
                }
                Self::sync_slides(&ui, &st);
                Self::sync_undo_flags(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_duplicate(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let active = s.active_slide;
                    let before = s.slides.clone();
                    if let Some(new_idx) = s.slides.duplicate_slide(active) {
                        s.active_slide = new_idx;
                        s.selected_elem_id = s.slides.slides[new_idx].elements.first().map(|e| e.id);
                        let after = s.slides.clone();
                        s.undo.push("Duplicate slide", OfficeAction::Slides(before), OfficeAction::Slides(after));
                    }
                }
                Self::sync_slides(&ui, &st);
                Self::sync_undo_flags(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_delete(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let active = s.active_slide;
                    let before = s.slides.clone();
                    if s.slides.delete_slide(active) {
                        s.active_slide = active.min(s.slides.slides.len().saturating_sub(1));
                        s.selected_elem_id = s.slides.slides[s.active_slide].elements.first().map(|e| e.id);
                        let after = s.slides.clone();
                        s.undo.push("Delete slide", OfficeAction::Slides(before), OfficeAction::Slides(after));
                    }
                }
                Self::sync_slides(&ui, &st);
                Self::sync_undo_flags(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_add_element(move |kind_str| {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let before = s.slides.clone();
                    let active = s.active_slide;
                    let kind = match kind_str.as_str() {
                        "rect" => SlideElementKind::Rect,
                        "circle" => SlideElementKind::Circle,
                        "card" => SlideElementKind::AccentCard,
                        _ => SlideElementKind::TextBox,
                    };
                    let (w, h, fill, border, label) = match kind {
                        SlideElementKind::Circle => (160.0, 160.0, "#4f46e5", "#818cf8", "Metric"),
                        SlideElementKind::AccentCard => (320.0, 120.0, "#1e3a8a", "#3b82f6", "Callout Card"),
                        SlideElementKind::Rect => (240.0, 100.0, "#1e293b", "#38bdf8", "Shape"),
                        SlideElementKind::TextBox => (360.0, 70.0, "#00000000", "#64748b", "Editable Text"),
                    };
                    let offset = (s.slides.slides[active].elements.len() as f32 * 22.0) % 180.0;
                    s.selected_elem_id = s.slides.add_element(
                        active,
                        kind,
                        100.0 + offset,
                        120.0 + offset * 0.6,
                        w,
                        h,
                        label,
                        16.0,
                        fill,
                        "#ffffff",
                        border,
                    );
                    let after = s.slides.clone();
                    s.undo.push("Add element", OfficeAction::Slides(before), OfficeAction::Slides(after));
                }
                Self::sync_slides(&ui, &st);
                Self::sync_undo_flags(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_select_element(move |id| {
                let Some(ui) = ui_w.upgrade() else { return };
                st.borrow_mut().selected_elem_id = if id >= 0 { Some(id as u64) } else { None };
                Self::sync_slides(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_move_element(move |id, nx, ny| {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let active = s.active_slide;
                    s.slides.move_element(active, id as u64, nx, ny);
                }
                Self::sync_slides(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_resize_element(move |id, nw, nh| {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let active = s.active_slide;
                    s.slides.resize_element(active, id as u64, nw, nh);
                }
                Self::sync_slides(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_update_elem_text(move |txt| {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    if s.suppress_text_sync {
                        return;
                    }
                    let active = s.active_slide;
                    if let Some(eid) = s.selected_elem_id
                        && let Some(slide) = s.slides.slides.get_mut(active)
                        && let Some(el) = slide.elements.iter_mut().find(|e| e.id == eid)
                    {
                        el.text = txt.to_string();
                    }
                }
                Self::sync_slides(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_stage_pointer_down(move |sx, sy| {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    s.slide_drag = None;
                    let active = s.active_slide.min(s.slides.slides.len().saturating_sub(1));
                    let sel_id = s.selected_elem_id;

                    // 1. Check bottom-right resize handle of currently selected element (16px radius)
                    let resize_hit = sel_id.and_then(|eid| {
                        s.slides.slides.get(active).and_then(|sl| {
                            sl.elements.iter().find(|e| e.id == eid).and_then(|e| {
                                let hx = e.x + e.width;
                                let hy = e.y + e.height;
                                if (sx - hx).abs() <= 16.0 && (sy - hy).abs() <= 16.0 {
                                    Some((e.id, e.width, e.height))
                                } else {
                                    None
                                }
                            })
                        })
                    });

                    if let Some((eid, orig_w, orig_h)) = resize_hit {
                        let before_deck = s.slides.clone();
                        s.slide_drag = Some(SlideDragSession {
                            elem_id: eid,
                            start_sx: sx,
                            start_sy: sy,
                            kind: SlideDragKind::Resize { orig_w, orig_h },
                            before_deck,
                            changed: false,
                        });
                    } else {
                        // 2. Hit-test elements top-to-bottom Z-order
                        let elem_hit = s.slides.slides.get(active).and_then(|sl| {
                            sl.elements.iter().rev().find_map(|e| {
                                if sx >= e.x
                                    && sx <= e.x + e.width
                                    && sy >= e.y
                                    && sy <= e.y + e.height
                                {
                                    Some((e.id, e.x, e.y))
                                } else {
                                    None
                                }
                            })
                        });
                        if let Some((eid, orig_x, orig_y)) = elem_hit {
                            s.selected_elem_id = Some(eid);
                            let before_deck = s.slides.clone();
                            s.slide_drag = Some(SlideDragSession {
                                elem_id: eid,
                                start_sx: sx,
                                start_sy: sy,
                                kind: SlideDragKind::Move { orig_x, orig_y },
                                before_deck,
                                changed: false,
                            });
                        } else {
                            // 3. Clicked empty stage background -> deselect
                            s.selected_elem_id = None;
                        }
                    }
                }
                Self::sync_slides(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_stage_pointer_move(move |sx, sy| {
                let Some(ui) = ui_w.upgrade() else { return };
                let updated = {
                    let mut s = st.borrow_mut();
                    let Some(drag) = s.slide_drag.clone() else {
                        return;
                    };
                    let dx = sx - drag.start_sx;
                    let dy = sy - drag.start_sy;
                    let active = s.active_slide;
                    let ok = match drag.kind {
                        SlideDragKind::Move { orig_x, orig_y } => {
                            s.slides.move_element(active, drag.elem_id, orig_x + dx, orig_y + dy)
                        }
                        SlideDragKind::Resize { orig_w, orig_h } => {
                            s.slides.resize_element(active, drag.elem_id, orig_w + dx, orig_h + dy)
                        }
                    };
                    if ok && (dx.abs() > 0.5 || dy.abs() > 0.5) {
                        if let Some(d) = s.slide_drag.as_mut() {
                            d.changed = true;
                        }
                        true
                    } else {
                        false
                    }
                };
                if updated {
                    Self::sync_slides(&ui, &st);
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_stage_pointer_up(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let pushed = {
                    let mut s = st.borrow_mut();
                    if let Some(drag) = s.slide_drag.take()
                        && drag.changed
                    {
                        let label = match drag.kind {
                            SlideDragKind::Move { .. } => "Move slide element",
                            SlideDragKind::Resize { .. } => "Resize slide element",
                        };
                        let after = s.slides.clone();
                        s.undo.push(
                            label,
                            OfficeAction::Slides(drag.before_deck),
                            OfficeAction::Slides(after),
                        );
                        true
                    } else {
                        false
                    }
                };
                if pushed {
                    Self::sync_undo_flags(&ui, &st.borrow());
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_bring_forward(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let active = s.active_slide;
                    if let Some(eid) = s.selected_elem_id {
                        let before = s.slides.clone();
                        if s.slides.bring_forward(active, eid) {
                            let after = s.slides.clone();
                            s.undo.push(
                                "Bring element forward",
                                OfficeAction::Slides(before),
                                OfficeAction::Slides(after),
                            );
                        }
                    }
                }
                Self::sync_slides(&ui, &st);
                Self::sync_undo_flags(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_delete_element(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let active = s.active_slide;
                    if let Some(eid) = s.selected_elem_id {
                        let before = s.slides.clone();
                        if s.slides.delete_element(active, eid) {
                            s.selected_elem_id = s.slides.slides[active].elements.first().map(|e| e.id);
                            let after = s.slides.clone();
                            s.undo.push("Delete element", OfficeAction::Slides(before), OfficeAction::Slides(after));
                        }
                    }
                }
                Self::sync_slides(&ui, &st);
                Self::sync_undo_flags(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_export_pdf(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let Some(handle) = st.borrow().tokio_handle.clone() else {
                    return;
                };
                let parent = ui.window().window_handle();
                let dialog = rfd::AsyncFileDialog::new()
                    .set_title("Export Slides PDF")
                    .set_parent(&parent)
                    .add_filter("PDF Presentation", &["pdf"])
                    .set_file_name("slides-deck.pdf");
                let ui_w2 = ui_w.clone();
                handle.spawn(async move {
                    if let Some(file) = dialog.save_file().await {
                        let path = file.path().to_path_buf();
                        let _ = slint::invoke_from_event_loop(move || {
                            let Some(ui) = ui_w2.upgrade() else { return };
                            let Some(st_rc) = ACTIVE_OFFICE_STATE
                                .with(|slot| slot.borrow().as_ref().and_then(|w| w.upgrade()))
                            else {
                                return;
                            };
                            let bytes = export_slides_pdf_bytes(&st_rc.borrow().slides);
                            match std::fs::write(&path, &bytes) {
                                Ok(()) => {
                                    st_rc.borrow_mut().is_dirty = false;
                                    ui.set_status_text(
                                        format!("Exported Slides PDF ({:.1} KiB)", bytes.len() as f64 / 1024.0).into(),
                                    );
                                }
                                Err(e) => ui.set_status_text(format!("PDF export error: {e}").into()),
                            }
                        });
                    }
                });
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_open_shortcuts(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                Self::sync_shortcut_items(&ui, &st.borrow().commands);
                ui.set_command_palette_open(false);
                ui.set_about_open(false);
                ui.set_shortcut_overlay_open(true);
                ui.invoke_focus_shortcut_overlay();
            });
        }
        {
            let st = state.clone();
            ui.on_pane_layout_changed(move |key, width_px| {
                let mut s = st.borrow_mut();
                let (min_px, max_px) = match key.as_str() {
                    "writer-inspector" => (220.0, 520.0),
                    "calc-chart" => (200.0, 520.0),
                    "slides-thumbs" => (150.0, 360.0),
                    "slides-inspector" => (200.0, 460.0),
                    _ => (150.0, 520.0),
                };
                s.settings
                    .set_pane_width(key.as_str(), width_px, min_px, max_px);
                let _ = save_settings_atomic(&s.settings_path, &s.settings);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_close_confirm_discard(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                ui.set_close_confirm_open(false);
                st.borrow_mut().force_close = true;
                Self::persist_layout_settings(&ui, &st);
                let _ = ui.hide();
            });
        }
        {
            let ui_w = ui.as_weak();
            ui.on_close_confirm_cancel(move || {
                if let Some(ui) = ui_w.upgrade() {
                    ui.set_close_confirm_open(false);
                    ui.invoke_focus_root();
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_prev(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    s.active_slide = s.active_slide.saturating_sub(1);
                    let active = s.active_slide;
                    s.selected_elem_id = s
                        .slides
                        .slides
                        .get(active)
                        .and_then(|sl| sl.elements.first().map(|e| e.id));
                }
                Self::sync_slides(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_next(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let max = s.slides.slides.len().saturating_sub(1);
                    s.active_slide = (s.active_slide + 1).min(max);
                    let active = s.active_slide;
                    s.selected_elem_id = s
                        .slides
                        .slides
                        .get(active)
                        .and_then(|sl| sl.elements.first().map(|e| e.id));
                }
                Self::sync_slides(&ui, &st);
            });
        }

        // Command palette
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_update_command_query(move |q| {
                let Some(ui) = ui_w.upgrade() else { return };
                Self::refresh_commands(&ui, &st, q.as_str());
            });
        }
        {
            let ui_w = ui.as_weak();
            ui.on_execute_command_index(move |idx| {
                let Some(ui) = ui_w.upgrade() else { return };
                if idx < 0 { return; }
                let items = ui.get_command_items();
                if let Some(found) = items.row_data(idx as usize) {
                    ui.invoke_execute_command(found.id);
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_execute_command(move |id| {
                let Some(ui) = ui_w.upgrade() else { return };
                st.borrow_mut().commands.record_used(id.as_str());
                Self::refresh_commands(&ui, &st, ui.get_command_query().as_str());
                match id.as_str() {
                    "mode-writer" => ui.invoke_set_mode("writer".into()),
                    "mode-calc" => ui.invoke_set_mode("calc".into()),
                    "mode-slides" => ui.invoke_set_mode("slides".into()),
                    "export-pdf" => match ui.get_active_mode().as_str() {
                        "slides" => ui.invoke_slide_export_pdf(),
                        "writer" => ui.invoke_writer_export_pdf(),
                        _ => ui.set_status_text(
                            "Calc exports to XLSX / CSV (use Writer or Slides for PDF)".into(),
                        ),
                    },
                    "export-xlsx" => ui.invoke_calc_export_xlsx(),
                    "present" => {
                        ui.invoke_set_mode("slides".into());
                        ui.set_presenting(true);
                    }
                    "undo" => ui.invoke_undo(),
                    "redo" => ui.invoke_redo(),
                    "toggle-theme" => ui.invoke_toggle_theme(),
                    "toggle-locale" => ui.invoke_toggle_locale(),
                    "about" => ui.set_about_open(true),
                    _ => {}
                }
            });
        }
    }

    fn apply_office_action(
        ui: &OfficeSuiteWindow,
        state: &Rc<RefCell<OfficeState>>,
        action: OfficeAction,
    ) {
        match action {
            OfficeAction::Writer(doc) => {
                if ui.get_active_mode().as_str() != "writer" {
                    ui.set_active_mode("writer".into());
                }
                {
                    let mut s = state.borrow_mut();
                    s.writer = doc;
                    s.writer_selected = s.writer_selected.min(s.writer.blocks.len().saturating_sub(1));
                }
                Self::sync_writer(ui, state);
            }
            OfficeAction::CalcCell { coord, cell } => {
                if ui.get_active_mode().as_str() != "calc" {
                    ui.set_active_mode("calc".into());
                }
                state.borrow().calc_sheet.borrow_mut().set_cell_snapshot(coord, cell);
                Self::sync_calc(ui, state);
            }
            OfficeAction::Slides(deck) => {
                if ui.get_active_mode().as_str() != "slides" {
                    ui.set_active_mode("slides".into());
                }
                {
                    let mut s = state.borrow_mut();
                    s.slides = deck;
                    s.active_slide = s.active_slide.min(s.slides.slides.len().saturating_sub(1));
                    let active = s.active_slide;
                    let still_valid = s.selected_elem_id.is_some_and(|eid| {
                        s.slides.slides[active].elements.iter().any(|e| e.id == eid)
                    });
                    if !still_valid {
                        s.selected_elem_id = s.slides.slides[active].elements.first().map(|e| e.id);
                    }
                }
                Self::sync_slides(ui, state);
            }
        }
        Self::sync_undo_flags(ui, &state.borrow());
    }

    fn sync_undo_flags(ui: &OfficeSuiteWindow, s: &OfficeState) {
        ui.set_can_undo(s.undo.can_undo());
        ui.set_can_redo(s.undo.can_redo());
    }

    fn refresh_commands(ui: &OfficeSuiteWindow, state: &Rc<RefCell<OfficeState>>, query: &str) {
        let items: Vec<CommandPaletteItem> = state
            .borrow()
            .commands
            .search(query)
            .into_iter()
            .take(20)
            .map(|c| CommandPaletteItem {
                id: c.id.into(),
                title: c.title.into(),
                category: c.category.into(),
                shortcut: c.shortcut.into(),
                description: c.description.into(),
            })
            .collect();
        ui.set_command_items(ModelRc::new(VecModel::from(items)));
    }

    fn sync_writer(ui: &OfficeSuiteWindow, state: &Rc<RefCell<OfficeState>>) {
        let (title, stats, sel, blocks, sel_block) = {
            let s = state.borrow();
            let (chars, words, pages) = s.writer.stats();
            let sel = s.writer_selected.min(s.writer.blocks.len().saturating_sub(1));
            let items: Vec<WriterBlockItem> = s
                .writer
                .blocks
                .iter()
                .enumerate()
                .map(|(i, b)| WriterBlockItem {
                    block_index: i as i32,
                    kind: b.kind.as_str().into(),
                    text: b.text.clone().into(),
                    bold: b.bold,
                    italic: b.italic,
                    font_size_px: b.font_size,
                    align_mode: b.align.as_str().into(),
                    selected: i == sel,
                })
                .collect();
            let sb = s.writer.blocks.get(sel).cloned();
            (
                s.writer.title.clone(),
                format!("Blocks: {} | Chars: {chars} | Words: {words} | A4 Pages: {pages}", s.writer.blocks.len()),
                sel,
                items,
                sb,
            )
        };

        ui.set_writer_doc_title(title.into());
        ui.set_writer_stats_text(stats.into());
        ui.set_writer_selected_idx(sel as i32);
        {
            let model = state.borrow().writer_blocks_model.clone();
            if model.row_count() == blocks.len() {
                for (i, item) in blocks.into_iter().enumerate() {
                    model.set_row_data(i, item);
                }
            } else {
                model.set_vec(blocks);
            }
        }

        if let Some(b) = sel_block {
            state.borrow_mut().suppress_text_sync = true;
            ui.set_writer_edit_text(b.text.into());
            ui.set_writer_edit_kind(b.kind.as_str().into());
            ui.set_writer_edit_bold(b.bold);
            ui.set_writer_edit_italic(b.italic);
            ui.set_writer_edit_align(b.align.as_str().into());
            state.borrow_mut().suppress_text_sync = false;
        }
    }

    fn sync_calc(ui: &OfficeSuiteWindow, state: &Rc<RefCell<OfficeState>>) {
        let s = state.borrow();
        let sheet = s.calc_sheet.borrow();
        let sel = *s.calc_selected.borrow();

        let headers: Vec<CalcHeaderItem> = (0..sheet.cols)
            .map(|c| CalcHeaderItem {
                col_idx: c as i32,
                label: col_index_to_letters(c).into(),
                width_px: 108.0,
            })
            .collect();
        ui.set_calc_headers(ModelRc::new(VecModel::from(headers)));
        ui.set_calc_sheet_name(sheet.name.clone().into());
        ui.set_calc_selected_row(sel.row as i32);
        ui.set_calc_selected_col(sel.col as i32);
        ui.set_calc_active_ref(sel.to_a1().into());
        ui.set_calc_formula_input(sheet.raw_at(sel).into());
        ui.set_calc_recalc_badge(
            format!("{} cells ({:.2} ms)", sheet.last_eval_count, sheet.last_recalc_ms).into(),
        );

        let chart_pts = sheet.linked_chart_items();
        let max_v = chart_pts
            .iter()
            .map(|(_, v)| *v)
            .fold(1.0_f64, f64::max)
            .max(1.0);
        let bars: Vec<BarChartItem> = chart_pts
            .into_iter()
            .map(|(lbl, v)| {
                let short: String = lbl.chars().take(8).collect();
                let value_text = if v.abs() >= 1000.0 {
                    format!("{:.0}k", v / 1000.0)
                } else {
                    format!("{:.0}", v)
                };
                BarChartItem {
                    label: SharedString::from(short),
                    ratio: (v / max_v) as f32,
                    value_text: SharedString::from(value_text),
                }
            })
            .collect();
        ui.set_calc_chart_bars(ModelRc::new(VecModel::from(bars)));

        drop(sheet);
        s.calc_model.reset();
    }

    fn sync_slides(ui: &OfficeSuiteWindow, state: &Rc<RefCell<OfficeState>>) {
        let (active_idx, total, slide_title, bg_col, thumbs, elems, sel_el) = {
            let s = state.borrow();
            let active = s.active_slide.min(s.slides.slides.len().saturating_sub(1));
            let thumbs: Vec<SlideThumbItem> = s
                .slides
                .slides
                .iter()
                .enumerate()
                .map(|(i, sl)| SlideThumbItem {
                    slide_index: i as i32,
                    title: sl.title.clone().into(),
                    bg_color: parse_slint_color(&sl.background_hex),
                    element_count: sl.elements.len() as i32,
                    selected: i == active,
                })
                .collect();

            let slide = &s.slides.slides[active];
            let elems: Vec<SlideElementItem> = slide
                .elements
                .iter()
                .map(|el| SlideElementItem {
                    elem_id: el.id as i32,
                    kind: el.kind.as_str().into(),
                    x_px: el.x,
                    y_px: el.y,
                    w_px: el.width,
                    h_px: el.height,
                    text: el.text.clone().into(),
                    font_size_px: el.font_size,
                    fill_color: parse_slint_color(&el.fill_hex),
                    text_color: parse_slint_color(&el.text_hex),
                    border_color: parse_slint_color(&el.border_hex),
                    selected: s.selected_elem_id == Some(el.id),
                })
                .collect();

            let sel_el = s
                .selected_elem_id
                .and_then(|eid| slide.elements.iter().find(|e| e.id == eid).cloned());

            (
                active,
                s.slides.slides.len(),
                slide.title.clone(),
                parse_slint_color(&slide.background_hex),
                thumbs,
                elems,
                sel_el,
            )
        };

        ui.set_slide_active_index(active_idx as i32);
        ui.set_slide_total_count(total as i32);
        ui.set_slide_title(slide_title.into());
        ui.set_slide_bg_color(bg_col);
        ui.set_slide_thumbs(ModelRc::new(VecModel::from(thumbs)));
        {
            let model = state.borrow().slide_elements_model.clone();
            if model.row_count() == elems.len() {
                for (i, item) in elems.into_iter().enumerate() {
                    model.set_row_data(i, item);
                }
            } else {
                model.set_vec(elems);
            }
        }

        if let Some(el) = sel_el {
            state.borrow_mut().suppress_text_sync = true;
            ui.set_slide_selected_elem_id(el.id as i32);
            ui.set_slide_elem_text(el.text.into());
            ui.set_slide_elem_x(el.x.round() as i32);
            ui.set_slide_elem_y(el.y.round() as i32);
            ui.set_slide_elem_w(el.width.round() as i32);
            ui.set_slide_elem_h(el.height.round() as i32);
            ui.set_slide_elem_font(el.font_size.round() as i32);
            state.borrow_mut().suppress_text_sync = false;
        } else {
            state.borrow_mut().suppress_text_sync = true;
            ui.set_slide_selected_elem_id(-1);
            ui.set_slide_elem_text("".into());
            ui.set_slide_elem_x(0);
            ui.set_slide_elem_y(0);
            ui.set_slide_elem_w(0);
            ui.set_slide_elem_h(0);
            state.borrow_mut().suppress_text_sync = false;
        }
    }
}

fn parse_slint_color(hex: &str) -> Color {
    let h = hex.trim().strip_prefix('#').unwrap_or("1e293b");
    if h.len() == 8 {
        let r = u8::from_str_radix(&h[0..2], 16).unwrap_or(0);
        let g = u8::from_str_radix(&h[2..4], 16).unwrap_or(0);
        let b = u8::from_str_radix(&h[4..6], 16).unwrap_or(0);
        let a = u8::from_str_radix(&h[6..8], 16).unwrap_or(255);
        Color::from_argb_u8(a, r, g, b)
    } else if h.len() == 6 {
        let r = u8::from_str_radix(&h[0..2], 16).unwrap_or(30);
        let g = u8::from_str_radix(&h[2..4], 16).unwrap_or(41);
        let b = u8::from_str_radix(&h[4..6], 16).unwrap_or(59);
        Color::from_rgb_u8(r, g, b)
    } else {
        Color::from_rgb_u8(30, 41, 59)
    }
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
