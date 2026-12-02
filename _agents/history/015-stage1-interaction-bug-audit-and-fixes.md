# 015 — Stage 1: 実用アプリ 6 本・共有 ui-kit 操作系不具合の総点検・修正と実イベント E2E テスト

- **日付**: 2026-12-02
- **ブランチ**: `fix/practical-apps-interaction-bugs`
- **フェーズ位置づけ**: ユーザー指示に基づく 3 段階作業の **第 1 段階（不具合点検・修正・テスト）** 完了記録
  - 第 2 段階（実利用シーン調査・使い勝手レビュー）および第 3 段階（仕様策定・本格 UX 機能追加）はユーザー確認後に着手する。

## 1. 背景と共通の根本原因（Slint 1.19 ランタイム特性）

既存テストが主に `ui.invoke_*()` によるコールバック直接呼び出し中心だったため、実際のマウスドラッグ・ダブルクリック・キーボードショートカットで発生する操作系バグがすり抜けていた。今回の総点検で以下の共通原因を特定し、全アプリおよび `crates/ui-kit` で解消した。

1. **Repeater モデル全置換によるドラッグ・ダブルクリック破綻**:
   - `VecModel::set_vec(...)` や `ModelRc` 差し替えは `ModelNotify::reset()` を発火させ、配下の Repeater 要素と `TouchArea` を即座に破棄・再生成する。結果としてドラッグ中のポインタグラブが消失し、ダブルクリックの `click_count` も 1 クリック目で 0 にリセットされていた。
   - **対策**: 静止した親コンテナ側の `TouchArea`（レーン単位／ステージ単位）＋ `VecModel::set_row_data` によるインプレース更新、または `absolute-position` 差分トラッキングへ統一。
2. **移動要素自身の `TouchArea` 内相対座標による振動**:
   - 移動中の要素自身の `self.mouse-x - start_x` を用いると座標系が毎フレーム動き激しい振動が発生していた。
   - **対策**: 親の静止座標系または `absolute-position` 基準の移動量計算に修正。
3. **初期フォーカス欠落・条件付きアンマウント時のフォーカス喪失**:
   - `Window` に `forward-focus: root-scope;` が無く、起動直後や `TextEdit` アンマウント（Preview モード切替等）でショートカットが効かなくなっていた。
   - **対策**: 全アプリで `forward-focus: root-scope;` と `focus-root()` 復帰を導入。
4. **オーバーレイ背後のショートカット貫通・CommandPalette MRU インデックスずれ**:
   - `CommandPalette` / `About` モーダル表示中でも背後ショートカットが発火したり、`record_used()` 後の MRU 並び替えで実行対象がずれていた。
   - **対策**: オーバーレイ表示中のショートカットガード、`Ctrl+K` トグル閉じ、モデル実体からのコマンド ID 解決＋再同期を統一。

## 2. クレート・アプリ別 修正内容と追加テスト

### `crates/ui-kit`（共有 UI パーツ・状態管理）
- `crates/ui-kit/src/timeline_state.rs`: `move_clip` の浮動小数点スナップ許容誤差（`1e-6`）による隣接ワープ防止、トリム下限ガード、ロックトラックへの追加拒否、削除時プレイヘッド再クランプ、`format_timecode` の `.round()` 補正。
- `crates/ui-kit/src/dynamic_table.rs`: 同値編集時の no-op（`None` 返却）、同一セル複数回編集後 Undo 時の `dirty_cells` 維持。
- `crates/ui-kit/ui/media/zoomable_viewport.slint` / `transport_bar.slint`: ツールバーのクリック吸収 `TouchArea`、パン有効化条件・左ボタン限定終了・比例ホイールズーム、スクラブ移動修正、Play/Step アイコン区別。
- `crates/ui-kit/ui/data/dynamic_data_grid.slint`: `selected-row` 導入（1 クリック目での行再構築を解消し実マウスダブルクリック編集を可能化）、`resize-handle.absolute-position.x` による列リサイズドラッグ、`GridCellEditor` 自動フォーカス＋`Esc`/外クリックキャンセル、水平スクロールバークランプ。
- `crates/ui-kit/ui/shell/split_handle.slint` / `status_bar.slint`: `absolute-position` 差分トラッキング、未使用ステータスバーボタンの表示制御プロパティ追加。
- `crates/ui-kit/ui/inputs/inline_edit.slint` / `overlays/command_palette.slint` / `overlays/toast_overlay.slint` / `data/tree_view.slint` / `charts/realtime_plot.slint`: 自動フォーカス、IME 安全な `Esc`、リスト自動スクロール追従、トーストクリック吸収、パッシブホバー対応。
- **追加テスト**: `timeline_state::tests::move_clip_fp_snap_does_not_teleport_and_locked_add_rejected`、`dynamic_table::tests::noop_edit_returns_none_and_double_edit_undo_keeps_dirty_marker`（計 34 テスト合格）。

