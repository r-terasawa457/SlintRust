---
title: "拡張 UI コンポーネント搭載マトリクスと Slint 1.19 ギャップ分析（カテゴリ A）"
status: researched
last_updated: "2026-11-30"
slint_version: "1.19.1"
platforms: ["windows-11", "linux-kubuntu-26"]
tags: ["ui-ux", "components", "comparison", "gap-analysis", "performance", "accessibility"]
---

# 拡張 UI コンポーネント搭載マトリクスと Slint 1.19 ギャップ分析（カテゴリ A）

本ドキュメントは、実用的なデスクトップアプリケーション（Windows 11 / Linux Kubuntu 26 LTS）開発に向けて、**他の主要 UI ツールキット（Desktop 6 系統・Web 5 系統）には標準搭載されているが、Slint `1.19.1` では未搭載または機能限定的なコンポーネント・UI 機能（カテゴリ A）** を一次情報および Slint `1.19.1` 実コードベースで体系化した調査記録である。

---

## 1. 目的と評価凡例

現代的モダンアプリ（VS Code / Linear / Notion / Figma 等）を中心に据えつつ、クラシックな業務・プロフェッショナルデスクトップ系まで網羅し、**Desktop と Web の文脈を明確に分離**したうえで、Slint + Rust での実装方針・パフォーマンス・使いやすい UI の 2 大軸を評価する。

### 凡例

| 軸 | 記号 / ラベル | 意味 |
| :--- | :--- | :--- |
| **領域区分** | `Desktop 主流` / `Web 主流` / `Desktop・Web 共通` | どの文脈で標準化・多用されているか |
| **搭載状況** | `◎` | ツールキット本体の標準ライブラリにそのまま搭載 |
| | `○` | 公式拡張パッケージまたはエコシステム標準（準公式）で提供 |
| | `△` | 基本要素・限定的機能のみ（実用には大幅な拡張が必要） |
| | `—` | 未搭載（自前実装またはサードパーティ必須） |
| **使用頻度** | `S`（ほぼ必須） / `A`（高頻度） / `B`（中頻度） / `C`（用途特化） | 実用デスクトップアプリ全体での採用頻度目安 |
| **実装難易度** | `低`（純 `.slint` 中心） / `中`（Rust Model・状態連携要） / `高`（描画・IME・OS 連携・外部クレート要） | Slint `1.19.1` + Rust で実用レベルに組み上げる難易度 |

### 比較対象ツール（Desktop 6 系統 / Web 5 系統）

- **Desktop 6 系統**:
  1. **WinUI 3**（Windows 11 / Fluent Design 原典）
  2. **Qt 6**（Qt Widgets + Qt Quick Controls — クラシック〜モダンデスクトップの最大公約数）
  3. **GTK4 + Libadwaita**（Linux GNOME モダンデスクトップ基準）
  4. **KDE Kirigami 6**（Kubuntu 26 LTS / KDE Plasma 6 基準、Qt Quick + KFrameworks 併用含む）
  5. **Avalonia / Flutter**（クロスプラットフォーム成熟枠：Avalonia UI / Flutter Desktop）
  6. **Rust GUI 他**（`egui` / `iced` / `GPUI` + `gpui-component`）
- **Web 5 系統**:
  1. **HTML / CSS 標準**（`<dialog>`, Popover API, CSS Anchor Positioning, `<details>`, `<datalist>`, Container Queries 等）
  2. **MUI / Fluent Web**（Material UI Core + MUI X / Fluent UI React v9）
  3. **Ant Design**（業務・管理画面系高密度 UI の代表）
  4. **Radix / shadcn**（Headless プリミティブ + コピー所有型モダン Web 標準）
  5. **Web デファクト**（TanStack Table, cmdk, Sonner, dnd-kit, Floating UI, Monaco/CodeMirror 6 等）

---

## 2. ベースライン：Slint `1.19.1` 標準搭載一覧と一次コード確認結果

`Cargo.lock` の `slint 1.19.1` および `i-slint-compiler-1.19.1` / `i-slint-core-1.19.1` / `i-slint-backend-winit-1.19.1` の一次ソースコードを確認した結果を以下に示す。

### 2.1 `std-widgets.slint` 標準エクスポート（`i-slint-compiler-1.19.1/widgets/fluent/std-widgets.slint` 確認済）

- **標準ウィジェット（21 種）**:
  `Button`, `CheckBox`, `ComboBox`, `DatePickerPopup`（+ `Date`）, `GroupBox`, `LineEdit`, `ListView`, `ProgressIndicator`, `RadioGroup`, `ScrollView`, `Slider`, `SpinBox`, `Spinner`, `StandardButton`, `StandardListView`, `StandardTableView`, `Switch`, `TabWidget`, `TextEdit`, `TimePickerPopup`（+ `Time`）, `AboutSlint`
- **スタイル付きレイアウト（3 種）**: `VerticalBox`, `HorizontalBox`, `GridBox`
- **グローバル（2 種）**: `Palette`, `StyleMetrics`

### 2.2 組み込み要素・基盤機能（`i-slint-compiler-1.19.1/builtin_elements.rs` 確認済）と実コード上の制約

| 組み込み要素・機能 | 導入・確認状況 | Slint `1.19.1` での実力と一次コード上の制約 |
| :--- | :--- | :--- |
| **`FlexboxLayout`** | Slint 1.18+（Taffy ベース） | CSS Flexbox 相当の折り返し（`flex-wrap`）・`spacing-horizontal`/`spacing-vertical` に対応。**折り返しレイアウト自体は標準搭載済み**だが、仮想化はないため大量要素は `ListView` による仮想行グリッドが必要。 |
| **`DragArea` / `DropArea` + `DataTransfer`** | Slint 1.17+ | 単一ウィンドウ内の宣言的 D&D 基盤あり（`allow-copy`/`allow-move`/`allow-link`, `can-drop`, `dropped`, `has-drag`）。`i-slint-core-1.19.1/data_transfer/mod.rs` には `plain_text`/`image`/`file_paths` が定義されているが、**`i-slint-backend-winit-1.19.1` では `WindowEvent::DroppedFile` / `HoveredFile` が未配線**であり、OS 外部ファイルドロップは `1.19.1` 標準 `DropArea` 単体では未対応（未検証・将来版または独自フック検討）。 |
| **`KeyBinding`** | `builtin_elements.rs` L1490 | `FocusScope` 内で論理キーによるショートカット宣言が可能。`MenuItem.shortcut`（`MenuBar` 内のみ）もある。実行時カスタムバインド・競合検知・Command Palette 連携は自前実装が必要。 |
| **`WindowMoveArea` + `Window.no-frame` + `resize-border-width`** | `builtin_elements.rs` L2289–2382 / `i-slint-backend-winit-1.19.1/drag_resize_window.rs` | カスタム CSD タイトルバー移動（`drag_window`）と枠なしウィンドウ端リサイズ（`drag_resize_window`）の基盤を搭載。ただしタイトルバーボタン・最大化トグル・Win11 Snap Layouts・Wayland CSD 挙動は自前構築と実機確認が必要。 |
| **`BackdropBlur` / `backdrop-blur`** | Slint 1.19+ | Skia / FemtoVG レンダラですりガラス半透明描画に対応（**Software レンダラ非対応**）。 |
| **`Tooltip` / `TooltipArea`** | `builtin_elements.rs` L3584–3689 | `styled-text` またはカスタム内容のホバーツールチップを組み込みで提供。 |
| **`PopupWindow`** | `builtin_elements.rs` L3516–3580 | `close-policy`（`no-auto-close` 等）と `is-open` を持つが、**アンカー追従＋画面端自動フリップは未搭載**（ソース内で `anchor_x`/`anchor-y` がコメントアウト状態）、かつポップアップ外から内部要素プロパティへアクセス不可（GitHub Issue #4438）。Wayland ではフォーカス喪失による即時クローズ挙動に注意。 |
| **`StyledText` + `@markdown(...)`** | Slint 1.16+（1.19 で選択・コピー拡張） | 斜体・打消し線・インラインコード・リンク・箇条書き/番号リスト・`<u>`・`<font color>` に対応。**未対応（一次コード明記）**: 見出し、画像、表、引用、上付き/下付き、水平線、脚注、数式、その他 HTML タグ。 |
| **`StandardTableView`** | `std-widgets.slint` | 基本表示・単列ソート・ヘッダリサイズのみ。インライン編集・セル内ウィジェット・固定列・フィルタ・複数選択は未搭載。加えて Phase 2 実測済み（`docs/03-ui-ux/kubuntu-wayland-ui-verification.md`）のとおり Fluent スタイルで `padding-right: 6px` 由来の右端ズレがあり、`ListView` ベース独自 `DataTable` 推奨。 |
| **`TabWidget`** | `std-widgets.slint` | 静的タブ切替のみ。閉じるボタン、動的追加（`+`）、タブ並替え、ピン留め、オーバーフロー管理は未搭載。 |
| **その他 1.19 特徴** | Slint 1.19 | `edition: "1.19"`（`if`/`for` 要素の固有サイズ計算改善）、アニメーション画像（GIF/PNG/WebP）、OS Reduced Motion 自動追従、`SystemTrayIcon`、`ContextMenuArea`、`MenuBar`/`Menu`、`SwipeGestureHandler`、`ScaleRotateGestureHandler`。 |
| **完全未搭載（主要）** | 一次確認済 | `TreeView`（Issue #505 / #8593 等）、`SplitView`/`Docking`、`AutoSuggestBox`、`ColorPicker`、`RangeSlider`、`Toast`/`Snackbar`、`InfoBar`/`Banner`、`Drawer`/`Sheet`、`Accordion`/`Expander`、`BreadcrumbBar`、チャート、動画/音声再生、WebView 埋め込み。 |

