---
title: "Stage 1〜3 実用アプリ総点検・UX 強化で確立した Slint 1.19 + Rust 操作・設計パターン"
status: verified
last_updated: "2026-12-09"
slint_version: "1.19.1"
platforms: ["linux-kubuntu-26", "windows-11"]
tags: ["architecture", "ui-ux", "interaction", "ime", "async-dialog", "testing", "stage3"]
---

# Stage 1〜3 実用アプリ総点検・UX 強化で確立した Slint 1.19 + Rust 操作・設計パターン

Phase 7・Phase 8 で構築した実用デスクトップアプリ 6 本（`apps/data-studio`, `apps/log-workbench`, `apps/md-studio`, `apps/office-suite`, `apps/video-studio`, `apps/omni-viewer`）および共有クレート（`crates/ui-kit`, `crates/app-core`, `crates/desktop-integration`）に対し、**Stage 1（操作系不具合総点検・実イベント E2E テスト）**、**Stage 2（実利用シーン UX レビュー）**、**Stage 3（Wave 1〜3b：P0/P1 本格強化、PR #6〜#11）** を実施した。

本ドキュメントでは、単なる画面プロトタイプを超えて「毎日使えるデスクトップアプリ」へ仕上げる過程で直面・実証した **Slint 1.19 + Rust の実用 UI/UX・操作系アーキテクチャ設計パターン 7 選** を、実コード参照と定量裏付けとともに体系化する。

---

## 1. Repeater モデル全置換によるドラッグ・ダブルクリック破綻と回避策

### 症状と根本原因
- Slint の `for item[idx] in model:`（Repeater）配下の要素に `TouchArea` を置いた状態で、クリックやドラッグ途中に Rust 側で `VecModel::set_vec(...)` や `ModelRc` 差し替えを行うと `ModelNotify::reset()` が発火する。
- `reset()` は Repeater 配下の要素と `TouchArea` を即座に破棄・再生成するため、**ドラッグ中のポインタグラブが消失**し、さらに **ダブルクリック判定用のクリック回数も 1 クリック目で 0 にリセット**されてダブルクリックが永遠に成立しない。
- また、移動する要素自身の `TouchArea` 内ローカル座標 `self.mouse-x - start_x` を基準に移動させると、座標系自体が毎フレーム動いて激しい振動（オシレーション）が起きる。

### 実証済み回避パターン
1. **静止した親コンテナ側の `TouchArea`（レーン単位／ステージ単位）**:
   - `apps/video-studio/ui/main.slint`（タイムラインレーン）や `apps/office-suite/ui/main.slint`（Slides キャンバス）では、個々のクリップや要素ではなく**静止した親コンテナ**に `TouchArea` を配置し、押下時のヒットテストと移動量計算を Rust コントローラへ一元化した。
2. **インプレース部分更新（`VecModel::set_row_data` / `ModelNotify::row_changed`）**:
   - 選択状態やドラッグ中座標の反映に `set_vec` を使わず、`set_row_data(idx, updated)` または `selected-row` プロパティバインディング（`crates/ui-kit/ui/data/dynamic_data_grid.slint`）を使うことで、1 クリック目での要素破棄を防ぎ実マウスダブルクリック編集を安定動作させた。
3. **`absolute-position` 差分トラッキング**:
   - `crates/ui-kit/ui/shell/split_handle.slint` や `DynamicDataGrid` の列リサイズハンドルのように移動するハンドル自身でドラッグする場合は、`self.absolute-position.x + self.mouse-x`（ウィンドウ絶対座標）の差分でトラッキングすることで振動を完全防止した。

---

## 2. フォーカス管理・オーバーレイ貫通防止・日本語 IME 保護

### 実戦で頻発した 3 つのフォーカス／IME 問題
1. **初期フォーカス欠落・条件付きアンマウント時のフォーカス喪失**:
   - `Window` に `forward-focus: root-scope;` がないと起動直後にショートカットが効かない。また、`md-studio` の Edit → Preview 切替のようにフォーカス中の `TextEdit` が `if` ブロックでアンマウントされると、フォーカスが行方不明になり `Ctrl+1..3` や `Ctrl+K` が反応しなくなる。
