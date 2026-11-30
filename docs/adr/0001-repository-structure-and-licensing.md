---
title: "ADR 0001: リポジトリ構成・運用ルール・ライセンス方針"
status: verified
last_updated: "2026-11-30"
slint_version: "N/A"
platforms: ["windows-11", "linux-kubuntu-26"]
tags: ["adr", "governance", "license"]
---

# ADR 0001: リポジトリ構成・運用ルール・ライセンス方針

## 背景（Context）

Slint + Rust を用いたクロスプラットフォーム・デスクトップアプリ開発（Windows 11 / Linux Kubuntu 26 LTS）に向けて、ゼロから知見を調査・検証し、GitHub Public で公開可能なナレッジベースと UI 見本市（Phase 2）を構築する。

開始時点で以下の前提・課題がある:
1. Slint は進化が速く、AI の事前学習知識だけでは古い・誤った情報が混入するリスクが高い。
2. AI エージェント（Antigravity 等）を活用して調査・実装を進めるため、人間向けの公開ナレッジとエージェント向けの運用・作業領域を明確に分離したい。
3. GitHub Public 公開を前提とするため、個人情報や作業途中の雑多な下書きが履歴に残らない仕組みが必要。
4. Slint フレームワーク自体がトリプルライセンス（GPLv3 / Royalty-Free / Commercial）を採用しており、リポジトリのライセンス設計で考慮が必要。

## 決定（Decision）

1. **`docs/` と `_agents/` の分離**:
   - 公開用の体系的な技術ナレッジは `docs/` に配置し、`docs/README.md` を索引（MOC）として常時同期する。
   - エージェント向けファイルはルートの `AGENTS.md` を除き、原則すべて `_agents/`（`skills/`, `history/`, `knowledge/`, `working/`）に集約する。`_agents/` は Antigravity の公式カスタマイズルートとして認識されるため、`_agents/skills/` が自動で機能する。
   - `_agents/working/` は `.gitignore` で除外し（`.gitkeep` のみ追跡）、作業途中のスクラッチが Public 履歴に残らないようにする。
2. **一次情報・検証前提のドキュメント品質管理**:
   - `docs/` の全記事に YAML Frontmatter を必須とし、`researched`（一次情報調査済）と `verified`（実機確認済）を明確に区別する。
   - 執筆・更新手順は `_agents/skills/research-note/SKILL.md` として標準化する。
3. **ライセンス方針（MIT + Slint 注記）**:
   - 本リポジトリのオリジナル文書・コードは **MIT License** とする（MIT は GPLv3 と互換性があり、ドキュメントやスニペットの再利用性も高い）。
   - `README.md` に Slint 本体のトリプルライセンスに関する注記を明記し、Phase 2 以降のアプリでは `AboutSlint` 等の帰属表示を組み込む。
4. **Git ブランチ・マージ方針（ローカル・Squash Merge）**:
   - `main` ブランチへの直接コミットを原則禁止とし、すべての作業をトピックブランチ（`docs/*`, `feat/*`, `perf/*`, `exp/*`, `fix/*`, `chore/*`）で行う。
   - 個人運用かつ GitHub PR は不要なため、`main` への取り込みはローカルの `git merge --squash` で「1テーマ／1タスク = 1コミット」にまとめてからトピックブランチを削除する。
   - AI エージェントはユーザーの明示的な指示なしに `main` へのマージ・`git push`・履歴書き換えを行わない。
   - **2026-11-30 改定**: Phase 5 のクロス OS CI（Linux `ubuntu-22.04` / Windows MSVC）導入に伴い、`main` が赤くなるのを防ぐため **GitHub PR 作成 → クロス OS CI 全グリーン確認 → ユーザー承認後に Squash Merge** を行う運用へ移行した（詳細: `AGENTS.md` セクション 6 および `_agents/history/010-pr-based-ci-workflow.md`）。

## 結果・影響（Consequences）

- **利点**:
  - `AGENTS.md` を薄く保ちつつ、詳細手順は `_agents/skills/` へ段階的開示（Progressive Disclosure）でき、Antigravity 以外のツール（Claude Code / Codex 等）との併用も容易。
  - 机上調査と実機確認が明確に分かれ、Phase 2 の実機検証でナレッジを安全にアップデートできる。
  - 将来、本リポジトリの知見やスニペットを OSS・クローズド商用どちらのデスクトップアプリへも再利用しやすい。
  - `main` の履歴が細かい作業コミットで汚れず、トピック単位で見通しよく保てる。
- **注意点**:
  - Phase 2 以降で Slint をリンクしたコンパイル済みバイナリを配布する場合は、MIT だけでなく選択した Slint ライセンス（GPLv3 または Royalty-Free License の帰属表示条件等）の遵守が必須となる。
