# 013: Phase 7 複雑な実用デスクトップアプリ 3 本の実装・実戦の壁調査・Kubuntu 26.04 LTS 実機検証

- **記録日**: 2026-11-30
- **位置づけ**: Phase 6 の実用アプリ開発基盤（`app-core` / `ui-kit` / `desktop-integration` / `app-starter`）を土台に、異なる 3 カテゴリから複雑な実用デスクトップアプリ 3 本を企画・設計・実装し、実用開発を通じて直面する Slint 1.19 + Rust の壁・回避パターン・Kubuntu 26.04 LTS 実測値を一次知見として体系化した記録（Windows 11 実機検証は後続フェーズ）。
- **関連ブランチ**: `feat/practical-apps-phase7`

---

## 1. 共通基盤クレートの拡張

1. **`crates/app-core`**:
   - `resolve_app_settings_path(app_qualifier_name, file_name)`: アプリ別の OS 標準設定パス解決（`SLINTRUST_CONFIG_PATH` テスト上書き対応を維持）。
   - `file_watch::FileChangeDetector`: `std::fs::metadata` ベースのクロス OS・ゼロ C 依存ファイル変更検知（`Appended` / `ModifiedOrRotated` / `Missing`）。`log-workbench` の `tail -f`＆ローテーション検知と `md-studio` の外部編集競合検知で共通利用。
2. **`crates/ui-kit`**（外部依存ゼロを維持）:
   - `dynamic_table::DynamicTableState`: スキーマ非依存の動的 N 列テーブル状態コントローラ（型別ソート・列フィルタ・列リサイズ・インライン編集＆Undo・8 ビン数値ヒストグラム＋統計量）。
   - `ui/data/dynamic_data_grid.slint`（`DynamicDataGrid`）: 固定ヘッダと仮想 `ListView` 本体の同期横スクロール（`scroll-x`）、列リサイズ、インラインセル編集、NULL スタイルを備えた動的カラム仮想 DataGrid。

---

## 2. 実装した 3 本の実用デスクトップアプリ

1. **`apps/log-workbench`（開発者・運用カテゴリ: リアルタイムログ＆テレメトリ監視ワークベンチ）**:
   - JSONL / プレーンテキスト自動解析、100k〜200k 行仮想 `ListView`（カスタム `LazyLogModel` + `ModelNotify::row_added` 増分追記）、Tokio `spawn_blocking` 非同期正規表現＋ファセット検索（デバウンス・`AtomicU64` 世代キャンセル・不正正規表現リカバリ）、行詳細インスペクタ＆JSON コピー、ブックマーク＆前後ジャンプ、3 系列リアルタイム受信レートグラフ（`RealtimePlotCanvas`）、マルチタブ、CSV/JSONL/LOG エクスポート、Command Palette (`Ctrl+K`)、日英 `@tr` 即時切替、`AboutSlint`、単体＋UI 自動テスト 6 本。
2. **`apps/md-studio`（ナレッジ管理・エディタカテゴリ: ローカルファースト Markdown ナレッジスタジオ）**:
   - ローカル Vault フォルダ読込＆日英サンプル Vault、全文検索、`pulldown-cmark 0.13` による構造化ブロック仮想 `ListView` プレビュー（見出し・引用・コード・GFM 表・水平線・**クリックで原文更新できる Task チェックボックス**）、見出しアウトラインジャンプ、`[[wikilink]]` バックリンク自動インデックス、タグ抽出、Edit/Split/Preview 切替、IME 保護ショートカット設計、`UndoStack` + フィードバックループ防止ガード、外部編集競合バナー、Command Palette / Quick Switcher (`Ctrl+K`)、日英 `@tr` 即時切替、`AboutSlint`、単体＋UI 自動テスト 7 本。
