---
title: "カスタム描画・リアルタイム 2D 可視化 ＆ WGPU 30 GPU テクスチャ埋込み実機計測"
status: verified
last_updated: "2026-11-30"
slint_version: "1.19.1"
platforms: ["windows-11", "linux-kubuntu-26"]
tags: ["performance", "custom-rendering", "realtime-plot", "wgpu", "60fps"]
---

# カスタム描画・リアルタイム 2D 可視化 ＆ WGPU 30 GPU テクスチャ埋込み

システムモニター、波形表示、ログ頻度グラフ、画像処理プレビューなどの実用デスクトップアプリでは、標準ウィジェットだけでなく **高頻度更新のカスタム描画** が必要になる。本記事では Slint 1.19.1 における 3 つのアプローチの使い分けと、Kubuntu 26.04 LTS（KDE Wayland）での実機 60 FPS・メモリ・バイナリサイズ実測値をまとめる。

---

## 1. Slint 1.19 におけるカスタム描画 3 パターンの比較

| アプローチ | 実装箇所（本リポジトリ） | 対応レンダラ | 特徴・強み | 推奨用途 |
| :--- | :--- | :--- | :--- | :--- |
| **A. Slint `Path` / 宣言的 `Rectangle`** | `crates/ui-kit/ui/charts/mini_charts.slint` | 全レンダラ | ベクタ描画・HiDPI 完全追従・コード最小 | 静的〜低頻度の棒グラフ・スパークライン（数十点） |
| **B. 純 Rust RGBA8 ラスタライズ + `SharedPixelBuffer`** | `crates/ui-kit/src/realtime_plot.rs` + `RealtimePlotCanvas` | **全レンダラ（FemtoVG / WGPU / Skia / Software）** | **UI ノード数 1 個固定**・1,000 点以上でも 1〜2 ms で 60 FPS 描画・依存ゼロ・バイナリ増加ゼロ | リアルタイム時系列グラフ・波形・ヒートマップ・2D キャンバス（最も汎用性が高い） |
| **C. `slint::wgpu_30` + `Image::try_from(wgpu::Texture)`** | `apps/app-starter/src/wgpu_canvas.rs` (`--features wgpu-embed`) | **WGPU 30 (`renderer-femtovg-wgpu`)** | GPU シェーダ（WGSL）で描画したテクスチャを CPU 経由なしで Slint UI へ埋込み可能 | 3D ビューポート・リアルタイム動画/画像フィルタ・高負荷シェーダ可視化 |

---

## 2. 純 Rust `RealtimePlotEngine` の設計（`crates/ui-kit`）

`crates/ui-kit` の「Slint 依存ゼロ」設計を維持するため、描画エンジンは純 Rust で RGBA8 バイト列（`Vec<u8>`）を返す構造とした。

- **描画パイプライン**:
  1. テーマ連動の背景クリア（`as_chunks_mut::<4>()`）＋ 4×6 グリッド描画
  2. 系列ごとの半透明エリア塗りつぶし（線形補間サンプリング）
  3. アンチエイリアス線分描画（Xiaolin Wu ベースのサブピクセルカバレッジ合成）
  4. ホバー X 比率（`0.0..=1.0`）に応じた垂直クロスヘア線＋交点ハイライト円＋`inspect_at_ratio()` による正確値逆算
- **Slint への流し込み**:
  ```rust
  let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&rgba, width, height);
  ui.set_plot_image(slint::Image::from_rgba8(buf));
  ```
- これにより、データ点数が 300 点でも 1,000 点でも Slint シーングラフ側は **`Image` 1 ノードのまま** であり、AT-SPI2 ノード爆発やレイアウト再計算が一切発生しない。

---

## 3. WGPU 30 カスタムシェーダ・テクスチャ埋込み（`apps/app-starter`）

Slint 1.19.1 は **`unstable-wgpu-29`**（`wgpu 29.0.4`）および **`unstable-wgpu-30`**（`wgpu 30.0.2`）を提供しており、`slint::wgpu_30::wgpu` として再エクスポートされるためアプリ側で別バージョンの `wgpu` を重複管理する必要がない。

