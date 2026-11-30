---
title: "Phase 4-2 拡張 UI キット（crates/ui-kit）＆実用 UI ショーケース（apps/ui-showcase）実機・視覚・性能検証"
status: verified
last_updated: "2026-11-30"
slint_version: "1.19.1"
platforms: ["linux-kubuntu-26"]
tags: ["ui-ux", "ui-kit", "showcase", "performance", "visual-testing", "wayland", "dnd"]
---

# Phase 4-2 拡張 UI キット（`crates/ui-kit`）＆実用 UI ショーケース（`apps/ui-showcase`）検証記録

Phase 4-1 のギャップ分析・実用 UI パターンカタログおよび [phase4-showcase-roadmap.md](phase4-showcase-roadmap.md) に基づき、再利用 UI ライブラリ **`crates/ui-kit`** とドッグフーディング型統合ワークスペースアプリ **`apps/ui-showcase`** を実装し、オフスクリーン PNG 視覚検証・10,000〜100,000 行ベンチマーク・`release-thin` バイナリサイズ計測を実施した結果を記録する。

---

## 1. 実装全体像とアーキテクチャ要点

- **既存資産の不変性**: Phase 2 `apps/ui-gallery`・Phase 3 `apps/desktop-patterns`・`crates/app-core` は無変更のまま、ワークスペースへ新規 2 クレート（`crates/ui-kit` / `apps/ui-showcase`）を追加した。
- **ゼロ外部依存の純 Rust コアロジック（`crates/ui-kit/src/`）**:
  - `crates/ui-kit` 自体は **外部クレート依存ゼロ（標準ライブラリのみ）** とし、ユニットテスト 24 件を 0.1 秒で実行可能にした。
  - `.slint` コンポーネントライブラリ（`crates/ui-kit/ui/index.slint`）は `slint-build` 1.19 の `CompilerConfiguration::new().with_edition((1, 19)).with_library_paths(...)` により `@ui-kit` としてクリーンにインポートする設計を採用。
- **ゼロコピー仮想化 `slint::Model` パターン（`apps/ui-showcase/src/models.rs`）**:
  - 10,000 ノード `TreeView`・10,000 行 `DataGrid`・100,000 行 `LogViewer` に対し、全行を `VecModel` へ複製するのではなく、Rust 状態構造体を直接参照するカスタム `slint::Model`（`LiveTreeModel` / `LiveDataGridModel` / `LiveLogModel`）＋ `ModelNotify` を実装。可視行のみをオンデマンド生成することでフィルタ・ソート・選択更新を 1ms 未満に抑えた。
- **ライセンス・帰属表示**: `apps/ui-showcase` の `About & Licensing` セクションに `AboutSlint` ウィジェットを組み込み、MIT License＋Slint Royalty-Free License 要件を満たした。

---

## 2. 実装済みコンポーネント一覧（全 7 セクション LIVE）

