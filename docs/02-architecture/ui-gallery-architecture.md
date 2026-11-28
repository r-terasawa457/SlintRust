---
title: "UI Gallery アーキテクチャ設計（将来の実践アプリ高度化を見据えた構成）"
status: verified
last_updated: "2026-11-28"
slint_version: "1.19.1"
platforms: ["linux-kubuntu-26", "windows-11"]
tags: ["architecture", "slint", "rust", "ui-gallery", "models"]
---

# UI Gallery アーキテクチャ設計

Phase 2 で構築した `apps/ui-gallery` は、単なる表層 UI の一覧にとどまらず、**Phase 3 以降で実践的なデスクトップアプリ開発パターン（非同期 I/O、状態管理、コンポーネント再利用、性能計測）へ高度化できる土台**として設計している。

本記事の内容は Kubuntu 26.04.1 LTS（`rustc 1.100.1`, `slint 1.19.1`）にて `cargo test`・`cargo clippy --all-targets -- -D warnings`・`cargo build --release`・Wayland 起動まで実機検証済みである。

---

## 1. Cargo Workspace 構成

リポジトリルートに Cargo Workspace（`Cargo.toml`）を配置し、複数アプリや共通クレート・検証実験を追加しやすい構成としている。

```text
SlintRust/
├── Cargo.toml                 # Workspace 定義（resolver = "2", 共通依存管理）
├── Cargo.lock                 # 再現ビルドのため Git 管理
└── apps/
    └── ui-gallery/
        ├── Cargo.toml         # optional features: wgpu, skia（Phase 3 比較用フック）
        ├── build.rs           # slint_build::compile("ui/main.slint")
        ├── src/
        │   ├── main.rs        # アプリ起動・環境情報・コールバック配線
        │   └── models.rs      # 純 Rust モデル構築・フィルタ・ソート・非同期ワーカー・単体テスト
        └── ui/
            ├── main.slint             # WinUI Gallery 風シェル（MenuBar + 5 カテゴリ左ナビ + 10 ページ + SampleDialog + GalleryTrayIcon）
            ├── theme.slint            # 共通デザイントークン（Palette 連携）
            ├── components/
            │   ├── section_card.slint # 統一カードコンポーネント（@children + api-tag バッジ）
            │   └── data_table.slint   # ListView ベースの再利用可能 DataTable（ソート・右端整合）
            └── pages/                 # ドキュメント構成ベースの 5 カテゴリ・全 10 ページ
                ├── home.slint           # Overview: Home
                ├── theme_metrics.slint  # Overview: Palette & StyleMetrics
                ├── basic_inputs.slint   # Inputs & Pickers: Button / CheckBox / Switch / RadioGroup / ComboBox / Slider / SpinBox
                ├── pickers.slint        # Inputs & Pickers: DatePickerPopup / TimePickerPopup
                ├── text_ime.slint       # Inputs & Pickers: LineEdit / TextEdit / StyledText (Markdown)
                ├── layouts.slint        # Layout & Collections: FlexboxLayout / GridBox / GroupBox / TabWidget
                ├── collections.slint    # Layout & Collections: ListView / StandardListView / DataTable (+ 比較用 StandardTableView)
                ├── dialogs_menus.slint  # Overlays & Graphics: Dialog / StandardButton / PopupWindow / Tooltip / ContextMenuArea / MenuBar
                ├── status_overlay.slint # Overlays & Graphics: ProgressIndicator / Spinner / animate / backdrop-blur / Path
                └── desktop_about.slint  # Desktop & License: SystemTrayIcon / AboutSlint
```

---

## 2. UI 層の設計パターン（`.slint`）

### 2.1 `Theme` グローバルと `Palette.color-scheme` 連動
- `ui/theme.slint` で余白・角丸・フォントサイズと、`Palette.alternate-background` / `Palette.border` / `Palette.foreground` / `Palette.accent-background` 等の意味トークンを定義する。
- ハードコード色を避け `Palette` 由来に揃えることで、ヘッダの `Light` / `Dark` / `System` 切替（`Palette.color-scheme = ColorScheme.light | dark | unknown`）に全ページが即座に追従する。

### 2.2 `@children` による共通レイアウト部品
- `ui/components/section_card.slint` に `SectionCard` を切り出し、タイトル・サブタイトル・枠線・余白を統一。各ページの記述を簡潔に保ち、UI の一貫性を担保している。

### 2.3 データ構造の共有（`export struct`）
- `ui/pages/collections.slint` で `export struct GalleryListItem` を定義し、`ui/main.slint` から `export { GalleryListItem }` で再エクスポートする。
- これにより `slint::include_modules!()` で Rust 側に同名の構造体が自動生成され、型安全にデータをやり取りできる。

