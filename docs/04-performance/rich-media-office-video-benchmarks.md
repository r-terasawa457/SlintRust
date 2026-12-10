---
title: "Phase 8 リッチメディア・オフィススイート・動画編集の Kubuntu 26.04 LTS 実機計測・ベンチマーク"
status: verified
last_updated: "2026-12-09"
slint_version: "1.19.1"
platforms: ["linux-kubuntu-26"]
tags: ["performance", "benchmarks", "pdf", "spreadsheet", "video", "wgpu", "phase8"]
---

# Phase 8 リッチメディア・オフィススイート・動画編集の Kubuntu 26.04 LTS 実機計測・ベンチマーク

Phase 8 で実装した超高難度デスクトップアプリ 3 本（`apps/omni-viewer`・`apps/office-suite`・`apps/video-studio`）について、Kubuntu 26.04 LTS（KDE Wayland / Rust `1.100.1` / Slint `1.19.1`）上の `--profile release-thin`（`lto = "thin"`, `strip = true`）ビルドで実機計測した一次データを記録する。

---

## 1. 実機サマリー（`--profile release-thin` / 60 フレーム実ウィンドウ `--perf-probe`）

| アプリ / モード | バイナリサイズ | 起動時間 (`startup_ms`) | 実機 60f FPS | `step_avg` / `P95` | `VmRSS` | 特徴的な負荷内容 |
| :--- | ---: | ---: | ---: | ---: | ---: | :--- |
| **`omni-viewer`** | **`33.05 MiB`** (`34,654,600 B`) | `178.3 ms` | **`45.58 FPS`** | `6.888` / `11.168 ms` | **`168.0 MiB`** | 起動時 PDF 初期ラスタライズ＋60f 360p 動画 RGBA8 毎フレーム転送 |
| **`office-suite`** | **`29.16 MiB`** (`30,573,072 B`) | **`51.3 ms`** | `29.63 FPS` | **`1.149`** / `1.515 ms` | **`109.1 MiB`** | 毎フレーム `B2` 更新→数式グラフ再計算→`ListView` `reset()`＋連動グラフ更新 |
| **`video-studio` (CPU RGBA8)** | **`26.51 MiB`** (`27,794,864 B`) | **`67.0 ms`** | **`53.66 FPS`** | `8.522` / `15.776 ms` | **`142.7 MiB`** | `640×360` マルチトラック合成（V1+V2 PiP+T1+色補正）＋毎フレーム転送 |
| **`video-studio` (`wgpu-preview`)** | **`32.56 MiB`** (`34,141,736 B`) | **`59.9 ms`** | **`48.59 FPS`** | `10.066` / `16.083 ms` | **`154.3 MiB`** | WGPU 30 WGSL ゼロコピーテクスチャ（`+6.05 MiB` で WGPU 30 統合） |

> [!NOTE]
> - `omni-viewer` の起動時間 `178.3 ms` には、起動直後の `pdf-writer` サンプル PDF 生成および `hayro 0.9` による 1 ページ目の初回ラスタライズ時間が含まれる。
> - `office-suite` は Rust 側の再計算＋同期が `1.149 ms` と極めて高速だが、`LazyCalcRowModel` で毎フレーム `ModelNotify::reset()` を呼ぶため可視グリッド再構築により `29.63 FPS` となった（通常のセル編集操作では体感ゼロ遅延）。高頻度ストリーミング表では `ModelNotify::row_changed(r)` へ切り替えるべきことが数値で裏付けられた。
> - `video-studio --features wgpu-preview` では `wgpu::Texture` への WGSL シェーダ描画がゼロコピーで動作する一方、現状の `sync_playhead_and_preview` が VU メータ算出を兼ねて CPU 側 `compose_frame` も呼んでいるため `step_avg = 10.066 ms` となっている。VU 算出を独立させれば GPU プレビュー時の CPU 負荷は `1 ms` 未満へ落とせる。

---

## 2. ヘッドレス計算・I/O ベンチマーク（`--bench` / `release-thin`）

### 2.1 `omni-viewer --bench`（PDF・画像・Markdown・動画）

