# AGENTS.md — SlintRust プロジェクト運用ルール

本リポジトリは **Slint + Rust** によるデスクトップアプリ開発（ターゲット: Windows 11 / Linux Kubuntu 26 LTS）のためのナレッジベースおよび検証リポジトリである。

## 1. プロジェクトの原点と重点テーマ

- プロジェクトの原点・目的を確認する際は、必ず `_agents/history/000-initial-prompt.md`（最初のプロンプト原文）を参照すること。
- すべての調査・設計・実装において、以下の 2 軸を最優先テーマとして扱うこと:
  1. **パフォーマンスの最適化**（起動時間、メモリ使用量、バイナリサイズ、描画バックエンド、大量データ・アニメーション性能）
  2. **使いやすいグラフィカル UI**（操作性、日本語 IME・フォント描画、HiDPI、ダークモード・システムテーマ、キーボード操作・アクセシビリティ、Windows 11 と Kubuntu/KDE の Wayland/X11 挙動差）

## 2. ディレクトリ規約

- **エージェント向けファイルは本ファイル（ルート `AGENTS.md`）を除き、原則すべて `_agents/` 配下に置くこと。**
  - `_agents/skills/`: Antigravity が自動認識するスキル（手順書）。
  - `_agents/history/`: 起点プロンプト・設計決定・引き継ぎログ（Git 管理）。**フェーズ完了や重要な設計決定（構成変更・ルール変更等）を行った際は、必ず連番ファイル（`NNN-<topic>.md`）として記録を更新すること。**
  - `_agents/knowledge/`: エージェントの作業精度を上げる運用ノウハウ・環境固有の癖（Git 管理）。
  - `_agents/working/`: 進行中タスクの下書き・一時スクラッチ・マージ完了後のローカル再開メモ `handoff.md`（`.gitignore` 対象）。
- **公開用の体系的な技術ナレッジは `docs/` 配下に置くこと。**
  - `docs/` にファイルを追加・移動・改名したら、必ず `docs/README.md`（索引）を同時更新する。
  - 最終成果物を `_agents/working/` や Antigravity の一時アーティファクト領域だけに放置しない。

## 3. ナレッジ品質・ハルシネーション防止ルール

Slint は進化が速く、AI の事前知識だけでは古い・誤った仕様を出力するリスクが高い。以下を厳守する。

1. **一次情報の優先順位**:
   - 最優先: 公式ドキュメント、公式 GitHub リポジトリ・リリースノート、crates.io / 実コード
   - 次点: 公式ブログ、公式 Issue / PR の議論
   - 参考: 第三者記事・ベンチマーク（執筆日と対象バージョンを必ず併記）
2. **「机上調査」と「実機検証済み」の厳格な分離**:
   - `docs/` の記事は必須 YAML Frontmatter（`title`, `status`, `last_updated`, `slint_version`, `platforms`, `tags`）を付与する。
   - `status` は `draft` / `researched`（一次情報調査済） / `verified`（実機ビルド・動作確認済） / `outdated` の 4 段階で運用する。
   - 一次情報または実機で確認できていない仕様・挙動は断定せず「未検証（Phase 2 で実機確認）」と明記する。
3. **スキル参照**:
   - `docs/` の調査記事を作成・更新する際は、必ず `_agents/skills/research-note/SKILL.md` の手順に従うこと。

## 4. GitHub Public 公開・セキュリティ規約

本リポジトリは GitHub Public 公開を前提とする。

- **ローカル固有の絶対パス（ユーザーホーム配下のパスなど）、個人情報、メールアドレス、API キー・トークン等の秘密情報を絶対にコミットしない。**
- ドキュメント・コード内のファイル参照はすべてリポジトリルートからの相対パスで記述する。
- スクリーンショットをコミットする場合はデスクトップ全体ではなくウィンドウ単位で撮影し、個人情報が写り込まないようにする。
- 一時的な作業メモや生ログは `_agents/working/`（`.gitignore` 対象）に限定する。

## 5. ライセンス配慮

- 本リポジトリのオリジナル文書・コードは **MIT License** とする。
- Slint 本体はトリプルライセンス（GNU GPLv3 / デスクトップ等向け Royalty-Free License（帰属表示要） / Commercial License）であるため、Phase 2 以降のアプリ実装では `AboutSlint` ウィジェット等の帰属表示を組み込み、配布時のライセンス条件を明記すること。

