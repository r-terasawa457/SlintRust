# 001: 初期セットアップ時の決定事項

- **決定日**: 2026-11-28
- **関連 ADR**: [docs/adr/0001-repository-structure-and-licensing.md](../../docs/adr/0001-repository-structure-and-licensing.md)

## 決定内容

1. **エージェント向けファイル配置**:
   - ルート直下には `AGENTS.md` のみを配置する（Antigravity / Claude Code / Codex で互換性あり）。
   - その他のエージェント向けファイルは原則すべて `_agents/` 配下（`skills/`, `history/`, `knowledge/`, `working/`）に集約する。`_agents/` は Antigravity が公式に自動認識するカスタマイズルートである。
2. **`_agents/working/` の Git 扱い**:
   - `.gitignore` で除外し、`.gitkeep` のみ追跡する（作業途中の下書き・生ログを Public リポジトリに残さない）。
3. **ライセンス方針（案A）**:
   - 本リポジトリのオリジナル文書・コードは **MIT License**（著作権表記: `r-terasawa457`）とする。
   - `README.md` に Slint 本体のトリプルライセンス（GNU GPLv3 / Royalty-Free License（帰属表示要） / Commercial License）に関する注記を明記する。
4. **ナレッジ品質ルール**:
   - `docs/` 配下の文書には必須 YAML Frontmatter を付与し、`researched`（一次情報調査済）と `verified`（実機確認済）を明確に分離する。
   - 調査・執筆手順は `_agents/skills/research-note/SKILL.md` に定義する。
5. **Antigravity 起動場所**:
   - 初回セットアップのみ親ディレクトリから実行したが、Phase 1 以降は必ず `SlintRust/` ディレクトリ内で `agy` を新規起動し、`AGENTS.md` と `_agents/skills/` が自動ロードされた状態で作業する。
6. **Git ブランチ運用**:
   - GitHub PR は使わずローカル運用とし、`main` への直接コミットは原則禁止とする。
   - トピックブランチ（`docs/*`, `feat/*`, `perf/*`, `exp/*`, `fix/*`, `chore/*`）で作業し、ローカルの `git merge --squash` で `main` に 1 コミットとして統合後にブランチを削除する。
   - 初期セットアップ全体は未 push の段階で 1 つの初期コミットに統合した。
