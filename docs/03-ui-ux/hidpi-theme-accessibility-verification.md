---
title: "HiDPI 分数スケーリング・OS ダークモード自動追従・AccessKit/AT-SPI2 実機検証"
status: verified
last_updated: "2026-11-29"
slint_version: "1.19.1"
platforms: ["linux-kubuntu-26", "windows-11"]
tags: ["ui-ux", "hidpi", "dark-mode", "xdg-portal", "accessibility", "accesskit", "at-spi2", "wayland"]
---

# HiDPI 分数スケーリング・OS ダークモード自動追従・AccessKit/AT-SPI2 実機検証

Phase 3-3 として、**Kubuntu 26.04.1 LTS（KDE Plasma 6.6.6 / Wayland）** 実機と Slint `1.19.1` 実コード（一次情報）を組み合わせ、デスクトップアプリの使いやすさを左右する 4 大テーマ（HiDPI 分数スケーリング、OS ダークモード＆アクセント色連動、AccessKit / AT-SPI2 アクセシビリティ、KDE ネイティブダイアログポータル）を検証・体系化した記録。

---

## 1. HiDPI・分数スケーリング（115% 実モニタ & 100%〜200% 実測）

### 1.1 Slint `1.19.1` 一次コードの動作仕様

`i-slint-backend-winit 1.19.1`（`winitwindowadapter.rs`）の実装から確認された仕様は以下の通り：

- **Wayland 分数スケーリング対応**: `winit` が Wayland コンポジタから `wp_fractional_scale_v1` 経由で受け取った実数スケール係数（例: `1.15`, `1.25`, `1.5`）を `WinitWindowEvent::ScaleFactorChanged` として Slint の `WindowEvent::ScaleFactorChanged` へそのまま伝播する。
- **`SLINT_SCALE_FACTOR` 環境変数の優先ルール**:
  - `SLINT_SCALE_FACTOR` を指定すると、コンポジタから通知されるスケール係数を上書きする。
  - **注意点**: `SLINT_SCALE_FACTOR` が設定されている間は `WinitWindowEvent::ScaleFactorChanged` が無視される（`if std::env::var("SLINT_SCALE_FACTOR").is_err()`）ため、マルチモニタ間で異なる DPI の画面へドラッグ移動してもスケールが追従しなくなる。実運用では環境変数を未指定とし、テスト・アクセシビリティ固定用途に限定すべきである。

### 1.2 Kubuntu 26.04 LTS（KDE Wayland）実機プローブ実測結果

実機環境（`eDP-1` 1920x1080@60Hz / KDE Plasma 実設定 **`Scale: 1.15`**）で `apps/desktop-patterns --ux-probe --test-theme-cycle` を 5 パターン実行した結果を示す（すべて `stderr` 0 行でクリーン起動・終了）：

| 実行条件 (`SLINT_SCALE_FACTOR`) | 観測 `scale_factor` | 物理サイズ (`PhysicalSize`) | 論理サイズ (`phys / sf`) | 保存された TOML 論理サイズ | `stderr` 行数 |
| :--- | ---: | ---: | ---: | ---: | ---: |
| 未指定（KDE 実設定） | **1.1500** | `1219 x 805` | `1060.0 x 700.0` | `1060.0 x 700.0` | 0 |
| `1.0` | 1.0000 | `1060 x 700` | `1060.0 x 700.0` | `1060.0 x 700.0` | 0 |
| `1.25` | 1.2500 | `1325 x 875` | `1060.0 x 700.0` | `1060.0 x 700.0` | 0 |
| `1.5` | 1.5000 | `1590 x 1050` | `1060.0 x 700.0` | `1060.0 x 700.0` | 0 |
| `2.0` | 2.0000 | `2119 x 1400` | `1059.5 x 700.0` | **`1060.0 x 700.0`** | 0 |

### 1.3 実機で判明した実践設計知見（丸めドリフト防止）

