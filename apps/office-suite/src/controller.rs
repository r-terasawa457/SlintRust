use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};

use app_core::settings::{
    AppSettings, ThemeMode, default_monospace_font_family, load_settings, save_settings_atomic,
};
use desktop_integration::clipboard::ClipboardBackend;
use desktop_integration::diagnostics::DiagnosticLogger;
use slint::{
    CloseRequestResponse, Color, ComponentHandle, Global, LogicalSize, Model, ModelNotify, ModelRc,
    ModelTracker, SharedString, VecModel,
};
use ui_kit::command_registry::{CommandEntry, CommandRegistry};
use ui_kit::undo_stack::UndoStack;

use crate::calc::{
    CalcSheet, CalcWorkbook, CellCoord, CellValue, NumberFormat, SheetCell, col_index_to_letters,
    shift_formula_references,
};
use crate::pdf_export::{export_slides_pdf_bytes, export_writer_pdf_bytes};
use crate::slides::{SlideDeck, SlideElementKind};
use crate::writer::{BlockKind, TextAlign, WriterDocument, parse_table_cells};
use crate::{
    BarChartItem, CalcCellItem, CalcHeaderItem, CalcRowItem, CommandPaletteItem,
    OfficeSuiteWindow, ShortcutRowItem, SlideElementItem, SlideThumbItem, UiTokens,
    WriterBlockItem, WriterOutlineItem, WriterTableRowItem,
};

const TEXT_UNDO_COALESCE_WINDOW: Duration = Duration::from_millis(800);

thread_local! {
    static ACTIVE_OFFICE_STATE: RefCell<Option<Weak<RefCell<OfficeState>>>> = const { RefCell::new(None) };
}

pub struct OfficeSuiteServices {
    pub settings_path: PathBuf,
    pub logger: DiagnosticLogger,
    pub tokio_handle: Option<tokio::runtime::Handle>,
    pub clipboard: Arc<dyn ClipboardBackend>,
}

#[derive(Debug, Clone)]
enum CalcUndoAction {
    Cell {
        coord: CellCoord,
        cell: Option<SheetCell>,
    },
    #[allow(dead_code)]
    Sheet(Box<CalcSheet>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResizeHandle {
    Nw,
    N,
    Ne,
    E,
    Se,
    S,
    Sw,
    W,
}

impl ResizeHandle {
    fn cursor_name(self) -> &'static str {
        match self {
            Self::Nw | Self::Se => "nwse",
            Self::Ne | Self::Sw => "nesw",
            Self::N | Self::S => "ns",
            Self::E | Self::W => "ew",
        }
    }
}

#[derive(Debug, Clone)]
enum SlideDragKind {
    Move {
        orig_x: f32,
        orig_y: f32,
    },
    Resize {
        handle: ResizeHandle,
        orig_x: f32,
        orig_y: f32,
        orig_w: f32,
        orig_h: f32,
    },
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
    anchor: Rc<RefCell<CellCoord>>,
    row_offset: Rc<Cell<usize>>,
    notify: ModelNotify,
}

impl LazyCalcRowModel {
    fn new(
        sheet: Rc<RefCell<CalcSheet>>,
        selected: Rc<RefCell<CellCoord>>,
        anchor: Rc<RefCell<CellCoord>>,
        row_offset: Rc<Cell<usize>>,
    ) -> Self {
        Self {
            sheet,
            selected,
            anchor,
            row_offset,
            notify: ModelNotify::default(),
        }
    }

    fn reset(&self) {
        self.notify.reset();
    }

    fn row_changed(&self, actual_row: usize) {
        let offset = self.row_offset.get();
        if actual_row >= offset {
            self.notify.row_changed(actual_row - offset);
        }
    }
}

fn build_calc_row_cells(
    sheet: &CalcSheet,
    actual_row: usize,
    sel: CellCoord,
    anchor: CellCoord,
) -> Vec<CalcCellItem> {
    let r0 = sel.row.min(anchor.row);
    let r1 = sel.row.max(anchor.row);
    let c0 = sel.col.min(anchor.col);
    let c1 = sel.col.max(anchor.col);
    let mut cells = Vec::with_capacity(sheet.cols);
    for c in 0..sheet.cols {
        let coord = CellCoord {
            row: actual_row,
            col: c,
        };
        let cell_opt = sheet.get_cell(coord);
        let text = cell_opt.map(|cell| cell.display_text()).unwrap_or_default();
        let bold = cell_opt.map(|cell| cell.bold).unwrap_or(false);
        let is_formula = cell_opt
            .map(|cell| cell.raw.trim_start().starts_with('='))
            .unwrap_or(false);
        let is_error = cell_opt
            .map(|cell| matches!(cell.value, CellValue::Error(_)))
            .unwrap_or(false);
        let is_numeric = cell_opt
            .map(|cell| matches!(cell.value, CellValue::Number(_)))
            .unwrap_or(false);
        let in_selection = actual_row >= r0 && actual_row <= r1 && c >= c0 && c <= c1;
        cells.push(CalcCellItem {
            col_idx: c as i32,
            text: text.into(),
            bold,
            is_formula,
            is_error,
            is_numeric,
            selected: sel == coord,
            in_selection,
        });
    }
    cells
}

impl Model for LazyCalcRowModel {
    type Data = CalcRowItem;

    fn row_count(&self) -> usize {
        self.sheet
            .borrow()
            .rows
            .saturating_sub(self.row_offset.get())
    }

    fn row_data(&self, row: usize) -> Option<Self::Data> {
        let sheet = self.sheet.borrow();
        let actual_row = row + self.row_offset.get();
        if actual_row >= sheet.rows {
            return None;
        }
        let sel = *self.selected.borrow();
        let anchor = *self.anchor.borrow();
        let cells = build_calc_row_cells(&sheet, actual_row, sel, anchor);
        Some(CalcRowItem {
            row_idx: actual_row as i32,
            row_label: format!("{}", actual_row + 1).into(),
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
    clipboard: Arc<dyn ClipboardBackend>,
    // Writer
    writer: WriterDocument,
    writer_selected: usize,
    writer_blocks_model: Rc<VecModel<WriterBlockItem>>,
    writer_undo: UndoStack<WriterDocument>,
    writer_dirty: bool,
    writer_path: Option<PathBuf>,
    writer_text_coalesce: Option<(usize, Instant)>,
    writer_title_coalesce: Option<Instant>,
    writer_find_cursor: usize,
    // Calc
    calc_workbook: CalcWorkbook,
    calc_sheet: Rc<RefCell<CalcSheet>>,
    calc_selected: Rc<RefCell<CellCoord>>,
    calc_anchor: Rc<RefCell<CellCoord>>,
    calc_row_offset: Rc<Cell<usize>>,
    calc_model: Rc<LazyCalcRowModel>,
    calc_headers_model: Rc<VecModel<CalcHeaderItem>>,
    calc_undo: UndoStack<CalcUndoAction>,
    calc_dirty: bool,
    calc_path: Option<PathBuf>,
    calc_chart_label_range: String,
    calc_chart_value_range: String,
    calc_clipboard_origin: Option<(CellCoord, String, Vec<Vec<String>>)>,
    // Slides
    slides: SlideDeck,
    active_slide: usize,
    selected_elem_id: Option<u64>,
    slide_elements_model: Rc<VecModel<SlideElementItem>>,
    slide_drag: Option<SlideDragSession>,
    slides_undo: UndoStack<SlideDeck>,
    slides_dirty: bool,
    slides_path: Option<PathBuf>,
    slides_text_coalesce: Option<(u64, Instant)>,
    slides_notes_coalesce: Option<(usize, Instant)>,
    slides_snap_enabled: bool,
    // Shared
    commands: CommandRegistry,
    suppress_text_sync: bool,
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
        let init_lang = if settings.language == "en" { "en" } else { "ja" };
        let _ = slint::select_bundled_translation(init_lang);
        ui.set_locale_code(init_lang.into());
        crate::UiI18n::get(ui).set_lang(init_lang.into());

        let calc_workbook = CalcWorkbook::sample_workbook();
        let calc_sheet = Rc::new(RefCell::new(calc_workbook.active().clone()));
        let calc_selected = Rc::new(RefCell::new(CellCoord { row: 7, col: 5 }));
        let calc_anchor = Rc::new(RefCell::new(CellCoord { row: 7, col: 5 }));
        let calc_row_offset = Rc::new(Cell::new(0usize));
        let calc_model = Rc::new(LazyCalcRowModel::new(
            calc_sheet.clone(),
            calc_selected.clone(),
            calc_anchor.clone(),
            calc_row_offset.clone(),
        ));
        let calc_headers_model = Rc::new(VecModel::default());

        let mut commands = CommandRegistry::new();
        for (id, title, cat, shortcut, desc) in [
            ("open-doc", "Open Document (Writer / Calc / Slides)", "File", "Ctrl+O", "Open .json / .md / .xlsx"),
            ("save-doc", "Save Active Document", "File", "Ctrl+S", "Save current document"),
            ("mode-writer", "Switch to Writer (Document)", "Mode", "", "Rich-block A4 editor + PDF export"),
            ("mode-calc", "Switch to Calc (Spreadsheet)", "Mode", "", "2D formula engine + XLSX + live chart"),
            ("mode-slides", "Switch to Slides (Presentation)", "Mode", "", "16:9 free-placement canvas + F5 show"),
            ("export-pdf", "Export Active Document to PDF", "File", "", "Pure-Rust pdf-writer export"),
            ("export-xlsx", "Export Calc Sheet to XLSX", "File", "", "Pure-Rust rust_xlsxwriter export"),
            ("present", "Start Slide Presentation", "Slides", "F5", "Full-window slideshow mode"),
            ("undo", "Undo Last Action", "Edit", "Ctrl+Z", "Revert last edit in active module"),
            ("redo", "Redo Action", "Edit", "Ctrl+Y", "Re-apply undone edit in active module"),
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
        ui.set_writer_outline_width(settings.pane_width_or("writer-outline", 200.0, 140.0, 320.0));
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
            clipboard: services.clipboard,
            writer: WriterDocument::sample_bilingual(),
            writer_selected: 0,
            writer_blocks_model: writer_blocks_model.clone(),
            writer_undo: UndoStack::new(128),
            writer_dirty: false,
            writer_path: None,
            writer_text_coalesce: None,
            writer_title_coalesce: None,
            writer_find_cursor: 0,
            calc_workbook,
            calc_sheet,
            calc_selected,
            calc_anchor,
            calc_row_offset,
            calc_model: calc_model.clone(),
            calc_headers_model: calc_headers_model.clone(),
            calc_undo: UndoStack::new(128),
            calc_dirty: false,
            calc_path: None,
            calc_chart_label_range: "A2:A7".into(),
            calc_chart_value_range: "F2:F7".into(),
            calc_clipboard_origin: None,
            slides,
            active_slide: 0,
            selected_elem_id: first_elem,
            slide_elements_model: slide_elements_model.clone(),
            slide_drag: None,
            slides_undo: UndoStack::new(128),
            slides_dirty: false,
            slides_path: None,
            slides_text_coalesce: None,
            slides_notes_coalesce: None,
            slides_snap_enabled: true,
            commands,
            suppress_text_sync: false,
            force_close: false,
        }));

        ACTIVE_OFFICE_STATE.with(|slot| {
            *slot.borrow_mut() = Some(Rc::downgrade(&state));
        });

        ui.set_writer_blocks(ModelRc::from(writer_blocks_model));
        ui.set_calc_headers(ModelRc::from(calc_headers_model));
        ui.set_calc_rows(ModelRc::from(calc_model));
        ui.set_slide_elements(ModelRc::from(slide_elements_model));

        Self::wire_callbacks(ui, &state);
        Self::refresh_commands(ui, &state, "");
        Self::sync_writer(ui, &state);
        Self::sync_calc_full(ui, &state);
        Self::sync_slides(ui, &state);
        Self::sync_undo_and_doc_bar(ui, &state.borrow());

        Rc::new(Self { state })
    }

    pub fn restore_window_size(&self, ui: &OfficeSuiteWindow) {
        let st = self.state.borrow();
        ui.window()
            .set_size(LogicalSize::new(st.settings.window_width, st.settings.window_height));
    }