---

## 3. カテゴリ A 全 6 領域の徹底比較

### A-1. ナビゲーション・ウィンドウシェル

#### Desktop 6 系統 搭載マトリクス

| コンポーネント | 区分 | WinUI 3 | Qt 6 (Widgets / Quick) | GTK4 + Libadwaita | KDE Kirigami 6 | Avalonia / Flutter | Rust GUI 他 |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **折りたたみ NavigationView / サイドレール** | 共通 | ◎ `NavigationView` | ○ `QToolBar` / `Drawer`+`StackView` | ◎ `AdwNavigationSplitView` / `AdwOverlaySplitView` | ◎ `GlobalDrawer` / `PageRow` | ◎ `SplitView` / `NavigationRail` | △ 自前 (`gpui-component` あり) |
| **BreadcrumbBar（パンくず）** | 共通 | ◎ `BreadcrumbBar` | —（自前） | △ `GtkBox` 組合せ | ○ `Kirigami.NavigationTabBar` 等代替 | — / — | — |
| **動的 TabView（閉じる・追加・並替え）** | 共通 | ◎ `TabView` | ◎ `QTabWidget`（closable/movable） | ◎ `AdwTabView` + `AdwTabBar` + `AdwTabOverview` | △ `TabBar`（基本） | ○ `TabControl` / `Dock.Avalonia` | ○ `egui_dock` / `gpui-component` |
| **カスタム CSD TitleBar 統合** | Desktop 主流 | ◎ `TitleBar` + `ExtendsContentIntoTitleBar` | △ OS 依存（`FramelessWindowHint`） | ◎ `AdwHeaderBar` / `GtkHeaderBar` | ◎ `ApplicationHeader` / Breeze CSD | ◎ `ExtendClientAreaToDecorationsHint` / ○ | ○ `gpui` / △ `egui`・`iced` |
| **Toolbar / ToolButton / SplitButton / Ribbon** | Desktop 主流 | ◎ `CommandBar` / `SplitButton`（Ribbon は別途） | ◎ `QToolBar` / `QToolButton`（Ribbon は別途） | ◎ `GtkHeaderBar` / `AdwSplitButton` | ◎ `ActionToolBar` | ○ `Menu`/`SplitButton` / △ | △ `egui` 基本バー |
| **多機能ステータスバー** | Desktop 主流 | —（自前 Grid） | ◎ `QStatusBar` | —（非推奨傾向） | △ `Footer` | — / — | △ `egui::TopBottomPanel` |
| **Stepper / Wizard** | 共通 | △ `PipsPager`（Wizard は自前） | ◎ `QWizard` | △ `AdwCarousel` | △ 自前 | — / ◎ `Stepper` | — |
| **Pagination** | Web 主流 | △ `PipsPager` | — | — | — | — / ◎ `PaginatedDataTable` | — |

#### Web 5 系統 搭載マトリクス

| コンポーネント | 区分 | HTML / CSS 標準 | MUI / Fluent Web v9 | Ant Design | Radix / shadcn | Web デファクト |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **折りたたみ NavigationView / サイドレール** | 共通 | △ `<nav>` + CSS | ◎ `Drawer`（mini variant） / `NavDrawer` | ◎ `Layout.Sider` + `Menu` | ◎ `Sidebar` | — |
| **BreadcrumbBar（パンくず）** | 共通 | △ `<nav aria-label>` | ◎ `Breadcrumbs` / `Breadcrumb` | ◎ `Breadcrumb` | ◎ `Breadcrumb` | — |
| **動的 TabView（閉じる・追加・並替え）** | 共通 | — | △ `Tabs`（閉じる・並替えは拡張） | ◎ `Tabs`（`type="editable-card"`） | △ `Tabs` | ○ `dnd-kit` + Tabs |
| **カスタム CSD TitleBar 統合** | Desktop 主流 | —（PWA Window Controls Overlay のみ） | — | — | — | — |
| **Toolbar / ToolButton / SplitButton / Ribbon** | Desktop 主流 | △ `role="toolbar"` | ◎ `Toolbar` / `SplitButton` (Fluent v9) | △ `Space.Compact` + `Dropdown.Button` | ○ Radix `Toolbar` | — |
| **多機能ステータスバー** | Desktop 主流 | — | — | — | — | — |
| **Stepper / Wizard** | 共通 | — | ◎ `Stepper` (MUI) | ◎ `Steps` | — | — |
| **Pagination** | Web 主流 | — | ◎ `Pagination` (MUI) | ◎ `Pagination` | ◎ `Pagination` | ○ `TanStack Table` |

#### 詳細評価と Slint `1.19.1` 実装指針（A-1）

| 項目 | 頻度・代表例 | Slint `1.19.1` 現状（一次根拠） | Slint + Rust 実装方針・難易度 | パフォーマンス評価 | 使いやすい UI（IME・キーボード・AccessKit・Web→Desktop） |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **折りたたみ `NavigationView` / サイドレール** | **S**（VS Code, Win11 設定, Notion, KDE System Settings） | 未搭載。`HorizontalLayout` + `ListView` 等で自前構築。 | 純 `.slint`（`width` アニメーション + `expanded` 状態 + `Tooltip`）。**難易度: 低** | 幅アニメーションのみなら低負荷。`Reduced Motion` に追従させると省電力。 | 折りたたみ時に `Tooltip` と `accessible-label` 必須。`Ctrl+B` 等のトグルショートカットと矢印キー移動を用意。 |
| **`BreadcrumbBar`** | **A**（Windows Explorer, Dolphin, VS Code, Notion） | 未搭載。 | 純 `.slint`（`HorizontalLayout` + `for` + オーバーフロー時の `PopupWindow` ドロップダウン）。**難易度: 低** | 要素数が少なく描画負荷は極小。 | 狭いウィンドウ幅で先頭〜中間を `…` に折り畳む配慮が重要。各セグメントをキーボードフォーカス可能に。 |
| **動的 `TabView`** | **S**（ブラウザ, VS Code, Terminal, Kate） | `TabWidget` は静的タブのみ。閉じる・`+`・並替え・ピン留め不可。 | Rust `VecModel<TabItem>` + 自前タブバー + `DragArea`/`DropArea` で並替え。**難易度: 中** | 非アクティブタブの内容を `if active` でアンマウントすればメモリ節約（状態保持とのトレードオフ）。 | `Ctrl+Tab` / `Ctrl+W` / `Ctrl+T` / 中クリック閉じに対応。`accessible-role: tab` を各タブへ付与。 |
| **カスタム CSD `TitleBar` 統合** | **A**（VS Code, Discord, Chrome, Win11 標準アプリ） | `Window.no-frame` + `resize-border-width` + `WindowMoveArea` は搭載済。タイトルバーボタン・スナップ対応は自前。 | `.slint` のヘッダ領域を `WindowMoveArea` で包み、最小化/最大化/閉じるを Rust コールバック連携。**難易度: 中** | 標準描画と差はほぼなし（`backdrop-blur` 併用時は GPU 負荷増）。 | KDE/Kubuntu（SSD 好み）と Win11（CSD 一般化）でユーザー期待が異なるため、設定でネイティブ枠切替可能にするのが親切。Wayland でのリサイズ挙動は実機確認必須。 |
| **`Toolbar` / `SplitButton` / `Ribbon`** | **A**（Office, GIMP, Blender, Kate, JetBrains） | `MenuBar` はあるがツールバー・オーバーフロー収納・`SplitButton` は未搭載。 | `Toolbar` / `SplitButton` は純 `.slint` + `PopupWindow` で**難易度: 低〜中**。`Ribbon` は専用レイアウトが必要で**難易度: 高**。 | アイコンを SVG `Image`（`colorize` 対応）にすると HiDPI で鮮明かつ軽量。 | ウィンドウ狭小時のオーバーフローメニュー（`>>`）収納と `Tooltip`（ショートカット併記）がデスクトップ標準。 |
| **多機能ステータスバー** | **A**（VS Code, Excel, Kate, GIMP） | 未搭載。 | `VerticalLayout` 最下部に固定高さ `24px–28px` の `HorizontalLayout` を配置。**難易度: 低** | 毎フレーム更新を避け、状態変化時のみプロパティ更新すればゼロ負荷。 | クリック可能なステータス項目（文字コード・行/列・同期状態等）には明確なホバー状態と `Tooltip` を付与。 |
| **`Stepper` / `Wizard`** | **B**（インストーラ, 初期設定, インポート手順） | 未搭載。 | Rust 状態マシン + `.slint` ステップインジケータ + ページ切替。**難易度: 低** | 軽量。 | 各ステップでのバリデーションと「戻る」「次へ」「完了」の `StandardButton` 配列（OS 慣習準拠）を意識。 |
| **`Pagination`** | **B**（管理画面, DB クライアント） | 未搭載。 | Rust 側オフセット計算 + `.slint` ページ番号ボタン。**難易度: 低** | 大量データではデスクトップは仮想化 `ListView` が基本。外部 API ページング時のみ有用。 | **Web→Desktop 注意**: ローカルデータにページネーションを持ち込むと操作性が低下するため、仮想スクロールを優先すること。 |

