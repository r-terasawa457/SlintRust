---
title: "Phase 4-2 拡張 UI キット・実用 UI ショーケース実装ロードマップ"
status: verified
last_updated: "2026-11-30"
slint_version: "1.19.1"
platforms: ["windows-11", "linux-kubuntu-26"]
tags: ["ui-ux", "roadmap", "architecture", "ui-kit", "showcase"]
---

# Phase 4-2 拡張 UI キット・実用 UI ショーケース実装ロードマップ

本ドキュメントは、Phase 4-1 の徹底調査（[component-gap-matrix.md](component-gap-matrix.md) / [practical-ui-patterns-catalog.md](practical-ui-patterns-catalog.md)）の結果に基づき、**Phase 4-2 で実装する再利用 UI コンポーネント群（`crates/ui-kit`）および実用 UI ショーケースアプリ（`apps/ui-showcase`）の優先順位（Tier 1〜3）・アーキテクチャ・検証基準**を定義する設計ロードマップである。

---

## 1. 目的と前提制約

1. **既存資産の不変性**:
   - Phase 2 の `apps/ui-gallery`（Slint 標準ウィジェット見本市）および Phase 3 の `apps/desktop-patterns`（実践デスクトップアーキテクチャ検証）は変更せず、独立した新規クレート・アプリとして構築する。
2. **再利用性の重視**:
   - 今後実アプリケーションを開発する際にそのまま転用できるよう、汎用 UI コンポーネント（`.slint`）および Rust 側モデル・状態制御（`TreeModel`、`FilterSortTableModel`、`CommandRegistry`、`ToastManager`、`UndoStack` 等）を **`crates/ui-kit`** として切り出す。
3. **ライセンス・帰属表示**:
   - 本リポジトリのオリジナルコードは **MIT License** とし、`apps/ui-showcase` 内の About / Info セクションには Slint Royalty-Free License 準拠の **`AboutSlint`** ウィジェットを組み込む。
4. **プロジェクト最優先の 2 大軸**:
   - すべてのコンポーネント・デモにおいて **「パフォーマンス最適化（仮想化・メモリ・バイナリサイズ・描画負荷）」** と **「使いやすい UI（日本語 IME・キーボード操作・HiDPI・Light/Dark・AccessKit）」** を実装・実測する。

---

## 2. 優先順位付け基準（スコアリング軸）

Phase 4-1 で抽出した全 50 項目超のコンポーネント・パターンから、以下 4 軸の総合評価により Tier 1〜3 を選定した。

| 評価軸 | 重み | 観点 |
| :--- | :--- | :--- |
| **実用使用頻度** | 高 | カテゴリ A / B での頻度ランク（`S` / `A` を最優先） |
| **デスクトップ実用インパクト** | 高 | Windows 11 / Kubuntu 26 LTS の実用アプリで「ないと困る」度合い |
| **Slint 固有課題の検証価値** | 中 | 仮想化、IME 競合、D&D、AccessKit、Wayland 制約、Reduced Motion 等の重要知見が得られるか |
| **実装コスト対効果・軽量性** | 中 | 純 `.slint` + 軽量 Rust で完結し、バイナリ肥大・外部ネイティブ依存を避けられるか |

---

## 3. Tier 1 / Tier 2 / Tier 3 選定マトリクス

### Tier 1（Phase 4-2 コア必須実装）

実用デスクトップアプリの骨格と日常操作の 8 割以上をカバーする最優先群。

