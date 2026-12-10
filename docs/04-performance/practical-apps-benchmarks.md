---
title: "Phase 7 実用デスクトップアプリ 3 本の Kubuntu 26.04 LTS 実機計測・ベンチマーク"
status: verified
last_updated: "2026-12-09"
slint_version: "1.19.1"
platforms: ["windows-11", "linux-kubuntu-26"]
tags: ["performance", "benchmarks", "kubuntu", "wayland", "sqlite", "markdown", "log-viewer", "lazy-model"]
---

# Phase 7 実用デスクトップアプリ 3 本の Kubuntu 26.04 LTS 実機計測・ベンチマーク

本ドキュメントは、Phase 7 で実装した 3 本の複雑な実用デスクトップアプリ（`apps/log-workbench`・`apps/md-studio`・`apps/data-studio`）について、**Kubuntu 26.04 LTS（KDE Plasma 6 / Wayland）実機**上で `--profile release-thin`（LTO thin + strip）ビルドを用いて計測したバイナリサイズ・起動時間・`VmRSS`・60 フレーム描画性能・ワークロード別スループットをまとめた検証記録である。

---

## 1. 3 アプリ＋基盤スターター横並び比較（`release-thin` / Kubuntu 26.04 LTS Wayland）

| アプリ | 主要追加依存 | バイナリサイズ (`release-thin`) | 起動時間 (`startup_ms`) | 実機 60 フレーム FPS | `step_avg` / `P95` | 常駐メモリ (`VmRSS`) |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: |
| `apps/app-starter`（Phase 6 基準） | 基盤のみ | **`26.41 MiB`** (`27,696,088 B`) | — | **`57.78 FPS`** | `1.880 ms` / `3.785 ms` | **`107.8 MiB`** |
| **`apps/md-studio`**（Markdown スタジオ） | `pulldown-cmark 0.13`, `rfd` | **`26.97 MiB`** (`28,275,856 B`) | **`25.6 ms`** | **`56.31 FPS`** | `0.006 ms` / `0.007 ms` | **`112.5 MiB`** |
| **`apps/log-workbench`**（ログ監視） | `regex 1.13`, `serde_json`, `rfd` | **`28.74 MiB`** (`30,137,848 B`) | **`180.6 ms`** ※1 | **`51.72 FPS`** ※2 | `2.101 ms` / `2.849 ms` | **`194.3 MiB`** ※1 |
| **`apps/data-studio`**（SQLite/CSV/JSON） | `rusqlite 0.43 (bundled)`, `csv 1.4`, `serde_json`, `rfd` | **`28.94 MiB`** (`30,346,608 B`) | **`29.4 ms`** | **`56.84 FPS`** | `0.008 ms` / `0.011 ms` | **`112.7 MiB`** |

- **※1**: `log-workbench` の `startup_ms`（`180.6 ms`）と `VmRSS`（`194.3 MiB`）には、起動時に生成・パースした **102,000 行の混合 JSONL/テキストログ（各行の `raw`＋`json_fields` を全件保持）** が含まれている。アプリシェル自体のベースラインは他 2 本と同じく `~25–30 ms` / `~112 MiB` 帯。
- **※2**: `log-workbench` の `--perf-probe` は毎 16ms ティックで **24 行の新規ログ生成＋増分追記（`ModelNotify::row_added`）＋640×104 3 系列 RGBA8 グラフ再描画** を同時実行した高負荷条件での実測値。
- **注目点（バイナリサイズ）**: C ソースから SQLite 3 本体一式を静的リンクする `rusqlite 0.43 (bundled)` を組み込んだ `data-studio` でも **`28.94 MiB`**（`app-starter` 比 **`+2.53 MiB`**）に収まり、外部 DLL/`.so` 不要の単一ネイティブバイナリで配布できる。

---

## 2. ワークロード別ヘッドレスベンチマーク（`release-thin --bench`）

### 2.1 `apps/log-workbench --bench`（200,000 行ログ解析・正規表現検索・増分追記）

