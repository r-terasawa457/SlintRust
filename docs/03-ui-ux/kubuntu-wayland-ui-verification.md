---
title: "Kubuntu 26.04 LTS（KDE Wayland）UI/UX 実機検証と視覚テスト手法"
status: verified
last_updated: "2026-11-28"
slint_version: "1.19.1"
platforms: ["linux-kubuntu-26"]
tags: ["ui-ux", "ime", "wayland", "tableview", "visual-testing"]
---

# Kubuntu 26.04 LTS（KDE Wayland）UI/UX 実機検証と視覚テスト手法

Phase 2 の `apps/ui-gallery` を **Kubuntu 26.04.1 LTS（KDE Plasma / Wayland）** 実機で操作確認した結果、および Slint 公式ソフトウェアレンダラを用いたオフスクリーン PNG 視覚検証で得られた UI/UX 知見を記録する。

---

## 1. 日本語 IME・インライン入力（実機確認済）

- **確認環境**: Kubuntu 26.04.1 LTS / KDE Plasma / Wayland / `slint 1.19.1`（`winit` バックエンド）
- **確認結果**:
  - `LineEdit`（単一行）および `TextEdit`（複数行）において、**日本語 IME による漢字変換およびインライン入力（プリエディット表示）が問題なく動作する**ことを実機で確認済み。
  - 日本語フォント描画も `fontique`（`libfontconfig` 連携）によりシステムの日本語フォントが自動選択され、11px〜24px の各サイズで文字化け（豆腐）なく鮮明に表示されることを確認した。

---

## 2. `StandardTableView`（Fluent スタイル）の幅・スクロールバー挙動の解析

`Collections & Perf` ページの `StandardTableView` にて、**ボディ行と縦スクロールバーがヘッダーの右端より数 px はみ出して見える**現象を実機およびオフスクリーン PNG の双方で確認し、Slint `1.19.1` のウィジェット実装コードを一次情報として精査した。

### 原因の分解
1. **アプリ側で改善できる点（列幅比率の明示）**:
   - `TableColumn` の `horizontal-stretch` を省略すると既定値 `0` になる。各列へ明示的に比率（例: `2`, `1`, `0.8`, `1.5`）を指定することで、狭い列や長い列のバランスを最適化できる。
2. **Slint `1.19.1` Fluent スタイル実装側の構造（`padding-right: 6px` vs スクロールバー `14px`）**:
   - `i-slint-compiler-1.19.1/widgets/fluent/tableview.slint`（L227–231）では、ヘッダーの `header-layout := HorizontalLayout` に `padding-right: 6px;` が固定指定されており、外枠 `Rectangle`（L222）には背景色がない（各 `TableViewColumn` が背景色と下線を描画）。
   - 一方、ボディ側の `scroll-view := ListView`（`widgets/fluent/scrollview.slint` L189–193）は `StandardTableView` 全体の幅いっぱいに広がり、`vertical-bar`（幅 `14px`）を最右端（`x: flickable.width - 14px`）へ配置する。また `TableViewRow` には `padding-right: 6px` がない。
   - このため、全列に `horizontal-stretch` を指定しても、**ヘッダー背景・下線の右端はボディ行および縦スクロールバーより 6px 手前で止まる**のが Slint `1.19.1` の Fluent `StandardTableView` の標準仕様である。

### 実践アプリ開発に向けた解決策（実装・視覚検証済）
- `StandardTableView` の `horizontal-stretch` 調整だけでは、上記の `padding-right: 6px` 由来の右端ズレは解消しないことを修正前後スナップショットで実証した。
- そこで、`ListView` をベースに再利用可能な **`DataTable` コンポーネント**（`apps/ui-gallery/ui/components/data_table.slint`）を独自実装して置き換えた:
  - 外枠 `Rectangle`（`1px` ボーダー・角丸・`clip: true`）でヘッダーとボディを一体管理
  - ヘッダー背景および `1px` 下線を **100% 幅**で描画しつつ、ヘッダー・行双方の内部 `HorizontalLayout` に共通の `padding-right: 16px` を設けてスクロールバー領域を確保
  - Rust 側の `SortModel` コールバック（`sort-ascending` / `sort-descending`）と完全互換を維持しつつ、アクティブ列に `▲`/`▼` ソートインジケータを表示
- Light / Dark 双方のオフスクリーン PNG にて、ヘッダー右端・1px 下線・ボディ行・縦スクロールバーが外枠の内側でピクセル単位に揃っていることを視覚確認済み。

---

## 3. オフスクリーン PNG スナップショットによる UI 視覚検証ワークフロー

Slint の `MinimalSoftwareWindow`（`slint::platform::software_renderer`）を利用すると、Wayland / X11 コンポジタへ接続せずに**ヘッドレス環境で任意のページ・解像度・Light/Dark テーマの実際の描画結果を PNG 出力**できる。

### 実行コマンド（`apps/ui-gallery`）
```bash
cargo run -p ui-gallery -- --snapshot _agents/working/snapshots
```