    pub fn has_unsaved_changes(&self) -> bool {
        let st = self.state.borrow();
        st.writer_dirty || st.calc_dirty || st.slides_dirty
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

    #[cfg(test)]
    pub fn save_writer_to_path(&self, ui: &OfficeSuiteWindow, path: &Path) -> Result<(), String> {
        Self::save_writer_impl(ui, &self.state, path)
    }

    #[cfg(test)]
    pub fn load_writer_from_path(&self, ui: &OfficeSuiteWindow, path: &Path) -> Result<(), String> {
        Self::load_writer_impl(ui, &self.state, path)
    }

    #[cfg(test)]
    pub fn save_slides_to_path(&self, ui: &OfficeSuiteWindow, path: &Path) -> Result<(), String> {
        Self::save_slides_impl(ui, &self.state, path)
    }

    #[cfg(test)]
    pub fn load_slides_from_path(&self, ui: &OfficeSuiteWindow, path: &Path) -> Result<(), String> {
        Self::load_slides_impl(ui, &self.state, path)
    }

    fn save_writer_impl(
        ui: &OfficeSuiteWindow,
        state: &Rc<RefCell<OfficeState>>,
        path: &Path,
    ) -> Result<(), String> {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let data = {
            let s = state.borrow();
            if ext == "md" || ext == "markdown" {
                s.writer.to_markdown()
            } else {
                serde_json::to_string_pretty(&s.writer)
                    .map_err(|e| format!("JSON serialize error: {e}"))?
            }
        };
        std::fs::write(path, data).map_err(|e| format!("Write error: {e}"))?;
        {
            let mut s = state.borrow_mut();
            s.writer_dirty = false;
            s.writer_path = Some(path.to_path_buf());
            s.settings.record_recent_file(&path.display().to_string());
            let _ = save_settings_atomic(&s.settings_path, &s.settings);
        }
        Self::sync_undo_and_doc_bar(ui, &state.borrow());
        ui.set_status_text(format!("Saved Writer: {}", path.display()).into());
        Ok(())
    }

    fn load_writer_impl(
        ui: &OfficeSuiteWindow,
        state: &Rc<RefCell<OfficeState>>,
        path: &Path,
    ) -> Result<(), String> {
        let raw = std::fs::read_to_string(path).map_err(|e| format!("Read error: {e}"))?;
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let doc = if ext == "json" {
            serde_json::from_str::<WriterDocument>(&raw)
                .map_err(|e| format!("Writer JSON parse error: {e}"))?
        } else {
            let title = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Imported Document");
            WriterDocument::from_markdown(title, &raw)
        };
        {
            let mut s = state.borrow_mut();
            s.writer = doc;
            s.writer_selected = 0;
            s.writer_undo = UndoStack::new(128);
            s.writer_dirty = false;
            s.writer_path = Some(path.to_path_buf());
            s.writer_text_coalesce = None;
            s.settings.record_recent_file(&path.display().to_string());
            let _ = save_settings_atomic(&s.settings_path, &s.settings);
        }
        Self::sync_writer(ui, state);
        Self::sync_undo_and_doc_bar(ui, &state.borrow());
        ui.set_status_text(format!("Opened Writer: {}", path.display()).into());
        Ok(())
    }

    fn save_slides_impl(
        ui: &OfficeSuiteWindow,
        state: &Rc<RefCell<OfficeState>>,
        path: &Path,
    ) -> Result<(), String> {
        let json = {
            let s = state.borrow();
            serde_json::to_string_pretty(&s.slides)
                .map_err(|e| format!("Slides JSON serialize error: {e}"))?
        };
        std::fs::write(path, json).map_err(|e| format!("Write error: {e}"))?;
        {
            let mut s = state.borrow_mut();
            s.slides_dirty = false;
            s.slides_path = Some(path.to_path_buf());
            s.settings.record_recent_file(&path.display().to_string());
            let _ = save_settings_atomic(&s.settings_path, &s.settings);
        }
        Self::sync_undo_and_doc_bar(ui, &state.borrow());
        ui.set_status_text(format!("Saved Slides: {}", path.display()).into());
        Ok(())
    }

    fn load_slides_impl(
        ui: &OfficeSuiteWindow,
        state: &Rc<RefCell<OfficeState>>,
        path: &Path,
    ) -> Result<(), String> {
        let raw = std::fs::read_to_string(path).map_err(|e| format!("Read error: {e}"))?;
        let deck = serde_json::from_str::<SlideDeck>(&raw)
            .map_err(|e| format!("Slides JSON parse error: {e}"))?;
        if deck.slides.is_empty() {
            return Err("Slide deck has no slides".into());
        }
        {
            let mut s = state.borrow_mut();
            s.slides = deck;
            s.active_slide = 0;
            s.selected_elem_id = s.slides.slides[0].elements.first().map(|e| e.id);
            s.slides_undo = UndoStack::new(128);
            s.slides_dirty = false;
            s.slides_path = Some(path.to_path_buf());
            s.slides_text_coalesce = None;
            s.settings.record_recent_file(&path.display().to_string());
            let _ = save_settings_atomic(&s.settings_path, &s.settings);
        }
        Self::sync_slides(ui, state);
        Self::sync_undo_and_doc_bar(ui, &state.borrow());
        ui.set_status_text(format!("Opened Slides: {}", path.display()).into());
        Ok(())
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
            "calc" => Self::sync_calc_full(ui, &self.state),
            "slides" => Self::sync_slides(ui, &self.state),
            _ => {}
        }
        Self::sync_undo_and_doc_bar(ui, &self.state.borrow());
    }

    pub fn step_probe_calc(&self, ui: &OfficeSuiteWindow, tick: usize) {
        let dirty_rows = {
            let st = self.state.borrow();
            let mut sheet = st.calc_sheet.borrow_mut();
            let new_val = 12500.0 + ((tick % 20) as f64) * 350.0;
            sheet.set_cell_input_incremental(CellCoord { row: 1, col: 1 }, format!("{new_val:.0}"))
        };
        Self::sync_calc_dirty_rows(ui, &self.state, &dirty_rows);
    }

    fn wire_callbacks(ui: &OfficeSuiteWindow, state: &Rc<RefCell<OfficeState>>) {
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_set_mode(move |mode| {
                let Some(ui) = ui_w.upgrade() else { return };
                if ui.get_presenting() {
                    ui.set_presenting(false);
                    ui.window().set_fullscreen(false);
                }
                ui.set_calc_editing(false);
                ui.set_slide_inline_editing(false);
                ui.set_active_mode(mode.clone());
                match mode.as_str() {
                    "writer" => Self::sync_writer(&ui, &st),
                    "calc" => Self::sync_calc_full(&ui, &st),
                    "slides" => Self::sync_slides(&ui, &st),
                    _ => {}
                }
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
                ui.invoke_focus_root();
            });
        }

