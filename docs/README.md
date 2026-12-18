# Slint + Rust ナレッジベース索引

Slint + Rust を用いたデスクトップアプリ開発（Windows 11 / Linux Kubuntu 26 LTS）のための体系的なナレッジベースです。

## ステータス凡例

| ステータス | 意味 |
| :--- | :--- |
| `draft` | 作成中・テンプレート |
| `researched` | 公式ドキュメント等の一次情報に基づき調査済み（実機未検証） |
| `verified` | 実機（Windows 11 / Kubuntu 26 LTS）で検証済み、または確定済み決定事項 |
| `outdated` | バージョン更新等により再確認が必要 |

## セクション一覧

| ディレクトリ | 内容 | 状態 |
| :--- | :--- | :--- |
| `01-landscape/` | **Phase 1**: デスクトップ GUI 開発の主流手法比較、Slint + Rust の位置づけ・強み・欠点・ライセンス | 公開中（Phase 1 調査済） |
| `02-architecture/` | Rust ↔ Slint データ連携、状態管理、モデル設計、プロジェクト構成 | 公開中（Phase 2 実機検証済） |
| `03-ui-ux/` | 使いやすい UI 設計、コンポーネント、テーマ、日本語 IME・フォント、HiDPI、アクセシビリティ | 公開中（Linux 実機確認済） |
| `04-performance/` | 描画バックエンド（Skia / FemtoVG / Software）、起動速度、メモリ、バイナリサイズ、プロファイリング | 公開中（Phase 2 初期実測済） |
| `05-platform/` | Windows 11 / Linux（Kubuntu 26 LTS・KDE・Wayland/X11）固有の知見、ビルド、配布 | 公開中（Linux 環境検証済） |
| `adr/` | Architecture Decision Records（設計・運用上の意思決定記録） | 運用中 |
| `references/` | 一次情報リンク集・用語集 | 運用中 |

## 公開済みドキュメント

### 01. ランドスケープ・比較（Phase 1）
- [デスクトップ GUI 開発の主流手法と多角的比較](01-landscape/desktop-gui-comparison.md) (`researched`)
- [Slint + Rust の概要・位置づけ・強み・欠点・ライセンス詳細](01-landscape/slint-rust-positioning.md) (`researched`)

### 02. アーキテクチャ（Phase 2 / Phase 3-2 / Phase 7 / Phase 8 / Stage 3）
- [UI Gallery アーキテクチャ設計](02-architecture/ui-gallery-architecture.md) (`verified`)
- [実践デスクトップアプリ設計パターン（AppState・Tokio・設定永続化・マルチウィンドウ）](02-architecture/desktop-app-architecture-patterns.md) (`verified`)
- [実用デスクトップアプリ 3 本の開発で直面した Slint 1.19 + Rust の壁と実践回避パターン](02-architecture/practical-apps-slint-walls-and-patterns.md) (`verified`)
- [リッチメディア・オフィススイート・動画編集で直面した Slint 1.19 + Rust の壁と実践回避パターン](02-architecture/rich-media-office-video-slint-walls.md) (`verified`)
- [Stage 1〜3 実用アプリ総点検・UX 強化で確立した Slint 1.19 + Rust 操作・設計パターン](02-architecture/stage3-ux-interaction-and-polish-patterns.md) (`verified`)

### 03. UI/UX・日本語環境（Phase 2 / Phase 3-3 / Phase 4 / Phase 6）
- [Kubuntu 26.04 LTS（KDE Wayland）UI/UX 実機検証と視覚テスト手法](03-ui-ux/kubuntu-wayland-ui-verification.md) (`verified`)
- [HiDPI 分数スケーリング・OS ダークモード自動追従・AccessKit/AT-SPI2 実機検証](03-ui-ux/hidpi-theme-accessibility-verification.md) (`verified`)
- [拡張 UI コンポーネント搭載マトリクスと Slint 1.19 ギャップ分析（カテゴリ A）](03-ui-ux/component-gap-matrix.md) (`researched`)
- [実用アプリ UI パターン・設計表現カタログと Slint 実装指針（カテゴリ B）](03-ui-ux/practical-ui-patterns-catalog.md) (`researched`)
- [Phase 4-2 拡張 UI キット・実用 UI ショーケース実装ロードマップ](03-ui-ux/phase4-showcase-roadmap.md) (`verified`)
- [Phase 4-2 拡張 UI キット（`crates/ui-kit`）＆実用 UI ショーケース（`apps/ui-showcase`）検証記録](03-ui-ux/phase4-showcase-verification.md) (`verified`)
- [多言語対応（Slint 1.19 `@tr` バンドル翻訳）＆ 実用デスクトップアプリ開発スタートガイド](03-ui-ux/i18n-and-app-starter-guide.md) (`verified`)
- [`crates/ui-kit` 全コンポーネント i18n 完全対応・フォーカスリング・アクセシビリティ監査記録](03-ui-ux/uikit-i18n-focus-and-a11y-audit.md) (`verified`)

