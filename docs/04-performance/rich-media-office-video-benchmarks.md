---
title: "Phase 8 リッチメディア・オフィススイート・動画編集の Kubuntu 26.04 LTS 実機計測・ベンチマーク"
status: verified
last_updated: "2026-12-01"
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

## 3. 再現コマンド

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
- [ ] Windows 11 実機での 3 アプリ `--profile release-thin` バイナリサイズ・起動時間・Direct3D/WGPU 30 FPS・Working Set メモリ計測
