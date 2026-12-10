# 022 — Stage 3 Kubuntu 26.04 LTS 実機再計測・視覚監査 ＆ ナレッジベース還元

- **日付**: 2026-12-09
- **ブランチ**: `perf/stage3-kubuntu-rebench-and-docs`（起点 `main`: `3ed34f9` / PR #11 マージ後）
- **実行環境**: Kubuntu 26.04 LTS（KDE Plasma 6 / Wayland、`rustc 1.100.1`、`cargo 1.100.1`、Slint `1.19.1`、`--profile release-thin`）

---

## 1. 目的

Stage 1〜3（PR #6〜#11）で大幅強化された実用デスクトップアプリ 6 本について、以下を実施し一次データと設計知見を公開ナレッジベース（`docs/`・`README.md`）へ還元する：

1. `--profile release-thin` バイナリサイズ・ヘッドレス `--bench`・Kubuntu Wayland 実機 `--perf-probe --redraw-frames 60`（`video-studio` は CPU RGBA8 と `--features wgpu-preview` 両方）の再計測。
2. 全 6 アプリ（計 22 枚）の `--snapshot` PNG 目視視覚監査と、発見した局所レイアウト不具合の修正・再検証。
3. Phase 7/8 基準との前後比較および Stage 1〜3 で確立した Slint 1.19 + Rust 操作・UX 設計パターンのドキュメント化。

---

## 2. Kubuntu 26.04 LTS 実機再計測サマリー（`--profile release-thin`）

| アプリ / モード | バイナリサイズ (Phase 7/8 比) | `startup_ms` | 実機 60f FPS (前 → 後) | `step_avg` (前 → 後) | `step_p95` | `VmRSS` (前 → 後) |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| `md-studio` | `30.10 MiB` (`+3.13 MiB`) | `70.5 ms` | `56.31` → `43.44 FPS` | `0.006` → `0.006 ms` | `0.007 ms` | `112.5` → `115.8 MiB` |
| `log-workbench` | `30.54 MiB` (`+1.80 MiB`) | `279.3 ms` | `51.72` → `50.61 FPS` | `2.101` → `2.020 ms` | `3.459 ms` | `194.3` → `201.3 MiB` |
| `data-studio` | `31.59 MiB` (`+2.65 MiB`) | `75.1 ms` | `56.84` → `47.48 FPS` | `0.008` → `0.012 ms` | `0.019 ms` | `112.7` → `116.8 MiB` |
| `omni-viewer` | `35.63 MiB` (`+2.58 MiB`) | `157.3 ms` | `45.58` → **`51.57 FPS`** | `6.888` → `7.740 ms` | `12.299 ms` | `168.0` → `192.6 MiB` |
| **`office-suite`** | `32.50 MiB` (`+3.34 MiB`) | `69.4 ms` | `29.63` → **`45.49 FPS` (+53.5%)** | `1.149` → **`0.208 ms` (5.5x)** | **`0.277 ms`** | `109.1` → `112.8 MiB` |
| `video-studio` (CPU) | `28.18 MiB` (`+1.67 MiB`) | `108.6 ms` | `53.66` → `51.03 FPS` | `8.522` → `9.253 ms` | `17.054 ms` | `142.7` → `162.2 MiB` |
| **`video-studio` (`wgpu-preview`)** | `34.28 MiB` (`+1.72 MiB`) | **`49.3 ms`** | `48.59` → `49.00 FPS` | `10.066` → **`0.052 ms` (193.6x)** | **`0.073 ms`** | `154.3` → **`119.8 MiB` (-34.5 MiB)** |

- ヘッドレス `--bench`（全 6 アプリ `release-thin`）: **6 / 6 `status=ok`**。
  - `data-studio` Lazy Model 30 行読出: `0.138 ms`（Eager `310.57 ms` 比 **`2,254.6x`**）
  - `office-suite` 日本語 TrueType 埋込み PDF: Writer 500 ブロック初回 `75.32 ms` (`3.23 MB`)、Slides 20 枚（`OnceLock` キャッシュヒット）`2.28 ms` (`2.96 MB`)

---

## 3. `--snapshot` 全 22 枚視覚監査で検出・修正した不具合

1. **`apps/office-suite/ui/main.slint`**:
   - Writer 左アウトライン・Writer 中央下部・Calc 右サイドバーの 3 箇所へ重複混入していた Slides 用 `Speaker Notes` パネルを撤去し、Slides 専用へ正常化（バイナリサイズも約 129 KB 減少）。
   - Calc 右サイドバーのチャート範囲入力 `LineEdit` 2 列に `min-width: 0px;` を付与して右端はみ出しを解消。
2. **`apps/omni-viewer/ui/main.slint`**:
   - PDF モード時に `1280px` 幅で右端の `About` ボタンが押し出されていた問題を、ツールバー間隔・ボタン幅のコンパクト化で解消。ページ番号 `LineEdit` も上下中央揃えへ修正。
3. **`apps/log-workbench/ui/main.slint` & `apps/md-studio/ui/main.slint`**:
   - ヘッダ右側の `FilterPill`（`Plot`/`Inspector`）および `FormatChip`（`Sync`/`Panel`）を `VerticalLayout { alignment: center; }` で上下中央揃えへ修正。
4. 上記 4 アプリを再ビルド・スナップショット再生成し、全修正箇所の解消を目視確認済み。

---

## 4. 更新・作成したドキュメント

- 更新: `docs/04-performance/practical-apps-benchmarks.md`（Stage 3 再計測・前後比較・視覚監査追記）
- 更新: `docs/04-performance/rich-media-office-video-benchmarks.md`（Stage 3 再計測・`row_changed` / WGPU 30 最適化検証・視覚監査追記）
- 新規: `docs/02-architecture/stage3-ux-interaction-and-polish-patterns.md`（Stage 1〜3 で確立した Slint 1.19 + Rust 操作・UX 設計パターン 7 選＋未検証チェックリスト）
- 更新: `docs/README.md`（索引同期・次のステップ更新）
- 更新: `docs/references/sources.md`（`ab_glyph 0.2.32`, `flate2 1.1.11`, `fontdb 0.24.0`, `ttf-parser 0.25.1` 追記）
- 更新: `README.md`（ロードマップへ Stage 1〜3 完了＆再計測反映）
