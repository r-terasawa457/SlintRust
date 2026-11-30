# 012: Phase 6 実用デスクトップアプリ開発レディ基盤の完成（OS 連携・リアルタイム描画・WGPU 30・i18n・スターター基盤）

- **記録日**: 2026-11-30
- **位置づけ**: Phase 5 完了後の次期候補 4 テーマ（UX 改善クイックウィン・実務 OS 周辺機能・カスタム描画/WGPU 30・i18n ＆ 実用アプリスターター基盤）を 1 本のトピックブランチで自律統合し、「テンプレートを複製して即座に実用アプリ開発を開始できる段階」へ到達した記録（Windows 11 実機検証は後続フェーズ）。
- **関連ブランチ**: `feat/production-app-foundation`

---

## 1. 一次情報確認から得られた主要設計判断

1. **システムトレイは Slint 1.19 標準の `SystemTrayIcon` を採用**:
   - `slint-1.19.1` の `default` feature に `system-tray` が標準搭載されており、Linux は純 Rust の `ksni`（D-Bus StatusNotifierItem、GTK3 不要、KDE Plasma 6 Wayland ネイティブ）、Windows は Win32 `Shell_NotifyIconW` を追加クレートゼロで内蔵していることを一次ソース（`i-slint-core-1.19.1/items/system_tray.rs`）で確認。
   - ヘッドレス CI / `--bench` で `keepalive` ハングを避けるため、`.slint` 側で `visible` 既定値を `false` とし通常 GUI 起動時のみ有効化する設計を採用。
2. **シングルインスタンス IPC は `std` のみでクロス OS 実装（追加依存ゼロ）**:
   - Linux は `$XDG_RUNTIME_DIR` の `UnixListener`、Windows は `%LOCALAPPDATA%` の endpoint ファイル（ポート＋128bit 認証トークン）＋ `127.0.0.1:0` `TcpListener`。stale socket/endpoint 自動回収と起動引数転送まで実装。
3. **クリップボード・OS 通知は純 Rust 構成＋テスト用 DI モック分離**:
   - `arboard 3.7`（Linux 限定で `wayland-data-control` feature 有効化 → X11/Wayland 両対応かつ追加 C ライブラリ不要）。
   - `notify-rust 4.19`（`urgency` 等の Unix 限定 API は `#[cfg(all(unix, not(target_os = "macos")))]` でガード）＋失敗時は `NotifyOutcome::FallbackRequired` で `ui-kit` の `ToastOverlay` へ自動フォールバック。
4. **多言語対応は Slint 1.19 `with_bundled_translations` ＋ `DefaultTranslationContext::None`**:
   - ドメイン名は `CARGO_PKG_NAME`（`app-starter.po`）と一致させ、`Window::new()` 後に `slint::select_bundled_translation("ja" | "en")` を呼ぶことで再起動なしの即時言語切替を実現。
5. **カスタム描画は CPU `RealtimePlotEngine`（全レンダラ）＋オプショナル `wgpu-embed`（`slint::wgpu_30`）の二段構え**:
   - `crates/ui-kit` の依存ゼロ設計を維持しつつ、純 Rust RGBA8 ラスタライザを実装。WGPU 30 カスタム WGSL シェーダ埋込みは feature flag で opt-in とし、デフォルトバイナリの軽量性を維持。

---

## 2. 実装した成果物

1. **既存 UI UX ＆ A11y 改善 (`3d74b48`)**:
   - `ReorderableList`: ドロップ先挿入ライン（「ここに挿入」アクセントバー＋ドット）・ドラッグ元ゴースト化・ネイティブ `DragArea.drag-image` バインド。
   - `KanbanBoard`: ドロップ先レーンの「ここにドロップ」ゴーストプレビューカード・ネイティブ `drag-image` バインド。
   - `apps/ui-showcase`: 右 Inspector の 3 つの `Switch` に `accessible-label` 付与＋自動テスト `ui_09_inspector_switches_have_accessible_labels` 追加。
2. **`crates/desktop-integration` 新設 (`140fede`)**:
   - `single_instance.rs`, `clipboard.rs`, `notifications.rs`, `tray_assets.rs`, `diagnostics.rs`（全 7 単体テスト合格・clippy 警告ゼロ）。
3. **`crates/ui-kit` リアルタイム 2D 描画エンジン追加 (`c306e58`)**:
   - `realtime_plot.rs` + `ui/charts/realtime_plot.slint`（`RealtimePlotCanvas`）。
4. **`apps/app-starter` 実用スターターアプリ新設 (`d4dbaaa`)**:
   - `app-core`（後方互換な `language` / `minimize_to_tray` 追加）+ `ui-kit` + `desktop-integration` + `@tr` 日英バンドル翻訳 + `SystemTrayIcon` + `RealtimePlotCanvas` + オプション `wgpu-embed`（WGPU 30 WGSL シェーダ埋込み）+ `AboutSlint` ライセンス帰属表示 + 自動 UI テスト 3 本。
5. **CI 拡張 ＆ ドキュメント同期**:
   - `.github/workflows/ci.yml`: Linux / Windows 両ジョブの `clippy` 対象に `app-core` / `desktop-integration` / `app-starter` を追加し、`app-starter --bench` を追加実行。
   - 新規ドキュメント 3 本: `docs/05-platform/desktop-os-integration.md`, `docs/04-performance/custom-rendering-and-wgpu.md`, `docs/03-ui-ux/i18n-and-app-starter-guide.md`。
   - 既存更新: `docs/03-ui-ux/phase4-showcase-verification.md`, `docs/README.md`, `docs/references/sources.md`, `README.md`。

---

## 3. Kubuntu 26.04 LTS 実機検証・計測サマリー

| 項目 | 実測値 |
| :--- | :--- |
| `app-starter` (`release-thin` 通常版) バイナリサイズ | **`26.41 MiB`** (`27,696,088 B`) |
| `app-starter` (`release-thin --features wgpu-embed`) バイナリサイズ | **`32.53 MiB`** (`34,106,592 B`, `+6.11 MiB`) |
| CPU `RealtimePlotEngine` (640×210, 2 系列, 300 点) | **`1.178 ms/frame`**（理論 `849.1 FPS`） |
| CPU `RealtimePlotEngine` (640×210, 2 系列, 1,000 点) | **`1.376 ms/frame`**（理論 `726.7 FPS`） |
| 実機 GUI プローブ（通常版 `winit-femtovg`, 60 frames） | **`57.78 FPS`** / `step_avg 1.880 ms` / P95 `3.785 ms` / `VmRSS 107.8 MiB` |
| 実機 GUI プローブ（`wgpu-embed` WGPU 30 + CPU 並列, 60 frames） | **`56.75 FPS`** / `step_avg 1.799 ms` / P95 `3.774 ms` / `VmRSS 127.7 MiB` |
| シングルインスタンス 2 プロセス実機転送 | Secondary 即終了（`forwarded=true`）→ Primary が `args=["--open", "demo.md"]` 受信 |

---

## 4. 持ち越し（後続フェーズ）

- **Windows 11 実機検証**: `ui-showcase` / `app-starter` の実機起動、Win32 `SystemTrayIcon`、WinRT Toast 通知、`arboard` クリップボード、DX12/Vulkan WGPU 30 テクスチャ埋込み、MS-IME、HiDPI、Windows UIA/ナレーター、NSIS/MSI パッケージング検証（Windows MSVC ビルド・テスト・clippy・`--bench` は GitHub Actions CI で自動合格済み）。
- **実用アプリ本体の企画・実装**: `apps/app-starter` を複製して具体的なターゲットアプリケーションの開発を開始可能。
