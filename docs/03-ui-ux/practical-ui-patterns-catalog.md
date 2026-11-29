---
title: "実用アプリ UI パターン・設計表現カタログと Slint 実装指針（カテゴリ B）"
status: researched
last_updated: "2026-11-30"
slint_version: "1.19.1"
platforms: ["windows-11", "linux-kubuntu-26"]
tags: ["ui-ux", "patterns", "desktop-design", "web-to-desktop", "performance", "accessibility"]
---

# 実用アプリ UI パターン・設計表現カタログと Slint 実装指針（カテゴリ B）

本ドキュメントは、主要 UI ツールキットに単体ウィジェットとして標準搭載されていなくても、**現代のモダンアプリ（VS Code / Linear / Notion / Figma / Raycast 等）およびクラシック〜プロフェッショナルデスクトップアプリで広く使われている UI パターン・設計表現（カテゴリ B）** を網羅的に整理し、Slint `1.19.1` + Rust での実装指針・性能評価・UX 注意点をまとめたカタログである。

---

## 1. 目的と対象スコープ

カテゴリ A（[component-gap-matrix.md](component-gap-matrix.md)）が「個別ウィジェットの搭載ギャップ」であるのに対し、カテゴリ B は **複数コンポーネント・状態管理・操作フロー・マイクロインタラクションの合成によって成立する実用 UI 表現** を扱う。

- **領域区分**: 各項目に `Desktop 主流` / `Web 主流` / `Desktop・Web 共通` を明記し、出自とデスクトップ適合性を区別する。
- **使用頻度**: `S`（ほぼ必須） / `A`（高頻度） / `B`（中頻度） / `C`（用途特化）。
- **実装難易度**: `低`（純 `.slint` 中心） / `中`（Rust 状態・Model 連携要） / `高`（独自描画・高度仮想化・OS 連携要）。

---

## 2. Web 由来 UI をデスクトップアプリへ導入する際の 6 大設計原則

現代の優れた UI パターンの多くは Web アプリや Electron 系デスクトップアプリ（VS Code / Linear / Notion 等）で洗練されてきた。これらを **Slint + Rust のネイティブデスクトップアプリ（Windows 11 / Linux Kubuntu 26 LTS）** へ導入する際は、以下の 6 原則を守ることで「Web の焼き直し」ではない快適な操作性を実現できる。

1. **キーボードファーストと `FocusScope` / フォーカストラップ**
   - Web でありがちなマウス前提ホバー依存（Hover Card・フローティングツールバー等）は、必ずキーボードショートカット・`Tab` 移動・`Esc` キャンセルの代替経路を併設する。
   - Command Palette・Drawer・モーダル表示時は、背景要素へフォーカスが抜けないよう `FocusScope` とフォーカストラップを設計し、閉じた際に元のトリガーへフォーカスを戻す。
2. **情報密度とウィンドウサイズ可変（1000px〜4K・スプリット画面）**
   - Web の広大な余白・LP 調カードをそのまま持ち込むと、デスクトップ業務アプリでは一覧性が著しく低下する。Compact / Comfortable 等の密度設計と、画面半分スナップ（例: 960px 幅）でも破綻しないレスポンシブ折りたたみを用意する。
3. **OS 慣習と日本語 IME との調和**
   - Windows 11（Fluent / 右上ウィンドウボタン / `Ctrl+Y` Redo 併受）と Kubuntu 26 LTS（KDE Breeze / XDG Portal / `Ctrl+Shift+Z`）の慣習差を尊重する。
   - **日本語 IME 最重要ルール**: Command Palette・Inline Edit・ファセット検索・単一キーショートカット（`?`, `j`/`k` 等）において、**IME 変換確定の `Enter` や変換キャンセルの `Esc` でコマンド実行や編集終了が誤爆しないよう**、`TextInput` フォーカス中の単一キー捕捉を抑止し、確定イベントを慎重に扱う（Phase 4-2 で実機検証）。
4. **Wayland / Windows 11 プラットフォーム制約の前提化**
   - Wayland ではアプリ側からグローバル座標を指定した任意ウィンドウ配置ができず、`PopupWindow` もフォーカス喪失で即閉じやすい。Popover・Hover Card・フローティングツールバーは原則 **ウィンドウ内オーバーレイ層** として描画するほうが安定・高速である。
   - `backdrop-blur`（Slint 1.19+）は Skia / FemtoVG のみ対応（Software レンダラ非対応）かつ広範囲適用で GPU 負荷が増すため、フォールバック背景色を用意する。
   - Slint 1.19 の **Reduced Motion 自動追従** を活かし、シマーやスライド等の状態遷移アニメーションが OS 設定で安全に抑止される設計にする。
