---
title: "実用デスクトップアプリ 3 本の開発で直面した Slint 1.19 + Rust の壁と実践回避パターン"
status: verified
last_updated: "2026-11-30"
slint_version: "1.19.1"
platforms: ["windows-11", "linux-kubuntu-26"]
tags: ["architecture", "slint-walls", "practical-apps", "dynamic-table", "ime", "async", "markdown", "sqlite"]
---

# 実用デスクトップアプリ 3 本の開発で直面した Slint 1.19 + Rust の壁と実践回避パターン

簡単な見本市やスターターではなく、異なる 3 カテゴリの**複雑な実用デスクトップアプリ**を実際に設計・実装・テスト・Kubuntu 26.04 LTS 実機検証まで通したことで、Slint 1.19.1 + Rust の**実戦ならではの壁（設計・コンパイラ・描画・非同期・IME・UX の限界）**と再現可能な回避パターンが明確になった。

## 対象アプリ（Phase 7 実装物）

| アプリ | カテゴリ | 主な機能 | 検証した主な壁 |
| :--- | :--- | :--- | :--- |
| **`apps/log-workbench`** | 開発者・運用 | 100k〜200k 行 JSONL/テキスト自動解析、非同期 Regex＋ファセット検索（キャンセル付き）、ライブ `tail -f` 追記、行詳細インスペクタ、ブックマーク、リアルタイム受信レートグラフ、マルチタブ、フィルタ出力 | `ListView` 増分追記フリッカー、非同期検索の `Send` 境界と世代キャンセル、固定行高仮想化と長文表示、メモリ制御 |
| **`apps/md-studio`** | ナレッジ管理・エディタ | ローカル Vault フォルダ読込・全文検索、スプリットビュー（編集＋`pulldown-cmark` 構造化ブロック `ListView` プレビュー）、インタラクティブ Task チェックボックス、見出しアウトライン、バックリンク（`[[wikilink]]`）、外部編集競合バナー、Undo/Redo、Command Palette | `StyledText` 表現限界、`TextEdit` と日本語 IME・ショートカット衝突、プログラム更新フィードバックループ、`if` ブロック内 ID スコープ |
| **`apps/data-studio`** | データ・DB ツール | 組込み SQLite（`rusqlite 0.43 bundled`）、CSV/JSON 直接取込＆SQL クエリ、`sqlite3_interrupt` 実行中断、**任意 N 列の動的仮想 DataGrid**（同期横スクロール・列リサイズ・ソート・インライン編集）、8 ビン列統計ヒストグラム | 動的カラム数とネスト `Model` 爆発（Lazy Model 化）、Slint 1.19 レイアウトバインディングループ、`col` 予約プロパティ、クロス OS SQLite ビルド |

---

## 壁 1: 実行時に列数が変わる動的 DataGrid とネスト `Model` のメモリ／CPU 爆発

### 症状・原因
- Slint の `struct` はコンパイル時固定フィールドしか持てない。従来の `DataGrid`（`crates/ui-kit/ui/data/data_grid.slint`）のように `col0`〜`col5` をハードコードすると、SQLite / CSV / JSON のように「テーブル切替や `SELECT` 文ごとに 2 列〜30 列へ変化するデータ」を表現できない。
- `DynamicGridRow { cells: [DynamicCellData] }` のようにネストモデルを使うと動的列数は表現できるが、**素朴に全行を `VecModel<DynamicGridRow>` へ一括変換（Eager 構築）すると、100,000 行 × 12 列で 100,000 個の `VecModel` と 1,200,000 個の `SharedString` を事前生成**してしまい、UI が数百 ms 停止しメモリも激増する。

### 実証済み回避パターン（`crates/ui-kit/ui/data/dynamic_data_grid.slint` + `apps/data-studio/src/lazy_model.rs`）
1. **カスタム Lazy `slint::Model`（`LazyDynamicTableModel`）**:
   - Rust 側の純粋データ構造 `Rc<RefCell<DynamicTableState>>` を保持し、`Model::row_data(row)` が呼ばれたとき**だけ**可視行（通常 20〜30 行）分の `VecModel<DynamicCellData>` をオンデマンド生成する。
   - **実測効果（100,000 行 × 12 列, `release-thin`）**: Eager `VecModel` 構築 **`157.15 ms`** に対し、Lazy Model 構築＋30 行可視領域読み出しは **`0.052 ms`**（**`3,029.0 倍`高速**）。
