---
title: "一次情報リンク集"
status: researched
last_updated: "2026-12-09"
slint_version: "1.19.1"
platforms: ["windows-11", "linux-kubuntu-26"]
tags: ["references", "sources"]
---

# 一次情報リンク集

本ナレッジベースで参照した公式ドキュメント・リポジトリ・リリースノート・技術資料の一覧です。

## Slint 公式

| タイトル | URL | 種別 | 最終確認日 | メモ |
| :--- | :--- | :--- | :--- | :--- |
| Slint 公式サイト | https://slint.dev/ | 公式 | 2026-11-28 | 全体概要・導入入口 |
| Slint 公式ドキュメント | https://docs.slint.dev/ | 公式ドキュメント | 2026-11-28 | バックエンド・レンダラ・スタイル・`std-widgets.slint`・Rust API |
| Slint GitHub リポジトリ | https://github.com/slint-ui/slint | 公式リポジトリ | 2026-11-28 | ソースコード・ライセンス原文・Issue/PR 確認用 |
| Slint Releases | https://github.com/slint-ui/slint/releases | 公式リリース | 2026-11-28 | v1.19.0（2026-11-16 公開）含む変更履歴 |
| Slint 公式ブログ | https://slint.dev/blog | 公式ブログ | 2026-11-28 | v1.15〜v1.19 の新機能・アーキテクチャ解説 |
| Slint Pricing / Licensing | https://slint.dev/pricing | 公式ライセンス | 2026-11-28 | トリプルライセンス（GPLv3 / Royalty-Free / Commercial）詳細 |

## Rust・アクセシビリティ・デスクトップ基盤公式

| タイトル | URL | 種別 | 最終確認日 | メモ |
| :--- | :--- | :--- | :--- | :--- |
| Rust 公式サイト | https://www.rust-lang.org/ | 公式 | 2026-11-28 | ツールチェーン・ドキュメント入口 |
| AccessKit 公式サイト | https://accesskit.dev/ | 公式 | 2026-11-28 | クロスプラットフォーム・アクセシビリティ基盤（Slint / egui 等が採用） |
| Tokio 公式サイト | https://tokio.rs/ | 公式 | 2026-11-29 | Rust 非同期ランタイム（`rt-multi-thread`, `sync::watch`, `tokio::fs` 等） |
| rfd (Rusty File Dialogs) | https://docs.rs/rfd/ | 公式ドキュメント | 2026-11-29 | クロスプラットフォーム・ネイティブファイルダイアログ（Linux `xdg-portal` / Win32） |
| directories クレート | https://docs.rs/directories/ | 公式ドキュメント | 2026-11-29 | `ProjectDirs` による XDG / Windows Known Folders 標準パス解決 |
| Serde / toml | https://serde.rs/ | 公式 | 2026-11-29 | Rust 設定ファイルシリアライズ・デシリアライズ標準 |
| XDG Desktop Portal 仕様 | https://flatpak.github.io/xdg-desktop-portal/ | 公式仕様 | 2026-11-29 | Linux Wayland / KDE / GNOME のネイティブダイアログ・Settings（`color-scheme` / `accent-color`）連携 D-Bus 仕様 |
| Wayland `wp_fractional_scale_v1` | https://wayland.app/protocols/fractional-scale-v1 | 公式仕様 | 2026-11-29 | Wayland コンポジタの分数スケーリング（115%/125%/150% 等）プロトコル仕様 |
| AT-SPI2 (freedesktop.org) | https://www.freedesktop.org/wiki/Accessibility/AT-SPI2/ | 公式仕様 | 2026-11-29 | Linux D-Bus アクセシビリティ基盤（`accesskit_unix` / Orca 連携） |

## 比較対象（他デスクトップ GUI フレームワーク等）