3. **`apps/data-studio`（データ・DB ツールカテゴリ: ローカル SQLite / CSV / JSON データスタジオ）**:
   - 組込み SQLite（`rusqlite 0.43 bundled`）＋4 種サンプルテーブル（16 列ワイドテーブル `wide_analytics_16col` 含む）、CSV/JSON 直接取込→SQL 実行、`sqlite_master`/`PRAGMA table_info` スキーマツリー、Tokio 非同期 SQL 実行＋`rusqlite::InterruptHandle` 中断、クエリ履歴、**`LazyDynamicTableModel` + `DynamicDataGrid`**、インラインセル編集（`UPDATE ... WHERE rowid = ?`）＆Undo、列フィルタ、8 ビン数値ヒストグラム（`MiniBarChart`）、CSV/JSON 出力、行 JSON コピー、Command Palette (`Ctrl+K`)、日英 `@tr` 即時切替、`AboutSlint`、単体＋UI 自動テスト 6 本。

---

## 3. 実体験で直面・解決した主な Slint 1.19 + Rust の壁

1. **動的カラム DataGrid のネスト `Model` 爆発** → `LazyDynamicTableModel` により 100k×12 で **`157.15 ms` → `0.052 ms`（3,029 倍高速化）**。
2. **Slint 1.19 予約プロパティ `col` 衝突** → `Rectangle` の組み込み `GridLayout` プロパティと衝突するため `header` へ改名。
3. **Slint 1.19 `edition: "1.19"` レイアウトバインディングループ** → `max-scroll-x` に依存する `if` マウントが循環依存を起こすため、内側 `VerticalLayout` の明示サイズ指定＋スクロールバー常時マウント（`opacity` 制御）で解消。
4. **ライブ追記時の `ListView` フリッカー＆`viewport-y` 非推奨** → `ModelNotify::row_added` 増分通知＋Slint 1.19 推奨の `content-y` へ移行。
5. **`Rc<RefCell>` UI 状態と Tokio `Send` 境界** → `Arc<AtomicU64>` 世代キャンセル / `rusqlite::InterruptHandle` + `invoke_from_event_loop` + `thread_local!` スロット配送パターンで整理。
6. **`StyledText` 表現限界＆`if` ブロック内 ID スコープ制限** → `pulldown-cmark` ブロック `ListView` 化＋ルート `in-out property <length> preview-scroll-y` 双方向バインドで解決。
7. **`TextEdit` 日本語 IME 保護＆プログラム更新ループ** → `capture-key-pressed` を修飾キー付きコードのみへ厳格限定＋`suppress_editor_change` ガード。

---

## 4. Kubuntu 26.04 LTS 実機計測サマリー（`--profile release-thin`）

| アプリ | バイナリサイズ | 起動時間 | 実機 60 フレーム FPS | `step_avg` / `P95` | `VmRSS` | 主要ベンチマーク |
| :--- | ---: | ---: | ---: | ---: | ---: | :--- |
| `log-workbench` | **`28.74 MiB`** | `180.6 ms` | **`51.72 FPS`** | `2.101` / `2.849 ms` | `194.3 MiB` | 200k パース `230.2 ms` / Regex `3.99 ms` |
| `md-studio` | **`26.97 MiB`** | `25.6 ms` | **`56.31 FPS`** | `0.006` / `0.007 ms` | `112.5 MiB` | 9.5k 行 MD `2.90 ms` / 500 ノート検索 `0.76 ms` |
| `data-studio` | **`28.94 MiB`** | `29.4 ms` | **`56.84 FPS`** | `0.008` / `0.011 ms` | `112.7 MiB` | 100k×12 Lazy **`0.052 ms`** (Eager 比 **3,029x**) |

---

## 5. ドキュメント・CI 同期

- 新規ドキュメント:
  - `docs/02-architecture/practical-apps-slint-walls-and-patterns.md`
  - `docs/04-performance/practical-apps-benchmarks.md`
- 既存同期: `docs/README.md`, `docs/references/sources.md`, `README.md`, `.github/workflows/ci.yml`（Linux / Windows MSVC 両ジョブの `clippy` と `--bench` に 3 アプリを追加）。
- 持ち越し: Windows 11 実機検証（MS-IME・Win32 ファイルダイアログ・実機 FPS/RSS）。
