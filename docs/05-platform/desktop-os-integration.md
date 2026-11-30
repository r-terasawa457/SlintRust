---
title: "デスクトップ OS 周辺機能統合（SystemTrayIcon・二重起動防止 IPC・クリップボード・OS 通知・クラッシュ診断）"
status: verified
last_updated: "2026-11-30"
slint_version: "1.19.1"
platforms: ["windows-11", "linux-kubuntu-26"]
tags: ["platform", "system-tray", "single-instance", "clipboard", "notifications", "diagnostics"]
---

# デスクトップ OS 周辺機能統合（`crates/desktop-integration` ＆ Slint 1.19 標準 `SystemTrayIcon`）

実用デスクトップアプリでは UI 描画だけでなく、**システムトレイ常駐・二重起動防止（引数転送）・クリップボード連携・OS ネイティブ通知・クラッシュ診断ログ** が不可欠である。本記事では Slint 1.19.1 の一次コード確認と `crates/desktop-integration` / `apps/app-starter` での Kubuntu 26.04 LTS 実機検証から得られた設計指針をまとめる。

---

## 1. システムトレイ常駐: Slint 1.19 ビルトイン `SystemTrayIcon` が最優先解

### 1.1 一次コード確認で判明した Slint 1.19 の標準機能

Slint 1.19.1 の `default` feature には **`system-tray`** が含まれており、追加の外部トレイクレートなしで宣言的 `.slint` コンポーネント `SystemTrayIcon` を利用できる（`i-slint-core-1.19.1/items/system_tray.rs` で確認）。

| OS | Slint 1.19 内部バックエンド | 追加 C ライブラリ | Wayland / KDE Plasma 6 親和性 |
| :--- | :--- | :--- | :--- |
| Linux / BSD | **`ksni`（純 Rust D-Bus StatusNotifierItem）** | **不要（GTK3 / `libappindicator` 不要）** | ネイティブ対応（XWayland 不要） |
| Windows | **Win32 `Shell_NotifyIconW`** | 不要 | Win32 標準通知領域 |
| macOS | **AppKit `NSStatusBar` / `NSStatusItem`** | 不要 | macOS 標準メニューバー |
| ヘッドレス / 非対応環境 | `dummy` フォールバック（ログ出力のみでパニックしない） | 不要 | CI テスト安全 |

### 1.2 外部クレート（`tray-icon` / `ksni` 直接利用）との比較

- **Slint 1.19 ビルトイン `SystemTrayIcon`（推奨）**:
  - `.slint` 内で `export component AppTray inherits SystemTrayIcon { icon; tooltip; title; visible; clicked => {...}; Menu { MenuItem { ... } MenuSeparator {} } }` と宣言的に記述できる。
  - `@tr(...)` による多言語メニュー翻訳とリアクティブなメニュー更新が自動連動する。
  - `visible: true` の間は `SlintContext::keep_alive()` を自動保持するため、メインウィンドウを `hide()` してもイベントループが継続し、常駐アプリを簡潔に書ける。
- **外部 `tray-icon` クレート（`ksni` feature）を選ぶケース**:
  - Slint 以外のフレームワークと共有する独立デーモンや、カスタムアイコン・右クリック座標細制御など Slint 標準 API を超える要件がある場合のみ検討する。Linux で `libappindicator` を使うと GTK3 依存が増えるため、選ぶ場合も `ksni` バックエンド推奨。

### 1.3 実装上の重要ルール（`apps/app-starter` で実証済み）

1. **`SystemTrayIcon` はトップレベル export コンポーネントとして定義する**（`Window` の子要素には置けずコンパイルエラーになる）。
2. **`visible` の初期値は `false` にし、通常起動時のみ Rust 側から `true` にする**:
   - `--bench` / `--perf-probe` / 自動 UI テストで `visible: true` になると `keepalive` によりイベントループが終了しなくなる。
3. **「閉じる」ボタンのポリシー分離** (`crates/desktop-integration/src/tray_assets.rs`):
   - `on_close_requested` で `resolve_close_action(tray_visible, minimize_to_tray)` を評価し、常駐 ON なら `CloseRequestResponse::HideWindow`、OFF なら `tray.set_tray_visible(false)` + `slint::quit_event_loop()` で確実に終了する。
4. **動的状態バッジ付きアイコン**:
   - `generate_tray_icon_rgba(TrayStatusKind::Normal | Busy | Alert)` で 32×32 RGBA8 ピクセルを生成し、`SharedPixelBuffer` → `slint::Image::from_rgba8` でトレイへ反映する。

---

## 2. シングルインスタンス起動（二重起動防止 ＋ 引数転送 IPC）

`crates/desktop-integration/src/single_instance.rs` では **外部クレートゼロ（Rust `std` のみ）** でクロスプラットフォーム IPC を実装した。

| OS | 実装方式 | Stale（異常終了跡）自動回収 |
| :--- | :--- | :--- |
| Linux / Unix | `$XDG_RUNTIME_DIR/slintrust-ipc/<app_id>.sock` の `UnixListener` / `UnixStream` | 既存ソケットへの接続失敗時に古いソケットを削除して再バインド |
| Windows | `%LOCALAPPDATA%\SlintRust\ipc\<app_id>.endpoint`（`<port>\n<128bit_token>`）＋ `127.0.0.1:0` `TcpListener` | 接続失敗時に古い endpoint ファイルを削除して再取得 |

