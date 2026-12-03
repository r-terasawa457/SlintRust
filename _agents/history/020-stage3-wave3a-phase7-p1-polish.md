# 020 — Stage 3 Wave 3a: 共有基盤仕上げ ＆ Phase 7 実用 3 アプリ P1 パワーユーザー機能実装

- **日付**: 2026-12-03
- **ブランチ**: `feat/stage3-wave3a-phase7-p1-polish`（起点 `main`: `921adca` / PR #9 マージ後）
- **対象範囲**: `crates/desktop-integration`, `crates/ui-kit`, `apps/data-studio`, `apps/log-workbench`, `apps/md-studio`

## 1. 背景と目的

Stage 2 UX レビュー（`_agents/history/016-stage2-usecase-and-ux-review.md`）で抽出した P1 改善項目のうち、共有基盤の拡張（`ContextMenuArea`、`ClipboardBackend::get_rgba_image`、`AppSettings.recent_files` 活用、`DynamicTableState` 複数フィルタ・行 CRUD、`CodeTextEdit` スクロール通知、`MiniBarChart` 視認性改善）および Phase 7 実用 3 アプリ（`data-studio`, `log-workbench`, `md-studio`）のパワーユーザー向け仕上げを一括実装・検証する（Phase 8 の 3 アプリは次段 Wave 3b で実施）。

オフライン `Cargo.lock` 整合を維持し、新規外部依存のダウンロードはゼロ（ワークスペース既存の `serde` / `image` のみ参照追加）。

## 2. 主な変更内容

### 2.1 共有クレート（`crates/desktop-integration` & `crates/ui-kit`）
- **`crates/desktop-integration/src/clipboard.rs`**:
  - `ClipboardBackend` に `get_rgba_image(&self) -> Result<(usize, usize, Vec<u8>), ClipboardError>` を追加（`SystemClipboard` は `arboard::Clipboard::get_image()`、`MemoryClipboard` はインメモリ往復保持）。
- **`crates/ui-kit/src/dynamic_table.rs`**:
  - `FilterOperator` を既存インデックス 0..=4 互換維持のまま 9 種（`contains`, `=`, `>`, `<`, `IS NULL`, `!=`, `>=`, `<=`, `IS NOT NULL`）へ拡張。
  - 単一フィルタから複数列 AND フィルタ（`filters: Vec<ColumnFilter>`、`add_filter` / `remove_filter` / `clear_filters`、`set_filter` 後方互換ラッパー）へ刷新。
  - `dirty_cells` と `undo_history` の `raw_row` 整合を維持する行 CRUD ヘルパー（`append_row`, `remove_visible_row`, `remove_by_rowid`, `reinsert_raw_row`）を追加。
- **`crates/ui-kit/ui/data/dynamic_data_grid.slint`**:
  - セル内 `ContextMenuArea`（`Copy Cell`, `Copy Row (TSV)`, `Set NULL`, `Insert Row`, `Delete Row`）を追加（既存ピクセル幾何・ダブルクリック・`Shift+Wheel` 横スクロール完全維持）。
- **`crates/ui-kit/ui/charts/mini_charts.slint`**:
  - 後方互換の `bar-spacing`（既定 `6px`）と `chart-height`（既定 `112px`）を追加し、狭いサイドバー内での 8 ビン棒グラフ視認性を改善。
- **`crates/ui-kit/ui/inputs/code_text_edit.slint`**:
  - `viewport-height`, `total-content-height`, `scroll-changed(length)` を公開。

### 2.2 `apps/data-studio`
- **行 INSERT / DELETE ＆ 統合 Undo (`src/db.rs`, `src/controller.rs`, `ui/main.slint`)**:
  - `PRAGMA table_info` の `notnull`/`dflt_value`/`pk` を解析し、`NOT NULL` カラムを持つテーブルにも安全に挿入できる `insert_row_in_sqlite`、削除 `delete_row_in_sqlite`、Undo 用復元 `reinsert_row_in_sqlite` を実装。
  - ツールバー `+ Row` / `- Row` と右クリックメニューから操作可能にし、`DataUndoAction`（セル編集・行挿入・行削除）で単一 `Undo` に統合。
- **CSV / JSON 先頭 1,000 行型推論 (`src/db.rs`)**:
  - `infer_column_types_from_strings` により空文字・`NULL` で数値列を汚染せず `INTEGER` / `REAL` / `TEXT` を判定し、ネイティブ SQLite 型バインドで数値ソート・集計を正常化。
- **複数列 AND フィルタ＆独立ヒストグラム＋中央値 (`ui/main.slint`, `src/controller.rs`)**:
  - フィルタ適用時にチップ列（`×` で個別解除）を表示。ヒストグラム対象列セレクタをフィルタ列から分離し、`stats-summary` に中央値（`med`）を表示。
- **展開可能 Schema Tree・クエリ履歴分離＆永続化・Recent Files**:
  - テーブル配下にカラム＋型を展開表示し、ダブルクリックまたは右クリックでアクティブ SQL タブへ識別子挿入。
  - クエリ履歴クリックを「読込のみ」と `▶` 実行ボタンに分離し、`query-history.json` へ原子的永続化。`AppSettings.recent_files` を左サイドバーへ接続。

