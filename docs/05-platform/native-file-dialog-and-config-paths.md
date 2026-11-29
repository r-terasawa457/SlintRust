---
title: "ネイティブファイルダイアログ（rfd）と OS 標準設定パス（directories）・実機コスト計測"
status: verified
last_updated: "2026-11-29"
slint_version: "1.19.1"
platforms: ["linux-kubuntu-26", "windows-11"]
tags: ["platform", "rfd", "xdg-portal", "directories", "wayland", "performance"]
---

# ネイティブファイルダイアログ（`rfd`）と OS 標準設定パス（`directories`）

デスクトップアプリに不可欠な「OS ネイティブのファイル選択・保存ダイアログ」と「OS 規約に沿った設定ファイル保存先」について、**Kubuntu 26.04.1 LTS（KDE Plasma / Wayland）** での実機検証結果と Windows 11 向け設計仕様、および `tokio` + `rfd` + `serde`/`toml` を導入した際のバイナリサイズ・メモリコストをまとめる。

---

## 1. 非同期ネイティブファイルダイアログ（`rfd 0.17.2`）

### 1.1 Linux バックエンド選定：`xdg-portal` vs `gtk3`

`rfd` の Linux 実装には `xdg-portal`（XDG Desktop Portal / D-Bus 経由）と `gtk3`（GTK3 C ライブラリ直接リンク）の 2 系統がある。Kubuntu 26.04 LTS（KDE Plasma / Wayland）における比較と実機確認結果は以下の通り。

| 観点 | `xdg-portal`（推奨・実機検証済） | `gtk3` |
| :--- | :--- | :--- |
| **Linux ビルド依存** | **追加の C 開発パッケージ不要**（純 Rust + D-Bus 通信、`libgtk-3-dev` 不要） | `libgtk-3-dev` / `pkg-config` の導入が必須 |
| **Kubuntu (KDE) での見た目** | `xdg-desktop-portal-kde` 経由で **KDE ネイティブ（Qt）のファイルダイアログ** が開く | GTK3 のファイルダイアログになり KDE と違和感が残る |
| **Wayland / サンドボックス親和性** | Wayland・Flatpak・Snap と標準互換 | XWayland 依存やポータル制限に引っかかりやすい |
| **ランタイム前提** | `xdg-desktop-portal` + `xdg-desktop-portal-kde`（Kubuntu 26.04.1 LTS で標準導入済を確認） | `libgtk-3-0t64` |

### 1.2 実機確認した `Cargo.toml` 設定と親ウィンドウ指定（`set_parent`）

`rfd 0.17.2` の実際の利用可能 feature は `common-controls-v6`, `default` (`["xdg-portal", "wayland"]`), `file-handle-inner`, `gtk3`, `pollster`, `wayland`, `xdg-portal` 等であり、**`tokio` という名前の feature は存在しない**（`AsyncFileDialog` の Future はそのまま `tokio::spawn` 上で `.await` 可能）。

さらに Wayland 上で `set_parent(&window_handle)` を通じて `xdg-desktop-portal` へ親ウィンドウ（`xdg-foreign`）を紐づけるには、**`rfd` の `"wayland"` feature と `slint` の `"raw-window-handle-06"` feature の両方を有効化**するのが重要である（いずれも追加の C 開発パッケージ不要）。

Kubuntu / Windows 11 両対応の推奨指定：
```toml
# Workspace Cargo.toml
rfd = { version = "0.17", default-features = false, features = ["xdg-portal", "wayland", "common-controls-v6"] }

# App Cargo.toml
slint = { workspace = true, features = ["raw-window-handle-06"] }
```

- **UI スレッドでの親ハンドル紐づけパターン**: `ui.window().window_handle()` は UI スレッド上で取得し、`rfd::AsyncFileDialog::new().set_parent(&handle)` を呼び出してビルダーを構築してから `tokio::runtime::Runtime::spawn(async move { dialog.pick_file().await })` へムーブする（`rfd::FileDialog` は `Send` 実装済みのためそのまま Tokio へ渡せる）。
- **Linux（Kubuntu 26.04 LTS）**: `xdg-portal` + `wayland` が有効になり、`libgtk-3-dev` 未導入環境のままビルド成功を確認済み（システム確認: `xdg-desktop-portal 1.21.1`, `xdg-desktop-portal-kde 6.6.6` 標準導入）。
- **Windows 11（一次情報ベース・未実機検証）**: `common-controls-v6` + `set_parent` により、メインウィンドウを親とするモダンな Win32 / COM モーダルダイアログ（`IFileOpenDialog` / `IFileSaveDialog`）が呼び出される。

---

## 2. OS 標準設定ディレクトリ（`directories 6.0.0`）

