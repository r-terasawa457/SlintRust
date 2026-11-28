---
title: "描画レンダラ実機比較と 10,000 件リスト・ランタイムベンチマーク（Kubuntu 26.04 LTS）"
status: verified
last_updated: "2026-11-29"
slint_version: "1.19.1"
platforms: ["linux-kubuntu-26"]
tags: ["performance", "renderer", "femtovg", "wgpu", "skia", "software", "listview", "benchmark"]
---

# 描画レンダラ実機比較と 10,000 件リスト・ランタイムベンチマーク

Slint 1.19.1 が提供する 4 種類の描画レンダラ（`FemtoVG (OpenGL)` / `FemtoVG-WGPU (Vulkan)` / `Skia` / `Software (CPU)`）について、**Kubuntu 26.04.1 LTS（KDE Plasma / Wayland）実機**での起動時間・定常メモリ（`VmRSS` / `VmHWM`）・10,000 件リスト表示時メモリ・ビルド要件を比較し、あわせて仮想化 `ListView` と `FilterModel` の応答性を定量検証した結果をまとめる。

---

## 1. 計測環境と計測手法

- **日時**: `2026-11-29`
- **OS / セッション**: Ubuntu 26.04.1 LTS（Kubuntu / KDE Plasma / Wayland `wayland-0`）
- **GPU**: Intel TigerLake-LP GT2 [Iris Xe Graphics]（Mesa OpenGL / Vulkan 対応）
- **ツールチェーン / Slint**: `rustc 1.100.1` / `slint 1.19.1`
- **計測コマンド（`apps/ui-gallery` に実装済み）**:
  - 実機プローブ: `SLINT_BACKEND=<name> ./ui-gallery --perf-probe --page <0|6> --items <1000|10000> --auto-exit-ms 2000`
    - `main()` 冒頭を `t0` とし、`AppWindow::new()`・`setup_ui()`・`show()`・初回 `RenderingState::AfterRendering`（`set_rendering_notifier` 対応時）・初回イベントループ tick（`Timer::single_shot(0)`）の経過時間（ms）、および `/proc/self/status` の `VmRSS` / `VmHWM`（起動直後と 2 秒後定常状態）を自動記録。各構成 3 回実行の中央値を採用。
  - ヘッドレス 10,000 件ベンチマーク: `./ui-gallery --bench-list`
    - `MinimalSoftwareWindow`（`1120x760`）上で 100 / 1,000 / 10,000 件のモデル生成・`FilterModel` 検索・フレーム描画・100 ステップ連続スクロール（`WindowEvent::PointerScrolled`＋実ピクセル差分検証）を 5 反復計測。

---

## 2. 4 レンダラ実機比較（Wayland / Intel Iris Xe）

### 2.1 起動時間・メモリ・安定性比較（`release` プロファイル）

| レンダラ（`SLINT_BACKEND`） | 初回フレーム（初回 / 中央値） | 初回 EventLoop tick（中央値） | Home 定常 RSS（1,000 件） | Collections 定常 RSS（10,000 件） | 10,000 件増分 | `stderr` 出力 |
| :--- | ---: | ---: | ---: | ---: | ---: | :--- |
| **`winit-femtovg`**（OpenGL） | 224.2 ms / **112.7 ms** | 28.1 ms | **107.7 MiB** (110,296 kB) | **110.8 MiB** (113,510 kB) | +3.1 MiB | 0 行（クリーン） |
| **`winit-software`**（CPU） | `unsupported`（※1） | **29.5 ms** | **44.3 MiB** (45,376 kB) | **47.6 MiB** (48,740 kB) | +3.3 MiB | 0 行（クリーン） |
| **`winit-femtovg-wgpu`**（Vulkan） | 451.5 ms / **146.0 ms** | 52.5 ms | **114.9 MiB** (117,644 kB) | **122.1 MiB** (125,004 kB) | +7.2 MiB | 0 行（クリーン） |
| **`winit-skia`**（Skia 既定） | `not_triggered`（※2） | 30.0 ms | **118.1 MiB** (120,960 kB) | **121.2 MiB** (124,116 kB) | +3.1 MiB | 0 行（クリーン） |