| ベンチマーク項目 | 実測値 | 備考 |
| :--- | ---: | :--- |
| サンプル 4 ページ PDF 生成（`pdf-writer 0.15`） | **`0.09 ms`** | メモリ内 A4 4 ページ生成 |
| `hayro 0.9` 4 ページ PDF ラスタライズ（1.0x コールド） | **`18.11 ms`** | 平均 `4.53 ms/page`（Pure-Rust CPU） |
| `hayro 0.9` 4 ページ PDF（`ByteBudgetLruCache` ヒット） | **`0.620 ms`** | **コールド比 29.2x 高速化** |
| `hayro 0.9` HiDPI 2.0x (`1190×1684`) Page 0 | **`15.47 ms`** | 60 FPS 以内で 1 ページ高解像度描画 |
| `1920×1080` PNG デコード（`image 0.25`, `260.7 KB`） | **`19.84 ms`** | Pure-Rust RGBA8 展開 |
| 大規模 Markdown パース（5,940 行 / 2,700 ブロック） | **`1.81 ms`** | `pulldown-cmark 0.13` |
| 60 フレーム 360p 動画デコード | **`266.54 ms`** | **`4.44 ms/frame`（`225.1 FPS` 相当）** |

### 2.2 `office-suite --bench`（Calc 数式・XLSX・PDF 出力）

| ベンチマーク項目 | 実測値 | 備考 |
| :--- | ---: | :--- |
| **Calc 10,001 セル依存グラフ再計算** | **`6.34 ms`** | 2,000 行×5 列（`SUM` 範囲＋連鎖乗算＋総合計） |
| **実 XLSX 書出し**（1,000 行 / 4,000 セル, `rust_xlsxwriter 0.105`） | **`6.11 ms`** | 数式・書式付き実 `.xlsx` ZIP 生成 |
| **実 XLSX 読込**（1,000 行 / 4,000 セル, `calamine 0.38`） | **`10.82 ms`** | ワークシート解析＋数式復元＋再計算 |
| **Writer 500 ブロック A4 PDF 出力**（`pdf-writer 0.15`） | **`0.93 ms`** | `76,082 B` マルチページ PDF |
| **Slides 20 スライド 16:9 PDF 出力**（`pdf-writer 0.15`） | **`0.18 ms`** | `20,279 B` ランドスケープ PDF |

### 2.3 `video-studio --bench`（NLE 合成・書き出し・タイムライン）

| ベンチマーク項目 | 実測値 | 備考 |
| :--- | ---: | :--- |
| CPU RGBA8 マルチトラック合成 `640×360` (30 フレーム) | **`223.09 ms`** | **`7.44 ms/frame`（`134.5 FPS`）** |
| CPU RGBA8 マルチトラック合成 `1280×720` HD (10 フレーム) | **`292.88 ms`** | **`29.29 ms/frame`（`34.1 FPS`）** |
| Pure-Rust アニメーション GIF 書き出し（24f, `320×180`, `365 KB`） | **`190.05 ms`** | `gif 0.14` 減色＋LZW 圧縮込み |
| Pure-Rust 44.1 kHz 16-bit Stereo WAV ミックスダウン（88,200 samples） | **`4.55 ms`** | RIFF/WAVE 合成・フェード・書き出し |
| 1,000 クリップ タイムライン アクティブ検索（1,000 クエリ） | **`0.87 ms`** | `0.87 µs/query` |

---

## 3. Stage 3（P0/P1 機能強化＋最適化後）再計測 ＆ Phase 8 基準との前後比較（2026-12-09）

Stage 1〜3（PR #6〜#11）では、Phase 8 で特定した 2 大ボトルネック（`office-suite` の毎フレーム `ModelNotify::reset()` および `video-studio --features wgpu-preview` 時の不要な CPU `compose_frame` 呼び出し）を解消した上で、日本語 TrueType 埋込み PDF 出力（`fontdb` + `ttf-parser` + `flate2`）、`ab_glyph` 実フォントテロップ、複数シート XLSX、動的トラック＋Solo/マーカー/In-Out、`hayro` テキスト検索＆`/Outlines` TOC パース等の P0/P1 機能を全面実装した。以下は Kubuntu 26.04 LTS（KDE Wayland / Rust `1.100.1` / Slint `1.19.1`）での `--profile release-thin` 再計測結果である。

### 3.1 バイナリサイズ ＆ ライブ 60 フレーム `--perf-probe` 前後比較