2. **オーバーレイ背後のショートカット貫通**:
   - `CommandPalette` / `About` / `ConfirmDialog` 表示中でも、ルート `FocusScope` のショートカットが発火して背後ドキュメントが編集・保存されてしまう。
3. **日本語 IME 変換確定 `Enter` の誤爆**:
   - `CommandPalette` 等の `FocusScope.capture-key-pressed` で `Key.Return` を横取りすると、検索欄で日本語 IME 変換確定の `Enter` を押した瞬間にコマンドが誤実行される。

### 実証済み回避パターン
- 全 6 アプリのルート `Window` に **`forward-focus: root-scope;`** と `public function focus-root() { root-scope.focus(); }` を統一導入し、ビュー切替やモーダル閉鎖時に必ず `root-scope.focus()` へ復帰させる。
- オーバーレイ表示フラグ（`palette-open || shortcuts-open || about-open || confirm-open`）が真のときは、ルート `FocusScope` の背後ショートカットをすべて遮断する（`Esc` と `Ctrl+K` トグル閉じのみ許可）。
- `crates/ui-kit/ui/overlays/command_palette.slint` では `capture-key-pressed` から **`Key.Return` を完全撤去**し、入力欄の **`LineEdit.accepted` コールバックへ一本化**した（IME 変換確定 `Enter` は OS/IME が消費し、確定後の実行 `Enter` のみ `accepted` が発火する設計）。
- `crates/ui-kit/ui/inputs/code_text_edit.slint` では `TextInput.preedit-text != ""` を `ime-composing` プロパティとして公開し、変換中の誤トリガーを検知・回避できる土台を整備した。

---

## 3. 同期 `rfd::FileDialog` 全廃 → `AsyncFileDialog`＋親ウィンドウ指定＋非同期 I/O

### 課題
- 同期 `rfd::FileDialog::new().pick_file()` を UI スレッドから呼ぶと、ダイアログ表示中に Slint イベントループ全体が停止し、Kubuntu KDE Wayland や Windows 11 で再描画フリーズ・タスクバー応答なし判定・親ウィンドウ背後への潜り込みが発生する。
- さらに、選択直後に UI スレッドで SQLite / CSV / 大容量ログファイルを同期読込すると操作が固まる。

### 実証済み回避パターン（全 6 実用アプリで同期 `rfd::FileDialog` 残存 0 件）
1. 全 6 アプリの `Cargo.toml` で `slint = { workspace = true, features = ["raw-window-handle-06"] }` を有効化。
2. UI スレッドで `rfd::AsyncFileDialog::new().set_parent(&ui.window().window_handle())` を構築し、`tokio_handle.spawn(async move { ... })` でダイアログ表示を非同期化。
3. 選択されたパスの重い読込・書出は `tokio::task::spawn_blocking` へオフロードし、完了結果だけを **`slint::invoke_from_event_loop`** で UI スレッドのコントローラへ戻す。

---

## 4. 未保存終了保護・ウィンドウ／ペイン幅永続化・アイドル負荷ゼロ設計

### 4.1 `on_close_requested` による未保存終了保護（`ConfirmDialog`）
- 全 6 アプリで `ui.window().on_close_requested(...)` を接続。
- 未保存変更（`dirty`）がある状態でウィンドウの `×` が押された場合は `CloseRequestResponse::KeepWindowShown` を返して共有 `ConfirmDialog`（`crates/ui-kit/ui/overlays/confirm_dialog.slint`）を表示し、破棄確定またはクリーン終了時にのみ設定保存→`HideWindow` で終了する。

### 4.2 ウィンドウ寸法と `SplitHandle` ペイン幅の原子的永続化
- `crates/app-core/src/settings.rs` の `AppSettings` に `#[serde(default)] pane_widths: BTreeMap<String, f32>` を追加（旧 TOML 設定と完全後方互換、NaN/範囲外値を `pane_width_or` / `set_pane_width` で安全にクランプ）。
- 全 6 アプリのサイドバー／インスペクタ境界へ `VerticalSplitHandle` / `HorizontalSplitHandle` を配置し、終了時に `save_settings_atomic` でウィンドウ幅・高さと全ペイン幅を同時保存・次回起動時に復元する。