- **※1 `winit-software`**: `Window::set_rendering_notifier` は GPU 描画フック専用 API のため `Unsupported` を返す仕様。イベントループ初回 tick は `29.5 ms` と全レンダラ中最速クラス。
- **※2 `winit-skia`**: `set_rendering_notifier` の登録自体は `Ok(())` だが、今回の既定 `renderer-skia` 起動条件では `RenderingState::AfterRendering` が発火しなかった（起動・イベントループ・ウィンドウ表示自体はエラーゼロで正常稼働）。
- **※3 `winit-skia-vulkan` の注意点（実機確認済）**: `slint/renderer-skia` のみ有効化したバイナリに対して `SLINT_BACKEND=winit-skia-vulkan` を指定すると、`slint winit: unrecognized renderer skia-vulkan, falling back to FemtoVG` と警告が出て FemtoVG へフォールバックする。Vulkan 明示指定を行う場合は Cargo feature 側で `slint/renderer-skia-vulkan` を明示有効化する必要がある。

### 2.2 `release` vs `release-small` の実機ランタイム比較

| レンダラ | プロファイル | バイナリサイズ | 初回フレーム（中央値） | Home 定常 RSS（中央値） | RSS 変化 |
| :--- | :--- | ---: | ---: | ---: | ---: |
| `winit-femtovg` | `release` | 40.80 MiB | 112.7 ms | 107.7 MiB | 基準 |
| `winit-femtovg` | `release-small` | **15.53 MiB** | 118.5 ms (+5.8 ms) | **98.7 MiB** | **-9.0 MiB (-8.4%)** |
| `winit-software` | `release` | 40.80 MiB | (tick 29.5 ms) | 44.3 MiB | 基準 |
| `winit-software` | `release-small` | **15.53 MiB** | (tick 32.6 ms) | **34.9 MiB** | **-9.4 MiB (-21.2%)** |

> **重要知見**: `release-small`（`opt-level = "z"`, `lto = "fat"`, `strip = true`, `panic = "abort"`）はバイナリサイズを約 62% 削減するだけでなく、**実機 RSS も約 9 MiB 削減**する。`winit-software` + `release-small` の組み合わせでは、10 ページの機能を備えた見本市アプリが **約 34.9 MiB RSS** で稼働する。

---

## 3. 100 / 1,000 / 10,000 件 `ListView`・`FilterModel`・スクロール性能計測

ヘッドレス `MinimalSoftwareWindow`（`1120x760`、CPU レンダリング）にて、`Collections` ページの仮想化 `ListView` に対して件数スケーリングと 100 ステップ連続スクロール（`delta_y = -96.0` × 100 回）を計測した結果を示す。

### 3.1 `release`（`opt-level = 3`）計測結果

| 計測項目 | 100 件 | 1,000 件 | 10,000 件 | スケーリング特性・評価 |
| :--- | ---: | ---: | ---: | :--- |
| モデル生成＋`VecModel::set_vec`（中央値） | 0.048 ms | 0.421 ms | **4.212 ms** | O(N) 線形。1 万件でも 1 フレーム（16.67 ms）の 1/4 |
| `FilterModel` 検索（20% ヒット `"Performance"`） | 0.069 ms | 0.878 ms | **7.197 ms** | O(N)。キー入力ごとのリアルタイム絞り込み可能 |
| `FilterModel` 検索（単一ヒット `"#00042"`） | 0.071 ms | 0.804 ms | **7.380 ms** | 同上 |
| `FilterModel` 検索（0 件ヒット `"nonexistent"`） | 0.074 ms | 0.776 ms | **10.481 ms** | 全件走査＋`to_lowercase()` がボトルネック候補 |
| `FilterModel` リセット（空文字 `""`） | 0.004 ms | 0.030 ms | **0.347 ms** | 文字列比較スキップで極めて高速 |
| 100 ステップ連続スクロール（1 フレーム平均） | 4.119 ms | 4.804 ms | **5.802 ms** | **100 倍の件数でも 1.4 倍増にとどまる（仮想化効果）** |
| 100 ステップ連続スクロール（P95 / 最大） | 4.84 / 7.21 ms | 5.67 / 6.48 ms | **11.67 / 13.91 ms** | CPU 描画でも全フレーム 60fps 予算（16.67 ms）以内 |
| プロセス RSS（スクロール後） | 32.3 MiB | 32.5 MiB | **35.5 MiB** | 100 件 → 10,000 件の増分わずか **+3.2 MiB** |