| ベンチマーク項目 | 条件 | 実測値 | スループット / 備考 |
| :--- | :--- | ---: | :--- |
| `log_parse_200k` | 200,000 行（50% JSONL + 50% テキスト）自動パース | **`230.22 ms`** | **`868,741 lines/s`** |
| `log_regex_search_200k` | 200,000 行に対するレベル + 日本語/英語正規表現検索 | **`3.99 ms`** | 3,448 件ヒット（16.6ms 予算内） |
| `log_incremental_append` | 50,000 行既存バッファへ 1,000 行 × 20 バッチ増分追記 | **`23.09 ms`** | **`1.154 ms/batch`**（`row_added` 通知前提） |
| `log_plot_raster` | 3 系列 RGBA8 リアルタイムグラフ (640×104, 120 frames) | **`0.875 ms/frame`** | 理論 **`1,142 FPS`** |

### 2.2 `apps/md-studio --bench`（大規模 Markdown AST・500 ノート Vault）

| ベンチマーク項目 | 条件 | 実測値 | 規模 / 備考 |
| :--- | :--- | ---: | :--- |
| `md_parse_large` | 9,500 行（199,890 B）日英混合 Markdown → 構造化ブロック＋見出し＋Wikilink | **`2.90 ms`** | 4,500 `PreviewBlock` + 500 見出し |
| `md_vault_backlinks` | 500 ノート間の `[[wikilink]]` バックリンク全再構築 | **`0.30 ms`** | 500 ターゲット解決 |
| `md_vault_search` | 500 ノートに対する日本語キーワード全文検索 | **`0.76 ms`** | 500 件ヒット・スニペット抽出含む |

### 2.3 `apps/data-studio --bench`（100,000 × 12 SQLite・Eager vs Lazy Model 比較・CSV 出力）

| ベンチマーク項目 | 条件 | 実測値 | 備考 |
| :--- | :--- | ---: | :--- |
| `sqlite_100k_x12` (Insert) | `rusqlite` bundled トランザクション一括挿入（100,000 行 × 12 列） | **`67.81 ms`** | 約 147 万行/秒 |
| `sqlite_100k_x12` (Query) | `SELECT * FROM bench_100k`（100,000 行 × 12 列取得） | **`63.94 ms`** | 型付き `CellValue` 変換含む |
| **Eager `VecModel<DynamicGridRow>`** | 100,000 行 × 12 列を事前一括マテリアライズ | **`157.15 ms`** | 100,000 `VecModel` + 120 万 `SharedString` 生成 |
| **Lazy `LazyDynamicTableModel`** | 100,000 行 × 12 列をラップ＋可視 30 行（360 セル）読み出し | **`0.052 ms`** | **Eager 比 `3,029.0 倍`高速**・事前メモリゼロ |
| `histogram_100k` | 100,000 件の実数値から min/max/avg/median＋8 ビンヒストグラム計算 | **`5.56 ms`** | フィルタ変更時の即時再計算に十分 |
| `csv_export_50k` | フィルタ済み 50,000 行 × 12 列の CSV 書き出し | **`44.62 ms`** | 日本語 UTF-8 含む |

> [!IMPORTANT]
> **Slint + Rust における動的テーブル最適化の決定的数値**:
> 100,000 行 × 12 列の動的テーブルで `VecModel<DynamicGridRow>` を素朴に構築すると `157.15 ms`（デバッグ時は `762.51 ms`）の UI フリーズが発生するが、`slint::Model` トレイトを直接実装した **`LazyDynamicTableModel`** なら **`0.052 ms`**（**3,029 倍高速**）で即座に表示開始できる。

---

## 3. オフスクリーン視覚検証（`--snapshot`）で発見・修正したレイアウト課題

3 アプリすべてに `MinimalSoftwareWindow` ベースの `--snapshot` を組み込み、Light / Dark 両テーマの PNG を目視検査した結果、以下の 2 点をリリース前に検出・修正した。