### Kubuntu 26.04 LTS 実機検証結果

1. 単体テスト（`primary_receives_secondary_args_and_reacquires_after_drop`）: Primary 起動 → Secondary 起動（`["--open", "notes.md"]`）→ Primary 受信確認 → Primary `Drop` → 3 回目が Primary 復帰を自動検証合格。
2. 実機 2 プロセス起動検証（`app-starter` `release-thin`）:
   - Primary 起動中に `app-starter --open demo.md` を実行したところ、Secondary は即座に `SINGLE_INSTANCE role=secondary forwarded=true args=["--open", "demo.md"]` を出力して終了し、Primary は `SINGLE_INSTANCE_RECEIVED args=["--open", "demo.md"]` を受信してウィンドウ前面化＋UI ログ追記に成功。

---

## 3. クリップボード連携（`arboard` 3.7）

`crates/desktop-integration/src/clipboard.rs` では `ClipboardBackend` トレイトで `SystemClipboard`（本番）と `MemoryClipboard`（ヘッドレス CI・UI テスト用）を抽象化した。

- **Linux 固有の重要知見**:
  - `Cargo.toml` で Linux 限定の `arboard = { version = "3.7", features = ["wayland-data-control"] }` を有効化することで、X11 (`x11rb`) と Wayland (`wl-clipboard-rs`) の双方を **追加 C ライブラリなし（純 Rust）** でサポートできる。
  - Wayland ではコピー元プロセスが終了するとクリップボード内容が消える仕様がある（コンポジタのクリップボードマネージャがない場合）。アプリ常駐や通知メッセージで留意する。
  - ヘッドレス CI（`DISPLAY` / `WAYLAND_DISPLAY` 不在）では `Clipboard::new()` がエラーになるため、遅延初期化（`Mutex<Option<arboard::Clipboard>>`）とし、失敗時は `ClipboardError::Unavailable` を返してパニックを防ぐ。
- **テキスト＋RGBA8 画像コピー**:
  - メトリクス要約のテキストコピーに加え、`RealtimePlotCanvas` の 640×210 RGBA8 バッファをそのままクリップボード画像としてコピーできる。

---

## 4. OS ネイティブ通知（`notify-rust` 4.19 ＋ アプリ内 Toast フォールバック）

`crates/desktop-integration/src/notifications.rs` では `DesktopNotifier`（`notify-rust`）と `FallbackOnlyNotifier`（テスト用）を提供している。

- **Linux**: D-Bus (`zbus` 純 Rust) 経由で `org.freedesktop.Notifications` へ送信（KDE Plasma 6 のネイティブ通知ポップアップに表示）。
- **Windows**: WinRT Toast API（`tauri-winrt-notification` 経由）で Windows 通知センターへ送信。
- **クロス OS コンパイル上の注意点**: `notify_rust::Notification::urgency(...)` 等の一部メソッドは Unix（非 macOS）限定のため、`#[cfg(all(unix, not(target_os = "macos")))]` で明示ガードし Windows MSVC ビルド互換性を保証している。
- **フォールバック設計**: 通知デーモン不在・権限拒否・CI 環境などで `show()` がエラーを返した場合、`NotifyOutcome::FallbackRequired { reason }` を返し、アプリ側が自動的に `ui-kit` の `ToastOverlay` へフォールバック表示する。

---

## 5. 構造化診断ログ ＆ パニッククラッシュレポート

`crates/desktop-integration/src/diagnostics.rs` では、依存クレートを増やさずに以下を実装した。
- `DiagnosticLogger`: メモリ内リングバッファ＋サイズ上限到達時に `.log.1` へローテーションするファイルスナップショット出力（`$XDG_DATA_HOME/<app>/logs/` または `%LOCALAPPDATA%`）。
- `install_panic_diagnostic_hook`: 既存のパニックフックを壊さずに `crash-<app>-<epoch_ms>.log`（OS・アーキテクチャ・パニック情報）をローカルデータディレクトリへ自動保存。

---

## 6. 実機確認項目（Kubuntu 26.04 完了 / Windows 11 持ち越し）

- [x] Linux Ubuntu 22.04 CI での `crates/desktop-integration` 全テスト・`clippy -D warnings`（追加 apt パッケージゼロ）
- [x] Kubuntu 26.04 LTS 実機でのシングルインスタンス 2 プロセス引数転送・自動回収確認
- [x] `apps/app-starter` での `MemoryClipboard`・`FallbackOnlyNotifier` → `ToastOverlay` 自動 UI テスト
- [ ] Windows 11 実機での `SystemTrayIcon`（Win32 通知領域アイコン＆右クリックメニュー・常駐切替）目視確認
- [ ] Windows 11 実機での `notify-rust` WinRT Toast ポップアップおよび `arboard` テキスト/RGBA 画像コピー確認
- [ ] Windows 11 実機での `127.0.0.1` loopback IPC シングルインスタンス 2 プロセス起動・前面化確認

## 参考情報

- Slint 1.19.1 `SystemTrayIcon` 実装 (`i-slint-core/items/system_tray.rs`, `ksni.rs`, `windows.rs`)
- `arboard` 3.7.0 / `notify-rust` 4.19.0 / `ksni` 0.3.8（詳細は [docs/references/sources.md](../references/sources.md) 参照）
