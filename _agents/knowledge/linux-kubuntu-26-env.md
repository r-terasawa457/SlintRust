# Kubuntu 26.04 LTS（KDE Wayland）環境でのエージェント運用知見

本リポジトリを Kubuntu 26.04.1 LTS（KDE Plasma / Wayland）環境で作業する際に確認された環境固有の癖と回避策をまとめる。

## 1. `mise` 経由で導入した Rust の `PATH`
- `mise use -g rust@stable` で Rust を導入した場合でも、`cargo` / `rustc` / `rustup` のバイナリは `$HOME/.cargo/bin` に配置される。
- エージェントのコマンド実行セッションで `$HOME/.cargo/bin` が `PATH` に含まれていない場合は、各コマンド先頭に以下を付与する:
  ```bash
  export PATH="$HOME/.cargo/bin:$PATH"
  ```

## 2. サンドボックスとオフラインビルドの分離
- 初回の `cargo fetch` のみネットワークアクセスが必要。取得完了後は `cargo test --offline`、`cargo clippy --offline`、`cargo build --release --offline` が標準サンドボックス内で完結して高速に動作する。
- GUI アプリの実機起動確認（`WAYLAND_DISPLAY=wayland-0` 接続）や `.git/` への書き込みコマンドは、サンドボックス外での実行が必要になる場合がある。

## 3. Slint 1.19 API の注意点
- `SortModel::new(source, |lhs, rhs| ...)` の比較クロージャ戻り値は `bool` ではなく **`std::cmp::Ordering`** である（降順時は `ord.reverse()` を返す）。
- `TextEdit` の `edited` コールバックは引数を使わず `edited => { root.on_changed(self.text); }` のように書くと、バージョン間のシグネチャ差を吸収しやすい。

## 4. オフスクリーン PNG による UI 視覚検証
- UI 変更後は、サンドボックス内で以下のコマンドを実行し、`_agents/working/snapshots/` に出力された PNG を `read_file` で直接目視確認できる（Wayland コンポジタ不要・`.gitignore` 対象）。
  ```bash
  export PATH="$HOME/.cargo/bin:$PATH"
  cargo run --offline -p ui-gallery -- --snapshot _agents/working/snapshots
  ```
- マルチウィンドウアプリ（`apps/desktop-patterns`）では、`Platform::create_window_adapter` 呼び出しごとに新しい `MinimalSoftwareWindow` を生成・保持する `MultiWindowHeadlessPlatform` を用いることで、1 プロセス内で複数ウィンドウ（メイン・設定・インスペクタ・確認ダイアログ）を個別に PNG 出力できる。
  ```bash
  export PATH="$HOME/.cargo/bin:$PATH"
  SLINTRUST_CONFIG_PATH=_agents/working/test-settings.toml cargo run --offline -p desktop-patterns -- --snapshot _agents/working/snapshots-p32
  ```

## 5. `skia` / `wgpu` レンダラのビルド特性（Phase 3-1 確認済）
- `wgpu`（`renderer-femtovg-wgpu`）は純 Rust 完結で追加の C/C++ パッケージ不要。Intel Iris Xe + Mesa Vulkan 上の Wayland でそのまま動作する。
- `skia`（`renderer-skia`）は `x86_64-unknown-linux-gnu` で `skia-bindings 0.157.0` が GitHub Releases からプリビルドバイナリを自動ダウンロードするため、**ネットワーク接続があれば `clang` / `cmake` / `ninja` 未導入でも 1〜2 分でビルド可能**。ただしオフラインビルド時はソースビルドへフォールバックして失敗する点に注意。
- `SLINT_BACKEND=winit-skia-vulkan` を指定するには `slint/renderer-skia-vulkan` feature が別途必要（`renderer-skia` のみだと FemtoVG へフォールバック警告が出る）。

## 6. `rfd 0.17.2`（XDG Portal）と設定テスト分離（Phase 3-2 確認済）
- Kubuntu 26.04.1 LTS には `libgtk-3-dev` が未導入だが、`xdg-desktop-portal` / `xdg-desktop-portal-kde` が標準導入されている。
- `rfd = { version = "0.17", default-features = false, features = ["xdg-portal", "wayland", "common-controls-v6"] }` + `slint` の `raw-window-handle-06` により、GTK3 開発ヘッダなしで Wayland 親ウィンドウ指定（`set_parent`）付きネイティブダイアログをビルドできる（`rfd 0.17.2` に `tokio` feature は存在しない）。
- `apps/desktop-patterns` の `--snapshot` や `--perf-probe` 実行時は必ず `SLINTRUST_CONFIG_PATH=_agents/working/...` を指定し、ユーザーの実ホーム設定（`~/.config/desktoppatterns/settings.toml`）を汚さないこと。

## 7. HiDPI・XDG Portal・AT-SPI2 実機検証の癖（Phase 3-3 確認済）
- `apps/desktop-patterns --ux-probe --test-theme-cycle --auto-exit-ms 1500` で、実機 Wayland 上の `scale_factor`・物理/論理サイズ・解決済み `Palette` RGB（OS ダークモード＆KDE アクセント色）・`System→Dark→Light→System` 復帰・保存 TOML サイズを一括検証できる。
- `SLINT_SCALE_FACTOR` を設定すると `winit` の動的 `ScaleFactorChanged` が無視されるため、マルチモニタテストではなく単一倍率の固定テスト用途に限定する。
- Python の `pyatspi` は未導入だが、**`gi.repository.Atspi`（`Atspi-2.0.typelib`）が標準で利用可能**。
- `accesskit_unix 0.24.1` は `org.a11y.Status.IsEnabled == false` の間は AT-SPI2 ツリーを公開しない（ゼロオーバーヘッド遅延初期化）。自動ツリー検査を行う場合は、`trap` 等で確実に元の `false` へ復元する前提で一時的に `org.a11y.Status.IsEnabled` を `true` にすると、`desktop-patterns` / `ui-gallery` の全 AT-SPI2 ノードを検査できる。