        {
            let ui_w = ui.as_weak();
            ui.on_set_presenting(move |active| {
                let Some(ui) = ui_w.upgrade() else { return };
                ui.set_slide_inline_editing(false);
                ui.set_presenting(active);
                ui.window().set_fullscreen(active);
            });
        }

        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_open_document(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let mode = ui.get_active_mode().to_string();
                if mode == "calc" {
                    ui.invoke_calc_import_xlsx();
                    return;
                }
                let Some(handle) = st.borrow().tokio_handle.clone() else {
                    return;
                };
                let parent = ui.window().window_handle();
                let dialog = if mode == "slides" {
                    rfd::AsyncFileDialog::new()
                        .set_title("Open Slides Deck (.json)")
                        .set_parent(&parent)
                        .add_filter("Slides JSON", &["json"])
                } else {
                    rfd::AsyncFileDialog::new()
                        .set_title("Open Writer Document (.json / .md)")
                        .set_parent(&parent)
                        .add_filter("Writer Document", &["json", "md", "markdown"])
                };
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
                            let res = if mode == "slides" {
                                Self::load_slides_impl(&ui, &st_rc, &path)
                            } else {
                                Self::load_writer_impl(&ui, &st_rc, &path)
                            };
                            if let Err(e) = res {
                                ui.set_status_text(e.into());
                            }
                        });
                    }
                });
            });
        }

        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_save_document(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let mode = ui.get_active_mode().to_string();
                match mode.as_str() {
                    "writer" => {
                        let existing = st.borrow().writer_path.clone();
                        if let Some(path) = existing {
                            if let Err(e) = Self::save_writer_impl(&ui, &st, &path) {
                                ui.set_status_text(e.into());
                            }
                            return;
                        }
                        let Some(handle) = st.borrow().tokio_handle.clone() else {
                            return;
                        };
                        let parent = ui.window().window_handle();
                        let dialog = rfd::AsyncFileDialog::new()
                            .set_title("Save Writer Document")
                            .set_parent(&parent)
                            .add_filter("Writer JSON", &["json"])
                            .add_filter("Markdown", &["md"])
                            .set_file_name("writer-document.json");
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
                                    if let Err(e) = Self::save_writer_impl(&ui, &st_rc, &path) {
                                        ui.set_status_text(e.into());
                                    }
                                });
                            }
                        });
                    }
                    "calc" => {
                        let existing = st.borrow().calc_path.clone();
                        if let Some(path) = existing {
                            let res = {
                                let mut s = st.borrow_mut();
                                let active_idx = s.calc_workbook.active_sheet;
                                let snap = s.calc_sheet.borrow().clone();
                                if let Some(slot) = s.calc_workbook.sheets.get_mut(active_idx) {
                                    *slot = snap;
                                }
                                s.calc_workbook.export_xlsx(&path)
                            };
                            match res {
                                Ok(()) => {
                                    {
                                        let mut s = st.borrow_mut();
                                        s.calc_dirty = false;
                                        s.settings.record_recent_file(&path.display().to_string());
                                        let _ = save_settings_atomic(&s.settings_path, &s.settings);
                                    }
                                    Self::sync_undo_and_doc_bar(&ui, &st.borrow());
                                    ui.set_status_text(format!("Saved Calc: {}", path.display()).into());
                                }
                                Err(e) => ui.set_status_text(format!("Save error: {e}").into()),
                            }
                        } else {
                            ui.invoke_calc_export_xlsx();
                        }
                    }
                    "slides" => {
                        let existing = st.borrow().slides_path.clone();
                        if let Some(path) = existing {
                            if let Err(e) = Self::save_slides_impl(&ui, &st, &path) {
                                ui.set_status_text(e.into());
                            }
                            return;
                        }
                        let Some(handle) = st.borrow().tokio_handle.clone() else {
                            return;
                        };
                        let parent = ui.window().window_handle();
                        let dialog = rfd::AsyncFileDialog::new()
                            .set_title("Save Slides Deck")
                            .set_parent(&parent)
                            .add_filter("Slides JSON", &["json"])
                            .set_file_name("slides-deck.json");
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
                                    if let Err(e) = Self::save_slides_impl(&ui, &st_rc, &path) {
                                        ui.set_status_text(e.into());
                                    }
                                });
                            }
                        });
                    }
                    _ => {}
                }
            });
        }

        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_save_document_as(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    match ui.get_active_mode().as_str() {
                        "writer" => s.writer_path = None,
                        "calc" => s.calc_path = None,
                        "slides" => s.slides_path = None,
                        _ => {}
                    }
                }
                ui.invoke_save_document();
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_open_recent_file(move |path_str| {
                let Some(ui) = ui_w.upgrade() else { return };
                let path = PathBuf::from(path_str.as_str());
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if matches!(ext.as_str(), "xlsx" | "xls" | "ods") {
                    match CalcWorkbook::import_xlsx(&path) {
                        Ok(wb) => {
                            {
                                let mut s = st.borrow_mut();
                                *s.calc_sheet.borrow_mut() = wb.active().clone();
                                s.calc_workbook = wb;
                                *s.calc_selected.borrow_mut() = CellCoord { row: 0, col: 0 };
                                *s.calc_anchor.borrow_mut() = CellCoord { row: 0, col: 0 };
                                s.calc_undo = UndoStack::new(128);
                                s.calc_dirty = false;
                                s.calc_path = Some(path.clone());
                                s.settings.record_recent_file(&path.display().to_string());
                                let _ = save_settings_atomic(&s.settings_path, &s.settings);
                            }
                            ui.set_active_mode("calc".into());
                            ui.set_calc_scroll_x(0.0);
                            Self::sync_calc_full(&ui, &st);
                            Self::sync_undo_and_doc_bar(&ui, &st.borrow());
                            ui.set_status_text(format!("Opened recent XLSX: {}", path.display()).into());
                        }
                        Err(e) => ui.set_status_text(format!("Recent open error: {e}").into()),
                    }
                } else if ext == "md" || ext == "markdown" {
                    ui.set_active_mode("writer".into());
                    if let Err(e) = Self::load_writer_impl(&ui, &st, &path) {
                        ui.set_status_text(e.into());
                    }
                } else if ext == "json" {
                    if let Ok(raw) = std::fs::read_to_string(&path)
                        && serde_json::from_str::<SlideDeck>(&raw).is_ok()
                    {
                        ui.set_active_mode("slides".into());
                        if let Err(e) = Self::load_slides_impl(&ui, &st, &path) {
                            ui.set_status_text(e.into());
                        }
                    } else {
                        ui.set_active_mode("writer".into());
                        if let Err(e) = Self::load_writer_impl(&ui, &st, &path) {
                            ui.set_status_text(e.into());
                        }
                    }
                }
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
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_toggle_locale(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let next = if ui.get_locale_code() == "ja" { "en" } else { "ja" };
                let _ = slint::select_bundled_translation(next);
                ui.set_locale_code(next.into());
                crate::UiI18n::get(&ui).set_lang(next.into());
                let mut s = st.borrow_mut();
                s.settings.language = next.to_string();
                let _ = save_settings_atomic(&s.settings_path, &s.settings);
            });
        }

        // Module-isolated Undo / Redo
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_undo(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                match ui.get_active_mode().as_str() {
                    "writer" => {
                        let rec = st.borrow_mut().writer_undo.undo();
                        if let Some(rec) = rec {
                            {
                                let mut s = st.borrow_mut();
                                s.writer = rec.before;
                                s.writer_selected =
                                    s.writer_selected.min(s.writer.blocks.len().saturating_sub(1));
                                s.writer_text_coalesce = None;
                                s.writer_dirty = s.writer_undo.can_undo();
                            }
                            Self::sync_writer(&ui, &st);
                            Self::sync_undo_and_doc_bar(&ui, &st.borrow());
                        }
                    }
                    "calc" => {
                        let rec = st.borrow_mut().calc_undo.undo();
                        if let Some(rec) = rec {
                            Self::apply_calc_undo_action(&ui, &st, rec.before);
                        }
                    }
                    "slides" => {
                        let rec = st.borrow_mut().slides_undo.undo();
                        if let Some(rec) = rec {
                            {
                                let mut s = st.borrow_mut();
                                s.slides = rec.before;
                                s.active_slide =
                                    s.active_slide.min(s.slides.slides.len().saturating_sub(1));
                                let active = s.active_slide;
                                let still_valid = s.selected_elem_id.is_some_and(|eid| {
                                    s.slides.slides[active].elements.iter().any(|e| e.id == eid)
                                });
                                if !still_valid {
                                    s.selected_elem_id =
                                        s.slides.slides[active].elements.first().map(|e| e.id);
                                }
                                s.slides_text_coalesce = None;
                                s.slides_dirty = s.slides_undo.can_undo();
                            }
                            Self::sync_slides(&ui, &st);
                            Self::sync_undo_and_doc_bar(&ui, &st.borrow());
                        }
                    }
                    _ => {}
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_redo(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                match ui.get_active_mode().as_str() {
                    "writer" => {
                        let rec = st.borrow_mut().writer_undo.redo();
                        if let Some(rec) = rec {
                            {
                                let mut s = st.borrow_mut();
                                s.writer = rec.after;
                                s.writer_selected =
                                    s.writer_selected.min(s.writer.blocks.len().saturating_sub(1));
                                s.writer_text_coalesce = None;
                                s.writer_dirty = true;
                            }
                            Self::sync_writer(&ui, &st);
                            Self::sync_undo_and_doc_bar(&ui, &st.borrow());
                        }
                    }
                    "calc" => {
                        let rec = st.borrow_mut().calc_undo.redo();
                        if let Some(rec) = rec {
                            Self::apply_calc_undo_action(&ui, &st, rec.after);
                        }
                    }
                    "slides" => {
                        let rec = st.borrow_mut().slides_undo.redo();
                        if let Some(rec) = rec {
                            {
                                let mut s = st.borrow_mut();
                                s.slides = rec.after;
                                s.active_slide =
                                    s.active_slide.min(s.slides.slides.len().saturating_sub(1));
                                let active = s.active_slide;
                                let still_valid = s.selected_elem_id.is_some_and(|eid| {
                                    s.slides.slides[active].elements.iter().any(|e| e.id == eid)
                                });
                                if !still_valid {
                                    s.selected_elem_id =
                                        s.slides.slides[active].elements.first().map(|e| e.id);
                                }
                                s.slides_text_coalesce = None;
                                s.slides_dirty = true;
                            }
                            Self::sync_slides(&ui, &st);
                            Self::sync_undo_and_doc_bar(&ui, &st.borrow());
                        }
                    }
                    _ => {}
                }
            });
        }

        // --- Writer callbacks ---
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_writer_select_block(move |idx| {
                let Some(ui) = ui_w.upgrade() else { return };
                if idx < 0 {
                    return;
                }
                {
                    let mut s = st.borrow_mut();
                    s.writer_selected = (idx as usize).min(s.writer.blocks.len().saturating_sub(1));
                    s.writer_text_coalesce = None;
                }
                Self::sync_writer(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_writer_update_text(move |txt| {
                let Some(ui) = ui_w.upgrade() else { return };
                let stats_text = {
                    let mut s = st.borrow_mut();
                    if s.suppress_text_sync {
                        return;
                    }
                    let idx = s.writer_selected;
                    if idx >= s.writer.blocks.len() {
                        return;
                    }
                    let new_str = txt.to_string();
                    if s.writer.blocks[idx].text == new_str {
                        return;
                    }
                    let now = Instant::now();
                    let should_push = !matches!(
                        s.writer_text_coalesce,
                        Some((last_idx, last_at))
                            if last_idx == idx
                                && now.duration_since(last_at) <= TEXT_UNDO_COALESCE_WINDOW
                    );
                    if should_push {
                        let before = s.writer.clone();
                        s.writer.blocks[idx].text = new_str;
                        let after = s.writer.clone();
                        s.writer_undo.push("Edit block text", before, after);
                    } else {
                        s.writer.blocks[idx].text = new_str;
                    }
                    s.writer_text_coalesce = Some((idx, now));
                    s.writer_dirty = true;
                    let (chars, words, pages) = s.writer.stats();
                    format!(
                        "Blocks: {} | Chars: {chars} | Words: {words} | A4 Pages: {pages}",
                        s.writer.blocks.len()
                    )
                };
                // Never write back into the active TextInput or mutate its model row during typing (IME safe).
                ui.set_writer_stats_text(stats_text.into());
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_writer_update_title(move |title| {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    if s.suppress_text_sync {
                        return;
                    }
                    let next = title.to_string();
                    if s.writer.title == next {
                        return;
                    }
                    let now = Instant::now();
                    let should_push = !matches!(
                        s.writer_title_coalesce,
                        Some(last_at) if now.duration_since(last_at) <= TEXT_UNDO_COALESCE_WINDOW
                    );
                    if should_push {
                        let before = s.writer.clone();
                        s.writer.title = next;
                        let after = s.writer.clone();
                        s.writer_undo.push("Edit title", before, after);
                    } else {
                        s.writer.title = next;
                    }
                    s.writer_title_coalesce = Some(now);
                    s.writer_dirty = true;
                }
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_writer_table_update_cell(move |blk_idx, row, col, val| {
                let Some(ui) = ui_w.upgrade() else { return };
                if blk_idx < 0 || row < 0 || col < 0 {
                    return;
                }
                let stats_text = {
                    let mut s = st.borrow_mut();
                    if s.suppress_text_sync {
                        return;
                    }
                    let bi = blk_idx as usize;
                    let before = s.writer.clone();
                    if !s
                        .writer
                        .update_table_cell(bi, row as usize, col as usize, val.as_str())
                    {
                        return;
                    }
                    let now = Instant::now();
                    let should_push = !matches!(
                        s.writer_text_coalesce,
                        Some((last_idx, last_at))
                            if last_idx == bi
                                && now.duration_since(last_at) <= TEXT_UNDO_COALESCE_WINDOW
                    );
                    if should_push {
                        let after = s.writer.clone();
                        s.writer_undo.push("Edit table cell", before, after);
                    }
                    s.writer_text_coalesce = Some((bi, now));
                    s.writer_dirty = true;
                    let (chars, words, pages) = s.writer.stats();
                    format!(
                        "Blocks: {} | Chars: {chars} | Words: {words} | A4 Pages: {pages}",
                        s.writer.blocks.len()
                    )
                };
                ui.set_writer_stats_text(stats_text.into());
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_writer_table_mutate(move |blk_idx, op| {
                let Some(ui) = ui_w.upgrade() else { return };
                if blk_idx < 0 {
                    return;
                }
                let changed = {
                    let mut s = st.borrow_mut();
                    let bi = blk_idx as usize;
                    let before = s.writer.clone();
                    let ok = match op.as_str() {
                        "add-row" => s.writer.add_table_row(bi),
                        "del-row" => s.writer.remove_table_row(bi),
                        "add-col" => s.writer.add_table_col(bi),
                        "del-col" => s.writer.remove_table_col(bi),
                        _ => false,
                    };
                    if ok {
                        let after = s.writer.clone();
                        s.writer_undo.push("Edit table structure", before, after);
                        s.writer_dirty = true;
                        s.writer_text_coalesce = None;
                    }
                    ok
                };
                if changed {
                    Self::sync_writer(&ui, &st);
                    Self::sync_undo_and_doc_bar(&ui, &st.borrow());
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_writer_find_next(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                Self::writer_find_step(&ui, &st, true);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_writer_find_prev(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                Self::writer_find_step(&ui, &st, false);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_writer_replace_current(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let query = ui.get_writer_find_query().to_string();
                let repl = ui.get_writer_replace_query().to_string();
                if query.is_empty() {
                    return;
                }
                let changed = {
                    let mut s = st.borrow_mut();
                    let idx = s.writer_selected;
                    if let Some(blk) = s.writer.blocks.get(idx)
                        && blk.text.contains(&query)
                    {
                        let before = s.writer.clone();
                        s.writer.blocks[idx].text = blk.text.replacen(&query, &repl, 1);
                        let after = s.writer.clone();
                        s.writer_undo.push("Replace text", before, after);
                        s.writer_dirty = true;
                        true
                    } else {
                        false
                    }
                };
                if changed {
                    Self::sync_writer(&ui, &st);
                    Self::sync_undo_and_doc_bar(&ui, &st.borrow());
                    Self::writer_find_step(&ui, &st, true);
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_writer_replace_all(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let query = ui.get_writer_find_query().to_string();
                let repl = ui.get_writer_replace_query().to_string();
                if query.is_empty() {
                    return;
                }
                let count = {
                    let mut s = st.borrow_mut();
                    let before = s.writer.clone();
                    let mut n = 0usize;
                    for blk in &mut s.writer.blocks {
                        let hits = blk.text.matches(&query).count();
                        if hits > 0 {
                            blk.text = blk.text.replace(&query, &repl);
                            n += hits;
                        }
                    }
                    if n > 0 {
                        let after = s.writer.clone();
                        s.writer_undo.push("Replace all", before, after);
                        s.writer_dirty = true;
                    }
                    n
                };
                if count > 0 {
                    Self::sync_writer(&ui, &st);
                    Self::sync_undo_and_doc_bar(&ui, &st.borrow());
                    ui.set_writer_find_status(format!("Replaced {count}").into());
                } else {
                    ui.set_writer_find_status("0 matches".into());
                }
            });
        }
        {
            let ui_w = ui.as_weak();
            ui.on_writer_close_find(move || {
                if let Some(ui) = ui_w.upgrade() {
                    ui.set_writer_find_open(false);
                    ui.set_writer_replace_open(false);
                    ui.set_writer_find_status("".into());
                }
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
                    let new_idx = s
                        .writer
                        .insert_after(Some(sel), BlockKind::from_str_id(kind_str.as_str()));
                    s.writer_selected = new_idx;
                    s.writer_text_coalesce = None;
                    let after = s.writer.clone();
                    s.writer_undo.push("Add block", before, after);
                    s.writer_dirty = true;
                }
                Self::sync_writer(&ui, &st);
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_writer_set_block_kind(move |kind_str| {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let sel = s.writer_selected;
                    let before = s.writer.clone();
                    if s.writer.set_block_kind(sel, BlockKind::from_str_id(kind_str.as_str())) {
                        let after = s.writer.clone();
                        s.writer_undo.push("Change block type", before, after);
                        s.writer_dirty = true;
                        s.writer_text_coalesce = None;
                    }
                }
                Self::sync_writer(&ui, &st);
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_writer_set_font_size(move |sz| {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let sel = s.writer_selected;
                    let before = s.writer.clone();
                    if s.writer.set_block_font_size(sel, sz as f32) {
                        let after = s.writer.clone();
                        s.writer_undo.push("Set font size", before, after);
                        s.writer_dirty = true;
                    }
                }
                Self::sync_writer(&ui, &st);
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_writer_set_color(move |hex| {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let sel = s.writer_selected;
                    let before = s.writer.clone();
                    if s.writer.set_block_color(sel, hex.as_str()) {
                        let after = s.writer.clone();
                        s.writer_undo.push("Set text color", before, after);
                        s.writer_dirty = true;
                    }
                }
                Self::sync_writer(&ui, &st);
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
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
                        s.writer_selected = sel.saturating_sub(1).min(s.writer.blocks.len().saturating_sub(1));
                        s.writer_text_coalesce = None;
                        let after = s.writer.clone();
                        s.writer_undo.push("Delete block", before, after);
                        s.writer_dirty = true;
                    }
                }
                Self::sync_writer(&ui, &st);
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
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
                        s.writer_text_coalesce = None;
                        let after = s.writer.clone();
                        s.writer_undo.push("Move block", before, after);
                        s.writer_dirty = true;
                    }
                }
                Self::sync_writer(&ui, &st);
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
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
                        s.writer_undo.push("Toggle bold", before, after);
                        s.writer_dirty = true;
                    }
                }
                Self::sync_writer(&ui, &st);
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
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
                        s.writer_undo.push("Toggle italic", before, after);
                        s.writer_dirty = true;
                    }
                }
                Self::sync_writer(&ui, &st);
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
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
                            s.writer_undo.push("Set alignment", before, after);
                            s.writer_dirty = true;
                        }
                    }
                }
                Self::sync_writer(&ui, &st);
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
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
                                    s.logger.record(
                                        "INFO",
                                        "export",
                                        &format!("Exported Writer PDF {}", path.display()),
                                    );
                                    ui.set_status_text(
                                        format!(
                                            "Exported Writer PDF ({:.1} KiB)",
                                            bytes.len() as f64 / 1024.0
                                        )
                                        .into(),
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
                                    st_rc.borrow_mut().writer_dirty = false;
                                    Self::sync_undo_and_doc_bar(&ui, &st_rc.borrow());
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
                Self::select_calc_cell_impl(&ui, &st, row, col, false);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_calc_select_cell_range(move |row, col, extend| {
                let Some(ui) = ui_w.upgrade() else { return };
                Self::select_calc_cell_impl(&ui, &st, row, col, extend);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_calc_formula_insert_ref(move |row, col, extend| {
                let Some(ui) = ui_w.upgrade() else { return };
                if row < 0 || col < 0 {
                    return;
                }
                let current = ui.get_calc_editing_text().to_string();
                let trimmed = current.trim_end();
                let can_insert = trimmed.starts_with('=')
                    && trimmed.chars().last().is_some_and(|ch| {
                        matches!(ch, '=' | '(' | ',' | ':' | '+' | '-' | '*' | '/' | '&' | '<' | '>')
                    });
                if !can_insert {
                    ui.set_calc_editing(false);
                    ui.set_calc_editing_row(-1);
                    ui.set_calc_editing_col(-1);
                    Self::select_calc_cell_impl(&ui, &st, row, col, extend);
                    return;
                }
                let clicked = CellCoord {
                    row: row as usize,
                    col: col as usize,
                };
                let ref_str = if extend {
                    let anchor = *st.borrow().calc_anchor.borrow();
                    format!("{}:{}", anchor.to_a1(), clicked.to_a1())
                } else {
                    clicked.to_a1()
                };
                let updated = format!("{current}{ref_str}");
                ui.set_calc_editing_text(updated.clone().into());
                ui.set_calc_formula_input(updated.into());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_calc_copy_selection(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                Self::calc_copy_or_cut(&ui, &st, false);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_calc_cut_selection(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                Self::calc_copy_or_cut(&ui, &st, true);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_calc_paste_selection(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                Self::calc_paste_impl(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_calc_select_sheet(move |idx| {
                let Some(ui) = ui_w.upgrade() else { return };
                if idx < 0 {
                    return;
                }
                let target = idx as usize;
                let switched = {
                    let mut s = st.borrow_mut();
                    if target >= s.calc_workbook.sheets.len() || target == s.calc_workbook.active_sheet {
                        false
                    } else {
                        let cur = s.calc_workbook.active_sheet;
                        let snap = s.calc_sheet.borrow().clone();
                        s.calc_workbook.sheets[cur] = snap;
                        s.calc_workbook.active_sheet = target;
                        *s.calc_sheet.borrow_mut() = s.calc_workbook.sheets[target].clone();
                        *s.calc_selected.borrow_mut() = CellCoord { row: 0, col: 0 };
                        *s.calc_anchor.borrow_mut() = CellCoord { row: 0, col: 0 };
                        true
                    }
                };
                if switched {
                    ui.set_calc_scroll_x(0.0);
                    Self::sync_calc_full(&ui, &st);
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_calc_add_sheet(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let cur = s.calc_workbook.active_sheet;
                    let snap = s.calc_sheet.borrow().clone();
                    s.calc_workbook.sheets[cur] = snap;
                    let next_num = s.calc_workbook.sheets.len() + 1;
                    let idx = s.calc_workbook.add_sheet(format!("Sheet {next_num}"));
                    *s.calc_sheet.borrow_mut() = s.calc_workbook.sheets[idx].clone();
                    *s.calc_selected.borrow_mut() = CellCoord { row: 0, col: 0 };
                    *s.calc_anchor.borrow_mut() = CellCoord { row: 0, col: 0 };
                    s.calc_dirty = true;
                }
                ui.set_calc_scroll_x(0.0);
                Self::sync_calc_full(&ui, &st);
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_calc_delete_sheet(move |idx| {
                let Some(ui) = ui_w.upgrade() else { return };
                if idx < 0 {
                    return;
                }
                let removed = {
                    let mut s = st.borrow_mut();
                    let cur = s.calc_workbook.active_sheet;
                    let snap = s.calc_sheet.borrow().clone();
                    s.calc_workbook.sheets[cur] = snap;
                    if s.calc_workbook.remove_sheet(idx as usize) {
                        let active = s.calc_workbook.active_sheet;
                        *s.calc_sheet.borrow_mut() = s.calc_workbook.sheets[active].clone();
                        *s.calc_selected.borrow_mut() = CellCoord { row: 0, col: 0 };
                        *s.calc_anchor.borrow_mut() = CellCoord { row: 0, col: 0 };
                        s.calc_dirty = true;
                        true
                    } else {
                        false
                    }
                };
                if removed {
                    ui.set_calc_scroll_x(0.0);
                    Self::sync_calc_full(&ui, &st);
                    Self::sync_undo_and_doc_bar(&ui, &st.borrow());
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_calc_row_col_op(move |op| {
                let Some(ui) = ui_w.upgrade() else { return };
                let changed = {
                    let mut s = st.borrow_mut();
                    let sel = *s.calc_selected.borrow();
                    let before = s.calc_sheet.borrow().clone();
                    let ok = match op.as_str() {
                        "ins-row" => {
                            s.calc_sheet.borrow_mut().insert_row(sel.row);
                            true
                        }
                        "del-row" => s.calc_sheet.borrow_mut().delete_row(sel.row),
                        "ins-col" => {
                            s.calc_sheet.borrow_mut().insert_col(sel.col);
                            true
                        }
                        "del-col" => s.calc_sheet.borrow_mut().delete_col(sel.col),
                        _ => false,
                    };
                    if ok {
                        let after = s.calc_sheet.borrow().clone();
                        s.calc_undo.push(
                            format!("Calc {op}"),
                            CalcUndoAction::Sheet(Box::new(before)),
                            CalcUndoAction::Sheet(Box::new(after)),
                        );
                        s.calc_dirty = true;
                    }
                    ok
                };
                if changed {
                    Self::sync_calc_full(&ui, &st);
                    Self::sync_undo_and_doc_bar(&ui, &st.borrow());
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_calc_sort_col(move |asc| {
                let Some(ui) = ui_w.upgrade() else { return };
                let changed = {
                    let mut s = st.borrow_mut();
                    let col = s.calc_selected.borrow().col;
                    let before = s.calc_sheet.borrow().clone();
                    let ok = s.calc_sheet.borrow_mut().sort_by_column(col, asc, true);
                    if ok {
                        let after = s.calc_sheet.borrow().clone();
                        s.calc_undo.push(
                            if asc { "Sort Asc" } else { "Sort Desc" },
                            CalcUndoAction::Sheet(Box::new(before)),
                            CalcUndoAction::Sheet(Box::new(after)),
                        );
                        s.calc_dirty = true;
                    }
                    ok
                };
                if changed {
                    Self::sync_calc_full(&ui, &st);
                    Self::sync_undo_and_doc_bar(&ui, &st.borrow());
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_calc_toggle_freeze_row1(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let next = !ui.get_calc_freeze_row1();
                ui.set_calc_freeze_row1(next);
                st.borrow()
                    .calc_row_offset
                    .set(if next { 1 } else { 0 });
                Self::sync_calc_full(&ui, &st);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_calc_update_chart_range(move |lbl_r, val_r| {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    s.calc_chart_label_range = lbl_r.to_string();
                    s.calc_chart_value_range = val_r.to_string();
                }
                Self::sync_calc_dirty_rows(&ui, &st, &[]);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_calc_chart_use_selection(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let (lbl_r, val_r) = {
                    let mut s = st.borrow_mut();
                    let a = *s.calc_anchor.borrow();
                    let b = *s.calc_selected.borrow();
                    let r0 = a.row.min(b.row);
                    let r1 = a.row.max(b.row);
                    let c0 = a.col.min(b.col);
                    let c1 = a.col.max(b.col);
                    let lbl_r = format!(
                        "{}:{}",
                        CellCoord { row: r0, col: c0 }.to_a1(),
                        CellCoord { row: r1, col: c0 }.to_a1()
                    );
                    let val_r = format!(
                        "{}:{}",
                        CellCoord { row: r0, col: c1 }.to_a1(),
                        CellCoord { row: r1, col: c1 }.to_a1()
                    );
                    s.calc_chart_label_range = lbl_r.clone();
                    s.calc_chart_value_range = val_r.clone();
                    (lbl_r, val_r)
                };
                ui.set_calc_chart_label_range(lbl_r.into());
                ui.set_calc_chart_value_range(val_r.into());
                Self::sync_calc_dirty_rows(&ui, &st, &[]);
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_calc_commit_formula(move |input| {
                let Some(ui) = ui_w.upgrade() else { return };
                let dirty_rows = {
                    let mut s = st.borrow_mut();
                    let coord = *s.calc_selected.borrow();
                    let before_cell = s.calc_sheet.borrow().get_cell(coord).cloned();
                    let before_raw = before_cell
                        .as_ref()
                        .map(|c| c.raw.clone())
                        .unwrap_or_default();
                    let after_raw = input.to_string();
                    if before_raw != after_raw {
                        let rows = s
                            .calc_sheet
                            .borrow_mut()
                            .set_cell_input_incremental(coord, after_raw);
                        let after_cell = s.calc_sheet.borrow().get_cell(coord).cloned();
                        s.calc_undo.push(
                            format!("Edit {}", coord.to_a1()),
                            CalcUndoAction::Cell {
                                coord,
                                cell: before_cell,
                            },
                            CalcUndoAction::Cell {
                                coord,
                                cell: after_cell,
                            },
                        );
                        s.calc_dirty = true;
                        rows
                    } else {
                        Vec::new()
                    }
                };
                Self::sync_calc_dirty_rows(&ui, &st, &dirty_rows);
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
                ui.set_status_text("Formula recalculated (incremental)".into());
            });
        }
        {
            let ui_w = ui.as_weak();
            ui.on_calc_clear_cell(move || {
                if let Some(ui) = ui_w.upgrade() {
                    ui.invoke_calc_commit_formula("".into());
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_calc_set_format(move |fmt_id| {
                let Some(ui) = ui_w.upgrade() else { return };
                let fmt = match fmt_id.as_str() {
                    "comma" => NumberFormat::Comma,
                    "currency" => NumberFormat::Currency,
                    "percent" => NumberFormat::Percent,
                    "fixed2" => NumberFormat::Fixed2,
                    _ => NumberFormat::General,
                };
                let dirty_rows = {
                    let mut s = st.borrow_mut();
                    let coord = *s.calc_selected.borrow();
                    let before = s.calc_sheet.borrow().get_cell(coord).cloned();
                    let rows = s.calc_sheet.borrow_mut().set_cell_format(coord, fmt);
                    if !rows.is_empty() {
                        let after = s.calc_sheet.borrow().get_cell(coord).cloned();
                        s.calc_undo.push(
                            format!("Format {}", coord.to_a1()),
                            CalcUndoAction::Cell {
                                coord,
                                cell: before,
                            },
                            CalcUndoAction::Cell { coord, cell: after },
                        );
                        s.calc_dirty = true;
                    }
                    rows
                };
                Self::sync_calc_dirty_rows(&ui, &st, &dirty_rows);
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_calc_toggle_bold(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let dirty_rows = {
                    let mut s = st.borrow_mut();
                    let coord = *s.calc_selected.borrow();
                    let before = s.calc_sheet.borrow().get_cell(coord).cloned();
                    let rows = s.calc_sheet.borrow_mut().toggle_cell_bold(coord);
                    if !rows.is_empty() {
                        let after = s.calc_sheet.borrow().get_cell(coord).cloned();
                        s.calc_undo.push(
                            format!("Bold {}", coord.to_a1()),
                            CalcUndoAction::Cell {
                                coord,
                                cell: before,
                            },
                            CalcUndoAction::Cell { coord, cell: after },
                        );
                        s.calc_dirty = true;
                    }
                    rows
                };
                Self::sync_calc_dirty_rows(&ui, &st, &dirty_rows);
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_calc_resize_col(move |col, new_w| {
                let Some(ui) = ui_w.upgrade() else { return };
                if col < 0 {
                    return;
                }
                let c = col as usize;
                let (changed, total_w, hdr_model, clamped) = {
                    let s = st.borrow();
                    let mut sheet = s.calc_sheet.borrow_mut();
                    let changed = sheet.set_col_width(c, new_w);
                    let total_w: f32 = (0..sheet.cols).map(|i| sheet.col_width(i)).sum();
                    let clamped = sheet.col_width(c);
                    (changed, total_w, s.calc_headers_model.clone(), clamped)
                };
                if changed {
                    if let Some(mut item) = hdr_model.row_data(c) {
                        item.width_px = clamped;
                        hdr_model.set_row_data(c, item);
                    }
                    ui.set_calc_total_width(total_w);
                }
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
                            match CalcWorkbook::import_xlsx(&path) {
                                Ok(loaded_wb) => {
                                    {
                                        let mut s = st_rc.borrow_mut();
                                        *s.calc_sheet.borrow_mut() = loaded_wb.active().clone();
                                        s.calc_workbook = loaded_wb;
                                        *s.calc_selected.borrow_mut() = CellCoord { row: 0, col: 0 };
                                        *s.calc_anchor.borrow_mut() = CellCoord { row: 0, col: 0 };
                                        // Only reset Calc undo stack; never wipe Writer or Slides history.
                                        s.calc_undo = UndoStack::new(128);
                                        s.calc_dirty = false;
                                        s.calc_path = Some(path.clone());
                                        s.settings.record_recent_file(&path.display().to_string());
                                        let _ = save_settings_atomic(&s.settings_path, &s.settings);
                                    }
                                    ui.set_calc_scroll_x(0.0);
                                    Self::sync_calc_full(&ui, &st_rc);
                                    Self::sync_undo_and_doc_bar(&ui, &st_rc.borrow());
                                    ui.set_status_text("Imported XLSX workbook".into());
                                }
                                Err(e) => {
                                    ui.set_status_text(format!("XLSX import error: {e}").into())
                                }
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
                            let res = {
                                let mut s = st_rc.borrow_mut();
                                let cur = s.calc_workbook.active_sheet;
                                let snap = s.calc_sheet.borrow().clone();
                                if let Some(slot) = s.calc_workbook.sheets.get_mut(cur) {
                                    *slot = snap;
                                }
                                s.calc_workbook.export_xlsx(&path)
                            };
                            match res {
                                Ok(()) => {
                                    {
                                        let mut s = st_rc.borrow_mut();
                                        s.calc_dirty = false;
                                        s.calc_path = Some(path.clone());
                                        s.settings.record_recent_file(&path.display().to_string());
                                        let _ = save_settings_atomic(&s.settings_path, &s.settings);
                                    }
                                    Self::sync_undo_and_doc_bar(&ui, &st_rc.borrow());
                                    ui.set_status_text("Exported real XLSX workbook".into());
                                }
                                Err(e) => {
                                    ui.set_status_text(format!("XLSX export error: {e}").into())
                                }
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
                                    ui.set_status_text("Exported Calc CSV".into());
                                }
                                Err(e) => {
                                    ui.set_status_text(format!("CSV export error: {e}").into())
                                }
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
                if idx < 0 {
                    return;
                }
                ui.set_slide_inline_editing(false);
                {
                    let mut s = st.borrow_mut();
                    let u = idx as usize;
                    if u < s.slides.slides.len() {
                        s.active_slide = u;
                        s.selected_elem_id = s.slides.slides[u].elements.first().map(|e| e.id);
                        s.slides_text_coalesce = None;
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
                ui.set_slide_inline_editing(false);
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
                    s.slides_text_coalesce = None;
                    let after = s.slides.clone();
                    s.slides_undo.push("Add slide", before, after);
                    s.slides_dirty = true;
                }
                Self::sync_slides(&ui, &st);
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_duplicate(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                ui.set_slide_inline_editing(false);
                {
                    let mut s = st.borrow_mut();
                    let active = s.active_slide;
                    let before = s.slides.clone();
                    if let Some(new_idx) = s.slides.duplicate_slide(active) {
                        s.active_slide = new_idx;
                        s.selected_elem_id =
                            s.slides.slides[new_idx].elements.first().map(|e| e.id);
                        s.slides_text_coalesce = None;
                        let after = s.slides.clone();
                        s.slides_undo.push("Duplicate slide", before, after);
                        s.slides_dirty = true;
                    }
                }
                Self::sync_slides(&ui, &st);
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_delete(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                ui.set_slide_inline_editing(false);
                {
                    let mut s = st.borrow_mut();
                    let active = s.active_slide;
                    let before = s.slides.clone();
                    if s.slides.delete_slide(active) {
                        s.active_slide = active.min(s.slides.slides.len().saturating_sub(1));
                        s.selected_elem_id =
                            s.slides.slides[s.active_slide].elements.first().map(|e| e.id);
                        s.slides_text_coalesce = None;
                        let after = s.slides.clone();
                        s.slides_undo.push("Delete slide", before, after);
                        s.slides_dirty = true;
                    }
                }
                Self::sync_slides(&ui, &st);
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_add_element(move |kind_str| {
                let Some(ui) = ui_w.upgrade() else { return };
                ui.set_slide_inline_editing(false);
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
                        SlideElementKind::AccentCard => {
                            (320.0, 120.0, "#1e3a8a", "#3b82f6", "Callout Card")
                        }
                        SlideElementKind::Rect => (240.0, 100.0, "#1e293b", "#38bdf8", "Shape"),
                        SlideElementKind::TextBox => {
                            (360.0, 70.0, "#00000000", "#64748b", "Editable Text")
                        }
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
                    s.slides_text_coalesce = None;
                    let after = s.slides.clone();
                    s.slides_undo.push("Add element", before, after);
                    s.slides_dirty = true;
                }
                Self::sync_slides(&ui, &st);
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_select_element(move |id| {
                let Some(ui) = ui_w.upgrade() else { return };
                ui.set_slide_inline_editing(false);
                {
                    let mut s = st.borrow_mut();
                    s.selected_elem_id = if id >= 0 { Some(id as u64) } else { None };
                    s.slides_text_coalesce = None;
                }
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
                    if s.slides.move_element(active, id as u64, nx, ny) {
                        s.slides_dirty = true;
                    }
                }
                Self::sync_slides(&ui, &st);
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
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
                    if s.slides.resize_element(active, id as u64, nw, nh) {
                        s.slides_dirty = true;
                    }
                }
                Self::sync_slides(&ui, &st);
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_update_elem_text(move |txt| {
                let Some(ui) = ui_w.upgrade() else { return };
                let updated_elem: Option<(usize, SlideElementItem)> = {
                    let mut s = st.borrow_mut();
                    if s.suppress_text_sync {
                        return;
                    }
                    let active = s.active_slide;
                    let Some(eid) = s.selected_elem_id else {
                        return;
                    };
                    let new_str = txt.to_string();
                    let unchanged = s
                        .slides
                        .slides
                        .get(active)
                        .and_then(|sl| sl.elements.iter().find(|e| e.id == eid))
                        .is_some_and(|e| e.text == new_str);
                    if unchanged {
                        return;
                    }
                    let now = Instant::now();
                    let should_push = !matches!(
                        s.slides_text_coalesce,
                        Some((last_id, last_at))
                            if last_id == eid
                                && now.duration_since(last_at) <= TEXT_UNDO_COALESCE_WINDOW
                    );
                    if should_push {
                        let before = s.slides.clone();
                        if let Some(slide) = s.slides.slides.get_mut(active)
                            && let Some(el) = slide.elements.iter_mut().find(|e| e.id == eid)
                        {
                            el.text = new_str;
                        }
                        let after = s.slides.clone();
                        s.slides_undo.push("Edit element text", before, after);
                    } else if let Some(slide) = s.slides.slides.get_mut(active)
                        && let Some(el) = slide.elements.iter_mut().find(|e| e.id == eid)
                    {
                        el.text = new_str;
                    }
                    s.slides_text_coalesce = Some((eid, now));
                    s.slides_dirty = true;
                    s.slides.slides.get(active).and_then(|sl| {
                        sl.elements
                            .iter()
                            .enumerate()
                            .find(|(_, e)| e.id == eid)
                            .map(|(idx, el)| (idx, Self::to_slide_elem_item(el, true)))
                    })
                };
                // Partial 1-element model update; never write back `slide-elem-text` while typing (IME safe).
                if let Some((idx, item)) = updated_elem {
                    let model = st.borrow().slide_elements_model.clone();
                    if idx < model.row_count() {
                        model.set_row_data(idx, item);
                    }
                }
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_stage_double_click(move |sx, sy| {
                let Some(ui) = ui_w.upgrade() else { return };
                let hit = {
                    let mut s = st.borrow_mut();
                    let active = s.active_slide.min(s.slides.slides.len().saturating_sub(1));
                    let found = s.slides.slides.get(active).and_then(|sl| {
                        sl.elements.iter().rev().find_map(|e| {
                            if sx >= e.x
                                && sx <= e.x + e.width
                                && sy >= e.y
                                && sy <= e.y + e.height
                            {
                                Some(e.id)
                            } else {
                                None
                            }
                        })
                    });
                    if let Some(eid) = found {
                        s.selected_elem_id = Some(eid);
                        s.slide_drag = None;
                        true
                    } else {
                        false
                    }
                };
                if hit {
                    Self::sync_slides(&ui, &st);
                    ui.set_slide_inline_editing(true);
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_stage_hover(move |sx, sy| {
                let Some(ui) = ui_w.upgrade() else { return };
                let cursor = {
                    let s = st.borrow();
                    let active = s.active_slide.min(s.slides.slides.len().saturating_sub(1));
                    let Some(sl) = s.slides.slides.get(active) else {
                        return;
                    };
                    if let Some(eid) = s.selected_elem_id
                        && let Some(el) = sl.elements.iter().find(|e| e.id == eid)
                        && let Some(handle) = Self::hit_resize_handle(el, sx, sy)
                    {
                        handle.cursor_name()
                    } else if sl.elements.iter().rev().any(|e| {
                        sx >= e.x && sx <= e.x + e.width && sy >= e.y && sy <= e.y + e.height
                    }) {
                        "move"
                    } else {
                        "default"
                    }
                };
                if ui.get_slide_hover_cursor().as_str() != cursor {
                    ui.set_slide_hover_cursor(cursor.into());
                }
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

                    // 1. Check 8-point resize handles of currently selected element
                    let resize_hit = sel_id.and_then(|eid| {
                        s.slides.slides.get(active).and_then(|sl| {
                            sl.elements.iter().find(|e| e.id == eid).and_then(|e| {
                                Self::hit_resize_handle(e, sx, sy)
                                    .map(|handle| (e.id, handle, e.x, e.y, e.width, e.height))
                            })
                        })
                    });

                    if let Some((eid, handle, orig_x, orig_y, orig_w, orig_h)) = resize_hit {
                        let before_deck = s.slides.clone();
                        s.slide_drag = Some(SlideDragSession {
                            elem_id: eid,
                            start_sx: sx,
                            start_sy: sy,
                            kind: SlideDragKind::Resize {
                                handle,
                                orig_x,
                                orig_y,
                                orig_w,
                                orig_h,
                            },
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
                let (partial, gx, gy) = {
                    let mut s = st.borrow_mut();
                    let Some(drag) = s.slide_drag.clone() else {
                        return;
                    };
                    let dx = sx - drag.start_sx;
                    let dy = sy - drag.start_sy;
                    let active = s.active_slide;
                    let mut guide_x: Option<f32> = None;
                    let mut guide_y: Option<f32> = None;
                    let ok = match drag.kind {
                        SlideDragKind::Move { orig_x, orig_y } => {
                            let mut target_x = orig_x + dx;
                            let mut target_y = orig_y + dy;
                            if s.slides_snap_enabled
                                && let Some(sl) = s.slides.slides.get(active)
                                && let Some(cur_el) =
                                    sl.elements.iter().find(|e| e.id == drag.elem_id)
                            {
                                let (sx_snap, gx, sy_snap, gy) = compute_slide_snap(
                                    sl,
                                    drag.elem_id,
                                    target_x,
                                    target_y,
                                    cur_el.width,
                                    cur_el.height,
                                );
                                target_x = sx_snap;
                                target_y = sy_snap;
                                guide_x = gx;
                                guide_y = gy;
                            }
                            s.slides.move_element(active, drag.elem_id, target_x, target_y)
                        }
                        SlideDragKind::Resize {
                            handle,
                            orig_x,
                            orig_y,
                            orig_w,
                            orig_h,
                        } => {
                            let (mut nx, mut ny, mut nw, mut nh) = (orig_x, orig_y, orig_w, orig_h);
                            match handle {
                                ResizeHandle::Se => {
                                    nw = orig_w + dx;
                                    nh = orig_h + dy;
                                }
                                ResizeHandle::E => {
                                    nw = orig_w + dx;
                                }
                                ResizeHandle::S => {
                                    nh = orig_h + dy;
                                }
                                ResizeHandle::W => {
                                    let clamped_dx = dx.min(orig_w - 60.0);
                                    nx = orig_x + clamped_dx;
                                    nw = orig_w - clamped_dx;
                                }
                                ResizeHandle::N => {
                                    let clamped_dy = dy.min(orig_h - 36.0);
                                    ny = orig_y + clamped_dy;
                                    nh = orig_h - clamped_dy;
                                }
                                ResizeHandle::Nw => {
                                    let clamped_dx = dx.min(orig_w - 60.0);
                                    let clamped_dy = dy.min(orig_h - 36.0);
                                    nx = orig_x + clamped_dx;
                                    nw = orig_w - clamped_dx;
                                    ny = orig_y + clamped_dy;
                                    nh = orig_h - clamped_dy;
                                }
                                ResizeHandle::Ne => {
                                    let clamped_dy = dy.min(orig_h - 36.0);
                                    nw = orig_w + dx;
                                    ny = orig_y + clamped_dy;
                                    nh = orig_h - clamped_dy;
                                }
                                ResizeHandle::Sw => {
                                    let clamped_dx = dx.min(orig_w - 60.0);
                                    nx = orig_x + clamped_dx;
                                    nw = orig_w - clamped_dx;
                                    nh = orig_h + dy;
                                }
                            }
                            s.slides
                                .set_element_geometry(active, drag.elem_id, nx, ny, nw, nh)
                        }
                    };
                    let partial = if ok && (dx.abs() > 0.5 || dy.abs() > 0.5) {
                        if let Some(d) = s.slide_drag.as_mut() {
                            d.changed = true;
                        }
                        s.slides.slides.get(active).and_then(|sl| {
                            sl.elements
                                .iter()
                                .enumerate()
                                .find(|(_, e)| e.id == drag.elem_id)
                                .map(|(idx, el)| {
                                    (
                                        idx,
                                        Self::to_slide_elem_item(el, true),
                                        el.x.round() as i32,
                                        el.y.round() as i32,
                                        el.width.round() as i32,
                                        el.height.round() as i32,
                                    )
                                })
                        })
                    } else {
                        None
                    };
                    (partial, guide_x, guide_y)
                };
                ui.set_slide_guide_x_visible(gx.is_some());
                if let Some(x) = gx {
                    ui.set_slide_guide_x(x);
                }
                ui.set_slide_guide_y_visible(gy.is_some());
                if let Some(y) = gy {
                    ui.set_slide_guide_y(y);
                }
                // 1-element partial model update during drag (no full thumbnail rebuild).
                if let Some((idx, item, ex, ey, ew, eh)) = partial {
                    let model = st.borrow().slide_elements_model.clone();
                    if idx < model.row_count() {
                        model.set_row_data(idx, item);
                    }
                    ui.set_slide_elem_x(ex);
                    ui.set_slide_elem_y(ey);
                    ui.set_slide_elem_w(ew);
                    ui.set_slide_elem_h(eh);
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_stage_pointer_up(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                ui.set_slide_guide_x_visible(false);
                ui.set_slide_guide_y_visible(false);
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
                        s.slides_undo.push(label, drag.before_deck, after);
                        s.slides_dirty = true;
                        true
                    } else {
                        false
                    }
                };
                if pushed {
                    Self::sync_slides(&ui, &st);
                    Self::sync_undo_and_doc_bar(&ui, &st.borrow());
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_move_order(move |delta| {
                let Some(ui) = ui_w.upgrade() else { return };
                let changed = {
                    let mut s = st.borrow_mut();
                    let cur = s.active_slide;
                    let before = s.slides.clone();
                    if let Some(next_idx) = s.slides.move_slide(cur, delta as isize) {
                        s.active_slide = next_idx;
                        let after = s.slides.clone();
                        s.slides_undo.push("Reorder slide", before, after);
                        s.slides_dirty = true;
                        true
                    } else {
                        false
                    }
                };
                if changed {
                    Self::sync_slides(&ui, &st);
                    Self::sync_undo_and_doc_bar(&ui, &st.borrow());
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_update_notes(move |notes| {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    if s.suppress_text_sync {
                        return;
                    }
                    let active = s.active_slide;
                    let next = notes.to_string();
                    if s.slides.slides.get(active).map(|sl| sl.notes.as_str()) == Some(next.as_str()) {
                        return;
                    }
                    let now = Instant::now();
                    let should_push = !matches!(
                        s.slides_notes_coalesce,
                        Some((last_slide, last_at))
                            if last_slide == active
                                && now.duration_since(last_at) <= TEXT_UNDO_COALESCE_WINDOW
                    );
                    if should_push {
                        let before = s.slides.clone();
                        s.slides.set_slide_notes(active, next);
                        let after = s.slides.clone();
                        s.slides_undo.push("Edit speaker notes", before, after);
                    } else {
                        s.slides.set_slide_notes(active, next);
                    }
                    s.slides_notes_coalesce = Some((active, now));
                    s.slides_dirty = true;
                }
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_toggle_snap(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                let enabled = {
                    let mut s = st.borrow_mut();
                    s.slides_snap_enabled = !s.slides_snap_enabled;
                    s.slides_snap_enabled
                };
                ui.set_slide_snap_enabled(enabled);
                ui.set_status_text(
                    if enabled {
                        "Slide smart snap enabled"
                    } else {
                        "Slide smart snap disabled"
                    }
                    .into(),
                );
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_align_element(move |mode| {
                let Some(ui) = ui_w.upgrade() else { return };
                let changed = {
                    let mut s = st.borrow_mut();
                    let active = s.active_slide;
                    if let Some(eid) = s.selected_elem_id {
                        let before = s.slides.clone();
                        if s.slides.align_element_to_stage(active, eid, mode.as_str()) {
                            let after = s.slides.clone();
                            s.slides_undo.push("Align element", before, after);
                            s.slides_dirty = true;
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                };
                if changed {
                    Self::sync_slides(&ui, &st);
                    Self::sync_undo_and_doc_bar(&ui, &st.borrow());
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_set_elem_align(move |align| {
                let Some(ui) = ui_w.upgrade() else { return };
                let changed = {
                    let mut s = st.borrow_mut();
                    let active = s.active_slide;
                    if let Some(eid) = s.selected_elem_id {
                        let before = s.slides.clone();
                        if s.slides.set_element_align(active, eid, align.as_str()) {
                            let after = s.slides.clone();
                            s.slides_undo.push("Set text align", before, after);
                            s.slides_dirty = true;
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                };
                if changed {
                    Self::sync_slides(&ui, &st);
                    Self::sync_undo_and_doc_bar(&ui, &st.borrow());
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_bring_forward(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                Self::apply_slide_zorder(&ui, &st, "forward");
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_zorder(move |dir| {
                let Some(ui) = ui_w.upgrade() else { return };
                Self::apply_slide_zorder(&ui, &st, dir.as_str());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_duplicate_element(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let active = s.active_slide;
                    if let Some(eid) = s.selected_elem_id {
                        let before = s.slides.clone();
                        if let Some(new_id) = s.slides.duplicate_element(active, eid) {
                            s.selected_elem_id = Some(new_id);
                            let after = s.slides.clone();
                            s.slides_undo.push("Duplicate element", before, after);
                            s.slides_dirty = true;
                        }
                    }
                }
                Self::sync_slides(&ui, &st);
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_nudge_element(move |dx, dy| {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let active = s.active_slide;
                    if let Some(eid) = s.selected_elem_id {
                        let pos = s.slides.slides.get(active).and_then(|sl| {
                            sl.elements.iter().find(|e| e.id == eid).map(|e| (e.x, e.y))
                        });
                        if let Some((x, y)) = pos {
                            let before = s.slides.clone();
                            if s.slides.move_element(active, eid, x + dx, y + dy) {
                                let after = s.slides.clone();
                                s.slides_undo.push("Nudge element", before, after);
                                s.slides_dirty = true;
                            }
                        }
                    }
                }
                Self::sync_slides(&ui, &st);
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_set_elem_font(move |fs| {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let active = s.active_slide;
                    if let Some(eid) = s.selected_elem_id {
                        let before = s.slides.clone();
                        if s.slides
                            .set_element_style(active, eid, Some(fs as f32), None, None, None)
                        {
                            let after = s.slides.clone();
                            s.slides_undo.push("Set element font size", before, after);
                            s.slides_dirty = true;
                        }
                    }
                }
                Self::sync_slides(&ui, &st);
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_set_elem_color(move |slot, hex| {
                let Some(ui) = ui_w.upgrade() else { return };
                {
                    let mut s = st.borrow_mut();
                    let active = s.active_slide;
                    if let Some(eid) = s.selected_elem_id {
                        let before = s.slides.clone();
                        let changed = match slot.as_str() {
                            "fill" => s.slides.set_element_style(
                                active,
                                eid,
                                None,
                                Some(hex.as_str()),
                                None,
                                None,
                            ),
                            "text" => s.slides.set_element_style(
                                active,
                                eid,
                                None,
                                None,
                                Some(hex.as_str()),
                                None,
                            ),
                            "border" => s.slides.set_element_style(
                                active,
                                eid,
                                None,
                                None,
                                None,
                                Some(hex.as_str()),
                            ),
                            _ => false,
                        };
                        if changed {
                            let after = s.slides.clone();
                            s.slides_undo.push("Set element color", before, after);
                            s.slides_dirty = true;
                        }
                    }
                }
                Self::sync_slides(&ui, &st);
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_set_meta(move |title, bg_hex| {
                let Some(ui) = ui_w.upgrade() else { return };
                let changed = {
                    let mut s = st.borrow_mut();
                    let active = s.active_slide;
                    let before = s.slides.clone();
                    let t_opt = if title.is_empty() {
                        None
                    } else {
                        Some(title.as_str())
                    };
                    let b_opt = if bg_hex.is_empty() {
                        None
                    } else {
                        Some(bg_hex.as_str())
                    };
                    if s.slides.set_slide_meta(active, t_opt, b_opt) {
                        let after = s.slides.clone();
                        s.slides_undo.push("Edit slide attributes", before, after);
                        s.slides_dirty = true;
                        true
                    } else {
                        false
                    }
                };
                if changed {
                    Self::sync_slides(&ui, &st);
                    Self::sync_undo_and_doc_bar(&ui, &st.borrow());
                }
            });
        }
        {
            let st = state.clone();
            let ui_w = ui.as_weak();
            ui.on_slide_delete_element(move || {
                let Some(ui) = ui_w.upgrade() else { return };
                ui.set_slide_inline_editing(false);
                {
                    let mut s = st.borrow_mut();
                    let active = s.active_slide;
                    if let Some(eid) = s.selected_elem_id {
                        let before = s.slides.clone();
                        if s.slides.delete_element(active, eid) {
                            s.selected_elem_id =
                                s.slides.slides[active].elements.first().map(|e| e.id);
                            let after = s.slides.clone();
                            s.slides_undo.push("Delete element", before, after);
                            s.slides_dirty = true;
                        }
                    }
                }
                Self::sync_slides(&ui, &st);
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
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
                                    ui.set_status_text(
                                        format!(
                                            "Exported Slides PDF ({:.1} KiB)",
                                            bytes.len() as f64 / 1024.0
                                        )
                                        .into(),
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
                if idx < 0 {
                    return;
                }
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
                    "open-doc" => ui.invoke_open_document(),
                    "save-doc" => ui.invoke_save_document(),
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
                        ui.invoke_set_presenting(true);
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

    fn hit_resize_handle(el: &crate::slides::SlideElement, sx: f32, sy: f32) -> Option<ResizeHandle> {
        let x0 = el.x;
        let x1 = el.x + el.width;
        let xm = el.x + el.width * 0.5;
        let y0 = el.y;
        let y1 = el.y + el.height;
        let ym = el.y + el.height * 0.5;

        // Keep SE handle at 16px tolerance to match existing pointer drag tests.
        if (sx - x1).abs() <= 16.0 && (sy - y1).abs() <= 16.0 {
            return Some(ResizeHandle::Se);
        }
        let r = 10.0;
        let candidates = [
            (ResizeHandle::Nw, x0, y0),
            (ResizeHandle::Ne, x1, y0),
            (ResizeHandle::Sw, x0, y1),
            (ResizeHandle::N, xm, y0),
            (ResizeHandle::S, xm, y1),
            (ResizeHandle::W, x0, ym),
            (ResizeHandle::E, x1, ym),
        ];
        for (h, hx, hy) in candidates {
            if (sx - hx).abs() <= r && (sy - hy).abs() <= r {
                return Some(h);
            }
        }
        None
    }

    fn apply_slide_zorder(
        ui: &OfficeSuiteWindow,
        state: &Rc<RefCell<OfficeState>>,
        dir: &str,
    ) {
        {
            let mut s = state.borrow_mut();
            let active = s.active_slide;
            if let Some(eid) = s.selected_elem_id {
                let before = s.slides.clone();
                let changed = match dir {
                    "front" => s.slides.bring_to_front(active, eid),
                    "forward" => s.slides.bring_forward(active, eid),
                    "backward" => s.slides.send_backward(active, eid),
                    "bottom" => s.slides.send_to_back(active, eid),
                    _ => false,
                };
                if changed {
                    let after = s.slides.clone();
                    s.slides_undo.push(format!("Z-order {dir}"), before, after);
                    s.slides_dirty = true;
                }
            }
        }
        Self::sync_slides(ui, state);
        Self::sync_undo_and_doc_bar(ui, &state.borrow());
    }

    fn apply_calc_undo_action(
        ui: &OfficeSuiteWindow,
        state: &Rc<RefCell<OfficeState>>,
        action: CalcUndoAction,
    ) {
        match action {
            CalcUndoAction::Cell { coord, cell } => {
                let dirty_rows = state
                    .borrow()
                    .calc_sheet
                    .borrow_mut()
                    .set_cell_snapshot_incremental(coord, cell);
                {
                    let mut s = state.borrow_mut();
                    s.calc_dirty = s.calc_undo.can_undo();
                }
                Self::sync_calc_dirty_rows(ui, state, &dirty_rows);
            }
            CalcUndoAction::Sheet(sheet) => {
                {
                    let mut s = state.borrow_mut();
                    *s.calc_sheet.borrow_mut() = *sheet;
                    s.calc_dirty = s.calc_undo.can_undo();
                }
                Self::sync_calc_full(ui, state);
            }
        }
        Self::sync_undo_and_doc_bar(ui, &state.borrow());
    }

    fn sync_undo_and_doc_bar(ui: &OfficeSuiteWindow, s: &OfficeState) {
        let (can_u, can_r, dirty, path_opt, fallback_name) = match ui.get_active_mode().as_str() {
            "calc" => (
                s.calc_undo.can_undo(),
                s.calc_undo.can_redo(),
                s.calc_dirty,
                s.calc_path.as_ref(),
                "Untitled.xlsx",
            ),
            "slides" => (
                s.slides_undo.can_undo(),
                s.slides_undo.can_redo(),
                s.slides_dirty,
                s.slides_path.as_ref(),
                "Untitled-Slides.json",
            ),
            _ => (
                s.writer_undo.can_undo(),
                s.writer_undo.can_redo(),
                s.writer_dirty,
                s.writer_path.as_ref(),
                "Untitled-Writer.json",
            ),
        };
        ui.set_can_undo(can_u);
        ui.set_can_redo(can_r);
        let name = path_opt
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or(fallback_name);
        let label = if dirty {
            format!("{name} *")
        } else {
            name.to_string()
        };
        ui.set_active_doc_label(label.into());
        let recent_model: Vec<SharedString> = s
            .settings
            .recent_files
            .iter()
            .cloned()
            .map(SharedString::from)
            .collect();
        ui.set_recent_files(ModelRc::new(VecModel::from(recent_model)));
    }

    fn writer_find_step(ui: &OfficeSuiteWindow, state: &Rc<RefCell<OfficeState>>, forward: bool) {
        let query = ui.get_writer_find_query().to_string();
        if query.is_empty() {
            ui.set_writer_find_status("".into());
            return;
        }
        let q_low = query.to_lowercase();
        let (matched_blocks, target_idx, pos_label) = {
            let mut s = state.borrow_mut();
            let hits: Vec<usize> = s
                .writer
                .blocks
                .iter()
                .enumerate()
                .filter(|(_, b)| b.text.to_lowercase().contains(&q_low))
                .map(|(i, _)| i)
                .collect();
            if hits.is_empty() {
                (0usize, None, "0 matches".to_string())
            } else {
                let len = hits.len();
                let next_pos = if forward {
                    (s.writer_find_cursor + 1) % len
                } else {
                    (s.writer_find_cursor + len - 1) % len
                };
                s.writer_find_cursor = next_pos;
                let blk_idx = hits[next_pos];
                s.writer_selected = blk_idx;
                (len, Some(blk_idx), format!("{} / {len}", next_pos + 1))
            }
        };
        ui.set_writer_find_status(pos_label.into());
        if matched_blocks > 0 && target_idx.is_some() {
            Self::sync_writer(ui, state);
        }
    }

    fn select_calc_cell_impl(
        ui: &OfficeSuiteWindow,
        state: &Rc<RefCell<OfficeState>>,
        row: i32,
        col: i32,
        extend: bool,
    ) {
        if row < 0 || col < 0 {
            return;
        }
        let new_coord = CellCoord {
            row: row as usize,
            col: col as usize,
        };
        let (old_r0, old_r1, new_r0, new_r1, raw, stats_text, frozen_cells, model) = {
            let s = state.borrow();
            let prev_sel = *s.calc_selected.borrow();
            let prev_anchor = *s.calc_anchor.borrow();
            let old_r0 = prev_sel.row.min(prev_anchor.row);
            let old_r1 = prev_sel.row.max(prev_anchor.row);
            *s.calc_selected.borrow_mut() = new_coord;
            if !extend {
                *s.calc_anchor.borrow_mut() = new_coord;
            }
            let cur_anchor = *s.calc_anchor.borrow();
            let new_r0 = new_coord.row.min(cur_anchor.row);
            let new_r1 = new_coord.row.max(cur_anchor.row);
            let sheet = s.calc_sheet.borrow();
            let raw = sheet.raw_at(new_coord);
            let stats_text = format_selection_stats(&sheet, cur_anchor, new_coord);
            let frozen_cells = if ui.get_calc_freeze_row1() {
                Some(build_calc_row_cells(&sheet, 0, new_coord, cur_anchor))
            } else {
                None
            };
            (
                old_r0,
                old_r1,
                new_r0,
                new_r1,
                raw,
                stats_text,
                frozen_cells,
                s.calc_model.clone(),
            )
        };
        ui.set_calc_selected_row(row);
        ui.set_calc_selected_col(col);
        ui.set_calc_active_ref(new_coord.to_a1().into());
        ui.set_calc_formula_input(raw.into());
        ui.set_calc_selection_stats(stats_text.into());
        if let Some(fc) = frozen_cells {
            ui.set_calc_frozen_row_cells(ModelRc::new(VecModel::from(fc)));
        }
        let min_r = old_r0.min(new_r0);
        let max_r = old_r1.max(new_r1);
        for r in min_r..=max_r {
            model.row_changed(r);
        }
    }

    fn calc_copy_or_cut(ui: &OfficeSuiteWindow, state: &Rc<RefCell<OfficeState>>, is_cut: bool) {
        let (tsv, changed) = {
            let mut s = state.borrow_mut();
            let a = *s.calc_anchor.borrow();
            let b = *s.calc_selected.borrow();
            let r0 = a.row.min(b.row);
            let r1 = a.row.max(b.row);
            let c0 = a.col.min(b.col);
            let c1 = a.col.max(b.col);
            let mut tsv_rows = Vec::with_capacity(r1 - r0 + 1);
            let mut raw_grid = Vec::with_capacity(r1 - r0 + 1);
            {
                let sheet = s.calc_sheet.borrow();
                for r in r0..=r1 {
                    let mut disp_row = Vec::with_capacity(c1 - c0 + 1);
                    let mut r_row = Vec::with_capacity(c1 - c0 + 1);
                    for c in c0..=c1 {
                        let coord = CellCoord { row: r, col: c };
                        disp_row.push(sheet.display_at(coord));
                        r_row.push(sheet.raw_at(coord));
                    }
                    tsv_rows.push(disp_row.join("\t"));
                    raw_grid.push(r_row);
                }
            }
            let tsv = tsv_rows.join("\n");
            let _ = s.clipboard.set_text(&tsv);
            s.calc_clipboard_origin = Some((CellCoord { row: r0, col: c0 }, tsv.clone(), raw_grid));
            let changed = if is_cut {
                let before = s.calc_sheet.borrow().clone();
                {
                    let mut sheet = s.calc_sheet.borrow_mut();
                    for r in r0..=r1 {
                        for c in c0..=c1 {
                            sheet.set_cell_input_incremental(CellCoord { row: r, col: c }, String::new());
                        }
                    }
                }
                let after = s.calc_sheet.borrow().clone();
                s.calc_undo.push(
                    "Cut range",
                    CalcUndoAction::Sheet(Box::new(before)),
                    CalcUndoAction::Sheet(Box::new(after)),
                );
                s.calc_dirty = true;
                true
            } else {
                false
            };
            (tsv, changed)
        };
        if changed {
            Self::sync_calc_full(ui, state);
            Self::sync_undo_and_doc_bar(ui, &state.borrow());
        }
        let lines = tsv.lines().count();
        ui.set_status_text(
            format!(
                "{} {lines} row(s) as TSV",
                if is_cut { "Cut" } else { "Copied" }
            )
            .into(),
        );
    }

    fn calc_paste_impl(ui: &OfficeSuiteWindow, state: &Rc<RefCell<OfficeState>>) {
        let clip_text = match state.borrow().clipboard.get_text() {
            Ok(t) if !t.is_empty() => t,
            _ => return,
        };
        let pasted_cells = {
            let mut s = state.borrow_mut();
            let dest = *s.calc_selected.borrow();
            let before = s.calc_sheet.borrow().clone();
            let use_internal = s
                .calc_clipboard_origin
                .as_ref()
                .filter(|(_, saved_tsv, _)| *saved_tsv == clip_text)
                .map(|(orig, _, raw_grid)| (*orig, raw_grid.clone()));

            let mut count = 0usize;
            {
                let mut sheet = s.calc_sheet.borrow_mut();
                if let Some((orig, raw_grid)) = use_internal {
                    let dr = dest.row as isize - orig.row as isize;
                    let dc = dest.col as isize - orig.col as isize;
                    for (ri, row_vals) in raw_grid.iter().enumerate() {
                        for (ci, raw) in row_vals.iter().enumerate() {
                            let tr = dest.row + ri;
                            let tc = dest.col + ci;
                            if tr < sheet.rows && tc < sheet.cols {
                                let shifted = shift_formula_references(raw, dr, dc);
                                sheet.set_raw_no_recalc(
                                    CellCoord { row: tr, col: tc },
                                    shifted,
                                    NumberFormat::General,
                                    false,
                                );
                                count += 1;
                            }
                        }
                    }
                } else {
                    for (ri, line) in clip_text.lines().enumerate() {
                        for (ci, cell_str) in line.split('\t').enumerate() {
                            let tr = dest.row + ri;
                            let tc = dest.col + ci;
                            if tr < sheet.rows && tc < sheet.cols {
                                sheet.set_raw_no_recalc(
                                    CellCoord { row: tr, col: tc },
                                    cell_str.trim_end_matches('\r').to_string(),
                                    NumberFormat::General,
                                    false,
                                );
                                count += 1;
                            }
                        }
                    }
                }
                sheet.recalculate_all();
            }
            if count > 0 {
                let after = s.calc_sheet.borrow().clone();
                s.calc_undo.push(
                    "Paste range",
                    CalcUndoAction::Sheet(Box::new(before)),
                    CalcUndoAction::Sheet(Box::new(after)),
                );
                s.calc_dirty = true;
            }
            count
        };
        if pasted_cells > 0 {
            Self::sync_calc_full(ui, state);
            Self::sync_undo_and_doc_bar(ui, &state.borrow());
            ui.set_status_text(format!("Pasted {pasted_cells} cell(s)").into());
        }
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
        let (title, stats, sel, blocks, outline, sel_block) = {
            let s = state.borrow();
            let (chars, words, pages) = s.writer.stats();
            let sel = s.writer_selected.min(s.writer.blocks.len().saturating_sub(1));
            let mut outline = Vec::new();
            let items: Vec<WriterBlockItem> = s
                .writer
                .blocks
                .iter()
                .enumerate()
                .map(|(i, b)| {
                    let level = match b.kind {
                        BlockKind::Heading1 => 1,
                        BlockKind::Heading2 => 2,
                        BlockKind::Heading3 => 3,
                        _ => 0,
                    };
                    if level > 0 {
                        outline.push(WriterOutlineItem {
                            block_index: i as i32,
                            level,
                            text: b.text.clone().into(),
                            active: i == sel,
                        });
                    }
                    let table_rows: Vec<WriterTableRowItem> = if b.kind == BlockKind::Table {
                        parse_table_cells(&b.text)
                            .into_iter()
                            .enumerate()
                            .map(|(ri, row_cells)| WriterTableRowItem {
                                cells: ModelRc::new(VecModel::from(
                                    row_cells
                                        .into_iter()
                                        .map(SharedString::from)
                                        .collect::<Vec<_>>(),
                                )),
                                is_header: ri == 0,
                            })
                            .collect()
                    } else {
                        Vec::new()
                    };
                    WriterBlockItem {
                        block_index: i as i32,
                        kind: b.kind.as_str().into(),
                        text: b.text.clone().into(),
                        bold: b.bold,
                        italic: b.italic,
                        font_size_px: b.font_size,
                        align_mode: b.align.as_str().into(),
                        color_hex: parse_slint_color(&b.color_hex),
                        selected: i == sel,
                        table_rows: ModelRc::new(VecModel::from(table_rows)),
                    }
                })
                .collect();
            let sb = s.writer.blocks.get(sel).cloned();
            (
                s.writer.title.clone(),
                format!(
                    "Blocks: {} | Chars: {chars} | Words: {words} | A4 Pages: {pages}",
                    s.writer.blocks.len()
                ),
                sel,
                items,
                outline,
                sb,
            )
        };

        state.borrow_mut().suppress_text_sync = true;
        ui.set_writer_doc_title(title.into());
        ui.set_writer_stats_text(stats.into());
        ui.set_writer_selected_idx(sel as i32);
        ui.set_writer_outline_items(ModelRc::new(VecModel::from(outline)));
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
            ui.set_writer_edit_text(b.text.into());
            ui.set_writer_edit_kind(b.kind.as_str().into());
            ui.set_writer_edit_bold(b.bold);
            ui.set_writer_edit_italic(b.italic);
            ui.set_writer_edit_align(b.align.as_str().into());
            ui.set_writer_edit_font_size(b.font_size.round() as i32);
            ui.set_writer_edit_color(b.color_hex.into());
        }
        state.borrow_mut().suppress_text_sync = false;
    }

    #[allow(clippy::too_many_arguments)]
    fn sync_calc_chart_and_meta(
        ui: &OfficeSuiteWindow,
        sheet: &CalcSheet,
        sel: CellCoord,
        anchor: CellCoord,
        lbl_range: &str,
        val_range: &str,
        sheet_names: &[SharedString],
        active_sheet_idx: usize,
    ) {
        ui.set_calc_sheet_name(sheet.name.clone().into());
        ui.set_calc_sheet_names(ModelRc::new(VecModel::from(sheet_names.to_vec())));
        ui.set_calc_active_sheet_idx(active_sheet_idx as i32);
        ui.set_calc_selected_row(sel.row as i32);
        ui.set_calc_selected_col(sel.col as i32);
        ui.set_calc_active_ref(sel.to_a1().into());
        ui.set_calc_formula_input(sheet.raw_at(sel).into());
        ui.set_calc_selection_stats(format_selection_stats(sheet, anchor, sel).into());
        ui.set_calc_recalc_badge(
            format!("{} cells ({:.2} ms)", sheet.last_eval_count, sheet.last_recalc_ms).into(),
        );
        if ui.get_calc_freeze_row1() {
            let frozen = build_calc_row_cells(sheet, 0, sel, anchor);
            ui.set_calc_frozen_row_cells(ModelRc::new(VecModel::from(frozen)));
        }

        let chart_pts = sheet.linked_chart_items_for_range(lbl_range, val_range);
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
    }

    fn sync_calc_full(ui: &OfficeSuiteWindow, state: &Rc<RefCell<OfficeState>>) {
        let s = state.borrow();
        let sheet = s.calc_sheet.borrow();
        let sel = *s.calc_selected.borrow();
        let anchor = *s.calc_anchor.borrow();
        let sheet_names: Vec<SharedString> = s
            .calc_workbook
            .sheets
            .iter()
            .enumerate()
            .map(|(i, sh)| {
                if i == s.calc_workbook.active_sheet {
                    SharedString::from(sheet.name.as_str())
                } else {
                    SharedString::from(sh.name.as_str())
                }
            })
            .collect();

        let headers: Vec<CalcHeaderItem> = (0..sheet.cols)
            .map(|c| CalcHeaderItem {
                col_idx: c as i32,
                label: col_index_to_letters(c).into(),
                width_px: sheet.col_width(c),
            })
            .collect();
        let total_w: f32 = headers.iter().map(|h| h.width_px).sum();
        s.calc_headers_model.set_vec(headers);
        ui.set_calc_total_width(total_w);
        Self::sync_calc_chart_and_meta(
            ui,
            &sheet,
            sel,
            anchor,
            &s.calc_chart_label_range,
            &s.calc_chart_value_range,
            &sheet_names,
            s.calc_workbook.active_sheet,
        );

        drop(sheet);
        s.calc_model.reset();
    }

    fn sync_calc_dirty_rows(
        ui: &OfficeSuiteWindow,
        state: &Rc<RefCell<OfficeState>>,
        dirty_rows: &[usize],
    ) {
        let model = {
            let s = state.borrow();
            let sheet = s.calc_sheet.borrow();
            let sel = *s.calc_selected.borrow();
            let anchor = *s.calc_anchor.borrow();
            let sheet_names: Vec<SharedString> = s
                .calc_workbook
                .sheets
                .iter()
                .enumerate()
                .map(|(i, sh)| {
                    if i == s.calc_workbook.active_sheet {
                        SharedString::from(sheet.name.as_str())
                    } else {
                        SharedString::from(sh.name.as_str())
                    }
                })
                .collect();
            Self::sync_calc_chart_and_meta(
                ui,
                &sheet,
                sel,
                anchor,
                &s.calc_chart_label_range,
                &s.calc_chart_value_range,
                &sheet_names,
                s.calc_workbook.active_sheet,
            );
            s.calc_model.clone()
        };
        for &r in dirty_rows {
            model.row_changed(r);
        }
    }

    fn to_slide_elem_item(el: &crate::slides::SlideElement, selected: bool) -> SlideElementItem {
        let align = if el.text_align.is_empty() {
            if el.kind == SlideElementKind::Circle {
                "center"
            } else {
                "left"
            }
        } else {
            el.text_align.as_str()
        };
        SlideElementItem {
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
            text_align: align.into(),
            selected,
        }
    }

    fn sync_slides(ui: &OfficeSuiteWindow, state: &Rc<RefCell<OfficeState>>) {
        let (active_idx, total, slide_title, slide_notes, bg_col, thumbs, elems, sel_el) = {
            let s = state.borrow();
            let active = s.active_slide.min(s.slides.slides.len().saturating_sub(1));
            let thumbs: Vec<SlideThumbItem> = s
                .slides
                .slides
                .iter()
                .enumerate()
                .map(|(i, sl)| {
                    let mini_elems: Vec<SlideElementItem> = sl
                        .elements
                        .iter()
                        .map(|el| Self::to_slide_elem_item(el, false))
                        .collect();
                    SlideThumbItem {
                        slide_index: i as i32,
                        title: sl.title.clone().into(),
                        bg_color: parse_slint_color(&sl.background_hex),
                        element_count: sl.elements.len() as i32,
                        selected: i == active,
                        elements: ModelRc::new(VecModel::from(mini_elems)),
                    }
                })
                .collect();

            let slide = &s.slides.slides[active];
            let elems: Vec<SlideElementItem> = slide
                .elements
                .iter()
                .map(|el| Self::to_slide_elem_item(el, s.selected_elem_id == Some(el.id)))
                .collect();

            let sel_el = s
                .selected_elem_id
                .and_then(|eid| slide.elements.iter().find(|e| e.id == eid).cloned());

            (
                active,
                s.slides.slides.len(),
                slide.title.clone(),
                slide.notes.clone(),
                parse_slint_color(&slide.background_hex),
                thumbs,
                elems,
                sel_el,
            )
        };

        state.borrow_mut().suppress_text_sync = true;
        ui.set_slide_active_index(active_idx as i32);
        ui.set_slide_total_count(total as i32);
        ui.set_slide_title(slide_title.into());
        ui.set_slide_notes(slide_notes.into());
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
            ui.set_slide_selected_elem_id(el.id as i32);
            ui.set_slide_elem_text(el.text.into());
            ui.set_slide_elem_x(el.x.round() as i32);
            ui.set_slide_elem_y(el.y.round() as i32);
            ui.set_slide_elem_w(el.width.round() as i32);
            ui.set_slide_elem_h(el.height.round() as i32);
            ui.set_slide_elem_font(el.font_size.round() as i32);
            let align = if el.text_align.is_empty() {
                if el.kind == SlideElementKind::Circle {
                    "center"
                } else {
                    "left"
                }
            } else {
                el.text_align.as_str()
            };
            ui.set_slide_elem_align(align.into());
        } else {
            ui.set_slide_selected_elem_id(-1);
            ui.set_slide_elem_text("".into());
            ui.set_slide_elem_x(0);
            ui.set_slide_elem_y(0);
            ui.set_slide_elem_w(0);
            ui.set_slide_elem_h(0);
        }
        state.borrow_mut().suppress_text_sync = false;
    }
}

fn format_selection_stats(sheet: &CalcSheet, anchor: CellCoord, sel: CellCoord) -> String {
    let (non_empty, num_count, sum, avg) = sheet.range_stats(anchor, sel);
    if non_empty == 0 {
        return String::new();
    }
    if num_count > 0 {
        format!("Count: {non_empty}  Sum: {sum:.0}  Avg: {avg:.1}")
    } else {
        format!("Count: {non_empty}")
    }
}

fn compute_slide_snap(
    slide: &crate::slides::Slide,
    elem_id: u64,
    raw_x: f32,
    raw_y: f32,
    w: f32,
    h: f32,
) -> (f32, Option<f32>, f32, Option<f32>) {
    const THRESH: f32 = 5.0;
    let mut x_targets = vec![480.0_f32];
    let mut y_targets = vec![270.0_f32];
    for other in &slide.elements {
        if other.id == elem_id {
            continue;
        }
        x_targets.push(other.x);
        x_targets.push(other.x + other.width * 0.5);
        x_targets.push(other.x + other.width);
        y_targets.push(other.y);
        y_targets.push(other.y + other.height * 0.5);
        y_targets.push(other.y + other.height);
    }

    let mut snapped_x = raw_x;
    let mut guide_x = None;
    let mut best_dx = THRESH;
    for t in x_targets {
        for (edge, offset) in [(raw_x, 0.0), (raw_x + w * 0.5, -w * 0.5), (raw_x + w, -w)] {
            let d = (edge - t).abs();
            if d < best_dx {
                best_dx = d;
                snapped_x = t + offset;
                guide_x = Some(t);
            }
        }
    }

    let mut snapped_y = raw_y;
    let mut guide_y = None;
    let mut best_dy = THRESH;
    for t in y_targets {
        for (edge, offset) in [(raw_y, 0.0), (raw_y + h * 0.5, -h * 0.5), (raw_y + h, -h)] {
            let d = (edge - t).abs();
            if d < best_dy {
                best_dy = d;
                snapped_y = t + offset;
                guide_y = Some(t);
            }
        }
    }

    (snapped_x, guide_x, snapped_y, guide_y)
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
