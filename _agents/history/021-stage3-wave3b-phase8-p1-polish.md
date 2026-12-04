# 021 — Stage 3 Wave 3b: Phase 8 実用 3 アプリ P1 パワーユーザー機能実装

- **日付**: 2026-12-04
- **ブランチ**: `feat/stage3-wave3b-phase8-p1-polish`（起点 `main`: `83c016b` / PR #10 マージ後）
- **対象範囲**: `crates/ui-kit`, `apps/office-suite`, `apps/video-studio`, `apps/omni-viewer`

## 1. 背景と目的

Stage 2 UX レビュー（`_agents/history/016-stage2-usecase-and-ux-review.md`）で抽出した P1 改善項目のうち、残る Phase 8 実用 3 アプリ（`office-suite`, `video-studio`, `omni-viewer`）および最小限の共有基盤拡張（`ui-kit` の `TimelineState` / `MediaTransportBar`）を一括実装・検証する。

オフライン `Cargo.lock` 整合を維持し、新規外部依存のダウンロードはゼロ（`apps/video-studio/Cargo.toml` にワークスペース既存の `serde` / `serde_json` 参照を追加、`crates/ui-kit/Cargo.toml` はゼロ依存維持）。

## 2. 主な変更内容

### 2.1 共有クレート（`crates/ui-kit`）
- **`crates/ui-kit/src/timeline_state.rs`**:
  - `TimelineTrack.solo`、`TimelineMarker`、`TimelineState.{markers, in_point_sec, out_point_sec, selected_track_id}` を追加。
  - `TrackKind` 単位の Solo＋Mute 判定 `is_track_active`（`active_clips_at` に反映）、`toggle_track_solo`、`select_clip_range`、`delete_selected_clips`、`ripple_delete_selected_clips`、マーカー CRUD・前後ジャンプ（`prev_marker_time`/`next_marker_time`）、In/Out 範囲（`set_in_point`/`set_out_point`/`clear_in_out`/`in_out_range`）、マーカー・In/Out へのスナップ対象追加を実装。
- **`crates/ui-kit/ui/media/transport_bar.slint`**:
  - 後方互換の音量・ミュート UI（`show-volume-controls` 既定 `false`、`muted`, `volume`, `audio-status-label`, `toggle-mute()`, `set-volume(float)`）を追加。

### 2.2 `apps/office-suite`
- **共通・永続化 (`src/controller.rs`, `src/main.rs`, `src/snapshot.rs`, `ui/main.slint`)**:
  - `ClipboardBackend` 接続、Recent Files ポップオーバー、`Ctrl+Shift+S`（Save As）を追加。
- **Writer (`src/writer.rs`, `src/pdf_export.rs`, `ui/main.slint`, `src/controller.rs`)**:
  - 3 ペイン開閉可能 Outline＋`VerticalSplitHandle`（`"writer-outline"`）、2D テーブルセル編集（行/列の追加・削除）、`Ctrl+F`/`Ctrl+H` 検索・置換バー、タイトル編集 Undo コアレス、アクティブ色スウォッチ、PDF 出力での罫線・背景付き真テーブル描画を実装。
- **Calc (`src/calc.rs`, `ui/main.slint`, `src/controller.rs`)**:
  - `FormulaError::{Na, Value}`、`&` 文字列連結、2D 範囲引数、`IFERROR` / `AND` / `OR` / `COUNTIF` / `SUMIF` / `VLOOKUP`、`$` 考慮の相対参照シフト `shift_formula_references`、範囲選択＋TSV `Ctrl+C`/`X`/`V`＋ステータスバー集計（Count/Sum/Avg）、複数シートタブ（`CalcWorkbook`＋XLSX 複数シート入出力・列幅/書式出力）、数式編集中セルクリック参照挿入、折りたたみ可能チャート＋任意範囲/`Use Selection`、行/列挿入削除、列ソート、1 行目固定（Freeze Row 1）を実装。
- **Slides (`src/slides.rs`, `src/pdf_export.rs`, `ui/main.slint`, `src/controller.rs`)**:
  - スライド並替え・16:9 ミニチュアサムネイル、5px スマートガイド/スナップ＋ステージ整列＋テキスト整列（左/中央/右）、スピーカーノート編集＆`PresentationOverlay`（`N` キー切替）、PDF 出力の角丸矩形（3 次ベジェ）＆テキスト整列整合を実装。

### 2.3 `apps/video-studio`
- **タイムライン・編集体験 (`ui/main.slint`, `src/controller.rs`, `src/compositor.rs`)**:
  - 動的トラック対応の縦 `Flickable`（`content-height`/`content-y`）、トラック追加（`+V`/`+T`/`+A`）・削除・並替え・Solo（`S`）・選択、トラック跨ぎドラッグ（`timeline-lane-pointer-move-xy`）、`Ctrl+Click`/`Shift+Click` 複数選択、一括 Delete / Ripple Delete、`J`/`K`/`L` シャトル再生（逆再生・倍速）、マーカー（`M`, `[`/`]`）、In/Out 点（`I`/`O`/`Clr I/O`）＋In/Out 範囲書き出しトグルを実装。
  - コンポジタからハードコードされた `track_id == 0` 判定を撤去し、最下層の有効 Video トラックをベース・上位を PiP とする動的合成へ刷新（Solo+Mute 反映）。