---

### A-2. 階層・構造データ表示

#### Desktop 6 系統 搭載マトリクス

| コンポーネント | 区分 | WinUI 3 | Qt 6 (Widgets / Quick) | GTK4 + Libadwaita | KDE Kirigami 6 | Avalonia / Flutter | Rust GUI 他 |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **`TreeView`** | 共通 | ◎ `TreeView` | ◎ `QTreeView` / `TreeView`+`TreeViewDelegate` | ◎ `GtkListView`+`GtkTreeListModel` | ○ Qt Quick `TreeView` | ◎ `TreeView` / ○ | ○ `gpui-component` / △ `egui` |
| **`TreeTable`（階層テーブル）** | Desktop 主流 | △ 自前拡張 | ◎ `QTreeView`（多列標準） | ◎ `GtkColumnView`+`GtkTreeListModel` | ○ Qt Quick `TreeView` | ○ `TreeDataGrid` / — | ○ `gpui-component` |
| **高機能 `DataGrid`** | 共通 | ○〜△（WCT v8 で旧 `DataGrid` 非推奨・`DataTable`/`WinUI.TableView` へ移行） | ◎ `QTableView` / `TableView` | ◎ `GtkColumnView` | ○ Qt Quick `TableView` | ○ `TreeDataGrid` / ◎ `DataTable` | ○ `egui_extras::TableBuilder` / `gpui-component` |
| **`PropertyGrid` / `Inspector`** | Desktop 主流 | —（コミュニティ製） | ○ `QtPropertyBrowser` / 自前 | —（`AdwPreferencesGroup` で近似） | ◎ `FormLayout`（近似） | ○ コミュニティ製 / — | △ `egui` で構築容易 |
| **折り返しレイアウト（`FlowLayout` / `Wrap`）** | 共通 | ○ `WrapPanel` (WCT) | △ サンプル実装 / `Flow` (Quick) | ◎ `GtkFlowBox` | ◎ Qt Quick `Flow` | ◎ `WrapPanel` / ◎ `Wrap` | ◎ `egui` (`horizontal_wrapped`) / `iced` (`Wrap`) |
| **仮想 `GridView`** | 共通 | ◎ `GridView` | ◎ `QListView` (IconMode) / `GridView` (Quick) | ◎ `GtkGridView` | ◎ `CardsGridView` / `GridView` | ○ `ItemsRepeater` / ◎ `GridView.builder` | ○ `egui-pop-views` / `gpui` |
| **`Transfer`（デュアルリスト）** | Web 主流 | — | — | — | — | — / — | — |

#### Web 5 系統 搭載マトリクス

| コンポーネント | 区分 | HTML / CSS 標準 | MUI / Fluent Web v9 | Ant Design | Radix / shadcn | Web デファクト |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **`TreeView`** | 共通 | —（`<details>` 入れ子で近似） | ○ MUI X `TreeView` / ◎ Fluent `Tree` | ◎ `Tree` | — | ○ `react-arborist` |
| **`TreeTable`（階層テーブル）** | Desktop 主流 | — | ○ MUI X `DataGridPro` | ◎ `Table`（ネスト展開） | ○ `TanStack Table` 組合せ | ◎ `TanStack Table` |
| **高機能 `DataGrid`** | 共通 | △ `<table>`（基本のみ） | ○ MUI X `DataGrid` / ◎ Fluent `DataGrid` | ◎ `Table`（仮想化・固定列） | ○ `DataTable`（TanStack） | ◎ `TanStack Table` / `AG Grid` |
| **`PropertyGrid` / `Inspector`** | Desktop 主流 | — | — | △ `Descriptions` + `Form` | — | ○ `leva` / `tweakpane` |
| **折り返しレイアウト（`FlowLayout` / `Wrap`）** | 共通 | ◎ CSS `flex-wrap` / Grid | ◎ `Stack` / `Grid` | ◎ `Flex` / `Space` | ◎ Tailwind `flex-wrap` | — |
| **仮想 `GridView`** | 共通 | △ CSS Grid（仮想化なし） | ○ 外部仮想化併用 | ○ 外部仮想化併用 | ○ 外部仮想化併用 | ◎ `TanStack Virtual` |
| **`Transfer`（デュアルリスト）** | Web 主流 | — | △ 公式レシピのみ | ◎ `Transfer` | — | — |

#### 詳細評価と Slint `1.19.1` 実装指針（A-2）

| 項目 | 頻度・代表例 | Slint `1.19.1` 現状（一次根拠） | Slint + Rust 実装方針・難易度 | パフォーマンス評価 | 使いやすい UI（IME・キーボード・AccessKit・Web→Desktop） |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **`TreeView`** | **S**（VS Code エクスプローラ, Finder/Dolphin, IDE アウトライン） | **未搭載**（GitHub Issue #505 / #8593）。Slint は再帰コンポーネント展開を直接サポートしない。 | Rust 側で階層ツリーを**可視ノード配列へフラット化**（`depth`, `expanded`, `has_children`, `id`）し、Slint `ListView` へ供給。展開/折畳時に差分更新。**難易度: 中** | `ListView` 仮想化により数万ノードでも高速。フラット化配列の再構築コストを抑えるため増分更新または `VecModel` スライス操作を推奨。 | `↑`/`↓` 移動、`→` 展開/`←` 折畳・親移動、`Enter` 確定を実装。`accessible-label` に階層情報を補足。 |
| **`TreeTable`** | **A**（タスクマネージャ, プロファイラ, ファイル詳細階層, 会計ソフト） | 未搭載。 | フラット化 `TreeModel` + 複数列 `ListView`（自前 `DataTable` の先頭列にインデント＋開閉トグルを統合）。**難易度: 中〜高** | 列数×可視行数の生成コストに注意。水平スクロールが必要な場合は列幅固定計算と同期スクロールが必要。 | 階層と表の双方が混在するため、行フォーカスとセル編集のキーボード遷移規約を明確化。 |
| **高機能 `DataGrid`** | **S**（DB クライアント, スプレッドシート, 管理コンソール, ファイル一覧） | `StandardTableView` は基本表示・単列ソート・列リサイズのみ。インライン編集・固定列・フィルタ・複数選択・セルウィジェット不可。Fluent スタイル右端 6px ズレあり（Phase 2 確認済）。 | `ListView` ベース独自 `DataGrid` + Rust `FilterSortModel`（フィルタ・複数ソート・選択集合・編集状態）。列リサイズはヘッダ境界 `TouchArea` ドラッグ。固定列は左右分割同期 `ListView`。**難易度: 高** | 10,000 行以上でも `ListView` 仮想化で 60fps 維持可能（Phase 3-1 実測済）。セル内要素を最小限にし、編集時のみ `LineEdit` を動的切替するとメモリ大幅削減。 | インライン編集時は日本語 IME 変換確定 `Enter` とセル確定 `Enter` の競合に注意。`Shift+Click` / `Ctrl+Click` 範囲選択と `Ctrl+C` コピー対応が実用上重要。 |
| **`PropertyGrid` / `Inspector`** | **A**（Figma, Blender, Unity/Godot, CAD, IDE 設定パネル） | 未搭載。 | Rust の型付きプロパティ定義モデル（`Bool`/`Int`/`Float`/`Color`/`Enum`/`String`）を `ListView` またはカテゴリ `Accordion` 内で型別デリゲート描画。**難易度: 中** | 項目数数十〜数百程度なら軽快。数値ドラッグスクラブ時は間引き更新を検討。 | ラベル列幅の同期と `Tab` 移動順の自然さが命。数値入力での単位表示・マウスホイール誤操作防止に配慮。 |
| **折り返しレイアウト（`FlowLayout` / `Wrap`）** | **S**（タグ一覧, フィルタチップ, レスポンシブツールバー） | **Slint 1.18+ で `FlexboxLayout` として標準搭載済**（Taffy ベース、`flex-wrap` 対応）。 | そのまま `FlexboxLayout` を使用。**難易度: 低** | 要素数十〜数百までは高速。数千件以上のアイテムは仮想化されないため不可（仮想 `GridView` を使用）。 | `Tab` 移動順が視覚順（左→右、上→下）と一致するようモデル順を保つ。 |
| **仮想 `GridView`** | **A**（画像ギャラリー, アセットブラウザ, アイコンピッカー） | 未搭載（`GridLayout` / `FlexboxLayout` は非仮想）。 | Rust 側で「ビューポート幅 ÷ タイル幅 = 列数 `N`」を計算し、`N` 件ずつまとめた**行モデル**を `ListView` に流す仮想行グリッド方式。**難易度: 中** | 10,000 枚のサムネイルでも可視行分のみ生成。画像デコードは Tokio バックグラウンド＋LRU キャッシュ必須。 | ウィンドウリサイズ時に列数再計算が走るため、選択中アイテムのスクロール位置維持に配慮。 |
| **`Transfer`（デュアルリスト）** | **C**（権限設定, カラム表示選択, 業務管理画面） | 未搭載。 | 2 つの `ListView`（検索 `LineEdit` 付き）+ 中央の移動ボタン群 + Rust 側 2 リスト状態管理。**難易度: 低〜中** | 双方を `ListView` にすれば数千件でも高速。 | **Web→Desktop 注意**: デスクトップではチェックボックス付き単一リストや D&D で代替できるケースが多く、本当に 2 ペインが必要か見極める。 |

