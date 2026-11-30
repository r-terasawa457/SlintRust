---
title: "Slint + Rust デスクトップアプリの配布・パッケージング・クロス OS CI（Linux 実機検証済 / Windows 11 設計）"
status: verified
last_updated: "2026-11-30"
slint_version: "1.19.1"
platforms: ["linux-kubuntu-26", "windows-11"]
tags: ["platform", "packaging", "distribution", "ci", "deb", "appimage", "windows", "license"]
---

# Slint + Rust デスクトップアプリの配布・パッケージング・クロス OS CI

本記事では、Slint `1.19.1` + Rust で構築したデスクトップアプリ（`apps/ui-showcase`）を対象に、**Kubuntu 26.04 LTS（Linux）での実機パッケージング・依存解析・サイズ計測**と、**Windows 11（一次情報ベース・実機未検証）向け配布設計・GitHub Actions クロス OS CI** を整理する。

---

## 1. Linux（Kubuntu 26.04 LTS）実機検証済みの配布知見

### 1.1 ELF 直接依存（`NEEDED`）とランタイム `dlopen` 依存の落とし穴

`target/release-thin/ui-showcase` に対して `objdump -p` / `ldd` を実行した実測結果は以下の通り。

```text
NEEDED  libfontconfig.so.1
NEEDED  libgcc_s.so.1
NEEDED  libm.so.6
NEEDED  libc.so.6
NEEDED  ld-linux-x86-64.so.2
```

- **重要な注意点**: `winit` / `glutin` / `wgpu` / `skia` / `xkbcommon` の多くは、リンク時ではなく**実行時に `dlopen` で動的ロード**される。そのため `ldd` や `dpkg-shlibdeps` だけに頼ると、`libxkbcommon0`・`libwayland-client0` / `libx11-6`・`libegl1` / `libgl1` / `libvulkan1`・`xdg-desktop-portal`（`rfd` 用）が `.deb` の `Depends` から欠落する。
- `packaging/linux/build-deb.sh` では、ELF 直接依存と `dlopen` ランタイム依存の両方を `DEBIAN/control` に明示している:
  - `Depends: libc6, libfontconfig1, libgcc-s1, libxkbcommon0, libwayland-client0 | libx11-6, libegl1 | libgl1 | libvulkan1`
  - `Recommends: xdg-desktop-portal`

### 1.2 Kubuntu 26.04 LTS ビルドの `GLIBC` 下限問題（ポータビリティ対策）

Kubuntu 26.04 LTS 上でビルドした `ui-showcase` のシンボルバージョン（`objdump -p`）を検査したところ、以下のバージョン要求が確認された。

- `libc.so.6`: 最大 **`GLIBC_2.39`**
- `libm.so.6`: 最大 **`GLIBC_2.43`**

したがって、**Ubuntu/Kubuntu 26.04 実機でビルドした ELF バイナリは、Ubuntu 24.04（glibc 2.39）や Ubuntu 22.04（glibc 2.35）・Debian 12（glibc 2.36）では起動できない**。

- **推奨対策**:
  1. **GitHub Actions では `ubuntu-22.04` ランナーでリリースバイナリ／`.deb`／AppImage をビルド**する（`.github/workflows/ci.yml` に採用済み）。これにより Ubuntu 22.04 / 24.04 / 26.04 以降で広く動作する。
  2. ローカルから古い glibc 向けにビルドする場合は `cargo-zigbuild`（例: `--target x86_64-unknown-linux-gnu.2.31`）を併用する。

### 1.3 Wayland `app_id`（`slint::set_xdg_app_id`）と `.desktop` / アイコン統合

KDE Plasma（Wayland）や GNOME でタスクバー・アプリランチャーのアイコンを正しく紐づけるには、ウィンドウの Wayland `app_id` と `.desktop` ファイルのベース名・`StartupWMClass`・`Icon` を一致させる必要がある。

- **Slint `1.19.1` 一次コードで確認した呼び出し順の注意点**（`i-slint-core-1.19.1/api.rs`）:
  - `slint::set_xdg_app_id("dev.slintrust.ui-showcase")` は内部で `with_existing_context(...)` を呼ぶ。
  - そのため **`ShowcaseWindow::new()?` の前**に呼ぶと `Err(PlatformError::NoPlatform)` になる。
  - 正しい順序は **`ShowcaseWindow::new()?` の直後、かつ `ui.run()?` / `ui.show()?` の直前**である（`apps/ui-showcase/src/main.rs` へ組み込み済み、`ui_tests::ui_08_xdg_app_id_sets_cleanly` で自動検証済み）。
