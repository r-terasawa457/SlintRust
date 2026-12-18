---
title: "ui-kit 全コンポーネント i18n 完全対応・フォーカスリング・アクセシビリティ監査記録"
status: verified
last_updated: "2026-12-19"
slint_version: "1.19.1"
platforms: ["linux-kubuntu-26", "windows-11"]
tags: ["ui-ux", "i18n", "accessibility", "focus-ring", "keyboard", "ui-kit", "accesskit"]
---

# `crates/ui-kit` 全コンポーネント i18n 完全対応・フォーカスリング・アクセシビリティ監査記録

Stage 2 横断基盤レビュー（P2 残件）として、`crates/ui-kit/ui/` 配下の全 39 `.slint` ファイル（38 コンポーネント＋`UiTokens`）を対象に **i18n 完全対応（ハードコード日本語 0 件）・統一フォーカスリング（`FocusRing`）・キーボード操作・AccessKit / AT-SPI2 アクセシビリティ属性の全面監査および実装** を行い、全 8 アプリへ配線した設計知見と検証結果をまとめる。

---

## 1. マルチアプリ共有 UI ライブラリの i18n 設計（`UiI18n` グローバルパターン）

### 1.1 課題：`@tr(...)` 単体運用時の `.po` 重複爆発

Slint 1.19.1 の `with_bundled_translations` はアプリ単位のドメイン（`CARGO_PKG_NAME.po`）で翻訳を解決する。共有ライブラリ `crates/ui-kit` の内部に `@tr(...)` を直接書き込むと、以下の課題が生じる：

1. `ui-kit` を利用する全 7 実用アプリの `.po` ファイルそれぞれに 100 語以上の共通 UI 文字列を重複複製・同期維持する必要がある。
2. `.po` を持たないアプリ（`apps/ui-showcase` や新規プロトタイプ）では翻訳が解決されず英語固定になり、日英テストも煩雑になる。

### 1.2 採用設計：`export global UiI18n` ＋ `in property` オーバーライド両立

`crates/ui-kit/ui/i18n.slint` に `export global UiI18n` を新設し、`crates/ui-kit/ui/index.slint` から公開した。

- **既定値**: `in-out property <string> lang: "ja";`（既存アプリおよび既存テストとの後方互換を維持）、`out property <bool> is-ja: root.lang != "en" && root.lang != "en-US" && root.lang != "en_US";`
- **アプリ側との 1 行同期**: 各アプリの `ui/main.slint` で `export { UiI18n, UiTokens }` を再エクスポートし、Rust の言語切替処理で `slint::select_bundled_translation(lang)` と並べて **`UiI18n::get(ui).set_lang(lang.into());`** を呼ぶだけで、全 `ui-kit` コンポーネント（表示テキスト・プレースホルダ・Tooltip・コンテキストメニュー・`accessible-label`）が再起動不要で即時切替される。
- **アプリ固有文言の上書き両立**: 各コンポーネントの主要文言は `in property <string> placeholder-text: UiI18n.command-palette-placeholder;` のように既定値バインディングとしているため、第 3 言語対応やアプリ独自の `@tr(...)` 上書きも破壊的変更なしで可能。
- **ランタイム負荷**: Slint の軽量プロパティバインディングのみで外部クレート依存・ヒープ確保ゼロ。

---

## 2. 統一フォーカスリング ＆ キーボードアクセシビリティ設計（Slint 1.19 一次コード準拠）

### 2.1 Slint 1.19 Fluent 標準イディオムの適用

`i-slint-compiler 1.19.1`（`widgets/fluent/button.slint`, `widgets/fluent/components.slint`, `widgets/fluent/tabwidget.slint`）および `i-slint-common 1.19.1`（`enums.rs`）の一次コードから確認した正規パターンを `crates/ui-kit` 全カスタム部品へ統一適用した。

1. **高コントラスト二重ストローク `FocusRing`**（`crates/ui-kit/ui/focus_ring.slint`）:
   - 外側 2px `UiTokens.focus-ring` ＋ 内側 1px `UiTokens.bg-elevated` の二重枠により、ライト/ダークおよび濃いアクセント背景上でもフォーカス可視性を確保。
   - `if fs.has-focus: FocusRing { ... }` で条件付きマウントするため、**非フォーカス時の描画負荷はゼロ**。