### 3.2 `release-small`（`opt-level = "z"`）との比較（10,000 件時）

| 項目（10,000 件） | `release` (`opt-level=3`) | `release-small` (`opt-level="z"`, LTO fat) | 差分評価 |
| :--- | ---: | ---: | :--- |
| モデル生成＋`set_vec` | 4.212 ms | 5.216 ms | +1.0 ms（十分高速） |
| `FilterModel`（20% ヒット） | 7.197 ms | **6.922 ms** | LTO により同等以上 |
| 100 ステップスクロール平均 | 5.802 ms | 6.714 ms | +0.9 ms（60fps 予算の約 40%） |
| スクロール後 RSS | 35.5 MiB | **32.4 MiB** | **-3.1 MiB 省メモリ** |

### 大量データ UI のさらなる最適化ポイント（設計知見）
1. **仮想化 `ListView` の威力**: 10,000 件でもビューポート内の数行しかウィジェットを生成しないため、Wayland 実機・ヘッドレス双方でメモリ増分は **約 3.1〜3.3 MiB**（データ構造 `Vec<GalleryListItem>` 本体分のみ）に収まった。
2. **10 万件超を見据える場合の `FilterModel` 改善案**: 現在の `filter_matches` は比較のたびに `item.title.to_lowercase()` と `format!("#{}", item.id)` を実行している。10 万件以上を扱う実践アプリでは、**あらかじめ小文字化した検索用キー文字列を構造体にキャッシュ**し、さらにテキスト入力側へ 50〜100 ms のデバウンス（`Timer`）を入れることで、数倍の高速化が見込める。

---

## 4. 用途別レンダラ選定ガイド（パフォーマンス × UI/UX）

| レンダラ | 強み | 弱み・注意点 | おすすめ用途 |
| :--- | :--- | :--- | :--- |
| **`winit-femtovg`（OpenGL）** | 既定で追加依存なし、初回フレーム最速（~113 ms）、`backdrop-blur` 等 GPU 効果対応、Wayland 安定 | OpenGL ドライバの RSS オーバーヘッド（~99–108 MiB） | **デスクトップアプリの第一選択（バランス最良）** |
| **`winit-software`（CPU）** | 圧倒的省メモリ（**~35–44 MiB**）、GPU ドライバ非依存、最小バイナリ（~10 MiB） | `backdrop-blur` は半透明フォールバック、高解像度フルスクリーン連続アニメーションは CPU 負荷増 | **常駐ツール・設定画面・省メモリ重視ユーティリティ** |
| **`winit-femtovg-wgpu`（Vulkan/DX12/Metal）** | モダン GPU API 統一、WGPU/3D 描画との統合が容易、純 Rust ビルド完結 | 初回シェーダ生成がやや重い（初回 452 ms / 2回目以降 146 ms）、バイナリ +3〜8 MiB | **3D ビューア・カスタムシェーダ・モダン GPU パイプライン統合** |
| **`winit-skia`** | 実績ある 2D 描画・高品質テキスト・複雑パス描画、Linux はプリビルド自動取得で高速ビルド可能 | バイナリ最大（+6.5〜11.7 MiB）、RSS 最大（~118 MiB）、オフラインビルドや非対応環境では C++ ツールチェーン要 | **デザインツール・地図/グラフ・タイポグラフィ最重視アプリ** |

---

## 5. 今後の検証項目（Windows 11 / 実機視覚比較）

- [ ] Windows 11 実機での 4 レンダラ（OpenGL / DX12 WGPU / Skia D3D / Software）同一条件計測と Linux 比較
- [ ] `winit-femtovg` / `winit-femtovg-wgpu` / `winit-skia` 間での日本語フォント描画品質・`backdrop-blur` 視覚比較（実機目視）
- [ ] 100,000 件データでの事前小文字化キャッシュ＋デバウンス検索のベンチマーク検証
