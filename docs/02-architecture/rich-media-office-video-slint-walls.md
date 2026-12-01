---
title: "リッチメディア・オフィススイート・動画編集で直面した Slint 1.19 + Rust の壁と実践回避パターン"
status: verified
last_updated: "2026-12-01"
slint_version: "1.19.1"
platforms: ["linux-kubuntu-26", "windows-11"]
tags: ["architecture", "pdf", "office", "video", "wgpu", "slint-walls", "phase8"]
---

# リッチメディア・オフィススイート・動画編集で直面した Slint 1.19 + Rust の壁と実践回避パターン

Phase 8 では、デスクトップ GUI 開発の中でも特に難度が高い 3 領域——**総合ドキュメント＆メディアビュアー（`apps/omni-viewer`）**、**統合オフィススイート（`apps/office-suite`: Writer / Calc / Slides）**、**ノンリニア動画エディタ（`apps/video-studio`）**——を **100% Pure-Rust（外部 C 依存ゼロ）** で設計・実装し、Kubuntu 26.04 LTS 実機およびクロス OS CI（Ubuntu 22.04 + Windows MSVC）で検証した。

本ドキュメントは、Phase 7 の壁（動的 N 列 DataGrid・レイアウトバインディングループ・IME 保護等）を超えた先で新たに直面した **Slint 1.19 + Rust の実戦の壁 7 選** と、その解決パターンおよび正直な限界を一次知見として整理する。

---

## 1. 壁 8-1: PDF・高解像度画像・動画フレームの GPU テクスチャ再アップロード＆メモリ膨張

### 直面した課題
- Slint で PDF ページ・画像・動画フレームを表示する場合、Rust 側で `SharedPixelBuffer<Rgba8Pixel>` を生成して `slint::Image::from_rgba8(...)` をプロパティへセットする。
- 高 DPI（2.0x = `1190×1684` ≈ 8 MiB/ページ）の PDF ページや動画フレームをそのまま無制限キャッシュすると `VmRSS` が数百 MiB〜数 GiB へ急増する一方、キャッシュしないとページ送り・スクラブのたびに CPU ラスタライズが走って体感がカクつく。
- さらに `hayro 0.9`（`vello_cpu`）の出力 `Pixmap` はプリマルチプライド RGBA であるため、透過背景でそのまま `Image::from_rgba8` へ渡すと境界色が暗く滲むリスクがある。

### 実践回避パターン
1. **`ByteBudgetLruCache` による厳格なバイト予算管理**（`crates/app-core/src/lru_cache.rs`）:
   - エントリ数だけでなく **累積バイト数（例: `omni-viewer` 64 MiB、`video-studio` 32 MiB）** を上限として LRU 退避し、`VmRSS` を 140〜170 MiB レンジに封じ込めた。
   - キーに `(doc_id, page_or_frame, scale_pct, rotation_deg)` を含め、PDF はズーム変更時に鮮明に再ラスタライズ、画像は GPU スケーリングで即座に拡大縮小するハイブリッド設計とした。
2. **`AtomicU64` 世代キャンセル＋`tokio::task::spawn_blocking`**:
   - PDF ページ連打・高速ズーム時に古い非同期ラスタライズ結果を破棄し、UI へ古いページが逆転表示される現象を防止。
3. **`hayro` の不透明白背景（`bg_color: WHITE`）指定**:
   - 全ピクセル `alpha = 255` となるため premultiplied RGBA と straight RGBA が一致し、追加の unpremultiply パスなしで高速かつ鮮明な PDF 表示を実現した。

---

## 2. 壁 8-2: 宣言的 UI での自由配置キャンバス（ドラッグ移動・リサイズ・パン＆ズーム）の振動問題

### 直面した課題
- `ZoomableViewport` のドラッグパン、`Slides` の要素ドラッグ移動＆コーナーリサイズ、`Video Studio` のタイムラインクリップ水平ドラッグを Slint の `TouchArea` で素朴に実装すると、`x` / `y` が動くたびに `TouchArea` 自身のローカル座標 `self.mouse-x` / `self.mouse-y` も移動してしまい、**要素が激しく振動（オシレーション）** する。