5. **仮想化・再描画コスト・バイナリサイズ規律**
   - ログビューア・Diff・大量カード一覧は `ListView` 仮想化を徹底し、非表示要素の毎フレーム更新（シマー `Timer` の放置等）を防ぐ。
6. **AccessKit（AT-SPI2 / Windows UIA）アクセシビリティ設計**
   - 独自合成パターンは `accessible-role`・`accessible-label`・`accessible-description` を明示しないとスクリーンリーダー（Orca / ナレーター）から不可視になる。色だけの状態表現（Sync Pill・Diff・ログレベル）を避け、アイコン・テキストを併用する。

---

## 3. カテゴリ B 全 5 領域の詳細カタログ

### B-1. 操作効率・キーボードファースト

| パターン | 領域区分 | 頻度・代表採用アプリ | 参考ツール / デファクト | 実装難易度 |
| :--- | :--- | :--- | :--- | :--- |
| **`Command Palette`（`Ctrl+K` / `Ctrl+Shift+P`）** | Desktop・Web 共通 | **S**（VS Code, Linear, Notion, Raycast, Obsidian） | `cmdk`, shadcn `Command` | 中 |
| **`Quick Switcher`（ファイル・画面・タブ即切替）** | Desktop 主流 | **A**（VS Code `Ctrl+P`, Slack `Ctrl+K`, Obsidian `Ctrl+O`） | `cmdk`, 自前ファジー検索 | 中 |
| **選択時フローティングツールバー** | Web 主流 | **B**（Notion, Figma, Medium, MS Word ミニツールバー） | `Floating UI`, `TipTap` | 中 |
| **クリック即編集（Inline Edit）** | Desktop・Web 共通 | **A**（Linear, Notion, Finder/Dolphin 名前変更, Jira） | Ant Design `Typography.editable` | 低〜中 |
| **ショートカット一覧オーバーレイ（`?`）** | Desktop・Web 共通 | **A**（GitHub, Linear, Gmail, Blender, VS Code） | 自前モーダル＋Keymap | 低 |
| **ファセット検索＆フィルタチップバー** | Desktop・Web 共通 | **S**（Linear, GitHub Issues, Gmail, Explorer 検索） | MUI/Ant/shadcn 合成 | 中 |

#### 項目別 Slint `1.19.1` 実装指針・性能・UX 評価（B-1）

- **`Command Palette`（`Ctrl+K`）**
  - **構成要素と実装方針**: ウィンドウ内中央上部オーバーレイ（モーダル背景 + `Rectangle`）に検索 `LineEdit` と仮想化 `ListView` を配置。Rust 側 `CommandRegistry` で全コマンドを保持し、ファジー検索（軽量スコア関数または `nucleo-matcher`）で上位候補をリアルタイム絞り込み。最近使ったコマンド（MRU）優先表示とショートカットヒント右寄せ表示を実装。
  - **パフォーマンス**: コマンド数百〜数千件でも Rust 側フィルタは < 1ms。`ListView` で可視 8〜10 行のみ描画するため低負荷。
  - **使いやすい UI**: `↑`/`↓` で候補移動（検索入力フォーカスを維持したまま移動可能に）、`Enter` で実行、`Esc` で閉じて元のフォーカスへ復帰。日本語コマンド名・エイリアス（英語＋日本語キーワード）検索と IME 変換中 `Enter` 誤爆防止が重要。

- **`Quick Switcher`**
  - **構成要素と実装方針**: `Command Palette` と同一基盤を共有し、対象を「開いているタブ・最近開いたファイル・プロジェクト内アイテム」に特化。プレフィックス切替（`>` コマンド、`@` シンボル、`#` タグ）で統合することも可能。
  - **パフォーマンス**: ファイル一覧が数万件に及ぶ場合は、インデックス構築を Tokio バックグラウンドで非同期実行し、UI スレッドへ `invoke_from_event_loop` で反映。
  - **使いやすい UI**: パス末尾（ファイル名）を太字・親ディレクトリを薄字で併記し、同名ファイルの視認性を確保。

- **選択時フローティングツールバー**
  - **構成要素と実装方針**: 要素選択（テキスト選択や複数行チェック）を検知し、選択矩形の上端/下端（ウィンドウ端クランプ付き）へ小さな水平アクションバーをオーバーレイ表示。
  - **パフォーマンス**: 表示中のみマウントすれば常時負荷ゼロ。
  - **使いやすい UI**: **Web→Desktop 注意**: デスクトップでは右クリック `ContextMenuArea` が標準操作であるため、フローティングツールバーは「補助の近道」に留め、選択対象を隠さないオフセット配置と `Esc` 非表示を徹底する。