2. **`forward-focus: fs;` ＋ `x: 0px; width: 0px;` `FocusScope` パターン**:
   - `FocusScope` を全幅にするとクリック時にフォーカスを奪ってテキストエディタの選択範囲や `DragArea` ドラッグ操作と競合するリスクがある。
   - Fluent `Button` と同じく `x: 0px; width: 0px;` とすることで、**マウス操作・ドラッグ・右クリック・Tooltip と一切干渉せず、Tab 移動時に確実にフォーカス＆`FocusRing` 表示＆`Enter`/`Space`（スライダー・分割ハンドルは矢印キー）実行**を両立した。
3. **完全な `accessible-*` 契約**:
   - カスタムボタン・タブ・チェックボックス・スライダーすべてに `accessible-role` / `accessible-label` / `accessible-action-default`（状態付き部品には `accessible-checkable`/`checked`, `accessible-expandable`/`expanded`/`action-expand`, `accessible-item-selectable`/`selected`/`index`, スライダーには `accessible-orientation`/`value`/`minimum`/`maximum`/`step`/`action-increment`/`decrement`）を付与。
   - 通知・ステータス領域（`StatusBar`, `InfoBar`, `ToastOverlay`）には `accessible-live-region`（`polite` / `assertive`）とランドマーク（`content-info`, `navigation`, `search`, `tab-list`, `region`）を設定。

### 2.2 実装で判明した Slint 1.19 コンパイラ制約と実践回避策

1. **`accessible-role` は定数式（constant expression）必須**:
   - `accessible-role: root.clickable ? AccessibleRole.button : AccessibleRole.text;` のような動的切替はコンパイルエラーになる。
   - **回避策**: `BreadcrumbBar` の現在ページ末尾セグメントや `SkeletonLoader` の `loading` 状態のように役割が変わる場合は、`if` 分岐で要素自体を分離し、各要素に定数の `accessible-role` を指定する。
2. **`in property <string> text` による `accessible-role: text` のシャドウ**:
   - `StatusBadge` のように `text` プロパティを持つコンポーネント内では、`accessible-role: text;` が文字列プロパティ `text` に解決されて型エラーになる。必ず **`accessible-role: AccessibleRole.text;`** と明示修飾する。
3. **プライベート子コンポーネント抽出時の要素 ID 後方互換**:
   - `for` ループ内の `Rectangle` に `forward-focus` を付与するためプライベート `component` へ切り出すと、従来の `<Parent>::<id>`（例: `StatusBar::key-ta`）が `<Child>::<id>` へ変わり `i-slint-backend-testing` の既存 E2E テストが壊れる。
   - **回避策**: 親コンポーネント内のインスタンス宣言へ従来の ID をそのまま引き継ぐ（例: `key-ta := StatusBarTrigger { ... }`）ことで、**既存テストを 1 行も変更せず 100% 後方互換**を維持できる。

---

## 3. 全コンポーネント監査結果マトリクス（`crates/ui-kit/ui/`）

