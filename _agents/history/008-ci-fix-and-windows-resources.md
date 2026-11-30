# 008: GitHub Actions クロス OS CI 修正 ＆ Windows リソース整備

- **記録日**: 2026-11-30
- **位置づけ**: Phase 5 直後の初回 GitHub Actions クロス OS CI（Run `#46351234550`）の調査・修正および Windows `.exe` アイコン／バージョンリソース整備の記録。
- **関連ブランチ**: `chore/ci-and-windows-resources`

---

## 1. 初回 CI 実行（Run `#46351234550`, `main` `f2ed9c3`）の調査結果

- **Windows (`windows-latest`, MSVC x86_64)**: **PASS（6m43s）** — 全 51 テスト（`app-core` 10 + `ui-gallery` 9 + `ui-kit` 24 + `ui-showcase` 8、7 セクション UI 自動操作テスト含む）および `cargo clippy` が初回から成功。
- **Linux (`ubuntu-22.04`)**: **FAIL（47s）** — `desktop-file-validate packaging/linux/dev.slintrust.ui-showcase.desktop` が `error: value "1.5" for key "Version" in group "Desktop Entry" is not a known version` で失敗（Ubuntu 22.04 の `desktop-file-utils` 0.26 は `Version=1.5` を未認識）。
- **警告**: `actions/checkout@v4`（および `actions/upload-artifact@v4`）に対して Node.js 20 廃止警告が発生。

---

## 2. 実施した修正・整備内容

1. **Linux `.desktop` 互換性修正**:
   - `packaging/linux/dev.slintrust.ui-showcase.desktop` の `Version=1.5` を `Version=1.0` へ変更（使用キーはすべて Spec 1.0 準拠）。
2. **Windows マルチ解像度 `.ico` ＆ 256px PNG 資産生成**:
   - `packaging/windows/generate-icon.py` を新規作成し、`QT_QPA_PLATFORM=offscreen ksvgtopng5` ＋ Pillow により `packaging/linux/dev.slintrust.ui-showcase.svg` から 7 解像度（16/24/32/48/64/128/256px）を格納した `packaging/windows/dev.slintrust.ui-showcase.ico`（23,501 B）と `packaging/windows/dev.slintrust.ui-showcase.png`（11,289 B）を生成。
   - `packaging/packager.toml` の `icons` へ `.ico` と `.png` を追加。
3. **`apps/ui-showcase` Windows リソース ＆ ウィンドウアイコン対応**:
   - `apps/ui-showcase/Cargo.toml`: `[target.'cfg(windows)'.build-dependencies]` へ `winresource = "0.1"`（`0.1.34` ロック）、オプトイン `windows-gui-subsystem` feature を追加。
   - `apps/ui-showcase/build.rs`: `#[cfg(windows)]` で `.ico` と `ProductName` / `FileDescription` / `LegalCopyright` / `OriginalFilename` / `InternalName` を埋め込み。
   - `apps/ui-showcase/src/main.rs`: `#![cfg_attr(all(not(debug_assertions), feature = "windows-gui-subsystem"), windows_subsystem = "windows")]` を追加し、開発・`--bench` 出力と純 GUI 配布を両立。
   - `apps/ui-showcase/ui/main.slint`: `Window.icon` に `@image-url("../../../packaging/windows/dev.slintrust.ui-showcase.png")` を設定。
4. **GitHub Actions CI 強化（`.github/workflows/ci.yml`）**:
   - `actions/checkout@v7`・`actions/upload-artifact@v7` へ更新（Node 24 対応）。
   - `windows-check` へ `cargo build -p ui-showcase` 後の PowerShell `VersionInfo` 自動アサートと `ui-showcase.exe --bench` スモーク確認を追加。リリースビルドは `--features windows-gui-subsystem` 付き＋`VersionInfo` 検証へ更新。
5. **ナレッジベース更新**:
   - `docs/05-platform/packaging-and-distribution.md` および `docs/references/sources.md` へ上記実績・設計知見を反映。

---

## 3. ローカル検証結果（Kubuntu 26.04 LTS）

- `desktop-file-validate packaging/linux/dev.slintrust.ui-showcase.desktop`: PASS（エラー・警告 0 件）
- `cargo test --workspace`: **51 / 51 PASS**
- `cargo clippy -p ui-kit -p ui-showcase --all-targets -- -D warnings`: PASS（警告 0 件）
- `cargo check --workspace --all-targets`: PASS
- `cargo run -p ui-showcase -- --bench`: PASS
