# 014: Phase 8 超高難度デスクトップアプリ 3 領域（総合ビュアー・オフィススイート・動画編集）実装・実戦の壁検証

- **記録日**: 2026-12-01
- **位置づけ**: Phase 7 の実用アプリ 3 本を超え、デスクトップ GUI 開発の最難関 3 領域（PDF/画像/Markdown/動画統合ビュアー、Word/Excel/PowerPoint 相当の統合オフィススイート、マルチトラック・ノンリニア動画エディタ）を **100% Pure-Rust（外部 C ライブラリ依存ゼロ）＋任意 CLI/WGPU 30 拡張** で設計・実装し、Slint 1.19 + Rust の限界・回避パターン・Kubuntu 26.04 LTS 実測値を一次知見として体系化した記録。
- **関連ブランチ**: `feat/rich-media-and-office-phase8`

---

## 1. 共通基盤クレートの拡張

1. **`crates/app-core/src/lru_cache.rs`**:
   - `ByteBudgetLruCache<K, V>`（バイト予算＋最大エントリ数による LRU 退避、ヒット/ミス/退避統計、単体テスト 3 本）。PDF ページラスタ・高解像度画像・動画スクラブフレームの `VmRSS` 膨張を防止。
2. **`crates/ui-kit`**（外部依存ゼロを維持）:
   - `src/timeline_state.rs`（`TimelineState`: マルチトラック管理、スナップ＆非重複移動、左右トリム、プレイヘッド分割、複製・削除、Mute/Lock、カラーグレーディング・トランジション、アクティブクリップ検索、単体テスト 3 本）。
   - `ui/media/zoomable_viewport.slint`（`ZoomableViewport`: アンカー差分ドラッグパン＋ホイールズーム＋リセット）および `ui/media/transport_bar.slint`（`MediaTransportBar`: 再生/一時停止/コマ送り/スクラブバー/倍速/ループ）。

---

## 2. 実装した超高難度デスクトップアプリ 3 本

1. **`apps/omni-viewer`（総合ドキュメント＆メディアビュアー）**:
   - **PDF**: `pdf-writer 0.15` による 4 ページ内蔵サンプル PDF 生成＋ローカル `.pdf` 読込、`hayro 0.9`（Pure-Rust, `#![forbid(unsafe_code)]`）によるズーム追従ラスタライズ、`AtomicU64` 世代キャンセル＋Tokio 非同期描画、`ByteBudgetLruCache`（64 MiB）。
   - **画像**: `image 0.25` による PNG/JPEG/WebP/GIF/BMP デコード、90° 回転、`ZoomableViewport`、8 ビン輝度ヒストグラム。
   - **Markdown**: `pulldown-cmark 0.13` 構造化ブロック仮想 `ListView`。
   - **動画 / アニメーション**: Pure-Rust 60 フレーム動画＆アニメーション GIF 再生、`MediaTransportBar`、ホスト `ffmpeg`/`ffprobe` 自動検出ブリッジ（`FfmpegBridgeStatus`）。
   - 日英 `@tr`、`AboutSlint`、Command Palette (`Ctrl+K`)、単体＋UI テスト 8 本。
2. **`apps/office-suite`（統合オフィススイート: Writer / Calc / Slides）**:
   - **Writer**: Slint `TextEdit` 単一スタイル制約を超える構造化リッチブロックモデル（`Heading1..3`, `Paragraph`, `Callout`, `BulletItem`, `Table`, `PageBreak`）、A4 ペーパーシート、太字・斜体・配置・並べ替え、Markdown 出力、**Pure-Rust A4 PDF 出力（`pdf-writer 0.15`）**。
   - **Calc**: 2D 仮想グリッド（`LazyCalcRowModel` + 固定 `A..L` ヘッダ + 横スクロール + `fx` 数式バー）、再帰下降数式パーサ＋トポロジカル依存グラフ再計算（`SUM`/`AVERAGE`/`MIN`/`MAX`/`COUNT`/`IF`/`ROUND`/`ABS`/`CONCAT`・範囲 `A1:E1`・循環参照 `#CYCLE!`・`#DIV/0!`）、**リアルタイム連動 `MiniBarChart`**、**実 XLSX 入出力（`calamine 0.38` + `rust_xlsxwriter 0.105`）＆ CSV 出力**。
   - **Slides**: 16:9 自由配置キャンバス（クリック選択・アンカー差分ドラッグ移動・コーナーリサイズ・Z 順・プロパティインスペクタ）、フルウィンドウ **Presentation モード（`F5`）**、**16:9 マルチページ PDF 出力（`pdf-writer`）**。
   - 共通 `UndoStack`、日英 `@tr`、`AboutSlint`、Command Palette、単体＋UI テスト 9 本。
