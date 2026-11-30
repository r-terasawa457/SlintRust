# 011: コミット時ドキュメント最新化 ＆ マージ後 `_agents/working/handoff.md` 更新ルール

- **記録日**: 2026-11-30
- **位置づけ**: `AGENTS.md` セクション 2・6 への運用ルール追記記録（ドキュメント・作業履歴の同期タイミング分離）。
- **関連ブランチ**: `chore/doc-sync-and-handoff-rule`

---

## 1. 背景

- GitHub PR ベース運用（`_agents/history/010-pr-based-ci-workflow.md`）へ移行したことで、マージ完了後に Git 管理ファイル（`_agents/history/` や `docs/`）を書き換えると追加ブランチ・追加 PR・CI 再実行が発生してしまう。
- 一方で、ローカル環境で次のセッションを「続きから」再開する際には、直前のマージ済み PR 番号や最新 `main` SHA・残タスクを即座に把握できる引き継ぎメモがあると効率的である。

---

## 2. 決定事項（二層同期ルール）

1. **コミット・PR 提出前（Git 管理ファイル最新化）**:
   - 関連する `docs/`、`docs/README.md`、`README.md`、`_agents/history/NNN-*.md` を必ず最新状態にして**同一 PR に同梱**する。
   - これにより、PR マージ時点で `main` 上の全公開ドキュメント・作業履歴が常に最新かつ他環境（Windows 11 等）へも完全共有される。
2. **PR マージ完了後（`_agents/working/handoff.md` のみ更新）**:
   - マージ・ローカル `main` 同期後は Git 管理ファイルを一切触らず、`.gitignore` 対象のローカル専用メモ `_agents/working/handoff.md` のみを更新する（最新 `main` SHA・完了 PR・次回再開ポイント）。
   - `git status` を clean に保ちつつ、次回セッションの文脈復帰を高速化する。