| アプリ / モード | バイナリサイズ (`release-thin`) | Phase 8 比 | `startup_ms` | 実機 60f FPS (前 → 後) | `step_avg` (前 → 後) | `step_p95` | `VmRSS` (前 → 後) |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **`omni-viewer`** | **`35.63 MiB`** (`37,360,688 B`) | `+2.58 MiB` | `157.3 ms` | `45.58` → **`51.57 FPS`** | `6.888` → `7.740 ms` | `12.299 ms` | `168.0` → `192.6 MiB` |
| **`office-suite`** | **`32.50 MiB`** (`34,080,384 B`) | `+3.34 MiB` | `69.4 ms` | `29.63` → **`45.49 FPS` (+53.5%)** | `1.149` → **`0.208 ms` (5.5x)** | **`0.277 ms`** | `109.1` → `112.8 MiB` |
| **`video-studio` (CPU)** | **`28.18 MiB`** (`29,546,144 B`) | `+1.67 MiB` | `108.6 ms` | `53.66` → **`51.03 FPS`** | `8.522` → `9.253 ms` | `17.054 ms` | `142.7` → `162.2 MiB` |
| **`video-studio` (`wgpu-preview`)** | **`34.28 MiB`** (`35,949,208 B`) | `+1.72 MiB` ※1 | **`49.3 ms`** | `48.59` → **`49.00 FPS`** | `10.066` → **`0.052 ms` (193.6x)** | **`0.073 ms`** | `154.3` → **`119.8 MiB` (-34.5 MiB)** |

- **※1**: Stage 3 の CPU 版（`28.18 MiB`）に対する `wgpu-preview` 統合コストは **`+6.10 MiB`**。
- **検証 1（`office-suite` 増分再計算＋`ModelNotify::row_changed(r)` の実測効果）**:
  - Phase 8 で「`ModelNotify::reset()` を `row_changed(r)` へ変えれば FPS が劇的に上がる」と仮説立てた通り、逆依存グラフ増分再計算＋行単位通知へ移行した結果、**`step_avg` が `1.149 ms` → `0.208 ms`（5.5 倍高速）**、実効フレームレートが **`29.63 FPS` → `45.49 FPS`（+53.5%）** へ明確に改善した。
- **検証 2（`video-studio --features wgpu-preview` の CPU 合成スキップ実測効果）**:
  - Phase 8 で「VU 算出を独立させて CPU `compose_frame` をスキップすれば CPU 負荷は 1 ms 未満になる」と予測した通り、`compute_audio_vu` 分離後は **`step_avg` が `10.066 ms` → `0.052 ms`（193.6 倍高速）**、`P95` も **`16.083 ms` → `0.073 ms`（220.3 倍高速）**、常駐メモリも **`154.3 MiB` → `119.8 MiB`（-34.5 MiB）** へ劇的に低減した。

### 3.2 ヘッドレス `--bench` 前後比較（`release-thin`）

| アプリ / 項目 | Phase 8 基準 | Stage 3 再計測 | 変化と技術要因 |
| :--- | ---: | ---: | :--- |
| `omni-viewer`: PDF 4 ページ 1.0x コールド | `18.11 ms` | **`43.57 ms`** | 4 章 `/Outlines` TOC パース＋OS CJK `font_resolver` 初期化込み |
| `omni-viewer`: PDF 4 ページ LRU ヒット | `0.620 ms` | **`0.628 ms`** | **コールド比 69.4x 高速化** |
| `omni-viewer`: PDF HiDPI 2.0x Page 0 | `15.47 ms` | **`13.59 ms`** | `Arc<Pdf>` 解析結果キャッシュ効果でむしろ高速化 |
| `omni-viewer`: 1080p PNG デコード / 5k Markdown / 60f 360p 動画 | `19.84 ms` / `1.81 ms` / `4.44 ms/f` | **`17.39 ms`** / **`2.23 ms`** / **`4.36 ms/f` (`229.4 FPS`)** | 機能追加後も同等〜高速水準を維持 |
| `office-suite`: Calc 10,001 セル再計算 | `6.34 ms` | **`12.08 ms`** | 逆依存グラフ構築・拡張関数（`VLOOKUP`/`SUMIF`/`COUNTIF`/`IFERROR`）対応込み |
| `office-suite`: XLSX 1,000 行 書出 / 読込 | `6.11` / `10.82 ms` | **`8.75`** / **`16.75 ms`** | 複数シート・列幅・数値書式対応込み |
| `office-suite`: **Writer 500 ブロック PDF 出力** | `0.93 ms` (`76 KB`) | **`75.32 ms` (`3.23 MB`)** | **OS 日本語 TrueType フォント（`CIDFontType2` + `FlateDecode`）初回抽出＆埋込み** |
| `office-suite`: **Slides 20 枚 PDF 出力** | `0.18 ms` (`20 KB`) | **`2.28 ms` (`2.96 MB`)** | **`OnceLock` 圧縮フォントキャッシュヒットにより 2 回目以降は `2.28 ms` で完了** |
| `video-studio`: CPU 合成 360p (30f) / 720p (10f) | `7.44` / `29.29 ms/f` | **`8.66` (`115.5 FPS`)** / **`29.76 ms/f` (`33.6 FPS`)** | `ab_glyph` 実フォントアンチエイリアス合成＋動的マルチトラック合成込み |
| `video-studio`: GIF 24f / WAV 44.1kHz / 1k クリップ検索 | `190.05` / `4.55` / `0.87 ms` | **`194.19`** / **`4.71`** / **`0.88 ms`** | ほぼ変化なし |