- **配置済みデスクトップ統合資産**:
  - `packaging/linux/dev.slintrust.ui-showcase.desktop`（`desktop-file-validate` にてエラー・警告 0 件確認済み）
  - `packaging/linux/dev.slintrust.ui-showcase.svg`（`/usr/share/icons/hicolor/scalable/apps/` 配置用オリジナル SVG アイコン）

### 1.4 `.deb` / `AppDir` / `.tar.gz` 実機生成・サイズ実測（Kubuntu 26.04 LTS）

`packaging/linux/build-deb.sh`（システム標準の `dpkg-deb` のみ使用・追加ツール不要）および `packaging/linux/build-appdir.sh` を用いて、`_agents/working/dist/` へ実機生成した結果は以下の通り。

| プロファイル | 生 ELF バイナリ | `.deb`（Ubuntu 26.04 既定 zstd） | `.tar.gz`（gzip） | 圧縮率（生 → `.deb`） |
| :--- | ---: | ---: | ---: | ---: |
| `release-thin`（`lto="thin"`, `strip=true`） | `30.73 MiB` (`32,227,584 B`) | **`9.43 MiB`** (`9,886,904 B`) | `12.75 MiB` (`13,368,636 B`) | **-69.3%** |
| `release-small`（`opt-level="z"`, `lto="fat"`, `codegen-units=1`, `panic="abort"`, `strip=true`） | **`15.26 MiB`** (`15,996,472 B`) | **`5.82 MiB`** (`6,099,344 B`) | `7.11 MiB` (`7,453,599 B`) | **-61.9%** |

- **実機動作検証結果**:
  - `dpkg-deb --info` / `dpkg-deb --contents`: `root/root` 所有・`0755`/`0644` 権限・`.desktop` / SVG アイコン / `copyright` 同梱を確認。
  - **実機で検出した `umask` の罠**: コンテナや `umask 000` 環境では `DEBIAN` ディレクトリが `0777` になり `dpkg-deb` がエラー終了するため、`build-deb.sh` 内で `chmod 0755` を明示適用して対策済み。
  - `dpkg-deb -x` 展開後の `usr/bin/ui-showcase --bench` および `ui-showcase-release-thin.AppDir/AppRun --bench` のいずれも正常完了を確認（10k DataGrid ファセット検索＋ソート `0.26 ms`、100k Log ERROR フィルタ `0.50 ms`）。
  - 30 種以上の拡張 UI と複数描画バックエンドを備えたデスクトップアプリが **`.deb` わずか `5.82 MiB`（`release-small`）** に収まる点は、Electron（100〜200 MB 級）に対する Slint + Rust の圧倒的な配布優位性となる。

---

## 2. Windows 11 配布・パッケージング設計（一次情報調査済・実機未検証）

以下は Slint 公式ドキュメントおよび `cargo-packager` / `cargo-wix` 公式仕様に基づく整理であり、**Windows 11 実機での生成・インストール検証は未実施**である。

### 2.1 配布方式の比較

| 方式 | 主なツール | 特徴・推奨ユースケース |
| :--- | :--- | :--- |
| **NSIS インストーラー（`.exe`）** | `cargo-packager`（`packaging/packager.toml`） | 軽量・日本語 UI 対応・ユーザー単位インストール（管理者権限不要 `currentUser`）が容易。個人・一般配布の第一候補。 |
| **WiX MSI インストーラー（`.msi`）** | `cargo-packager` / `cargo-wix` | 企業内配布・グループポリシー（GPO / Intune）展開向け。`SignTool` 連携による電子署名対応。 |
| **MSIX バンドル** | `AppxManifest.xml` + `makeappx` | Microsoft Store 配布向け。`<Identity>` と各種サイズ（16/24/32/48/256px）ロゴ資産を宣言。 |
| **ポータブル ZIP** | GitHub Actions `Compress-Archive` | インストール不要の検証・開発者向け配布（`.github/workflows/ci.yml` に組み込み済み）。 |

