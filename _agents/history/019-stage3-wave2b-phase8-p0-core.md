# 019 — Stage 3 Wave 2b: Phase 8 実用 3 アプリ P0 コア直接操作・データ安全性向上

- **日付**: 2026-12-03
- **ブランチ**: `feat/stage3-wave2b-phase8-p0-core`（起点 `main`: `b9c8df4` / PR #8 マージ後）
- **対象範囲**: ルート `Cargo.toml`, `apps/office-suite`, `apps/video-studio`, `apps/omni-viewer`

## 1. 背景と目的

Stage 2 UX レビュー（`_agents/history/016-stage2-usecase-and-ux-review.md`）で抽出した Phase 8 実用 3 アプリ（Office Suite / Video Studio / Omni Viewer）の P0 コア課題（インライン直接編集、日本語フォント実描画・PDF 埋め込み、独立 Undo・Dirty 保存、実動画エンコード・タイムライン直接トリミング/スクロール/カーソルズーム、遅延フォルダ読込・HiDPI PDF・GIF DisposalMethod 等）を一括実装・検証する。

## 2. 主な変更内容

### 2.0 ワークスペース依存（オフライン `Cargo.lock` 整合）
- ルート `Cargo.toml` に既存 `Cargo.lock` と整合する Pure-Rust クレート 4 種を登録:
  - `ab_glyph = "0.2"`（`video-studio` タイトル文字ラスタライズ）
  - `flate2 = "1"`（`office-suite` PDF フォントストリーム圧縮）
  - `fontdb = { version = "0.24", default-features = false, features = ["std", "fs"] }`（3 アプリ共通 OS 日本語フォント検出）
  - `ttf-parser = "0.25"`（`office-suite` TrueType グリフ幅・CMAP・TTC→SFNT 抽出）

### 2.1 `apps/office-suite`
- **Writer インライン編集 & ファイル保存/読込 (`src/writer.rs`, `ui/main.slint`, `src/controller.rs`)**:
  - A4 比率中央寄せ用紙（`794px`）上で各ブロックを直接 `TextInput` 編集可能にし、800ms テキスト Undo コアレッシング（IME 破壊を防ぐためモデル再書き戻しなし）を実装。
  - 新規ブロック追加時のデフォルト空文字化、ブロック種別・フォントサイズ・文字色変更、`Ctrl+O` / `Ctrl+S` による `.md` / `.json` 保存・読込（`from_markdown` 含む）を実装。
- **Calc 増分再計算・書式・列幅・横スクロール (`src/calc.rs`, `ui/main.slint`, `src/controller.rs`)**:
  - 逆依存グラフ（`deps` / `rev_deps`）による `set_cell_input_incremental` と `ModelNotify::row_changed(r)` 部分更新を実装。
  - `NumberFormat::Comma`・カンマ桁区切り、太字切替、列幅リサイズ、ドラッグ可能な水平スクロールバー、キーボード移動（矢印/`Tab`/`Enter`/`F2`/`Delete`）およびセル内インライン `TextInput` を追加。
- **Slides 直接操作・z-order・プレゼンモード (`src/slides.rs`, `ui/main.slint`, `src/controller.rs`)**:
  - キャンバス要素ダブルクリックによるインライン `TextInput` 編集、8 方向リサイズハンドル＋動的リサイズカーソル、ドラッグ中の 1 要素部分更新、塗り/枠/文字色インスペクタ、z-order 操作（`bring_to_front` / `send_backward` / `send_to_back` / `duplicate_element`）を実装。
  - フルスケール `PresentationOverlay`（`PageDown`/`PageUp`/`B` ブラックアウト・ホバーバー）を強化。
- **モジュール独立 Undo & Pure-Rust 日本語 PDF 出力 (`src/pdf_export.rs`, `src/controller.rs`)**:
  - Writer / Calc / Slides それぞれ独立した `UndoStack` と Dirty トラッキングを導入。
  - `extract_single_sfnt_from_ttc` + `fontdb` + `OnceLock` Flate キャッシュ + `pdf-writer 0.15` Type0 / `CIDFontType2` (`Identity-H`) + `/ToUnicode` (`UnicodeCmap<u16>`) により、日本語テキストの文字化け・豆腐なし PDF 出力およびグリフ幅ベースの行折り返し、Slides 楕円（3 次ベジェ）・枠線描画を実装。

### 2.2 `apps/video-studio`
- **実テキスト合成 & アスペクト比維持リサイズ (`src/compositor.rs`)**:
  - `ab_glyph` + `fontdb` + `OnceLock` グリフキャッシュによる日本語・ラテン文字のアンチエイリアス Lower-Third タイトル合成（`draw_title_lower_third`）を実装。
  - 取り込み画像のレターボックス・バイリニアリサイズと音声専用 VU 計算 `compute_audio_vu` を追加。