- `SLINT_SCALE_FACTOR=2.0`（実モニタ 1.15x 上でのオーバーサイズ構成）において、Wayland コンポジタとのピクセル丸め協調により `physical_size=2119x1400`（逆算論理幅 `1059.5px`）が返却されるケースを実機で観測した。
- このような端数をそのまま TOML 等へ永続化すると、起動・終了を繰り返すたびにウィンドウが 1px ずつ縮小する「サイズドリフト」が発生し得る。
- `crates/app-core/src/settings.rs` の `AppSettings::set_window_size()` で **`width.round().clamp(...)` / `height.round().clamp(...)`** を適用しておくことで、1.0x / 1.25x / 1.3333x / 1.5x / 1.75x / 2.0x のラウンドトリップ保存でドリフトが完全ゼロになることをユニットテストおよび実機双方で実証した。

### 1.4 オフスクリーン PNG 分数スケーリング視覚検証

`apps/desktop-patterns/src/snapshot.rs` に `WindowEvent::ScaleFactorChanged` による分数スケール撮影を追加し、`1.25x`（`1325x875`）・`1.5x`（`1590x1050` Light / Dark）を撮影・目視確認した：

- 1px 区切り線・カード角丸枠線・ボタン高さ・日本語フォント（11px〜18px）・`AboutSlint` SVG 描画のいずれも、欠け・重なり・文字切れなく鮮明に描画されることを確認済み。

---

## 2. OS ダークモード自動追従 & システムアクセントカラー連動

### 2.1 Slint `1.19.1` 一次コードの動作仕様（XDG Desktop Portal ライブ監視）

`i-slint-backend-winit 1.19.1`（`xdg_desktop_settings.rs`）は Linux 向けに極めて完成度の高い XDG Desktop Portal 統合を標準実装している：

1. **起動時フラッシュ防止**: 最初のウィンドウをマップする前に、D-Bus（`zbus`）経由で `org.freedesktop.portal.Settings` へ非同期一括クエリ（`ReadOne`、古いポータル向け `Read` フォールバック）を行い、最大 **500ms**（`APPEARANCE_QUERY_TIMEOUT`）待機してから描画する。これにより「一瞬ライトテーマで表示されてからダークに切り替わる」閃光現象を防止している。
2. **`SettingChanged` ライブ購読**: アプリ実行中に OS の設定が変更された場合も、`SettingChanged` シグナルを受信してリアルタイム反映する。Slint `1.19.1` が監視する設定一覧：
   - `org.freedesktop.appearance` / `color-scheme`（`1` = Dark、`2` = Light、その他 = Unknown）→ `ctx.set_color_scheme()` ＋ アクティブ全ウィンドウの `winit::Window::set_theme()`（CSD 装飾同期）
   - `org.freedesktop.appearance` / `accent-color`（`(f64, f64, f64)` RGB）→ `ctx.set_accent_color()`
   - `org.gnome.desktop.interface` / `font-name`・`cursor-blink`・`cursor-blink-time`
   - `org.gnome.desktop.peripherals.mouse` / `double-click`
   - `org.kde.kdeglobals.KDE` / `DoubleClickInterval`（KDE 固有のダブルクリック間隔）
3. **Fluent スタイルの OKLCH アクセント色適応**: `i-slint-compiler 1.19.1`（`widgets/fluent/styling.slint`）の `FluentPalette::accentify()` は、OS から受け取った `accent-color` の **OKLCH 色空間における Hue（色相）と Chroma（彩度）のみ** を移植し、Lightness（明度）は Fluent のコントラスト基準（Light/Dark 別）を維持する。

### 2.2 実機観測・プローブ検証結果（Kubuntu 26.04 LTS）

D-Bus で観測した KDE Plasma 6.6.6 の XDG Portal 設定値と、`apps/desktop-patterns --ux-probe --test-theme-cycle` の解決済み色出力を対比する：

| 項目 | XDG Desktop Portal 実測値 | Slint `1.19.1` 解決済み出力 (`ThemeMode::System`) | 評価 |
| :--- | :--- | :--- | :--- |
| `color-scheme` | `uint32 2`（Light） | `bg=#FAFAFA`, `fg=#000000` (`effective=light`) | 一致・自動追従確認済 |
| `accent-color` | `(0.2392, 0.6824, 0.9137)`（KDE Breeze `#3DAEE9`） | `accent=#0069A0`（Fluent 既定 `#005FB8` から OKLCH 適応） | KDE アクセント色連動を確認済 |
| 手動切替→System 復帰 | `System → Dark → Light → System` | `#FAFAFA → #1C1C1C → #FAFAFA → #FAFAFA` | 全 5 スケールで正常復帰 |