`directories::ProjectDirs::from("dev", "SlintRust", "DesktopPatterns")` を用いると、各 OS の標準規約に従った設定ディレクトリが自動解決される。

| プラットフォーム | `config_dir()` の解決例 | 準拠規約 |
| :--- | :--- | :--- |
| **Linux（Kubuntu 26 LTS）** | `$XDG_CONFIG_HOME/desktoppatterns/`（既定: `~/.config/desktoppatterns/`） | XDG Base Directory Specification |
| **Windows 11**（一次情報ベース） | `%APPDATA%\SlintRust\DesktopPatterns\config\` | Windows Known Folders (`FOLDERID_RoamingAppData`) |

> **実務テクニック**: `SLINTRUST_CONFIG_PATH` のような環境変数オーバーライド口を `resolve_settings_path()` に設けておくと、CI・ユニットテスト・ヘッドレススナップショット検証時にユーザーの実ホーム設定を一切汚さず安全に実行できる。

---

## 3. `tokio` + `rfd` + `serde`/`toml` 導入によるサイズ・メモリコスト実測

`apps/desktop-patterns`（メイン／設定／インスペクタの 3 ウィンドウ + `tokio` 2 スレッド + `rfd 0.17.2` + `serde`/`toml` + `directories 6.0`）を Kubuntu 26.04.1 LTS（KDE Wayland）実機で計測した結果を示す。

### 3.1 バイナリサイズ比較

| アプリ / 構成 | `release`（既定） | `release-small`（LTO fat + `opt-level="z"` + `strip`） | 備考 |
| :--- | ---: | ---: | :--- |
| `experiments/size-bench`（`slint-default` 最小） | 29.95 MiB | **12.17 MiB** | ベースライン |
| **`apps/desktop-patterns`**（実践機能フル構成・`raw-window-handle-06` / `rfd/wayland` 込み） | **33.22 MiB** | **13.10 MiB** | 最小構成比 **+0.93 MiB** のみ |
| `apps/ui-gallery`（10 ページ全ウィジェット） | 40.80 MiB | 15.53 MiB | 参考比較 |

### 3.2 Wayland 実機起動時間・定常メモリ（`VmRSS` / `VmHWM`）

各構成で `--perf-probe` を複数回実行した実測値（すべて `stderr` 出力 0 行・クリーン起動／終了）：

| バックエンド | プロファイル | 初回フレーム / EventLoop tick（中央値） | 定常 RSS（`VmRSS` 中央値） |
| :--- | :--- | ---: | ---: |
| `winit-femtovg`（OpenGL） | `release` | **111.4 ms**（tick 32.3 ms） | **106.0 MiB** (108,548 kB) |
| `winit-femtovg`（OpenGL） | `release-small` | **117.6 ms**（tick 32.5 ms） | **99.3 MiB** (101,646 kB) |
| `winit-software`（CPU） | `release` | tick **34.2 ms** | **40.4 MiB** (41,388 kB) |
| `winit-software`（CPU） | `release-small` | tick **36.0 ms** | **33.7 MiB** (34,468 kB) |

### 結論（パフォーマンス評価）
- `tokio`（マルチスレッド 2 ワーカー + `spawn_blocking`）＋ `rfd`（XDG Portal + Wayland 親指定）＋ `serde` / `toml` / `directories` ＋ マルチウィンドウ 4 画面（終了確認ダイアログ含む）を組み込んでも、`release-small` 適用時の配布バイナリは **13.10 MiB**、Software レンダラの定常 RSS は **33.7 MiB**、OpenGL（FemtoVG）の初回フレーム描画は **約 118 ms** に収まる。
- Slint 本体がすでに Linux の D-Bus クレート（`zbus`）を `accessibility` / `system-tray` 向けにリンクしているため、`rfd` の `xdg-portal` を追加してもバイナリ増分は極めて小さい。

---

## 4. 確認済み事項と未検証項目（実機対話・Windows 11）

- [x] D-Bus `org.freedesktop.portal.Desktop` における `org.freedesktop.portal.FileChooser` / `org.freedesktop.portal.Settings` の稼働確認（Phase 3-3 実機確認済、詳細は [HiDPI・ダークモード・AccessKit/AT-SPI2 実機検証](../03-ui-ux/hidpi-theme-accessibility-verification.md) 参照）
- [x] Kubuntu 26.04 LTS（KDE Wayland）上での `rfd::AsyncFileDialog` 対話操作確認（KDE ファイル選択ダイアログ表示・日本語ファイル名読み書き・フォルダ解析・キャンセル時の親ウィンドウフォーカス復帰すべて実機確認済）
- [ ] Windows 11 実機での `rfd` Win32 ファイルダイアログ表示・`%APPDATA%` への TOML 原子的保存・`desktop-patterns` ビルドおよび RSS 計測