| カテゴリ | `crates/ui-kit` コンポーネント（`.slint`） | 対応 Rust モデル（`crates/ui-kit/src/`） | 主な検証ポイント |
| :--- | :--- | :--- | :--- |
| **シェル＆ナビ** | `ActivityBar`, `NavigationRail`, `VerticalSplitHandle`, `HorizontalSplitHandle`, `MultiTabBar`, `BreadcrumbBar`, `StatusBar` | `shell_state.rs`, `tab_manager.rs` | 3 ペイン＋ボトムログ、幅連動レスポンシブ（Compact/Medium/Wide）、ピン留めタブ保護 |
| **キーボード＆検索** | `CommandPalette` (`Ctrl+K`), `ShortcutOverlay` (`?`) | `command_registry.rs` | Slint `1.19` `KeyBinding`（`@keys(Control + K)` 等）、日英キーワード検索＋MRU 優先 |
| **構造データ** | `TreeView`, `DataGrid`, `FacetFilterBar` | `tree_model.rs`, `table_model.rs` | 10,000 ノードフラット化、10,000 行ファセット検索・ソート・列リサイズ・複数選択・インライン編集・右端 0px ズレ |
| **高度入力** | `AutoSuggestBox`, `TagInput`, `SegmentedControl`, `RangeSlider`, `ColorPicker`, `InlineEdit` | `color_picker.rs` | `FlexboxLayout` チップ折り返し、IME 安全 Enter 制御、HSV 2D 平面 RGB8 生成＋WCAG 2.1 コントラスト比 |
| **オーバーレイ＆状態** | `InfoBar`, `ToastOverlay`, `Drawer`, `AnchoredPopover`, `AccordionItem`, `SkeletonLoader`, `EmptyState`, `StatusBadge`, `Avatar`, `SyncPill` | `toast_manager.rs` | Optimistic UI + Undo Toast、履歴 100 件 Notification Center、画面端自動フリップ、非表示時 CPU 0% |
| **D&D＆履歴** | `ReorderableList`, `KanbanBoard` | `kanban_state.rs`, `undo_stack.rs` | Slint 1.17+ `DragArea`/`DropArea` + `DataTransfer`（`pure callback` 要件確認）、キーボード代替ボタン、`UndoStack` |
| **Tier 2 プロ枠** | `LogViewer` (100k), `DiffViewer` (Unified/Split), `PropertyGrid`, `MiniBarChart`, `SparklineCard` + `backdrop-blur` / `StyledText` 実験 | `pro_models.rs` | 100,000 行仮想化、純 Rust LCS 行差分、外部クレートゼロの軽量チャート・型付きプロパティ編集 |

---

## 3. パフォーマンス・バイナリサイズ実測（Kubuntu 26.04 LTS / `release-thin`）

### 3.1 リリースバイナリサイズ
- ビルドコマンド: `cargo build --profile release-thin -p ui-showcase`（`lto = "thin"`, `strip = true`、デフォルト機能：Skia + FemtoVG + Software + Winit）
- 実測サイズ: **`31 MB`**（`target/release-thin/ui-showcase`）
  - 30 以上の拡張 UI コンポーネントと 7 つの統合デモビューを含みつつ、外部チャート・Diff・色変換クレートをゼロに抑えたため、Phase 3-1 基準の Slint デフォルトビルド帯に収まった。

### 3.2 データ・モデル処理ベンチマーク（`./target/release-thin/ui-showcase --bench`）

| 計測項目 | 実測値（`release-thin`） | 備考 |
| :--- | :--- | :--- |
| **10,000 ノード `TreeView` 生成** | `3.215 ms` | 階層構築＋初期可視フラット化 |
| **10,000 ノード `TreeView` 全展開フラット化** | `1.208 ms` | 可視 10,000 行再構築 |
| **10,000 ノード `TreeView` 検索フィルタ** | `1.012 ms` | 祖先チェーン保持・自動展開（102 件ヒット） |
| **10,000 行 `DataGrid` 生成** | `4.033 ms` | 日本語＋英語レコード生成 |
| **10,000 行 `DataGrid` ファセット複合フィルタ＋数値ソート** | **`0.537 ms`** | 60fps 予算（16.6ms）の約 3% で完了（833 件表示） |
| **64×64 HSV 2D 平面 RGB8 生成** | **`174 µs`** | Hue 変更時のみ再生成（12,288 bytes） |
| **100,000 行 `LogViewer` 生成** | `61.889 ms` | 10 万件メモリ構築 |
| **100,000 行 `LogViewer` ERROR レベルフィルタ** | **`0.934 ms`** | 10 万行走査＋可視インデックス再構築（4,348 件表示） |
| **LCS Diff 計算（サンプル前後差分）** | **`32 µs`** | Unified / Split 同時生成（`+9 / -9`） |

---

## 4. オフスクリーン PNG 視覚検証（全 16 枚）と発見・修正した Slint 1.19 実装知見

