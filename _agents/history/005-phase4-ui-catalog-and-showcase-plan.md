# 005: Phase 4 計画（拡張 UI コンポーネント・実用 UI 表現の徹底調査とショーケース実装）

- **記録日**: 2026-11-29
- **位置づけ**: Phase 4 の開始にあたって確定した調査方針・対象スコープ・成果物構成の計画書。
- **関連ブランチ**: `docs/phase4-ui-catalog`（Phase 4-1 調査用）→ `feat/phase4-ui-showcase`（Phase 4-2 実装予定）

---

## 1. 目的とユーザー方針決定

実用的なデスクトップアプリ開発に向け、**Slint 標準以外のコンポーネント**および**実用アプリで広く使われている UI 設計表現**を広く実装したアプリを構築する。

### 確定した調査・設計方針
1. **「現代的」な UI を中心としつつも限定しない**:
   - 現代のモダンアプリ（VS Code / Linear / Notion / Figma 等）で多用される UI 表現を中心に据えつつ、**クラシックな業務・プロフェッショナルデスクトップ系や専門用途を含む、有用な UI コンポーネント・パターンをできるかぎり網羅**する。
2. **標準搭載ギャップと非標準パターンの 2 層調査**:
   - **カテゴリ A**: 他の主要 UI ツールキットには標準搭載されているが、Slint `1.19` には未搭載または機能限定的なコンポーネント・UI 機能。
   - **カテゴリ B**: 主要ツールに標準搭載されていなくても、実用アプリで広く使われている UI パターン・コンポーネント表現。
3. **Desktop アプリと Web アプリの明確な区別**:
   - 比較対象ツール・各 UI 項目のすべてにおいて、`Desktop 主流` / `Web 主流` / `Desktop・Web 共通` を明確に区分する。
   - Web 由来 UI をデスクトップアプリへ導入する際の注意点（キーボード操作・ウィンドウ幅・OS 慣習との調和）も併記する。
4. **機能ごとの詳細調査**:
   - どのツールに標準搭載されているか（一次情報ベースの搭載マトリクス）
   - 実用アプリでの使用頻度・代表採用例
   - Slint + Rust での実装方針・難易度・パフォーマンス／UI・UX 評価軸（プロジェクト最優先の 2 軸）

---

## 2. 全体ロードマップ（Phase 4）

| サブフェーズ | 目的 | ブランチ（予定） | 主な成果物 |
| :--- | :--- | :--- | :--- |
| **Phase 4-1（徹底調査＆カタログ化）** | カテゴリ A / B を一次情報ベースで広く調査し、ツール別搭載マトリクス・使用頻度・Slint 実装方針・Phase 4-2 実装優先順位を体系化 | `docs/phase4-ui-catalog` | `docs/03-ui-ux/component-gap-matrix.md`, `docs/03-ui-ux/practical-ui-patterns-catalog.md`, `docs/03-ui-ux/phase4-showcase-roadmap.md` ＋ 索引・一次ソース更新 |
| **Phase 4-2（拡張 UI 実装＆ショーケース）** | Phase 4-1 で選定した高頻度・高価値 UI を Slint + Rust で再利用可能に実装し、実際に動く実用 UI ショーケースアプリを構築・検証 | `feat/phase4-ui-showcase` | 再利用 UI クレート（例: `crates/ui-kit`）＋新規アプリ（例: `apps/ui-showcase`）＋オフスクリーン PNG・Wayland 実機・AT-SPI2・性能検証 |

※ 既存の `apps/ui-gallery`（Phase 2 標準部品見本市）および `apps/desktop-patterns`（Phase 3 実践アーキテクチャ）は変更せず、独立した新規クレート・アプリとして構築する。

---

## 3. ベースラインと選定比較ツール

### 3.1 ベースライン：Slint `1.19.1` 標準搭載（一次コード確認済）
- **`std-widgets.slint` 標準ウィジェット（21 種）**:
  `Button`, `CheckBox`, `ComboBox`, `DatePickerPopup`, `GroupBox`, `LineEdit`, `ListView`, `ProgressIndicator`, `RadioGroup`, `ScrollView`, `Slider`, `SpinBox`, `Spinner`, `StandardButton`, `StandardListView`, `StandardTableView`, `Switch`, `TabWidget`, `TextEdit`, `TimePickerPopup`, `AboutSlint`