| グループ | コンポーネント / パターン | 参照 | 実装方式 | 主な検証観点 | 工数目安 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **シェル＆ナビ** | 折りたたみ `NavigationRail` + Activity Bar + 3 ペイン Resizable `SplitView` + ボトムパネル | A-1, A-5, B-2 | 純 `.slint` + 比率状態保存 | 幅連動レスポンシブ、リサイズ追従、フォーカス移動 | 中 |
| | 動的 `Multi-Tab Bar`（閉じる・追加・切替・ピン） | A-1 | `.slint` + Rust `VecModel` | `Ctrl+W`/`Ctrl+T`、`accessible-role: tab` | 低〜中 |
| | `BreadcrumbBar` + 多機能ステータスバー | A-1 | 純 `.slint` | 狭幅オーバーフロー収納、クリック導線 | 低 |
| **キーボード＆検索** | `Command Palette`（`Ctrl+K`） | B-1 | `.slint` オーバーレイ + Rust `CommandRegistry` | ファジー検索 < 1ms、IME 変換中 `Enter` 誤爆防止、フォーカス復帰 | 中 |
| | ショートカット一覧オーバーレイ（`?`） | B-1 | `CommandRegistry` 自動生成 | 入力中誤爆抑止、キーキャップ視認性 | 低 |
| | ファセット検索＆フィルタチップバー | B-1, A-2 | `FlexboxLayout` + Rust フィルタ | チップ折り返し、ヒット件数同期 | 低〜中 |
| **構造データ** | 仮想化 `TreeView` | A-2 | Rust フラット化 `TreeModel` + `ListView` | 10,000 ノード展開・折畳性能、`↑↓←→` 操作 | 中 |
| | 高機能 `DataGrid`（ソート・フィルタ・列リサイズ・複数選択・インライン編集） | A-2, A-5 | `ListView` ベース独自実装 + Rust `FilterSortTableModel` | 10,000 行仮想化 FPS、Fluent 右端ズレ解消、IME セル確定、`Shift`/`Ctrl` 選択 | 高 |
| **拡張入力** | `AutoSuggestBox` / フィルタ付き `Combobox` | A-3 | `LineEdit` + オーバーレイ候補 + Rust 絞り込み | IME 変換確定と候補選択の分離、`↑↓` 操作 | 中 |
| | `TagInput` / `MultiSelect` | A-3 | `FlexboxLayout` + `TextInput` + チップ | 日本語 IME 確定タイミング、`Backspace` 削除 | 中 |
| | `SegmentedControl` / `RangeSlider` | A-3 | 純 `.slint` | 2 サム重なり制御、キーボード操作 | 低 |
| | `ColorPicker`（HSV + Hex + スウォッチ） | A-3 | `.slint` + Rust `SharedPixelBuffer` | Hue 変更時再生成コスト、コントラスト比表示 | 中 |
| | `Inline Edit`（クリック / `F2` 即編集） | B-1 | 純 `.slint` + 状態遷移 | `Enter` 確定 / `Esc` 戻し / IME 整合 | 低 |
| **フィードバック＆オーバーレイ** | `InfoBar`（4 重要度） | A-4 | 純 `.slint` | Light/Dark コントラスト、アイコン併記 | 低 |
| | `Toast` スタック（`Optimistic UI + Undo Toast` 含む） | A-4, B-3 | オーバーレイ + Rust `ToastManager` + `Timer` | フォーカス非奪取、自動消去一時停止、Undo 連動 | 中 |
| | 履歴付き `Notification Center` + `Sync Pill` | B-4 | `Drawer` / `Popover` + Rust リングバッファ | 未読 `Badge`、エラー詳細コピー、アイドル時 CPU 0% | 低〜中 |
| | `Drawer` / `Sheet` + `Accordion` / `Expander` | A-4, B-3 | 純 `.slint`（`edition: "1.19"` `if` 最適化） | フォーカストラップ、`Esc` 閉じ、`Space`/`Enter` 開閉 | 低〜中 |
| | 境界クランプ・自動フリップ付き `Popover` | A-4 | ウィンドウ内オーバーレイ座標計算 | 画面端フリップ、Wayland フォーカス安定性 | 中 |
| | `Badge` / `Avatar` | A-4 | 純 `.slint` | 視認性、アクセシビリティラベル | 低 |
| **状態＆D&D** | `Skeleton Loader` + `Empty State` | B-3 | 純 `.slint` | 完了時アンマウント（CPU リーク防止）、Reduced Motion 追従 | 低 |
| | ドラッグ並替えリスト（`DragArea` / `DropArea`） | A-5, B-3 | Slint 1.17+ D&D + Rust `VecModel` | Wayland 実機動作、ハンドル限定、キーボード代替 | 中 |