| カテゴリ | ファイル | i18n (`UiI18n`) | フォーカスリング・キーボード | AccessKit / AT-SPI2 属性 |
| :--- | :--- | :--- | :--- | :--- |
| 基盤 | `i18n.slint`, `focus_ring.slint`, `tokens.slint`, `index.slint` | `UiI18n` 新設（日英 100+ 語） | `FocusRing` 新設 | — |
| Shell | `activity_bar.slint` | `activity-bar` | `forward-focus` + `Enter/Space` + `FocusRing` | `tab-list` / `tab` + `item-selected` + `action-default` |
| Shell | `breadcrumb_bar.slint` | `breadcrumb` | クリック可能セグメントに `FocusRing` + `Enter/Space` | `navigation` / `button` + `action-default` |
| Shell | `multi_tab_bar.slint` | タブ閉じる・新規タブ Tooltip | タブ・`×`・`+` すべて `FocusRing` + `Enter/Space` | `tab-list` / `tab` / `button` + `action-default` |
| Shell | `navigation_rail.slint` | 展開/折りたたみラベル・Tooltip | トグル・全ナビ項目に `FocusRing` + `Enter/Space` | `navigation` / `button` + `expandable`/`expanded` |
| Shell | `split_handle.slint` | 水平/垂直リサイズラベル | フォーカス時 2px `focus-ring` + 矢印キー（Shift 3x） | `slider` + `orientation` + `increment`/`decrement` |
| Shell | `status_bar.slint` | Sync・通知・コマンド・ショートカット・Theme | 全 5 トリガーに `FocusRing` + `Enter/Space` | `content-info` + `live-region: polite` + `button` |
| Overlays | `accordion.slint` | 呼び出しタイトル | ヘッダに `FocusRing` + `Enter/Space` | `button` + `expandable`/`expanded` + `action-expand` |
| Overlays | `command_palette.slint` | 全 6 既定文言・検索ラベル | 既存 `↑↓`/`Enter`/`Esc` 維持 | `list-item` + `item-selected`/`index` + `action-default` |
| Overlays | `confirm_dialog.slint` | 全 4 既定文言（＋全 6 アプリ呼び出し側も日英化） | 既存 `Esc` + 標準 `Button` | `region` + `accessible-label: root.title` |
| Overlays | `drawer.slint` | `drawer-title`, `close-drawer` | `Esc` 閉じ追加 + `×` に `FocusRing` | `region` / `button` + `action-default` |
| Overlays | `info_bar.slint` | `close-generic` | アクション・`×` に `FocusRing` + `Enter/Space` | `region` + `live-region` (`polite`/`assertive`) + `button` |
| Overlays | `popover.slint` | `popover-title`, フリップ表示 | `Esc` 閉じ追加 | `region` + `accessible-label` |
| Overlays | `shortcut_overlay.slint` | 全 3 既定文言 | 既存 `Esc` + 標準 `Button` | `region` + `accessible-label` |
| Overlays | `toast_overlay.slint` | `dismiss-notification` | アクション・`×` に `FocusRing` + `Enter/Space` | `region` + `live-region` (`polite`/`assertive`) + `button` |
| Inputs | `auto_suggest_box.slint` | `search-suggestions` | 既存 `↑↓`/`Enter`/`Esc` 維持 | 候補行に `list-item` + `item-selected` + `action-default` |
| Inputs | `code_text_edit.slint` | `accessible-name` 追加 | 既存 2px `focus-ring` 維持 | `TextInput` へ `placeholder`/`read-only`、擬似プレースホルダ `none` |
| Inputs | `color_picker.slint` | コントラスト既定値・各ラベル | SV 平面・Hue・スウォッチすべて `FocusRing` + 矢印/`Enter` | `region` / `slider` / `button` (`checkable`) |
| Inputs | `facet_filter_bar.slint` | 検索・High 優先・クリア・解除 | 全ピル・`×`・クリアに `FocusRing` + `Enter/Space` | `search` / `button` (`checkable`/`checked`) |
| Inputs | `inline_edit.slint` | プレースホルダ・ヒント | トリガーに `FocusRing` + `Enter/Space/F2` 編集開始 | `button` + `action-default` |
| Inputs | `range_slider.slint` | `最小:` / `最大:`・つまみラベル | 両つまみに `FocusRing` + `Left/Right`（Shift ±5） | `slider` + `value`/`min`/`max`/`step` + `increment`/`decrement` |
| Inputs | `segmented_control.slint` | 呼び出しオプション | 各セグメントに `FocusRing` + `Enter/Space/Left/Right` | `tab-list` / `tab` + `item-selected`/`index` |
| Inputs | `tag_input.slint` | プレースホルダ・候補・追加/削除 | 削除 `×`・プリセットに `FocusRing` + `Enter/Space` | `button` + `action-default` |
| Data | `data_grid.slint` | 6 列見出し・選択・ソート | ヘッダ・全選択/行チェックに `FocusRing` + `Enter/Space` | `button` / `checkbox` / `list-item` (`item-selected`) |
| Data | `diff_viewer.slint` | タイトル・`Unified`/`Split` | 内包 `SegmentedControl` 継承 | モード切替 `tab-list` 継承 |
| Data | `dynamic_data_grid.slint` | 右クリック 5 項目・行・スクロール | ヘッダ・`◀`/`▶` に `FocusRing` + 既存セル矢印/`F2` | `button` / `list-item` (`item-selected`/`index`) |
| Data | `log_viewer.slint` | 検索プレースホルダ・`+50 追記` | `LevelPill` に `FocusRing` + `Enter/Space` | `button` (`checkable`/`checked`) + `action-default` |
| Data | `property_grid.slint` | タイトル・増減・切替ラベル | `-`/`+`/enum ボタンに `FocusRing` + `Enter/Space` | `region` / `button` + `Switch`/`LineEdit` ラベル |
| Data | `tree_view.slint` | 検索・Tooltip・階層ラベル | ヘッダ 3 ボタンに `FocusRing` + ツリー枠フォーカス表示 | `button` / `list-item` (`expandable`/`expanded`/`selected`) |
| Feedback | `badge_avatar.slint` | `SyncPill` 4 状態 | `SyncPill` に `FocusRing` + `Enter/Space` | `SyncPill`: `button`, `Avatar`: `image`, `StatusBadge`: `AccessibleRole.text` |
| Feedback | `empty_state.slint` | 既定タイトル・説明文 | 内包標準 `Button` | テキスト・ボタン標準公開 |
| Feedback | `skeleton_loader.slint` | `loading` | 非インタラクティブ | `loading` 時のみ `progress-indicator` |
| DnD | `kanban_board.slint` | 列見出し・ドロップ案内・移動 | `←`/`→` ボタンに `FocusRing` + `Enter/Space` | `button` + カード名付き移動ラベル + `action-default` |
| DnD | `reorderable_list.slint` | `ここに挿入`・上下/削除ラベル | `↑`/`↓`/`×` に `FocusRing` + `Enter/Space` | `button` + 行名付きラベル + `action-default` |
| Charts | `mini_charts.slint`, `realtime_plot.slint` | タイトル・一時停止/再開/リセット | 標準 `Button` | `region` + `accessible-label: root.title` |
| Media | `transport_bar.slint` | 全 8 ボタン・シーク・音量ラベル | 全 8 ボタン + 2 スライダーに `FocusRing` + `Enter/Space/Left/Right` | `button` (`checkable`: Loop/Mute) / `slider` (`increment`/`decrement`) |
| Media | `zoomable_viewport.slint` | 空状態・ズーム 4 ボタン・リセット | 4 ボタンに `FocusRing` + `Enter/Space`（ツールバー幅 204px 調整） | `button` + `action-default` |