- **組み込み要素・基盤機能**:
  `MenuBar` / `Menu`, `ContextMenuArea`, `Dialog`, `PopupWindow`, `StyledText`（インライン Markdown のみ）, `SystemTrayIcon`, `TouchArea`, `FocusScope`, `backdrop-blur`, `Path`, `Timer` 等

### 3.2 比較対象ツール（Desktop 6 系統 / Web 5 系統）
- **Desktop 系（6 系統）**:
  1. **WinUI 3**（Windows 11 / Fluent Design 原典）
  2. **Qt 6**（Qt Widgets + Qt Quick Controls — クラシック〜モダンデスクトップの最大公約数）
  3. **GTK4 + Libadwaita**（Linux GNOME モダンデスクトップ基準）
  4. **KDE Kirigami**（Kubuntu 26 LTS / KDE Plasma 6 基準）
  5. **Avalonia UI / Flutter Desktop**（クロスプラットフォーム成熟枠）
  6. **Rust GUI 他勢力（参考: `egui` / `iced` / `GPUI`）**（Rust エコシステム内比較）
- **Web 系（5 系統）**:
  1. **HTML / CSS / Web 標準**（`<dialog>`, Popover API, `<details>`, `<datalist>`, CSS Grid / Container Queries 等）
  2. **Material UI (MUI) / Fluent UI Web**（大手デザインシステム標準）
  3. **Ant Design**（業務・管理画面系高密度 UI の代表）
  4. **Radix UI / shadcn/ui**（現代モダン Web アプリの合成型コンポーネント標準）
  5. **Web 実務デファクトライブラリ群（補足）**（TanStack Table, cmdk, Sonner, dnd-kit 等）

---

## 4. 調査対象領域（現代的 UI 中心＋クラシック／業務／専門系を広く網羅）

### カテゴリ A：他ツール標準搭載 × Slint `1.19` 未搭載・機能限定的
1. **ナビゲーション・ウィンドウシェル**:
   - 折りたたみ式 `NavigationView` / サイドレール、`BreadcrumbBar`（パンくず）、閉じる・追加・並替え対応 `TabView`、カスタム CSD `TitleBar` 統合、`Toolbar` / `ToolButton` / `SplitButton` / `Ribbon`、多機能ステータスバー、`Stepper` / `Wizard`、`Pagination`
2. **階層・構造データ表示**:
   - `TreeView`、`TreeTable`、高機能 `DataGrid`（列リサイズ・固定列・並び替え・フィルタ・インライン編集・複数選択）、`PropertyGrid` / `Inspector`、折り返しレイアウト（`FlowLayout` / `Wrap`）、仮想 `GridView`、`Transfer`（デュアルリストビルダー／シャトル）
3. **高度な入力・ピッカー**:
   - 検索補完付き `AutoSuggestBox` / フィルタ付き `Combobox`、`TreeSelect`、`MultiSelect` / `TagInput`（チップ入力）、`ColorPicker`、`CalendarView` / `DateRangePicker`、`RangeSlider`（2 ハンドル）、`MaskedInput`（書式制約入力）、`ShortcutRecorder` / `KeySequenceEdit`、`SegmentedControl`、`Rating`、リッチテキスト／コードエディタ（行番号・シンタックスハイライト）
4. **フィードバック・オーバーレイ**:
   - `InfoBar` / `Alert Banner`、`Toast` / `Snackbar`、アンカー追従＋画面端自動フリップ付き `Popover` / `Flyout`、`Drawer` / `Sheet`、`Accordion` / `Expander`、`TeachingTip`、`Badge` / `Avatar`、クラシック設定ダイアログ／プロパティシート（左ツリー＋右フォーム）
5. **デスクトップ固有レイアウト・操作基盤**:
   - `SplitView` / `Docking`・切り離しフローティングパネル（Tear-off / Undockable）・クラシック MDI、ドラッグ＆ドロップ（アプリ内並替え＋OS 外部ファイルドロップ）、範囲選択（Shift/Ctrl・ラバーバンド選択）、Undo/Redo フレームワーク、ショートカット管理、Zoom / Pan キャンバス
