use std::cell::RefCell;
use std::rc::Rc;

use slint::{Color, ComponentHandle, Image, Model, ModelRc, Rgb8Pixel, SharedPixelBuffer, SharedString, VecModel};
use ui_kit::color_picker::{
    HsvColor, RgbColor, contrast_ratio, hsv_to_rgb, render_hue_bar_rgb8, render_sv_plane_rgb8,
    rgb_to_hsv, wcag_grade,
};
use ui_kit::command_registry::{CommandEntry, CommandRegistry};
use ui_kit::shell_state::ShellLayoutState;
use ui_kit::tab_manager::{TabItem, TabManager};
use ui_kit::table_model::{DataGridState, SortDirection};
use ui_kit::tree_model::TreeModelState;

use crate::models::{LiveDataGridModel, LiveTreeModel};
use crate::{
    ActivityNavItem, ColorSwatchItem, CommandPaletteItem, FilterChipItem, NavSectionItem,
    ShortcutRowItem, ShowcaseWindow, TabBarItem,
};

struct SectionSpec {
    id: &'static str,
    icon: &'static str,
    label: &'static str,
    caption: &'static str,
    badge: &'static str,
    tab_title: &'static str,
}

const SECTIONS: &[SectionSpec] = &[
    SectionSpec {
        id: "workspace",
        icon: "W",
        label: "Workspace",
        caption: "統合シェル・キーボード",
        badge: "LIVE",
        tab_title: "Workspace Overview",
    },
    SectionSpec {
        id: "data",
        icon: "D",
        label: "Tree & DataGrid",
        caption: "階層ツリー・10k 表",
        badge: "LIVE",
        tab_title: "TreeView & DataGrid",
    },
    SectionSpec {
        id: "inputs",
        icon: "I",
        label: "Advanced Inputs",
        caption: "補完・タグ・色・範囲",
        badge: "LIVE",
        tab_title: "Advanced Inputs",
    },
    SectionSpec {
        id: "overlays",
        icon: "O",
        label: "Overlays & States",
        caption: "Toast・Drawer・Skeleton",
        badge: "LIVE",
        tab_title: "Overlays & States",
    },
    SectionSpec {
        id: "dnd",
        icon: "M",
        label: "DnD & Kanban",
        caption: "並替え・列間移動",
        badge: "LIVE",
        tab_title: "Drag & Drop / Kanban",
    },
    SectionSpec {
        id: "pro",
        icon: "P",
        label: "Pro & Data Viz",
        caption: "100k ログ・Diff・チャート",
        badge: "LIVE",
        tab_title: "Pro Tools & Charts",
    },
    SectionSpec {
        id: "about",
        icon: "i",
        label: "About & License",
        caption: "AboutSlint・診断情報",
        badge: "LIVE",
        tab_title: "About & Licensing",
    },
];

const SUGGEST_CANDIDATES: &[&str] = &[
    "Skia OpenGL Renderer",
    "Skia Vulkan (WGPU) Renderer",
    "FemtoVG OpenGL Renderer",
    "MinimalSoftwareWindow (Offscreen PNG)",
    "TreeView (Flattened ListView)",
    "DataGrid (10,000 rows virtualized)",
    "AutoSuggestBox (IME-safe)",
    "ColorPicker (HSV + WCAG 2.1)",
    "Command Palette (Ctrl+K)",
    "Wayland Fractional Scaling",
    "AT-SPI2 / AccessKit Bridge",
    "XDG Desktop Portal (rfd)",
];

const PRESET_SWATCHES: &[&str] = &[
    "#2563EB", "#0EA5E9", "#10B981", "#F59E0B", "#EF4444", "#8B5CF6", "#EC4899", "#111827",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiTheme {
    Light,
    Dark,
    System,
}

impl UiTheme {
    pub fn label(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Dark => "Dark",
            Self::System => "System",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            Self::Dark => Self::System,
            Self::System => Self::Light,
        }
    }
}

struct ControllerState {
    registry: CommandRegistry,
    tabs: TabManager,
    layout: ShellLayoutState,
    theme: UiTheme,
    scratch_tab_counter: usize,
    command_exec_count: i32,
    active_activity: usize,
    current_matches: Vec<String>,
    log_model: Rc<VecModel<SharedString>>,
    tab_model: Rc<VecModel<TabBarItem>>,
    breadcrumb_model: Rc<VecModel<SharedString>>,
    command_model: Rc<VecModel<CommandPaletteItem>>,

    // Phase 4-2b states & models
    tree_state: Rc<RefCell<TreeModelState>>,
    tree_model: Rc<LiveTreeModel>,
    tree_benchmark_mode: bool,
    grid_state: Rc<RefCell<DataGridState>>,
    grid_model: Rc<LiveDataGridModel>,
    filter_chip_model: Rc<VecModel<FilterChipItem>>,

    suggest_model: Rc<VecModel<SharedString>>,
    tag_model: Rc<VecModel<SharedString>>,
    hsv: HsvColor,
}

pub struct ShowcaseController {
    state: Rc<RefCell<ControllerState>>,
}