| タイトル | URL | 種別 | 最終確認日 | メモ |
| :--- | :--- | :--- | :--- | :--- |
| Electron 公式サイト | https://www.electronjs.org/ | 公式 | 2026-11-28 | Chromium + Node.js ベースのデスクトップアプリ基盤 |
| Tauri v2 公式ドキュメント | https://v2.tauri.app/ | 公式ドキュメント | 2026-11-28 | Rust + OS 標準 WebView 基盤（Linux WebKitGTK 注意事項含む） |
| Qt 公式サイト | https://www.qt.io/ | 公式 | 2026-11-28 | C++ / QML クロスプラットフォーム GUI・ライセンス体系 |
| Qt 公式ドキュメント | https://doc.qt.io/ | 公式ドキュメント | 2026-11-28 | Qt 6 / Qt Quick / Wayland 統合リファレンス |
| Flutter Desktop 公式ドキュメント | https://docs.flutter.dev/platform-integration/desktop | 公式ドキュメント | 2026-11-28 | Dart + Skia/Impeller の Windows / Linux デスクトップ対応 |
| Avalonia UI 公式サイト | https://avaloniaui.net/ | 公式 | 2026-11-28 | .NET / XAML / SkiaSharp・MIT ライセンス |
| iced 公式サイト | https://iced.rs/ | 公式 | 2026-11-28 | Elm アーキテクチャ採用の純 Rust GUI（COSMIC デスクトップ基盤） |
| egui GitHub リポジトリ | https://github.com/emilk/egui | 公式リポジトリ | 2026-11-28 | Rust 製 Immediate-mode GUI ライブラリ |
| GPUI 公式サイト | https://www.gpui.rs/ | 公式 | 2026-11-28 | Zed エディタ発の GPU ネイティブ Rust GUI フレームワーク |
| Dioxus 公式サイト | https://dioxuslabs.com/ | 公式 | 2026-11-28 | React 風 `rsx!` 採用の Rust クロスプラットフォーム UI |
| WinUI 3 公式ドキュメント | https://learn.microsoft.com/en-us/windows/apps/winui/winui3/ | 公式ドキュメント | 2026-11-30 | Windows 11 ネイティブ Fluent UI の基準リファレンス |
| WinUI 3 Controls / Windows Community Toolkit | https://learn.microsoft.com/en-us/windows/apps/design/controls/ | 公式ドキュメント | 2026-11-30 | `NavigationView`・`TreeView`・`TabView`・`TeachingTip` 等および WCT v8 以降の `DataGrid` 移行案内 |
| GTK 公式サイト | https://www.gtk.org/ | 公式 | 2026-11-28 | Linux ネイティブ GUI ツールキット（GTK4） |
| GTK4 / Libadwaita API ドキュメント | https://docs.gtk.org/ | 公式ドキュメント | 2026-11-30 | `GtkColumnView`・`AdwNavigationSplitView`・`AdwToastOverlay`・`AdwTabView` 等 |
| KDE Kirigami 6 / KDE Develop | https://develop.kde.org/ | 公式ドキュメント | 2026-11-30 | Kubuntu 26 LTS / KDE Plasma 6 向けコンポーネント（`PageRow`, `OverlayDrawer`, `InlineMessage`, `FormLayout`）および HIG |

## 比較対象（Web 標準・モダン Web UI エコシステム）

