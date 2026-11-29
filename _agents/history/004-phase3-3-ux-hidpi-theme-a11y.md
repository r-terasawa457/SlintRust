# 004: Phase 3-3（HiDPI 分数スケーリング・OS ダークモード自動追従・AccessKit/AT-SPI2 検証）設計決定と実測ログ

- **記録日**: 2026-11-29
- **対象ブランチ**: `feat/phase3-ux-a11y-hidpi`（Squash Merge 予定・ユーザー承認待ち）

---

## 1. 一次コード解析で確定した Slint `1.19.1` の重要仕様

1. **HiDPI・分数スケーリング（`i-slint-backend-winit 1.19.1`）**:
   - Wayland `wp_fractional_scale_v1` 経由の分数スケール（実機 KDE の `1.15x` 等）をそのまま `ScaleFactorChanged` として受け取り描画する。
   - ただし `SLINT_SCALE_FACTOR` 環境変数を指定すると動的 `ScaleFactorChanged` が無視されるため、マルチモニタ環境の実運用では未指定とし、テスト用途に限定する。
2. **OS ダークモード & アクセント色連動（`xdg_desktop_settings.rs` / `widgets/fluent/styling.slint`）**:
   - `org.freedesktop.portal.Settings` を `zbus` で購読し、起動前最大 500ms 待機してフラッシュを防止しつつ、`SettingChanged` でライブ追従する（`color-scheme`, `accent-color`, KDE `DoubleClickInterval` 等）。
   - `FluentPalette::accentify()` が OS アクセント色を OKLCH の Hue/Chroma のみ移植してコントラスト明度を維持する。
   - **落とし穴**: 手動で `Palette.color-scheme` を変更後に `ColorScheme.unknown` へ戻すと、`FluentPalette.dark-color-scheme` は OS 追従に復帰するが `Palette.color-scheme` 自体の読み出しは `unknown` のままになる。独自色は必ず `Palette.*` トークン参照で構成する。
3. **AccessKit / AT-SPI2 遅延初期化（`accesskit.rs` / `accesskit_unix 0.24.1`）**:
   - D-Bus の `org.a11y.Status.IsEnabled` を監視し、`false` の通常時は AT-SPI2 ツリーを構築・送信しない（ゼロオーバーヘッド）。`true`（または Orca 起動時）に自動で `InitialTreeRequested` が発火する。
   - Slint `1.19.1` は `list-item`・各種 Landmark（`banner`, `complementary`, `main`, `content-info` 等）・`accessible-live-region: polite` を標準サポート。

---

## 2. 実施したコード改善とテスト結果

- `crates/app-core/src/settings.rs`: `AppSettings::set_window_size()` に `.round()` 正規化を追加し、分数スケーリングの物理→論理変換による丸めドリフトを防止（6 スケール × 10 回ラウンドトリップのユニットテスト追加）。
- `apps/desktop-patterns`:
  - `ui/main.slint`: 4 ランドマークロール、`accessible-live-region: polite`（ステータスバー）、`list-item` + `accessible-action-default`（最近のファイル）、解決済み `Palette` ブラシ診断プロパティを追加。
  - `ui/inspector_window.slint` & `src/controller.rs`: 実測 `scale_factor`・物理/論理サイズ・実効テーマ色をライブ表示する診断行、およびログ行の `list-item` ロールを追加。
  - `src/main.rs`: `--ux-probe`（`--test-theme-cycle` 対応）を追加。
  - `src/snapshot.rs`: `WindowEvent::ScaleFactorChanged` による `1.25x`（`1325x875`）・`1.5x`（`1590x1050` Light/Dark）オフスクリーン PNG 撮影＆論理サイズ復元アサートを追加。
- `cargo test --offline`（全 19 件通過）、`cargo clippy --offline --all-targets -- -D warnings`（警告ゼロ）、8 枚 PNG 視覚確認（崩れゼロ）。

---

## 3. Kubuntu 26.04 LTS（KDE Wayland）実機検証結果

1. **実機ディスプレイ & 分数スケーリング**:
   - 実モニタ `eDP-1`（1920x1080@60Hz / KDE `Scale: 1.15`）で環境変数未指定起動時に **`scale_factor=1.1500` / `physical_size=1219x805` / `logical_size=1060.0x700.0`** を確認。
   - `SLINT_SCALE_FACTOR=1.0 / 1.25 / 1.5 / 2.0` 全パターンで `stderr` 0 行。`2.0x` ではコンポジタ丸めにより `physical_size=2119x1400`（論理 `1059.5x700.0`）が発生したが、`.round()` 正規化により保存 TOML は **`1060.0x700.0`** に収まりドリフト防止を実証。
2. **XDG Desktop Portal ダークモード・アクセント色連動**:
   - Portal 実測 `color-scheme=2`（Light）・`accent-color=(0.239, 0.682, 0.914)`（KDE Breeze `#3DAEE9`）に対し、Slint `ThemeMode::System` は `bg=#FAFAFA`（Light）・`accent=#0069A0`（OKLCH 適応）へ自動解決。`System → Dark → Light → System` 復帰も全パターン成功。
3. **AT-SPI2 ツリー実機検査（Python `gi.repository.Atspi`）**:
   - `IsEnabled=false` で未登録（遅延初期化確認）、一時 `IsEnabled=true`（終了時自動復元）で `desktop-patterns` 32 ノード（4 ランドマーク・ボタン・プログレスバー・エディタ・ステータスバー）と `ui-gallery` 63 ノード（独自 `NavItem` が `[page tab]` + `click` アクションで公開）を実機取得。
4. **D-Bus FileChooser ポータル & ユーザー実機対話確認（すべて完了）**:
   - `org.freedesktop.portal.FileChooser`（`xdg-desktop-portal-kde 6.6.6`）稼働確認に加え、ユーザー実機対話にて以下 3 項目すべての正常動作を確認済：
     1. `rfd` KDE ファイルダイアログ（日本語ファイル名読込・別名保存・フォルダ解析・キャンセル時の親ウィンドウフォーカス復帰）
     2. `ThemeMode::System` 時の KDE 外観 Light ↔ Dark ライブ切替の即時追従
     3. Orca 起動下でのフォーカス移動・ボタン読み上げ・ステータスバー通知

---

## 4. 残項目・次フェーズへの引き継ぎ

- **Windows 11 実機検証**:
  - `ui-gallery` / `desktop-patterns` の MSVC ビルド、4 レンダラ計測、MS-IME、HiDPI、ダークモード、Win32 `rfd`、Windows ナレーター。
- **Phase 4 候補**:
  - 配布・パッケージング（AppImage / `.deb` / Windows MSI 等）、または本ナレッジベースを土台にした実アプリケーション開発。
