# 002: Phase 1〜2 の設計決定・完了マイルストーン（振り返り記録）

- **記録日**: 2026-11-29（Phase 1〜2 実施日: 2026-11-28〜2026-11-29）
- **対象コミット**:
  - Phase 1: `0bf2e5a` (`docs(landscape): complete Phase 1 desktop GUI comparison and Slint positioning`)
  - Phase 2: `dcde523` (`feat(gallery): complete Phase 2 Slint 1.19 UI gallery and Linux verification docs`)

---

## 1. Phase 1（ランドスケープ調査・Slint 位置づけ）の決定事項

- Electron / Tauri v2 / Qt 6 / Flutter Desktop / Avalonia UI / iced / egui / GPUI / Dioxus / WinUI 3 / GTK4 と Slint + Rust を「パフォーマンス最適化」「使いやすいグラフィカル UI」「ライセンス・配布」の観点で一次情報に基づき比較整理した（`docs/01-landscape/`）。
- Slint 本体のトリプルライセンス（GPLv3 / Royalty-Free + 帰属表示 / Commercial）を明確化し、Phase 2 以降のアプリには `AboutSlint` 帰属表示を標準搭載する方針を確定した。

## 2. Phase 2（WinUI Gallery 風 UI 見本市 & Kubuntu 26.04 LTS 実機検証）の決定事項

1. **Cargo Workspace 構成の採用**:
   - ルート `Cargo.toml` を Cargo Workspace（`edition = "2024"`, `resolver = "2"`）とし、見本市アプリを `apps/ui-gallery` に配置した。
   - 検証バージョンは `slint 1.19.1` / `rustc 1.100.1`（Kubuntu 26.04.1 LTS / KDE Plasma / Wayland）。
2. **全標準コンポーネント網羅（5 カテゴリ 10 ページ）**:
   - `Home` / `Theme & StyleMetrics` / `Basic Inputs` / `Pickers` / `Text, IME & Markdown` / `Layouts` / `Collections & Perf` / `Dialogs & Menus` / `Status & Graphics` / `Desktop & License` を実装し、`Palette.color-scheme` 連動の Light / Dark / System 切替と `AboutSlint` 帰属表示を組み込んだ。
3. **Fluent `StandardTableView` の右端 6px ズレ調査と独自 `DataTable` 採用**:
   - Slint 1.19.1 Fluent スタイルの `header-layout`（`padding-right: 6px`）と `ListView` スクロールバー（`14px`）の構造差を実コードで確認し、再利用可能な独自 `DataTable`（`apps/ui-gallery/ui/components/data_table.slint`）＋ Rust `SortModel` 連携で解決した。
4. **オフスクリーン PNG 視覚検証ワークフローの確立**:
   - `MinimalSoftwareWindow` を用いた `--snapshot` モードと `WindowEvent` 注入検証（`Ctrl+2` ショートカット、スプリットペインのポインタドラッグ）を導入し、ヘッドレス環境でもレイアウト崩れを自動・目視検証できる体制を確立した。
5. **初期実機検証で確認できたこと・次フェーズへ引き継いだ課題**:
   - 確認済: Kubuntu 26.04 LTS（Wayland）での日本語 IME インライン変換・フォント描画、`winit-femtovg` / `winit-software` のエラーゼロ起動、初期バイナリサイズ（34 MiB 未 strip）と RSS 差（OpenGL ~128 MiB vs Software ~41 MiB）。
   - Phase 3 へ引き継ぎ: プロファイル・feature 削減によるバイナリサイズ最適化、WGPU / Skia レンダラ比較、10,000 件リスト応答性計測、および実践デスクトップアプリ機能（`tokio` / `rfd` / 設定永続化 / マルチウィンドウ / `AppState` 分離）。