### Tier 2（Phase 4-2 拡張・プロフェッショナル用途検証枠）

Tier 1 完了後に実装し、プロ向けデスクトップアプリでの Slint 限界・実力を検証する群。

| コンポーネント / パターン | 参照 | 実装方式 | 主な検証観点 | 工数目安 |
| :--- | :--- | :--- | :--- | :--- |
| **`Kanban Board`（列間 D&D）** | B-2, A-5 | `ListView` 列群 + `DragArea`/`DropArea` + `UndoStack` | 列間移動の視覚フィードバック、キーボード移動代替 | 中 |
| **`PropertyGrid` / `Inspector`** | A-2 | 型付きプロパティモデル + `Accordion` カテゴリ | ラベル幅同期、型別デリゲート、`Tab` 移動順 | 中 |
| **リアルタイムログビューア（100,000 行）** | B-5 | Rust リングバッファ + `regex` + バッチ更新 + `ListView` | 10 万行仮想化 VmRSS・FPS、自動追従（tail）トグル | 中 |
| **`Diff Viewer`（左右／統合差分）** | B-2 | Rust `similar` クレート + 単一 `ListView` 同期行モデル | 左右同期ズレゼロ、`+`/`-` 記号併記、変更箇所ジャンプ | 中 |
| **軽量チャート（折れ線・棒・スパークライン）** | A-6 | 純 `.slint` `Path` + `Rectangle` + ホバー値表示 | バイナリ増ゼロ、Skia/FemtoVG 描画品質 | 中 |
| **カスタム CSD タイトルバー実験 + `backdrop-blur` 切替** | A-1, B-3 | `no-frame` + `WindowMoveArea` + `resize-border-width` + `backdrop-blur` | KDE Wayland CSD リサイズ挙動、レンダラ別 Blur 負荷 | 中 |
| **ブロック Markdown レンダラ** | A-6 | Rust `pulldown-cmark` + ブロック `ListView`（段落は `StyledText`） | 見出し・引用・コードブロック・表の描画性能 | 中 |
| **`Undo / Redo` コマンドスタック + `ShortcutRecorder`** | A-5, A-3 | Rust `UndoStack` + `FocusScope.capture-key-pressed` | 連続操作マージ、ショートカット競合検知 | 低〜中 |

### Tier 3（Phase 5 以降・スコープ外明確化）

本フェーズでは実装せず、必要になった実アプリ開発時に個別評価・採用する群。

| 対象 | 参照 | Phase 4-2 スコープ外とする理由 |
| :--- | :--- | :--- |
| 本格コードエディタ（Tree-sitter / LSP / 複数カーソル） | A-3 | 独自テキスト描画＋OS ネイティブ IME 統合のコストが極めて高い（編集は `TextEdit` を活用する方針） |
| ノードグラフエディタ / トラック型シーケンサ | B-5 | 特定専門ドメイン向けであり、汎用ショーケースの投資対効果が低い |
| 16 進バイナリビューア / 印刷プレビュー | B-5 | 専門用途特化（基本設計はカテゴリ B に記録済み） |
| 動画・音声再生（GStreamer / FFmpeg） | A-6 | 外部ネイティブライブラリ依存・配布サイズへの影響が大きい |
| WebView 埋め込み（`wry` 等） | A-6 | Wayland 子ウィンドウ制約と RSS 大幅増により Slint の軽量性と相反 |
| OS 外部ファイルドロップ | A-5 | Slint `1.19.1` の `i-slint-backend-winit` で未配線のため、将来版対応待ちまたは別途 `exp/` で検証 |

---

## 4. ワークスペース・クレートアーキテクチャ設計案

### 4.1 依存関係図

```mermaid
flowchart TD
    UIKit["crates/ui-kit (再利用 .slint + Rust Model/Controller)"]
    AppCore["crates/app-core (既存: 状態・設定・共通型)"]
    Showcase["apps/ui-showcase (Phase 4-2 新規ショーケースアプリ)"]
    Gallery["apps/ui-gallery (既存 Phase 2: 変更なし)"]
    Patterns["apps/desktop-patterns (既存 Phase 3: 変更なし)"]

    Showcase --> UIKit
    Showcase --> AppCore
    Patterns --> AppCore
```

