# 018 — Stage 3 Wave 2a: Phase 7 実用 3 アプリ P0 コア直接操作・データ安全性向上

- **日付**: 2026-12-02
- **ブランチ**: `feat/stage3-wave2a-phase7-p0-core`（起点 `main`: `8b2f451` / PR #7 マージ後）
- **対象範囲**: `crates/ui-kit` (`DynamicDataGrid` / `DynamicTableState`), `apps/data-studio`, `apps/log-workbench`, `apps/md-studio`

## 1. 背景と目的

Stage 2 UX レビュー（`_agents/history/016-stage2-usecase-and-ux-review.md`）で抽出した Phase 7 実用 3 アプリの P0 課題（データ安全性、キーボード直接操作、アイドル負荷ゼロ化、実ディスク操作の整合性、IME/デバウンス体感）を実装・検証する。

## 2. 主な変更内容

### 2.1 `crates/ui-kit`（`DynamicTableState` & `DynamicDataGrid`）+ `apps/data-studio`
- **データ安全性の強化 (`crates/ui-kit/src/dynamic_table.rs`, `apps/data-studio/src/db.rs`)**:
  - `CellValue::Blob(Vec<u8>)` を追加し、`edit_cell` / `set_cell_null` / `update_cell_in_sqlite` で BLOB のテキスト上書き破壊を完全防止。
  - `CellValue::edit_text()` により `Float` は表示 3 桁丸めを維持しつつ編集時に全精度を保持。`NULL` セルを未変更のまま Enter しても空文字へ化けない no-op ガードと明示的 `set_cell_null()` を追加。
- **グリッド直接操作 (`crates/ui-kit/ui/data/dynamic_data_grid.slint`, `apps/data-studio/src/lazy_model.rs`)**:
  - `selected-col`・フォーカスリング強調・`FocusScope` キーボード操作（矢印 / `Tab` / `Shift+Tab` / `Home` / `End` / `F2`・`Return` インライン編集 / `Ctrl+C` セルコピー / `Ctrl+Z` Undo）を実装。
  - トラックパッド横スクロールおよび `Shift + ホイール` による横スクロール対応。
  - 各セル幅を `columns[cidx].width` に直接バインドし、列リサイズ時の `lazy_model.notify_reset()` を撤去。
- **Data Studio コア UX (`apps/data-studio/ui/main.slint`, `apps/data-studio/src/controller.rs`)**:
  - `query_table_with_rowid_page` と下部ページャー（`◀ Prev` / `Page X / Y (Total N rows)` / `Next ▶`）を導入し、5,000 行サイレント上限を解消。
  - SQL エディタを `MultiTabBar` + `CodeTextEdit`（等幅）へ移行し、ユーザー編集済み SQL タブが Schema Explorer クリックで上書き消去されない保護を実装。
  - 右サイドバーに `Cell Inspector`（`CodeTextEdit` + JSON 整形 + `Apply Cell` / `Set NULL` / BLOB 読取専用バッジ）を追加。
  - `open_sqlite_path` / `import_data_path` / `export_csv_path` / `export_json_path` の重い I/O を `tokio::task::spawn_blocking` へオフロード。

### 2.2 `apps/log-workbench`
- **アイドル負荷ゼロ化・疑似波形撤去 (`src/main.rs`, `src/controller.rs`)**:
  - `live_tail_active == false` かつ通常実行時は `step_live_tick`・`request_redraw()` を実行せず、ダミーの sin/cos 疑似波形描画を廃止。
- **マルチライン解析 & Lossy UTF-8 (`src/engine.rs`)**:
  - `ParsedLogEntry.extra_lines` と `parse_log_lines_multiline` を追加し、インデント行・`at `・`Caused by:`・`Traceback`・`stack backtrace:` 等のスタックトレースを先行エントリへ集約。
  - `LogTabSession::from_file` と `poll_file_tail` を `BufReader::read_until(b'\n')` + `String::from_utf8_lossy` 化し、非 UTF-8 バイト混在ログでも失敗せず読み込み可能に。
- **検索・絞り込み・インスペクタ強化 (`src/engine.rs`, `src/controller.rs`, `ui/main.slint`)**:
  - `LogFilterSpec` を `level_mask: u8`（複数レベル同時トグル、`level_selected` 互換維持）・`exclude_query`・`case_sensitive` (`Aa`) へ拡張。
  - 行を隠さずにマッチ箇所をハイライト・巡回する `Find` モード（`find_matching_visible_rows`, `Enter` / `◀` / `▶`, `X / Y` カウンタ）を `Filter` モードから分離。
  - アクティブ `module_filter` の解除チップ、JSON フィールド `+` / `-` ワンクリックフィルタ、ライブ監視中の上スクロール時 Auto-Follow 自動一時停止＋「↓ 最新へ戻る」ボタンを実装。
  - ログ行へ `UiTokens.font-mono` と `+N lines` バッジを適用し、Line Inspector を `Raw` / `Pretty JSON` / `Stack` タブ＋読取専用 `CodeTextEdit` へ刷新。`open_log_file_path` を `spawn_blocking` 化。

### 2.3 `apps/md-studio`
- **YAML Frontmatter & `StyledText` & `[[wikilink]]` 遷移 (`src/markdown.rs`, `src/controller.rs`, `ui/main.slint`)**:
  - 文頭 `--- ... ---` の YAML Frontmatter を抽出してプレビュー上部のメタデータカードに表示（本文ブロックへ漏洩させない）。
  - ブロック確定時に `[[Target|Alias]]` → `[Alias](wikilink://Target)` へ変換し、段落・引用・リストを `slint::StyledText::from_markdown`（エラー時プレーンフォールバック）でインライン装飾描画＋リンククリック遷移（未作成ノートは自動生成）に対応。
- **Vault 実ファイル操作・ツリー・増分更新 (`src/vault.rs`, `src/controller.rs`, `ui/main.slint`)**:
  - `delete_active_note` で実ディスク `.md` を削除（UI 側では実ファイル削除時のみ `ConfirmDialog` 確認、サンプルノートは従来通り即時削除＋復元 Toast）、`restore_deleted_note` でディスクへ再書込復元。
  - `rename_active_note`（実ファイルリネーム対応）、`update_backlinks_for_note`（編集ノート単位の O(1) 増分更新）、`build_folder_tree`（開閉可能なネストフォルダツリー）を実装。
- **編集体験・デバウンス・書式ツールバー (`src/controller.rs`, `ui/main.slint`)**:
  - 先頭即時＋120ms トレーリングデバウンス、800ms Undo コアレッシング、1,000ms デバウンス自動保存、ツールバーの `Auto-Save: ON/OFF` 切替を実装。
  - エディタを `CodeTextEdit`（等幅）へ移行し、書式ツールバー（`H1`, `H2`, `B`, `I`, `Code`, `List`, `Task`, `Link`, `Wiki`）を追加。ショートカットを `Ctrl+B`（太字）・`Ctrl+I`（斜体）・`Ctrl+\`（サイドバー切替）へ再配置。

## 3. 検証結果（ローカル）

- `cargo test --workspace --no-fail-fast`: **147 / 147 PASS**（新規ユニットテスト 4 件 + 新規 E2E テスト `ds_06`, `logwb_06`, `md_06` 計 7 件追加）
- `cargo clippy --workspace --all-targets -- -D warnings`: **0 warnings**
- `cargo check -p video-studio --features wgpu-preview`: **0 errors**
- 7 アプリ `--bench` (`ui-showcase`, `data-studio`, `log-workbench`, `md-studio`, `office-suite`, `video-studio`, `omni-viewer`): **全 `status=ok`**
