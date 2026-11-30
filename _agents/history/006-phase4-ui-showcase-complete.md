# 006: Phase 4 完了記録（拡張 UI カタログ・`crates/ui-kit`・`apps/ui-showcase` 実装＆検証）

- **記録日**: 2026-11-30
- **位置づけ**: Phase 4（4-1 徹底調査＆カタログ化 → 4-2a/b/c 再利用 UI キットと実用 UI ショーケース構築・検証）の完了記録。
- **関連ブランチ**: `docs/phase4-ui-catalog`（`2b4eda7` で `main` へ Squash Merge 済） → `feat/phase4-ui-showcase`（Phase 4-2 実装・マージ確認待ち）

---

## 1. Phase 4 で達成した成果

### Phase 4-1（調査・カタログ化）
- Slint `1.19.1` 一次コード検証ベースラインを確立し、Desktop 6 系統 × Web 5 系統の搭載マトリクス（`docs/03-ui-ux/component-gap-matrix.md`）、実用 UI パターンカタログ（`docs/03-ui-ux/practical-ui-patterns-catalog.md`）、および Tier 1〜3 実装ロードマップ（`docs/03-ui-ux/phase4-showcase-roadmap.md`）を体系化した。

### Phase 4-2（実装・ベンチマーク・視覚検証）
- **再利用 UI ライブラリ `crates/ui-kit`**:
  - 外部クレート依存ゼロの純 Rust コアモデル 10 本（`command_registry`, `tab_manager`, `shell_state`, `tree_model`, `table_model`, `color_picker`, `toast_manager`, `undo_stack`, `kanban_state`, `pro_models`）と単体テスト 24 件を構築。
  - Slint `1.19` エディション準拠の再利用 `.slint` コンポーネント 30+ 種（シェル、オーバーレイ、データ、高度入力、D&D、チャート）を `@ui-kit` ライブラリとして集約。
- **統合ワークスペース型ショーケース `apps/ui-showcase`**:
  - 全 7 セクション（Workspace / Tree & DataGrid / Advanced Inputs / Overlays & States / DnD & Kanban / Pro & Data Viz / About & License [`AboutSlint`]）を LIVE 実装。
  - ゼロコピー仮想化 `slint::Model`（`LiveTreeModel`, `LiveDataGridModel`, `LiveLogModel`）により 10,000 行 DataGrid・10,000 ノード TreeView・100,000 行 LogViewer を高速動作させた。
  - 既存の `apps/ui-gallery`・`apps/desktop-patterns`・`crates/app-core` は無変更のまま維持。
  - コミット `76f2e52` にて `ReorderableList` / `KanbanBoard` の `DragArea` マウスグラブ（子 `TouchArea` 内包）およびペイロードコールバック登録順を修正した。
  - さらに `i-slint-backend-testing` (`1.19.1`) + `ElementHandle` による全 7 セクション網羅 UI 自動操作テスト（`apps/ui-showcase/src/ui_tests.rs`: `ui_01`〜`ui_07`）を構築・実行し、発見した実 UI 不具合 4 件（`DataGrid`/`TreeView` 選択時 `notify_reset()` によるダブルクリック不発、`DataGrid` インライン編集 `Return` 時の `editing-row-id` 解除順、`OverlaysView` の `ScrollView` 横幅未制約による `InfoBar` 閉じるボタン見切れ、および見出し非省略による `"空状態OFF"` ボタンはみ出し）をすべて修正・再検証完了。

---

## 2. 主要実測値（Kubuntu 26.04 LTS / `release-thin`）

- ワークスペース全ユニット・UI 操作テスト: **50 / 50 PASS**（`app-core` 10 + `ui-gallery` 9 + `ui-kit` 24 + `ui-showcase` 7）
- `cargo clippy -p ui-kit -p ui-showcase --all-targets -- -D warnings`: **警告 0 件**
- `release-thin` バイナリサイズ: **`31 MB`**（`target/release-thin/ui-showcase`）
- `--bench` リリース実測:
  - 10k `TreeView`: 生成 `3.22 ms` / 全展開 `1.21 ms` / 検索 `1.01 ms`
  - 10k `DataGrid`: ファセット複合フィルタ＋ソート **`0.54 ms`**
  - 64×64 HSV 平面生成: **`174 µs`**
  - 100k `LogViewer`: 生成 `61.89 ms` / ERROR フィルタ **`0.93 ms`**
  - LCS Diff 計算: **`32 µs`**
- オフスクリーン PNG 視覚検証: 全 16 枚を生成・目視確認し、発見した 3 件のレイアウト不具合（`TagInput` 上詰め、`DiffViewer` Split 中央線固定、`SparklineCard` 棒表示）をすべて修正・再検証完了。

---

## 3. 記録ドキュメント
- `docs/03-ui-ux/phase4-showcase-verification.md`（`status: verified`）
- `docs/03-ui-ux/phase4-showcase-roadmap.md`（`status: verified` へ更新）
- `docs/README.md`（索引および次のステップ更新）