---

## 4. 検証結果（Kubuntu 26.04 LTS）

1. **ハードコード残存監査**: Python スクリプトで `crates/ui-kit/ui/`（`i18n.slint` 除く全 40 ファイル）を走査し、日本語リテラル残存 **0 件** を確認。
2. **自動テスト（`cargo test --workspace --no-fail-fast --offline`）**: **172 / 172 PASS**（既存 170 テスト無修正全合格 ＋ 新規 2 テスト＋`app-starter` i18n テスト拡張）。
   - `ui_10_uikit_i18n_runtime_switch_ja_en`: `UiI18n::get(&ui).set_lang("en" / "ja")` による `StatusBar`・`MultiTabBar`・`NavigationRail`・`CommandPalette` の即時日英切替を検証。
   - `ui_11_uikit_accessibility_roles_and_default_actions`: `ContentInfo` / `Navigation` / `TabList` / `Button` / `Slider` の各ロール、`invoke_accessible_default_action()`・`invoke_accessible_increment_action()`・`accessible_expanded()` の動作を自動検証。
   - `starter_01_i18n_runtime_language_switch_updates_tr_labels`: `@tr` と `UiI18n`（`StatusBar`）の同時切替（日英混在ゼロ）を検証。
3. **静的解析 ＆ WGPU ビルド**:
   - `cargo clippy --workspace --all-targets --offline -- -D warnings`: **0 warnings**
   - `cargo check -p video-studio --features wgpu-preview --offline`: **0 errors**
4. **視覚監査（`--snapshot` PNG 27 枚生成・主要 6 画面目視確認）**:
   - `ui-showcase`, `data-studio`, `omni-viewer`, `video-studio` すべてでレイアウト崩れ・見切れゼロ（`ZoomableViewport` の「リセット」ボタンおよび `StatusBar` 右端含む）。

---

## 5. 実機確認項目（Kubuntu 26.04 完了 / Windows 11 持ち越し）

- [x] `crates/ui-kit` 全 39 ファイルの日本語ハードコード撤廃（0 件確認）
- [x] 全 8 アプリの `UiI18n` 同期配線と日英即時切替（`i-slint-backend-testing` 自動検証）
- [x] AccessKit ロール・デフォルトアクション・スライダー増減・展開状態のヘッドレス自動検証（172/172 PASS）
- [x] 4 アプリの `--snapshot` 視覚レイアウト監査（崩れ・見切れなし）
- [ ] Windows 11 実機での Tab 巡回 `FocusRing` 視認性・Windows ナレーター（UI Automation）による全ランドマーク・ボタン・スライダー読み上げ・ハイコントラストテーマ確認

## 参考情報

- Slint `1.19.1` 一次コード: `i-slint-common 1.19.1` (`enums.rs`: `AccessibleRole`, `AccessibleLiveness`), `i-slint-compiler 1.19.1` (`typeregister.rs`, `widgets/fluent/button.slint`, `widgets/fluent/components.slint`, `widgets/fluent/tabwidget.slint`)
- 関連設計・検証記録: [hidpi-theme-accessibility-verification.md](hidpi-theme-accessibility-verification.md), [i18n-and-app-starter-guide.md](i18n-and-app-starter-guide.md)
