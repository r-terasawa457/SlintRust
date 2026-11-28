---
title: "Phase 2 初期パフォーマンス実測ログ（Kubuntu 26.04 LTS / Wayland）"
status: verified
last_updated: "2026-11-28"
slint_version: "1.19.1"
platforms: ["linux-kubuntu-26"]
tags: ["performance", "benchmark", "binary-size", "memory", "wayland"]
---

# Phase 2 初期パフォーマンス実測ログ（Kubuntu 26.04 LTS / Wayland）

Phase 2 で構築した `apps/ui-gallery`（7 ページ構成、1,000 件初期リストモデル・テーブル・標準ウィジェット一式・`AboutSlint` を含む）を用いて、**Kubuntu 26.04.1 LTS（KDE Plasma / Wayland）実機での初回計測**を行った結果を記録する。

---

## 1. 計測条件

- **日時**: `2026-11-28`
- **OS / セッション**: Ubuntu 26.04.1 LTS / KDE Plasma / Wayland（`wayland-0`）
- **ツールチェーン**: `rustc 1.100.1` / `cargo 1.100.1`
- **Slint**: `1.19.1`（既定 feature: `backend-default` (`winit`), `renderer-femtovg`, `renderer-software`, `accessibility`, `system-tray`, `std`）
- **Cargo プロファイル**: デフォルト `--release`（`opt-level = 3`, `lto = false`, `strip = false`, `codegen-units = 16`）

---

## 2. 実測結果サマリー

### 2.1 ビルド時間とリリースバイナリサイズ

| 項目 | 実測値 | 備考 |
| :--- | :--- | :--- |
| クリーン・リリースビルド時間（`cargo build --release --offline`） | **3m 04s**（`real 184.30s`） | 初回依存クレート全体ビルド込み |
| リリースバイナリサイズ（`target/release/ui-gallery`） | **34 MiB**（`35,485,696` bytes） | デフォルト release プロファイル（未 strip） |
| `strip` 後バイナリサイズ | **26 MiB**（`26,367,704` bytes） | シンボル除去のみ（LTO / feature 削減なし） |

### 2.2 Wayland 起動確認とアイドル時メモリ（`VmRSS` / `VmHWM`）

リリースバイナリを Wayland コンポジタへ接続して起動し、起動約 2.5 秒後の `/proc/<pid>/status` を取得した結果（両バックエンドとも標準エラー出力ゼロ・正常稼働・正常終了を確認）。

| `SLINT_BACKEND` | 起動状態 | `VmRSS`（実メモリ） | `VmHWM`（ピーク RSS） | 標準エラー出力 |
| :--- | :--- | :--- | :--- | :--- |
| `winit-femtovg`（OpenGL GPU） | 正常稼働 | **131,180 kB（約 128.1 MiB）** | **131,180 kB** | なし |
| `winit-software`（CPU 描画） | 正常稼働 | **42,252 kB（約 41.3 MiB）** | **42,252 kB** | なし |

---

## 3. 実測から得られた重要な知見

1. **「最小 ~2–4 MB」とデフォルト構成のギャップ**:
   - Phase 1 の机上調査で見かけた「~2–4 MB」は最小構成＋サイズ最適化時の数値であり、Slint 1.19 の**既定 feature すべて有効＋デフォルト `--release` プロファイル**では未 strip で **34 MiB**、strip 後でも **26 MiB** になることが実機で確認できた。
   - 主な要因は、`renderer-femtovg` と `renderer-software` の両方同梱、`accessibility`（`accesskit`/`atspi`/`zbus`）、`system-tray`（`ksni`）、ICU テキストデータ（`icu_*`）、`parley`/`fontique`/`resvg`/`image` 等の依存群、および `lto` / `opt-level = "z"` 未設定による。
   - Phase 3 では `profile.release` チューニング（`lto = true`, `codegen-units = 1`, `strip = true`, `opt-level = "z"`）や不要 feature の絞り込みでどこまで削減できるかを定量検証する価値が高い。
2. **`winit-femtovg` vs `winit-software` の約 3 倍の RSS 差**:
   - OpenGL GPU 描画の `winit-femtovg` は約 **128.1 MiB** であるのに対し、CPU 描画の `winit-software` は約 **41.3 MiB**（約 1/3）と非常に省メモリだった。
   - OpenGL ドライバ（Mesa 等）と GPU コンテキスト／シェーダキャッシュのマッピングが RSS に大きく寄与するため、「軽量常駐ユーティリティ」と「滑らかなアニメーション重視アプリ」でレンダラ選定方針を分ける判断材料になる。
3. **Kubuntu 26 LTS（KDE Wayland）での安定起動**:
   - `winit-femtovg` / `winit-software` ともに Wayland 環境でエラー・警告ゼロで起動できた（Tauri/WebKitGTK 系で問題になりやすい DMA-BUF 衝突エラー等は発生せず）。

---

## 4. Phase 3 以降の追加計測項目

- [x] `profile.release` 最適化（`lto = "thin"` / `"fat"`, `codegen-units = 1`, `opt-level = "z"`, `strip = true`）および feature 削減によるバイナリサイズ変化の実測 → 詳細は [バイナリサイズ最適化と Cargo プロファイル・Feature 削減の実測](binary-size-and-profile-optimization.md) を参照
- [x] `winit-femtovg-wgpu`（`--features wgpu`）および `winit-skia`（`--features skia`）のビルド時間・サイズ・RSS 比較 → 詳細は [描画レンダラ実機比較と 10,000 件リスト・ランタイムベンチマーク](renderer-and-runtime-benchmarks.md) を参照（日本語フォント描画品質の目視比較は継続）
- [x] 10,000 件 `ListView` 高速スクロール時・検索フィルタ実行時のフレーム応答性・メモリ増分計測 → [renderer-and-runtime-benchmarks.md](renderer-and-runtime-benchmarks.md) に記録済み
- [x] コールド／ウォーム起動時間（初回フレーム描画まで）の精密計測 → [renderer-and-runtime-benchmarks.md](renderer-and-runtime-benchmarks.md) に記録済み
- [ ] Windows 11 実機での同一条件計測と OS 間比較
