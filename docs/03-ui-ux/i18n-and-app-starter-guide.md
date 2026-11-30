---
title: "多言語対応（Slint 1.19 @tr バンドル翻訳）＆ 実用デスクトップアプリ開発スタートガイド"
status: verified
last_updated: "2026-11-30"
slint_version: "1.19.1"
platforms: ["windows-11", "linux-kubuntu-26"]
tags: ["i18n", "starter-template", "architecture", "licensing", "production-ready"]
---

# 多言語対応（Slint 1.19 `@tr` バンドル翻訳）＆ 実用アプリ開発スタートガイド

本ドキュメントでは、Slint 1.19.1 の **外部ライブラリ不要・ランタイム即時切替可能な多言語対応（Bundled Translations）** の実装パターンと、本リポジトリの基盤（`crates/app-core` + `crates/ui-kit` + `crates/desktop-integration` + `apps/app-starter`）を使って **新しい実用デスクトップアプリを立ち上げる手順** をまとめる。

---

## 1. Slint 1.19 の多言語対応（`@tr` + `with_bundled_translations`）

### 1.1 なぜ `with_bundled_translations` を選ぶのか

従来の `gettext`（`.mo` ファイルを OS 側や配布物隣に配置）は、Windows での配布構成が煩雑になりやすい。Slint 1.19.1 の `slint-build` は標準で `bundle-translations` を内蔵しており、**`.po` ファイルをコンパイル時にバイナリへ直接埋め込み、追加のランタイム DLL や外部 `.mo` ファイルなしで Linux / Windows 共通に動的言語切替が可能** である。

### 1.2 ディレクトリ構成と重要ルール（一次コード確認済み）

```text
apps/app-starter/
├── build.rs
└── translations/
    ├── en/LC_MESSAGES/app-starter.po
    └── ja/LC_MESSAGES/app-starter.po
```

`slint-build-1.19.1/lib.rs` で確認した 3 つの重要ポイント：

1. **ドメイン名は `CARGO_PKG_NAME` と完全一致させる**:
   - `Cargo.toml` の `name = "app-starter"` に対して `.po` ファイル名は **`app-starter.po`**（ハイフンをアンダースコアにしない）。
2. **`DefaultTranslationContext::None` の指定**:
   - 既定では各コンポーネント名が `msgctxt` として要求される。`with_default_translation_context(DefaultTranslationContext::None)` を指定すると、`.po` 側は素直に `msgid` / `msgstr` のみで全コンポーネント共通にマッチする。
3. **`slint::select_bundled_translation(...)` は必ず `Window::new()` の後に呼ぶ**:
   - 最初のコンポーネント生成前に呼ぶと `SelectBundledTranslationError::NoLanguageBundled` になる。

```rust
// build.rs
let config = slint_build::CompilerConfiguration::new()
    .with_edition((1, 19))
    .with_library_paths(library_paths)
    .with_bundled_translations(manifest_dir.join("translations"))
    .with_default_translation_context(slint_build::DefaultTranslationContext::None);
```

```rust
// 実行時（アプリ再起動なしで全 @tr("...") バインディングが即時再評価される）
let ui = StarterWindow::new()?;
slint::select_bundled_translation("ja")?; // または "en"
```

### 1.3 自動テストでの検証結果

`apps/app-starter/src/ui_tests.rs` の `starter_01_i18n_runtime_language_switch_updates_tr_labels` にて、ヘッドレス CI 上で以下を自動検証済み：
- 初期起動（`ja`）→ `SlintRust 実用アプリスターター`
- `invoke_switch_language("en")` → `SlintRust App Starter` へ即時切替
- `invoke_switch_language("ja")` → `SlintRust 実用アプリスターター` へ復帰

---

## 2. 実用アプリ開発の全体アーキテクチャ（4 層分離）

本リポジトリの基盤は、テスト容易性とバイナリ軽量性を両立するため以下の 4 層に分離されている。