---

## 3. Rust 層の設計パターン（`src/main.rs` & `src/models.rs`）

### 3.1 モデル分離と `FilterModel` / `SortModel`
- **仮想化 `ListView` + 検索フィルタ**:
  - 元データは `Rc<VecModel<GalleryListItem>>` で保持し、検索クエリ変更時に `FilterModel::new(source, move |item| ...)` を再適用して `ModelRc` として UI へ渡す。
  - `100` / `1,000` / `10,000` 件切替や末尾追加を行っても、`ListView` はビューポート内の要素のみインスタンス化する。
- **`StandardTableView` + `SortModel`**:
  - `StandardTableView.rows` は Rust 側で `ModelRc<ModelRc<StandardListViewItem>>` に対応する。
  - **実機確認した API 仕様（Slint 1.19.1）**: `SortModel::new(source, |lhs, rhs| ...)` の比較クロージャは **`std::cmp::Ordering`** を返す（`bool` ではない）。数値カラム（サイズ KB）は `i64` パースによる数値比較、その他は小文字化辞書順比較を行い、降順時は `ord.reverse()` を返す実装とした。

### 3.2 非同期・別スレッドからの安全な UI 更新
- Slint の `AppWindow` と `ModelRc` は `!Send` でメイン UI スレッド所有のため、バックグラウンド処理（`models::spawn_progress_worker`）へは `ui.as_weak()`（`slint::Weak<AppWindow>`）と `Arc<AtomicBool>`（キャンセルフラグ）のみを渡す。
- ワーカースレッド内から `ui_weak.upgrade_in_event_loop(move |ui| { ... })` を呼ぶことで、メインスレッドのイベントループ上で安全に進捗バーとステータステキストを更新する。

### 3.3 ユニットテスト・ヘッドレス操作検証戦略
- UI 起動を伴わない純粋ロジック（アイテム生成、大文字小文字無視のフィルタ判定、UTF-8 日本語文字数・行数集計、テーブル数値カラムソート、`StyledText::from_markdown` パース正常/異常系、`StandardListView` データ生成・デモ/トレイ画像生成）を `src/models.rs` に分離し、`cargo test` でヘッドレス環境でも高速に回帰テストできるようにしている（現時点で 7 テストすべてパス）。
- さらに `src/snapshot.rs` では `MinimalSoftwareWindow` 上で全 12 枚の PNG 出力に加え、`WindowEvent` 注入によるキーボードショートカット（`Ctrl+2`）とポインタドラッグ（スプリットペイン幅変化）の自動検証も実施している。

### 3.4 デスクトップ統合コンポーネントの実装パターン（Slint 1.19.1）
- **`MenuBar` / `ContextMenuArea` / `Tooltip`**: `MenuBar` は `Window` 直下のみ配置可能（子は `Menu` のみ）。`ContextMenuArea` は右クリックと `show(Point)` の双方に対応。`Tooltip` は任意の視覚要素の子に配置し `@markdown(...)` を描画できる。
- **`Dialog` + `StandardButton` / `SystemTrayIcon`**: それぞれ独立したトップレベル `export component`（`SampleDialog`, `GalleryTrayIcon`）として定義し、Rust 側から `RefCell<Option<...>>` でライフサイクルを管理する。`SystemTrayIcon` はヘッドレス `--snapshot` 実行と干渉しないよう UI 操作時に遅延生成している。

---

## 4. 今後の高度化に向けた拡張ポイント（Phase 3+）

> **Phase 3-2 実装・検証済み**: 以下の実践パターン（2 層 Workspace 分離、`AppState` / `AppCommand` / `AppEvent`、`tokio` 即時キャンセル、`rfd` 非同期ファイルダイアログ、TOML 原子的設定永続化、マルチウィンドウ管理）は、Phase 2 とは独立した新規リファレンスアプリ（`crates/app-core` + `apps/desktop-patterns`）として実装・検証済みである。詳細は [実践デスクトップアプリ設計パターン](desktop-app-architecture-patterns.md) および [ネイティブファイルダイアログと OS 標準設定パス](../05-platform/native-file-dialog-and-config-paths.md) を参照。

- **状態管理の高度化**: `crates/app-core` へのドメインロジック・`AppState` / コマンド分離を実施済み。
- **非同期ランタイム統合**: `tokio` ランタイム連携・`watch` チャネル即時キャンセルを実装済み。
- **実践デスクトップ機能**: `rfd` 非同期ファイルダイアログ、マルチウィンドウ、TOML 原子的設定永続化を実装済み。今後は HTTP / ローカル DB 連携等の業務バックエンド統合へ発展させる。