### 実践回避パターン（Anchor-Delta パターン）
- `TouchArea` の `pointer-event(ev)` で `PointerEventKind.down` を受けた瞬間に、**押下開始座標 (`drag-start-x`, `drag-start-y`) と対象要素の初期座標 (`orig-x`, `orig-y` または `orig-w`, `orig-h`) をスナップショット保存**する。
- `moved` イベントでは `orig + (self.mouse - drag-start)` を Rust コントローラへ渡し、スナップ計算・境界クランプ・非重複判定は純 Rust 側（`TimelineState::move_clip` / `SlideDeck::move_element`）で一元管理する。
- これにより、Slint の宣言的バインディングと競合せず、バインディングループも振動もゼロで滑らかなドラッグ＆リサイズを実現できた。

---

## 3. 壁 8-3: `TextEdit` 単一スタイル制約と Word 相当リッチドキュメントエディタ

### 直面した課題
- Slint 1.19 標準の `TextEdit` はウィジェット全体で単一の `font-size` / `font-weight` / `color` しか持てず、段落単位の見出し・太字・斜体・コールアウト・表・改ページを 1 つの `TextEdit` 内で混在表現できない。

### 実践回避パターン
- `apps/office-suite/src/writer.rs` で **ブロックベース構造化ドキュメントモデル（`WriterDocument` / `WriterBlock`）** を採用（`Heading1..3`, `Paragraph`, `Callout`, `BulletItem`, `Table`, `PageBreak`）。
- 中央 A4 ペーパーシート上は仮想 `ListView` で各ブロックを独立スタイル描画し、選択ブロックを右側の `TextEdit` インスペクタで IME 安全に編集する 2 ペイン構成とした。
- さらに `pdf-writer 0.15` による Pure-Rust A4 PDF 出力を実装し、そのまま `omni-viewer` でラスタライズ確認できる E2E ワークフローを確立した。
- **正直な限界**: 1 段落内の部分文字列だけ太字・赤字にするような「インライン Rich Text Span 編集（キャレット位置計算＋IME 変換中アンダーライン描画含む）」を Slint 上でゼロから作るのは依然として非常に高コストであり、業務用途ではブロック構造化エディタまたは Markdown ベース編集が現実解となる。

---

## 4. 壁 8-4: 2D スプレッドシートの毎フレーム `ModelNotify::reset()` による FPS 低下

### 実機計測で発見した壁
- `apps/office-suite`（Calc モード）の Kubuntu 26.04 LTS 実機 `--perf-probe`（毎フレームセル `B2` を更新し数式グラフを再計算）において、Rust 側の再計算時間は **`step_avg = 1.149 ms`** と極めて高速であるにもかかわらず、実効フレームレートは **`29.63 FPS`** に留まった。
- 原因は、`LazyCalcRowModel` が変更通知に **`ModelNotify::reset()`** を呼んでいたため、画面上の可視行×12 列の Slint 要素ツリーが毎フレーム全再構築されていたことにある。

### 実践指針
- 通常のユーザー操作（セル編集 1 回ごとに再計算）では `1〜3 ms` 未満で全く問題ないが、**高頻度ライブ更新（ストリーミング相場表・毎フレーム更新グリッド等）** を実装する場合は `ModelNotify::reset()` ではなく、変更があった行だけを **`ModelNotify::row_changed(row_idx)`** でピンポイント通知する設計が必須となる。

---

## 5. 壁 8-5: ノンリニア動画編集における CPU RGBA8 合成 vs WGPU 30 シェーダ合成

### 実機での知見
- `apps/video-studio` では、`V1`（メイン動画）+ `V2`（PiP オーバーレイ）+ `T1`（`tiny-skia` ベクタテロップ）+ トランジション + リアルタイムカラーグレーディング（明度・コントラスト・彩度・色温度・ビネット）を Pure-Rust CPU RGBA8 で合成し、`SharedPixelBuffer<Rgba8Pixel>` で毎フレーム Slint へ渡している。
- `640×360` プレビュー解像度であれば CPU のみでも **`7.44 ms/frame`（134.5 FPS 相当）**、実ウィンドウ描画込みで **`53.66 FPS`（`VmRSS 142.7 MiB`）** を達成した。
- 一方、`1280×720`（HD）以上になると CPU 1 スレッド合成は **`29.29 ms/frame`（34.1 FPS）** へ低下し、4K リアルタイム編集では CPU ループ＋GPU テクスチャ毎フレーム転送が明確なボトルネックになる。
- これに対し、`--features wgpu-preview` で有効化した **Slint 1.19 `wgpu_30` + `Window::set_rendering_notifier` + `Image::try_from(wgpu::Texture)`** パターンでは、カラーグレーディングとトランジションを WGSL フラグメントシェーダ内で完結させ、CPU→GPU 間のピクセル転送ゼロ（ゼロコピーテクスチャ）で描画できる。