```mermaid
flowchart LR
    APP["apps/&lt;your-app&gt;<br/>(Slint UI + Controller + i18n + Tray)"]
    UIKIT["crates/ui-kit<br/>(30+ .slint UI + 純 Rust モデル + RealtimePlot)"]
    CORE["crates/app-core<br/>(AppState + TOML 永続化 + Tokio 非同期タスク)"]
    OS["crates/desktop-integration<br/>(SingleInstance IPC + Clipboard + OS 通知 + 診断ログ)"]

    APP --> UIKIT
    APP --> CORE
    APP --> OS
```

- **`crates/app-core`**: Slint 非依存。設定 TOML 原子的保存（`language` / `theme` / `window_size` / `minimize_to_tray`）・Tokio キャンセル可能ジョブ。
- **`crates/ui-kit`**: 外部依存ゼロ。30+ コンポーネント・10k DataGrid/TreeView・100k LogViewer・DnD（プレビュー付き）・`RealtimePlotEngine`。
- **`crates/desktop-integration`**: Slint 非依存。シングルインスタンス IPC・`arboard` クリップボード（モック対応）・`notify-rust` OS 通知（Toast フォールバック対応）・32×32 トレイアイコン生成・クラッシュ診断ログ。
- **`apps/app-starter`**: 上記 3 クレートをすべて統合した実用リファレンス＆複製用テンプレート。

---

## 3. 新規実用アプリを立ち上げる手順（`apps/app-starter` からの複製）

1. **テンプレート複製 & Workspace 登録**:
   - `apps/app-starter/` を `apps/<your-app>/` へ複製し、`Cargo.toml` の `name` とルート `Cargo.toml` の `members` を更新する。
2. **アプリ識別子・翻訳ドメイン・リソース更新**:
   - `APP_ID`（例: `dev.example.your-app`）を `main.rs`（`slint::set_xdg_app_id` & `SingleInstanceGuard::acquire`）と Linux `.desktop` へ統一設定。
   - `translations/{ja,en}/LC_MESSAGES/<your-app>.po` へリネームし、UI 文言を `@tr(...)` で記述。
   - `build.rs` の Windows `winresource`（`ProductName`, `OriginalFilename`, `.ico`）を更新。
3. **DI ベースのコントローラ構成を維持**:
   - `StarterServices` パターンで `ClipboardBackend`・`NotifierBackend`・設定パスを外部注入できるように保ち、`i-slint-backend-testing` でヘッドレス UI テストを書き続ける。
4. **ライセンス帰属表示チェック（必須）**:
   - Slint Royalty-Free License で配布する場合は、Settings / About 画面に `AboutSlint {}` ウィジェットと帰属表示を残すこと。
5. **リリースビルド ＆ 配布**:
   - Linux: `cargo build --profile release-thin -p <your-app>`（配布用 `.deb` / `AppDir` は Ubuntu 22.04 CI で `GLIBC_2.34/2.35` 下限を維持）。
   - Windows: `cargo build --profile release-thin -p <your-app> --features windows-gui-subsystem`（コンソール非表示＋`.ico`/`VERSIONINFO` 埋込み）。
   - WGPU カスタム描画が不要なアプリでは `wgpu-embed` をオフのままにすることでバイナリ約 `6 MiB`・メモリ約 `20 MiB` を節約できる。

---

## 4. 実機確認項目（Kubuntu 26.04 完了 / Windows 11 持ち越し）

- [x] `apps/app-starter` の `@tr` + `with_bundled_translations` による `ja` ↔ `en` 即時切替（自動 UI テスト＆実機確認）
- [x] `apps/app-starter` の全機能統合ビルド・テスト・clippy・`release-thin` 実機プローブ
- [ ] Windows 11 実機での `app-starter` 起動・日本語フォント描画・`ja`↔`en` 切替・`AboutSlint` 表示・NSIS/MSI パッケージング確認

## 参考情報

- Slint 1.19.1 `slint-build` (`with_bundled_translations`, `DefaultTranslationContext`)
- `apps/app-starter/build.rs`, `apps/app-starter/ui/main.slint`, `apps/app-starter/src/ui_tests.rs`
