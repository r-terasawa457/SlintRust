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
- **Phase 2（完了）**: WinUI Gallery 風の基本 UI パーツ見本市アプリ（`apps/ui-gallery`）の構築と Kubuntu 26.04 LTS 実機検証
- **Phase 3（完了）**: パフォーマンス計測・最適化、レンダラ比較（FemtoVG / WGPU / Skia / Software）、実践デスクトップアプリパターン（`apps/desktop-patterns`）、HiDPI・ダークモード・AccessKit/AT-SPI2 実機検証
- **Phase 4（完了）**: 拡張 UI コンポーネントギャップ分析＆実用 UI パターンカタログ、再利用 UI ライブラリ（`crates/ui-kit`）と統合ワークスペース型ショーケース（`apps/ui-showcase`）の構築・性能／視覚／全 7 セクション UI 自動操作検証
- **Phase 5（完了）**: 配布・パッケージング・クロス OS CI 検証（`slint::set_xdg_app_id`、`.desktop`/SVG アイコン、`dpkg-deb` / `AppDir` 実機ビルド＆サイズ計測、Windows `.ico`/VERSIONINFO & GitHub Actions クロス OS 自動配布）
- **Phase 6（完了）**: 実用デスクトップアプリ開発レディ基盤の完成（`crates/desktop-integration` 新設・Slint 1.19 標準 `SystemTrayIcon`・二重起動防止 IPC・クリップボード・OS 通知＋Toast フォールバック・純 Rust `RealtimePlotEngine`・WGPU 30 シェーダ埋込み・`@tr` バンドル翻訳 i18n・実用スターター `apps/app-starter`）
- **Phase 7（完了）**: 異なる 3 カテゴリの複雑な実用デスクトップアプリ実装（`apps/log-workbench`・`apps/md-studio`・`apps/data-studio`）＋共通基盤拡張（`FileChangeDetector`・`DynamicDataGrid`）＋実戦で直面した Slint 1.19 + Rust の壁・回避パターン・Kubuntu 26.04 LTS 実測ベンチマークの体系化
- **Phase 8（完了）**: 超高難度 3 領域デスクトップアプリ実装（`apps/omni-viewer` 総合 PDF/画像/Markdown/動画ビュアー、`apps/office-suite` 統合 Writer/Calc/Slides＋XLSX/PDF、`apps/video-studio` ノンリニア動画エディタ＋CPU RGBA8/WGPU 30/GIF・PNG・WAV 出力）＋`ByteBudgetLruCache`・`TimelineState`・メディア UI 部品追加
- **Stage 1〜3（完了）**: 全 6 実用アプリ＋共有基盤の操作系不具合総点検・実イベント E2E テスト（170 テスト）・実利用 UX レビュー・P0/P1 本格強化（PR #6〜#11）および Kubuntu 26.04 LTS Wayland 実機再計測（`office-suite` +53.5% FPS・`video-studio` WGPU 30 CPU 負荷 193 倍低減）・全 22 枚 `--snapshot` 視覚監査・ナレッジ還元を完了
- **P2 横断基盤（完了）**: `crates/ui-kit` 全 39 `.slint` ファイルの `UiI18n` 日英完全対応（ハードコード日本語 0 件）・統一二重ストローク `FocusRing`・キーボード操作・AccessKit/AT-SPI2 アクセシビリティ監査および全 8 アプリ同期配線・自動テスト（172/172 PASS）を完了
- **次のステップ**: Windows 11 実機検証（MS-IME・Win32 トレイ/通知・HiDPI・レンダラ計測・ナレーター・NSIS/MSI パッケージング）または実用アプリ別の P2 機能拡張

## クイックスタート

環境構築の詳細は [docs/05-platform/dev-environment-setup.md](docs/05-platform/dev-environment-setup.md) を参照してください。