---

### A-3. 高度な入力・ピッカー

#### Desktop 6 系統 搭載マトリクス

| コンポーネント | 区分 | WinUI 3 | Qt 6 (Widgets / Quick) | GTK4 + Libadwaita | KDE Kirigami 6 | Avalonia / Flutter | Rust GUI 他 |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **`AutoSuggestBox` / フィルタ付き `Combobox`** | 共通 | ◎ `AutoSuggestBox` | ◎ `QComboBox` (editable) + `QCompleter` | ◎ `GtkDropDown` (`enable-search`) | ○ `SearchField` + List | ◎ `AutoCompleteBox` / ◎ `Autocomplete`・`SearchAnchor` | △ コミュニティ |
| **`TreeSelect`** | Web 主流 | — | —（`QComboBox`+`QTreeView` 組合せ可） | — | — | — / — | — |
| **`MultiSelect` / `TagInput`（チップ入力）** | 共通 | ○ `TokenizingTextBox` (WCT) | — | — | △ `Chip`（表示のみ） | — / △ `Chip` 組合せ | — |
| **`ColorPicker`** | 共通 | ◎ `ColorPicker` | ◎ `QColorDialog` | ◎ `GtkColorDialog` | ○ `KColorDialog` | ◎ `ColorPicker` / ○ パッケージ | ◎ `egui::color_picker` |
| **`CalendarView` / `DateRangePicker`** | 共通 | ◎ `CalendarView` / `CalendarDatePicker` | ◎ `QCalendarWidget` | ◎ `GtkCalendar` | ○ Qt Quick `Calendar` | ◎ `Calendar` / ◎ `showDateRangePicker` | ○ `egui_extras` |
| **`RangeSlider`（2 ハンドル）** | 共通 | ○ `RangeSelector` (WCT) | ◎ `RangeSlider` (Quick Controls) | — | ○ Qt Quick `RangeSlider` | — / ◎ `RangeSlider` | — |
| **`MaskedInput`（書式制約入力）** | Desktop 主流 | —（コミュニティ） | ◎ `QLineEdit::inputMask` | — | — | ◎ `MaskedTextBox` / ○ | — |
| **`ShortcutRecorder` / `KeySequenceEdit`** | Desktop 主流 | — | ◎ `QKeySequenceEdit` | ○ `GtkShortcutLabel`（表示） | ◎ `KKeySequenceWidget` | — / — | — |
| **`SegmentedControl`** | 共通 | ○ `Segmented` (WCT) | △ `QButtonGroup` | ◎ `AdwToggleGroup` / `GtkBox.linked` | ○ `ActionToolBar` 代替 | — / ◎ `SegmentedButton` | △ `egui` selectable_value |
| **`Rating`** | Web 主流 | ◎ `RatingControl` | — | — | — | — / ○ パッケージ | — |
| **リッチテキスト / コードエディタ** | 共通 | ◎ `RichEditBox` | ◎ `QTextEdit` / `QPlainTextEdit` + `QSyntaxHighlighter` | ◎ `GtkTextView` / ○ `GtkSourceView` | ○ `KSyntaxHighlighting` | ○ `AvaloniaEdit` / ○ | ◎ `GPUI`（世界最高水準）/ ○ `iced` (`cosmic-text`) / △ `egui` |

#### Web 5 系統 搭載マトリクス

| コンポーネント | 区分 | HTML / CSS 標準 | MUI / Fluent Web v9 | Ant Design | Radix / shadcn | Web デファクト |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **`AutoSuggestBox` / フィルタ付き `Combobox`** | 共通 | △ `<datalist>` | ◎ `Autocomplete` / `Combobox` | ◎ `AutoComplete` / `Select` (`showSearch`) | ◎ `Combobox` (`cmdk`+`Popover`) | ○ `Downshift` / `cmdk` |
| **`TreeSelect`** | Web 主流 | — | — | ◎ `TreeSelect` | — | — |
| **`MultiSelect` / `TagInput`** | 共通 | △ `<select multiple>` | ◎ `Autocomplete` (`multiple`) / `TagPicker` | ◎ `Select` (`mode="tags"`) | ○ 拡張レシピ | ○ `react-select` |
| **`ColorPicker`** | 共通 | ◎ `<input type="color">` | ◎ Fluent `ColorPicker` / — (MUI) | ◎ `ColorPicker` | — | ○ `react-colorful` |
| **`CalendarView` / `DateRangePicker`** | 共通 | △ `<input type="date">` | ○ MUI X `DateRangePicker` | ◎ `Calendar` / `DatePicker.RangePicker` | ◎ `Calendar` (`react-day-picker`) | ○ `react-day-picker` |
| **`RangeSlider`（2 ハンドル）** | 共通 | — | ◎ `Slider` (`value={[a,b]}`) | ◎ `Slider` (`range`) | ◎ Radix `Slider` | — |
| **`MaskedInput`** | Desktop 主流 | — | ○ 外部統合 | — | — | ○ `IMask` / `react-imask` |
| **`ShortcutRecorder`** | Desktop 主流 | — | — | — | — | ○ 独自実装 |
| **`SegmentedControl`** | 共通 | — | ◎ `ToggleButtonGroup` (MUI) | ◎ `Segmented` | ◎ `ToggleGroup` | — |
| **`Rating`** | Web 主流 | — | ◎ `Rating` (MUI) | ◎ `Rate` | — | — |
| **リッチテキスト / コードエディタ** | 共通 | △ `contenteditable` | — | — | — | ◎ `Monaco` / `CodeMirror 6` / `TipTap` / `ProseMirror` |

#### 詳細評価と Slint `1.19.1` 実装指針（A-3）

