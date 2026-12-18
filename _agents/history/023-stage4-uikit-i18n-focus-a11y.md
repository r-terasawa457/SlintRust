# 023 — 横断基盤 P2: `crates/ui-kit` 全コンポーネント i18n 完全対応・フォーカスリング・アクセシビリティ監査

- **日付**: 2026-12-19
- **ブランチ**: `feat/uikit-i18n-focus-a11y`（起点 `main`: `3790de6` / PR #12 マージ後）
- **実行環境**: Kubuntu 26.04 LTS（KDE Plasma 6 / Wayland、Slint `1.19.1`）

---

## 1. 目的

Stage 2 横断基盤レビュー（`016-stage2-usecase-and-ux-review.md` Section 1.2 P2）で残っていた以下の課題を、`crates/ui-kit` 全コンポーネントおよび全 8 アプリ横断で一括解消する：

1. `crates/ui-kit/ui/` 配下のハードコード日本語（20 ファイル）および翻訳漏れ英語 UI ラベルを撤廃し、日英切替時の混在をゼロにする。
2. カスタム `Rectangle + TouchArea` 製ボタン・タブ・チップ・スライダー・分割ハンドル群すべてに、`FocusRing`・キーボード操作（`Tab` / `Enter` / `Space` / 矢印キー）・AccessKit/AT-SPI2 属性（`accessible-role` / `accessible-label` / `accessible-action-default` 等）を統一付与する。
3. 全 8 アプリ（7 実用アプリ＋`ui-showcase`）で `UiI18n` を同期配線し、自動テストおよびスナップショット視覚確認で品質を実証する。

---

## 2. 設計決定

1. **`UiI18n` グローバル（`crates/ui-kit/ui/i18n.slint`）**:
   - 各アプリの `.po` に `ui-kit` 共通文言 100+ 語を 7 重複させる代わりに、`export global UiI18n`（既定 `lang: "ja"`）を新設。
   - 各コンポーネントは `in property <string> ...: UiI18n.xxx;` として公開し、アプリ側の個別上書き（`@tr(...)` 等）も両立。
   - 全 7 実用アプリの `select_bundled_translation(...)` と並べて `UiI18n::get(ui).set_lang(...)` を同期呼び出し（併せて `office-suite` の言語永続化漏れも解消）。
   - 各アプリの `ConfirmDialog` ハードコード日本語も `UiI18n.is-ja` 対応へ統一。
2. **`FocusRing`（`crates/ui-kit/ui/focus_ring.slint`）＋ Slint 1.19 Fluent イディオム**:
   - `forward-focus: fs;` と `x: 0px; width: 0px;` の `FocusScope` を採用し、マウスクリック・ドラッグ（`DragArea`）・右クリック（`ContextMenuArea`）・`Tooltip` と一切干渉せずに Tab フォーカス＆キーボード操作を実現。
   - `if fs.has-focus: FocusRing { ... }` の条件付きマウントで非フォーカス時の描画コストをゼロに維持。
3. **要素 ID の後方互換維持**:
   - プライベート子コンポーネントへ抽出した際、親側のインスタンスへ従来の要素 ID（`StatusBar::key-ta`, `ActivityBar::ta`, `KanbanColumnLane::right-ta` 等 17 コンポーネント）を継承し、既存 E2E テストを無修正で 100% 維持。

---

## 3. 検証結果

- **ハードコード日本語監査**: `crates/ui-kit/ui/`（`i18n.slint` 除く全 40 ファイル）で **0 件**。
- **`cargo test --workspace --no-fail-fast --offline`**: **172 / 172 PASS**（新規 `ui_10`, `ui_11` ＋ `starter_01` 拡張含む）。
- **`cargo clippy --workspace --all-targets --offline -- -D warnings`**: **0 warnings**。
- **`cargo check -p video-studio --features wgpu-preview --offline`**: **0 errors**。
- **視覚監査**: `ui-showcase`（16 枚）・`data-studio`（3 枚）・`omni-viewer`（5 枚）・`video-studio`（3 枚）計 27 枚の `--snapshot` を生成し、主要 6 画面を目視確認してレイアウト崩れ・見切れゼロを確認。

---

## 4. 更新・作成したドキュメント

- 新規: `docs/03-ui-ux/uikit-i18n-focus-and-a11y-audit.md`
- 更新: `docs/README.md`, `README.md`
- 新規: `_agents/history/023-stage4-uikit-i18n-focus-a11y.md`