impl ShowcaseController {
    pub fn attach(ui: &ShowcaseWindow) -> Self {
        let mut registry = CommandRegistry::new();
        register_default_commands(&mut registry);

        let mut tabs = TabManager::new();
        let mut overview = TabItem::new("workspace", "Workspace Overview", "workspace");
        overview.pinned = true;
        overview.closable = false;
        tabs.open_new(overview);
        tabs.open_new(TabItem::new("data", "TreeView & DataGrid", "data"));
        tabs.open_new(TabItem::new("inputs", "Advanced Inputs", "inputs"));
        tabs.activate(0);

        let log_model = Rc::new(VecModel::from(vec![
            SharedString::from("[INFO] SlintRust UI Showcase Phase 4-2b initialized"),
            SharedString::from("[INFO] Loaded 10,000-row virtualized DataGrid + flattened TreeView"),
            SharedString::from("[INFO] Press Ctrl+K for Command Palette, ? for Shortcut Overlay"),
        ]));

        let tab_model = Rc::new(VecModel::default());
        let breadcrumb_model = Rc::new(VecModel::default());
        let command_model = Rc::new(VecModel::default());

        // Phase 4-2b models
        let tree_state = Rc::new(RefCell::new(TreeModelState::from_sample_project()));
        let tree_model = Rc::new(LiveTreeModel::new(tree_state.clone()));

        let grid_state = Rc::new(RefCell::new(DataGridState::from_generated(10_000)));
        let grid_model = Rc::new(LiveDataGridModel::new(grid_state.clone()));
        let filter_chip_model = Rc::new(VecModel::default());

        let suggest_model = Rc::new(VecModel::from(
            SUGGEST_CANDIDATES
                .iter()
                .map(|s| SharedString::from(*s))
                .collect::<Vec<_>>(),
        ));
        let tag_model = Rc::new(VecModel::from(vec![
            SharedString::from("Slint 1.19"),
            SharedString::from("Rust"),
            SharedString::from("Wayland"),
            SharedString::from("AccessKit"),
        ]));
        let tag_presets = ModelRc::new(VecModel::from(vec![
            SharedString::from("Skia"),
            SharedString::from("HiDPI"),
            SharedString::from("IME"),
            SharedString::from("Dark Mode"),
            SharedString::from("10k Virtual"),
        ]));

        let swatches: Vec<ColorSwatchItem> = PRESET_SWATCHES
            .iter()
            .filter_map(|hex| {
                let rgb = RgbColor::from_hex(hex)?;
                Some(ColorSwatchItem {
                    hex: SharedString::from(*hex),
                    color: Color::from_rgb_u8(rgb.r, rgb.g, rgb.b),
                })
            })
            .collect();

        // Populate static activity and navigation rail models
        let activity_items: Vec<ActivityNavItem> = SECTIONS
            .iter()
            .map(|s| ActivityNavItem {
                id: s.id.into(),
                icon: s.icon.into(),
                label: s.label.into(),
                badge: if s.badge == "LIVE" { "".into() } else { s.badge.into() },
            })
            .collect();
        ui.set_activity_items(ModelRc::new(VecModel::from(activity_items)));

        let nav_items: Vec<NavSectionItem> = SECTIONS
            .iter()
            .map(|s| NavSectionItem {
                id: s.id.into(),
                icon: s.icon.into(),
                label: s.label.into(),
                caption: s.caption.into(),
                badge: s.badge.into(),
            })
            .collect();
        ui.set_nav_items(ModelRc::new(VecModel::from(nav_items)));

        // Populate shortcut overlay model
        let mut shortcut_rows = Vec::new();
        for (category, entries) in registry.grouped_shortcuts() {
            for entry in entries {
                shortcut_rows.push(ShortcutRowItem {
                    category: category.clone().into(),
                    title: entry.title.into(),
                    shortcut: entry.shortcut.into(),
                });
            }
        }
        ui.set_shortcut_items(ModelRc::new(VecModel::from(shortcut_rows)));

        ui.set_log_entries(ModelRc::from(log_model.clone()));
        ui.set_tabs(ModelRc::from(tab_model.clone()));
        ui.set_breadcrumbs(ModelRc::from(breadcrumb_model.clone()));
        ui.set_command_results(ModelRc::from(command_model.clone()));

        ui.set_tree_rows(ModelRc::from(tree_model.clone()));
        ui.set_grid_rows(ModelRc::from(grid_model.clone()));
        ui.set_grid_filter_chips(ModelRc::from(filter_chip_model.clone()));
        ui.set_suggest_items(ModelRc::from(suggest_model.clone()));
        ui.set_selected_tags(ModelRc::from(tag_model.clone()));
        ui.set_tag_presets(tag_presets);
        ui.set_color_swatches(ModelRc::new(VecModel::from(swatches)));
        ui.set_hue_bar(rgb8_to_slint_image(&render_hue_bar_rgb8(180, 12), 180, 12));

        let initial_hsv = rgb_to_hsv(RgbColor::from_hex("#2563EB").unwrap());

        let state = Rc::new(RefCell::new(ControllerState {
            registry,
            tabs,
            layout: ShellLayoutState::default(),
            theme: UiTheme::Light,
            scratch_tab_counter: 1,
            command_exec_count: 0,
            active_activity: 0,
            current_matches: Vec::new(),
            log_model,
            tab_model,
            breadcrumb_model,
            command_model,
            tree_state,
            tree_model,
            tree_benchmark_mode: false,
            grid_state,
            grid_model,
            filter_chip_model,
            suggest_model,
            tag_model,
            hsv: initial_hsv,
        }));

        {
            let mut st = state.borrow_mut();
            sync_all(ui, &mut st);
            sync_tree(ui, &st);
            sync_grid(ui, &st);
            sync_color_picker(ui, st.hsv, true);
        }
        apply_theme(ui, UiTheme::Light);

        wire_callbacks(ui, &state);
        ui.invoke_focus_root();

        Self { state }
    }

    pub fn set_theme(&self, ui: &ShowcaseWindow, theme: UiTheme) {
        {
            let mut st = self.state.borrow_mut();
            st.theme = theme;
            push_log(&st.log_model, format!("[THEME] Switched to {}", theme.label()));
        }
        apply_theme(ui, theme);
    }

