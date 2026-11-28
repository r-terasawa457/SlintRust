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
| `02-architecture/` | Rust ↔ Slint データ連携、状態管理、モデル設計、プロジェクト構成 | 準備中 |
| `03-ui-ux/` | 使いやすい UI 設計、コンポーネント、テーマ、日本語 IME・フォント、HiDPI、アクセシビリティ | 準備中 |
| `04-performance/` | 描画バックエンド（Skia / FemtoVG / Software）、起動速度、メモリ、バイナリサイズ、プロファイリング | 準備中 |
| `05-platform/` | Windows 11 / Linux（Kubuntu 26 LTS・KDE・Wayland/X11）固有の知見、ビルド、配布 | 準備中 |
| `adr/` | Architecture Decision Records（設計・運用上の意思決定記録） | 運用中 |
| `references/` | 一次情報リンク集・用語集 | 運用中 |

## 公開済みドキュメント

### 01. ランドスケープ・比較（Phase 1）
- [デスクトップ GUI 開発の主流手法と多角的比較](01-landscape/desktop-gui-comparison.md) (`researched`)
- [Slint + Rust の概要・位置づけ・強み・欠点・ライセンス詳細](01-landscape/slint-rust-positioning.md) (`researched`)

### ADR（設計・運用判断）
- [0001: リポジトリ構成・運用ルール・ライセンス方針](adr/0001-repository-structure-and-licensing.md) (`verified`)

### リファレンス
- [一次情報リンク集](references/sources.md) (`researched`)
- [用語集](references/glossary.md) (`researched`)

## 次のステップ（Phase 2 予定）
- WinUI Gallery 風の基本 UI パーツ見本市アプリ（`apps/ui-gallery`）の構築と、Windows 11 / Kubuntu 26 LTS 実機検証結果の `02-architecture/`〜`05-platform/` への還元