`cargo run -p ui-showcase -- --snapshot _agents/working/snapshots-p4c` により全 16 枚（Light/Dark・通常幅 `1280x800`・狭幅 `900x700`）を生成し、全ビューを目視検証した。

### 視覚検証と実装を通じて得られた Slint `1.19.1` 固有の実践知見
1. **`Tooltip.text` の型厳格化**: `Tooltip.text` は `styled-text` 型のため、文字列バインディングは `@markdown("\{...}")` で明示変換が必要。
2. **`@children` と条件要素（`if`）の制約**: `@children` スロットは `if` 条件ブロック内に直接配置できない（`Popover` / `AccordionItem` では `visible` と `height: expanded ? content.preferred-height : 0px` 制御を採用）。
3. **`DragArea.data` と `pure callback`・子 `TouchArea` による `GrabMouse` 確立（実機報告＋一次コード検証）**:
   - `DragArea` の `data` バインディングから呼ぶペイロード生成コールバックは `pure callback` 宣言が必須。
   - `i-slint-core-1.19.1/items/drag_n_drop.rs` の仕様上、`DragArea` 自身は `MouseEvent::Pressed` で `EventAccepted`（grab なし）を返すため、**子要素として `TouchArea`（`GrabMouse` を返す）を内包し、かつ十分な面積（行全体／カード全体）を覆う構造**にしないと、ドラッグ閾値（`8px`）移動前にポインタが領域外へ出た時点で `MouseEvent::Exit` → キャンセルが起きてドラッグが開始されない。
   - また Rust 側では `DataTransfer` を返す `on_make_*_payload` コールバックをモデル同期（`set_vec`）より**先に登録**する必要がある（未登録時に空の `DataTransfer` が評価されると `is_empty() == true` となりドラッグが無効化される）。
   - 修正後、`i-slint-backend-testing` (`1.19.1`) + `ElementHandle` を用いた UI 自動操作テスト（`ui_tests::ui_06_dnd_reorderable_list_kanban_and_undo_redo`）により、`ReorderableList` の行並替えと `KanbanBoard` の列間移動＋`UndoStack` 記録が確実に動作することを自動検証済み。
4. **`edition: "1.19"` の Binding Loop 防止**: ルート幅（`root.width`）に応じてレスポンシブ表示を切り替える場合、最上位レイアウトに `x: 0px; y: 0px; width: 100%; height: 100%;` を明示して親サイズ計算から切り離すことで binding loop 警告を完全に解消できた。
5. **PNG 目視検証で早期発見・即修正した 3 件のレイアウト不具合**:
   - `InputsView` の `TagInput` カードが隣接カード高さで間延びしていた点 → `InputCard` 内 `VerticalLayout` に `alignment: start` を追加し解消。
   - `DiffViewer` Split モードで左右ペインがテキスト長により中央線ズレしていた点 → 左右ペインを `width: (parent.width - 1px) / 2; clip: true;` 固定にして完全垂直整列を実現。
   - `SparklineCard` 内の棒が `HorizontalLayout` の `y:` 指定競合で見えなくなっていた点 → 各棒を `VerticalLayout { alignment: end; }` で包んで修正。
6. **豆腐（□）グリフゼロ確認**: 絵文字を避け基本 Unicode 記号（`▸`, `▾`, `▲`, `▼`, `×`, `+`, `✓`, `•`, `★`, `←`, `→`, `↑`, `↓`, `⋮`）へ統一した結果、全 16 枚で文字化け・グリフ欠けゼロを確認。

### 4.1 全 7 セクション網羅 UI 自動操作テスト（`i-slint-backend-testing` + `ElementHandle`）