---

## 6. 壁 8-6: クロス OS CI（外部 C ライブラリなし）と実メディアフォーマットの両立

### 直面した課題
- Linux `ubuntu-22.04` と Windows `windows-latest`（MSVC）の両 CI で、システム版 `FFmpeg` / `libpdfium` / `poppler` を要求するとリンクエラーや ABI 差異・ライセンス（LGPL/GPL）問題が多発する。

### 実践回避パターン（Pure-Rust 完結 + 実行時 CLI ブリッジ）
- **PDF 読込／書出し**: `hayro 0.9`（`#![forbid(unsafe_code)]`, MIT/Apache-2.0）+ `pdf-writer 0.15`（MIT/Apache-2.0）。
- **画像 / アニメーション**: `image 0.25` + `gif 0.14` + `png 0.18` + `tiny-skia 0.12`。
- **スプレッドシート**: `calamine 0.38`（XLSX/XLS/ODS 読込）+ `rust_xlsxwriter 0.105`（実 XLSX 書出し）+ `csv 1`。
- **動画・音声**: Pure-Rust RGBA8 コンポジタ＋Pure-Rust GIF / PNG 連番 / 16-bit Stereo WAV エクスポータを標準装備し、ホスト環境に `ffmpeg` / `ffprobe` が存在する場合のみ自動検出して拡張連携する **`FfmpegBridge`** パターンを採用した。

---

## 7. 壁 8-7: Rust 2024 Edition・`RefCell` ライフタイム・`UiTokens` 視覚検証の細かな罠

1. **Rust 2024 予約語 `gen`**: 非同期キャンセル用の世代変数名に `gen` を使うと構文エラーになるため `generation` を使用する。
2. **`if let Some(...) = state.borrow_mut()...` の一時借用延長**: `if let` の条件式で取った `RefMut` はブロック末尾まで解放されないため、内部で `state.borrow()` を呼ぶとランタイムパニックする。必ず `let hit = state.borrow_mut()...;` と別文で受けて即解放する。
3. **Slint 1.19 `Rectangle` 内子要素のデフォルト中央寄せ**: 進捗バー（`MediaTransportBar` の塗り潰しバー等）で `x: 0px;` を省略すると親の中央に配置されてしまうため、左起点バーには明示的に `x: 0px;` を指定する。
4. **ヘッドレス視覚スナップショット（`--snapshot`）の絶大な効果**: 今回もスナップショット目視検査により、スクラブバーの `x: 0px` 欠落、右インスペクタのヒストグラム右端クリップ、白背景スライドサムネイルの白文字コントラスト不足、プロパティパネルの縦ストレッチを即座に発見・修正できた。

---

## Phase 9（Windows 11 実機検証）での確認項目

- [ ] Windows 11 実機での `omni-viewer` / `office-suite` / `video-studio` 起動・Direct3D 12 / WGPU 30 描画品質確認
- [ ] Windows 11 MS-IME を用いた Writer ブロック編集・Calc 数式バー・Slides 要素テキスト入力の検証
- [ ] Windows 11 環境での `rfd` ネイティブファイルダイアログによる実 `.pdf` / `.xlsx` / `.gif` / `.png` 読み書き確認
- [ ] Windows 11 環境に `ffmpeg.exe` を配置した際の `FfmpegBridge` 検出確認

---

## 参考情報

- [hayro (crates.io)](https://crates.io/crates/hayro) — v0.9.0（Pure-Rust PDF ラスタライザ, MIT/Apache-2.0, 確認日: 2026-12-01）
- [pdf-writer (crates.io)](https://crates.io/crates/pdf-writer) — v0.15.0（Pure-Rust PDF ライター, MIT/Apache-2.0, 確認日: 2026-12-01）
- [calamine (crates.io)](https://crates.io/crates/calamine) — v0.38.0（Pure-Rust Excel/ODS リーダー, MIT, 確認日: 2026-12-01）
- [rust_xlsxwriter (crates.io)](https://crates.io/crates/rust_xlsxwriter) — v0.105.0（Pure-Rust XLSX ライター, MIT/Apache-2.0, 確認日: 2026-12-01）
- [image (crates.io)](https://crates.io/crates/image) — v0.25.10（Pure-Rust 画像デコーダ, MIT/Apache-2.0, 確認日: 2026-12-01）
- [Slint 1.19 API Docs](https://docs.rs/slint/1.19.1/slint/) — `wgpu_30`, `SharedPixelBuffer`, `ModelNotify`（確認日: 2026-12-01）
