//! Controller wiring `DataStudioWindow` to `rusqlite`, `DynamicTableState`,
//! `LazyDynamicTableModel`, `InterruptHandle` query cancellation, CSV/JSON I/O,
//! column histograms, Command Palette, and i18n.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use app_core::settings::{
    AppSettings, ThemeMode, default_monospace_font_family, load_settings, save_settings_atomic,
};
use desktop_integration::clipboard::ClipboardBackend;
use desktop_integration::diagnostics::DiagnosticLogger;
use rusqlite::{Connection, InterruptHandle};
use slint::{
    CloseRequestResponse, ComponentHandle, Global, LogicalSize, Model, ModelRc, SharedString,
    Timer, TimerMode, VecModel,
};
use ui_kit::command_registry::{CommandEntry, CommandRegistry};
use ui_kit::dynamic_table::{
    CellValue, ColumnFilter, DynamicColumnSpec, DynamicTableState, FilterOperator,
};
use ui_kit::toast_manager::{ToastManager, ToastSeverity};

use crate::db::{
    QueryExecutionResult, QueryHistoryEntry, delete_row_in_sqlite, execute_sql_query,
    export_table_to_csv, export_table_to_json, get_interrupt_handle, import_csv_into_sqlite,
    import_json_into_sqlite, insert_row_in_sqlite, introspect_schema, load_query_history,
    open_sample_database, query_table_with_rowid_page, reinsert_row_in_sqlite,
    save_query_history_atomic, update_cell_in_sqlite,
};
use crate::lazy_model::LazyDynamicTableModel;
use crate::{
    ActiveFilterChip, BarChartItem, CommandPaletteItem, DataStudioWindow, DynamicColumnHeader,
    QueryHistoryItem, SchemaTableItem, SchemaTreeRow, ShortcutRowItem, TabBarItem, ToastItemData,
    UiTokens,
};

const DEFAULT_PAGE_SIZE: usize = 500;

enum DataUndoAction {
    CellEdit,
    RowInsert {
        table_name: String,
        rowid: i64,
    },
    RowDelete {
        table_name: String,
        raw_row: usize,
        rowid: i64,
        columns: Vec<DynamicColumnSpec>,
        values: Vec<CellValue>,
    },
}

struct SqlTab {
    id: u64,
    title: String,
    sql: String,
    user_edited: bool,
}

pub struct DataStudioServices {
    pub settings_path: PathBuf,
    pub clipboard: Arc<dyn ClipboardBackend>,
    pub logger: DiagnosticLogger,
    pub tokio_handle: Option<tokio::runtime::Handle>,
}

struct ControllerState {
    settings: AppSettings,
    settings_path: PathBuf,
    conn: Arc<Mutex<Connection>>,
    interrupt_handle: Option<InterruptHandle>,
    active_table_name: Option<String>,
    page_size: usize,
    page_index: usize,
    table_total_rows: usize,
    selected_col: usize,
    sql_tabs: Vec<SqlTab>,
    active_sql_tab: usize,
    next_sql_tab_id: u64,
    sql_tab_model: Rc<VecModel<TabBarItem>>,
    table: Rc<RefCell<DynamicTableState>>,
    lazy_model: Rc<LazyDynamicTableModel>,
    schema_model: Rc<VecModel<SchemaTableItem>>,
    schema_tree_model: Rc<VecModel<SchemaTreeRow>>,
    expanded_tables: HashSet<String>,
    recent_files_model: Rc<VecModel<SharedString>>,
    header_model: Rc<VecModel<DynamicColumnHeader>>,
    filter_col_model: Rc<VecModel<SharedString>>,
    active_filters_model: Rc<VecModel<ActiveFilterChip>>,
    histogram_model: Rc<VecModel<BarChartItem>>,
    history_model: Rc<VecModel<QueryHistoryItem>>,
    history: Vec<QueryHistoryEntry>,
    undo_actions: Vec<DataUndoAction>,
    command_model: Rc<VecModel<CommandPaletteItem>>,
    shortcut_model: Rc<VecModel<ShortcutRowItem>>,
    toast_model: Rc<VecModel<ToastItemData>>,
    toasts: ToastManager,
    toast_timer: Timer,
    force_close: bool,
    commands: CommandRegistry,
    command_ids: Vec<String>,
    clipboard: Arc<dyn ClipboardBackend>,
    logger: DiagnosticLogger,
    tokio_handle: Option<tokio::runtime::Handle>,
    query_gen: Arc<AtomicU64>,
}

pub struct DataStudioController {
    state: Rc<RefCell<ControllerState>>,
}

impl DataStudioController {
    pub fn attach(ui: &DataStudioWindow, services: DataStudioServices) -> Self {
        let (settings, _) = load_settings(&services.settings_path);
        let conn = open_sample_database().expect("initialize in-memory sample SQLite DB");
        let interrupt_handle = Some(get_interrupt_handle(&conn));
        let conn_arc = Arc::new(Mutex::new(conn));

        let table = Rc::new(RefCell::new(DynamicTableState::empty()));
        let lazy_model = Rc::new(LazyDynamicTableModel::new(table.clone()));
        let schema_model = Rc::new(VecModel::default());
        let schema_tree_model = Rc::new(VecModel::default());
        let recent_files_model = Rc::new(VecModel::default());
        let header_model = Rc::new(VecModel::default());
        let filter_col_model = Rc::new(VecModel::default());
        let active_filters_model = Rc::new(VecModel::default());
        let histogram_model = Rc::new(VecModel::default());
        let history_model = Rc::new(VecModel::default());
        let sql_tab_model = Rc::new(VecModel::default());
        let command_model = Rc::new(VecModel::default());
        let shortcut_model = Rc::new(VecModel::default());
        let toast_model = Rc::new(VecModel::default());

        UiTokens::get(ui).set_font_mono(default_monospace_font_family().into());
        ui.set_left_pane_width(settings.pane_width_or("left", 236.0, 160.0, 460.0));
        ui.set_right_pane_width(settings.pane_width_or("right", 272.0, 200.0, 480.0));
        ui.set_sql_pane_height(settings.pane_width_or("sql", 148.0, 110.0, 360.0));

        ui.set_grid_rows(ModelRc::from(lazy_model.clone()));
        ui.set_schema_tables(ModelRc::from(schema_model.clone()));
        ui.set_schema_tree_rows(ModelRc::from(schema_tree_model.clone()));
        ui.set_recent_files(ModelRc::from(recent_files_model.clone()));
        ui.set_grid_columns(ModelRc::from(header_model.clone()));
        ui.set_filter_column_names(ModelRc::from(filter_col_model.clone()));
        ui.set_active_filters(ModelRc::from(active_filters_model.clone()));
        ui.set_histogram_bars(ModelRc::from(histogram_model.clone()));
        ui.set_query_history(ModelRc::from(history_model.clone()));
        ui.set_sql_tabs(ModelRc::from(sql_tab_model.clone()));
        ui.set_command_results(ModelRc::from(command_model.clone()));
        ui.set_shortcut_items(ModelRc::from(shortcut_model.clone()));
        ui.set_active_toasts(ModelRc::from(toast_model.clone()));

        let history_path = services.settings_path.with_file_name("query-history.json");
        let persisted_history = load_query_history(&history_path);

        let mut logger = services.logger;
        logger.record("INFO", "boot", "DataStudioController initialized");

        let initial_lang = settings.language.clone();
        let initial_theme = settings.theme;
        let commands = build_command_registry();
        sync_shortcut_items(&commands, &shortcut_model);

        let initial_tabs = vec![SqlTab {
            id: 1,
            title: "Query 1".into(),
            sql: "SELECT * FROM \"orders\" LIMIT 500 OFFSET 0;".into(),
            user_edited: false,
        }];

        let state = Rc::new(RefCell::new(ControllerState {
            settings,
            settings_path: services.settings_path,
            conn: conn_arc,
            interrupt_handle,
            active_table_name: None,
            page_size: DEFAULT_PAGE_SIZE,
            page_index: 0,
            table_total_rows: 0,
            selected_col: 0,
            sql_tabs: initial_tabs,
            active_sql_tab: 0,
            next_sql_tab_id: 2,
            sql_tab_model,
            table,
            lazy_model,
            schema_model,
            schema_tree_model,
            expanded_tables: HashSet::new(),
            recent_files_model,
            header_model,
            filter_col_model,
            active_filters_model,
            histogram_model,
            history_model,
            history: persisted_history,
            undo_actions: Vec::new(),
            command_model,
            shortcut_model,
            toast_model,
            toasts: ToastManager::new(),
            toast_timer: Timer::default(),
            force_close: false,
            commands,
            command_ids: Vec::new(),
            clipboard: services.clipboard,
            logger,
            tokio_handle: services.tokio_handle,
            query_gen: Arc::new(AtomicU64::new(0)),
        }));

        ACTIVE_DS_STATE.with(|c| {
            *c.borrow_mut() = Some(Rc::downgrade(&state));
        });

        apply_language(ui, &state, &initial_lang, false);
        apply_theme(ui, &state, initial_theme, false);
        sync_recent_files(&state);
        sync_sql_tabs(ui, &state);
        sync_schema(ui, &state);
        load_table_by_name(ui, &state, "orders");
        refresh_command_results(&state, "");

        wire_callbacks(ui, &state);
        Self { state }
    }