`apps/ui-showcase` の `[dev-dependencies]` へ `i-slint-backend-testing = "1.19.1"` を追加し、`build.rs` で `PROFILE == "debug"` のみ `with_debug_info(true)` を有効化（リリースバイナリへのサイズ増加ゼロ）したうえで、全 7 セクションの実操作イベント（クリック・ダブルクリック・ドラッグ・キー入力・ショートカット）を検証する 7 スイート（`apps/ui-showcase/src/ui_tests.rs`: `ui_01`〜`ui_07`）を実装し、**7 / 7 PASS（ワークスペース全体 50 / 50 PASS）** を確認した。

- **検証対象**:
  - `ui_01`: ActivityBar・NavigationRail・MultiTabBar・BreadcrumbBar・3 種 SplitHandle ドラッグ・Inspector テーマ/Switch・Bottom Log・StatusBar・Compact/Wide レスポンシブ・`AboutSlint`
  - `ui_02`: `Ctrl+B/J/T/W/K`・`CommandPalette` 日本語検索＋`↑↓`/`Return`/`Escape`/背景クリック・`?` `ShortcutOverlay`
  - `ui_03`: `TreeView`（展開/折畳・シェブロン・検索・10k モード・矢印キー）・`FacetFilterBar`・10k `DataGrid`（ソート・列リサイズ・選択・ダブルクリックインライン編集）
  - `ui_04`: `AutoSuggestBox`・`TagInput`・`SegmentedControl`・`RangeSlider`・`InlineEdit`（`Return` 確定＋`Escape` キャンセル）・`ColorPicker`（SV 平面・Hue・Hex 入力）
  - `ui_05`: `InfoBar` 閉じる/アクション・Notification `Drawer`・`ToastOverlay`＋Undo アクション・`SyncPill`・`AnchoredPopover` 下配置＋下端自動フリップ・`AccordionItem`・`SkeletonLoader`/`EmptyState`
  - `ui_06`: `ReorderableList`（D&D 並替え・`↑↓`・Optimistic Delete＋Undo 復元）・`KanbanBoard`（D&D 列間移動・`→`・Undo/Redo）
  - `ui_07`: 100k `LogViewer`（レベル/検索/`+50` 追記）・`DiffViewer`（Unified/Split）・`PropertyGrid`（bool/number/enum/text 4 型）・`backdrop-blur` `Switch`＋`StyledText`
- **自動操作テストで発見・即修正した実 UI 不具合 4 件**:
  1. **`DataGrid` / `TreeView` のダブルクリック不発（`models.rs` / `controller.rs`）**: 行選択時に `ModelNotify::reset()` を呼んでいたため、ダブルクリック 1 回目で `ListView` が行 `TouchArea` を破棄・再生成してしまい 2 回目の `double-clicked` が発火しなかった。`notify_row_changed(row)` を導入し変更行のみインプレース更新するよう修正。
  2. **`DataGrid` インライン `LineEdit` の `Return` 確定後に編集モードが解除されない問題（`data_grid.slint`）**: `accepted(val)` 内で `commit-inline-edit`（内部で `notify_reset()`）を先に呼ぶと後続の `root.editing-row-id = -1;` が効かなくなっていた。`editing-row-id = -1` を先に実行する順序へ修正。
  3. **`OverlaysView` の `InfoBar` クローズボタン見切れ（`overlays_view.slint`）**: `ScrollView > VerticalLayout` に `width: parent.visible-width;` が無く、Inspector 表示時に右端 `InfoBar` の `×` ボタンがビューポート外へ見切れていた点を修正。
  4. **`OverlaysView` の `"空状態OFF"` ボタンはみ出し（`overlays_view.slint`）**: Skeleton/EmptyState カード見出し `Text` に `horizontal-stretch: 1; overflow: elide;` が無く、右端ボタンが右 Inspector 裏へ押し出されていた点を修正。

---

## 5. Kubuntu 26.04 LTS（KDE Wayland）実機ランタイム・描画・AT-SPI2 検証

`apps/ui-showcase` にオプショナルレンダラ feature（`skia` / `wgpu`）と実機計測フック（`--perf-probe`, `--section`, `--pro-sub-tab`, `--blur`, `--redraw-frames`, `--auto-exit-ms`）を追加し、Kubuntu 26.04 LTS（KDE Wayland / 115% HiDPI `1472×920` 物理 / `1280×800` 論理）実機で計測した。