- 出力先（`_agents/working/snapshots/`）は `.gitignore` 対象のため、リポジトリを汚さずに何度でも撮影・比較できる。
- 全 10 ページ（Light）および Dark サンプル 2 枚（`Theme & StyleMetrics` / `Lists & Data Tables`）の計 12 枚を `1120x760` で一括書き出しし、レイアウト崩れ・ボタン高さの意図しない伸縮・文字切れ・テーマコントラストを視覚的に検証できる。
- 実際、この視覚検証によって上部バーの `Light` / `Dark` / `System` ボタンが `54px` いっぱいに縦伸びしていた点を発見し、`VerticalLayout { alignment: center; ... }` で修正・再確認できた。

### Slint 1.19.1 標準コンポーネント全網羅で判明した実装上の注意点
- **`StyledText`（Markdown パース）**: `StyledText::from_markdown` および `@markdown(...)` はインライン装飾（`**太字**` / `*斜体*` / `<u>下線</u>` / `` `コード` `` / `[リンク](url)`）に対応しているが、**`# 見出し` 記法はエラーになる**（`Markdown headings are not supported`）。実行時入力を扱う場合は `Result` のエラー表示ハンドリングが必須。
- **`RadioGroup`**: `current-index` ではなく `title` / `orientation` / `current-value` / `selected(string)` を持ち、初期選択は子要素の `RadioButton { checked: true; }` で指定する。また `RadioGroup` 内に `if` 条件は記述不可。
- **`StyleMetrics`**: `text-cursor-width` / `dark-color-scheme` は Slint 1.19 で非推奨警告が出るため、`Palette` 側のプロパティ（`Palette.color-scheme` 等）を参照するのが推奨。
- **`backdrop-blur`（v1.19）**: GPU レンダラ（`FemtoVG` / `Skia`）でぼかし効果が有効になる。`Software` レンダラ（および `--snapshot` オフスクリーン描画）ではクラッシュせず半透明オーバーレイとして描画されるため、ぼかし品質の確認は `winit-femtovg` 等の実機起動で行う必要がある。

### この手法の適用範囲と限界（`WindowEvent` 注入含む）
- **検証できること**:
  - 視覚検証: レイアウト、余白、折り返し、文字切れ、フォント描画（Software レンダラ経由）、Light/Dark 配色、スクロールバー配置、コンポーネント状態。
  - `WindowEvent` 注入によるヘッドレス操作検証（`snapshot.rs` に実装済み）: `KeyPressed` による `Ctrl+0..9` ショートカット遷移、および `PointerPressed` → `PointerMoved` → `PointerReleased` によるスプリットペインのドラッグ幅変化（`220px → 300px`）の自動検証。
- **実機確認が必須なこと**: OpenGL / WGPU / Skia の GPU 固有描画差、実フレームレート・スクロール体感、Wayland 上での `mouse-cursor: ew-resize` カーソル形状変化と実ドラッグ感触、OS ネイティブ IME 変換候補ウィンドウの位置、HiDPI 実モニタでの視認性。

### Phase 2 で追加した実用デスクトップ UI パターン
- **キーボード操作・フォーム制約**: ウィンドウ全体の `FocusScope`（`Ctrl+0`〜`Ctrl+9` ページ遷移）、単体 `FocusScope` キーイベント確認、`LineEdit` の `InputType`（`password` / `number` / `decimal`）・`read-only`・編集コマンド（`select-all` / `copy` / `paste` / `undo` / `redo`）。
- **ドラッグ＆リサイズ**: `TouchArea` + `mouse-cursor: ew-resize` + `clamp(...)` によるスプリットペイン。
- **`Image` / `Timer`**: `ImageFit`（`contain` / `cover` / `fill`）、テーマアクセント色連動の `colorize`、UI スレッド完結の宣言的 `Timer`。
- **AccessKit アクセシビリティ**: 独自部品の `NavItem`（`accessible-role: tab`）および `DataTable`（`accessible-role: table` / ヘッダー・行の `button` + `accessible-label` + `accessible-action-default`）へ明示付与。

---

## 4. 今後の確認項目（Windows 11 / Phase 3-3 進捗）

> Linux（Kubuntu 26.04 LTS / KDE Wayland）での HiDPI 分数スケーリング・OS ダークモード自動追従・AccessKit/AT-SPI2 実機検証の詳細結果は [HiDPI 分数スケーリング・OS ダークモード自動追従・AccessKit/AT-SPI2 実機検証](hidpi-theme-accessibility-verification.md) を参照。

- [x] Kubuntu 26 LTS での HiDPI・分数スケーリング（115% 実モニタ & 125% / 150% / 200%）実機プローブ＆視覚確認（Phase 3-3 完了）
- [x] OS ダークモード・KDE アクセント色連動（XDG Desktop Portal `org.freedesktop.appearance` / `ColorScheme.unknown`）実機プローブ＆KDE 外観 Light ↔ Dark ライブ切替確認（Phase 3-3 完了）
- [x] AccessKit → AT-SPI2 アクセシビリティツリー実機検査（`ui-gallery` 63 ノード / `desktop-patterns` 32 ノード）＆Linux Orca 実音声読み上げ確認（Phase 3-3 完了）
- [ ] Windows 11 実機での MS-IME 変換・インライン入力・フォント描画・HiDPI・ダークモード・ナレーター確認
- [x] カスタム DataTable コンポーネント設計・検証（`apps/ui-gallery/ui/components/data_table.slint` 実装・視覚確認済）
