---
name: research-note
description: >-
  Use this skill when researching Slint, Rust, or desktop GUI topics and creating or updating knowledge base documents under docs/. Ensures primary-source verification, YAML frontmatter consistency, performance and UI/UX evaluation criteria, and index synchronization.
---

# Research Note スキル（`docs/` 調査・執筆手順）

`docs/` 配下のナレッジベース記事を新規作成・更新する際は、以下の手順とチェックリストに従うこと。

## 手順

### 1. 一次情報の調査
- 自身の学習済み知識だけで断定せず、必ず Web 検索や公式ドキュメント等で一次情報を確認する。
- ソースの優先順位:
  1. 公式ドキュメント、公式 GitHub リポジトリ・リリースノート、crates.io / 実コード
  2. 公式ブログ、公式 Issue / PR の議論
  3. 第三者記事・ベンチマーク（執筆時期と対象バージョンを必ず併記）
- 参照した URL・確認日・対象バージョンをメモし、記事末尾の「参考情報」と `docs/references/sources.md` に記録する。

### 2. 必須 YAML Frontmatter の記述
記事の先頭に以下の YAML Frontmatter を必ず付与する。

```yaml
---
title: "記事タイトル"
status: researched # draft | researched | verified | outdated
last_updated: "YYYY-MM-DD"
slint_version: "1.x" # 該当しない場合は "N/A"
platforms: ["windows-11", "linux-kubuntu-26"]
tags: ["landscape", "performance"]
---
```

- `draft`: 骨子・作成中
- `researched`: 一次情報ベースで調査・整理済み（実機未検証）
- `verified`: Windows 11 または Kubuntu 26 LTS 実機でビルド・動作確認済み
- `outdated`: バージョン更新等により再確認が必要

### 3. 事実と未検証項目の厳格な分離
- 公式情報・実機で確認できた事実と、未確認の推測を混ぜない。
- 実機で確かめる必要がある挙動（日本語 IME 挙動、KDE Wayland/X11 での描画、実測メモリ・起動速度など）は、記事末尾に **「Phase 2 以降の実機確認項目」** チェックリストとして明記する。

### 4. プロジェクト重点観点のチェック
記事の内容に応じて、以下の観点が抜けていないか確認する。
- **パフォーマンス軸**: 起動速度、メモリ使用量、バイナリサイズ、描画バックエンド（Skia / FemtoVG / Software 等）、大量要素描画・アニメーション
- **UI/UX 軸**: ネイティブ感・カスタマイズ性、日本語入力（IME）・日本語フォント描画、HiDPI・マルチモニタ、ダークモード・システムテーマ、キーボード操作・アクセシビリティ、Windows 11 / Kubuntu (KDE Wayland/X11) の差異
- **ライセンス・配布軸**: Slint のトリプルライセンス（GPLv3 / Royalty-Free + 帰属表示 / Commercial）や依存クレート・バイナリ配布形態への影響

### 5. 公開安全チェックと索引同期
1. ローカルの絶対パス、個人情報、秘密情報が記事内に含まれていないことを確認する。
2. 新規追加・改名・ステータス変更を行った場合、`docs/README.md` の索引を同時更新する。
3. 新しく参照した重要な公式ソースがあれば `docs/references/sources.md` に追記する。
4. 新出の専門用語があれば必要に応じて `docs/references/glossary.md` に追記する。