### 5.1 4 レンダラ実機比較（`release-thin` + `--features skia,wgpu`、バイナリ `42.10 MiB`）

| レンダラ (`SLINT_BACKEND`) | `window_new` | `first_frame` | `first_tick` | 安定 `VmRSS` | 最大 `VmHWM` | 備考 |
| :--- | ---: | ---: | ---: | ---: | ---: | :--- |
| **`winit-femtovg`** (OpenGL) | `31.9 ms` | **`159.5 ms`** | `63.8 ms` | `144.8 MiB` | `144.8 MiB` | 最速初回フレーム・最軽量 GPU RSS |
| **`winit-femtovg-wgpu`** (Vulkan) | `69.6 ms` | `201.1 ms` | `101.4 ms` | `145.4 MiB` | `154.6 MiB` | 純 Rust Vulkan 経路・初期化のみやや重め |
| **`winit-skia`** (OpenGL Ganesh) | `40.0 ms` | `226.5 ms` | `71.6 ms` | `146.7 MiB` | `158.3 MiB` | 初回シェーダ/パイプライン構築分が上乗せ |
| **`winit-software`** (CPU) | `39.6 ms` | `n/a`（Notifier 非対応） | `70.8 ms` | **`72.3 MiB`** | **`82.1 MiB`** | GPU レンダラの**約半分**の省メモリ |

### 5.2 `backdrop-blur`（`14px`）の一次コード仕様と実機 60 フレーム描画比較

Slint `1.19.1` のレンダラ一次コード（`i-slint-renderer-femtovg-1.19.1/itemrenderer.rs`, `wgpu.rs`, `i-slint-renderer-skia-1.19.1/itemrenderer.rs`）および実機計測（`--section pro --pro-sub-tab 3 --redraw-frames 60`）により、以下を確認した。

- **一次コード対応状況**: **FemtoVG（OpenGL / WGPU）**および **Skia** の両方で `draw_backdrop_blur` が実装済み（`cache_rendering_hint` 配下での注意点もソースに明記）。**Software レンダラ**は未実装で半透明背景フォールバック。

| レンダラ | `backdrop-blur` | 初回フレーム | 描画中央値 (`render_median`) | 描画 P95 | 実効 FPS（60Hz VSync） | 安定 `VmRSS` |
| :--- | :---: | ---: | ---: | ---: | ---: | ---: |
| **`winit-femtovg`** | **ON (14px)** | `201.7 ms` | **`2.59 ms`** | `2.95 ms` | **`60.11 FPS`** | `145.2 MiB` |
| `winit-femtovg` | OFF | `154.4 ms` | `2.57 ms` | `3.26 ms` | `59.99 FPS` | `145.3 MiB` |
| **`winit-femtovg-wgpu`** | **ON (14px)** | `190.7 ms` | **`3.43 ms`** | `3.73 ms` | **`59.87 FPS`** | `146.6 MiB` |
| `winit-femtovg-wgpu` | OFF | `186.8 ms` | `3.47 ms` | `4.61 ms` | `60.18 FPS` | `145.9 MiB` |
| **`winit-skia`** | **ON (14px)** | `211.8 ms` | **`3.63 ms`** | `4.08 ms` | **`60.04 FPS`** | `148.1 MiB` |
| `winit-skia` | OFF | `158.3 ms` | `3.14 ms` | `3.54 ms` | `60.03 FPS` | `149.4 MiB` |
| **`winit-software`** | ON / OFF | `n/a` | `n/a` | `n/a` | 半透明フォールバック | `72.6 MiB` / `72.8 MiB` |