3. **`apps/video-studio`（ノンリニア動画エディタ）**:
   - 4 トラック（`V2 Overlay`, `V1 Main`, `T1 Titles`, `A1 Audio` 波形バー付）タイムライン UI（ズーム・スナップ・ドラッグ移動・左右トリム・プレイヘッド分割 `S`・複製・削除・Mute/Lock）。
   - Pure-Rust CPU RGBA8 マルチトラックコンポジタ（`V1` + `V2` PiP + `tiny-skia` `T1` テロップ + トランジション 5 種 + リアルタイムカラーグレーディング 5 プリセット＆スライダー + ステレオ VU メータ）。
   - オプショナル **`--features wgpu-preview`**: Slint 1.19 `wgpu_30` + `RenderingNotifier` + `Image::try_from(wgpu::Texture)` による WGSL カラーグレーディングシェーダ描画を Kubuntu 26.04 LTS 実機で稼働検証。
   - 非同期バックグラウンド書き出し（進捗バー＆`AtomicBool` 即時キャンセル）：Pure-Rust アニメーション GIF（`gif 0.14`）・PNG 連番・44.1 kHz 16-bit Stereo WAV ミックスダウン＋`FfmpegBridge`。
   - 単体＋UI テスト 5 本。

---

## 3. Kubuntu 26.04 LTS 実機計測サマリー（`--profile release-thin`）

| アプリ | サイズ | 起動 | 実機 60f FPS | `step_avg` / `P95` | `VmRSS` | 主要 `--bench` 結果 |
| :--- | ---: | ---: | ---: | ---: | ---: | :--- |
| `omni-viewer` | `33.05 MiB` | `178.3 ms` | **`45.58 FPS`** | `6.888` / `11.168 ms` | `168.0 MiB` | PDF 4p `18.11 ms`→LRU `0.620 ms` (29x) / 1080p PNG `19.84 ms` |
| `office-suite` | `29.16 MiB` | **`51.3 ms`** | `29.63 FPS` | `1.149` / `1.515 ms` | **`109.1 MiB`** | 10k セル再計算 **`6.34 ms`** / 1k 行 XLSX W `6.11 ms`・R `10.82 ms` |
| `video-studio` (CPU) | `26.51 MiB` | `67.0 ms` | **`53.66 FPS`** | `8.522` / `15.776 ms` | `142.7 MiB` | 360p 合成 `7.44 ms` (`134.5 FPS`) / 720p `29.29 ms` (`34.1 FPS`) |
| `video-studio` (`wgpu30`) | `32.56 MiB` | `59.9 ms` | **`48.59 FPS`** | `10.066` / `16.083 ms` | `154.3 MiB` | WGPU 30 WGSL ゼロコピーテクスチャ（`+6.05 MiB`） |

---

## 4. ドキュメント・CI 同期

- 新規ドキュメント:
  - `docs/02-architecture/rich-media-office-video-slint-walls.md`
  - `docs/04-performance/rich-media-office-video-benchmarks.md`
- 既存同期: `docs/README.md`, `docs/references/sources.md`, `README.md`, `.github/workflows/ci.yml`（Linux / Windows MSVC 両ジョブの `clippy` と `--bench` に Phase 8 の 3 アプリを追加）。
- 視覚スナップショット目視検証（`_agents/working/snapshots-p8/`）で `MediaTransportBar` 左起点 `x: 0px`・ヒストグラム右端幅・白背景スライドサムネイル文字色・インスペクタ縦整列を検出・修正済み。
- 持ち越し: Windows 11 実機検証（MS-IME・Win32 トレイ/通知・Direct3D/WGPU 30 実機計測・NSIS/MSI）。