| 項目 | 頻度・代表例 | Slint `1.19.1` 現状（一次根拠） | Slint + Rust 実装方針・難易度 | パフォーマンス評価 | 使いやすい UI（IME・キーボード・AccessKit・Web→Desktop） |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **`AutoSuggestBox` / フィルタ付き `Combobox`** | **S**（検索欄, タスク設定, 都市・項目選択） | `ComboBox` は静的リスト選択のみでテキスト検索不可。 | `LineEdit` + 候補表示（オーバーレイ `Rectangle` または `PopupWindow`）+ Rust 側インクリメンタル絞り込み。**難易度: 中** | 候補が多い場合は `ListView` 仮想化＋入力デバウンス。 | **IME 最重要**: 変換確定 `Enter` と候補選択 `Enter` の誤動作防止（`LineEdit.edited` 連動、候補選択は `↑`/`↓` 後に明示フォーカス移動）。 |
| **`TreeSelect`** | **B**（カテゴリ選択, 組織・フォルダ指定） | 未搭載。 | `AutoSuggestBox` + フラット化 `TreeView` ポップアップの合成。**難易度: 中** | フラット化 `ListView` により軽量。 | 展開操作と選択操作を明確に分離。 |
| **`MultiSelect` / `TagInput`** | **A**（メール宛先, タグ付け, フィルタ条件） | 未搭載。ただし Slint 1.18+ の `FlexboxLayout` が折り返しチップ配置にそのまま使える。 | `FlexboxLayout` 内に選択済みチップ（`×` 付き）と `TextInput` を並べ、`Backspace` で末尾チップ削除。**難易度: 中** | タグ数十個規模なら極軽。 | 日本語 IME 入力中に `,` や `Enter` で誤って確定しないよう、確定済み文字列のみトークン化。 |
| **`ColorPicker`** | **A**（テーマ設定, デザインツール, 注釈色選択） | 未搭載。 | SV 平面（2D グラデーションまたは Rust 生成 `Image` バッファ）+ Hue/Alpha スライダー + Hex/RGB `LineEdit` + プリセットスウォッチ。**難易度: 中** | SV 平面を 64×64〜128×128 の `SharedPixelBuffer` で Hue 変更時のみ再生成すれば極めて高速。 | Hex 入力でのペースト対応、コントラスト比（WCAG AA/AAA）表示を添えると実用的。 |
| **`CalendarView` / `DateRangePicker`** | **A**（スケジュール, ログ期間絞り込み, 予約） | `DatePickerPopup`（単一日付ポップアップ）のみ。インライン月カレンダーや範囲選択は未搭載。 | Rust 側で暦計算（`chrono` または軽量自前 Zeller/Civil date）し、7×6 `GridLayout` で開始日・終了日ハイライト描画。**難易度: 中** | 42 セル固定で非常に軽量。 | 月/年ジャンプ、今日ボタン、矢印キーによる日付移動、範囲ホバープレビューを実装。 |
| **`RangeSlider`（2 ハンドル）** | **B**（価格・期間・音量・タイムライン範囲フィルタ） | `Slider` は 1 ハンドルのみ。 | 純 `.slint`（トラック `Rectangle` + 2 つの `TouchArea` サム + 最小/最大クランプ計算）。**難易度: 低** | 軽量。ドラッグ中は連続値更新だが再描画領域が小さい。 | 2 つのサムが重なった際の操作優先順位（左へ動かせば最小側、右へ動かせば最大側）とキーボード `←`/`→` 操作。 |
| **`MaskedInput`** | **B**（IP アドレス, 電話番号, 日時, 製品キー） | `LineEdit` にマスク機能なし。 | Rust 側 `edited` コールバックで書式フィルタ・自動整形（あるいは `TextInput` 制御）。**難易度: 中** | 軽量。 | コピー＆ペースト時にハイフン有無を吸収する親切設計。IME オフ推奨フィールドだが全角数字→半角変換すると日本の業務アプリで好評。 |
| **`ShortcutRecorder` / `KeySequenceEdit`** | **B**（IDE・クリエイティブツールのキーバインド設定） | `KeyBinding` は静的宣言用。押下キーの記録 UI は未搭載。 | `FocusScope` の `capture-key-pressed` で `KeyEvent`（`modifiers` + `text`）を捕捉し、Rust 側で正規化・競合チェック。**難易度: 中** | 軽量。 | `Esc` でキャンセル、`Backspace` でクリア、OS 予約ショートカット（`Alt+F4` 等）や競合の警告表示を実装。 |
| **`SegmentedControl`** | **A**（表示切替 [リスト/グリッド], Light/Dark/System, 期間切替） | 未搭載（`RadioGroup` は丸いラジオボタンのみ）。 | 純 `.slint`（角丸背景 + アクティブインジケータの `x`/`width` アニメーション）。**難易度: 低** | 極軽。`Reduced Motion` 自動追従。 | 2〜5 選択肢に限定。`accessible-role: tab` またはラジオグループ相当のラベル付け。 |
| **`Rating`** | **C**（レビュー, 優先度・お気に入り度） | 未搭載。 | 純 `.slint`（`for i in 5` の星アイコン + ホバープレビュー + `←`/`→` キー対応）。**難易度: 低** | 極軽。 | 0.5 刻みの要否と、クリア操作（同値再クリック）の仕様を明確化。 |
| **リッチテキスト / コードエディタ** | **A**（ノートアプリ, IDE, JSON/SQL/設定編集） | `TextEdit` はプレーンテキスト複数行のみ。行番号・シンタックスハイライト・折り返し同期・インライン装飾なし。 | **簡易版（表示中心）**: Rust (`syntect` 等) でトークン化し行単位 `ListView` 描画（**難易度: 高**）。**本格編集（IME+複数カーソル+LSP）**: Slint 単独では極めて困難（**難易度: 極高**）。 | 10 万行コードの全文ハイライトは増分パース・可視行レンダリング必須。 | **IME 最大難関**: 自前テキスト描画エディタを作ると OS ネイティブ IME 変換窓位置・プリエディット描画を失う。実用では編集は `TextEdit` を活かし、プレビューや差分表示と分けるのが現実的。 |

---

### A-4. フィードバック・オーバーレイ

#### Desktop 6 系統 搭載マトリクス

| コンポーネント | 区分 | WinUI 3 | Qt 6 (Widgets / Quick) | GTK4 + Libadwaita | KDE Kirigami 6 | Avalonia / Flutter | Rust GUI 他 |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **`InfoBar` / `Alert Banner`** | 共通 | ◎ `InfoBar` | △ 自前（`KMessageWidget`） | ◎ `AdwBanner` | ◎ `InlineMessage` | — / ◎ `MaterialBanner` | — |
| **`Toast` / `Snackbar`** | 共通 | △ OS 通知（アプリ内は WCT） | —（自前 `Popup`） | ◎ `AdwToastOverlay` / `AdwToast` | ◎ `PassiveNotification` | ◎ `NotificationCard` / ◎ `SnackBar` | ○ `egui-notify` / `gpui-component` |
| **アンカー追従＋自動フリップ `Popover` / `Flyout`** | 共通 | ◎ `Flyout` | ○ `Popup`（簡易） | ◎ `GtkPopover` | ○ `Popup` | ◎ `Flyout` / ○ `MenuAnchor` | △ `egui` popup |
| **`Drawer` / `Sheet`** | 共通 | ○ `SplitView` Overlay | ◎ `Drawer` (Quick Controls) | ◎ `AdwOverlaySplitView` / `AdwBottomSheet` | ◎ `OverlayDrawer` / `ContextDrawer` | ◎ `SplitView` / ◎ `Drawer`・`BottomSheet` | ○ `gpui-component` |
| **`Accordion` / `Expander`** | 共通 | ◎ `Expander` | △ `QToolBox` | ◎ `GtkExpander` / `AdwExpanderRow` | ○ `ExpandableListItem` | ◎ `Expander` / ◎ `ExpansionPanelList` | ◎ `egui::CollapsingHeader` |
| **`TeachingTip`（オンボーディング案内）** | 共通 | ◎ `TeachingTip` | — | — | — | ○ コミュニティ | — |
| **`Badge` / `Avatar`** | 共通 | ◎ `InfoBadge` / `PersonPicture` | — | ◎ `AdwAvatar` | ◎ `Avatar` | — / ◎ `Badge`・`CircleAvatar` | ○ `gpui-component` |
| **クラシック設定ダイアログ / プロパティシート** | Desktop 主流 | △ `NavigationView` で構成 | ◎ `QDialog`+`QListWidget`+`QStackedWidget` | ◎ `AdwPreferencesDialog` | ◎ `ConfigurationView` | △ 自前 | △ 自前 |

#### Web 5 系統 搭載マトリクス

