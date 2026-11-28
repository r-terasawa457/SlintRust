---
title: "バイナリサイズ最適化と Cargo プロファイル・Feature 削減の実測（Kubuntu 26.04 LTS）"
status: verified
last_updated: "2026-11-29"
slint_version: "1.19.1"
platforms: ["linux-kubuntu-26"]
tags: ["performance", "binary-size", "lto", "cargo-profile", "features"]
---

# バイナリサイズ最適化と Cargo プロファイル・Feature 削減の実測

Phase 2 の初期計測で明らかになった「机上調査で見かける数 MB 級」と「既定 `--release` の 34〜40 MiB」のギャップを解明するため、**Cargo リリースプロファイル最適化（LTO / `opt-level = "z"` / `strip` / `panic = "abort"`）** と **Slint 1.19.1 の Cargo feature 絞り込み** の効果を Kubuntu 26.04.1 LTS 実機で定量計測した結果をまとめる。

---

## 1. 計測条件

- **日時**: `2026-11-29`
- **OS / ターゲット**: Ubuntu 26.04.1 LTS（Kubuntu / KDE Plasma / Wayland） / `x86_64-unknown-linux-gnu`
- **ツールチェーン**: `rustc 1.100.1` / `cargo 1.100.1`
- **Slint**: `1.19.1`
- **計測対象**:
  1. `apps/ui-gallery`（5 カテゴリ 10 ページ・全標準ウィジェット・独自 `DataTable`・`png` スナップショット・ベンチマークフック込みの実アプリ規模）
  2. `experiments/size-bench`（`Button` / `LineEdit` / `Text` / `AboutSlint` のみを持つ実用最小デスクトップウィンドウ。`default-features = false` で feature 差分を純粋分離）

### 検証した Cargo プロファイル（ルート `Cargo.toml`）

| プロファイル | 設定 | 狙い |
| :--- | :--- | :--- |
| `release`（既定） | `opt-level = 3`, `lto = false`, `strip = false`, `codegen-units = 16`, `panic = "unwind"` | ベースライン・高速ビルド |
| `release-thin` | `inherits = "release"`, `lto = "thin"`, `strip = true` | 速度・ビルド時間・サイズのバランス型 |
| `release-small` | `inherits = "release"`, `opt-level = "z"`, `lto = "fat"`, `codegen-units = 1`, `strip = true`, `panic = "abort"` | 配布バイナリ最小化特化 |

---

## 2. `apps/ui-gallery` のプロファイル・レンダラ別サイズ比較

| 構成 | プロファイル | バイナリサイズ | バイト数 | `.text` (bytes) | 既定 `release` 比 | ビルド時間（目安） |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: |
| `ui-gallery`（既定） | `release` | **40.80 MiB** | 42,779,536 | 30,259,746 | 基準 (100%) | 1m 20s |
| `ui-gallery`（既定） | `release-thin` | **31.46 MiB** | 32,985,600 | 32,094,420 | **-22.9%** | 3m 28s |
| `ui-gallery`（既定） | `release-small` | **15.53 MiB** | 16,279,224 | 15,586,291 | **-61.9%** | 3m 58s |
| `ui-gallery` + `wgpu` | `release` | **48.60 MiB** | 50,960,552 | 36,209,521 | +19.1% | 1m 42s |
| `ui-gallery` + `wgpu` | `release-small` | **18.37 MiB** | 19,263,288 | 18,456,294 | **-55.0%** | 2m 24s |
| `ui-gallery` + `skia` | `release` | **52.53 MiB** | 55,077,688 | 39,423,575 | +28.7% | 1m 03s |
| `ui-gallery` + `skia` | `release-small` | **22.08 MiB** | 23,157,760 | 22,294,612 | **-45.9%** | 2m 08s |

> **注記（ビルド時間）**: 初回プロファイル切替時は依存クレート再コンパイルを含む。`ui-gallery + skia` は `skia-bindings 0.157.0` の Linux プリビルドバイナリ自動取得が機能し、`clang`/`cmake`/`ninja` 未導入の環境でも約 1〜2 分でビルドできた。

### プロファイル最適化で得られた重要知見
1. **`release-small` で約 62% 削減（40.80 MiB → 15.53 MiB）**:
   - `strip = true` + `lto = "thin"` のみ（`release-thin`）ではシンボル除去と軽量最適化で `-22.9%` にとどまるが、`opt-level = "z"` + `lto = "fat"` + `codegen-units = 1` + `panic = "abort"` を組み合わせることで `.text` セクション自体がほぼ半減（30.3 MB → 15.6 MB）した。
2. **バイナリ縮小がランタイム RSS も直接削減する（実機確認済）**:
   - Wayland 実機計測（[renderer-and-runtime-benchmarks.md](renderer-and-runtime-benchmarks.md) 参照）では、`release-small` にすることで `winit-femtovg` の定常 RSS が **107.7 MiB → 98.7 MiB（-9.0 MiB）**、`winit-software` が **44.3 MiB → 34.9 MiB（-9.4 MiB）** と約 9 MiB 省メモリ化した。コードページ（`.text`）の mmap 領域自体が縮小される効果である。
