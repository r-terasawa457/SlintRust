# 010: GitHub PR ベース・マージ前クロス OS CI 運用への移行決定

- **記録日**: 2026-11-30
- **位置づけ**: `AGENTS.md` セクション 6（Git ブランチ・PR・マージ規約）のルール改定記録。
- **関連ブランチ**: `fix/windows-clippy-dead-code`

---

## 1. 背景

- Phase 5 で `.github/workflows/ci.yml`（Linux `ubuntu-22.04` + Windows `windows-latest` MSVC）を導入した以降、ローカル Squash Merge → `main` push 後に初めてクロス OS CI が実行されるフローでは、Linux ローカル検証を通過したコードが Windows 固有の Clippy 警告（例: Run `#46408624230` での `parse_proc_status_kb` `dead_code` エラー）や Ubuntu 22.04 固有ツール差分で `main` を赤くしてしまうケースが発生した。
- `.github/workflows/ci.yml` には既に `pull_request: branches: ["main"]` が定義済みであり、GitHub PR 上でマージ前に両 OS の CI を完走させるのが最も安全かつ効率的である。

---

## 2. 決定事項（新運用フロー）

1. **トピックブランチ作業 ＆ ローカル検証**: 従来通り `main` への直接コミット・直接 push を禁止し、トピックブランチで作業・ローカル検証を行う。
2. **PR 作成 ＆ クロス OS CI 合格確認（エージェント自律範囲）**:
   - ローカル検証完了後、トピックブランチを `origin` へ push（`git push -u origin <branch>`）し、GitHub PR を作成（`gh pr create`）する。
   - PR 上で Linux（`ubuntu-22.04`）と Windows（`windows-latest`）の全 CI チェックがグリーンになるまで検証・修正を行う。
3. **ユーザー承認 ＆ Squash Merge**:
   - 全 CI グリーン確認後、PR URL と結果を報告し、**直前でユーザーの明示的な承認を得てから** `gh pr merge --squash --delete-branch` を実行する。
   - ローカル `main` を `git pull --ff-only` で同期し、ローカル作業ブランチを削除する（`main` の「1テーマ = 1コミット」履歴は維持）。
4. **引き続き禁止する自律操作**: `main` へのマージ（PR マージ含む）・`main` への直接 push・履歴書き換え（`rebase` / `reset` / `amend` / force-push）。