    pub fn open_section(&self, ui: &ShowcaseWindow, section_id: &str) {
        let mut st = self.state.borrow_mut();
        if let Some((idx, spec)) = SECTIONS.iter().enumerate().find(|(_, s)| s.id == section_id) {
            st.active_activity = idx;
            st.tabs
                .open_or_focus(TabItem::new(spec.id, spec.tab_title, spec.id));
            sync_all(ui, &mut st);
        }
    }

    pub fn apply_demo_grid_filter(&self, ui: &ShowcaseWindow) {
        let st = self.state.borrow();
        {
            let mut grid = st.grid_state.borrow_mut();
            grid.clear_filters();
            grid.toggle_status_filter("Open");
            grid.toggle_priority_filter("High");
            grid.toggle_sort(5); // latency ascending
            grid.toggle_row_selection(0, false, false);
            grid.toggle_row_selection(2, true, false);
        }
        sync_grid(ui, &st);
    }

    pub fn open_command_palette_with_query(&self, ui: &ShowcaseWindow, query: &str) {
        ui.set_shortcut_overlay_open(false);
        ui.set_command_palette_open(true);
        ui.set_command_query(query.into());
        ui.set_command_selected_index(0);
        refresh_command_results(&mut self.state.borrow_mut(), query);
        ui.invoke_focus_command_input();
    }

    pub fn open_shortcuts(&self, ui: &ShowcaseWindow) {
        ui.set_command_palette_open(false);
        ui.set_shortcut_overlay_open(true);
    }

    pub fn set_nav_collapsed(&self, ui: &ShowcaseWindow, collapsed: bool) {
        let mut st = self.state.borrow_mut();
        st.layout.nav_collapsed = collapsed;
        sync_layout(ui, &st.layout);
    }

    pub fn set_inspector_open(&self, ui: &ShowcaseWindow, open: bool) {
        let mut st = self.state.borrow_mut();
        st.layout.inspector_open = open;
        sync_layout(ui, &st.layout);
    }

    pub fn set_bottom_panel_open(&self, ui: &ShowcaseWindow, open: bool) {
        let mut st = self.state.borrow_mut();
        st.layout.bottom_panel_open = open;
        sync_layout(ui, &st.layout);
    }

    pub fn dismiss_overlays(&self, ui: &ShowcaseWindow) {
        ui.set_command_palette_open(false);
        ui.set_shortcut_overlay_open(false);
        ui.invoke_focus_root();
    }
}

fn rgb8_to_slint_image(rgb: &[u8], width: u32, height: u32) -> Image {
    let buffer = SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(rgb, width, height);
    Image::from_rgb8(buffer)
}

fn register_default_commands(registry: &mut CommandRegistry) {
    let entries = [
        CommandEntry::new(
            "palette.open",
            "コマンドパレットを開く",
            "ナビ",
            "Ctrl+K",
            ["command", "palette", "search", "コマンド", "検索"],
            "すべての操作をキーボードで検索・実行します",
        ),
        CommandEntry::new(
            "shortcuts.open",
            "ショートカット一覧を表示",
            "ヘルプ",
            "?",
            ["shortcut", "keymap", "help", "ショートカット"],
            "登録済みキーボードショートカットを一覧表示します",
        ),
        CommandEntry::new(
            "panel.sidebar",
            "左サイドバーの表示切替",
            "表示",
            "Ctrl+B",
            ["sidebar", "explorer", "nav", "サイドバー"],
            "左サイドバー（NavigationRail）を開閉します",
        ),
        CommandEntry::new(
            "panel.nav_collapse",
            "ナビゲーションの折りたたみ切替",
            "表示",
            "",
            ["collapse", "rail", "compact", "折りたたみ"],
            "サイドバーをアイコン専用ミニ幅と通常幅で切り替えます",
        ),
        CommandEntry::new(
            "panel.bottom",
            "ボトムログパネルの表示切替",
            "表示",
            "Ctrl+J",
            ["bottom", "output", "log", "ボトム", "ログ"],
            "下部のイベントログパネルを開閉します",
        ),
        CommandEntry::new(
            "panel.inspector",
            "右インスペクタの表示切替",
            "表示",
            "",
            ["inspector", "properties", "インスペクタ"],
            "右側のインスペクタペインを開閉します",
        ),
        CommandEntry::new(
            "tab.new",
            "新しい作業タブを開く",
            "タブ",
            "Ctrl+T",
            ["new", "tab", "新規", "タブ"],
            "新しいワークスペースタブを追加します",
        ),
        CommandEntry::new(
            "tab.close",
            "現在のタブを閉じる",
            "タブ",
            "Ctrl+W",
            ["close", "tab", "閉じる", "タブ"],
            "アクティブなタブを閉じます（ピン留め保護あり）",
        ),
        CommandEntry::new(
            "tab.pin",
            "現在のタブをピン留め／解除",
            "タブ",
            "",
            ["pin", "tab", "ピン留め"],
            "アクティブタブのピン留め状態を切り替えます",
        ),
        CommandEntry::new(
            "theme.light",
            "テーマを Light に切替",
            "外観",
            "",
            ["light", "theme", "テーマ", "ライト"],
            "明るいライト配色へ切り替えます",
        ),
        CommandEntry::new(
            "theme.dark",
            "テーマを Dark に切替",
            "外観",
            "",
            ["dark", "theme", "テーマ", "ダーク"],
            "暗めのダーク配色へ切り替えます",
        ),
        CommandEntry::new(
            "theme.system",
            "テーマを System（OS 追従）に切替",
            "外観",
            "",
            ["system", "auto", "theme", "テーマ", "自動"],
            "OS のダークモード設定へ自動追従します",
        ),
        CommandEntry::new(
            "goto.workspace",
            "Workspace Overview へ移動",
            "移動",
            "",
            ["workspace", "home", "ワークスペース"],
            "統合シェル概要を表示します",
        ),
        CommandEntry::new(
            "goto.data",
            "TreeView & 10k DataGrid へ移動",
            "移動",
            "",
            ["tree", "table", "datagrid", "データ", "表"],
            "仮想化 TreeView と 10,000 行 DataGrid を表示します",
        ),
        CommandEntry::new(
            "goto.inputs",
            "Advanced Inputs へ移動",
            "移動",
            "",
            ["inputs", "color", "tag", "slider", "入力", "色"],
            "AutoSuggest / TagInput / ColorPicker / RangeSlider を表示します",
        ),
        CommandEntry::new(
            "goto.overlays",
            "Overlays & States へ移動",
            "移動",
            "",
            ["overlay", "toast", "drawer", "skeleton", "通知"],
            "InfoBar / Toast / Drawer / Popover / Skeleton / EmptyState を表示します",
        ),
        CommandEntry::new(
            "goto.dnd",
            "DnD & Kanban へ移動",
            "移動",
            "",
            ["dnd", "drag", "kanban", "並替え", "カンバン"],
            "ドラッグ並替えリストと 3 列 Kanban Board を表示します",
        ),
        CommandEntry::new(
            "goto.pro",
            "Pro Tools & Charts へ移動",
            "移動",
            "",
            ["pro", "log", "diff", "chart", "ログ", "差分"],
            "100k ログ・Diff Viewer・チャート・PropertyGrid・Blur を表示します",
        ),
        CommandEntry::new(
            "goto.about",
            "About & Licensing へ移動",
            "移動",
            "",
            ["about", "slint", "license", "ライセンス"],
            "AboutSlint 帰属表示と診断情報を表示します",
        ),
        CommandEntry::new(
            "data.toggle_10k_tree",
            "TreeView 10,000 ノードベンチ切替",
            "データ",
            "",
            ["tree", "10k", "benchmark", "ツリー"],
            "サンプル階層と 10,000 ノード仮想化ツリーを切り替えます",
        ),
        CommandEntry::new(
            "data.clear_filters",
            "DataGrid フィルタをすべて解除",
            "データ",
            "",
            ["filter", "clear", "grid", "フィルタ"],
            "適用中のファセットフィルタと検索クエリをクリアします",
        ),
        CommandEntry::new(
            "logs.clear",
            "イベントログをクリア",
            "ツール",
            "",
            ["clear", "log", "クリア", "ログ"],
            "ボトムパネルのイベントログ履歴を消去します",
        ),
    ];

    for entry in entries {
        registry.register(entry);
    }
}

