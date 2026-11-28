# 003: Phase 3-1 / 3-2 の設計決定・実測結論・引き継ぎログ

- **記録日**: 2026-11-29
- **対象コミット**:
  - Phase 3-1: `225bf6f` (`perf(benchmark): complete Phase 3-1 profile/feature size optimization and renderer benchmarks`)
  - Phase 3-2: `feat/phase3-desktop-patterns`（`9c1efa6`, `f8c7e51` 等、Squash Merge 予定）

---

## 1. 運用ルールの正式化

- `_agents/working/merge-confirmation-rule.md` に一時記録していた **「`main` ブランチへのマージ前都度確認ルール」** を `AGENTS.md`（セクション 6）へ正式反映し、一時メモを削除した。
- あわせて、フェーズ完了や重要な設計決定（構成変更・ルール変更等）を行った際は必ず `_agents/history/` へ連番ログを残すルールを `AGENTS.md` へ明記した。

## 2. Phase 3-1（パフォーマンス最適化＆4 レンダラ比較）の設計決定と結論

1. **Cargo 最適化プロファイルの追加（ルート `Cargo.toml`）**:
   - 既定 `[profile.release]` はベースライン比較用に維持し、`[profile.release-thin]`（`lto = "thin"`, `strip = true`）と `[profile.release-small]`（`opt-level = "z"`, `lto = "fat"`, `codegen-units = 1`, `strip = true`, `panic = "abort"`）を追加した。
2. **最小サイズ比較クレート `experiments/size-bench` の新設**:
   - `apps/ui-gallery` の規模要因と Slint feature 要因を分離するため独立クレートを作成。
   - **結論**: `ui-gallery` は `release` **40.80 MiB** → `release-small` **15.53 MiB（-61.9%）**、`size-bench` 最小構成（`software-wayland-min`）は **9.87 MiB**。デスクトップ実用構成では `parley` / `fontique` / `icu_*` / `resvg` / `winit` が基盤となるため **10〜16 MiB** が現実的な基準値であることを定量解明した。
   - さらに `release-small` は `.text` の縮小により実機 RSS も約 **9 MiB** 削減する（`winit-femtovg`: 107.7 → 98.7 MiB、`winit-software`: 44.3 → 34.9 MiB）。
3. **4 レンダラ実機比較（Kubuntu 26.04 LTS / Wayland / Intel Iris Xe）**:
   - `winit-femtovg` / `winit-software` / `winit-femtovg-wgpu` / `winit-skia` すべてエラーゼロで起動確認済み（`skia-bindings 0.157.0` はプリビルド自動取得により `clang` / `cmake` / `ninja` 未導入でもネットワーク経由 1〜2 分でビルド可能）。
   - `apps/ui-gallery` に `--perf-probe` と `--bench-list` を追加し、10,000 件 `ListView` の仮想化効果（100 ステップスクロール平均 **5.80 ms/frame**、メモリ増分 **+3.1〜3.3 MiB**）を実証した。
   - 詳細ナレッジ: `docs/04-performance/binary-size-and-profile-optimization.md`, `docs/04-performance/renderer-and-runtime-benchmarks.md`。

## 3. Phase 3-2（実践デスクトップアプリ機能＆アーキテクチャ高度化）の設計決定

1. **ユーザー指示に基づく独立新規アプリ構成**:
   - ユーザーからの明示指示（*「この段階では Phase 2 のデモアプリとは別に新規で作成して」*）に従い、`apps/ui-gallery` には一切手を加えず、**2 層 Workspace 構成（`crates/app-core` + `apps/desktop-patterns`）** を新規作成した。
2. **採用した実践アーキテクチャパターン**:
   - **Slint 非依存コア分離（`crates/app-core`）**: `AppState` / `AppCommand` / `AppEvent` 単方向データフロー、`directories 6.0.0` + `serde` + `toml` による原子的保存（一時ファイル→`rename`）・破損フォールバック・`SLINTRUST_CONFIG_PATH` 環境変数分離、ウィンドウ論理サイズ（`scale_factor` 考慮・範囲サニタイズ・旧 TOML 後方互換）の永続化。
   - **Tokio 統合 & キャンセル安全**: 専用マルチスレッド `tokio::runtime::Runtime`（2 ワーカー）＋ `thread_local!` / `Weak<AppController>` による `!Send` 境界の安全なイベント配送、`watch` + `tokio::select! { biased; ... }` による即時キャンセル、および CPU/FS 重負荷を逃がす `tokio::task::spawn_blocking` フォルダ解析。
   - **ネイティブファイルダイアログ（`rfd 0.17.2`）**: `features = ["xdg-portal", "wayland", "common-controls-v6"]` と `slint/raw-window-handle-06` の組み合わせにより、`libgtk-3-dev` 不要で UI スレッドから `set_parent(&ui.window().window_handle())` を紐づけて Tokio へ渡す構成を確立。
   - **マルチウィンドウ・終了保護・UX**: メイン＋設定＋インスペクタ＋未保存終了確認ダイアログの 4 ウィンドウ管理、`CloseRequestResponse::KeepWindowShown` による未保存変更保護、`FocusScope` キーボードショートカット（`Ctrl+O` / `Ctrl+S` / `Ctrl+Shift+S` / `Ctrl+,` / `Ctrl+Q`）、`slint::Timer` による 300ms 入力デバウンス自動保存。
   - **実測コスト**: `desktop-patterns` は `release-small` で **13.10 MiB**（最小 `size-bench` 比 +0.93 MiB）、`winit-femtovg` 初回フレーム **117.6 ms** / RSS **99.3 MiB**、`winit-software` RSS **33.7 MiB**（`stderr` 0 行）。
   - 詳細ナレッジ: `docs/02-architecture/desktop-app-architecture-patterns.md`, `docs/05-platform/native-file-dialog-and-config-paths.md`。

## 4. 次フェーズへの引き継ぎ（未検証・今後候補）

- **Phase 3-3（UI/UX 深掘り & 対話実機確認）**:
  - Kubuntu 26.04 LTS（KDE Wayland）上での `rfd` KDE ファイルダイアログ実対話確認、HiDPI 分数スケーリング（125%/150%）、OS ダークモード自動追従、スクリーンリーダー（Orca / AccessKit）確認。
- **クロスプラットフォーム検証（Windows 11 実機）**:
  - `apps/ui-gallery`・`apps/desktop-patterns` の MSVC ビルド、MS-IME、Win32 `rfd` ダイアログ、`%APPDATA%` TOML 保存、4 レンダラ（OpenGL / DX12 WGPU / Skia D3D / Software）計測と OS 間差異の追記。
- **Phase 4（配布・パッケージング / 実アプリ開発）**:
  - AppImage / `.deb` / Windows MSI 等の配布形態整備、または本ナレッジベースを土台にした実アプリケーション開発への移行。
