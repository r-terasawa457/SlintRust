---
title: "一次情報リンク集"
status: researched
last_updated: "2026-11-28"
slint_version: "1.19.0"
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
| WinUI 3 公式ドキュメント | https://learn.microsoft.com/en-us/windows/apps/winui/winui3/ | 公式ドキュメント | 2026-11-28 | Windows 11 ネイティブ Fluent UI の基準リファレンス |
| GTK 公式サイト | https://www.gtk.org/ | 公式 | 2026-11-28 | Linux ネイティブ GUI ツールキット（GTK4） |