- **クリック即編集（Inline Edit）**
  - **構成要素と実装方針**: 通常時は `Text`（ホバーで薄い枠線/鉛筆アイコン）、クリックまたは `F2` で `editing: true` に切替えて `LineEdit` をインプレース表示。`Enter` / フォーカス喪失で確定、`Esc` で元値へロールバック。
  - **パフォーマンス**: 非編集時は軽量な `Text` のみのため、一覧やヘッダに多数配置しても省メモリ。
  - **使いやすい UI**: 編集開始時にテキスト全選択＋自動フォーカス。日本語 IME の変換確定 `Enter` と編集確定 `Enter` の扱いを実機検証すること。

- **ショートカット一覧オーバーレイ（`?`）**
  - **構成要素と実装方針**: `CommandRegistry` の定義から自動生成する 2〜3 列のカテゴリ別チートシートモーダル。検索欄付きにすると高機能。
  - **パフォーマンス**: 開いたときのみ表示するため極軽。
  - **使いやすい UI**: テキスト入力中（`LineEdit`/`TextEdit` フォーカス中）に `?` を打っても開かないよう `FocusScope` 優先度を制御する。キーキャップ風バッジ（`Ctrl` + `K`）で視認性を高める。

- **ファセット検索＆フィルタチップバー**
  - **構成要素と実装方針**: 検索 `LineEdit` + `FlexboxLayout`（Slint 1.18+ 標準）でアクティブなフィルタチップ（`status: open ×` 等）を折り返し配置 + 「フィルタ追加」Popover + 「すべてクリア」ボタン。
  - **パフォーマンス**: チップ再配置は `FlexboxLayout` で高速。フィルタ適用自体は Rust 側モデルで一括評価。
  - **使いやすい UI**: 各チップのクリックで条件値を即変更できると高速。現在のヒット件数（「128 / 10,000 件表示」）を隣接表示する。

---

### B-2. 情報設計・アプリシェル

| パターン | 領域区分 | 頻度・代表採用アプリ | 参考ツール / デファクト | 実装難易度 |
| :--- | :--- | :--- | :--- | :--- |
| **`Master-Detail` / 3 ペイン構成** | Desktop 主流 | **S**（メーラー, ノートアプリ, RSS, ファイル管理） | `AdwNavigationSplitView`, Qt `QSplitter` | 低〜中 |
| **VS Code 型 Activity Bar＋折りたたみサイドバー／ボトムパネル** | Desktop 主流 | **S**（VS Code, JetBrains 新 UI, Cursor, Zed） | `Dockview`, `gpui-component` | 中 |
| **ウィンドウ幅連動レスポンシブ適応レイアウト** | Desktop・Web 共通 | **A**（Win11 設定, Libadwaita アプリ, Kirigami） | CSS Container Queries, `AdwBreakpoint`, Kirigami `PageRow` | 低〜中 |
| **`Bento Grid` / ダッシュボードカード** | Web 主流 | **B**（監視ダッシュボード, ホーム画面, 分析アプリ） | CSS Grid, MUI/Ant Grid | 低 |
| **`Kanban Board`** | Web 主流 | **A**（Linear, Trello, Jira, GitHub Projects, Obsidian） | `dnd-kit`, `Pragmatic DnD` | 中 |
| **タイムライン / アクティビティフィード** | Desktop・Web 共通 | **B**（Git 履歴, 監査ログ, SNS/チャット, タスク履歴） | Ant Design `Timeline` | 低〜中 |
| **`Diff Viewer`（左右／統合差分）** | Desktop 主流 | **A**（VS Code, Git クライアント, Meld, Code Review） | `Monaco DiffEditor`, `similar` (Rust) | 中〜高 |

#### 項目別 Slint `1.19.1` 実装指針・性能・UX 評価（B-2）

- **`Master-Detail` / 3 ペイン構成**
  - **構成要素と実装方針**: カテゴリ A-5 のリサイズ可能 `SplitView` を 2 連結し、`[ナビペイン | 一覧ペイン (ListView) | 詳細ペイン]` を構成。ペイン幅比率を `AppSettings`（Phase 3-2 確立済）で永続化。
  - **パフォーマンス**: 一覧ペインの仮想化と、選択変更時の詳細ペイン非同期ロード（キャンセル可能な Tokio タスク）で 60fps 維持。
  - **使いやすい UI**: `Tab` や `Ctrl+1`/`2`/`3` でペイン間フォーカス移動。各ペインに最小幅を設定し、ドラッグで潰れすぎないよう保護。

- **VS Code 型 Activity Bar＋折りたたみサイドバー／ボトムパネル**
  - **構成要素と実装方針**: 最左端に固定幅 `44px–48px` のアイコンバー（Activity Bar）、隣接して開閉・リサイズ可能なサイドバー（`Ctrl+B`）、メイン領域下部に開閉・リサイズ可能なボトムパネル（`Ctrl+J`、ログ・問題・コンソール用）。
  - **パフォーマンス**: 折りたたんだペインは `if visible`（Slint `edition: "1.19"`）でレイアウト外へ除外し描画コスト削減。
  - **使いやすい UI**: 同じ Activity Bar アイコンを再クリックするとサイドバーが閉じる VS Code 慣習を取り入れると直感的。各アイコンに `Tooltip` とショートカット表示。

