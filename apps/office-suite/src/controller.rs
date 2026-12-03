use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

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

use crate::calc::{CalcSheet, CellCoord, CellValue, NumberFormat, SheetCell, col_index_to_letters};
use crate::pdf_export::{export_slides_pdf_bytes, export_writer_pdf_bytes};
use crate::slides::{SlideDeck, SlideElementKind};
use crate::writer::{BlockKind, TextAlign, WriterDocument};
use crate::{
    BarChartItem, CalcCellItem, CalcHeaderItem, CalcRowItem, CommandPaletteItem,
    OfficeSuiteWindow, ShortcutRowItem, SlideElementItem, SlideThumbItem, UiTokens,
    WriterBlockItem,
};

const TEXT_UNDO_COALESCE_WINDOW: Duration = Duration::from_millis(800);

thread_local! {
    static ACTIVE_OFFICE_STATE: RefCell<Option<Weak<RefCell<OfficeState>>>> = const { RefCell::new(None) };
}

pub struct OfficeSuiteServices {
    pub settings_path: PathBuf,
    pub logger: DiagnosticLogger,
    pub tokio_handle: Option<tokio::runtime::Handle>,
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
            let is_numeric = cell_opt
                .map(|cell| matches!(cell.value, CellValue::Number(_)))
                .unwrap_or(false);
            cells.push(CalcCellItem {
                col_idx: c as i32,
                text: text.into(),
                bold,
                is_formula,
                is_error,
                is_numeric,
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
    // Writer
    writer: WriterDocument,
    writer_selected: usize,
    writer_blocks_model: Rc<VecModel<WriterBlockItem>>,
    writer_undo: UndoStack<WriterDocument>,
    writer_dirty: bool,
    writer_path: Option<PathBuf>,
    writer_text_coalesce: Option<(usize, Instant)>,
    // Calc
    calc_sheet: Rc<RefCell<CalcSheet>>,
    calc_selected: Rc<RefCell<CellCoord>>,
    calc_model: Rc<LazyCalcRowModel>,
    calc_headers_model: Rc<VecModel<CalcHeaderItem>>,
    calc_undo: UndoStack<CalcUndoAction>,
    calc_dirty: bool,
    calc_path: Option<PathBuf>,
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
        let _ = slint::select_bundled_translation("ja");

        let calc_sheet = Rc::new(RefCell::new(CalcSheet::sample_financial_sheet()));
        let calc_selected = Rc::new(RefCell::new(CellCoord { row: 7, col: 5 }));
        let calc_model = Rc::new(LazyCalcRowModel::new(
            calc_sheet.clone(),
            calc_selected.clone(),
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
            writer_undo: UndoStack::new(128),
            writer_dirty: false,
            writer_path: None,
            writer_text_coalesce: None,
            calc_sheet,
            calc_selected,
            calc_model: calc_model.clone(),
            calc_headers_model: calc_headers_model.clone(),
            calc_undo: UndoStack::new(128),
            calc_dirty: false,
            calc_path: None,
            slides,
            active_slide: 0,
            selected_elem_id: first_elem,
            slide_elements_model: slide_elements_model.clone(),
            slide_drag: None,
            slides_undo: UndoStack::new(128),
            slides_dirty: false,
            slides_path: None,
            slides_text_coalesce: None,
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
                            let res = st.borrow().calc_sheet.borrow().export_xlsx(&path);
                            match res {
                                Ok(()) => {
                                    st.borrow_mut().calc_dirty = false;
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
                    let next = title.to_string();
                    if s.writer.title == next {
                        return;
                    }
                    let before = s.writer.clone();
                    s.writer.title = next;
                    let after = s.writer.clone();
                    s.writer_undo.push("Edit title", before, after);
                    s.writer_dirty = true;
                }
                Self::sync_undo_and_doc_bar(&ui, &st.borrow());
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
                if row < 0 || col < 0 {
                    return;
                }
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
                            match CalcSheet::import_xlsx(&path) {
                                Ok(loaded) => {
                                    {
                                        let mut s = st_rc.borrow_mut();
                                        *s.calc_sheet.borrow_mut() = loaded;
                                        *s.calc_selected.borrow_mut() = CellCoord { row: 0, col: 0 };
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
                            let res = st_rc.borrow().calc_sheet.borrow().export_xlsx(&path);
                            match res {
                                Ok(()) => {
                                    {
                                        let mut s = st_rc.borrow_mut();
                                        s.calc_dirty = false;
                                        s.calc_path = Some(path.clone());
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
                let partial = {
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
                    if ok && (dx.abs() > 0.5 || dy.abs() > 0.5) {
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
                    }
                };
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
                    color_hex: parse_slint_color(&b.color_hex),
                    selected: i == sel,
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
            ui.set_writer_edit_font_size(b.font_size.round() as i32);
            state.borrow_mut().suppress_text_sync = false;
        }
    }

    fn sync_calc_chart_and_meta(ui: &OfficeSuiteWindow, sheet: &CalcSheet, sel: CellCoord) {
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
    }

    fn sync_calc_full(ui: &OfficeSuiteWindow, state: &Rc<RefCell<OfficeState>>) {
        let s = state.borrow();
        let sheet = s.calc_sheet.borrow();
        let sel = *s.calc_selected.borrow();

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
        Self::sync_calc_chart_and_meta(ui, &sheet, sel);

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
            Self::sync_calc_chart_and_meta(ui, &sheet, sel);
            s.calc_model.clone()
        };
        for &r in dirty_rows {
            model.row_changed(r);
        }
    }

    fn to_slide_elem_item(el: &crate::slides::SlideElement, selected: bool) -> SlideElementItem {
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
            selected,
        }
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
                .map(|el| Self::to_slide_elem_item(el, s.selected_elem_id == Some(el.id)))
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