### 統合手順（`apps/app-starter/src/wgpu_canvas.rs` で実証）
1. `Cargo.toml` でオプショナル feature `wgpu-embed = ["slint/renderer-femtovg-wgpu", "slint/unstable-wgpu-30"]` を定義（デフォルトビルドの軽量性を維持）。
2. `StarterWindow::new()` の前に `slint::BackendSelector::new().require_wgpu_30(WGPUConfiguration::default()).select()` を呼ぶ。
3. `ui.window().set_rendering_notifier(...)` で：
   - `RenderingState::RenderingSetup` 時に `GraphicsAPI::WGPU30 { device, .. }` から WGSL シェーダ・レンダーパイプライン・`wgpu::Texture`（`Rgba8Unorm`, `RENDER_ATTACHMENT | TEXTURE_BINDING`）を作成。
   - `RenderingState::BeforeRendering` 時に uniform 時刻を更新してレンダーパス実行 → `queue.submit` → `slint::Image::try_from(texture.clone())` を UI プロパティへ設定。

---

## 4. Kubuntu 26.04 LTS（KDE Wayland）実機計測結果

### 4.1 バイナリサイズ比較（`--profile release-thin`）

| ビルド構成 | バイナリサイズ | 差分 |
| :--- | ---: | ---: |
| `app-starter`（デフォルト: FemtoVG + Software + `RealtimePlotEngine`） | **`26.41 MiB`** (`27,696,088 B`) | 基準 |
| `app-starter --features wgpu-embed`（+ `renderer-femtovg-wgpu` + `unstable-wgpu-30`） | **`32.53 MiB`** (`34,106,592 B`) | **`+6.11 MiB`** |

### 4.2 CPU `RealtimePlotEngine` ヘッドレスラスタライズ性能（`release-thin`, 640×210 RGBA8, 2 系列）

| サンプル点数 | 計測フレーム数 | 1 フレーム平均描画時間 | 理論最大 FPS |
| ---: | ---: | ---: | ---: |
| **300 点** | 300 frames | **`1.178 ms`** | **`849.1 FPS`** |
| **1,000 点** | 120 frames | **`1.376 ms`** | **`726.7 FPS`** |

> [!TIP]
> 16.67 ms（60 FPS バジェット）の **約 7〜8%** で 1,000 点 2 系列のアンチエイリアス＋エリア塗りつぶし＋クロスヘア描画が完了する。実用ダッシュボードの大部分は WGPU を有効化せずデフォルトビルド（`26.41 MiB`）のままで十分高速に動作する。

### 4.3 実機 GUI 60 フレーム連続描画プローブ（`--perf-probe --redraw-frames 60`）

| 構成 | 実効 FPS（16ms タイマー駆動） | 1 ステップ平均 | P95 | プロセス `VmRSS` |
| :--- | ---: | ---: | ---: | ---: |
| **デフォルト（`winit-femtovg` + CPU `RealtimePlotCanvas`）** | **`57.78 FPS`** | **`1.880 ms`** | **`3.785 ms`** | **`107.8 MiB`** |
| **`wgpu-embed`（WGPU 30 WGSL シェーダ 384×180 + CPU `RealtimePlotCanvas` 並列）** | **`56.75 FPS`** | **`1.799 ms`** | **`3.774 ms`** | **`127.7 MiB`** (`+19.9 MiB`) |

- CPU リアルタイムグラフと WGPU 30 カスタムシェーダテクスチャを**同時に毎フレーム更新**しても、`step_avg 1.799 ms`（P95 `3.774 ms`）で滑らかに 60 FPS 近くを維持することを確認した。
- WGPU 30 有効化時のトレードオフはバイナリ **`+6.11 MiB`**・常駐メモリ **`+19.9 MiB`** であり、必要なアプリのみ feature flag で opt-in する設計が最適である。

---

## 5. 実機確認項目（Kubuntu 26.04 完了 / Windows 11 持ち越し）

- [x] `RealtimePlotEngine`（300 点 / 1,000 点）の `release-thin` ヘッドレス描画スループット計測
- [x] Kubuntu 26.04 LTS（KDE Wayland）での `winit-femtovg` vs `wgpu-embed`（`wgpu 30.0.2`）60 フレーム実機計測・バイナリサイズ比較
- [ ] Windows 11 実機での DX12 / Vulkan WGPU 30 テクスチャ埋込み描画・60 FPS・メモリ実測

## 参考情報

- Slint 1.19.1 `slint::wgpu_30` モジュールドキュメント（`slint-1.19.1/lib.rs`）
- `apps/app-starter/src/wgpu_canvas.rs` / `crates/ui-kit/src/realtime_plot.rs`