- **ウィンドウ幅連動レスポンシブ適応レイアウト**
  - **構成要素と実装方針**: ルートまたはコンテナの `root.width` に応じた状態切替（例: `>= 1200px` 3 ペイン / `800px–1199px` 2 ペイン＋ドロワー / `< 800px` 単一ペイン＋オーバーレイナビ）。Slint は宣言的バインディングで CSS Container Queries 相当（任意の親 `self.width` 参照）が自然に書ける。
  - **パフォーマンス**: ブレークポイント越え時のみ構造が切り替わるため、リサイズ中の負荷は小さい。
  - **使いやすい UI**: Windows 11 の画面 2 分割・4 分割スナップや Kubuntu のタイル配置で実際にテストし、横スクロールやボタン切れが起きないことを確認。

- **`Bento Grid` / ダッシュボードカード**
  - **構成要素と実装方針**: `GridLayout`（`row`/`col`/`rowspan`/`colspan`）または幅連動 `FlexboxLayout` で異サイズカードを配置。
  - **パフォーマンス**: カード内のミニチャートやリアルタイム数値は更新周期（例: 500ms〜1s）を制限。
  - **使いやすい UI**: **Web→Desktop 注意**: 装飾過多な影や余白を抑え、クリックで詳細ビューへドリルダウンできる実用導線を持たせる。

- **`Kanban Board`**
  - **構成要素と実装方針**: 横並び `HorizontalLayout`（または横 `ScrollView`）内に列コンテナを並べ、各列内部は縦 `ListView`。カードに `DragArea`、各列および挿入位置に `DropArea` を配置し、Rust 側で列間移動・並替えと `UndoStack` 記録を実行。
  - **パフォーマンス**: 各列を `ListView` 仮想化すれば数百枚のカードでも軽快。
  - **使いやすい UI**: ドラッグ中のドロップ先ハイライト（`has-drag` バインディング）に加え、キーボード派向けにカード右クリック／ショートカットでの「右の列へ移動」を提供。

- **タイムライン / アクティビティフィード**
  - **構成要素と実装方針**: `ListView` の各行左側に縦ライン（`Rectangle` 幅 `2px`）＋ノード円を描画し、右側にタイムスタンプ・アクター・内容（`StyledText`）を配置。
  - **パフォーマンス**: `ListView` 仮想化により履歴数千件でも一定メモリ。
  - **使いやすい UI**: 相対時刻（「5 分前」）表示時は `Tooltip` で厳密な絶対日時（ISO 形式）を表示。

- **`Diff Viewer`（左右／統合差分）**
  - **構成要素と実装方針**: Rust の `similar` クレート等でテキスト行差分（追加・削除・変更・行内文字差分）を計算し、表示行モデル（行番号・種別・テキスト断片）へ変換して `ListView` 描画。Unified（単一列）と Split（左右 2 列を 1 行モデルに束ねて同期スクロール）をトグル切替。
  - **パフォーマンス**: 1 行＝1 レコードに正規化して単一 `ListView` で描画すれば、左右スクロール同期ズレが構造上ゼロになり数万行でも 60fps 動作。
  - **使いやすい UI**: 緑/赤の色だけでなく `+`/`-` 記号を必ず併記（色覚配慮）。「次の変更箇所へジャンプ（`F7` / `Alt+↓`）」と折りたたみ（未変更コンテキスト省略）を用意。

---

### B-3. 状態表現・マイクロインタラクション

| パターン | 領域区分 | 頻度・代表採用アプリ | 参考ツール / デファクト | 実装難易度 |
| :--- | :--- | :--- | :--- | :--- |
| **`Skeleton Loader`（シマー読み込み）** | Web 主流 | **A**（Notion, Linear, Slack, モダン業務アプリ） | MUI / Ant / shadcn `Skeleton` | 低 |
| **`Empty State`（空状態＋行動喚起）** | Desktop・Web 共通 | **S**（ほぼ全モダンアプリ, KDE `PlaceholderMessage`） | Ant `Empty`, Kirigami `PlaceholderMessage` | 低 |
| **`Optimistic UI + Undo Toast`** | Desktop・Web 共通 | **S**（Gmail, Linear, Notion, ファイル削除通知） | `Sonner` + 状態管理 | 中 |
| **`Progressive Disclosure`（段階的詳細開示）** | Desktop・Web 共通 | **A**（詳細設定トグル, 高度な検索オプション） | `<details>`, `Expander` | 低 |
| **ドラッグ並替えリスト** | Desktop・Web 共通 | **A**（プレイリスト, タスク優先度, カラム順序設定） | `dnd-kit`, Flutter `ReorderableListView` | 中 |
| **`Hover Card`** | Web 主流 | **B**（GitHub ユーザー/Issue プレビュー, Notion, IDE ホバー定義） | Radix `HoverCard` | 低〜中 |
| **`backdrop-blur` 半透明サーフェス** | Desktop・Web 共通 | **A**（Win11 Mica/Acrylic, macOS Vibrancy, KDE Breeze Blur） | Slint 1.19 `backdrop-blur` | 低 |
| **状態遷移アニメーション** | Desktop・Web 共通 | **A**（パネル開閉, タブインジケータ, ホバー/押下） | Slint `animate` + Reduced Motion | 低 |