- **実 FFmpeg MP4 パイプ出力 & キャンセル時クリーンアップ (`src/exporter.rs`)**:
  - 240/180 フレーム固定上限を撤去し、raw RGBA 標準入力パイプ + 一時 WAV 音声ミクスダウンの `export_mp4_via_ffmpeg` を実装。
  - GIF / MP4 / WAV すべてでキャンセル時の途中出力ファイル自動削除に対応。
- **タイムライン直接操作 & WGPU 最適化 (`ui/main.slint`, `src/controller.rs`)**:
  - 水平スクロール/パン（中ボタンドラッグ、`Shift+ホイール`、ドラッグ可能スクロールバー）、`Ctrl+ホイール` カーソル基準ズーム（`zoom-timeline-at`）、可視範囲クリップカリング＆動的ルーラー目盛を実装。
  - クリップ左右端の直接トリミング（`ClipDragMode::{Move, TrimLeft, TrimRight, Pan}`）＋黄色スナップガイド線＋1 トラック部分更新、`Ripple Del`、トラック種別対応インスペクタ（`video`/`overlay`/`audio`、800ms Undo コアレッシング、`!title-edit-focused` IME 保護）、`Export...` 設定ダイアログ、実時間 `Instant` 再生（自動追従スクロール）を実装。
  - `wgpu-preview` モード時は CPU `compose_frame` をスキップし `compute_audio_vu` + `request_redraw()` で軽量駆動。

### 2.3 `apps/omni-viewer`
- **遅延フォルダ読込・検索/ソート・PDF CJK フォールバック (`src/pdf_backend.rs`, `src/media_engine.rs`)**:
  - `MediaPayload::LazyFile` によるメタデータのみの O(N) フォルダ遅延インデックス（`open_local_folder` / `ensure_materialized`）と画像二重デコード撤去を実装。
  - `parse_pdf_document` (`Arc<Pdf>`) キャッシュと `InterpreterSettings.font_resolver` による OS CJK フォントフォールバックを追加。
  - GIF デコーダを `DisposalMethod`（`Keep`/`Background`/`Previous`）とフレーム単位 `delays_ms` 対応へ修正。
- **リアクティブ Viewport・HiDPI PDF・クリップボード・SingleInstance (`ui/main.slint`, `src/controller.rs`, `src/main.rs`)**:
  - `actual-viewport-width`/`height` から `base-img-width`/`height` をリアクティブ算出する方式へ刷新し、ウィンドウリサイズ・ペイン開閉（`Ctrl+B` / `Ctrl+I`）・フルスクリーン（`F11`）時に即時フィット追従。
  - `Open Folder`（`Ctrl+Shift+O`）、複数ファイル選択（`pick_files()`）、サイドバー検索・ソート（`Name`/`Size`/`Type`）、画像モード矢印キー前後移動、`Fit` / `Fit W` / `100%` 切替、PDF ページ直接ジャンプ、HiDPI 考慮 PDF ラスタライズ＋120ms ズームデバウンス＋次ページ先読み、60 件上限撤去（`LazyThumbnailModel`）、ヒストグラムキャッシュ、`Ctrl+C` クリップボードコピー（画像 RGBA / Markdown テキスト）、`SingleInstanceGuard` 起動引数転送＆250ms ポーリングを実装。

## 3. 検証結果（ローカル）

- `cargo test --workspace --no-fail-fast --offline`: **153 / 153 PASS**（既存 147 件 + Wave 2b 新規 6 件：`office-suite` +2、`video-studio` +1、`omni-viewer` +3）
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: **0 warnings**
- `cargo check -p video-studio --features wgpu-preview --offline`: **0 errors**
- 同期 `rfd::FileDialog` 残存確認（実用 6 アプリ）: **0 件**
- 7 アプリ `--bench`（`ui-showcase`, `data-studio`, `log-workbench`, `md-studio`, `office-suite`, `video-studio`, `omni-viewer`）: **全 `status=ok`**
  - `office-suite`: `calc_10k_cells recalc_ms=65.25`, `pdf_export writer_500blk_ms=395.33 slides_20_ms=5.60`
  - `video-studio`: `compositor_360p_30f fps=36.8`, `timeline_1k_clips elapsed_ms=4.70`
  - `omni-viewer`: `pdf_hayro_4pages cold_1x_ms=205.49 lru_hit_1x_ms=0.495`, `video_60frames_360p throughput_fps=73.8`
