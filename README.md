# SlintRust

**Slint + Rust** による軽快でグラフィカルなクロスプラットフォーム・デスクトップアプリ開発のためのナレッジベースおよび検証リポジトリです。

## 目的と重点テーマ

- **ターゲット環境**: Windows 11 / Linux（Kubuntu 26 LTS / KDE）
- **重点テーマ**:
  1. **パフォーマンスの最適化**（起動速度、メモリ使用量、バイナリサイズ、描画バックエンド、大量データ描画・アニメーション）
  2. **使いやすいグラフィカル UI**（操作感、日本語入力 IME / フォント描画、HiDPI、テーマ追従、アクセシビリティ、OS 間挙動差）
- **方針**: 一次情報（公式ドキュメント・GitHub リリース・実コード）と実機検証に基づき、机上調査と検証済み事実を明確に分けて知見を蓄積する。

## ロードマップ

- **Phase 1（完了）**: デスクトップ GUI 開発の全体像・主流手法との多角的な比較、Slint + Rust の位置づけ・強み・弱み・ライセンス整理
- **Phase 2（進行中）**: WinUI Gallery 風の基本 UI パーツ見本市アプリ（`apps/ui-gallery`）の構築と実機検証
- **Phase 3+**: パフォーマンス計測・最適化、レンダラ比較（FemtoVG / WGPU / Skia / Software）、実践デスクトップアプリ開発パターンへの高度化

## クイックスタート（`apps/ui-gallery`）

環境構築の詳細は [docs/05-platform/dev-environment-setup.md](docs/05-platform/dev-environment-setup.md) を参照してください。

```bash
# ユニットテスト
cargo test

# UI 見本市アプリの起動（既定: winit-femtovg）
cargo run -p ui-gallery

# ソフトウェアレンダラでの起動例（省メモリ比較用）
SLINT_BACKEND=winit-software cargo run --release -p ui-gallery
```

## ディレクトリ構成

```text
SlintRust/
├── AGENTS.md          # AI エージェント向け共通ルール（原則・ディレクトリ地図）
├── README.md          # 本ファイル（プロジェクト概要・クイックスタート・ライセンス注記）
├── LICENSE            # MIT License（本リポジトリのオリジナル部分）
├── Cargo.toml         # Cargo Workspace 定義
├── Cargo.lock         # 再現ビルド用ロックファイル
├── _agents/           # AI エージェント用のスキル・履歴・運用ナレッジ・作業場
│   ├── skills/        # オンデマンド手順書（Antigravity 自動認識）
│   ├── history/       # プロジェクト起点プロンプト・設計決定ログ
│   ├── knowledge/     # エージェント向け運用ノウハウ
│   └── working/       # 一時作業用（.gitignore 対象）
├── apps/
│   └── ui-gallery/    # Phase 2: Slint 1.19 全標準コンポーネント網羅・5 カテゴリ 10 ページの UI 見本市アプリ
└── docs/              # 公開用 Slint + Rust ナレッジベース（索引: docs/README.md）
```

ナレッジの一覧は [docs/README.md](docs/README.md) を参照してください。

## ライセンスと Slint のサードパーティ注記

### 本リポジトリのオリジナル部分
本リポジトリに含まれるオリジナルのドキュメント・設定・ソースコードは **[MIT License](LICENSE)** の下で公開しています。

### Slint フレームワークのライセンスについて
**Slint** 自体は独自の**トリプルライセンス**で提供されています。本リポジトリのコードを Slint とリンクしてビルド・配布する場合は、利用目的に応じて以下のいずれかの Slint ライセンス条件に従う必要があります。

1. **GNU GPLv3**（無料・OSS 向け／デスクトップ・モバイル・Web・組込み対応）
   - 配布する結合成果物全体が GPLv3 の条件に従う必要があります。
2. **Royalty-Free License**（無料・プロプライエタリなデスクトップ／モバイル／Web アプリ向け。組込みは除外）
   - アプリ内（`AboutSlint` ウィジェット等）またはダウンロードページ等での Slint 帰属表示（バッジ等）が条件となります。
3. **Commercial License**（有料・帰属表示不要・組込み対応）

最新の正確な条項は Slint 公式リポジトリのライセンス文書を必ず確認してください。