#### 項目別 Slint `1.19.1` 実装指針・性能・UX 評価（B-3）

- **`Skeleton Loader`（シマー読み込み）**
  - **構成要素と実装方針**: 最終レイアウトと同じ骨格の角丸 `Rectangle` 群を配置。シマーは `linear-gradient` のオフセットまたは `opacity` を `Timer` / `animation-tick()` で緩やかに変化させる。
  - **パフォーマンス**: **最重要注意**: 読み込み完了時に `if is-loading` で Skeleton を必ずツリーから外し、裏で `animation-tick()` が走り続けて CPU/GPU を消費し続けるバグを防ぐ。
  - **使いやすい UI**: 200ms 未満の高速ローカル処理ではチラつき防止のため Skeleton を出さない（遅延表示）。OS の Reduced Motion 有効時は静的グレーパルスなしへ自動フォールバック。

- **`Empty State`（空状態＋行動喚起）**
  - **構成要素と実装方針**: 中央揃えのアイコン＋見出し＋短い説明＋主アクション `Button`（例: 「最初のアイテムを作成」または「フィルタをクリア」）。「初期空状態」と「検索 0 件」で文言とアクションを明確に分ける。
  - **パフォーマンス**: 極軽。
  - **使いやすい UI**: 初見ユーザーの迷いをなくす最も費用対効果の高い UX 要素。

- **`Optimistic UI + Undo Toast`**
  - **構成要素と実装方針**: 削除・アーカイブ・移動時に確認ダイアログを出さず即座に UI モデルを更新し、裏で遅延コミットタイマー（例: 5 秒）または `UndoStack` へ積む。同時に「〇〇を削除しました [元に戻す]」の `Toast` を表示。
  - **パフォーマンス**: UI 応答レイテンシ体感ゼロ。
  - **使いやすい UI**: 取り消し不可能な破壊的操作（完全削除・外部送信等）には使わず確認 `Dialog` を使い分ける。`Ctrl+Z` でも同じ Undo が効くように統一するとデスクトップらしい心地よさになる。

- **`Progressive Disclosure`（段階的詳細開示）**
  - **構成要素と実装方針**: よく使う基本項目のみ常時表示し、「詳細設定を表示」`Accordion` やトグルスイッチで上級項目を展開。
  - **パフォーマンス**: `if show-advanced`（Slint `edition: "1.19"`）で非表示時のレイアウト・描画コストを削減。
  - **使いやすい UI**: デフォルト値から変更されている詳細項目がある場合はバッジ等で「変更あり（2）」と示すと迷子にならない。

- **ドラッグ並替えリスト**
  - **構成要素と実装方針**: `ListView`（または中規模リスト）の各行にドラッグハンドル（`⋮⋮`）＋`DragArea`、行境界に `DropArea` を配置。ドロップ時に Rust `VecModel` の要素位置を入れ替え、`UndoStack` へ記録。
  - **パフォーマンス**: ドラッグ中は挿入位置インジケータ線（高さ `2px`）のみ描画すれば 60fps 安定。
  - **使いやすい UI**: ハンドル領域に限定するとテキスト選択やクリックと誤爆しない。キーボード代替（`Alt+↑`/`Alt+↓`）を併設。

- **`Hover Card`**
  - **構成要素と実装方針**: `TouchArea.has-hover` に連動した遅延タイマー（表示遅延 350〜500ms、消去猶予 150ms）でウィンドウ内オーバーレイカードを表示。カード上へのマウス移動中は閉じない。
  - **パフォーマンス**: 1 ウィンドウにつき 1 インスタンスを共有再利用すれば省メモリ。
  - **使いやすい UI**: **Web→Desktop 注意**: マウス通過だけでチラつかないよう遅延を必ず入れ、キーボードフォーカスでも同等情報へアクセス可能にする。