### 04. パフォーマンス（Phase 2 / Phase 3-1 / Phase 6 / Phase 7 / Phase 8）
- [Phase 2 初期パフォーマンス実測ログ（Kubuntu 26.04 LTS / Wayland）](04-performance/initial-measurements.md) (`verified`)
- [バイナリサイズ最適化と Cargo プロファイル・Feature 削減の実測](04-performance/binary-size-and-profile-optimization.md) (`verified`)
- [描画レンダラ実機比較と 10,000 件リスト・ランタイムベンチマーク](04-performance/renderer-and-runtime-benchmarks.md) (`verified`)
- [カスタム描画・リアルタイム 2D 可視化 ＆ WGPU 30 GPU テクスチャ埋込み実機計測](04-performance/custom-rendering-and-wgpu.md) (`verified`)
- [Phase 7 実用デスクトップアプリ 3 本の Kubuntu 26.04 LTS 実機計測・ベンチマーク](04-performance/practical-apps-benchmarks.md) (`verified`)
- [Phase 8 リッチメディア・オフィススイート・動画編集の Kubuntu 26.04 LTS 実機計測・ベンチマーク](04-performance/rich-media-office-video-benchmarks.md) (`verified`)

### 05. プラットフォーム・環境構築（Phase 2 / Phase 3-1 / Phase 3-2 / Phase 5 / Phase 6）
- [開発環境セットアップ（Kubuntu 26.04 LTS 実機検証済 / Windows 11 準備）](05-platform/dev-environment-setup.md) (`verified`)
- [ネイティブファイルダイアログ（rfd）と OS 標準設定パス（directories）・実機コスト計測](05-platform/native-file-dialog-and-config-paths.md) (`verified`)
- [配布・パッケージング・クロス OS CI（Linux `.deb` / AppDir 実機検証済 / Windows 11 設計）](05-platform/packaging-and-distribution.md) (`verified`)
- [デスクトップ OS 周辺機能統合（SystemTrayIcon・二重起動防止 IPC・クリップボード・OS 通知・クラッシュ診断）](05-platform/desktop-os-integration.md) (`verified`)

### ADR（設計・運用判断）
- [0001: リポジトリ構成・運用ルール・ライセンス方針](adr/0001-repository-structure-and-licensing.md) (`verified`)

### リファレンス
- [一次情報リンク集](references/sources.md) (`researched`)
- [用語集](references/glossary.md) (`researched`)

## 次のステップ（Windows 11 実機検証 / P2 拡張）
- **Stage 1〜3 完了（Kubuntu 26.04 LTS 実機再計測・視覚監査済）**: 実用 6 アプリ＋共有基盤の操作系不具合総点検・実利用 UX レビュー・P0/P1 本格強化（PR #6〜#11）および Kubuntu Wayland での `release-thin` 再計測・全 22 枚 `--snapshot` 目視監査・ナレッジ還元を完了
- **P2 横断基盤完了（`crates/ui-kit` i18n・フォーカスリング・アクセシビリティ監査済）**: `UiI18n` グローバル＆`FocusRing` 導入、全 39 `.slint` ファイルのハードコード日本語撤廃・キーボード操作・AccessKit 属性統一、全 8 アプリ同期配線・自動テスト 172/172 PASS
- **Windows 11 実機検証（後続フェーズ）**: 全実用アプリの実機起動・4 レンダラ＆WGPU 30 計測・Win32 `SystemTrayIcon`・WinRT 通知・MS-IME・HiDPI・ダークモード・ナレーター・NSIS/MSI パッケージングと OS 間差異の追記
