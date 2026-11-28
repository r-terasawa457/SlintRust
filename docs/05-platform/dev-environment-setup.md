---
title: "開発環境セットアップ（Kubuntu 26.04 LTS 実機検証済 / Windows 11 準備）"
status: verified
last_updated: "2026-11-28"
slint_version: "1.19.1"
platforms: ["linux-kubuntu-26", "windows-11"]
tags: ["platform", "setup", "linux", "wayland", "windows"]
---

# 開発環境セットアップ（Kubuntu 26.04 LTS / Windows 11）

本記事では、Slint + Rust デスクトップ開発環境の構築手順を整理する。**Linux（Kubuntu 26.04.1 LTS / KDE Plasma / Wayland）は実機でビルド・起動まで検証済み**、**Windows 11 は一次情報ベースの整理（未実機検証）**である。

---

## 1. Linux（Kubuntu 26.04 LTS / KDE Plasma / Wayland）— 実機検証済

### 検証環境
- **OS**: Ubuntu 26.04.1 LTS（Kubuntu / KDE Plasma）
- **セッション**: Wayland（`XDG_SESSION_TYPE=wayland`, `XDG_CURRENT_DESKTOP=KDE`）
- **確認済みツールチェーン**: `rustc 1.100.1` / `cargo 1.100.1`、`gcc`、`pkg-config`
- **確認済み Slint**: `slint 1.19.1` / `slint-build 1.19.1`（既定 feature: `backend-default` (`winit`), `renderer-femtovg`, `renderer-software`, `accessibility`, `system-tray`, `std`）

### Step 1: Linux ビルド依存パッケージ（apt）
Slint の既定バックエンド（`winit` + `FemtoVG` + `Software` + `fontique`）をビルドするため、以下の開発パッケージを導入する。

```bash
sudo apt update && sudo apt install -y \
  build-essential pkg-config \
  libfontconfig-dev libxkbcommon-dev \
  libxcb-shape0-dev libxcb-xfixes0-dev \
  libx11-dev libxcb1-dev
```

確認できたライブラリバージョン例（Ubuntu 26.04.1 LTS）:
- `fontconfig` 2.17.1、`xkbcommon` 1.13.1、`xcb` / `xcb-shape` / `xcb-xfixes` 1.17.0、`x11` 1.8.13

> **補足（WGPU / Skia レンダラのビルド要件 — Phase 3 実機検証済）**:
> - **`wgpu`（`renderer-femtovg-wgpu`）**: 追加の C/C++ システムパッケージ不要。純 Rust（`wgpu 30` / `ash` / `naga`）でそのままビルドでき、Intel Iris Xe + Mesa Vulkan 上の Wayland でエラーなく動作することを確認済み。
> - **`skia`（`renderer-skia`）**: `x86_64-unknown-linux-gnu` 環境では、`skia-bindings 0.157.0` が GitHub Releases（`rust-skia/skia-binaries`）からプリビルドバイナリを自動ダウンロードするため、**ネットワーク接続があれば `clang` / `cmake` / `ninja` 未導入のまま約 1〜2 分でビルド可能**であることを実機確認済み。ただし**オフラインビルド時**やプリビルド非対応ターゲットではフルソースビルドへフォールバックし、`clang` / `cmake` / `ninja` / `python3` 等が必要になる。また `SLINT_BACKEND=winit-skia-vulkan` を明示指定するには `slint/renderer-skia-vulkan` feature が別途必要。

### Step 2: Rust ツールチェーンの導入
以下のいずれかで導入できる。本機では **`mise` 経由** での導入・ビルドを実機確認済み。

- **`mise` を使う場合（実機確認済み）**:
  ```bash
  mise use -g rust@stable
  ```
- **公式 `rustup` を使う場合**:
  ```bash
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
  source "$HOME/.cargo/env"
  ```

### 実機でハマりやすいポイント（`mise` + Rust の PATH）
`mise` で `rust@stable` を導入した場合でも、実体バイナリ（`cargo`, `rustc`, `rustup` 等）は **`$HOME/.cargo/bin`** に配置される。導入直後のシェルや非ログインサブシェルで `cargo: command not found` となる場合は、PATH を明示的に通すこと。

```bash
export PATH="$HOME/.cargo/bin:$PATH"
rustc --version
cargo --version
```

### Step 3: ビルド・テスト・起動確認
```bash
cargo test
cargo clippy --all-targets -- -D warnings
cargo run -p ui-gallery

# レンダラを切り替えて起動する場合
SLINT_BACKEND=winit-femtovg cargo run --release -p ui-gallery
SLINT_BACKEND=winit-software cargo run --release -p ui-gallery
```

---

## 2. Windows 11（一次情報ベース・未実機検証）

以下は Rust / Slint 公式ドキュメントに基づく手順であり、Windows 11 実機での確認は Phase 2b 以降で行う。

1. **Visual Studio Build Tools（MSVC C++ ツールチェーン）**:
   - Visual Studio Installer から「C++ によるデスクトップ開発」ワークロード（MSVC + Windows 11 SDK）を導入する。
2. **Rust ツールチェーン**:
   - `rustup-init.exe`（`x86_64-pc-windows-msvc`）を導入する。
3. **ビルド・起動**:
   ```powershell
   cargo test
   cargo run -p ui-gallery
   ```

---

## Phase 2b / Phase 3 実機確認項目

- [ ] Windows 11 実機での `apps/ui-gallery` ビルド・起動・日本語 MS-IME 確認
- [ ] Kubuntu 26 LTS（KDE Wayland）上でのインタラクティブ操作確認（HiDPI 分数スケーリング・システムダークモード連動）
- [x] `skia` / `wgpu` feature 有効化時の追加システム依存パッケージの確定（上記「補足」へ反映済）