### `apps/video-studio`
- 静止レーン `TouchArea` によるクリップドラッグ移動＋インプレース `set_row_data`＋1 ドラッグ 1 Undo＋ロックトラック保護。
- ルーラースクラブ・ズーム時プレイヘッド位置同期・2400px ルーラー目盛拡張。
- `forward-focus: root-scope` と `S` / `Del` / `Ctrl+Shift+Z` / `Space` / 矢印キー修正、CommandPalette MRU 同期、About モーダル内部クリック吸収、Temperature スライダー・非ループ再生再開・同時エクスポート排他＋WAV キャンセル対応・WGPU フォールバック／ギャップ黒フレームリセット。
- **追加 E2E テスト**: `ui_pointer_drags_timeline_clip_records_undo_and_respects_lock`、`ui_ruler_scrub_zoom_playhead_sync_and_keyboard_shortcuts`（計 7 テスト合格、`--features wgpu-preview` ビルド確認済）。

### `apps/office-suite`
- Slides: 静止 `Slide Canvas Stage` `TouchArea` による要素ドラッグ移動・コーナーリサイズ＋Undo＋空白クリック選択解除＋動的 `stage-scale`＋`resize_element` クランプパニック修正。`PresentationOverlay` 専用 `FocusScope`＋全面クリック吸収＋`F5` 起動。
- Calc: `import_xlsx` の `range.end()` 参照、空 `MIN`/`MAX` の `0` 返却、遅延評価 `IF`、`$` 絶対参照、行番号 `#` 列固定＋動的 `calc-max-scroll-x`、行単位選択更新、`Option<SheetCell>` Undo スナップショット、XLSX 読込時 Undo クリア、チャート数値フォーマット。
- Writer / PDF: 複数行テキスト描画・`#000000` 塗り修正、`to_markdown()` の GFM テーブル区切り行出力、インプレース `set_row_data` テキスト同期。
- **追加テスト**: `calc.rs` ユニットテスト 2 件＋実イベント E2E テスト `ui_slides_real_pointer_drag_move_resize_undo_and_deselect`、`ui_f5_presentation_mode_mru_palette_and_about_modal`（計 13 テスト合格）。

### `apps/omni-viewer`
- CommandPalette MRU 同期・フォーカス・全 11 コマンド実行、`ACTIVE_VIEWER_STATE` 経由の非同期 PDF LRU キャッシュ反映＋全ビュー切替での `decode_gen` 無効化。
- `forward-focus: root-scope`＋`Ctrl+O`/`R`/`0` ショートカット、切替時のタイマー停止＆ズーム/パン/ヒストグラム初期化、PDF 縮小時の連続表示（`< 0.75x`）、非ループ動画再開、About クリック吸収、永続 `thumbs_model`＋Markdown 見出しスクロール、ロケール永続化と `ThemeMode::System`。
- **追加 E2E テスト**: `ui_viewport_pan_toolbar_absorb_pdf_zoom_continuity_and_switch_reset`、`ui_shortcuts_mru_palette_about_modal_and_non_looping_video_restart`（計 10 テスト合格）。