fn wire_callbacks(ui: &ShowcaseWindow, state: &Rc<RefCell<ControllerState>>) {
    // Activity bar & NavigationRail
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_activity_clicked(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let idx = idx as usize;
            let mut st = state.borrow_mut();
            if idx == st.active_activity {
                st.layout.sidebar_open = !st.layout.sidebar_open;
            } else if let Some(spec) = SECTIONS.get(idx) {
                st.active_activity = idx;
                st.layout.sidebar_open = true;
                st.tabs
                    .open_or_focus(TabItem::new(spec.id, spec.tab_title, spec.id));
                push_log(&st.log_model, format!("[NAV] Switched to {}", spec.label));
            }
            sync_all(&ui, &mut st);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_nav_item_selected(move |id| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            if let Some((idx, spec)) = SECTIONS.iter().enumerate().find(|(_, s)| s.id == id.as_str()) {
                st.active_activity = idx;
                st.tabs
                    .open_or_focus(TabItem::new(spec.id, spec.tab_title, spec.id));
                push_log(&st.log_model, format!("[NAV] Opened {}", spec.tab_title));
                sync_all(&ui, &mut st);
            }
        });
    }

    // Panel toggles & resizers
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_toggle_sidebar(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            st.layout.sidebar_open = !st.layout.sidebar_open;
            sync_layout(&ui, &st.layout);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_toggle_nav_collapse(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            st.layout.nav_collapsed = !st.layout.nav_collapsed;
            sync_layout(&ui, &st.layout);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_toggle_inspector(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            st.layout.inspector_open = !st.layout.inspector_open;
            sync_layout(&ui, &st.layout);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_toggle_bottom_panel(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            st.layout.bottom_panel_open = !st.layout.bottom_panel_open;
            sync_layout(&ui, &st.layout);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_resize_sidebar(move |delta| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            st.layout.resize_sidebar(delta);
            sync_layout(&ui, &st.layout);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_resize_inspector(move |delta| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            st.layout.resize_inspector(delta);
            sync_layout(&ui, &st.layout);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_resize_bottom_panel(move |delta| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            st.layout.resize_bottom_panel(delta);
            sync_layout(&ui, &st.layout);
        });
    }

    // Tabs & Breadcrumbs
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_tab_selected(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            if st.tabs.activate(idx as usize) {
                sync_all(&ui, &mut st);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_tab_closed(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            if st.tabs.close(idx as usize) {
                sync_all(&ui, &mut st);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_tab_pin_toggled(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            if st.tabs.toggle_pin(idx as usize).is_some() {
                sync_all(&ui, &mut st);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_new_tab_requested(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            let n = st.scratch_tab_counter;
            st.scratch_tab_counter += 1;
            let mut tab = TabItem::new(format!("scratch-{n}"), format!("Scratch #{n}"), "workspace");
            tab.dirty = true;
            st.tabs.open_new(tab);
            push_log(&st.log_model, format!("[TAB] Opened Scratch #{n}"));
            sync_all(&ui, &mut st);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_close_active_tab(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            let active = st.tabs.active_index();
            if st.tabs.close(active) {
                sync_all(&ui, &mut st);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_breadcrumb_clicked(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            if idx == 0 {
                let mut st = state.borrow_mut();
                st.active_activity = 0;
                st.tabs
                    .open_or_focus(TabItem::new("workspace", "Workspace Overview", "workspace"));
                sync_all(&ui, &mut st);
            }
        });
    }

    // Command Palette & Shortcut Overlay
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_open_command_palette(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            ui.set_shortcut_overlay_open(false);
            ui.set_command_palette_open(true);
            ui.set_command_query("".into());
            ui.set_command_selected_index(0);
            refresh_command_results(&mut state.borrow_mut(), "");
            ui.invoke_focus_command_input();
        });
    }
    {
        let state = state.clone();
        ui.on_command_query_changed(move |query| {
            refresh_command_results(&mut state.borrow_mut(), query.as_str());
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_execute_command_at(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let cmd_id = state.borrow().current_matches.get(idx as usize).cloned();
            ui.set_command_palette_open(false);
            if let Some(id) = cmd_id {
                execute_command(&ui, &state, &id);
            }
            ui.invoke_focus_root();
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_open_shortcuts(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            ui.set_command_palette_open(false);
            ui.set_shortcut_overlay_open(true);
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_dismiss_overlays(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            ui.set_command_palette_open(false);
            ui.set_shortcut_overlay_open(false);
            ui.invoke_focus_root();
        });
    }

    // Theme & Logs
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_set_theme(move |name| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let theme = match name.as_str() {
                "dark" => UiTheme::Dark,
                "system" => UiTheme::System,
                _ => UiTheme::Light,
            };
            {
                let mut st = state.borrow_mut();
                st.theme = theme;
                push_log(&st.log_model, format!("[THEME] Switched to {}", theme.label()));
            }
            apply_theme(&ui, theme);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_cycle_theme(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let next = {
                let mut st = state.borrow_mut();
                st.theme = st.theme.next();
                push_log(&st.log_model, format!("[THEME] Cycled to {}", st.theme.label()));
                st.theme
            };
            apply_theme(&ui, next);
        });
    }
    {
        let state = state.clone();
        ui.on_clear_logs(move || {
            state
                .borrow()
                .log_model
                .set_vec(vec![SharedString::from("[INFO] Event log cleared")]);
        });
    }

    // --- Phase 4-2b: TreeView callbacks ---
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_tree_filter_changed(move |q| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = state.borrow();
            st.tree_state.borrow_mut().set_filter(q.as_str());
            sync_tree(&ui, &st);
        });
    }
    {
        let state = state.clone();
        ui.on_tree_row_clicked(move |id| {
            let st = state.borrow();
            let (old_idx, new_idx) = {
                let mut tree = st.tree_state.borrow_mut();
                let old_id = tree.selected_id();
                let old_idx = old_id.and_then(|oid| {
                    tree.visible_rows().iter().position(|r| r.id == oid)
                });
                tree.select(id as u32);
                let new_idx = tree
                    .visible_rows()
                    .iter()
                    .position(|r| r.id == id as u32);
                (old_idx, new_idx)
            };
            // Update affected rows in-place so ListView does not destroy/recreate TouchArea
            // between click 1 and click 2 of a double-click.
            if let Some(i) = old_idx {
                st.tree_model.notify_row_changed(i);
            }
            if let Some(i) = new_idx
                && Some(i) != old_idx
            {
                st.tree_model.notify_row_changed(i);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_tree_toggle_expand(move |id| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = state.borrow();
            st.tree_state.borrow_mut().toggle_expand(id as u32);
            sync_tree(&ui, &st);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_tree_expand_all(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = state.borrow();
            st.tree_state.borrow_mut().expand_all();
            push_log(
                &st.log_model,
                format!(
                    "[TREE] Expanded all ({} visible)",
                    st.tree_state.borrow().visible_rows().len()
                ),
            );
            sync_tree(&ui, &st);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_tree_collapse_all(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = state.borrow();
            st.tree_state.borrow_mut().collapse_all();
            sync_tree(&ui, &st);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_tree_toggle_benchmark_mode(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            st.tree_benchmark_mode = !st.tree_benchmark_mode;
            let next_tree = if st.tree_benchmark_mode {
                TreeModelState::from_large_benchmark(10_000)
            } else {
                TreeModelState::from_sample_project()
            };
            *st.tree_state.borrow_mut() = next_tree;
            push_log(
                &st.log_model,
                format!(
                    "[TREE] Loaded {} ({} nodes)",
                    if st.tree_benchmark_mode { "10k benchmark" } else { "sample project" },
                    st.tree_state.borrow().total_node_count()
                ),
            );
            sync_tree(&ui, &st);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_tree_key_next(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = state.borrow();
            st.tree_state.borrow_mut().select_next();
            sync_tree(&ui, &st);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_tree_key_prev(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = state.borrow();
            st.tree_state.borrow_mut().select_prev();
            sync_tree(&ui, &st);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_tree_key_expand_or_descend(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = state.borrow();
            st.tree_state.borrow_mut().expand_or_descend();
            sync_tree(&ui, &st);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_tree_key_collapse_or_ascend(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = state.borrow();
            st.tree_state.borrow_mut().collapse_or_ascend();
            sync_tree(&ui, &st);
        });
    }

    // --- Phase 4-2b: DataGrid + FacetFilterBar callbacks ---
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_grid_query_changed(move |q| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = state.borrow();
            st.grid_state.borrow_mut().set_query(q.as_str());
            sync_grid(&ui, &st);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_grid_toggle_status(move |s| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = state.borrow();
            st.grid_state.borrow_mut().toggle_status_filter(s.as_str());
            sync_grid(&ui, &st);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_grid_toggle_priority(move |p| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = state.borrow();
            st.grid_state.borrow_mut().toggle_priority_filter(p.as_str());
            sync_grid(&ui, &st);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_grid_remove_chip(move |key| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = state.borrow();
            st.grid_state.borrow_mut().remove_filter_by_key(key.as_str());
            if key.as_str() == "query" {
                ui.set_grid_query("".into());
            }
            sync_grid(&ui, &st);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_grid_clear_filters(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = state.borrow();
            st.grid_state.borrow_mut().clear_filters();
            ui.set_grid_query("".into());
            sync_grid(&ui, &st);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_grid_sort_clicked(move |col| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = state.borrow();
            st.grid_state.borrow_mut().toggle_sort(col as usize);
            sync_grid(&ui, &st);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_grid_column_resized(move |col, delta| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = state.borrow();
            st.grid_state.borrow_mut().resize_column(col as usize, delta);
            sync_grid(&ui, &st);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_grid_row_selected(move |row, shift, ctrl| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = state.borrow();
            let (changed_rows, selected_count) = {
                let mut grid = st.grid_state.borrow_mut();
                let n = grid.visible_len();
                let before: Vec<bool> = (0..n)
                    .map(|i| grid.get_visible(i).is_some_and(|r| grid.is_selected(r.id)))
                    .collect();
                grid.toggle_row_selection(row as usize, shift, ctrl);
                let changed: Vec<usize> = (0..n)
                    .filter(|&i| {
                        let now = grid.get_visible(i).is_some_and(|r| grid.is_selected(r.id));
                        now != before[i]
                    })
                    .collect();
                (changed, grid.selected_count())
            };
            ui.set_grid_selected_count(selected_count as i32);
            // Notify only changed rows in-place so ListView keeps row TouchArea alive
            // across double-click (otherwise click 1 reset() destroys TouchArea before click 2).
            for r in changed_rows {
                st.grid_model.notify_row_changed(r);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_grid_toggle_select_all(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = state.borrow();
            {
                let mut grid = st.grid_state.borrow_mut();
                if grid.selected_count() > 0 {
                    grid.clear_selection();
                } else {
                    grid.select_all_visible();
                }
            }
            sync_grid(&ui, &st);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_grid_commit_inline_edit(move |id, text| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = state.borrow();
            if st
                .grid_state
                .borrow_mut()
                .update_record_name(id as u32, text.to_string())
            {
                push_log(&st.log_model, format!("[GRID] Inline edited row #{id} -> {text}"));
                sync_grid(&ui, &st);
            }
        });
    }

    // --- Phase 4-2b: InputsView callbacks ---
    {
        let state = state.clone();
        ui.on_suggest_edited(move |q| {
            let q_lc = q.to_lowercase();
            let filtered: Vec<SharedString> = SUGGEST_CANDIDATES
                .iter()
                .filter(|c| q_lc.is_empty() || c.to_lowercase().contains(&q_lc))
                .map(|c| SharedString::from(*c))
                .collect();
            state.borrow().suggest_model.set_vec(filtered);
        });
    }
    {
        let state = state.clone();
        ui.on_suggest_selected(move |val| {
            push_log(&state.borrow().log_model, format!("[INPUT] AutoSuggest selected: {val}"));
        });
    }
    {
        let state = state.clone();
        ui.on_tag_added(move |tag| {
            let trimmed = tag.trim();
            if trimmed.is_empty() {
                return;
            }
            let st = state.borrow();
            let exists = (0..st.tag_model.row_count()).any(|i| {
                st.tag_model
                    .row_data(i)
                    .is_some_and(|t| t.as_str().eq_ignore_ascii_case(trimmed))
            });
            if !exists {
                st.tag_model.push(SharedString::from(trimmed));
                push_log(&st.log_model, format!("[TAG] Added `{trimmed}`"));
            }
        });
    }
    {
        let state = state.clone();
        ui.on_tag_removed(move |idx| {
            let st = state.borrow();
            let idx = idx as usize;
            if idx < st.tag_model.row_count() {
                let removed = st.tag_model.remove(idx);
                push_log(&st.log_model, format!("[TAG] Removed `{removed}`"));
            }
        });
    }
    {
        let state = state.clone();
        ui.on_density_changed(move |idx| {
            let label = match idx {
                0 => "Compact",
                2 => "Comfortable",
                _ => "Default",
            };
            push_log(&state.borrow().log_model, format!("[INPUT] Density -> {label}"));
        });
    }
    {
        let state = state.clone();
        ui.on_latency_range_changed(move |lo, hi| {
            push_log(
                &state.borrow().log_model,
                format!("[RANGE] Latency filter: {}ms..{}ms", lo.round() as i32, hi.round() as i32),
            );
        });
    }
    {
        let state = state.clone();
        ui.on_project_title_committed(move |val| {
            push_log(&state.borrow().log_model, format!("[INLINE] Title committed: {val}"));
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_color_sv_picked(move |s, v| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            st.hsv.s = s.clamp(0.0, 1.0);
            st.hsv.v = v.clamp(0.0, 1.0);
            sync_color_picker(&ui, st.hsv, false);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_color_hue_picked(move |ratio| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            st.hsv.h = (ratio.clamp(0.0, 1.0)) * 359.0;
            sync_color_picker(&ui, st.hsv, true);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_color_hex_submitted(move |hex| {
            let Some(ui) = ui_weak.upgrade() else { return };
            if let Some(rgb) = RgbColor::from_hex(hex.as_str()) {
                let mut st = state.borrow_mut();
                st.hsv = rgb_to_hsv(rgb);
                sync_color_picker(&ui, st.hsv, true);
                push_log(&st.log_model, format!("[COLOR] Set hex {}", rgb.to_hex()));
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_color_swatch_selected(move |hex| {
            let Some(ui) = ui_weak.upgrade() else { return };
            if let Some(rgb) = RgbColor::from_hex(hex.as_str()) {
                let mut st = state.borrow_mut();
                st.hsv = rgb_to_hsv(rgb);
                sync_color_picker(&ui, st.hsv, true);
                push_log(&st.log_model, format!("[COLOR] Swatch {}", rgb.to_hex()));
            }
        });
    }
}

fn execute_command(ui: &ShowcaseWindow, state: &Rc<RefCell<ControllerState>>, id: &str) {
    let mut theme_to_apply: Option<UiTheme> = None;
    let mut open_shortcuts = false;

    {
        let mut st = state.borrow_mut();
        st.registry.record_used(id);
        st.command_exec_count += 1;
        push_log(&st.log_model, format!("[CMD] Executed `{id}`"));

        match id {
            "shortcuts.open" => open_shortcuts = true,
            "panel.sidebar" => st.layout.sidebar_open = !st.layout.sidebar_open,
            "panel.nav_collapse" => st.layout.nav_collapsed = !st.layout.nav_collapsed,
            "panel.bottom" => st.layout.bottom_panel_open = !st.layout.bottom_panel_open,
            "panel.inspector" => st.layout.inspector_open = !st.layout.inspector_open,
            "tab.new" => {
                let n = st.scratch_tab_counter;
                st.scratch_tab_counter += 1;
                let mut tab =
                    TabItem::new(format!("scratch-{n}"), format!("Scratch #{n}"), "workspace");
                tab.dirty = true;
                st.tabs.open_new(tab);
            }
            "tab.close" => {
                let active = st.tabs.active_index();
                st.tabs.close(active);
            }
            "tab.pin" => {
                let active = st.tabs.active_index();
                st.tabs.toggle_pin(active);
            }
            "theme.light" => {
                st.theme = UiTheme::Light;
                theme_to_apply = Some(UiTheme::Light);
            }
            "theme.dark" => {
                st.theme = UiTheme::Dark;
                theme_to_apply = Some(UiTheme::Dark);
            }
            "theme.system" => {
                st.theme = UiTheme::System;
                theme_to_apply = Some(UiTheme::System);
            }
            "goto.workspace" => {
                st.active_activity = 0;
                st.tabs
                    .open_or_focus(TabItem::new("workspace", "Workspace Overview", "workspace"));
            }
            "goto.data" => {
                st.active_activity = 1;
                st.tabs
                    .open_or_focus(TabItem::new("data", "TreeView & DataGrid", "data"));
            }
            "goto.inputs" => {
                st.active_activity = 2;
                st.tabs
                    .open_or_focus(TabItem::new("inputs", "Advanced Inputs", "inputs"));
            }
            "goto.overlays" => {
                st.active_activity = 3;
                st.tabs
                    .open_or_focus(TabItem::new("overlays", "Overlays & States", "overlays"));
            }
            "goto.dnd" => {
                st.active_activity = 4;
                st.tabs
                    .open_or_focus(TabItem::new("dnd", "Drag & Drop / Kanban", "dnd"));
            }
            "goto.pro" => {
                st.active_activity = 5;
                st.tabs
                    .open_or_focus(TabItem::new("pro", "Pro Tools & Charts", "pro"));
            }
            "goto.about" => {
                st.active_activity = 6;
                st.tabs
                    .open_or_focus(TabItem::new("about", "About & Licensing", "about"));
            }
            "data.toggle_10k_tree" => {
                st.tree_benchmark_mode = !st.tree_benchmark_mode;
                *st.tree_state.borrow_mut() = if st.tree_benchmark_mode {
                    TreeModelState::from_large_benchmark(10_000)
                } else {
                    TreeModelState::from_sample_project()
                };
                sync_tree(ui, &st);
            }
            "data.clear_filters" => {
                st.grid_state.borrow_mut().clear_filters();
                ui.set_grid_query("".into());
                sync_grid(ui, &st);
            }
            "logs.clear" => {
                st.log_model
                    .set_vec(vec![SharedString::from("[INFO] Event log cleared")]);
            }
            _ => {}
        }

        ui.set_command_exec_count(st.command_exec_count);
        ui.set_status_text(SharedString::from(format!("Last command: {id}")));
        sync_all(ui, &mut st);
    }

    if let Some(theme) = theme_to_apply {
        apply_theme(ui, theme);
    }
    if open_shortcuts {
        ui.set_shortcut_overlay_open(true);
    }
}

fn sync_tree(ui: &ShowcaseWindow, st: &ControllerState) {
    let (visible, total) = {
        let tree = st.tree_state.borrow();
        (tree.visible_rows().len(), tree.total_node_count())
    };
    ui.set_tree_benchmark_mode(st.tree_benchmark_mode);
    ui.set_tree_count_label(SharedString::from(format!("{visible}/{total}")));
    st.tree_model.notify_reset();
}

fn sync_grid(ui: &ShowcaseWindow, st: &ControllerState) {
    let (
        visible,
        total,
        us,
        selected,
        sort_col,
        sort_dir,
        widths,
        active_status,
        active_priority,
        chips,
    ) = {
        let grid = st.grid_state.borrow();
        let chips: Vec<FilterChipItem> = grid
            .active_filter_chips()
            .into_iter()
            .map(|(k, l)| FilterChipItem {
                key: k.into(),
                label: l.into(),
            })
            .collect();
        (
            grid.visible_len(),
            grid.total_len(),
            grid.last_query_duration_us(),
            grid.selected_count(),
            grid.sort_column().map(|c| c as i32).unwrap_or(-1),
            match grid.sort_direction() {
                SortDirection::None => 0,
                SortDirection::Ascending => 1,
                SortDirection::Descending => 2,
            },
            grid.column_widths(),
            grid.filter().status.clone().unwrap_or_default(),
            grid.filter().priority.clone().unwrap_or_default(),
            chips,
        )
    };

    st.filter_chip_model.set_vec(chips);
    ui.set_grid_active_status(active_status.into());
    ui.set_grid_active_priority(active_priority.into());
    ui.set_grid_summary_text(SharedString::from(format!(
        "{visible} / {total} 件 ({:.2} ms)",
        us as f64 / 1000.0
    )));
    ui.set_grid_selected_count(selected as i32);
    ui.set_grid_sort_column(sort_col);
    ui.set_grid_sort_direction(sort_dir);
    ui.set_col0_width(widths[0]);
    ui.set_col1_width(widths[1]);
    ui.set_col2_width(widths[2]);
    ui.set_col3_width(widths[3]);
    ui.set_col4_width(widths[4]);
    ui.set_col5_width(widths[5]);

    st.grid_model.notify_reset();
}

fn sync_color_picker(ui: &ShowcaseWindow, hsv: HsvColor, rebuild_sv_plane: bool) {
    let rgb = hsv_to_rgb(hsv);
    let cw = contrast_ratio(rgb, RgbColor::WHITE);
    let cb = contrast_ratio(rgb, RgbColor::BLACK);

    if rebuild_sv_plane {
        let plane = render_sv_plane_rgb8(hsv.h, 64, 64);
        ui.set_sv_plane(rgb8_to_slint_image(&plane, 64, 64));
    }

    ui.set_picked_color(Color::from_rgb_u8(rgb.r, rgb.g, rgb.b));
    ui.set_picked_hex(rgb.to_hex().into());
    ui.set_picked_rgb_text(SharedString::from(format!("RGB({}, {}, {})", rgb.r, rgb.g, rgb.b)));
    ui.set_contrast_white_text(SharedString::from(format!(
        "vs 白: {:.2} ({})",
        cw,
        wcag_grade(cw)
    )));
    ui.set_contrast_black_text(SharedString::from(format!(
        "vs 黒: {:.2} ({})",
        cb,
        wcag_grade(cb)
    )));
    ui.set_hue_ratio((hsv.h / 359.0).clamp(0.0, 1.0));
    ui.set_sat_ratio(hsv.s.clamp(0.0, 1.0));
    ui.set_val_ratio(hsv.v.clamp(0.0, 1.0));
}

fn refresh_command_results(st: &mut ControllerState, query: &str) {
    let matches = st.registry.search(query);
    st.current_matches = matches.iter().map(|m| m.id.clone()).collect();
    let rows: Vec<CommandPaletteItem> = matches
        .into_iter()
        .map(|m| CommandPaletteItem {
            id: m.id.into(),
            title: m.title.into(),
            category: m.category.into(),
            shortcut: m.shortcut.into(),
            description: m.description.into(),
        })
        .collect();
    st.command_model.set_vec(rows);
}

fn sync_all(ui: &ShowcaseWindow, st: &mut ControllerState) {
    sync_layout(ui, &st.layout);
    ui.set_active_activity_index(st.active_activity as i32);

    let tab_rows: Vec<TabBarItem> = st
        .tabs
        .tabs()
        .iter()
        .map(|t| TabBarItem {
            id: t.id.clone().into(),
            title: t.title.clone().into(),
            closable: t.closable,
            pinned: t.pinned,
            dirty: t.dirty,
        })
        .collect();
    st.tab_model.set_vec(tab_rows);
    ui.set_active_tab_index(st.tabs.active_index() as i32);

    if let Some(active) = st.tabs.active_tab() {
        ui.set_active_tab_title(active.title.clone().into());
        ui.set_active_tab_category(active.category.clone().into());
        ui.set_active_section_id(active.category.clone().into());

        let section_label = SECTIONS
            .iter()
            .find(|s| s.id == active.category)
            .map(|s| s.label)
            .unwrap_or("Workspace");
        st.breadcrumb_model.set_vec(vec![
            SharedString::from("SlintRust"),
            SharedString::from(section_label),
            SharedString::from(active.title.clone()),
        ]);
    }

    refresh_command_results(st, "");
}

fn sync_layout(ui: &ShowcaseWindow, layout: &ShellLayoutState) {
    ui.set_sidebar_open(layout.sidebar_open);
    ui.set_sidebar_width(layout.sidebar_width);
    ui.set_nav_collapsed(layout.nav_collapsed);
    ui.set_inspector_open(layout.inspector_open);
    ui.set_inspector_width(layout.inspector_width);
    ui.set_bottom_panel_open(layout.bottom_panel_open);
    ui.set_bottom_panel_height(layout.bottom_panel_height);
}

fn apply_theme(ui: &ShowcaseWindow, theme: UiTheme) {
    match theme {
        UiTheme::Light => ui.invoke_apply_color_scheme("light".into()),
        UiTheme::Dark => ui.invoke_apply_color_scheme("dark".into()),
        UiTheme::System => ui.invoke_apply_color_scheme("system".into()),
    }
    ui.set_theme_label(theme.label().into());
}

fn push_log(model: &Rc<VecModel<SharedString>>, line: String) {
    model.push(SharedString::from(line));
    while model.row_count() > 200 {
        model.remove(0);
    }
}
