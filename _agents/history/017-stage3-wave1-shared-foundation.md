# 017 — Stage 3 Wave 1: 横断基盤（`app-core` / `ui-kit` / 実用アプリ 6 本＋`ui-showcase`）の止血と標準化

- **日付**: 2026-12-02
- **ブランチ**: `feat/stage3-wave1-shared-foundation`（`main` `2a22ad1` から分岐）
- **フェーズ位置づけ**: Stage 2 レビュー（`_agents/history/016-stage2-usecase-and-ux-review.md`）で策定した 3 Wave ロードマップの **Wave 1（横断基盤の止血）** 完了記録
  - 次段階は **Wave 2（全 6 実用アプリの P0 コア直接操作・データ安全性・実用基盤）**。

---

## 1. 実装サマリー

### 1.1 `crates/app-core`（設定永続化・等幅フォント基盤）
- `crates/app-core/src/settings.rs`:
  - `AppSettings` に `pane_widths: BTreeMap<String, f32>`（`#[serde(default)]` 付き、旧 TOML と完全後方互換）を追加。
  - `pane_width_or(key, default_px, min_px, max_px)` / `set_pane_width(key, width_px, min_px, max_px)` を実装（NaN/非有限値無視・丸め・範囲クランプ）。
  - OS 別既定等幅フォント関数 `default_monospace_font_family()`（Windows: `Consolas`, macOS: `Menlo`, Linux 等: `monospace`）を追加。
- ユニットテスト追加: `pane_widths_roundtrip_clamp_and_legacy_toml_compat`（`app-core` 計 16 テスト合格）。

### 1.2 `crates/ui-kit`（共有 UI コンポーネント＆状態コントローラ強化）
- **`UiTokens`** (`crates/ui-kit/ui/tokens.slint`):
  - `in-out property <string> font-mono` と `out property <color> focus-ring` を追加。
- **`CommandPalette`** (`crates/ui-kit/ui/overlays/command_palette.slint`):
  - `capture-key-pressed` から `Key.Return` を撤去し、`LineEdit.accepted` へ一本化（日本語 IME 変換確定 `Enter` 誤爆を防止）。
  - `ensure-selected-visible()` の固定 `310px` を廃止し、`results-host.height` による動的ビュー高追従へ移行。
  - プレースホルダ・空状態文言・フッターヒント・件数サフィックスを `in property <string>` 化（i18n 対応・既定値後方互換）。
- **`ToastManager` & `ToastOverlay`** (`crates/ui-kit/src/toast_manager.rs`, `crates/ui-kit/ui/overlays/toast_overlay.slint`):
  - Severity 別デフォルト TTL（Info/Success 4s, Warning 6s, Error 8s）と `remaining_ms` 減算方式の `tick(elapsed_ms)`、`has_active()`、`set_paused(bool)` を実装。
  - `ToastOverlay` に `hover-changed(bool)` を追加し、ホバー中は自動消去を一時停止。
  - ユニットテスト追加: `ttl_auto_dismisses_and_respects_hover_pause`。
- **新規 `CodeTextEdit`** (`crates/ui-kit/ui/inputs/code_text_edit.slint`):
  - `ScrollView` + `TextInput`（`single-line: false`）ベースの等幅マルチラインエディタ／選択コピー可能ビューア（`read-only`, `wrap-text`, `ime-composing` (`preedit-text != ""`), `focus-ring`, `Ctrl+Enter`）。
- **新規 `ConfirmDialog`** (`crates/ui-kit/ui/overlays/confirm_dialog.slint`):
  - 未保存終了確認・危険操作確認用モーダル（`FocusScope` による `Esc` キャンセル、背景クリック吸収、第 3 ボタン対応）。
- **`ShortcutOverlay`** (`crates/ui-kit/ui/overlays/shortcut_overlay.slint`):
  - `FocusScope` + `focus-overlay()` + `Esc` 閉じ＋i18n プロパティ化。
- **`ZoomableViewport`** (`crates/ui-kit/ui/media/zoomable_viewport.slint`):
  - `viewport-width` / `viewport-height` 公開、`max-zoom: 8.0` 化、カーソル基準ホイールズーム、パン上限クランプ実装。
- **`MultiTabBar`** (`crates/ui-kit/ui/shell/multi_tab_bar.slint`):
  - タブ列を `Flickable`（横スクロール）へ格納し `+` ボタンを右端固定化、中クリック閉じ追加、`new-tab-tooltip` プロパティ化。