- **`backdrop-blur` 半透明サーフェス**
  - **構成要素と実装方針**: Slint `1.19` 組み込みの `backdrop-blur` をサイドバー・フローティングバー・モーダルパネルへ適用（半透明背景色＋1px 境界線と組合せ）。
  - **パフォーマンス**: Skia / FemtoVG で動作するが、Software レンダラでは無効。画面全面やスクロール領域に多用すると GPU フィルレート負荷が上がるため、限定的なサーフェスに留め、設定で「透過効果を無効化」可能にする。
  - **使いやすい UI**: 背面コンテンツが透けて文字コントラストが WCAG 基準（4.5:1）を下回らないよう、半透明色の不透明度（目安 75%〜88%）を Light / Dark 双方で実機・PNG 検証する。

- **状態遷移アニメーション**
  - **構成要素と実装方針**: Slint の `animate property { duration: 150ms; easing: ease-out; }` を活用。デスクトップでは `100ms–200ms` のキレのある短い遷移が適切。
  - **パフォーマンス**: レイアウト再計算を伴う `width`/`height` アニメーションは軽量領域に限定し、重い一覧内では `opacity`/`background` を優先。
  - **使いやすい UI**: Slint 1.19 の Reduced Motion 自動追従を前提に、アニメーション完了に依存したロジック（コールバック遅延等）を書かない。

---

### B-4. 通知・状態可視化

| パターン | 領域区分 | 頻度・代表採用アプリ | 参考ツール / デファクト | 実装難易度 |
| :--- | :--- | :--- | :--- | :--- |
| **履歴付き `Notification Center`** | Desktop・Web 共通 | **A**（VS Code 通知ベル, GitHub, KDE 通知, 業務アプリ） | 自前 Drawer/Popover + Rust 履歴モデル | 低〜中 |
| **同期・保存ステータスバッジ（Sync Pill）** | Desktop・Web 共通 | **S**（Notion, Figma, Google Docs, ローカル自動保存アプリ） | 自前 Badge + Spinner | 低 |
| **インラインバリデーション＆エラーサマリー** | Desktop・Web 共通 | **S**（設定画面, 業務フォーム, ダイアログ） | 自前フォームモデル | 低 |
| **通知領域常駐ポップアップパネル（Tray Popover）** | Desktop 主流 | **B**（Dropbox, Nextcloud, クリップボード管理, システムモニタ） | `SystemTrayIcon` + 補助 `Window` | 中〜高 |

#### 項目別 Slint `1.19.1` 実装指針・性能・UX 評価（B-4）

- **履歴付き `Notification Center`**
  - **構成要素と実装方針**: `Toast` で流れて消えた通知を Rust 側リングバッファ（例: 最大 100 件）へ蓄積し、ステータスバー／ヘッダのベルアイコン（未読 `Badge` 付き）から `Drawer` または `Popover` で一覧閲覧・既読化・エラー詳細コピーを可能にする。
  - **パフォーマンス**: `ListView` 仮想化＋上限件数でメモリ一定。
  - **使いやすい UI**: 「サイレントモード（Do Not Disturb）」トグルを用意すると作業集中を妨げない。

- **同期・保存ステータスバッジ（Sync Pill）**
  - **構成要素と実装方針**: Rust 状態列挙（`Saved` / `Dirty` / `Saving` / `Offline` / `Error(msg)`）をヘッダまたはステータスバーへ小さなピル型バッジで表示。`Saving` 中のみ `Spinner` を表示し、`Error` 時はクリックで再試行やエラー詳細を表示。
  - **パフォーマンス**: 状態変化時のみ再描画。`Spinner` は `Saving` 中のみマウントしてアイドル時 CPU 0% を維持。
  - **使いやすい UI**: 最終保存時刻を `Tooltip` 表示し、ユーザーの「本当に保存されたか？」という不安を解消。

- **インラインバリデーション＆エラーサマリー**
  - **構成要素と実装方針**: 入力項目直下にエラーメッセージと赤枠を出し、フォーム上部にはエラー件数サマリー（クリックで該当入力欄へスクロール＆フォーカス）を配置。
  - **パフォーマンス**: 軽量。
  - **使いやすい UI**: 入力開始直後（未入力のまま）から赤エラーを出さず、初回フォーカスアウト（blur）または送信試行後に表示し、修正中はリアルタイムにエラーを消す（Reward early, punish late）。

- **通知領域常駐ポップアップパネル（Tray Popover）**
  - **構成要素と実装方針**: Slint 組み込み `SystemTrayIcon` のクリックイベントから、`no-frame: true`・`always-on-top: true` の小型セカンダリ `Window` を表示/非表示切替。
  - **パフォーマンス**: 非表示時はウィンドウを隠すだけで常駐 RSS を低く抑えられる。
  - **使いやすい UI**: **Wayland 最重要制約**: Kubuntu 26 LTS（KDE Wayland）ではアプリ側からトレイアイコン座標を取得して直下にウィンドウを配置することがプロトコル上制限される（Win11 と挙動差大）。そのため、Linux Wayland では「通常の小型ウィンドウ表示＋トレイメニュー（StatusNotifierItem）併用」へ自動フォールバックする設計が現実的。