2. **固定ヘッダと仮想 `ListView` 本体の同期横スクロール**:
   - Slint の `ListView` は縦方向のみ仮想化される。共通の `in-out property <length> scroll-x` を持ち、ヘッダ行と各仮想行のセル帯を `x: -min(root.scroll-x, root.max-scroll-x)` でシフト＋`clip: true` することで、縦仮想化を維持したまま 16 列以上の横スクロールとヘッダ完全整列を実現した。

---

## 壁 2: Slint 1.19 `edition: "1.19"` のレイアウトバインディングループと予約プロパティ

### 実際に遭遇したコンパイルエラー 2 件
1. **`error: Cannot override property 'col'`（予約プロパティ衝突）**:
   - `DynamicHeaderCell inherits Rectangle` に `in property <DynamicColumnHeader> col;` を定義したところ失敗。Slint では `col` / `row` / `colspan` / `rowspan` が `GridLayout` 用の組み込み予約プロパティとして全要素に存在するため、`header` 等へ改名が必要。
2. **`error: The binding for the property 'max-scroll-x' is part of a binding loop`**:
   - `DynamicDataGrid` 内で `property <length> max-scroll-x: max(0px, root.total-table-width - max(1px, root.width - 20px));` を定義し、子 `VerticalLayout` 内で `if root.max-scroll-x > 0px: Rectangle { height: 22px; ... }` と条件マウントすると、**「子の有無 → `VerticalLayout` のサイズ → `DynamicDataGrid.width` → `max-scroll-x` → 子の有無」** の循環依存が成立し、Slint 1.19 ではコンパイルエラーとなる。

### 実証済み回避パターン
- `DynamicDataGrid` のルート直下 `VerticalLayout` に明示的な `x: 0px; y: 0px; width: parent.width; height: parent.height;` を与えて親サイズへの逆流を断つ。
- スクロールバー領域は `if` で出し入れせず**常時マウント**し、`opacity: root.max-scroll-x > 0px ? 1.0 : 0.45;` で活性表現を切り替える。

---

## 壁 3: ライブ `tail -f` 追記時の `ListView` フリッカー＆スクロール位置飛び

### 症状・原因
- 250ms ごとにログが追記されるワークベンチで `ModelNotify::reset()` や `VecModel::set_vec(...)` を呼ぶと、`ListView` がデリゲートを再生成して画面が一瞬ちらつき、ユーザーが過去ログを読んでいる最中でもスクロール状態が不安定になる。
- なお、Slint 1.19 では `ListView.viewport-y` が非推奨（deprecated）となり **`content-y`** へ移行されている点にも注意が必要（コンパイル警告で確認）。

### 実証済み回避パターン（`apps/log-workbench/src/controller.rs`）
- カスタム `LazyLogModel` を実装し、新規追記行が現在のフィルタ条件に合致した場合のみ **`ModelNotify::row_added(old_vis_len, added_vis)`** を発行する。
- `auto-follow` が有効なときだけ `log-list.content-y = -(content-h - log-list.height);` を更新し、オフのときはユーザーの閲覧位置を完全維持する。
- 実測: 20 バッチ × 1,000 行の増分追記が **`1.154 ms/batch`**（`release-thin`）で完了。

---

## 壁 4: 重い正規表現・SQL 処理の UI 非ブロック化、`Rc<RefCell>` と `Send` 境界、真の中断

### 症状・原因
- Slint の `Model` や `ComponentHandle` に紐づくコントローラ状態は UI スレッド専用の `Rc<RefCell<...>>` で管理されるため、`tokio::spawn` / `spawn_blocking` クロージャへ直接ムーブできない（`!Send`）。
- また、ユーザーが検索欄へ高速タイプした際に古い検索結果が後から返ってきて最新結果を上書きするレースコンディションや、重い SQL クエリ（再帰 CTE・巨大結合等）がキャンセルできない問題が起きやすい。