| コンポーネント | 区分 | HTML / CSS 標準 | MUI / Fluent Web v9 | Ant Design | Radix / shadcn | Web デファクト |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **`InfoBar` / `Alert Banner`** | 共通 | — | ◎ `Alert` / `MessageBar` | ◎ `Alert` | ◎ `Alert` | — |
| **`Toast` / `Snackbar`** | 共通 | △ Popover API 応用 | ◎ `Snackbar` / `Toast`+`Toaster` | ◎ `message` / `notification` | ◎ `Sonner` | ◎ `Sonner` |
| **アンカー追従＋自動フリップ `Popover` / `Flyout`** | 共通 | ◎ Popover API + CSS Anchor Positioning | ◎ `Popover` | ◎ `Popover` | ◎ Radix `Popover` | ◎ `Floating UI` |
| **`Drawer` / `Sheet`** | 共通 | △ `<dialog>` + CSS | ◎ `Drawer` | ◎ `Drawer` | ◎ `Sheet` | ○ `Vaul` |
| **`Accordion` / `Expander`** | 共通 | ◎ `<details>` / `<summary>` | ◎ `Accordion` | ◎ `Collapse` | ◎ `Accordion` / `Collapsible` | — |
| **`TeachingTip`** | 共通 | — | — | ◎ `Tour` | — | ○ `Driver.js` / `Shepherd` |
| **`Badge` / `Avatar`** | 共通 | — | ◎ `Badge` / `Avatar` | ◎ `Badge` / `Avatar` | ◎ `Badge` / `Avatar` | — |
| **クラシック設定ダイアログ** | Desktop 主流 | △ `<dialog>` | — | — | — | — |

#### 詳細評価と Slint `1.19.1` 実装指針（A-4）

| 項目 | 頻度・代表例 | Slint `1.19.1` 現状（一次根拠） | Slint + Rust 実装方針・難易度 | パフォーマンス評価 | 使いやすい UI（IME・キーボード・AccessKit・Web→Desktop） |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **`InfoBar` / `Alert Banner`** | **S**（オフライン通知, 保存エラー, 更新案内） | 未搭載。 | 純 `.slint`（重要度 4 種 `Info`/`Success`/`Warning`/`Error` の色トークン + アクションボタン + 閉じるボタン）。**難易度: 低** | 極軽。 | 色だけに頼らずアイコンとテキスト接頭辞を併記（色覚多様性配慮）。Light/Dark 双方のコントラスト検証必須。 |
| **`Toast` / `Snackbar`** | **S**（コピー完了, 保存通知, 「削除しました—元に戻す」） | 未搭載。 | ウィンドウ内最上位オーバーレイ層にスタック表示 + Rust `ToastManager`（キュー・自動消去 `Timer`・ホバー中一時停止・Undo コールバック）。**難易度: 低〜中** | 同時表示 3〜5 件上限で軽量。 | 通知が入力中のフォーカスを奪わない設計が必須。`Undo` アクション付きは消去時間を長め（5〜8 秒）に。 |
| **アンカー追従＋自動フリップ `Popover` / `Flyout`** | **S**（フィルタ設定, 日付選択, アカウント切替, 確認ポップ） | `PopupWindow` はあるが **アンカー自動フリップ未搭載**（`builtin_elements.rs` で `anchor_x`/`anchor-y` コメントアウト）、外から内部プロパティ参照不可（#4438）。 | **ウィンドウ内オーバーレイ方式**（推奨）：アンカー要素の絶対座標＋ウィンドウ幅/高さから上下左右フリップ＆クランプ計算。外部はみ出しが必須な場合のみ `PopupWindow` 使用。**難易度: 中** | ウィンドウ内オーバーレイは Wayland サーフェス生成コストやフォーカス喪失バグを回避でき高速・安定。 | `Esc` で閉じる、外側クリックで閉じる（light dismiss）、開いたら先頭コントロールへフォーカス移動・閉じたらトリガーへ戻す。 |
| **`Drawer` / `Sheet`** | **A**（詳細インスペクタ, フィルタパネル, 履歴サイドシート） | 未搭載。 | ウィンドウ内右/左オーバーレイ層＋半透明バックドロップ＋スライド遷移アニメ。**難易度: 低〜中** | 背面全体に `backdrop-blur` を掛けると大画面で GPU 負荷が上がるため、通常は半透明単色スカム（scrim）推奨。 | モーダル時は背景へのクリック・Tab 抜けを防ぐフォーカストラップと `Esc` 閉じを実装。 |
| **`Accordion` / `Expander`** | **S**（設定セクション, インスペクタグループ, FAQ） | 未搭載。 | 純 `.slint`（ヘッダボタン + 開閉シェブロン回転 + `clip: true` コンテンツ高さ遷移）。**難易度: 低** | Slint 1.19 `edition: "1.19"` で `if expanded` の固有サイズ計算が改善され、非展開時に子要素を破棄してもレイアウトが崩れにくい。 | `Space`/`Enter` で開閉。`accessible-role: button` + 展開状態をラベル/状態に反映。 |
| **`TeachingTip`** | **C**（初回オンボーディング, 新機能ガイド） | 未搭載。 | `Popover` + 矢印三角形（`Path`）+ 「次へ / スキップ」ステップ管理。**難易度: 中** | 軽量。 | デスクトップ熟練ユーザーは邪魔に感じやすいため、初回のみ・即スキップ可能・設定で再表示可能にする。 |
| **`Badge` / `Avatar`** | **A**（未読件数, ステータスドット, ユーザーアイコン） | 未搭載。 | 純 `.slint`（角丸ピル `Rectangle` / 円形クリップ `Image` + イニシャルフォールバック）。**難易度: 低** | 極軽。 | ステータスドットは文字ラベルや `Tooltip` を添えてアクセシビリティ確保。 |
| **クラシック設定ダイアログ** | **A**（KDE/Qt アプリ, JetBrains, Firefox, VS Code 設定） | 未搭載（`Dialog` 枠のみ）。 | 左カテゴリリスト/ツリー + 右スクロールフォーム + 上部設定検索バー + 下部 `StandardButton`（OK/Cancel/Apply）。**難易度: 低〜中** | 軽量。 | 変更あり（Dirty）状態の可視化と、「即時反映（モダン型）」か「OK/Apply 確定（クラシック型）」かをアプリ全体で統一する。 |

---

### A-5. デスクトップ固有レイアウト・操作基盤

#### Desktop 6 系統 搭載マトリクス

| コンポーネント / 基盤 | 区分 | WinUI 3 | Qt 6 (Widgets / Quick) | GTK4 + Libadwaita | KDE Kirigami 6 | Avalonia / Flutter | Rust GUI 他 |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **`SplitView` / `Docking` / フローティング / MDI** | Desktop 主流 | ○ `GridSplitter` (WCT)（Dock はサードパーティ） | ◎ `QSplitter` / `QDockWidget` / `QMdiArea` / Quick `SplitView` | ◎ `GtkPaned`（Dock/MDI なし） | ○ Qt Quick `SplitView` | ◎ `GridSplitter` / ○ `Dock.Avalonia` | ◎ `egui_dock` / ◎ `gpui-component` |
| **ドラッグ＆ドロップ（アプリ内 + OS 外部ファイル）** | Desktop 主流 | ◎ 双方標準 | ◎ 双方標準（`QDrag`/`QMimeData`） | ◎ `GtkDragSource` / `GtkDropTarget` | ◎ Qt Quick `Drag`/`DropArea` | ◎ 双方標準 / ○ パッケージ | ◎ `egui`（双方）/ △ `iced` |
| **範囲選択（Shift/Ctrl・ラバーバンド）** | Desktop 主流 | ◎ `ListView`/`GridView` 複数選択 | ◎ `QAbstractItemView` + `QRubberBand` | ◎ `GtkMultiSelection` | ○ Qt Quick 拡張 | ◎ `SelectionModel` / △ | △ 自前 |
| **Undo / Redo フレームワーク** | Desktop 主流 | —（アプリ層） | ◎ `QUndoStack` / `QUndoCommand` | — | ○ `KUndoStack` | — / — | — |
| **ショートカット管理** | Desktop 主流 | ◎ `KeyboardAccelerator` | ◎ `QShortcut` / `QAction` | ◎ `GtkShortcutController` | ◎ `KActionCollection` | ◎ `KeyBinding` / ◎ `Shortcuts` | ○ `gpui` Keymap / △ `egui`・`iced` |
| **Zoom / Pan キャンバス** | Desktop 主流 | ◎ `ScrollViewer` (Zoom) | ◎ `QGraphicsView` | △ `GtkGestureZoom` + DrawingArea | ○ Qt Quick `PinchHandler` | ○ コミュニティ / ◎ `InteractiveViewer` | △ `egui_plot` 等 |

#### Web 5 系統 搭載マトリクス