### 2.3 実践開発での重要な落とし穴（Pitfall）

`widgets/fluent/styling.slint`（L17–23）の構造上、以下の仕様に注意する必要がある：

```slint
in-out property <ColorScheme> color-scheme: ColorSchemeSelector.color-scheme;
property <bool> dark-color-scheme: {
    if (color-scheme == ColorScheme.unknown) {
        return SlintInternal.color-scheme == ColorScheme.dark;
    }
    return color-scheme == ColorScheme.dark;
}
```

- アプリから `Palette.color-scheme = ColorScheme.dark;` 等で手動上書きした後、`Palette.color-scheme = ColorScheme.unknown;` を代入して「System 追従」へ戻すと、内部の `dark-color-scheme` は **`SlintInternal.color-scheme`（OS のライブ値）へ正しく復帰**する。
- **落とし穴**: 一方で、一度明示代入すると初期バインディングが切れるため、`Palette.color-scheme` プロパティ自体の読み出し値は `ColorScheme.unknown` のままになる。もしアプリ側で独自色を `Palette.color-scheme == ColorScheme.dark ? #222 : #fff` のように直接分岐していると、System へ戻した際に OS がダークモードでもライト色が選ばれてしまう。
- **推奨設計**: アプリのテーマトークン（`Theme` global）は、必ず `Palette.background` / `Palette.alternate-background` / `Palette.foreground` / `Palette.border` / `Palette.accent-background` 等の **`Palette.*` ブラシ参照のみで構成**すること（`apps/desktop-patterns/ui/theme.slint` で実践済み）。

---

## 3. AccessKit / AT-SPI2 アクセシビリティ実機検証

### 3.1 一次コード解析：ゼロオーバーヘッド遅延初期化

`i-slint-backend-winit 1.19.1`（`accesskit.rs`）と `accesskit_unix 0.24.1`（`src/context.rs`）の実装により、Linux 上の AccessKit は以下の仕組みで動作する：

- `accesskit_unix` はセッション D-Bus の `org.a11y.Status`（`IsEnabled` / `ScreenReaderEnabled`）を監視している。
- **通常時（`IsEnabled == false`）**: Slint アプリは AT-SPI2 バスへノードツリーを構築・送信しない（`InitialTreeRequested` が発火しない）。したがって、スクリーンリーダー未使用時のパフォーマンス・メモリへの影響は事実上ゼロである。
- **有効時（`IsEnabled == true` または Orca 起動時）**: 自動的に `InitialTreeRequested` が発火し、Slint の全ウィジェットおよびカスタム要素の `accessible-*` 属性が AT-SPI2 バスへ公開される。

### 3.2 Kubuntu 26.04 LTS 実機 AT-SPI2 ツリー検証結果

Python `gi.repository.Atspi` を用いて実機 Wayland + D-Bus 上で検証した結果：

1. **`org.a11y.Status.IsEnabled == false` 時**: `desktop-patterns` は AT-SPI2 登録アプリ一覧に現れず（遅延初期化を実機実証）。
2. **`org.a11y.Status.IsEnabled == true` 時（検証後に `false` へ復元）**:
   - **`apps/desktop-patterns`（計 32 ノード公開）**:
     - ウィンドウ: `[frame] name='SlintRust Desktop Patterns — 実践ワークベンチ (Phase 3-2)'`
     - ランドマーク 4 領域（`banner` / `complementary` / `main` / `content-info`）がすべて **`[landmark]`** として日本語名付きで公開（`メインツールバー`, `非同期ジョブと最近のファイル`, `テキストエディタ`, `ステータスバー`）
     - `Button`: `[button]` + `actions=['click']`。`enabled: false` のボタン（`上書き保存`, `即時キャンセル`）は自動的に `sensitive` ステートが除外される
     - `ProgressIndicator`: `[progress bar]`
     - `TextEdit`: `[entry]`（`focusable`）
     - `AboutSlint`: `[image] name='#MadeWithSlint'`
   - **`apps/ui-gallery`（計 63 ノード公開）**:
     - 独自コンポーネント `NavItem`（`accessible-role: tab`）が **`[page tab] name='...' actions=['click']`** として正確に AT-SPI2 へ公開されていることを実機証明。
     - `Home` ページのラベル群・`Color Scheme: Light`・各種ナビゲーションボタンがすべて取得可能。