### 実証済み回避パターン
1. **世代番号（`Arc<AtomicU64>`）による協調キャンセル＋デバウンス（`apps/log-workbench`）**:
   - 入力変更ごとに `search_gen.fetch_add(1)` をインクリメントし、90ms デバウンス後に `spawn_blocking` で 4,096 行ごとに `active_gen.load() != generation` をチェックして即中断。
   - 結果は `slint::invoke_from_event_loop` 経由で UI スレッドの `thread_local!` スロットへ受け渡し、最新世代と一致する場合のみ `LazyLogModel` へ反映する。
   - 入力途中の不正な正規表現（例: `[unclosed(`）はエラー `InfoBar` のみ表示し、直前の正常な検索結果リストを保持する。
2. **SQLite ネイティブ中断（`rusqlite::InterruptHandle`, `apps/data-studio`）**:
   - `conn.get_interrupt_handle()` をコントローラに保持し、「クエリ中断」ボタンから `interrupt_handle.interrupt()` を呼ぶことで、バックグラウンド実行中の SQL を C レベル（`sqlite3_interrupt`）で安全に中断できる。
   - **検証で判明した注意点**: `sqlite3_interrupt()` は「実行中のステートメント」がない状態では自動クリアされるため、単体テストでも実際に別スレッドから実行中クエリへ割り込む構成で検証する必要がある。

---

## 壁 5: `StyledText` の表現限界を超える動的 Markdown プレビュー＆インタラクティブ操作

### 症状・原因
- Slint 1.19 の `@markdown(...)` マクロは**コンパイル時専用**であり、実行時にユーザーが編集した Markdown 文字列を動的パースする公式 API はない。さらに `StyledText` 自体も見出し・表・コードブロック・引用・水平線・チェックボックスに非対応である。

### 実証済み回避パターン（`apps/md-studio/src/markdown.rs`）
- `pulldown-cmark 0.13`（`ENABLE_TABLES | ENABLE_TASKLISTS | ENABLE_STRIKETHROUGH`）で Markdown をフラットな **`Vec<PreviewBlock>`**（`h1`/`h2`/`h3`/`p`/`code`/`quote`/`list`/`task`/`thead`/`trow`/`hr`）へ変換し、Slint の仮想 **`ListView`** でブロック種別ごとにリッチ描画する。
- **インタラクティブ Task チェックボックス**: 各タスク項目に `task_ordinal` を付与し、プレビュー側のチェックボックスクリックで Markdown 原文の `- [ ]` ↔ `- [x]` を直接書き換えて `UndoStack` へ積む双方向編集を実現。
- **実測性能（`release-thin`）**: 9,500 行（200 KB, 4,500 ブロック, 500 見出し）の完全パースが **`2.90 ms`**。キーストローク単位のリアルタイム更新でも 60 FPS 予算（16.67 ms）に余裕で収まる。

---

## 壁 6: `TextEdit` の日本語 IME 保護・フィードバックループ・`if` ブロック内 ID スコープ

### 実際に遭遇した 3 つの実戦トラップ
1. **日本語 IME とグローバルショートカットの衝突**:
   - ルート `FocusScope` の `capture-key-pressed` で単一キー（`?`, `j`, `k`）や `Enter` / `Esc` を無条件に捕捉すると、`TextEdit` 内で日本語 IME 変換確定（`Enter`）や変換キャンセル（`Esc`）が誤爆する。
   - **対策**: `capture-key-pressed` は **`Ctrl+K` / `Ctrl+S` / `Ctrl+B` / `Ctrl+1..3` 等の修飾キー付きコードとオーバーレイ表示中の `Esc` のみ**に厳格限定し、素のキー入力・`Enter`・通常時 `Esc` は常に `reject` して `TextEdit` と OS IME へ通す。
2. **`TextEdit.text` のプログラム書き換えによるフィードバックループ**:
   - ノート切替・Undo/Redo・タスクチェック切替で Rust から `ui.set_editor_text(...)` を呼ぶと、変更通知が循環して Undo 履歴を汚す恐れがある。
   - **対策**: `suppress_editor_change: bool` ガードでプログラム更新中のみ `editor-text-changed` を抑止し、`TextEdit` の `edited => { root.editor-text-changed(self.text); }`（引数なし構文）と組み合わせて安定運用する。