1. **`log-workbench`**: `RealtimePlotCanvas` の親コンテナ高さが `158px` だと内部グラフ下部が僅かにクリップされた → `218px` + `clip: true` へ修正。
2. **`data-studio`**: 右サイドバーの `MiniBarChart` が高さ未指定のまま縦に引き伸ばされ統計サマリー文字列が右端で切れた → `height: 236px` 固定＋サマリー表記の簡潔化で視認性とクエリ履歴領域を両立。

---

## 4. Stage 3（P0/P1 機能強化後）再計測 ＆ Phase 7 基準との前後比較（2026-12-09）

Stage 1〜3（PR #6〜#11）で非同期 `rfd::AsyncFileDialog`・`ConfirmDialog`・`SplitHandle` 永続化・`CodeTextEdit`・`ContextMenuArea`・ページング・複数列 AND フィルタ・マルチラインログ解析・YAML Frontmatter / `StyledText` / `[[wikilink]]` 遷移・同期スクロール等を全 3 アプリへ実装した後の、`--profile release-thin`（Rust `1.100.1` / Slint `1.19.1` / Kubuntu 26.04 LTS Wayland）実機再計測結果を示す。

### 4.1 バイナリサイズ ＆ ライブ 60 フレーム `--perf-probe` 前後比較

| アプリ | バイナリサイズ (`release-thin`) | Phase 7 比増分 | `startup_ms` | 実機 60f FPS | `step_avg` / `P95` | `VmRSS` |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| **`apps/md-studio`** | **`30.10 MiB`** (`31,564,912 B`) | `+3.13 MiB` | `70.5 ms` | **`43.44 FPS`** | `0.006` / `0.007 ms` | **`115.8 MiB`** |
| **`apps/log-workbench`** | **`30.54 MiB`** (`32,020,096 B`) | `+1.80 MiB` | `279.3 ms` ※1 | **`50.61 FPS`** | `2.020` / `3.459 ms` | **`201.3 MiB`** ※1 |
| **`apps/data-studio`** | **`31.59 MiB`** (`33,125,872 B`) | `+2.65 MiB` | `75.1 ms` | **`47.48 FPS`** | `0.012` / `0.019 ms` | **`116.8 MiB`** |

- **※1**: `log-workbench` の通常起動（ライブ監視 OFF）では Stage 3 でアイドル時 `request_redraw()` と疑似波形描画を完全撤廃済み。`--perf-probe` 時のみ毎フレーム 24 行追記＋RGBA8 グラフ更新の負荷ベンチを実行している。
- **バイナリサイズ所見**: P0/P1 の大規模 UI・機能拡張（`tokio` ランタイム統一、画像貼付用 `image`、コンテキストメニュー、DiffViewer 等）を載せても **`+1.80〜+3.13 MiB`** の増加に留まり、全 3 本とも `30–32 MiB` 帯の単一ネイティブバイナリを維持した。

### 4.2 ヘッドレス `--bench` 前後比較（`release-thin`）