### 3.3 Slint `1.19.1` カスタム UI のアクセシビリティ設計チェックリスト

Slint `1.19.1` の `AccessibleRole` は `button`, `checkbox`, `combobox`, `list`, `list-item`, `table`, `tab`, `tab-list`, `tab-panel`, `progress-indicator`, `switch`, `radio-button`, `radio-group` に加え、WAI-ARIA 準拠のランドマーク（`banner`, `complementary`, `content-info`, `form`, `main`, `navigation`, `region`, `search`）と `accessible-live-region`（`off` / `polite` / `assertive`）を備えている。

カスタム部品（`Rectangle` + `TouchArea` 等）を作る際は以下 3 点を必ずセットで付与する：

1. `accessible-role`（例: `list-item`, `tab`, `button`）
2. `accessible-label`（スクリーンリーダーが読み上げる日本語ラベル）
3. `accessible-action-default => { ... }`（キーボード・支援技術からのアクティベーションを `TouchArea.clicked` と同一ロジックへ接続）
4. ステータス通知領域には `accessible-live-region: polite;` を付与し、非同期完了や保存通知を割り込みなく読み上げさせる。

---

## 4. KDE ネイティブファイルダイアログ（`rfd 0.17.2`）ポータル確認と実機対話項目

- **D-Bus ポータル稼働確認（実機済）**: `gdbus introspect` により、`org.freedesktop.portal.Desktop` 上に `org.freedesktop.portal.Settings` および `org.freedesktop.portal.FileChooser` の両インタフェースが提供されていることを確認済み（バックエンド: `xdg-desktop-portal-kde 6.6.6`）。

### 実機対話確認結果（Kubuntu 26.04 LTS）および Windows 11 残項目

- [x] **Kubuntu 26.04 LTS（KDE Wayland）実機対話確認（すべて動作確認済）**:
  - `apps/desktop-patterns` で「開く」「別名保存」「フォルダ解析」を実行し、KDE ネイティブファイルダイアログでの日本語ファイル名読み書き・キャンセル時の親ウィンドウフォーカス復帰を確認済
  - アプリ起動中に KDE システム設定で外観を Light ↔ Dark へ切り替え、`ThemeMode::System` 時に再起動なしで即座に追従することを目視確認済
  - Orca（`orca`）起動下で `Tab` 移動・ランドマーク移動・ボタン読み上げ・ステータスバー通知を確認済
- [ ] **Windows 11 実機確認**:
  - 125% / 150% スケーリングでの描画品質と論理サイズ復元
  - Windows 11 ダークモード切替（`WM_SETTINGCHANGE` / `winit` `ThemeChanged`）のライブ追従
  - AccessKit → UI Automation 経由での Windows ナレーター読み上げ確認
  - `rfd` Win32 ファイルダイアログ（`IFileOpenDialog` / `IFileSaveDialog`）の日本語ファイル名操作確認

---

## 参考情報

- Slint `1.19.1` ソースコード: `i-slint-backend-winit`（`winitwindowadapter.rs`, `xdg_desktop_settings.rs`, `accesskit.rs`）、`i-slint-compiler`（`widgets/fluent/styling.slint`）、`i-slint-common`（`enums.rs`）、`accesskit_unix 0.24.1`（`src/context.rs`）
- XDG Desktop Portal Settings / FileChooser 仕様: https://flatpak.github.io/xdg-desktop-portal/
- Wayland `wp_fractional_scale_v1`: https://wayland.app/protocols/fractional-scale-v1
- AccessKit: https://accesskit.dev/