| コンポーネント / 基盤 | 区分 | HTML / CSS 標準 | MUI / Fluent Web v9 | Ant Design | Radix / shadcn | Web デファクト |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **`SplitView` / `Docking` / MDI** | Desktop 主流 | — | — | ◎ `Splitter` | ◎ `Resizable` (`react-resizable-panels`) | ○ `Dockview` / `GoldenLayout` |
| **ドラッグ＆ドロップ（アプリ内 + OS 外部）** | Desktop 主流 | ◎ HTML Drag & Drop API（ファイル含む） | — | △ `Upload.Dragger` | — | ◎ `dnd-kit` / `Pragmatic DnD` |
| **範囲選択（Shift/Ctrl・ラバーバンド）** | Desktop 主流 | — | △ DataGrid のみ | △ Table のみ | — | ○ `Selecto` |
| **Undo / Redo フレームワーク** | Desktop 主流 | — | — | — | — | ○ `Zustand`/`Redux` 履歴ミドルウェア |
| **ショートカット管理** | Desktop 主流 | — | — | — | — | ○ `tinykeys` / `react-hotkeys-hook` |
| **Zoom / Pan キャンバス** | Desktop 主流 | △ CSS `transform` + Pointer Events | — | — | — | ○ `react-zoom-pan-pinch` / `Konva` |

#### 詳細評価と Slint `1.19.1` 実装指針（A-5）

| 項目 | 頻度・代表例 | Slint `1.19.1` 現状（一次根拠） | Slint + Rust 実装方針・難易度 | パフォーマンス評価 | 使いやすい UI（IME・キーボード・AccessKit・Web→Desktop） |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **`SplitView` / `Docking` / フローティング / MDI** | **S**（IDE, メーラー, ファイル管理, 3D/動画ツール） | 未搭載。 | **リサイズ可能 `SplitView`**: 純 `.slint`（境界 `TouchArea` ドラッグ + `min`/`max` クランプ + 比率永続化、**難易度: 低〜中**）。**本格 `Docking`/切離しフローティング**: Rust で二分木ペインレイアウト＋複数 `Window` 管理が必要（**難易度: 高**）。 | `SplitView` ドラッグ中は子要素の再レイアウトが走るため、重いキャンバスや巨大表は仮想化前提。 | **Wayland 制約**: Wayland ではアプリ側から任意グローバル座標へのフローティングウィンドウ配置が不可のため、クラシック MDI や自由配置フローティングより **ウィンドウ内ドッキング/ペイン分割** が Kubuntu 26 LTS では安定。 |
| **ドラッグ＆ドロップ（アプリ内 / OS 外部）** | **A**（リスト並替え, Kanban, ファイル投入） | **アプリ内 D&D**: `DragArea` / `DropArea` が Slint 1.17+ で標準搭載済。**OS 外部ファイルドロップ**: `i-slint-backend-winit-1.19.1` で `DroppedFile` 未配線のため `1.19.1` 標準 `DropArea` 単体では未対応。 | アプリ内並替え・Kanban は `DragArea`/`DropArea` + Rust `DataTransfer` で実装（**難易度: 中**）。OS 外部ファイル投入は現状 `rfd` ダイアログ併用または Slint 将来版対応待ち（**難易度: 高**）。 | ドラッグ中の視覚フィードバック（ドロップ先ハイライト・挿入線）のみ更新すれば軽量。 | ドラッグだけでなくキーボード（`Alt+↑`/`↓` やコンテキストメニューの移動）による代替操作を提供しアクセシビリティ確保。 |
| **範囲選択（Shift/Ctrl・ラバーバンド）** | **A**（ファイルブラウザ, DataGrid, 画像一覧, キャンバス） | 未搭載（`StandardListView` は単一選択のみ）。 | Rust 側 `SelectionState`（`anchor_index`, `BTreeSet<usize>`）+ `PointerEvent` 修飾キー判定。ラバーバンドは `TouchArea` ドラッグ矩形とアイテム領域の交差判定。**難易度: 中** | 選択集合を `HashSet`/`BTreeSet` 管理し、可視行のみ `selected` フラグを参照すれば高速。 | `Ctrl+A` 全選択、`Esc` 解除、`Shift+↑`/`↓` 連続範囲選択を標準装備。 |
| **Undo / Redo フレームワーク** | **A**（エディタ, 設定管理, Kanban, フォーム, デザインツール） | 未搭載（`TextInput` 単体内の簡易編集以外）。 | Rust 側で `trait Command { fn execute(); fn undo(); }` と `UndoStack`（`Vec` 2 本・上限件数・連続操作マージ）を `crates/` に実装。**難易度: 低〜中** | 差分（Delta）保持ならメモリ極小。スナップショット方式は上限件数（例: 50〜100）を設定。 | `Ctrl+Z` / `Ctrl+Shift+Z`（Win では `Ctrl+Y` も併受）対応。直近操作名をメニューや Toast に表示（「元に戻す: 項目を削除」）。 |
| **ショートカット管理** | **S**（あらゆる実用デスクトップアプリ） | `KeyBinding`（`FocusScope` 内）と `MenuItem.shortcut` は搭載済。動的キーバインド・競合検知・一覧生成は自前。 | Rust 側 `CommandRegistry`（ID・表示名・カテゴリ・デフォルトキー・カスタムキー・実行関数）を一元管理し、MenuBar / Command Palette / `?` 一覧で共有。**難易度: 中** | 軽量。 | 入力欄（`LineEdit`/`TextEdit`）フォーカス中に単一キーショートカット（`?`, `j`/`k` 等）が誤爆しないよう、`FocusScope` 階層と IME 入力状態を厳格に分離。 |
| **Zoom / Pan キャンバス** | **B**（画像ビューア, PDF, 図表, ノードグラフ, CAD） | `ScaleRotateGestureHandler` と `TouchArea` はあるが、統合ビューポートなし。 | `TouchArea`（中ドラッグ/Space+ドラッグでパン、`scroll-event` + `Ctrl` でカーソル中心ズーム）+ Rust 側アフィン変換（`scale`, `offset_x`, `offset_y`）。**難易度: 中** | ベクタ要素大量描画時はビューポート外カリング必須。ラスタ画像は Skia/GPU テクスチャキャッシュが効き高速。 | 100% リセット（`Ctrl+0`）、ウィンドウに合わせる（`Ctrl+1`）、ズーム率表示をステータスバーへ配置。 |

---

### A-6. データ可視化・メディア・文書

#### Desktop 6 系統 搭載マトリクス

| コンポーネント | 区分 | WinUI 3 | Qt 6 (Widgets / Quick) | GTK4 + Libadwaita | KDE Kirigami 6 | Avalonia / Flutter | Rust GUI 他 |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **チャート（折れ線・棒・円・スパークライン）** | 共通 | ○ コミュニティ（LiveCharts2 等） | ◎ `Qt Graphs` / `Qt Charts` | — | ○ `KQuickCharts` | ○ LiveCharts2 / ○ `fl_chart` | ○ `egui_plot` |
| **フル機能 Markdown レンダリング** | 共通 | ○ `MarkdownTextBlock` (WCT) | ◎ `QTextDocument::setMarkdown` | — | — | ○ コミュニティ / ○ `flutter_markdown` | ○ `egui_commonmark` |
| **動画 / 音声再生** | 共通 | ◎ `MediaPlayerElement` | ◎ `Qt Multimedia` | ◎ `GtkMediaStream` + `GtkVideo` | ○ `Qt Multimedia` | ○ LibVLCSharp / ○ `media_kit` | —（外部クレート） |
| **WebView 埋め込み** | Desktop 主流 | ◎ `WebView2` | ◎ `Qt WebEngine` | ○ `WebKitGTK` | ○ `Qt WebEngine` | ○ コミュニティ / ○ `webview_flutter` | ○ `wry`（独立ウィンドウ/子ウィンドウ） |

#### Web 5 系統 搭載マトリクス

| コンポーネント | 区分 | HTML / CSS 標準 | MUI / Fluent Web v9 | Ant Design | Radix / shadcn | Web デファクト |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **チャート** | 共通 | △ `<canvas>` / `<svg>` | ○ MUI X `Charts` | ○ Ant Design Charts | ○ `Chart` (Recharts) | ◎ `Recharts` / `ECharts` / `D3` / `Chart.js` |
| **フル機能 Markdown** | 共通 | — | — | — | — | ◎ `react-markdown` / `marked` + `remark-gfm` |
| **動画 / 音声再生** | 共通 | ◎ `<video>` / `<audio>` | — | — | — | ○ `Video.js` / `Plyr` |
| **WebView 埋め込み** | Desktop 主流 | ◎ `<iframe>` | — | — | — | — |

#### 詳細評価と Slint `1.19.1` 実装指針（A-6）