---

### B-5. 専門・プロフェッショナルデスクトップ系

| パターン | 領域区分 | 頻度・代表採用アプリ | 参考ツール / デファクト | 実装難易度 |
| :--- | :--- | :--- | :--- | :--- |
| **リアルタイムログビューア（tail・レベル色分け・正規表現）** | Desktop 主流 | **A**（IDE, サーバ管理, 組込みシリアルモニタ, DB/CI ツール） | 自前 `ListView` + `regex` | 中 |
| **ファイルシステムブラウザ（アイコン／リスト／詳細切替）** | Desktop 主流 | **A**（Explorer, Dolphin, IDE, アセット管理） | `TreeView` + `DataGrid` + 仮想 `GridView` 合成 | 中〜高 |
| **ルーラー（目盛り）＆ミニマップ** | Desktop 主流 | **C**（VS Code ミニマップ, Figma, GIMP, DTP/CAD） | `Path` / `Image` バッファ | 中〜高 |
| **ノードグラフエディタ（接続線付きビジュアルフロー）** | Desktop 主流 | **C**（Blender Shader, Unreal Blueprint, ComfyUI, 音声ルーティング） | Zoom/Pan キャンバス + `CubicTo` `Path` | 高 |
| **トラック型タイムライン / シーケンサ** | Desktop 主流 | **C**（動画編集, DAW, アニメーションキーフレーム） | 仮想トラック `ListView` + 時間軸スクラブ | 高 |
| **16 進 / 構造化バイナリビューア** | Desktop 主流 | **C**（HxD, ImHex, パケット解析, ファームウェア解析） | `ListView`（16 バイト/行仮想化）+ `memmap2` | 中 |
| **印刷プレビュー・ページ区切り表示** | Desktop 主流 | **C**（Office, PDF ツール, 帳票出力アプリ） | PDF 生成（`printpdf`/`typst`）+ ページ `Image` 描画 | 高 |

#### 項目別 Slint `1.19.1` 実装指針・性能・UX 評価（B-5）

- **リアルタイムログビューア**
  - **構成要素と実装方針**: Rust 側でリングバッファ（例: 100,000 行）と `regex` フィルタ＋レベルフィルタ（TRACE/DEBUG/INFO/WARN/ERROR）を保持し、フィルタ済みインデックス配列を `ListView` に供給。`auto_follow`（末尾追従）フラグを設け、ユーザーが上へスクロールしたら自動解除、「最新へ戻る」ボタンを表示。
  - **パフォーマンス**: 高頻度ログ流入時は 1 行ずつ UI 更新せず、**16ms〜50ms バッチ集約**で `VecModel` へ反映することで 10 万行規模でも CPU・メモリを低く保てる。
  - **使いやすい UI**: 等幅フォント指定、レベル別カラーバッジ＋テキスト（`WARN`/`ERROR`）併記、行クリックでの詳細折り返し展開・ワンクリックコピー。

- **ファイルシステムブラウザ（アイコン／リスト／詳細切替）**
  - **構成要素と実装方針**: `BreadcrumbBar` + サイド `TreeView` + ビュー切替 `SegmentedControl`（詳細=`DataGrid` / アイコン=仮想 `GridView` / リスト=`ListView`）の統合パターン。ディレクトリ走査とサムネイル生成は Tokio 非同期ワーカーで実行。
  - **パフォーマンス**: 大量ファイル（1 万件超）のディレクトリでも非同期読み込み＋仮想化で UI フリーズを防止。
  - **使いやすい UI**: `Backspace`/`Alt+←` 親移動、`F2` 名前変更、`Ctrl+C`/`V`、選択件数と合計サイズのステータスバー表示。

- **ルーラー（目盛り）＆ミニマップ**
  - **構成要素と実装方針**: ルーラーはビューポートの `scale`/`offset` に応じて目盛り間隔を動的決定し `Path` または `SharedPixelBuffer` で描画。ミニマップは全体縮小サムネイル（低頻度更新）上に現在ビューポート枠を重ね、ドラッグで高速スクロール。
  - **パフォーマンス**: ミニマップを毎フレーム再レンダリングせず、コンテンツ変更時のみオフスクリーン再生成（デバウンス）する。
  - **使いやすい UI**: ルーラー上にカーソル位置ガイドラインをリアルタイム表示すると精密作業の視認性が上がる。