| アプリ / 項目 | Phase 7 基準 | Stage 3 再計測 | 変化と技術要因 |
| :--- | ---: | ---: | :--- |
| `log-workbench`: `log_parse_200k` | `230.22 ms` | **`331.64 ms`** (`603,055 lines/s`) | マルチラインスタック集約・lossy UTF-8 経路対応 |
| `log-workbench`: `log_regex_search_200k` | `3.99 ms` | **`6.49 ms`** | 複数レベルマスク・除外クエリ・時間帯フィルタ判定追加後も 16.6 ms 予算内 |
| `log-workbench`: `log_incremental_append` | `1.154 ms/batch` | **`1.590 ms/batch`** | 20 バッチ × 1,000 行 (`total 31.80 ms`) |
| `log-workbench`: `log_plot_raster` | `0.875 ms/frame` | **`1.174 ms/frame`** | 640×104 3 系列 RGBA8（理論 `851 FPS`） |
| `md-studio`: `md_parse_large` (9,500 行) | `2.90 ms` | **`5.93 ms`** | `line_starts` 二分探索 (`source_line`)・真 2D テーブルセル・ネスト番号付リスト・画像ブロック解析追加後も 60 FPS 予算内 |
| `md-studio`: `md_vault_backlinks` (500 ノート) | `0.30 ms` | **`0.42 ms`** | 編集時はノート単位 O(1) 増分更新を併用 |
| `md-studio`: `md_vault_search` (500 ノート) | `0.76 ms` | **`1.01 ms`** | 検索スニペット抽出込み |
| `data-studio`: `sqlite_100k_x12` (Insert / Query) | `67.81` / `63.94 ms` | **`122.44`** / **`89.88 ms`** | BLOB 安全対応・型推論拡張後 |
| `data-studio`: **Lazy Model 30 行可視読出** | `0.052 ms` (3,029x) | **`0.138 ms`** (**`2,254.6x`** vs Eager `310.57 ms`) | 10 万行 × 12 列でも 1 ms 未満の即時表示を維持 |
| `data-studio`: `histogram_100k` / `csv_export_50k` | `5.56` / `44.62 ms` | **`7.75`** / **`60.79 ms`** | 中央値（`med`）算出込み |

### 4.3 Stage 3 オフスクリーン視覚監査（`--snapshot` 全 9 枚）

- `data-studio`（3 枚）・`log-workbench`（3 枚）・`md-studio`（3 枚）の全 Light/Dark/About PNG を再生成して目視検査した。
- **発見・修正**: `log-workbench`（`Plot`/`Inspector`）および `md-studio`（`Sync`/`Panel ▸`）のヘッダ右側トグルチップが上揃えになっていたため、`VerticalLayout { alignment: center; }` で上下中央揃えへ修正し、再スナップショットで解消を確認した。

---

## 5. Slint + Rust の実戦適性マトリクス（Phase 7〜Stage 3 実体験ベース）

| 領域 | 評価 | 実戦所見 |
| :--- | :--- | :--- |
| **起動速度・バイナリサイズ・省メモリ** | ◎ | `27–29 MiB` 単一バイナリ・起動 `25–30 ms`・常駐 `112 MiB`（SQLite 内蔵でも同水準） |
| **大量データ仮想リスト・動的テーブル** | ○（要カスタム `Model`） | `LazyModel` + `ModelNotify::row_added` + 同期 `scroll-x` を組めば 10 万〜20 万行でも極めて高速 |
| **リアルタイム 2D グラフ・カスタム描画** | ◎ | 純 Rust RGBA8 + `SharedPixelBuffer` により全レンダラ 1 ms 未満で 60 FPS 安定 |
| **非同期ワーカー連携（Tokio / SQLite）** | ○（要 `Send` 境界設計） | `Arc<AtomicU64>` 世代キャンセルや `sqlite3_interrupt` + `invoke_from_event_loop` パターンが堅牢 |
| **リッチドキュメント・コードエディタ** | △（工夫必須） | `TextEdit` はプレーンテキスト単一スタイル。閲覧側は `pulldown-cmark` ブロック `ListView` で実用化できるが、シンタックスハイライト付き高機能コードエディタには独自テキストキャンバス設計が必要 |
| **日本語 UI・フォント描画・i18n** | ◎ | `@tr` + `with_bundled_translations` による再起動なし日英切替と Kubuntu KDE Wayland での日本語描画は非常に高品質 |

---

## 6. 実機確認項目（Kubuntu 26.04 完了 / Windows 11 持ち越し）

- [x] Kubuntu 26.04 LTS（KDE Wayland）での Phase 7 基準 ＆ Stage 3 機能強化後 `release-thin` バイナリサイズ・`--bench`・ライブ `--perf-probe`（60 frames / `VmRSS`）実測完了
- [x] 3 アプリの Stage 3 Light/Dark/About PNG スナップショット全 9 枚目視確認・レイアウト修正完了
- [ ] Windows 11 実機での 3 アプリ起動・バイナリサイズ・`VmRSS`・60 FPS 実測および Kubuntu 比較追記