| 項目 | 頻度・代表例 | Slint `1.19.1` 現状（一次根拠） | Slint + Rust 実装方針・難易度 | パフォーマンス評価 | 使いやすい UI（IME・キーボード・AccessKit・Web→Desktop） |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **チャート（折れ線・棒・円・スパークライン）** | **A**（ダッシュボード, システムモニタ, 金融・分析ツール） | 未搭載。 | **軽量・インタラクティブ**: `Path` + `Rectangle` で折れ線/棒/スパークラインを純 `.slint` 描画（**難易度: 中**）。**高密度/統計**: Rust `plotters` クレートで `SharedPixelBuffer` へ描画し `Image` 表示（**難易度: 中**）。 | `Path` 描画は Skia/FemtoVG で滑らか。数万点プロットは間引き（LTTB 等）または `plotters` ラスタ出力で負荷一定化。 | ホバーツールチップで厳密値を表示、色だけでなく線種・パターンでも区別。バイナリサイズ増は `Path` 実装ならほぼゼロ。 |
| **フル機能 Markdown レンダリング** | **A**（ドキュメントビューア, ナレッジベース, AI チャット, Release Notes） | `StyledText` + `@markdown(...)` はインライン装飾とリストのみ。**見出し・画像・表・引用・コードブロック・水平線等は未対応**（`builtin_elements.rs` L1352–1361 明記）。 | Rust 側で `pulldown-cmark` により Markdown をブロック列（Heading / Paragraph [`StyledText`] / CodeBlock / Quote / Table / Rule / List）へ変換し、`ListView` で描画。**難易度: 中** | ブロック単位で `ListView` 仮想化すれば長文ドキュメントも高速。`pulldown-cmark` は軽量でバイナリ増も小さい。 | コードブロックのコピーボタン、リンククリック時の OS ブラウザ起動、テキスト選択のしやすさを確保。 |
| **動画 / 音声再生** | **C**（メディアプレイヤー, 動画編集, プレビュー） | 未搭載（Slint 1.19 で GIF/PNG/WebP アニメ画像のみ対応）。 | Rust 側で `gstreamer` / `ffmpeg-next`（音声のみなら `rodio`）によりデコードし、フレームを `Image` / GPU テクスチャへ供給。**難易度: 高** | CPU コピーを避けるゼロコピー GPU テクスチャ連携が重要。外部ネイティブライブラリ依存で配布サイズ・構築難度が大きく増加。 | スペースで再生/一時停止、シークバーのキーボード操作、音量ミュート対応。 |
| **WebView 埋め込み** | **C**（OAuth ログイン, 既存 Web 資産統合, HTML メール表示） | 未搭載。 | OS ブラウザ起動（`open` クレート）で代替できる場合はそれが最良。どうしても埋め込みが必要な場合のみ `wry`（Win11 WebView2 / Linux WebKitGTK）の別ウィンドウまたは子ウィンドウ統合を検討。**難易度: 高** | WebView 起動だけで RSS 数十〜百 MB 増加し、Slint の軽量性を大きく損なう。 | Wayland では子ウィンドウ埋め込みの座標同期が困難（Phase 1 調査知見）。極力ネイティブ Slint UI または外部ブラウザ連携を優先すべき。 |

---

## 4. カテゴリ A 総括（Slint `1.19.1` の強み・主要ギャップ・外部クレート判断基準）

1. **Slint `1.19.1` で既に揃っている重要基盤（過小評価しないこと）**:
   - `FlexboxLayout`（折り返し）、`DragArea`/`DropArea`（アプリ内 D&D）、`KeyBinding`（宣言的ショートカット）、`WindowMoveArea`+`no-frame`+`resize-border-width`（CSD 基盤）、`BackdropBlur`、`Tooltip`、`StyledText`（インライン Markdown）、`ListView`（高速仮想化）、`SystemTrayIcon`、`Reduced Motion` 自動追従。
2. **実用デスクトップアプリで最もギャップが大きい領域（優先構築対象）**:
   - **構造データ**: `TreeView`、`TreeTable`、高機能 `DataGrid`（インライン編集・フィルタ・複数選択・固定列）。
   - **シェル・ナビゲーション**: 折りたたみ `NavigationView`、動的 `TabView`（閉じる・追加・並替え）、リサイズ可能 `SplitView`、`BreadcrumbBar`。
   - **フィードバック・オーバーレイ**: `InfoBar`、`Toast`/`Snackbar`、境界クランプ/フリップ付き `Popover`、`Drawer`/`Sheet`、`Accordion`。
   - **高度入力**: `AutoSuggestBox`、`TagInput`、`ColorPicker`、`RangeSlider`、`SegmentedControl`。
3. **外部クレート導入の判断基準（バイナリサイズ・保守性の規律）**:
   - **純 `.slint` + 標準 Rust で組むべき領域**: シェル、`SplitView`、`TreeView`（フラット化 Model）、`DataGrid`、`Toast`/`InfoBar`/`Drawer`/`Accordion`/`Popover`、`RangeSlider`、`SegmentedControl`、`ColorPicker`、軽量チャート（`Path`）。→ バイナリ肥大ゼロ、テーマ・AccessKit 統合が綺麗。
   - **軽量 Rust クレート活用が妥当な領域**: フル Markdown パース（`pulldown-cmark`）、ファジー検索（`nucleo-matcher` 等）、日付暦計算（必要時）、シンタックスハイライト表示（`syntect` 等）。
   - **慎重にスコープ外・別検討とすべき領域**: WebView 埋め込み、動画デコード、本格 IDE 級コードエディタ（LSP/Tree-sitter + 独自 IME 統合）。

---

## 5. Phase 4-2 以降の実機確認項目

- [ ] `DragArea` / `DropArea` の Kubuntu 26 LTS（KDE Wayland）および Windows 11 での実機挙動確認（アプリ内並替え・Kanban 移動、および OS 外部ファイルドロップの可否再検証）
- [ ] `Window.no-frame` + `resize-border-width` + `WindowMoveArea` の KDE Wayland（SSD vs CSD）および Windows 11（Snap Layouts 含む）での実機検証
- [ ] `backdrop-blur` の Skia / FemtoVG / Software 各レンダラでの描画結果・FPS・GPU/CPU 負荷計測
- [ ] `PopupWindow` vs ウィンドウ内オーバーレイ `Popover` の Wayland フォーカス喪失・画面端フリップ挙動比較
- [ ] `AutoSuggestBox`・`TagInput`・`DataGrid` インライン編集での日本語 IME（Fcitx5/IBus・MS-IME）変換確定 `Enter` 競合テスト
- [ ] 自前 `TreeView` / `DataGrid` / `TabView` / `Accordion` の AccessKit → AT-SPI2（Linux）/ UIA（Windows 11）公開ツリー確認

---

## 6. 参考情報

| ソース | URL | 種別 | 確認日 |
| :--- | :--- | :--- | :--- |
| Slint 公式ドキュメント（Built-in Elements / `std-widgets.slint`） | https://docs.slint.dev/ | 公式ドキュメント | 2026-11-30 |
| Slint `1.19.1` 一次コード（`i-slint-compiler-1.19.1/builtin_elements.rs`, `widgets/fluent/std-widgets.slint`, `i-slint-core-1.19.1/data_transfer/mod.rs`, `i-slint-backend-winit-1.19.1/`） | https://github.com/slint-ui/slint | 一次コード | 2026-11-30 |
| WinUI 3 Controls Documentation / Windows Community Toolkit | https://learn.microsoft.com/en-us/windows/apps/design/controls/ | 公式ドキュメント | 2026-11-30 |
| Qt 6 Widgets / Qt Quick Controls Reference | https://doc.qt.io/qt-6/ | 公式ドキュメント | 2026-11-30 |
| GTK 4 / Libadwaita API Documentation | https://docs.gtk.org/ | 公式ドキュメント | 2026-11-30 |
| KDE Kirigami 6 / KDE Developer Documentation | https://develop.kde.org/ | 公式ドキュメント | 2026-11-30 |
| Avalonia UI Documentation | https://docs.avaloniaui.net/ | 公式ドキュメント | 2026-11-30 |
| Flutter Material / Desktop Widgets API | https://api.flutter.dev/ | 公式ドキュメント | 2026-11-30 |
| MDN Web Docs（`<dialog>`, Popover API, CSS Anchor Positioning, Container Queries） | https://developer.mozilla.org/ | 公式仕様・解説 | 2026-11-30 |
| Material UI (MUI / MUI X) Documentation | https://mui.com/ | 公式ドキュメント | 2026-11-30 |
| Fluent UI React v9 Documentation | https://react.fluentui.dev/ | 公式ドキュメント | 2026-11-30 |
| Ant Design Components Overview | https://ant.design/components/overview/ | 公式ドキュメント | 2026-11-30 |
| shadcn/ui Components | https://ui.shadcn.com/ | 公式ドキュメント | 2026-11-30 |
| TanStack Table Documentation | https://tanstack.com/table/ | 公式ドキュメント | 2026-11-30 |