> [!TIP]
> **Pure-Rust 日本語 PDF 出力のトレードオフ実測**:
> OS 日本語 TrueType フォントを `fontdb` + `ttf-parser` + `flate2` で丸ごと `CIDFontType2` 埋込みすると、豆腐（文字化け）ゼロの完全な日本語 PDF を Pure-Rust で生成できる一方、出力サイズは `~3.0 MiB` になる（`OnceLock` キャッシュにより 2 回目以降の生成時間は **`2.28 ms`** と極めて高速）。配布 PDF のファイルサイズを数十 KB へ抑えたい業務要件では、使用グリフのみを抽出するフォントサブセット化（`subsetter` クレート等）の追加が次の最適化ポイントとなる。

### 3.3 Stage 3 オフスクリーン視覚監査（`--snapshot` 全 13 枚）で発見・修正した不具合

`office-suite`（5 枚）・`omni-viewer`（5 枚）・`video-studio`（3 枚）の全 PNG を目視検査した結果、以下の 2 件のレイアウト不具合をリリース前に検出・修正し、再生成 PNG で解消を確認した。

1. **`office-suite`**:
   - Slides 用の `Speaker Notes` パネルが誤って Writer 左アウトライン・Writer 中央下部・Calc 右サイドバーの 3 箇所に重複挿入されており、Calc では `Supported Functions` カードと重なっていた → 重複 3 箇所を撤去し、Slides のみに限定（副次効果でバイナリサイズも約 `129 KB` 縮小）。
   - Calc 右サイドバーのチャート範囲入力 `LineEdit` 2 列が既定 `min-width` により右端からはみ出していた → `min-width: 0px;` を付与して綺麗に収めた。
2. **`omni-viewer`**:
   - PDF モード時にページ送りと `Single`/`Grid`/`Find` ボタンが増えるため、`1280px` 幅ウィンドウで右端の `About` ボタンが画面外へ押し出され、ページ番号 `LineEdit` も上寄りになっていた → ツールバーの余白・ボタン幅をコンパクト化し、`LineEdit` を `VerticalLayout { alignment: center; }` で上下中央揃えに修正。

---

## 4. 再現コマンド

```bash
cargo build --profile release-thin -p omni-viewer -p office-suite -p video-studio
./target/release-thin/omni-viewer --bench
./target/release-thin/office-suite --bench
./target/release-thin/video-studio --bench
./target/release-thin/omni-viewer --perf-probe --redraw-frames 60
./target/release-thin/office-suite --perf-probe --redraw-frames 60
./target/release-thin/video-studio --perf-probe --redraw-frames 60

# WGPU 30 シェーダプレビュー比較
cargo build --profile release-thin -p video-studio --features wgpu-preview
./target/release-thin/video-studio --perf-probe --redraw-frames 60
```

## Phase 9（Windows 11 実機検証）での確認項目
- [x] Kubuntu 26.04 LTS（KDE Wayland）での Phase 8 基準 ＆ Stage 3 機能強化・最適化後 `release-thin` 再計測・`wgpu-preview` 比較・全 13 枚 `--snapshot` 目視監査完了
- [ ] Windows 11 実機での 3 アプリ `--profile release-thin` バイナリサイズ・起動時間・Direct3D/WGPU 30 FPS・Working Set メモリ計測