    pub fn set_theme_direct(&self, ui: &DataStudioWindow, mode: ThemeMode) {
        apply_theme(ui, &self.state, mode, false);
    }

    pub fn select_table_direct(&self, ui: &DataStudioWindow, name: &str) {
        load_table_by_name(ui, &self.state, name);
    }

    pub fn restore_window_size(&self, ui: &DataStudioWindow) {
        let st = self.state.borrow();
        ui.window()
            .set_size(LogicalSize::new(st.settings.window_width, st.settings.window_height));
    }

    pub fn has_unsaved_changes(&self) -> bool {
        let st = self.state.borrow();
        st.table.borrow().dirty_count() > 0
    }

    pub fn request_close(&self, ui: &DataStudioWindow) -> CloseRequestResponse {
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

fn persist_layout_settings(ui: &DataStudioWindow, state: &Rc<RefCell<ControllerState>>) {
    let sf = ui.window().scale_factor().max(0.5);
    let phys = ui.window().size();
    let mut st = state.borrow_mut();
    st.settings
        .set_window_size(phys.width as f32 / sf, phys.height as f32 / sf);
    st.settings
        .set_pane_width("left", ui.get_left_pane_width(), 160.0, 460.0);
    st.settings
        .set_pane_width("right", ui.get_right_pane_width(), 200.0, 480.0);
    st.settings
        .set_pane_width("sql", ui.get_sql_pane_height(), 80.0, 360.0);
    let _ = save_settings_atomic(&st.settings_path, &st.settings);
}

fn build_async_dialog(ui: &DataStudioWindow, title: &str) -> rfd::AsyncFileDialog {
    let handle = ui.window().window_handle();
    rfd::AsyncFileDialog::new()
        .set_title(title)
        .set_parent(&handle)
}

type PendingSqlResult = (u64, String, Result<QueryExecutionResult, String>);

thread_local! {
    static PENDING_SQL_RESULT: RefCell<Option<PendingSqlResult>> = const { RefCell::new(None) };
    static ACTIVE_DS_STATE: RefCell<Option<std::rc::Weak<RefCell<ControllerState>>>> = const { RefCell::new(None) };
}

fn build_command_registry() -> CommandRegistry {
    let mut reg = CommandRegistry::new();
    for entry in [
        CommandEntry::new(
            "run-sql",
            "SQL クエリを実行 / Execute SQL Query",
            "SQL",
            "Ctrl+Enter",
            ["sql", "run", "query", "実行"],
            "Run SQL query in editor",
        ),
        CommandEntry::new(
            "table-orders",
            "orders テーブルを開く / Open orders (6 cols)",
            "Table",
            "",
            ["orders", "table", "テーブル"],
            "Browse orders table with rowid inline editing",
        ),
        CommandEntry::new(
            "table-wide",
            "wide_analytics_16col を開く / Open 16-Col Wide Table",
            "Table",
            "",
            ["wide", "16", "dynamic", "横スクロール"],
            "Demonstrate 16 dynamic columns with synchronized horizontal scroll",
        ),
        CommandEntry::new(
            "table-telemetry",
            "telemetry_metrics を開く / Open telemetry_metrics (1,000 rows)",
            "Table",
            "",
            ["telemetry", "fps", "metrics"],
            "Inspect renderer FPS and NULL distribution",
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
    reg
}

fn wire_callbacks(ui: &DataStudioWindow, state: &Rc<RefCell<ControllerState>>) {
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
        ui.on_open_sqlite_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let Some(handle) = state.borrow().tokio_handle.clone() else {
                return;
            };
            let dialog = build_async_dialog(&ui, "Open SQLite Database")
                .add_filter("SQLite DB", &["sqlite", "sqlite3", "db"]);
            let ui_weak2 = ui_weak.clone();
            handle.spawn(async move {
                if let Some(file) = dialog.pick_file().await {
                    let path = file.path().to_path_buf();
                    let _ = slint::invoke_from_event_loop(move || {
                        let Some(ui) = ui_weak2.upgrade() else { return };
                        let Some(st_rc) = ACTIVE_DS_STATE.with(|c| c.borrow().as_ref().and_then(|w| w.upgrade())) else {
                            return;
                        };
                        open_sqlite_path(&ui, &st_rc, &path);
                    });
                }
            });
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_import_file_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            if guard_query_running(&ui, &state) {
                return;
            }
            let Some(handle) = state.borrow().tokio_handle.clone() else {
                return;
            };
            let dialog = build_async_dialog(&ui, "Import CSV / JSON")
                .add_filter("CSV / JSON", &["csv", "json"]);
            let ui_weak2 = ui_weak.clone();
            handle.spawn(async move {
                if let Some(file) = dialog.pick_file().await {
                    let path = file.path().to_path_buf();
                    let _ = slint::invoke_from_event_loop(move || {
                        let Some(ui) = ui_weak2.upgrade() else { return };
                        let Some(st_rc) = ACTIVE_DS_STATE.with(|c| c.borrow().as_ref().and_then(|w| w.upgrade())) else {
                            return;
                        };
                        import_data_path(&ui, &st_rc, &path);
                    });
                }
            });
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_export_csv_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let Some(handle) = state.borrow().tokio_handle.clone() else {
                return;
            };
            let dialog = build_async_dialog(&ui, "Export CSV")
                .set_file_name("export.csv")
                .add_filter("CSV", &["csv"]);
            let ui_weak2 = ui_weak.clone();
            handle.spawn(async move {
                if let Some(file) = dialog.save_file().await {
                    let path = file.path().to_path_buf();
                    let _ = slint::invoke_from_event_loop(move || {
                        let Some(ui) = ui_weak2.upgrade() else { return };
                        let Some(st_rc) = ACTIVE_DS_STATE.with(|c| c.borrow().as_ref().and_then(|w| w.upgrade())) else {
                            return;
                        };
                        export_csv_path(&ui, &st_rc, &path);
                    });
                }
            });
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_export_json_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let Some(handle) = state.borrow().tokio_handle.clone() else {
                return;
            };
            let dialog = build_async_dialog(&ui, "Export JSON")
                .set_file_name("export.json")
                .add_filter("JSON", &["json"]);
            let ui_weak2 = ui_weak.clone();
            handle.spawn(async move {
                if let Some(file) = dialog.save_file().await {
                    let path = file.path().to_path_buf();
                    let _ = slint::invoke_from_event_loop(move || {
                        let Some(ui) = ui_weak2.upgrade() else { return };
                        let Some(st_rc) = ACTIVE_DS_STATE.with(|c| c.borrow().as_ref().and_then(|w| w.upgrade())) else {
                            return;
                        };
                        export_json_path(&ui, &st_rc, &path);
                    });
                }
            });
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_schema_table_selected(move |name| {
            let Some(ui) = ui_weak.upgrade() else { return };
            load_table_by_name(&ui, &state, name.as_str());
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_sql_tab_selected(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let target = idx.max(0) as usize;
            let next_sql = {
                let mut st = state.borrow_mut();
                let active_idx = st.active_sql_tab;
                if let Some(cur) = st.sql_tabs.get_mut(active_idx) {
                    cur.sql = ui.get_sql_text().to_string();
                }
                if target < st.sql_tabs.len() {
                    st.active_sql_tab = target;
                    Some(st.sql_tabs[target].sql.clone())
                } else {
                    None
                }
            };
            if let Some(sql) = next_sql {
                ui.set_sql_text(sql.into());
                sync_sql_tabs(&ui, &state);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_new_sql_tab_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let mut st = state.borrow_mut();
                let active_idx = st.active_sql_tab;
                if let Some(cur) = st.sql_tabs.get_mut(active_idx) {
                    cur.sql = ui.get_sql_text().to_string();
                }
                let id = st.next_sql_tab_id;
                st.next_sql_tab_id += 1;
                st.sql_tabs.push(SqlTab {
                    id,
                    title: format!("Query {id}"),
                    sql: String::new(),
                    user_edited: false,
                });
                st.active_sql_tab = st.sql_tabs.len() - 1;
            }
            ui.set_sql_text("".into());
            sync_sql_tabs(&ui, &state);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_sql_tab_closed(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let next_sql = {
                let mut st = state.borrow_mut();
                let target = idx.max(0) as usize;
                if st.sql_tabs.len() <= 1 || target >= st.sql_tabs.len() {
                    None
                } else {
                    st.sql_tabs.remove(target);
                    if st.active_sql_tab >= st.sql_tabs.len() {
                        st.active_sql_tab = st.sql_tabs.len() - 1;
                    }
                    Some(st.sql_tabs[st.active_sql_tab].sql.clone())
                }
            };
            if let Some(sql) = next_sql {
                ui.set_sql_text(sql.into());
                sync_sql_tabs(&ui, &state);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_sql_text_edited(move |text| {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let mut st = state.borrow_mut();
                let active_idx = st.active_sql_tab;
                if let Some(tab) = st.sql_tabs.get_mut(active_idx) {
                    tab.sql = text.to_string();
                    tab.user_edited = true;
                }
            }
            sync_sql_tabs(&ui, &state);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_run_sql_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            run_sql_from_editor(&ui, &state);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_cancel_sql_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            if let Some(ih) = &state.borrow().interrupt_handle {
                ih.interrupt();
                ui.set_status_text("SQLite interrupt signal sent".into());
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_preset_sql_selected(move |preset| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let sql = match preset {
                0 => "SELECT category, COUNT(*) AS order_cnt, ROUND(AVG(amount), 1) AS avg_amount, ROUND(SUM(amount), 0) AS total_sales FROM orders GROUP BY category ORDER BY total_sales DESC;",
                1 => "SELECT * FROM wide_analytics_16col ORDER BY p99_ms DESC;",
                _ => "SELECT renderer, COUNT(*) AS samples, ROUND(AVG(fps), 2) AS avg_fps, ROUND(AVG(rss_mib), 1) AS avg_rss FROM telemetry_metrics GROUP BY renderer ORDER BY avg_fps DESC;",
            };
            ui.set_sql_text(sql.into());
            run_sql_from_editor(&ui, &state);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_history_item_clicked(move |sql| {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let mut st = state.borrow_mut();
                let idx = st.active_sql_tab;
                if let Some(tab) = st.sql_tabs.get_mut(idx) {
                    tab.sql = sql.to_string();
                    tab.user_edited = true;
                }
            }
            ui.set_sql_text(sql);
            sync_sql_tabs(&ui, &state);
            ui.set_status_text("Loaded SQL from history (press Run or Ctrl+Enter to execute)".into());
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_history_run_clicked(move |sql| {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let mut st = state.borrow_mut();
                let idx = st.active_sql_tab;
                if let Some(tab) = st.sql_tabs.get_mut(idx) {
                    tab.sql = sql.to_string();
                    tab.user_edited = true;
                }
            }
            ui.set_sql_text(sql);
            sync_sql_tabs(&ui, &state);
            run_sql_from_editor(&ui, &state);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_schema_tree_toggled(move |table_name| {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let mut st = state.borrow_mut();
                let key = table_name.to_string();
                if !st.expanded_tables.remove(&key) {
                    st.expanded_tables.insert(key);
                }
            }
            sync_schema(&ui, &state);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_schema_identifier_inserted(move |ident| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let next_sql = {
                let mut st = state.borrow_mut();
                let idx = st.active_sql_tab;
                let formatted = if ident
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_')
                {
                    ident.to_string()
                } else {
                    format!("\"{}\"", ident.replace('"', "\"\""))
                };
                if let Some(tab) = st.sql_tabs.get_mut(idx) {
                    let trimmed = tab.sql.trim_end();
                    if trimmed.is_empty() {
                        tab.sql = formatted;
                    } else if trimmed.ends_with('(') || trimmed.ends_with('.') {
                        tab.sql = format!("{trimmed}{formatted}");
                    } else {
                        tab.sql = format!("{trimmed} {formatted}");
                    }
                    tab.user_edited = true;
                    tab.sql.clone()
                } else {
                    formatted
                }
            };
            ui.set_sql_text(next_sql.into());
            sync_sql_tabs(&ui, &state);
            ui.set_status_text(format!("Inserted `{ident}` into SQL editor").into());
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_open_recent_file(move |path_str| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let path = PathBuf::from(path_str.as_str());
            if !path.exists() {
                let mut st = state.borrow_mut();
                push_toast(
                    &mut st,
                    ToastSeverity::Warning,
                    "File Not Found",
                    format!("Recent file no longer exists: {}", path.display()),
                );
                return;
            }
            let ext = path
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if matches!(ext.as_str(), "csv" | "json") {
                import_data_path(&ui, &state, &path);
            } else {
                open_sqlite_path(&ui, &state, &path);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_sort_column_clicked(move |col| {
            let Some(ui) = ui_weak.upgrade() else { return };
            ui.set_grid_editing_row(-1);
            ui.set_grid_editing_col(-1);
            {
                let st = state.borrow();
                st.table.borrow_mut().toggle_sort(col.max(0) as usize);
                st.lazy_model.notify_reset();
            }
            sync_grid_headers_and_width(&ui, &state, false);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_column_resized(move |col, delta| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let col_idx = col.max(0) as usize;
            let update_info = {
                let st = state.borrow();
                let mut tbl = st.table.borrow_mut();
                if tbl.resize_column(col_idx, delta) {
                    let width = tbl.columns().get(col_idx).map(|c| c.width_px).unwrap_or(120.0);
                    let total_w = tbl.total_width_px();
                    drop(tbl);
                    // Update ONLY the resized header row in-place so the drag TouchArea is never torn down!
                    // Visible cells bind directly to `columns[cidx].width`, so no lazy_model reset is needed.
                    if let Some(mut hdr) = st.header_model.row_data(col_idx) {
                        hdr.width = width;
                        st.header_model.set_row_data(col_idx, hdr);
                    }
                    Some(total_w)
                } else {
                    None
                }
            };
            if let Some(total_w) = update_info {
                ui.set_total_table_width(total_w);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_row_selected(move |vrow| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let col = {
                let st = state.borrow();
                st.table.borrow_mut().select_visible_row(Some(vrow.max(0) as usize));
                st.selected_col
            };
            // Update DynamicDataGrid's selected-row property directly WITHOUT rebuilding row.cells
            // so mouse double-click TouchArea click_count is never reset on Click #1!
            ui.set_selected_row(vrow);
            sync_cell_inspector(&ui, &state, vrow.max(0) as usize, col);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_cell_selected(move |vrow, col| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let r = vrow.max(0) as usize;
            let c = col.max(0) as usize;
            {
                let mut st = state.borrow_mut();
                st.selected_col = c;
                st.table.borrow_mut().select_visible_row(Some(r));
            }
            ui.set_selected_row(vrow);
            ui.set_selected_col(col);
            sync_cell_inspector(&ui, &state, r, c);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_copy_cell_requested(move |vrow, col| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            let payload = {
                let tbl = st.table.borrow();
                tbl.get_visible_row(vrow.max(0) as usize)
                    .and_then(|(_, _, cells)| cells.get(col.max(0) as usize))
                    .map(|cell| {
                        if cell.is_null() {
                            "NULL".to_string()
                        } else {
                            cell.edit_text()
                        }
                    })
            };
            if let Some(text) = payload {
                match st.clipboard.set_text(&text) {
                    Ok(()) => {
                        push_toast(&mut st, ToastSeverity::Success, "Copied Cell", "Cell value copied to clipboard");
                        ui.set_status_text("Copied cell value to clipboard".into());
                    }
                    Err(e) => push_toast(&mut st, ToastSeverity::Error, "Clipboard Error", e.to_string()),
                }
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_inspector_apply_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let vrow = ui.get_selected_row();
            let col = ui.get_selected_col();
            if vrow < 0 || col < 0 {
                return;
            }
            let new_val = ui.get_inspector_text().to_string();
            commit_cell_edit(&ui, &state, vrow as usize, col as usize, &new_val);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_copy_row_requested(move |vrow| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            let tsv = {
                let tbl = st.table.borrow();
                tbl.get_visible_row(vrow.max(0) as usize).map(|(_, _, cells)| {
                    cells
                        .iter()
                        .map(|c| if c.is_null() { "NULL".to_string() } else { c.edit_text() })
                        .collect::<Vec<_>>()
                        .join("\t")
                })
            };
            if let Some(text) = tsv {
                match st.clipboard.set_text(&text) {
                    Ok(()) => {
                        push_toast(&mut st, ToastSeverity::Success, "Copied Row", "Row copied as TSV");
                        ui.set_status_text("Copied row as TSV".into());
                    }
                    Err(e) => push_toast(&mut st, ToastSeverity::Error, "Clipboard Error", e.to_string()),
                }
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_set_cell_null_requested(move |vrow, col| {
            let Some(ui) = ui_weak.upgrade() else { return };
            set_cell_null_at(&ui, &state, vrow.max(0) as usize, col.max(0) as usize);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_insert_row_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            if guard_query_running(&ui, &state) {
                return;
            }
            let tbl_opt = state.borrow().active_table_name.clone();
            let Some(tbl_name) = tbl_opt else {
                let mut st = state.borrow_mut();
                push_toast(
                    &mut st,
                    ToastSeverity::Warning,
                    "Insert Row",
                    "Select a writable table first",
                );
                return;
            };
            let res = {
                let st = state.borrow();
                let guard = st.conn.lock().unwrap();
                insert_row_in_sqlite(&guard, &tbl_name)
            };
            match res {
                Ok((rowid, cells)) => {
                    let new_vis = {
                        let mut st = state.borrow_mut();
                        st.table.borrow_mut().append_row(cells, Some(rowid));
                        st.table_total_rows += 1;
                        st.undo_actions.push(DataUndoAction::RowInsert {
                            table_name: tbl_name.clone(),
                            rowid,
                        });
                        st.lazy_model.notify_reset();
                        let vcnt = st.table.borrow().visible_rows();
                        let vis = vcnt.saturating_sub(1);
                        st.table.borrow_mut().select_visible_row(Some(vis));
                        ui.set_table_total_rows(st.table_total_rows as i32);
                        let page_count = st.table_total_rows.div_ceil(st.page_size.max(1)).max(1);
                        ui.set_page_count(page_count as i32);
                        ui.set_can_undo_edit(true);
                        push_toast(
                            &mut st,
                            ToastSeverity::Success,
                            "Row Inserted",
                            format!("Inserted rowid={rowid} into `{tbl_name}`"),
                        );
                        vis
                    };
                    ui.set_selected_row(new_vis as i32);
                    ui.set_status_text(format!("Inserted rowid={rowid} into {tbl_name}").into());
                    sync_schema(&ui, &state);
                    sync_cell_inspector(&ui, &state, new_vis, ui.get_selected_col().max(0) as usize);
                    sync_histogram(&ui, &state, ui.get_stats_column_index().max(0) as usize);
                }
                Err(err) => {
                    let mut st = state.borrow_mut();
                    push_toast(&mut st, ToastSeverity::Error, "Insert Row Error", err);
                }
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_delete_row_clicked(move |vrow| {
            let Some(ui) = ui_weak.upgrade() else { return };
            if guard_query_running(&ui, &state) {
                return;
            }
            let target_vrow = if vrow >= 0 {
                vrow as usize
            } else {
                let s = ui.get_selected_row();
                if s < 0 {
                    return;
                }
                s as usize
            };
            let info = {
                let st = state.borrow();
                let Some(tbl_name) = st.active_table_name.clone() else {
                    return;
                };
                let tbl = st.table.borrow();
                let Some((_, Some(rowid), _)) = tbl.get_visible_row(target_vrow) else {
                    return;
                };
                (tbl_name, rowid, tbl.columns().to_vec())
            };
            let (tbl_name, rowid, cols) = info;
            let del_res = {
                let st = state.borrow();
                let guard = st.conn.lock().unwrap();
                delete_row_in_sqlite(&guard, &tbl_name, rowid)
            };
            match del_res {
                Ok(()) => {
                    let next_sel = {
                        let mut st = state.borrow_mut();
                        let removed = st.table.borrow_mut().remove_visible_row(target_vrow);
                        if let Some((raw_row, values, _)) = removed {
                            st.table_total_rows = st.table_total_rows.saturating_sub(1);
                            st.undo_actions.push(DataUndoAction::RowDelete {
                                table_name: tbl_name.clone(),
                                raw_row,
                                rowid,
                                columns: cols,
                                values,
                            });
                            st.lazy_model.notify_reset();
                            ui.set_table_total_rows(st.table_total_rows as i32);
                            let page_count = st.table_total_rows.div_ceil(st.page_size.max(1)).max(1);
                            ui.set_page_count(page_count as i32);
                            ui.set_can_undo_edit(true);
                            push_toast(
                                &mut st,
                                ToastSeverity::Info,
                                "Row Deleted",
                                format!("Deleted rowid={rowid} (Undo available)"),
                            );
                        }
                        st.table.borrow().selected_visible_row()
                    };
                    ui.set_selected_row(next_sel.map(|r| r as i32).unwrap_or(-1));
                    ui.set_status_text(format!("Deleted rowid={rowid} from {tbl_name}").into());
                    sync_schema(&ui, &state);
                    if let Some(r) = next_sel {
                        sync_cell_inspector(&ui, &state, r, ui.get_selected_col().max(0) as usize);
                    }
                    sync_histogram(&ui, &state, ui.get_stats_column_index().max(0) as usize);
                }
                Err(err) => {
                    let mut st = state.borrow_mut();
                    push_toast(&mut st, ToastSeverity::Error, "Delete Row Error", err);
                }
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_inspector_set_null_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let vrow = ui.get_selected_row();
            let col = ui.get_selected_col();
            if vrow < 0 || col < 0 {
                return;
            }
            set_cell_null_at(&ui, &state, vrow as usize, col as usize);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_prev_page_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let target = {
                let st = state.borrow();
                st.active_table_name
                    .clone()
                    .filter(|_| st.page_index > 0)
                    .map(|name| (name, st.page_index - 1))
            };
            if let Some((name, page)) = target {
                load_table_page(&ui, &state, &name, page);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_next_page_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let target = {
                let st = state.borrow();
                let page_count = st.table_total_rows.div_ceil(st.page_size.max(1)).max(1);
                st.active_table_name
                    .clone()
                    .filter(|_| st.page_index + 1 < page_count)
                    .map(|name| (name, st.page_index + 1))
            };
            if let Some((name, page)) = target {
                load_table_page(&ui, &state, &name, page);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_cell_edit_cancelled(move || {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_status_text("Cell edit cancelled".into());
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_cell_edit_committed(move |vrow, col_idx, new_val| {
            let Some(ui) = ui_weak.upgrade() else { return };
            commit_cell_edit(
                &ui,
                &state,
                vrow.max(0) as usize,
                col_idx.max(0) as usize,
                new_val.as_str(),
            );
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_undo_edit_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            if guard_query_running(&ui, &state) {
                return;
            }
            ui.set_grid_editing_row(-1);
            ui.set_grid_editing_col(-1);
            let action = state.borrow_mut().undo_actions.pop();
            let Some(action) = action else { return };
            let mut schema_changed = false;
            match action {
                DataUndoAction::CellEdit => {
                    let mut st = state.borrow_mut();
                    let undone = st.table.borrow_mut().undo_last_edit();
                    if let Some((_raw, rowid_opt, col_idx, old_val)) = undone {
                        let col_name_opt = st
                            .table
                            .borrow()
                            .columns()
                            .get(col_idx)
                            .map(|c| c.name.clone());
                        if let (Some(tbl_name), Some(rowid), Some(col_name)) =
                            (st.active_table_name.clone(), rowid_opt, col_name_opt)
                        {
                            let res = {
                                let guard = st.conn.lock().unwrap();
                                update_cell_in_sqlite(&guard, &tbl_name, &col_name, rowid, &old_val)
                            };
                            if let Err(err) = res {
                                push_toast(&mut st, ToastSeverity::Error, "SQLite Undo Error", err);
                            }
                        }
                        st.lazy_model.notify_reset();
                        ui.set_can_undo_edit(!st.undo_actions.is_empty());
                        ui.set_status_text("Undid last cell edit".into());
                    }
                }
                DataUndoAction::RowInsert { table_name, rowid } => {
                    let mut st = state.borrow_mut();
                    let res = {
                        let guard = st.conn.lock().unwrap();
                        delete_row_in_sqlite(&guard, &table_name, rowid)
                    };
                    if let Err(err) = res {
                        push_toast(&mut st, ToastSeverity::Error, "SQLite Undo Error", err);
                    } else {
                        let _ = st.table.borrow_mut().remove_by_rowid(rowid);
                        st.table_total_rows = st.table_total_rows.saturating_sub(1);
                        st.lazy_model.notify_reset();
                        ui.set_table_total_rows(st.table_total_rows as i32);
                        let page_count = st.table_total_rows.div_ceil(st.page_size.max(1)).max(1);
                        ui.set_page_count(page_count as i32);
                        ui.set_status_text(format!("Undid row insert (rowid={rowid})").into());
                        schema_changed = true;
                    }
                    ui.set_can_undo_edit(!st.undo_actions.is_empty());
                }
                DataUndoAction::RowDelete {
                    table_name,
                    raw_row,
                    rowid,
                    columns,
                    values,
                } => {
                    let mut st = state.borrow_mut();
                    let res = {
                        let guard = st.conn.lock().unwrap();
                        reinsert_row_in_sqlite(&guard, &table_name, &columns, rowid, &values)
                    };
                    if let Err(err) = res {
                        push_toast(&mut st, ToastSeverity::Error, "SQLite Undo Error", err);
                    } else {
                        st.table.borrow_mut().reinsert_raw_row(raw_row, values, Some(rowid));
                        st.table_total_rows += 1;
                        st.lazy_model.notify_reset();
                        ui.set_table_total_rows(st.table_total_rows as i32);
                        let page_count = st.table_total_rows.div_ceil(st.page_size.max(1)).max(1);
                        ui.set_page_count(page_count as i32);
                        ui.set_status_text(format!("Restored deleted row (rowid={rowid})").into());
                        schema_changed = true;
                    }
                    ui.set_can_undo_edit(!st.undo_actions.is_empty());
                }
            }
            if schema_changed {
                sync_schema(&ui, &state);
            }
            sync_histogram(&ui, &state, ui.get_stats_column_index().max(0) as usize);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_copy_selected_row_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            let json_row = {
                let tbl = st.table.borrow();
                let vrow = tbl.selected_visible_row().unwrap_or(0);
                tbl.get_visible_row(vrow).map(|(_, _, cells)| {
                    let mut obj = serde_json::Map::new();
                    for (col, val) in tbl.columns().iter().zip(cells.iter()) {
                        let jv = match val {
                            CellValue::Null => serde_json::Value::Null,
                            CellValue::Int(i) => serde_json::Value::from(*i),
                            CellValue::Float(f) => serde_json::Number::from_f64(*f)
                                .map(serde_json::Value::Number)
                                .unwrap_or(serde_json::Value::Null),
                            CellValue::Text(s) => serde_json::Value::String(s.clone()),
                            CellValue::Blob(b) => {
                                serde_json::Value::String(format!("<BLOB {}B>", b.len()))
                            }
                        };
                        obj.insert(col.name.clone(), jv);
                    }
                    serde_json::to_string_pretty(&obj).unwrap_or_default()
                })
            };
            if let Some(payload) = json_row {
                match st.clipboard.set_text(&payload) {
                    Ok(()) => {
                        push_toast(&mut st, ToastSeverity::Success, "Copied Row", "Selected row copied as JSON");
                        ui.set_status_text("Copied selected row as JSON".into());
                    }
                    Err(e) => push_toast(&mut st, ToastSeverity::Error, "Clipboard Error", e.to_string()),
                }
            } else {
                push_toast(&mut st, ToastSeverity::Warning, "Copy Row", "No rows available to copy");
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_apply_filter_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            ui.set_grid_editing_row(-1);
            ui.set_grid_editing_col(-1);
            let col_idx = ui.get_filter_column_index().max(0) as usize;
            let op = FilterOperator::from_index(ui.get_filter_op_index());
            let val = ui.get_filter_value().to_string();
            {
                let st = state.borrow();
                st.table.borrow_mut().add_filter(ColumnFilter {
                    col_index: col_idx,
                    op,
                    value: val,
                });
                st.lazy_model.notify_reset();
            }
            sync_active_filters(&ui, &state);
            sync_histogram(&ui, &state, ui.get_stats_column_index().max(0) as usize);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_remove_filter_clicked(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            ui.set_grid_editing_row(-1);
            ui.set_grid_editing_col(-1);
            {
                let st = state.borrow();
                st.table.borrow_mut().remove_filter(idx.max(0) as usize);
                st.lazy_model.notify_reset();
            }
            sync_active_filters(&ui, &state);
            sync_histogram(&ui, &state, ui.get_stats_column_index().max(0) as usize);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_clear_filter_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            ui.set_grid_editing_row(-1);
            ui.set_grid_editing_col(-1);
            ui.set_filter_value("".into());
            {
                let st = state.borrow();
                st.table.borrow_mut().clear_filters();
                st.lazy_model.notify_reset();
            }
            sync_active_filters(&ui, &state);
            sync_histogram(&ui, &state, ui.get_stats_column_index().max(0) as usize);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_stats_column_changed(move |col_idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            sync_histogram(&ui, &state, col_idx.max(0) as usize);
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
            let cmd_id = state.borrow().command_ids.get(idx as usize).cloned();
            ui.set_command_palette_open(false);
            if let Some(id) = cmd_id {
                state.borrow_mut().commands.record_used(&id);
                match id.as_str() {
                    "run-sql" => run_sql_from_editor(&ui, &state),
                    "table-orders" => load_table_by_name(&ui, &state, "orders"),
                    "table-wide" => load_table_by_name(&ui, &state, "wide_analytics_16col"),
                    "table-telemetry" => load_table_by_name(&ui, &state, "telemetry_metrics"),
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
                    "open-about" => ui.set_about_open(true),
                    _ => {}
                }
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
                ui.set_about_open(false);
                ui.invoke_focus_root();
            }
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
                "left" => (160.0, 460.0),
                "right" => (200.0, 480.0),
                "sql" => (80.0, 360.0),
                _ => (100.0, 600.0),
            };
            st.settings.set_pane_width(key.as_str(), width_px, min_px, max_px);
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
        let state = state.clone();
        ui.on_toast_action_clicked(move |id, _| {
            let mut st = state.borrow_mut();
            st.toasts.dismiss_active(id as u64);
            sync_toasts(&st);
            if !st.toasts.has_active() {
                st.toast_timer.stop();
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

fn open_sqlite_path(ui: &DataStudioWindow, state: &Rc<RefCell<ControllerState>>, path: &Path) {
    let tokio_opt = state.borrow().tokio_handle.clone();
    if let Some(handle) = tokio_opt {
        let path_owned = path.to_path_buf();
        let ui_weak = ui.as_weak();
        ui.set_status_text(format!("Opening {}...", path_owned.display()).into());
        handle.spawn(async move {
            let p2 = path_owned.clone();
            let res = tokio::task::spawn_blocking(move || {
                Connection::open(&p2).map_err(|e| e.to_string())
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = ui_weak.upgrade() else { return };
                let Some(st_rc) =
                    ACTIVE_DS_STATE.with(|c| c.borrow().as_ref().and_then(|w| w.upgrade()))
                else {
                    return;
                };
                finish_open_sqlite(&ui, &st_rc, &path_owned, res);
            });
        });
    } else {
        let res = Connection::open(path).map_err(|e| e.to_string());
        finish_open_sqlite(ui, state, path, res);
    }
}

fn finish_open_sqlite(
    ui: &DataStudioWindow,
    state: &Rc<RefCell<ControllerState>>,
    path: &Path,
    res: Result<Connection, String>,
) {
    match res {
        Ok(conn) => {
            let ih = get_interrupt_handle(&conn);
            {
                let mut st = state.borrow_mut();
                st.query_gen.fetch_add(1, Ordering::SeqCst);
                st.conn = Arc::new(Mutex::new(conn));
                st.interrupt_handle = Some(ih);
                st.active_table_name = None;
                st.settings.record_recent_file(&path.display().to_string());
                let _ = save_settings_atomic(&st.settings_path, &st.settings);
            }
            sync_recent_files(state);
            ui.set_query_running(false);
            let label = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("sqlite.db");
            ui.set_db_label(format!("SQLite: {label}").into());
            sync_schema(ui, state);
            let first_name = {
                let st = state.borrow();
                let guard = st.conn.lock().unwrap();
                introspect_schema(&guard)
                    .ok()
                    .and_then(|v| v.first().map(|t| t.name.clone()))
            };
            if let Some(name) = first_name {
                load_table_by_name(ui, state, &name);
            } else {
                clear_grid_state(ui, state);
            }
        }
        Err(e) => {
            let mut st = state.borrow_mut();
            push_toast(&mut st, ToastSeverity::Error, "Open SQLite Error", e);
        }
    }
}

fn import_data_path(ui: &DataStudioWindow, state: &Rc<RefCell<ControllerState>>, path: &Path) {
    let table_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("imported")
        .replace(|c: char| !c.is_ascii_alphanumeric() && c != '_', "_");
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let (tokio_opt, conn_arc) = {
        let st = state.borrow();
        (st.tokio_handle.clone(), st.conn.clone())
    };
    if let Some(handle) = tokio_opt {
        let path_owned = path.to_path_buf();
        let tbl_owned = table_name.clone();
        let ui_weak = ui.as_weak();
        ui.set_status_text(format!("Importing {}...", path_owned.display()).into());
        handle.spawn(async move {
            let p2 = path_owned.clone();
            let t2 = tbl_owned.clone();
            let res = tokio::task::spawn_blocking(move || {
                let guard = conn_arc.lock().unwrap();
                if ext == "json" {
                    import_json_into_sqlite(&guard, &p2, &t2)
                } else {
                    import_csv_into_sqlite(&guard, &p2, &t2)
                }
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = ui_weak.upgrade() else { return };
                let Some(st_rc) =
                    ACTIVE_DS_STATE.with(|c| c.borrow().as_ref().and_then(|w| w.upgrade()))
                else {
                    return;
                };
                finish_import_data(&ui, &st_rc, &path_owned, &tbl_owned, res);
            });
        });
    } else {
        let res = {
            let guard = conn_arc.lock().unwrap();
            if ext == "json" {
                import_json_into_sqlite(&guard, path, &table_name)
            } else {
                import_csv_into_sqlite(&guard, path, &table_name)
            }
        };
        finish_import_data(ui, state, path, &table_name, res);
    }
}

fn finish_import_data(
    ui: &DataStudioWindow,
    state: &Rc<RefCell<ControllerState>>,
    path: &Path,
    table_name: &str,
    res: Result<usize, String>,
) {
    match res {
        Ok(n) => {
            {
                let mut st = state.borrow_mut();
                st.settings.record_recent_file(&path.display().to_string());
                let _ = save_settings_atomic(&st.settings_path, &st.settings);
                push_toast(
                    &mut st,
                    ToastSeverity::Success,
                    "Import Complete",
                    format!("Imported {n} rows into table `{table_name}`"),
                );
            }
            sync_recent_files(state);
            sync_schema(ui, state);
            load_table_by_name(ui, state, table_name);
        }
        Err(err) => {
            let mut st = state.borrow_mut();
            push_toast(&mut st, ToastSeverity::Error, "Import Error", err);
        }
    }
}

fn export_csv_path(ui: &DataStudioWindow, state: &Rc<RefCell<ControllerState>>, path: &Path) {
    let tokio_opt = state.borrow().tokio_handle.clone();
    if let Some(handle) = tokio_opt {
        let table_snapshot = state.borrow().table.borrow().clone();
        let path_owned = path.to_path_buf();
        let ui_weak = ui.as_weak();
        handle.spawn(async move {
            let p2 = path_owned.clone();
            let res = tokio::task::spawn_blocking(move || export_table_to_csv(&table_snapshot, &p2))
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = ui_weak.upgrade() else { return };
                let Some(st_rc) =
                    ACTIVE_DS_STATE.with(|c| c.borrow().as_ref().and_then(|w| w.upgrade()))
                else {
                    return;
                };
                let mut st = st_rc.borrow_mut();
                match res {
                    Ok(n) => {
                        let msg = format!("Exported {n} rows -> {}", path_owned.display());
                        push_toast(&mut st, ToastSeverity::Success, "CSV Export", msg.clone());
                        ui.set_status_text(msg.into());
                    }
                    Err(e) => push_toast(&mut st, ToastSeverity::Error, "CSV Export Error", e),
                }
            });
        });
    } else {
        let mut st = state.borrow_mut();
        let res = export_table_to_csv(&st.table.borrow(), path);
        match res {
            Ok(n) => {
                let msg = format!("Exported {n} rows -> {}", path.display());
                push_toast(&mut st, ToastSeverity::Success, "CSV Export", msg.clone());
                ui.set_status_text(msg.into());
            }
            Err(e) => push_toast(&mut st, ToastSeverity::Error, "CSV Export Error", e),
        }
    }
}

fn export_json_path(ui: &DataStudioWindow, state: &Rc<RefCell<ControllerState>>, path: &Path) {
    let tokio_opt = state.borrow().tokio_handle.clone();
    if let Some(handle) = tokio_opt {
        let table_snapshot = state.borrow().table.borrow().clone();
        let path_owned = path.to_path_buf();
        let ui_weak = ui.as_weak();
        handle.spawn(async move {
            let p2 = path_owned.clone();
            let res =
                tokio::task::spawn_blocking(move || export_table_to_json(&table_snapshot, &p2))
                    .await
                    .unwrap_or_else(|e| Err(e.to_string()));
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = ui_weak.upgrade() else { return };
                let Some(st_rc) =
                    ACTIVE_DS_STATE.with(|c| c.borrow().as_ref().and_then(|w| w.upgrade()))
                else {
                    return;
                };
                let mut st = st_rc.borrow_mut();
                match res {
                    Ok(n) => {
                        let msg = format!("Exported {n} rows -> {}", path_owned.display());
                        push_toast(&mut st, ToastSeverity::Success, "JSON Export", msg.clone());
                        ui.set_status_text(msg.into());
                    }
                    Err(e) => push_toast(&mut st, ToastSeverity::Error, "JSON Export Error", e),
                }
            });
        });
    } else {
        let mut st = state.borrow_mut();
        let res = export_table_to_json(&st.table.borrow(), path);
        match res {
            Ok(n) => {
                let msg = format!("Exported {n} rows -> {}", path.display());
                push_toast(&mut st, ToastSeverity::Success, "JSON Export", msg.clone());
                ui.set_status_text(msg.into());
            }
            Err(e) => push_toast(&mut st, ToastSeverity::Error, "JSON Export Error", e),
        }
    }
}

fn guard_query_running(ui: &DataStudioWindow, state: &Rc<RefCell<ControllerState>>) -> bool {
    if ui.get_query_running() {
        let mut st = state.borrow_mut();
        push_toast(
            &mut st,
            ToastSeverity::Warning,
            "Query Running",
            "Cancel the running SQL query before modifying data or switching tables",
        );
        true
    } else {
        false
    }
}

fn clear_grid_state(ui: &DataStudioWindow, state: &Rc<RefCell<ControllerState>>) {
    {
        let mut st = state.borrow_mut();
        st.active_table_name = None;
        *st.table.borrow_mut() = DynamicTableState::empty();
        st.lazy_model.notify_reset();
        st.header_model.set_vec(Vec::new());
        st.filter_col_model.set_vec(Vec::new());
        st.histogram_model.set_vec(Vec::new());
    }
    ui.set_active_table_name("".into());
    ui.set_selected_row(-1);
    ui.set_grid_editing_row(-1);
    ui.set_grid_editing_col(-1);
    ui.set_grid_scroll_x(0.0);
    ui.set_total_table_width(800.0);
    ui.set_query_meta_text("0 rows · 0 cols".into());
    ui.set_stats_title("Column Stats".into());
    ui.set_stats_summary("No tables in database".into());
}

fn load_table_by_name(
    ui: &DataStudioWindow,
    state: &Rc<RefCell<ControllerState>>,
    table_name: &str,
) {
    load_table_page(ui, state, table_name, 0);
}

fn load_table_page(
    ui: &DataStudioWindow,
    state: &Rc<RefCell<ControllerState>>,
    table_name: &str,
    page_idx: usize,
) {
    if guard_query_running(ui, state) {
        return;
    }
    let page_size = state.borrow().page_size;
    let offset = page_idx * page_size;
    let res = {
        let st = state.borrow();
        let guard = st.conn.lock().unwrap();
        query_table_with_rowid_page(&guard, table_name, page_size, offset)
    };
    let sql_preview = format!("SELECT * FROM \"{table_name}\" LIMIT {page_size} OFFSET {offset};");

    // Protect user-edited SQL tabs from being overwritten when clicking Schema Explorer tables
    let preserve_sql = {
        let mut st = state.borrow_mut();
        let active_idx = st.active_sql_tab;
        if let Some(tab) = st.sql_tabs.get_mut(active_idx) {
            if tab.user_edited {
                true
            } else {
                tab.sql = sql_preview.clone();
                false
            }
        } else {
            false
        }
    };
    if !preserve_sql {
        ui.set_sql_text(sql_preview.clone().into());
    }

    match res {
        Ok((query_res, total_rows)) => {
            {
                let mut st = state.borrow_mut();
                st.page_index = page_idx;
                st.table_total_rows = total_rows;
            }
            let page_count = total_rows.div_ceil(page_size.max(1)).max(1);
            ui.set_paging_enabled(true);
            ui.set_page_index(page_idx as i32);
            ui.set_page_count(page_count as i32);
            ui.set_table_total_rows(total_rows as i32);
            apply_query_result(ui, state, sql_preview, Ok(query_res));
            if preserve_sql {
                ui.set_status_text(
                    format!("Loaded table '{table_name}' (SQL tab preserved)").into(),
                );
            }
        }
        Err(err) => {
            ui.set_paging_enabled(false);
            apply_query_result(ui, state, sql_preview, Err(err));
        }
    }
    sync_schema(ui, state);
}

fn commit_cell_edit(
    ui: &DataStudioWindow,
    state: &Rc<RefCell<ControllerState>>,
    vrow: usize,
    col_idx: usize,
    new_val: &str,
) {
    if guard_query_running(ui, state) {
        return;
    }
    let mut st = state.borrow_mut();
    let edited = st.table.borrow_mut().edit_cell(vrow, col_idx, new_val);
    if let Some((_raw_row, rowid_opt, parsed_val)) = edited {
        let col_name_opt = st
            .table
            .borrow()
            .columns()
            .get(col_idx)
            .map(|c| c.name.clone());
        if let (Some(tbl_name), Some(rowid), Some(col_name)) =
            (st.active_table_name.clone(), rowid_opt, col_name_opt)
        {
            let update_res = {
                let guard = st.conn.lock().unwrap();
                update_cell_in_sqlite(&guard, &tbl_name, &col_name, rowid, &parsed_val)
            };
            if let Err(err) = update_res {
                let _ = st.table.borrow_mut().undo_last_edit();
                push_toast(&mut st, ToastSeverity::Error, "SQLite UPDATE Error", err);
            } else {
                st.undo_actions.push(DataUndoAction::CellEdit);
                st.logger.record(
                    "INFO",
                    "edit",
                    &format!("Updated {tbl_name}.{col_name} rowid={rowid}"),
                );
                ui.set_status_text(
                    format!("Updated {tbl_name}.{col_name} (rowid={rowid})").into(),
                );
            }
        } else {
            st.undo_actions.push(DataUndoAction::CellEdit);
            ui.set_status_text("Updated cell in memory (read-only SQL/view result)".into());
        }
        st.lazy_model.notify_row_changed(vrow);
        ui.set_can_undo_edit(!st.undo_actions.is_empty());
        drop(st);
        sync_cell_inspector(ui, state, vrow, col_idx);
        sync_histogram(ui, state, ui.get_stats_column_index().max(0) as usize);
    }
}

fn set_cell_null_at(
    ui: &DataStudioWindow,
    state: &Rc<RefCell<ControllerState>>,
    vrow_u: usize,
    col_u: usize,
) {
    if guard_query_running(ui, state) {
        return;
    }
    let mut st = state.borrow_mut();
    let edited = st.table.borrow_mut().set_cell_null(vrow_u, col_u);
    if let Some((_raw, rowid_opt, parsed_val)) = edited {
        let col_name_opt = st
            .table
            .borrow()
            .columns()
            .get(col_u)
            .map(|c| c.name.clone());
        if let (Some(tbl_name), Some(rowid), Some(col_name)) =
            (st.active_table_name.clone(), rowid_opt, col_name_opt)
        {
            let update_res = {
                let guard = st.conn.lock().unwrap();
                update_cell_in_sqlite(&guard, &tbl_name, &col_name, rowid, &parsed_val)
            };
            if let Err(err) = update_res {
                let _ = st.table.borrow_mut().undo_last_edit();
                push_toast(&mut st, ToastSeverity::Error, "SQLite UPDATE Error", err);
            } else {
                st.undo_actions.push(DataUndoAction::CellEdit);
                ui.set_status_text(
                    format!("Set {tbl_name}.{col_name} = NULL (rowid={rowid})").into(),
                );
            }
        } else {
            st.undo_actions.push(DataUndoAction::CellEdit);
            ui.set_status_text("Set cell to NULL in memory".into());
        }
        st.lazy_model.notify_row_changed(vrow_u);
        ui.set_can_undo_edit(!st.undo_actions.is_empty());
        drop(st);
        sync_cell_inspector(ui, state, vrow_u, col_u);
        sync_histogram(ui, state, ui.get_stats_column_index().max(0) as usize);
    }
}

fn sync_sql_tabs(ui: &DataStudioWindow, state: &Rc<RefCell<ControllerState>>) {
    let st = state.borrow();
    let items: Vec<TabBarItem> = st
        .sql_tabs
        .iter()
        .map(|t| TabBarItem {
            id: t.id.to_string().into(),
            title: t.title.clone().into(),
            dirty: t.user_edited,
            closable: st.sql_tabs.len() > 1,
            pinned: false,
        })
        .collect();
    let active = st.active_sql_tab as i32;
    st.sql_tab_model.set_vec(items);
    ui.set_active_sql_tab(active);
}

fn sync_cell_inspector(
    ui: &DataStudioWindow,
    state: &Rc<RefCell<ControllerState>>,
    vrow: usize,
    col_idx: usize,
) {
    let st = state.borrow();
    let tbl = st.table.borrow();
    let Some(col) = tbl.columns().get(col_idx) else {
        ui.set_inspector_header("No cell selected".into());
        ui.set_inspector_text("".into());
        ui.set_inspector_is_null(false);
        ui.set_inspector_is_blob(false);
        ui.set_inspector_can_edit(false);
        return;
    };
    let Some((_, _, cells)) = tbl.get_visible_row(vrow) else {
        ui.set_inspector_header("No cell selected".into());
        ui.set_inspector_text("".into());
        ui.set_inspector_is_null(false);
        ui.set_inspector_is_blob(false);
        ui.set_inspector_can_edit(false);
        return;
    };
    let cell = cells.get(col_idx).unwrap_or(&CellValue::Null);
    ui.set_inspector_header(
        format!("Row {} · {} ({})", vrow + 1, col.name, col.type_tag.as_str()).into(),
    );
    ui.set_inspector_is_null(cell.is_null());
    ui.set_inspector_is_blob(cell.is_blob());
    ui.set_inspector_can_edit(!cell.is_blob());

    let raw = cell.edit_text();
    let formatted = if matches!(cell, CellValue::Text(_))
        && (raw.trim_start().starts_with('{') || raw.trim_start().starts_with('['))
    {
        serde_json::from_str::<serde_json::Value>(&raw)
            .ok()
            .and_then(|v| serde_json::to_string_pretty(&v).ok())
            .unwrap_or(raw)
    } else {
        raw
    };
    ui.set_inspector_text(formatted.into());
}

fn run_sql_from_editor(ui: &DataStudioWindow, state: &Rc<RefCell<ControllerState>>) {
    if guard_query_running(ui, state) {
        return;
    }
    let sql = ui.get_sql_text().to_string();
    let (tokio_opt, conn_arc, qgen_arc) = {
        let st = state.borrow();
        (st.tokio_handle.clone(), st.conn.clone(), st.query_gen.clone())
    };
    let my_gen = qgen_arc.fetch_add(1, Ordering::SeqCst) + 1;

    if let Some(handle) = tokio_opt {
        ui.set_query_running(true);
        let ui_weak = ui.as_weak();
        handle.spawn(async move {
            let sql_for_worker = sql.clone();
            let res = tokio::task::spawn_blocking(move || {
                let guard = conn_arc.lock().unwrap();
                execute_sql_query(&guard, &sql_for_worker)
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()));

            let _ = slint::invoke_from_event_loop(move || {
                if qgen_arc.load(Ordering::SeqCst) != my_gen {
                    return;
                }
                PENDING_SQL_RESULT.with(|c| {
                    *c.borrow_mut() = Some((my_gen, sql, res));
                });
                if let Some(ui) = ui_weak.upgrade() {
                    let pending = PENDING_SQL_RESULT.with(|c| c.borrow_mut().take());
                    let state_opt = ACTIVE_DS_STATE
                        .with(|c| c.borrow().as_ref().and_then(|w| w.upgrade()));
                    if let (Some((gen_id, s, r)), Some(st)) = (pending, state_opt)
                        && st.borrow().query_gen.load(Ordering::SeqCst) == gen_id
                    {
                        apply_query_result(&ui, &st, s, r);
                        sync_schema(&ui, &st);
                    }
                }
            });
        });
    } else {
        let res = {
            let guard = conn_arc.lock().unwrap();
            execute_sql_query(&guard, &sql)
        };
        apply_query_result(ui, state, sql, res);
        sync_schema(ui, state);
    }
}

fn apply_query_result(
    ui: &DataStudioWindow,
    state: &Rc<RefCell<ControllerState>>,
    sql: String,
    res: Result<QueryExecutionResult, String>,
) {
    ui.set_query_running(false);
    ui.set_grid_editing_row(-1);
    ui.set_grid_editing_col(-1);
    match res {
        Ok(q) => {
            let row_count = q.rows.len();
            let col_count = q.columns.len();
            let elapsed_ms = q.elapsed_ms;
            let best_numeric_col = q
                .columns
                .iter()
                .position(|c| c.type_tag.is_numeric() && c.name != "id")
                .or_else(|| q.columns.iter().position(|c| c.type_tag.is_numeric()))
                .unwrap_or(0);

            {
                let mut st = state.borrow_mut();
                st.active_table_name = q.source_table.clone();
                *st.table.borrow_mut() = DynamicTableState::from_data(q.columns, q.rows, q.rowids);
                st.undo_actions.clear();
                st.active_filters_model.set_vec(Vec::new());
                st.lazy_model.notify_reset();
                st.history.insert(
                    0,
                    QueryHistoryEntry {
                        sql,
                        elapsed_ms,
                        row_count,
                        error: None,
                    },
                );
                st.history.truncate(50);
                let hist_path = st.settings_path.with_file_name("query-history.json");
                let _ = save_query_history_atomic(&hist_path, &st.history);
                sync_history_model(&st);
            }

            ui.set_query_error("".into());
            ui.set_grid_scroll_x(0.0);
            ui.set_selected_row(-1);
            ui.set_selected_col(0);
            ui.set_can_undo_edit(false);
            if state.borrow().active_table_name.is_none() {
                ui.set_paging_enabled(false);
            }
            ui.set_inspector_header("No cell selected".into());
            ui.set_inspector_text("".into());
            ui.set_inspector_is_null(false);
            ui.set_inspector_is_blob(false);
            ui.set_inspector_can_edit(false);
            ui.set_active_table_name(
                state
                    .borrow()
                    .active_table_name
                    .clone()
                    .unwrap_or_default()
                    .into(),
            );
            ui.set_query_meta_text(
                format!("{row_count} rows · {col_count} cols · {elapsed_ms:.2} ms").into(),
            );
            ui.set_filter_value("".into());

            // Populate filter_col_model BEFORE setting filter_column_index so ComboBox stays in sync!
            sync_grid_headers_and_width(ui, state, true);
            ui.set_filter_column_index(best_numeric_col as i32);
            ui.set_stats_column_index(best_numeric_col as i32);
            sync_histogram(ui, state, best_numeric_col);
        }
        Err(err) => {
            ui.set_query_error(err.clone().into());
            let mut st = state.borrow_mut();
            st.history.insert(
                0,
                QueryHistoryEntry {
                    sql,
                    elapsed_ms: 0.0,
                    row_count: 0,
                    error: Some(err),
                },
            );
            st.history.truncate(50);
            let hist_path = st.settings_path.with_file_name("query-history.json");
            let _ = save_query_history_atomic(&hist_path, &st.history);
            sync_history_model(&st);
        }
    }
}

fn sync_schema(ui: &DataStudioWindow, state: &Rc<RefCell<ControllerState>>) {
    let st = state.borrow();
    let active = st.active_table_name.as_deref().unwrap_or("");
    let guard = st.conn.lock().unwrap();
    if let Ok(tables) = introspect_schema(&guard) {
        let mut flat_rows = Vec::with_capacity(tables.len());
        let mut tree_rows = Vec::with_capacity(tables.len() * 2);
        for t in tables {
            let expanded = st.expanded_tables.contains(&t.name);
            let summary = t
                .columns
                .iter()
                .take(4)
                .map(|c| {
                    if c.decl_type.is_empty() {
                        c.name.clone()
                    } else {
                        format!("{}:{}", c.name, c.decl_type)
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            flat_rows.push(SchemaTableItem {
                selected: t.name == active,
                col_count: t.columns.len() as i32,
                row_count: t.row_count as i32,
                name: t.name.clone().into(),
                cols_summary: summary.into(),
            });
            tree_rows.push(SchemaTreeRow {
                is_table: true,
                table_name: t.name.clone().into(),
                column_name: "".into(),
                label: t.name.clone().into(),
                detail: format!("{}c · {}r", t.columns.len(), t.row_count).into(),
                expanded,
                active: t.name == active,
            });
            if expanded {
                for c in &t.columns {
                    let dtype = if c.decl_type.is_empty() {
                        "ANY".to_string()
                    } else {
                        c.decl_type.clone()
                    };
                    tree_rows.push(SchemaTreeRow {
                        is_table: false,
                        table_name: t.name.clone().into(),
                        column_name: c.name.clone().into(),
                        label: c.name.clone().into(),
                        detail: dtype.into(),
                        expanded: false,
                        active: false,
                    });
                }
            }
        }
        st.schema_model.set_vec(flat_rows);
        st.schema_tree_model.set_vec(tree_rows);
    }
    let _ = ui;
}

fn sync_active_filters(ui: &DataStudioWindow, state: &Rc<RefCell<ControllerState>>) {
    let st = state.borrow();
    let tbl = st.table.borrow();
    let chips: Vec<ActiveFilterChip> = tbl
        .filters()
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let col_name = tbl
                .columns()
                .get(f.col_index)
                .map(|c| c.name.as_str())
                .unwrap_or("col");
            let label = if matches!(f.op, FilterOperator::IsNull | FilterOperator::IsNotNull) {
                format!("{col_name} {}", f.op.label())
            } else {
                format!("{col_name} {} {}", f.op.label(), f.value.trim())
            };
            ActiveFilterChip {
                index: i as i32,
                label: label.into(),
            }
        })
        .collect();
    let vis = tbl.visible_rows();
    let tot = tbl.total_rows();
    let has_filters = !chips.is_empty();
    drop(tbl);
    st.active_filters_model.set_vec(chips);
    if has_filters {
        ui.set_query_meta_text(format!("{vis} / {tot} rows (filtered)").into());
    } else {
        ui.set_query_meta_text(format!("{tot} rows").into());
    }
}

fn sync_recent_files(state: &Rc<RefCell<ControllerState>>) {
    let st = state.borrow();
    let items: Vec<SharedString> = st
        .settings
        .recent_files
        .iter()
        .map(SharedString::from)
        .collect();
    st.recent_files_model.set_vec(items);
}

fn sync_grid_headers_and_width(
    ui: &DataStudioWindow,
    state: &Rc<RefCell<ControllerState>>,
    rebuild_filter_cols: bool,
) {
    let st = state.borrow();
    let tbl = st.table.borrow();
    let sort_col = tbl.sort_column();
    let sort_dir = tbl.sort_direction().as_i32();

    let headers: Vec<DynamicColumnHeader> = tbl
        .columns()
        .iter()
        .enumerate()
        .map(|(i, c)| DynamicColumnHeader {
            col_index: i as i32,
            name: c.name.clone().into(),
            type_tag: c.type_tag.as_str().into(),
            width: c.width_px,
            sort_direction: if sort_col == Some(i) { sort_dir } else { 0 },
            align_right: c.type_tag.is_numeric(),
        })
        .collect();
    let col_names: Option<Vec<SharedString>> = if rebuild_filter_cols {
        Some(
            tbl.columns()
                .iter()
                .map(|c| SharedString::from(&c.name))
                .collect(),
        )
    } else {
        None
    };
    let total_w = tbl.total_width_px();
    drop(tbl);

    if st.header_model.row_count() == headers.len() {
        for (i, h) in headers.into_iter().enumerate() {
            st.header_model.set_row_data(i, h);
        }
    } else {
        st.header_model.set_vec(headers);
    }
    if let Some(names) = col_names {
        st.filter_col_model.set_vec(names);
    }
    ui.set_total_table_width(total_w);
}

fn sync_histogram(ui: &DataStudioWindow, state: &Rc<RefCell<ControllerState>>, col_idx: usize) {
    let st = state.borrow();
    let tbl = st.table.borrow();
    if let Some(stats) = tbl.compute_column_stats(col_idx, 8) {
        ui.set_stats_title(format!("{} ({} rows)", stats.column_name, stats.total_rows).into());
        let summary = if let (Some(min), Some(max), Some(avg), Some(med)) =
            (stats.min, stats.max, stats.avg, stats.median)
        {
            format!(
                "{min:.0}..{max:.0} · avg {avg:.1} · med {med:.1} · NULL {}",
                stats.null_count
            )
        } else {
            format!("Text · non-null {} · NULL {}", stats.non_null_count, stats.null_count)
        };
        ui.set_stats_summary(summary.into());
        let bars: Vec<BarChartItem> = stats
            .bins
            .into_iter()
            .map(|b| BarChartItem {
                label: b.label.into(),
                ratio: b.ratio,
                value_text: b.count.to_string().into(),
            })
            .collect();
        st.histogram_model.set_vec(bars);
    } else {
        ui.set_stats_title("Column Stats".into());
        ui.set_stats_summary("No column selected".into());
        st.histogram_model.set_vec(Vec::new());
    }
}

fn sync_history_model(st: &ControllerState) {
    let rows: Vec<QueryHistoryItem> = st
        .history
        .iter()
        .map(|h| QueryHistoryItem {
            sql: h.sql.clone().into(),
            meta: if let Some(ref e) = h.error {
                e.clone().into()
            } else {
                format!("{} rows · {:.2} ms", h.row_count, h.elapsed_ms).into()
            },
            is_error: h.error.is_some(),
        })
        .collect();
    st.history_model.set_vec(rows);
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
    ui: &DataStudioWindow,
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
    ui: &DataStudioWindow,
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
) {
    st.toasts.push(severity, title, message, "", "");
    sync_toasts(st);
    if !st.toast_timer.running() {
        st.toast_timer
            .start(TimerMode::Repeated, Duration::from_millis(500), move || {
                let Some(st_rc) =
                    ACTIVE_DS_STATE.with(|c| c.borrow().as_ref().and_then(|w| w.upgrade()))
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