### 4.2 ディレクトリ構成案

```text
crates/
  ui-kit/
    Cargo.toml                  # slint のみ（最小依存; pulldown-cmark / similar 等は optional feature）
    src/
      lib.rs                    # 公開モジュール再エクスポート
      tree_model.rs             # 階層→フラット仮想化 TreeModel
      table_model.rs            # Filter / Sort / MultiSelect / InlineEdit 対応 DataGrid モデル
      command_registry.rs       # Command Palette / '?' 一覧 / ショートカット一元管理
      toast_manager.rs          # Toast キュー・Undo 連携・Notification Center 履歴
      undo_stack.rs             # 汎用 Command / UndoStack
      log_buffer.rs             # Tier 2: 100k 行リングバッファ・レベル/正規表現フィルタ
      diff_model.rs             # Tier 2: Unified / Split 差分行モデル
      markdown_blocks.rs        # Tier 2: pulldown-cmark ブロック変換
    ui/
      tokens.slint              # Light/Dark 共通セマンティックトークン（Palette 連動）
      shell/                    # NavigationRail, SplitView, MultiTabBar, BreadcrumbBar, StatusBar
      data/                     # TreeView, DataGrid, PropertyGrid, DiffViewer, LogViewer
      inputs/                   # AutoSuggestBox, TagInput, ColorPicker, RangeSlider, SegmentedControl, InlineEdit
      overlays/                 # CommandPalette, ShortcutModal, ToastOverlay, Drawer, Popover, InfoBar, Accordion
      feedback/                 # Skeleton, EmptyState, Badge, Avatar, SyncPill, NotificationCenter
      dnd/                      # ReorderableList, KanbanBoard
      charts/                   # Sparkline, LineChart, BarChart (Tier 2)

apps/
  ui-showcase/
    Cargo.toml                  # ui-kit, app-core, slint, tokio, png（--snapshot 用）
    build.rs                    # crates/ui-kit/ui を include_path に追加
    src/
      main.rs                   # --snapshot / --bench / 通常起動のモード切替
      app.rs                    # AppState・デモデータ生成・コールバック配線
    ui/
      main.slint                # 統合ワークスペースシェル（Activity Bar + Sidebar + MultiTab + BottomPanel + StatusBar）
      views/                    # 各カテゴリ別デモビュー（Shell / Data / Inputs / Overlays / DnD / Pro Tools / About）
```

### 4.3 `apps/ui-showcase` の画面構成（統合ワークスペース型）

単なる部品の羅列ではなく、**アプリ自体が Tier 1 シェル（Activity Bar + 折りたたみサイドバー + 3 ペイン SplitView + Multi-Tab + ボトムログパネル + ステータスバー + `Ctrl+K` Command Palette + Toast/Notification Center）で動作する「ドッグフーディング型ショーケース」** とする。

1. **Workspace Overview（統合体験）**: 3 ペイン、動的タブ、パンくず、Sync Pill、Command Palette、Undo Toast を一体操作。
2. **Tree & DataGrid（構造データ）**: 10,000 ノード `TreeView` + 10,000 行 `DataGrid`（検索・フィルタチップ・列リサイズ・複数選択・インライン編集）。
3. **Advanced Inputs（高度入力）**: `AutoSuggestBox`、`TagInput`、`ColorPicker`、`RangeSlider`、`SegmentedControl`、`Inline Edit`、フォームバリデーション。
4. **Overlays & States（フィードバック＆状態）**: `InfoBar`、`Toast` + `Optimistic UI`、`Notification Center`、`Drawer`、`Popover`（画面端テスト）、`Accordion`、`Skeleton`、`Empty State`。
5. **Drag & Drop / Kanban（操作体験）**: ドラッグ並替えリスト + `Kanban Board`（列間移動 + Undo/Redo）。
6. **Pro & Data Viz（Tier 2 専門枠）**: 100,000 行リアルタイムログビューア、`Diff Viewer`、軽量チャート、`PropertyGrid`、Markdown ブロック表示、CSD/`backdrop-blur` 実験切替。
7. **About & Diagnostics**: `AboutSlint` 帰属表示、現在レンダラ・スケールファクタ・テーマ・FPS/メモリ情報。