- **ノードグラフエディタ**
  - **構成要素と実装方針**: Zoom/Pan キャンバス上にノード（位置・入出力ポート付きコンポーネント）を配置し、接続エッジを `Path`（`MoveTo` + `CubicTo` ベジェ曲線）で描画。Rust 側で DAG 循環検知・トポロジカルソート・選択集合を管理。
  - **パフォーマンス**: ノード数百個以上ではビューポート外カリング（画面外ノード/エッジをモデルから除外）が必須。
  - **使いやすい UI**: ポート近傍へのスナップ吸着、接続可能型の色・形状ヒント、ミニマップと「全体を表示（`F`）」ショートカット。

- **トラック型タイムライン / シーケンサ**
  - **構成要素と実装方針**: 上部に時間軸ルーラー＋再生ヘッド（スクラブ可能）、左にトラックヘッダ（ミュート/ソロ/ロック）、右に水平ズーム・スクロール連動クリップ領域。縦方向は `ListView` 仮想化、横方向は時間範囲カリング。
  - **パフォーマンス**: 再生ヘッド移動時は再生ヘッドの `x` 座標のみ更新し、全クリップの再レイアウトを避ける。
  - **使いやすい UI**: グリッドスナップトグル、再生/一時停止（`Space`）、拡大/縮小（`Ctrl+Wheel`）、複数クリップの同時移動・Undo 対応。

- **16 進 / 構造化バイナリビューア**
  - **構成要素と実装方針**: 1 行＝16 バイト固定長のため、`ListView` の行インデックス `row` からファイルオフセット `row * 16` を O(1) 計算し、`memmap2` 等で必要な数 KB のみ遅延読込・16 進＋ASCII 整形。
  - **パフォーマンス**: 数 GB のバイナリファイルでも数 MB の RSS で瞬時に開ける、Slint + Rust の強みが最も活きるパターンの 1 つ。
  - **使いやすい UI**: オフセットジャンプ（`Ctrl+G`）、16 進領域と ASCII 領域の選択ハイライト同期、右インスペクタでの選択バイト列の `u16`/`u32`/`f32`/UTF-8 解釈表示。

- **印刷プレビュー・ページ区切り表示**
  - **構成要素と実装方針**: Slint 自体には印刷エンジンがないため、Rust 側でレイアウト・PDF/ベクタ生成（`typst` / `printpdf` 等）＋ページごとのラスタライズ（`Image`）を行い、Zoom/Pan ビューアで表示、OS 印刷コマンド/ダイアログへ渡す。
  - **パフォーマンス**: 表示中の前後 1〜2 ページのみレンダリングキャッシュ。
  - **使いやすい UI**: 用紙サイズ（A4/Letter）・向き・余白変更時の非同期プレビュー更新と現在ページ表示。

---

## 4. Phase 4-2 以降の実機確認項目

- [ ] `Command Palette`（`Ctrl+K`）および `Inline Edit` における日本語 IME（Kubuntu Fcitx5/IBus・Windows 11 MS-IME）変換確定 `Enter` / キャンセル `Esc` の誤爆有無検証
- [ ] `Skeleton Loader`（シマー）と状態遷移アニメーションが OS の Reduced Motion 設定（KDE Plasma / Windows 11）に追従して安全に抑止されることの実機確認
- [ ] `backdrop-blur` サーフェスの Skia / FemtoVG / Software 各レンダラでの見た目・コントラスト・フレームレート差の実測
- [ ] リアルタイムログビューア（100,000 行）および `Diff Viewer`（10,000 行）での `ListView` 仮想化スクロール性能・VmRSS 計測
- [ ] `Kanban Board`・ドラッグ並替えリストにおける `DragArea` / `DropArea` の Wayland 実機操作感・アクセシビリティ代替操作確認
- [ ] `SystemTrayIcon` + Tray Popover の KDE Wayland vs Windows 11 挙動差検証

---

## 5. 参考情報

| ソース | URL | 種別 | 確認日 |
| :--- | :--- | :--- | :--- |
| Slint 公式ドキュメント（Built-in Elements / Animations / Drag & Drop / Reduced Motion） | https://docs.slint.dev/ | 公式ドキュメント | 2026-11-30 |
| Slint 1.19 リリースノート・ブログ | https://slint.dev/blog | 公式ブログ | 2026-11-30 |
| Microsoft Fluent 2 / WinUI 3 Design Guidelines | https://learn.microsoft.com/en-us/windows/apps/design/ | 公式ガイドライン | 2026-11-30 |
| GNOME Human Interface Guidelines (Libadwaita) | https://developer.gnome.org/hig/ | 公式ガイドライン | 2026-11-30 |
| KDE Human Interface Guidelines (Kirigami 6) | https://develop.kde.org/hig/ | 公式ガイドライン | 2026-11-30 |
| shadcn/ui & Radix UI Primitives | https://ui.shadcn.com/ | 公式ドキュメント | 2026-11-30 |
| TanStack Table / Floating UI / cmdk / Sonner / dnd-kit 関連仕様 | https://tanstack.com/table/ | 公式ドキュメント | 2026-11-30 |
