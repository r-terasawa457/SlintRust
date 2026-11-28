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