### 2.3 `apps/log-workbench`
- **キーボード操作・`Shift+Click` 複数行範囲選択・一括コピー (`ui/main.slint`, `src/controller.rs`)**:
  - `↑`/`↓`/`PageUp`/`PageDown`/`Home`/`End`、`B`（ブックマーク切替）、`Ctrl+C`（選択範囲コピー）をテキスト入力フォーカス外で有効化。
  - `Shift+Click` によるアンカー基準の範囲選択ハイライト（`LogRowView.in-range`）と一括コピー＋件数トーストを実装。
- **時間帯フィルタ・列表示/折り返しトグル・手動 Reload (`src/engine.rs`, `ui/main.slint`, `src/controller.rs`)**:
  - `LogFilterSpec` に `time_from` / `time_to`（`HH:MM:SS` / ISO-8601 対応）を追加。`Seq` / `Time` / `Mod` 列表示切替、`Wrap` 行折り返し切替、ファイルタブ用手動 `Reload` ボタンを実装。
- **CLI 実ファイル起動時の 10 万行サンプル生成スキップ・`ContextMenuArea`・Recent Files (`src/main.rs`, `src/controller.rs`)**:
  - `WorkbenchServices.initial_file` 経由で CLI 指定ファイルを直接初期タブとして開き、100k+2k 合成ログ生成をスキップ。ログ行右クリックメニュー（Copy Line / Copy Range / Toggle Bookmark / Filter by Module / Exclude Module）と Recent Files ストリップを追加。

### 2.4 `apps/md-studio`
- **Markdown パーサ刷新 (`src/markdown.rs`)**:
  - 事前計算 `line_starts`＋二分探索（O(log N)、9,500 行 `40.73 ms`）による YAML Frontmatter オフセット込み `source_line` 記録。
  - テーブル各セルの真グリッド描画用 `cells: Vec<String>`、ネスト＆番号付きリスト（`list_stack`＋`depth`＋`1.`/`•`/`◦`/`▪` マーカー、既存 `task_ordinal` 維持）、`PreviewBlockKind::Image` を実装。
- **検索スニペット・クリック可能 `#tag`・`[[` 補完・コードコピー・画像貼付 (`src/vault.rs`, `ui/main.slint`, `src/controller.rs`)**:
  - `VaultTreeRow.snippet` 伝播、`#tag` チップクリックによるタグ絞込、編集差分位置からの `[[` wikilink 補完ポップアップ、コードブロック `Copy` ボタンを実装。
  - 非同期画像ファイル選択挿入（`rfd::AsyncFileDialog`）とクリップボード RGBA 画像貼付（`get_rgba_image` → PNG エンコード → `assets/` 保存 → `Image` ブロック描画）を実装。
- **同期スクロール・双方向アウトライン・ノート内検索置換・Vault 全体監視＋`DiffViewer`・右パネル開閉・`ContextMenuArea`**:
  - `Ctrl+F` / `Ctrl+H` 検索置換バー（前へ/次へ/1 件置換/すべて置換）、`ignore_next_editor_scroll`＋`max_preview` クランプによる同期スクロール＆双方向アウトラインジャンプを実装。
  - `VaultState::poll_all_external_changes` で全ノートを監視し、未編集ノートは自動リロード、編集中ノートは競合バナー＋`Compare Diff`（`ui-kit::DiffViewer` モーダル）を提供。
  - 書式ツールバーをコンパクトな `FormatChip` へ整理し、Split モードの 50/50 幅を維持。ノートツリー `ContextMenuArea`（New / Rename / Copy Path / Delete）と Recent Vaults を接続。

## 3. 検証結果（ローカル）

- `cargo test --workspace --no-fail-fast --offline`: **160 / 160 PASS（0 失敗）**
  - Wave 3a 新規追加テスト 7 件: `ui-kit` (+1), `data-studio` (+2: `csv_json_type_inference_and_row_insert_delete_reinsert`, `ds_07`), `log-workbench` (+2: `time_range_filter_and_manual_reload_from_disk`, `logwb_07`), `md-studio` (+2: `parses_source_lines_table_cells_nested_ordered_lists_and_images`, `md_07`)
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: **0 warnings**
- `cargo check -p video-studio --features wgpu-preview --offline`: **0 errors**
- 同期 `rfd::FileDialog` 残存確認（`apps/` 配下）: **0 件**
- 7 アプリ `--bench`（`app-starter`, `log-workbench`, `md-studio`, `data-studio`, `omni-viewer`, `office-suite`, `video-studio`）: **全 `status=ok`**
  - `md-studio`: `md_parse_large lines=9500 elapsed_ms=40.73`, `md_vault_backlinks 1.40 ms`, `md_vault_search 2.23 ms`
  - `log-workbench`: `log_parse_200k 1031.30 ms`, `log_regex_search_200k 38.93 ms`
  - `data-studio`: `sqlite_100k_x12 query_ms=233.36`, `lazy_30row_viewport_ms=0.549` (2119x speedup), `histogram_100k 20.71 ms`