### 2.2 Windows 固有の実務注意点
- **WebView2 / ランタイム不要**: Slint + Rust（MSVC リリースビルド）は Electron の Chromium や Tauri の WebView2 に依存せず、単一 `.exe` で起動できる（静的 CRT を選ばない場合は標準的な Visual C++ 再頒布可能ランタイムに依存）。
- **`.exe` アイコン・バージョンリソース埋込み（実装済み）**: Rust 既定のビルドでは `.exe` にアイコンや製品メタデータが埋め込まれない。本リポジトリの `apps/ui-showcase` では以下を実装済みである:
  - **マルチ解像度 `.ico` 生成スクリプト**: `packaging/windows/generate-icon.py` により、`packaging/linux/dev.slintrust.ui-showcase.svg` から `ksvgtopng5`（`QT_QPA_PLATFORM=offscreen`）＋ Pillow で 7 解像度（`16 / 24 / 32 / 48 / 64 / 128 / 256px`）を格納した `packaging/windows/dev.slintrust.ui-showcase.ico`（23.5 KB）と 256px PNG（`packaging/windows/dev.slintrust.ui-showcase.png`, 11.3 KB）を再現可能に生成。
  - **`winresource` による自動埋込み**: `apps/ui-showcase/Cargo.toml` の `[target.'cfg(windows)'.build-dependencies]` に `winresource = "0.1"` を追加し（Linux ネイティブビルド時は依存・ビルド時間に影響ゼロ）、`apps/ui-showcase/build.rs` の `#[cfg(windows)]` ブロックから `.ico` および `ProductName` / `FileDescription` / `LegalCopyright` / `OriginalFilename` / `InternalName` を埋め込む。
  - **Slint `Window.icon` 設定**: `apps/ui-showcase/ui/main.slint` に `icon: @image-url("../../../packaging/windows/dev.slintrust.ui-showcase.png");` を設定し、開発時実行や X11 環境でもウィンドウアイコンを表示可能にした。
- **Windows コンソールウィンドウ抑制と CLI サブコマンドの両立（実装済み）**:
  - 純 GUI アプリとして配布する際は `#![windows_subsystem = "windows"]` で起動時の黒いコンソール窓を抑制するのが定石だが、有効化すると `--bench` 等の標準出力が親ターミナルへ出力されなくなる。
  - そこで `apps/ui-showcase` ではオプトイン Cargo feature `windows-gui-subsystem` を用意し、`#![cfg_attr(all(not(debug_assertions), feature = "windows-gui-subsystem"), windows_subsystem = "windows")]` とした。開発・ベンチ計測時はデフォルトで stdout 出力を維持しつつ、CI の Windows リリースビルド時のみ `--features windows-gui-subsystem` を有効化する設計としている。
- **SmartScreen 警告とコード署名**: 未署名の `.exe` / `.msi` は Windows Defender SmartScreen の警告が出るため、一般公開配布では EV / 信頼済み証明書（Trusted Signing 等）による署名を検討する。

---

## 3. クロス OS CI / リリース自動化設計（`.github/workflows/ci.yml`）

リポジトリへ [.github/workflows/ci.yml](../../.github/workflows/ci.yml) と `cargo-packager` リファレンス設定 [packaging/packager.toml](../../packaging/packager.toml) を追加した。

### 3.1 初回 CI 実行（Run `#46351234550`）の実測結果と教訓
- **Windows (`windows-latest`, MSVC x86_64)**: **初回から全 51 テスト PASS ＋ `clippy` 通過（6m43s）**。`i-slint-backend-testing` による全 7 セクション UI 自動操作テスト（`ui_01`〜`ui_08`）も Windows CI 上で問題なく完走することを確認した。
- **Linux (`ubuntu-22.04`) で検出した `.desktop` バージョン互換性の罠**:
  - Kubuntu 26.04 の新しい `desktop-file-utils` では `Version=1.5` がエラーゼロで通ったが、`ubuntu-22.04` の `desktop-file-utils`（0.26）では `error: value "1.5" for key "Version" in group "Desktop Entry" is not a known version` となり CI が失敗した。
  - 使用キーはすべて Desktop Entry Specification 1.0 準拠のため、**`Version=1.0` に統一**することで Ubuntu 22.04 / 24.04 / 26.04 全環境でエラー・警告ゼロになることを確認した。
- **GitHub Actions Node.js 20 廃止警告への対応**:
  - `actions/checkout@v4` / `actions/upload-artifact@v4` で Node.js 20 廃止警告が出ていたため、Node.js 24 対応の `actions/checkout@v7`・`actions/upload-artifact@v7` へ更新した。

### 3.2 ワークフロー構成
- **通常 Push / PR 時**:
  - `ubuntu-22.04`（ポータブル glibc ベースライン）: `desktop-file-validate` + `cargo test --workspace`（全 7 セクション UI 自動操作テスト含む）+ `cargo clippy`
  - `windows-latest`: `cargo test --workspace` + `cargo clippy` + `cargo build -p ui-showcase` 後の PowerShell `VersionInfo` 自動アサート（`ProductName` / `OriginalFilename` 埋込み検証）＋ `ui-showcase.exe --bench` スモーク実行
- **`v*` タグ Push / 手動 `workflow_dispatch` 時**:
  - Linux: `release-thin` ビルド → `.deb` / `AppDir` / `.tar.gz` 生成・アーティファクト公開
  - Windows: `release-thin` + `--features windows-gui-subsystem` ビルド → `VersionInfo` 検証 → `.zip` 生成・アーティファクト公開（必要に応じて `cargo-packager` で NSIS/MSI へ拡張可能）