### 4.3 アイドル負荷ゼロのオンデマンドタイマー（`ToastManager` ＆ ライブ監視）
- `crates/ui-kit/src/toast_manager.rs` に Severity 別 TTL（Info/Success 4s, Warning 6s, Error 8s）と `hover-changed(bool)` による一時停止を実装し、**アクティブなトーストが 0 件のときは 500ms タイマーを `stop()`** してアイドル CPU 負荷を完全にゼロ化した。
- `apps/log-workbench` でも `live_tail_active == false` の通常時は `request_redraw()` とタイマー更新を完全停止し、待機中のバッテリー・GPU 消費をゼロに抑えている。

---

## 5. インライン直接編集・800ms Undo コアレッシング・部分更新 `ModelNotify::row_changed`

- **インライン編集と IME を壊さない Undo コアレッシング**:
  - `office-suite`（Writer 用紙上 `TextInput` / Slides キャンバス要素）や `md-studio`（`CodeTextEdit`）では、1 文字入力ごとに Undo エントリを積まず **800ms の時間窓で連続入力を 1 つの Undo 操作へ集約（coalesce）** している。
  - また、テキスト編集コールバック中にモデル側へテキストを再書き戻ししないことで、キャレット飛びや日本語 IME 変換中文字列（preedit）の破壊を防止している。
- **高頻度テーブル更新の決定打（`ModelNotify::reset()` vs `row_changed(r)`）**:
  - `apps/office-suite`（Calc）では、逆依存グラフ（`deps` / `rev_deps`）による増分再計算 `set_cell_input_incremental` と **`ModelNotify::row_changed(r)`** の組み合わせにより、実機 60 フレームプローブの **`step_avg` を `1.149 ms` → `0.208 ms`（5.5 倍高速）**、実効 FPS を **`29.63 FPS` → `45.49 FPS`（+53.5%）** へ改善した（詳細は [rich-media-office-video-benchmarks.md](../04-performance/rich-media-office-video-benchmarks.md)）。
- **Slint 1.19 標準 `ContextMenuArea` の実用適用**:
  - `DynamicDataGrid`（`Copy Cell / Copy Row / Set NULL / Insert / Delete`）、`log-workbench`（行コピー・モジュール絞込/除外）、`md-studio`（ノートツリー操作）で `ContextMenuArea` を導入し、既存ダブルクリックや `Shift+Wheel` 横スクロールと衝突させずに右クリック操作を実現した。

---

## 6. Pure-Rust 日本語 PDF 埋込み ＆ `hayro` テキスト検索・`/Outlines` TOC パース

外部 C ライブラリ（`libpdfium` / `poppler` / `harfbuzz` 等）なしでクロス OS CI（Ubuntu 22.04 + Windows MSVC）を単一バイナリで通すため、以下の Pure-Rust パイプラインを確立した：

1. **日本語 PDF 書き出し（`apps/office-suite/src/pdf_export.rs`）**:
   - `fontdb 0.24` で OS インストール済み日本語フォント（Noto Sans CJK / Meiryo / Yu Gothic 等）を探索。
   - `.ttc`（TrueType Collection）の場合は `ttf-parser 0.25` で単一 SFNT テーブルを抽出し、`flate2 1.1` で圧縮した結果を `OnceLock` にキャッシュ。
   - `pdf-writer 0.15` で Type0 / `CIDFontType2`（`Identity-H`）＋ `/ToUnicode`（`UnicodeCmap<u16>`）を出力し、グリフ幅ベースの正確な折り返しとコピー＆ペースト可能な日本語 PDF を実現した（2 回目以降は `2.28 ms` で生成）。