## 6. Git・Antigravity 運用

### ブランチ・PR・マージ規約（GitHub PR + クロス OS CI + Squash Merge）
- **`main` ブランチへの直接コミット・直接 `git push` は原則禁止**（人間・AI とも）。`main` は常に CI 全グリーン・整理済み・公開可能な状態のみを保つ。
- 編集作業を始める前に必ず現在のブランチを確認（`git branch --show-current`）し、`main` にいる場合は作業内容に応じたトピックブランチを作成してから作業する。
- **ブランチ命名規則**:
  - `docs/<topic>` — 調査・ドキュメント追加／更新
  - `feat/<topic>` — Phase 2 以降のアプリ機能・UI パーツ追加
  - `perf/<topic>` — パフォーマンス計測・最適化
  - `exp/<topic>` — `experiments/` 配下の検証コード
  - `fix/<topic>` — バグ修正・誤記修正
  - `chore/<topic>` — 運用ルール・環境設定・CI・依存更新
- トピックブランチ内では途中経過をこまめにコミットしてよい（やり直しやすくするため）。
- **PR ベース CI 検証フロー**:
  - ローカル検証完了後、トピックブランチをリモートへ push（`git push -u origin <branch>`）し、GitHub PR を作成（`gh pr create`）してクロス OS CI（Linux `ubuntu-22.04` + Windows MSVC）の合格を確認する。
  - CI が失敗した場合は、同一 PR ブランチへ修正コミットを push して全グリーンになるまで検証する（`main` 上で初めて CI を回さない）。
- **`main` への取り込み（Squash Merge）**:
  - PR の全 CI チェックがグリーンになったことを確認後、結果と PR URL をユーザーへ報告し、**直前でユーザーの明示的な確認（承認）を受けてから** GitHub 上で **Squash Merge ＆リモートブランチ削除**（`gh pr merge --squash --delete-branch`）を実行し、ローカル `main` を同期（`git checkout main && git pull --ff-only`）してローカル作業ブランチを削除する。これにより `main` の履歴は「1テーマ／1タスク = 1コミット」を保つ。
- **AI エージェントの制限**: トピックブランチの `git push` および PR 作成・CI 検証まではエージェントが自律実施してよいが、**`main` へのマージ（PR マージ含む）・`main` への直接 `git push`・履歴書き換え（`rebase` / `reset` / `amend` / force-push）**は、ユーザーの明示的な指示があるまでエージェントが自動で行わない。

### ドキュメント・作業履歴の同期ルール（コミット前 ＆ マージ後）
- **コミット・PR 提出前（Git 管理ファイル最新化）**: コード・設定の変更に関連する Git 管理ドキュメント（`docs/`、`docs/README.md`、`README.md`、`_agents/history/NNN-*.md`）を必ず最新状態へ更新し、**同一 PR のコミットに同梱**する。PR がマージされた時点で `main` 上の全ドキュメント・履歴が最新であることを保つ。
- **マージ完了後（`_agents/working/` のみ更新）**: PR マージおよびローカル `main` 同期が完了した際は、Git 管理ファイルを一切変更せず、ローカル専用の再開メモ **`_agents/working/handoff.md`**（`.gitignore` 対象）のみを更新する（マージ済み PR 番号・最新 `main` コミット SHA・完了サマリー・次回再開候補・ローカル確認メモ）。※ `_agents/working/` はローカル限定のため、別環境（Windows 11 実機等）にも必要な設計決定・実測値・残課題は必ずコミット前の `_agents/history/` と `docs/` へ記録すること。
- **セッション再開時**: ユーザーから「続きから」等の指示を受けた際は、まず `_agents/working/handoff.md`（存在する場合）と最新の `_agents/history/` を確認して現在地と次候補を把握する。

### コミット規約・Antigravity 起動
- コミットメッセージは Conventional Commits を使用する（例: `docs(landscape): ...`, `feat(gallery): ...`, `perf(gallery): ...`, `fix: ...`, `chore: ...`）。
- Antigravity CLI（`agy`）は必ず本リポジトリのルートディレクトリ（`SlintRust/`）で起動し、`AGENTS.md` と `_agents/skills/` が自動認識される状態で作業すること。