3. **`if` 条件ブロック内の要素 ID は外部から参照不可（`Cannot access id 'preview-list'`）**:
   - Edit/Split/Preview 切替のために `preview-list := ListView` を `if root.view-mode == 1 || root.view-mode == 2:` 内に置くと、外部 `public function` から `preview-list.content-y = ...` を書けない。
   - **対策**: ルートに `in-out property <length> preview-scroll-y: 0px;` を定義し、`ListView` 側で `content-y <=> root.preview-scroll-y;` と双方向バインドすることで、どのビューモードでも安全にアウトラインジャンプできる。

---

## 壁 7: 外部エディタ競合・ログローテーション検知と固定行高仮想化のトレードオフ

- **クロス OS ファイル監視（`crates/app-core/src/file_watch.rs`）**:
  - `inotify` / `ReadDirectoryChangesW` はネットワークドライブやエディタの「一時ファイル作成→原子的リネーム（atomic rename）」でイベント欠落やプラットフォーム差異が出やすい。
  - `std::fs::metadata`（サイズ＋更新時刻）ベースの `FileChangeDetector` を `app-core` に共通化し、`log-workbench` では追記（`Appended`）とローテーション（`ModifiedOrRotated`）を判別、`md-studio` では外部編集時に非破壊の競合解決バナー（`ディスクから再読込` / `ローカル維持して上書き`）を提示する設計とした。
- **固定行高 `ListView` と長文 JSON ペイロード**:
  - 10 万行以上のログを O(1) で仮想化するには `height: 24px` の固定行高が不可欠だが、横長 JSON やスタックトレースは `overflow: elide` で省略される。
  - Master-Detail 構成の **Line Inspector パネル**（折り返し表示＋構造化 JSON キー値テーブル＋ワンクリックコピー）を併設することで、60 FPS の仮想スクロールと長文可読性を両立した。
- **メモリ制御の教訓（実測から発見）**:
  - `log-workbench` の `VmRSS` が `194.3 MiB`（`md-studio` `112.5 MiB` 比 `+81.8 MiB`）となった主因は、102,000 行すべてに対して `raw` 文字列と事前パース済み `json_fields: Vec<(String, String)>` をメモリ常駐させている点にある。50 万行以上を扱う本格運用では、JSON フィールド展開を選択行インスペクタ表示時の**遅延パース**に切り替えることで常駐メモリを大幅に削減できる。

---

## 実機確認項目（Kubuntu 26.04 完了 / Windows 11 持ち越し）

- [x] Kubuntu 26.04 LTS（KDE Wayland）で 3 アプリすべての `release-thin` ビルド・オフスクリーン PNG 視覚検証・ライブ Wayland 60 フレーム計測・`VmRSS` 計測を完了
- [x] 全 3 アプリの単体テスト + `i-slint-backend-testing` UI 自動操作テスト（合計 19 本追加）＋ `AboutSlint` 帰属表示＋日本語/英語ランタイム切替を検証
- [x] GitHub Actions クロス OS CI（Ubuntu 22.04 + Windows MSVC）での全テスト・Clippy・`--bench` 合格（`rusqlite 0.43 bundled` 含む）
- [ ] Windows 11 実機での MS-IME 変換確定／キャンセル実操作テスト（`md-studio` `TextEdit`・`data-studio` インラインセル編集・`log-workbench` 正規表現検索欄）
- [ ] Windows 11 実機での `rfd` Win32 ファイル／フォルダダイアログと HiDPI 125%/150% 描画確認

## 参考情報

- `crates/ui-kit/src/dynamic_table.rs` / `crates/ui-kit/ui/data/dynamic_data_grid.slint`
- `crates/app-core/src/file_watch.rs`
- `apps/log-workbench/` / `apps/md-studio/` / `apps/data-studio/`
- [Phase 7 実用アプリ 3 本ベンチマーク・実機計測レポート](../04-performance/practical-apps-benchmarks.md)