3. **ランタイム速度への影響は軽微**:
   - 初回フレーム描画時間は `winit-femtovg` で `112.7 ms` → `118.5 ms`（+5.9 ms）、10,000 件 `FilterModel` 検索は `7.20 ms` → `6.92 ms`（LTO により同等以上）であり、デスクトップ UI 用途で体感差はほぼない。

---

## 3. `experiments/size-bench` による Feature 削減マトリクス

`slint 1.19.1` の既定 feature（`default`）は `std`, `backend-default`, `renderer-femtovg`, `renderer-software`, `accessibility`, `compat-1-2`, `system-tray` のすべてを有効化する。これらを `default-features = false` から必要最小限へ絞った結果は以下の通り。

| Feature 構成 | 有効化する Slint features | `release` | `release-small` | `slint-default` (`release-small`) 比 |
| :--- | :--- | ---: | ---: | ---: |
| `slint-default` | `slint/default`（全既定機能） | 29.95 MiB | **12.17 MiB** | 基準 (100%) |
| `femtovg-only` | `std`, `backend-winit`, `renderer-femtovg`, `compat-1-2` | 23.15 MiB | **10.47 MiB** | -14.0% |
| `software-only` | `std`, `backend-winit`, `renderer-software`, `compat-1-2` | 23.60 MiB | **10.47 MiB** | -14.0% |
| `software-wayland-min` | `std`, `backend-winit-wayland`, `renderer-software`, `compat-1-2` | 22.20 MiB | **9.87 MiB** | **-18.9%** |
| `wgpu-only` | `std`, `backend-winit`, `renderer-femtovg-wgpu`, `compat-1-2` | — | **12.98 MiB** | +6.7% |
| `skia-only` | `std`, `backend-winit`, `renderer-skia`, `compat-1-2` | — | **16.20 MiB** | +33.1% |

### 「数 MB（~2–4 MB）」と実デスクトップアプリ（~10–16 MiB）のギャップ解明
- Slint 1.19 のデスクトップ構成では、**`parley` / `fontique`（国際化テキストシェーピング・システムフォント検索）、`icu_*`（Unicode テキストデータ）、`resvg` / `usvg`（SVG アイコン描画）、`winit`（Wayland/X11 ウィンドウ管理）** が基盤としてリンクされる。
- そのため、X11・アクセシビリティ・トレイ・GPU レンダラをすべて外した `software-wayland-min` + `release-small` でも、Linux デスクトップ向け単一静的リンクバイナリの現実的な下限は **約 9.87 MiB** となる。
- 記事等で見かける「2〜4 MB」は、組込み向け（`no_std` + ビットマップフォント事前焼き込み + ウィンドウマネージャ不要）や旧バージョン構成の数値であり、**日本語フォント・IME・アクセシビリティ・HiDPI を備えた実用デスクトップアプリでは 10〜18 MiB（`release-small` 適用時）が基準値**と捉えるのが正確である（それでも Electron の 150〜300 MB 配布物と比べれば約 1/10〜1/15 と極めて軽量）。

---

## 4. 実務向け推奨設定ガイド

| アプリ種別 | 推奨プロファイル | 推奨 Feature 方針 | 想定サイズ目安 |
| :--- | :--- | :--- | :--- |
| **一般デスクトップアプリ（推奨既定）** | `release-small`（配布 CI 時） / `release`（開発時） | `slint/default`（`accessibility` 維持、必要に応じて `renderer-software` を外して単一レンダラ化） | **11〜16 MiB** |
| **軽量常駐ユーティリティ（省メモリ最優先）** | `release-small` | `backend-winit` + `renderer-software`（+ 必要に応じ `accessibility`, `system-tray`） | **10〜13 MiB**（RSS ~35 MiB） |
| **高品位タイポグラフィ・複雑 2D 描画重視** | `release-small` | `backend-winit` + `renderer-skia`（+ `accessibility`） | **16〜22 MiB** |
| **3D / カスタムシェーダ連携（WGPU）** | `release-small` | `backend-winit` + `renderer-femtovg-wgpu` | **13〜18 MiB** |

> **UI/UX 観点の注意**: `accessibility` を外すと約 1.5〜2 MiB 削減できるが、AccessKit（スクリーンリーダー・OS 支援技術連携）が無効になる。「使いやすいグラフィカル UI」を重視する配布アプリでは、**まず `release-small` プロファイル適用で 60% 削減し、`accessibility` は極力残す**方針を推奨する。

---

## 5. 未検証項目（Windows 11 / 今後）

- [ ] Windows 11（MSVC ツールチェーン）での同一プロファイル（`release` / `release-thin` / `release-small`）による `.exe` サイズ計測と Linux との差異比較
- [ ] `cargo-bloat` 等によるクレート別シンボル占有率の詳細内訳調査
- [ ] UPX 圧縮や配布インストーラ（MSI / AppImage / `.deb`）サイズ比較