- **メディア I/O・プロジェクト永続化 (`src/media_io.rs`, `src/project.rs`, `src/exporter.rs`, `src/main.rs`)**:
  - Pure-Rust RIFF/WAVE デコーダ（波形ピーク生成）、アニメ GIF プロキシデコーダ、任意 `ffprobe`/`ffmpeg` 動画プロキシ抽出＋`ffplay` 非同期音声プレビュー（不在時・テスト時は安全に no-op）、`.slproj` JSON 保存/読込（`Ctrl+S`/`Ctrl+Shift+S`/`Ctrl+O`）＋Recent Projects、言語設定（`settings.language`）永続化を実装。

### 2.4 `apps/omni-viewer`
- **PDF バックエンド強化 (`src/pdf_backend.rs`, `src/sample_assets.rs`, `ui/main.slint`, `src/controller.rs`)**:
  - `hayro_interpret::Device` 実装によるページテキスト抽出・`Ctrl+F` 検索ジャンプ、`hayro_syntax` による `/Outlines` TOC パース＆ジャンプ（サンプル PDF に 4 章ブックマーク追加）、システム CJK フォントのファミリ名フォールバック改善、実サムネイル画像キャッシュ、PDF 連続スクロールモード（`Single`/`Cont`）を実装。
- **Markdown / ギャラリー / 動画拡張 (`src/media_engine.rs`, `ui/main.slint`, `src/controller.rs`)**:
  - Markdown の真 2D テーブルグリッド・コードブロック言語バッジ＋`Copy` ボタン・引用左バー・タスクチェック・水平線・見出しアウトライン・`Ctrl+F` 検索ハイライト＆スクロールジャンプを実装。
  - 4 列仮想化グリッドギャラリー（`Grid`）、左サイドバー `Thumbs`/`Outline` タブ＆Recent パス一覧、`mp4/mkv/webm/mov/avi/m4v` 対応の `MediaPayload::FfmpegVideo`＋`ffprobe` パーサ（`ffmpeg` 不在時は安全なスレート描画フォールバック）、`MediaTransportBar` の音量/ミュート（`M` キー）連携を実装。

## 3. 検証結果（ローカル）

- `cargo test --workspace --no-fail-fast --offline`: **170 / 170 PASS（0 失敗）**
  - Wave 3b 新規追加テスト 10 件:
    - `ui-kit` (+1): `wave3b_solo_range_select_markers_and_in_out_work`
    - `office-suite` (+2): `wave3b_extra_functions_shift_refs_multisheet_and_structural_ops`, `ui_wave3b_writer_table_find_calc_range_sheets_and_slides_notes_reorder`
    - `video-studio` (+4): `parses_ffprobe_duration_and_rational_fps`, `decodes_pcm16_wav_and_computes_waveform_peaks`, `slproj_json_roundtrip_preserves_tracks_solo_markers_and_in_out`, `ui_wave3b_dynamic_tracks_solo_shuttle_markers_in_out_project_and_locale_persist`
    - `omni-viewer` (+3): `wave3b_pdf_text_search_outlines_and_cjk_fallback_work`, `wave3b_ffprobe_parser_and_graceful_video_fallback_work`, `ui_wave3b_pdf_outlines_find_continuous_md_copy_gallery_video_volume_and_recents`
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: **0 warnings**
- `cargo check -p video-studio --features wgpu-preview --offline`: **0 errors**
- 同期 `rfd::FileDialog` 残存確認（`apps/` 配下）: **0 件**
- Phase 8 3 アプリ `--bench`（debug ビルド）: **全 `status=ok`**
  - `office-suite`: `calc_10k_cells recalc_ms=68.20`, `xlsx_roundtrip_1k_rows write_ms=37.76 read_ms=72.89`, `pdf_export writer_500blk_ms=396.04 slides_20_ms=7.53`
  - `video-studio`: `compositor_360p_30f avg_ms=25.37 fps=39.4`, `compositor_720p_10f avg_ms=97.14 fps=10.3`, `export_pure_rust gif_ms=1054.60 wav_ms=11.66`, `timeline_1k_clips elapsed_ms=4.95`
  - `omni-viewer`: `pdf_hayro_4pages cold_1x_ms=205.01 lru_hit_1x_ms=0.587 hidpi_2x_page0_ms=125.83`, `image_1080p_png decode_ms=158.60`, `markdown_5k_lines parse_ms=13.51`, `video_60frames_360p avg_frame_ms=13.97 throughput_fps=71.6`