| タイトル | URL | 種別 | 最終確認日 | メモ |
| :--- | :--- | :--- | :--- | :--- |
| MDN Web Docs（HTML/CSS UI 標準） | https://developer.mozilla.org/ | 公式仕様・解説 | 2026-11-30 | `<dialog>`・Popover API・CSS Anchor Positioning・`<details>`・`<datalist>`・Container Queries |
| Material UI (MUI / MUI X) | https://mui.com/ | 公式ドキュメント | 2026-11-30 | Core（`Autocomplete`, `Drawer`, `Snackbar`, `Stepper`）および MUI X（`DataGrid`, `TreeView`, `DateRangePicker`） |
| Fluent UI React v9 | https://react.fluentui.dev/ | 公式ドキュメント | 2026-11-30 | Microsoft Fluent 2 Web 実装（`DataGrid`, `Tree`, `Combobox`, `Toast`, `MessageBar`, `TagPicker`） |
| Ant Design Components | https://ant.design/components/overview/ | 公式ドキュメント | 2026-11-30 | 業務・管理画面系高密度 UI（`Table`, `Tree`, `TreeSelect`, `Transfer`, `Cascader`, `Segmented`, `Tour`） |
| Radix UI / shadcn/ui | https://ui.shadcn.com/ | 公式ドキュメント | 2026-11-30 | Headless プリミティブ + コピー所有型 UI（`Command`, `Sheet`, `HoverCard`, `Resizable`, `Sonner`） |
| TanStack Table | https://tanstack.com/table/ | 公式ドキュメント | 2026-11-30 | Web 実務デファクトのヘッドレス DataGrid エンジン |

## パッケージング・配布・デスクトップ統合（Phase 5）

| タイトル | URL | 種別 | 最終確認日 | メモ |
| :--- | :--- | :--- | :--- | :--- |
| CrabNebula `cargo-packager` | https://docs.crabnebula.dev/packager/ | 公式ドキュメント | 2026-11-30 | Rust デスクトップアプリの `.deb` / AppImage / NSIS / WiX MSI / `.dmg` 一括生成 |
| `cargo-deb` (crates.io) | https://crates.io/crates/cargo-deb | 公式パッケージ | 2026-11-30 | Cargo メタデータからの Debian/Ubuntu `.deb` パッケージ生成 |
| `cargo-wix` (crates.io) | https://crates.io/crates/cargo-wix | 公式パッケージ | 2026-11-30 | WiX Toolset を用いた Windows `.msi` インストーラー生成 |
| `winresource` (crates.io) | https://crates.io/crates/winresource | 公式パッケージ | 2026-11-30 | Rust Windows `.exe` への `.ico` アイコン・バージョンリソース（`VERSIONINFO`）埋込み |
| Freedesktop Desktop Entry Spec | https://specifications.freedesktop.org/desktop-entry-spec/latest/ | 公式仕様 | 2026-11-30 | Linux `.desktop` ファイル・`StartupWMClass`・Wayland `app_id` 紐付け仕様 |
| Slint 1.19 `SystemTrayIcon` / `wgpu_30` / `bundled-translations` | https://docs.rs/slint/1.19.1/slint/ | 公式 API ドキュメント & 実ソース | 2026-11-30 | 標準 `SystemTrayIcon`（Linux `ksni` / Windows `Shell_NotifyIconW`）、`unstable-wgpu-30`、`select_bundled_translation` |
| `arboard` (v3.7.0) | https://crates.io/crates/arboard | 公式クレート | 2026-11-30 | クロスプラットフォームクリップボード（Linux X11 + `wayland-data-control` / Windows Win32） |
| `notify-rust` (v4.19.0) | https://crates.io/crates/notify-rust | 公式クレート | 2026-11-30 | デスクトップ OS 通知（Linux D-Bus `zbus` / Windows WinRT Toast） |
| `ksni` (v0.3.8) | https://crates.io/crates/ksni | 公式クレート | 2026-11-30 | 純 Rust StatusNotifierItem (D-Bus) システムトレイ実装（Slint 1.19 Linux バックエンド） |

## 実用アプリデータ処理・パーサ基盤（Phase 7）