### 3.3 クロス OS CI グリーン化 ＆ `workflow_dispatch` リリース成果物実測

- **通常 Push CI（Run `#46386280608`）**: Linux（`ubuntu-22.04`, 5m37s）・Windows（`windows-latest`, 6m8s）ともに警告 0 件で全 PASS。Windows CI 上で `winresource` による `ProductName` / `FileDescription` / `FileVersion` / `OriginalFilename` 埋込みおよび `ui-showcase.exe --bench` を自動検証済み。
- **リリース成果物生成テスト（`workflow_dispatch`, Run `#46396596408`）**: Linux（7m27s）・Windows（9m7s）ともに全 PASS し、以下のアーティファクトを自動生成・ダウンロード実測した:

| ターゲット / アーティファクト | 構成 | 生バイナリサイズ | パッケージサイズ | `GLIBC` 最大要求シンボル |
| :--- | :--- | ---: | ---: | :--- |
| **Linux (`ubuntu-22.04` CI)** `.deb` | `release-thin` | `30.74 MiB` (`32,237,832 B`) | **`9.55 MiB`** (`10,018,798 B`) | `libc`: **`GLIBC_2.34`** / `libm`: **`GLIBC_2.35`** |
| **Linux (`ubuntu-22.04` CI)** `.tar.gz` | `release-thin` | `30.74 MiB` | `12.76 MiB` (`13,379,133 B`) | 同上 |
| **Windows (`windows-latest` CI)** `.zip` | `release-thin` + `windows-gui-subsystem` + `.ico`/`VERSIONINFO` | **`24.01 MiB`** (`25,171,968 B`) | **`9.94 MiB`** (`10,420,950 B`) | —（MSVC x86_64） |

- **Kubuntu 26.04 ビルドとの `GLIBC` 下限対比と前方互換実証**:
  - Kubuntu 26.04 ローカルビルドは `GLIBC_2.39` / `GLIBC_2.43` を要求するのに対し、`ubuntu-22.04` CI 生成 `.deb` は **`GLIBC_2.34` / `GLIBC_2.35`** に収まることを `objdump -p` で一次確認した（Ubuntu 22.04 / 24.04 / 26.04 LTS および Debian 12 以降で広く動作）。
  - さらに `ubuntu-22.04` CI 生成 `.deb` を展開した `ui-showcase` を Kubuntu 26.04 LTS 実機上で実行し、`--bench` が前方互換で正常完走（10k DataGrid ファセット+ソート `0.262 ms`、100k Log ERROR フィルタ `0.398 ms`）することを確認した。

---

## 4. 再配布時のライセンス遵守チェックリスト

- [x] **本リポジトリ独自コード（MIT License）**: `.deb` の `/usr/share/doc/slintrust-ui-showcase/copyright` および `AppDir` の `LICENSE` へ同梱。
- [x] **Slint Royalty-Free License（帰属表示要件）**: `apps/ui-showcase` の `About & Licensing` セクションに `AboutSlint` ウィジェットを組み込み済み（`ui_01` テストで存在検証済み）、さらに `.deb` の `copyright` ファイルにもサードパーティ注記を明記。
- [ ] **GPLv3 / Commercial 選択時の注意**: 独自プロプライエタリ配布で帰属表示を外す場合は Commercial License、OSS 配布で GPLv3 を選ぶ場合は結合成果物全体へ GPLv3 条項を適用すること。

---

## 5. Windows 11 / 配布実機持ち越し確認項目

- [x] Kubuntu 26.04 LTS 実機での Ubuntu 22.04 CI 生成 `.deb`（`slintrust-ui-showcase_0.1.0_release-thin_amd64.deb`）の `sudo apt install` インストールと、KDE アプリケーションランチャーからの起動確認（実機確認済み）
- [ ] `appimagetool` 導入環境での `.AppImage` 生成および Ubuntu 24.04 / 22.04 での起動確認（`ubuntu-22.04` CI 生成物）
- [ ] Windows 11 実機での Explorer / タスクバー上の埋め込み `.ico` 表示目視、`cargo packager --config packaging/packager.toml --release --formats nsis,wix` 実行、およびスタートメニュー登録・アンインストール確認

---

## 参考情報（一次情報）
- Slint Deployment / Packaging ドキュメント: https://docs.slint.dev/
- CrabNebula `cargo-packager` ドキュメント: https://docs.crabnebula.dev/packager/
- `cargo-deb`（crates.io）: https://crates.io/crates/cargo-deb
- `cargo-wix`（crates.io）: https://crates.io/crates/cargo-wix
- `winresource`（crates.io）: https://crates.io/crates/winresource
- Freedesktop Desktop Entry Specification: https://specifications.freedesktop.org/desktop-entry-spec/latest/