2. **PDF テキスト検索・目次ジャンプ・CJK フォールバック（`apps/omni-viewer/src/pdf_backend.rs`）**:
   - `hayro-interpret` の `Device` トレイト実装によりページ内テキストを抽出し、`Ctrl+F` 検索ハイライト＆ページジャンプを実現。
   - `hayro-syntax` で PDF `/Outlines` ツリーをパースして左サイドバーの `Outline` タブへ表示・クリックジャンプを実装。
   - 埋込みフォントを持たない CJK PDF に対しても `InterpreterSettings.font_resolver` でシステム CJK フォントへフォールバックする構成とした。

---

## 7. `MinimalSoftwareWindow` 実イベント駆動 E2E UI テスト ＆ 視覚監査の威力

- **コールバック直接呼び出しだけでは操作バグを見逃す**:
  - Stage 1 以前は `ui.invoke_*()` を直接叩くテストが中心だったため、Repeater 再生成によるドラッグ破綻やダブルクリック不発・フォーカス喪失がテストをすり抜けていた。
  - `MinimalSoftwareWindow` へ `WindowEvent::PointerPressed` / `PointerMoved` / `PointerReleased` / `KeyPressed` を実際に注入する実イベント E2E テストへ拡張し、ワークスペース全体で **170 テスト（0 失敗）** をヘッドレスかつオフラインで高速実行できる回帰防止網を構築した。
- **オフスクリーン `--snapshot` PNG 目視監査の継続価値**:
  - 全 6 実用アプリに共通の `--snapshot <dir>` を常設し、Stage 3 完了時の全 22 枚 PNG 目視監査でも、`office-suite` の重複 `Speaker Notes` 混入や `omni-viewer` PDF モード `1280px` ツールバー幅超過といった「単体テストでは検出困難な視覚レイアウト不具合」をリリース前に確実に捕捉・修正できた。

---

## 8. 実機未検証項目チェックリスト（Windows 11 / IME / FFmpeg）

本ドキュメントのアーキテクチャおよび性能検証は Kubuntu 26.04 LTS（KDE Wayland）実機と Ubuntu 22.04 / Windows MSVC のクロス OS CI で確認済みだが、以下は実機環境での追加確認項目として明記する：

- [ ] **日本語 IME 変換確定 `Enter` 実機テスト**: Kubuntu（Fcitx5 + Mozc）および Windows 11（MS-IME）での `CommandPalette`（`LineEdit.accepted`）、`CodeTextEdit`（`preedit-text`）、Writer/Calc/Slides インライン `TextInput` の変換確定・キャンセル挙動確認
- [ ] **Windows 11 実機 GUI 確認**: 全 6 実用アプリの起動・`AsyncFileDialog`（Win32 ネイティブダイアログ親モーダル挙動）・HiDPI 125%/150%・ダークモード・ナレーター確認
- [ ] **`ffmpeg` / `ffprobe` / `ffplay` 導入環境での実メディア確認**: `video-studio` の実 MP4 書き出し・プロキシ抽出・音声プレビューおよび `omni-viewer` の `MediaPayload::FfmpegVideo` 実デコード確認（ローカル開発機には `ffmpeg` 未導入のため未検証、不在時の安全フォールバックのみ検証済）

---

## 参考情報

- [Slint 1.19 API Docs](https://docs.rs/slint/1.19.1/slint/) — `ModelNotify`, `Window::on_close_requested`, `MinimalSoftwareWindow`, `raw-window-handle-06`（確認日: 2026-12-09）
- [rfd (Rusty File Dialogs)](https://docs.rs/rfd/) — `AsyncFileDialog::set_parent`（確認日: 2026-12-09）
- [fontdb (crates.io)](https://crates.io/crates/fontdb) — v0.24.0（確認日: 2026-12-09）
- [ttf-parser (crates.io)](https://crates.io/crates/ttf-parser) — v0.25.1（確認日: 2026-12-09）
- [flate2 (crates.io)](https://crates.io/crates/flate2) — v1.1.11（確認日: 2026-12-09）
- [ab_glyph (crates.io)](https://crates.io/crates/ab_glyph) — v0.2.32（確認日: 2026-12-09）