| タイトル | URL | 種別 | 最終確認日 | メモ |
| :--- | :--- | :--- | :--- | :--- |
| `rusqlite` (v0.43.0) | https://crates.io/crates/rusqlite | 公式クレート | 2026-11-30 | `bundled` feature による SQLite 3 静的リンク組込み＆`InterruptHandle` クエリ中断（Linux/Windows MSVC 共通） |
| `pulldown-cmark` (v0.13.6) | https://crates.io/crates/pulldown-cmark | 公式クレート | 2026-11-30 | CommonMark + GFM（Tables / TaskLists / Strikethrough）高速プルパーサ |
| `csv` (v1.4.0) | https://crates.io/crates/csv | 公式クレート | 2026-11-30 | 純 Rust 高速 RFC 4180 CSV リーダー／ライター |
| `regex` (v1.13.2) | https://crates.io/crates/regex | 公式クレート | 2026-11-30 | 線形時間保証の Rust 正規表現エンジン（200k 行ログ検索で使用） |
| `serde_json` (v1.0.154) | https://crates.io/crates/serde_json | 公式クレート | 2026-11-30 | JSONL ログ解析・構造化インスペクタ・JSON 入出力 |

## リッチメディア・オフィス・動画編集基盤（Phase 8）

| タイトル | URL | 種別 | 最終確認日 | メモ |
| :--- | :--- | :--- | :--- | :--- |
| `hayro` (v0.9.0) | https://crates.io/crates/hayro | 公式クレート | 2026-12-01 | `#![forbid(unsafe_code)]` な Pure-Rust PDF ラスタライザ（`vello_cpu`・標準フォント＆CMap 内蔵、MIT/Apache-2.0） |
| `pdf-writer` (v0.15.0) | https://crates.io/crates/pdf-writer | 公式クレート | 2026-12-01 | Pure-Rust PDF 生成クレート（Writer / Slides の PDF 出力およびサンプル PDF 生成、MIT/Apache-2.0） |
| `calamine` (v0.38.0) | https://crates.io/crates/calamine | 公式クレート | 2026-12-01 | Pure-Rust Excel (`.xlsx`/`.xls`)・ODS リーダー（Calc インポート、MIT） |
| `rust_xlsxwriter` (v0.105.0) | https://crates.io/crates/rust_xlsxwriter | 公式クレート | 2026-12-01 | Pure-Rust 実 `.xlsx` ライター（数式・書式対応、Calc エクスポート、MIT/Apache-2.0） |
| `image` (v0.25.10) | https://crates.io/crates/image | 公式クレート | 2026-12-01 | Pure-Rust PNG/JPEG/WebP/GIF/BMP デコーダ（Omni Viewer / Video Studio、MIT/Apache-2.0） |
| `gif` (v0.14.2) | https://crates.io/crates/gif | 公式クレート | 2026-12-01 | Pure-Rust アニメーション GIF デコーダ＆エンコーダ（MIT/Apache-2.0） |
| `tiny-skia` (v0.12.0) | https://crates.io/crates/tiny-skia | 公式クレート | 2026-12-01 | Pure-Rust 2D ベクタラスタライザ（Video Studio テロップ・オーバーレイ描画、BSD-3-Clause） |

## 日本語フォント・PDF 埋込み・圧縮基盤（Stage 3）

| タイトル | URL | 種別 | 最終確認日 | メモ |
| :--- | :--- | :--- | :--- | :--- |
| `ab_glyph` (v0.2.32) | https://crates.io/crates/ab_glyph | 公式クレート | 2026-12-09 | Pure-Rust TrueType/OpenType グリフラスタライザ（Video Studio アンチエイリアステロップ合成、Apache-2.0） |
| `flate2` (v1.1.11) | https://crates.io/crates/flate2 | 公式クレート | 2026-12-09 | Deflate/Zlib ストリーム圧縮（Office Suite PDF 埋込みフォントストリーム圧縮、MIT/Apache-2.0） |
| `fontdb` (v0.24.0) | https://crates.io/crates/fontdb | 公式クレート | 2026-12-09 | OS インストール済みシステムフォント検索データベース（Office Suite / Video Studio / Omni Viewer 共通 CJK フォント解決、MIT） |
| `ttf-parser` (v0.25.1) | https://crates.io/crates/ttf-parser | 公式クレート | 2026-12-09 | `#![no_std]` 対応 Pure-Rust TrueType/OpenType パーサ（グリフ幅・CMAP 取得および TTC→SFNT 抽出、MIT/Apache-2.0） |