- **`TimelineState`** (`crates/ui-kit/src/timeline_state.rs`):
  - `SnapEditResult`（`changed`, `snap_guide_sec`）、`move_clip_snapped` / `trim_clip_left_snapped` / `trim_clip_right_snapped` を追加。
  - 左延長時の `source_offset_sec < 0` 防止クランプ、反復非重複解決 `resolve_non_overlap`、複数選択（`selected_clip_ids`, `select_clip`, `toggle_select_clip`, `is_clip_selected`, `clear_selection`）、リップル削除 `ripple_delete_clip`、トラック削除/並替/クロストラック移動（`remove_track`, `move_track`, `move_clip_to_track`）を追加。
  - ユニットテスト追加: `wave1_timeline_extensions_snap_ripple_multiselect_and_track_ops`（`ui-kit` 計 36 テスト合格）。

### 1.3 全 6 実用アプリ＋`ui-showcase` への標準適用
対象実用アプリ: `apps/data-studio`, `apps/log-workbench`, `apps/md-studio`, `apps/omni-viewer`, `apps/office-suite`, `apps/video-studio`

1. **同期 `rfd::FileDialog` 全 17 箇所を完全撤廃 → `rfd::AsyncFileDialog` 非同期化**:
   - 全 6 アプリの `Cargo.toml` に `slint = { workspace = true, features = ["raw-window-handle-06"] }` を統一設定。
   - `md-studio` / `office-suite` にも `tokio` マルチスレッドランタイムを起動し、全 6 アプリで `set_parent(&ui.window().window_handle())` 付き `AsyncFileDialog` + `tokio_handle.spawn` + `slint::invoke_from_event_loop` へ移行（同期 `rfd::FileDialog` 残存 0 件）。
2. **`on_close_requested` 未保存終了確認（`ConfirmDialog`）＆ウィンドウ寸法・ペイン幅永続化**:
   - 全 6 アプリで起動時に `window_width`/`window_height`（非 `--perf-probe` 時）および各ペイン幅を復元。
   - 終了時に未保存変更があれば `CloseRequestResponse::KeepWindowShown` で `ConfirmDialog` を表示し、破棄確定／クリーン終了時に `save_settings_atomic` でウィンドウ寸法＆ペイン幅を保存。
3. **`StatusBar` ↔ `ShortcutOverlay` 整合接続**:
   - `data-studio`, `log-workbench`, `md-studio` の `StatusBar.open-shortcuts` 誤配線（`CommandPalette` を開いていた問題）を解消し、全 6 アプリで `?` ボタン／`?` キーから `CommandRegistry::grouped_shortcuts()` ベースの `ShortcutOverlay` を表示・`Esc` で閉じる導線を統一。
4. **`SplitHandle` 全 6 アプリ適用**:
   - 固定幅ペインへ `VerticalSplitHandle` / `HorizontalSplitHandle` を挿入し、ドラッグリサイズ＋クランプ＋`AppSettings.pane_widths` 永続化を実装。
5. **`ToastManager` オンデマンド 500ms TTL タイマー＋ホバー一時停止**:
   - `data-studio`, `log-workbench`, `md-studio`, `ui-showcase` に導入（アクティブトースト 0 件時はタイマーを `stop()` しアイドル負荷ゼロ）。
6. **`UiTokens.font-mono` 起動時注入**:
   - 全 6 実用アプリで OS 既定等幅フォントを `UiTokens` へ注入。

---

## 2. 検証結果

- `cargo test --workspace --no-fail-fast`: **全 140 テスト合格（0 失敗）**
  - `app-core`: 16 (+1) / `app-starter`: 3 / `data-studio`: 8 (+1) / `desktop-integration`: 7 / `log-workbench`: 8 (+1) / `md-studio`: 10 (+1) / `office-suite`: 14 (+1) / `omni-viewer`: 11 (+1) / `ui-gallery`: 9 / `ui-kit`: 36 (+2) / `ui-showcase`: 10 / `video-studio`: 8 (+1)
- `cargo clippy --workspace --all-targets -- -D warnings`: **警告 0 で合格**
- `cargo check -p video-studio --features wgpu-preview`: **エラー 0 で合格**
- 全 7 アプリ `--bench`: すべて `status=ok`
- 同期 `rfd::FileDialog` 残存検査（実用 6 アプリ）: **0 件**

---

## 3. 次段階（Stage 3 Wave 2）への引き継ぎ

- Wave 1 で整備した共有土台（`CodeTextEdit`, `ConfirmDialog`, `ZoomableViewport` 実寸法＆カーソルズーム, `TimelineState` スナップ・複数選択・リップル・トラック操作, `AppSettings.pane_widths`, 非同期ダイアログ）を活用し、次は **Wave 2（全 6 実用アプリの P0 コア直接操作・データ安全性・実用基盤）** を順次実装する。
- 未検証チェックリスト（`_agents/history/016-stage2-usecase-and-ux-review.md` §4）の MS-IME / Fcitx5+Mozc 変換確定 `Enter` 挙動は、実機検証時に `CommandPalette` の `LineEdit.accepted` 移行結果も含めて確認する。