```bash
# ユニットテスト
cargo test --workspace

# UI 見本市アプリの起動（既定: winit-femtovg）
cargo run -p ui-gallery

# 実践デスクトップアプリパターン（Phase 3-2: Tokio / rfd / 設定永続化 / マルチウィンドウ）
cargo run -p desktop-patterns

# 拡張 UI キット＆統合ワークスペース型ショーケース（Phase 4-2: 30+ 拡張 UI コンポーネント）
cargo run -p ui-showcase

# 実用アプリ開発スターター基盤（Phase 6: i18n / SystemTrayIcon / OS 連携 / 60 FPS グラフ / WGPU 30）
cargo run -p app-starter
cargo run -p app-starter -- --bench
cargo run -p app-starter --features wgpu-embed

# Phase 7 実用デスクトップアプリ 3 本（起動 & ヘッドレスベンチマーク）
cargo run -p log-workbench            # リアルタイムログ＆JSONL テレメトリワークベンチ
cargo run -p log-workbench -- --bench
cargo run -p md-studio                # ローカルファースト Markdown ナレッジスタジオ
cargo run -p md-studio -- --bench
cargo run -p data-studio              # ローカル SQLite / CSV / JSON データスタジオ（動的 N 列 DataGrid）
cargo run -p data-studio -- --bench

# Phase 8 超高難度実用デスクトップアプリ 3 本（起動 & ヘッドレスベンチマーク）
cargo run -p omni-viewer              # 総合ドキュメント＆メディアビュアー（PDF / 画像 / Markdown / 動画）
cargo run -p omni-viewer -- --bench
cargo run -p office-suite             # 統合オフィススイート（Writer / Calc / Slides + XLSX / PDF）
cargo run -p office-suite -- --bench
cargo run -p video-studio             # ノンリニア動画エディタ（マルチトラック + CPU RGBA8 / WGPU 30）
cargo run -p video-studio -- --bench
cargo run -p video-studio --features wgpu-preview

# ソフトウェアレンダラでの起動例（省メモリ比較用）
SLINT_BACKEND=winit-software cargo run --profile release-small -p ui-gallery

# 100 / 1,000 / 10,000 件 ListView ヘッドレスベンチマーク
cargo run --release -p ui-gallery -- --bench-list

# ui-showcase 10k TreeView / 10k DataGrid / 100k LogViewer / HSV / Diff ベンチマーク
cargo run --profile release-thin -p ui-showcase -- --bench

# 実機起動時間・RSS プローブ計測（2 秒後に自動終了）
SLINT_BACKEND=winit-femtovg cargo run --release -p ui-gallery -- --perf-probe --auto-exit-ms 2000
```

## ディレクトリ構成

```text
SlintRust/
├── AGENTS.md          # AI エージェント向け共通ルール（原則・ディレクトリ地図）
├── README.md          # 本ファイル（プロジェクト概要・クイックスタート・ライセンス注記）
├── LICENSE            # MIT License（本リポジトリのオリジナル部分）
├── Cargo.toml         # Cargo Workspace 定義・最適化プロファイル（release-thin / release-small）
├── Cargo.lock         # 再現ビルド用ロックファイル
├── _agents/           # AI エージェント用のスキル・履歴・運用ナレッジ・作業場
│   ├── skills/        # オンデマンド手順書（Antigravity 自動認識）
│   ├── history/       # プロジェクト起点プロンプト・設計決定ログ
│   ├── knowledge/     # エージェント向け運用ノウハウ
│   └── working/       # 一時作業用（.gitignore 対象）
├── crates/
│   ├── app-core/            # Phase 3-2/6: Slint 非依存ドメイン・AppState・TOML 永続化・Tokio 非同期タスク層
│   ├── desktop-integration/ # Phase 6: 二重起動防止 IPC・クリップボード・OS 通知・トレイアセット・診断ログ
│   └── ui-kit/              # Phase 4-2/6: 外部依存ゼロの純 Rust コアモデル＆再利用 .slint コンポーネント（30+ 種・RealtimePlot）
├── apps/
│   ├── ui-gallery/          # Phase 2/3-1: Slint 1.19 全標準コンポーネント網羅 UI 見本市 & 性能計測フック
│   ├── desktop-patterns/    # Phase 3-2: Tokio / rfd / 設定永続化 / マルチウィンドウ実践リファレンスアプリ
│   ├── ui-showcase/         # Phase 4-2: crates/ui-kit を統合した 7 セクション実用 UI ショーケース＆ベンチマーク
│   ├── app-starter/         # Phase 6: 複製してすぐ開発を始められる実用アプリスターター（i18n / Tray / OS 連携 / WGPU 30）
│   ├── log-workbench/       # Phase 7: リアルタイムログ＆JSONL テレメトリ監視ワークベンチ（非同期 Regex / 増分 tail / 60 FPS グラフ）
│   ├── md-studio/           # Phase 7: ローカルファースト Markdown ナレッジスタジオ（pulldown-cmark ブロック Preview / バックリンク / IME 保護）
│   ├── data-studio/         # Phase 7: ローカル SQLite / CSV / JSON データスタジオ（動的 N 列 DynamicDataGrid / Lazy Model / SQL 中断）
│   ├── omni-viewer/         # Phase 8: 総合ドキュメント＆メディアビュアー（hayro PDF / image / Markdown / 動画 / ByteBudgetLruCache）
│   ├── office-suite/        # Phase 8: 統合オフィススイート（Writer 構造化文書 / Calc 数式グラフ＆XLSX / Slides 自由配置キャンバス＆PDF）
│   └── video-studio/        # Phase 8: ノンリニア動画エディタ（マルチトラック・タイムライン / CPU RGBA8 ＆ WGPU 30 / GIF・PNG・WAV 出力）
├── experiments/
│   └── size-bench/    # Phase 3-1: Cargo プロファイル・feature 削減による最小サイズ検証アプリ
├── packaging/         # Phase 5: Linux .desktop / SVG アイコン / .deb・AppDir ビルドスクリプト / cargo-packager 設定
├── .github/workflows/ # Phase 5: Ubuntu 22.04 glibc ベースライン & Windows MSVC クロス OS CI/リリース定義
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