---

## 5. Phase 4-2 サブフェーズ分割提案

実装と実機検証のフィードバックループを短く保つため、3 段階に分けて進めることを推奨する。

| サブフェーズ | スコープ | 主な成果物・チェックポイント |
| :--- | :--- | :--- |
| **Phase 4-2a（基盤・シェル・キーボード）** | `crates/ui-kit` 創設、`tokens.slint`、Activity Bar + NavigationRail + SplitView + MultiTab + Breadcrumb + StatusBar、`Command Palette` (`Ctrl+K`)、`?` 一覧、`apps/ui-showcase` 骨格、`--snapshot` 基盤 | Light/Dark オフスクリーン PNG 確認、`Ctrl+K` キーボード・IME 実機確認 |
| **Phase 4-2b（構造データ・高度入力）** | 仮想化 `TreeView`、高機能 `DataGrid`（10k 行）、ファセット検索チップ、`AutoSuggestBox`、`TagInput`、`ColorPicker`、`RangeSlider`、`SegmentedControl`、`Inline Edit` | 10,000 行ベンチマーク、IME セル編集/候補選択検証、AT-SPI2 確認 |
| **Phase 4-2c（オーバーレイ・D&D・Tier 2・総合検証）** | `InfoBar`、`Toast` + `Optimistic UI`、`Notification Center`、`Drawer`、`Popover`、`Accordion`、`Skeleton`、`Empty State`、ドラッグ並替えリスト + Tier 2 群（Kanban / LogViewer 100k / Diff / Chart / Inspector / Markdown / CSD 実験） | 全ビュー PNG 検証、Kubuntu Wayland 実機総合テスト、VmRSS・バイナリサイズ計測、結果ドキュメント化（`status: verified` 昇格） |

---

## 6. Phase 4-2 検証・受入基準

1. **視覚回帰テスト（オフスクリーン PNG）**:
   - `cargo run -p ui-showcase -- --snapshot _agents/working/snapshots-p4` により、全デモビューの Light / Dark 両テーマおよび狭幅（`900x700`）・通常幅（`1280x800`）スナップショットを出力し、文字切れ・ズレ・コントラスト不足がないことを確認。
2. **Kubuntu 26 LTS（KDE Wayland）実機操作検証**:
   - 日本語 IME（`Command Palette` / `AutoSuggestBox` / `TagInput` / `DataGrid` インライン編集 / `Inline Edit`）。
   - `DragArea` / `DropArea` のドラッグ並替え・Kanban 列間移動。
   - HiDPI 分数スケーリング・OS ダークモード自動追従・Reduced Motion 追従。
   - CSD（`no-frame` + `WindowMoveArea` + `resize-border-width`）および `backdrop-blur` の挙動確認。
3. **アクセシビリティ（AccessKit / AT-SPI2）検証**:
   - Phase 3-3 で確立した AT-SPI2 検査手順により、`TreeView`・`DataGrid`・`TabBar`・`Command Palette`・`Accordion` が適切なロールとラベルで公開されていることを確認。
4. **パフォーマンス・サイズ計測（`release-thin` / `release-small`）**:
   - 起動時間、アイドル時 VmRSS、10,000 行 `DataGrid` / 10,000 ノード `TreeView` / 100,000 行ログビューアのスクロール FPS・ピークメモリ（VmHWM）、バイナリサイズ増分を計測し、`docs/04-performance/` へ記録。
5. **Windows 11 持ち越し検証リスト**:
   - Win11 MS-IME、Snap Layouts（CSD 時）、Windows UIA（ナレーター）、4 レンダラ比較、システムトレイポップオーバー挙動を明確にリスト化して記録。