- **結論**: Kubuntu 26.04 Wayland（115% HiDPI `1472×920`）環境において、GPU 3 レンダラすべてで `backdrop-blur: 14px` 有効時も **フレーム描画時間 `2.59〜3.63 ms`（16.6 ms 予算の 16〜22%）** に収まり、完全な 60 FPS を維持した。

### 5.3 `apps/ui-showcase` AT-SPI2 アクセシビリティツリー実機検証

`org.a11y.Status.IsEnabled` を安全に復元するスクリプト（`_agents/working/run_showcase_atspi.sh`）と `gi.repository.Atspi` を用いて、主要 5 セクションを実機検査した。

- **`IsEnabled=false`（通常時）**: AT-SPI2 登録ゼロ（`accesskit_unix 0.24.1` の遅延初期化によりゼロオーバーヘッドを確認）。
- **`IsEnabled=true`（スクリーンリーダー有効相当）**:

| セクション | ダンプノード数 | 主な検出 Role 分布 | 観察ポイント |
| :--- | ---: | :--- | :--- |
| `workspace` | `110` | `page tab`: 10, `button`: 20, `list box`: 1, `toggle button`: 2, `label`: 75 | ActivityBar の `page tab`・ナビ `button`・`actions=['click']` が正常露出 |
| `data`（10k 表＋Tree） | `251`（上限） | `list box`: 3, `list item`: 25, `entry`: 2, `button`: 14, `page tab`: 10 | **10,000 行あっても仮想化により可視デリゲートのみ公開**されツリー爆発なし |
| `inputs` | `110` | `entry`: 3, `image`: 2（HSV 平面/Hue バー）, `button`: 11, `page tab`: 13 | 入力欄・補完・色選択要素が正常露出 |
| `dnd` | `110` | `button`: 13, `page tab`: 11, `label`: 84 | キーボード代替操作ボタン（`↑`/`↓`/`→`/Undo/Redo）がすべて `focusable` 露出 |
| `pro`（100k ログ） | `177` | `list box`: 2, `entry`: 1, `toggle button`: 3, `button`: 16, `page tab`: 15 | **100,000 行ログでも AT-SPI2 ノード数は 177** に抑制 |

- **実機で発見したアクセシビリティ改善ポイント（Phase 6 で解消済み）**: 右 Inspector の `Switch`（`toggle button`）が横の `Text` と独立しているため `name=''` で露出していた課題に対し、Phase 6 で 3 つの `Switch` すべてに明示的な `accessible-label`（`"左サイドバー表示切替"` 等）を付与し、自動テスト `ui_09_inspector_switches_have_accessible_labels` で検証済み。

---

## 6. 今後の実機確認項目（Kubuntu 26.04 完了 / Windows 11 持ち越し）

- [x] `backdrop-blur` サーフェス（`Pro Tools` → `Blur & MD`）の Skia / FemtoVG / WGPU 実機描画と FPS 確認（上記 5.2 完了）
- [x] `apps/ui-showcase` の AT-SPI2（Linux）でのアクセシビリティツリー確認（上記 5.3 完了・Inspector `Switch` の `accessible-label` も Phase 6 で付与済み）
- [x] Kubuntu 26 LTS（KDE Wayland）実機ウィンドウでの `DragArea` / `DropArea` ドラッグ並替え・Kanban 列間移動の対話操作感確認（Phase 6 で `ReorderableList` の「ここに挿入」インジケーターバー、`KanbanBoard` のドロップ先プレビューカード、およびネイティブ `DragArea.drag-image` プレビューも追加実装済み）
- [x] `Command Palette` / `AutoSuggestBox` / `TagInput` / `DataGrid` インライン編集での Fcitx5（Linux Wayland `text-input-v3`）変換確定 `Enter` 対話確認（**すべて問題なし・誤送信なし**）
- [ ] Windows 11 実機での MS-IME 変換確定 `Enter`・4 レンダラ挙動・Windows UIA / ナレーター確認（CI 上の MSVC ビルド・全 51 テスト・`release-thin` `.exe` `24.01 MiB` は確認済み）