6. **データ可視化・メディア・文書**:
   - チャート（折れ線・棒・円・スパークライン）、フル機能 Markdown レンダリング（見出し・表・コードブロック・チェックリスト）、動画 / 音声再生、WebView 埋め込み

### カテゴリ B：標準搭載されていなくても実用アプリで広く使われる UI パターン・表現
1. **操作効率・キーボードファースト**:
   - `Command Palette`（`Ctrl+K`）、`Quick Switcher`、選択時フローティングツールバー、クリック即編集（Inline Edit）、ショートカット一覧オーバーレイ（`?`）、ファセット検索＆フィルタチップバー
2. **情報設計・アプリシェル**:
   - `Master-Detail` / 3 ペイン構成、VS Code 型 Activity Bar＋折りたたみサイドバー／ボトムパネル、ウィンドウ幅連動レスポンシブ適応レイアウト、`Bento Grid` / ダッシュボードカード、`Kanban Board`、タイムライン／アクティビティフィード、`Diff Viewer`（左右／統合差分）
3. **状態表現・マイクロインタラクション**:
   - `Skeleton Loader`（シマー読み込み）、`Empty State`（空状態＋行動喚起）、`Optimistic UI + Undo Toast`（「削除しました — 元に戻す」）、`Progressive Disclosure`（段階的詳細開示）、ドラッグ並替えリスト、`Hover Card`、`backdrop-blur` 半透明サーフェス、状態遷移アニメーション
4. **通知・状態可視化**:
   - 履歴付き `Notification Center`、同期・保存ステータスバッジ（Sync Pill）、インラインバリデーション＆エラーサマリー、通知領域常駐ポップアップパネル（Tray Popover）
5. **専門・プロフェッショナルデスクトップ系**:
   - リアルタイムログビューア（自動追従 tail・レベル別色分け・正規表現フィルタ）、ファイルシステムブラウザ（アイコン／リスト／詳細切替）、ルーラー（目盛り）＆ミニマップ、ノードグラフエディタ（接続線付きビジュアルフロー）、トラック型タイムライン／シーケンサ、16 進／構造化バイナリビューア、印刷プレビュー・ページ区切り表示

---

## 5. 各機能の調査スキーマ（統一フォーマット）

| 項目 | 記述内容 |
| :--- | :--- |
| **領域区分** | `Desktop 主流` / `Web 主流` / `Desktop・Web 共通` |
| **搭載ツールマトリクス** | Desktop 6 系統 × Web 5 系統ごとの `◎ 標準` / `○ 公式拡張` / `△ 限定的` / `— 未搭載` と公式ウィジェット名 |
| **使用頻度** | `S（ほぼ必須）` / `A（高頻度）` / `B（中頻度）` / `C（用途特化）` ＋ 代表的採用アプリ例 |
| **Slint `1.19` 現状** | 未搭載か、標準ウィジェットの何が不足しているか（一次コード根拠） |
| **Slint + Rust 実装方針** | 純 `.slint` / Rust 状態・Model 連携 / 外部クレート要否・実装難易度（低 / 中 / 高） |
| **性能・UX 評価（2 大軸）** | **パフォーマンス**（仮想化・再描画コスト・アニメ負荷・サイズ影響）と **使いやすい UI**（日本語 IME・キーボード操作・AccessKit 設計・Web→Desktop 導入時の注意点） |

---

## 6. Phase 4-1 予定成果物と完了条件

- [x] `docs/03-ui-ux/component-gap-matrix.md`（`status: researched`）
- [x] `docs/03-ui-ux/practical-ui-patterns-catalog.md`（`status: researched`）
- [x] `docs/03-ui-ux/phase4-showcase-roadmap.md`（`status: draft`：Tier 1〜3 優先順位・新規アプリ構成案）
- [x] `docs/README.md` および `docs/references/sources.md` の同時更新
- [x] 公開安全チェック後、ユーザー承認を得て `main` へ Squash Merge