### `apps/data-studio`
- `selected-row` による実マウスダブルクリック編集起動＋自動フォーカス、`header_model.set_row_data` による多段階マウス列幅リサイズドラッグ、クエリ・ソート・フィルタ・Undo 時の編集状態解除。
- `forward-focus: root-scope`＋`Ctrl+K` トグル＋`Ctrl+Enter` ガード、未使用 StatusBar ボタン非表示＆`open-shortcuts` 接続、実行中 SQL ガード（UI スレッドの `conn.lock()` フリーズ防止）＋`query_gen`＋空 DB クリア、SQLite `VIEW`/`WITHOUT ROWID` フォールバック、UPDATE ロールバック＋Undo 時ヒストグラム更新、型保持 JSON コピー。
- **追加テスト**: `db.rs` の `VIEW` テスト＋実イベント E2E テスト `ds_04_real_mouse_double_click_edit_column_resize_drag_and_shortcuts`（計 7 テスト合格）。

### `apps/log-workbench`
- `forward-focus: root-scope`＋`Ctrl+K`/`Ctrl+F`/`Ctrl+L`/`F2`/`Shift+F2`/`Esc` のオーバーレイガード＆フォーカス復帰、CommandPalette MRU 同期。
- タブクローズ（タブ残数 1 保護・アクティブインデックス補正・検索世代キャンセル）、ブックマークジャンプ時の `ListView` スクロール追従、ライブ tail の生件数／エラー数／警告数カウンタ同期・不正正規表現時の安全処理、CSV 改行サニタイズ、About クリック吸収、未使用 StatusBar ボタン非表示。
- **追加 E2E テスト**: `logwb_04_shortcuts_bookmark_scroll_tab_close_and_invalid_regex_tail`（計 7 テスト合格）。

### `apps/md-studio`
- `forward-focus: root-scope`＋`changed view-mode` 時のフォーカス復帰（Preview モードで `TextEdit` がアンマウントされても `Ctrl+1..3`/`Ctrl+K` が継続動作）、オーバーレイ背後の `Ctrl+S`/`Ctrl+B`/`Ctrl+1..3` 遮断と `Ctrl+K` トグル。
- `toggle_task_checkbox_in_source` のコードフェンス（```` ``` ```` / `~~~`）対応・`+ [ ]` 箇条書き対応・空タスク行スキップ。
- `VaultState::next_note_seq` 導入による Delete＋Create 後の ID 衝突防止、新規ディスクノートの `dirty` 状態保持、削除ノート復元時・ディスク再読込時の Undo スタックリセット、自動保存設定の初期反映・永続化・タスク切替／Undo／Redo 連動。
- Outline クリック時に Edit 専用モードから Split へ自動切替し、`set_row_data` でハイライト差分更新＋ブロック高さ推定スクロール、ノート切替時の `preview-scroll-y` リセット、ディスク読込／上書きエラーのトースト通知。
- **追加テスト**: `markdown.rs` フェンス内タスク誤爆防止テスト＋実イベント E2E テスト `md_04_preview_mode_shortcuts_outline_scroll_and_vault_integrity`（計 9 テスト合格）。

## 3. 検証結果

- `cargo test --workspace --no-fail-fast`: **全 131 テスト合格（0 失敗）**
  - `app-core`: 15 / `app-starter`: 3 / `data-studio`: 7 / `desktop-integration`: 7 / `log-workbench`: 7 / `md-studio`: 9 / `office-suite`: 13 / `omni-viewer`: 10 / `ui-gallery`: 9 / `ui-kit`: 34 / `ui-showcase`: 10 / `video-studio`: 7
- `cargo clippy --workspace --all-targets -- -D warnings`: **警告 0 で合格**
- `cargo check -p video-studio --features wgpu-preview`: **エラー 0 で合格**
