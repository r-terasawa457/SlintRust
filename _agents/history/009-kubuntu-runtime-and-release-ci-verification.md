# 009: Kubuntu 26.04 実機持ち越し検証 ＆ CI リリース成果物（`workflow_dispatch`）実測

- **記録日**: 2026-11-30
- **位置づけ**: Phase 4/5 の持ち越し検証（`ui-showcase` 4 レンダラ実機比較、`backdrop-blur` ON/OFF 60 FPS 計測、AT-SPI2 実機アクセシビリティツリー検査、GitHub Actions `workflow_dispatch` リリース成果物生成・`GLIBC` 下限実測）の完了記録。
- **関連ブランチ**: `perf/kubuntu-showcase-and-release-ci`

---

## 1. 実施した機能追加・検証

1. **`apps/ui-showcase` 実機計測フック＆マルチレンダラ feature 追加**:
   - `apps/ui-showcase/Cargo.toml`: `wgpu = ["slint/renderer-femtovg-wgpu"]`, `skia = ["slint/renderer-skia"]` をオプショナル追加（デフォルトビルドへの影響ゼロ）。
   - `apps/ui-showcase/ui/main.slint` / `src/main.rs`: `pro-blur-enabled` プロパティ連動と `--perf-probe`（`--section`, `--pro-sub-tab`, `--blur`, `--redraw-frames`, `--auto-exit-ms`）および Linux `/proc/self/status` メモリ計測を追加。
2. **Kubuntu 26.04 LTS（KDE Wayland / 115% HiDPI `1472×920`）4 レンダラ ＆ `backdrop-blur` 実機計測**:
   - バイナリサイズ（`release-thin` + `--features skia,wgpu`）: `42.10 MiB` (`44,141,856 B`)
   - Workspace 初期表示: `winit-femtovg` 最速（`first_frame 159.5 ms`, `VmRSS 144.8 MiB`）、`winit-software` 最省メモリ（`VmRSS 72.3 MiB`, `Peak 82.1 MiB`）。
   - `backdrop-blur: 14px` 60 フレーム連続描画（ON vs OFF）:
     - `winit-femtovg`: `2.59 ms` (P95 `2.95 ms`, `60.11 FPS`) vs `2.57 ms` (`59.99 FPS`)
     - `winit-femtovg-wgpu`: `3.43 ms` (P95 `3.73 ms`, `59.87 FPS`) vs `3.47 ms` (`60.18 FPS`)
     - `winit-skia`: `3.63 ms` (P95 `4.08 ms`, `60.04 FPS`) vs `3.14 ms` (`60.03 FPS`)
     - `winit-software`: 半透明フォールバック（`VmRSS 72.6 MiB`）
3. **`apps/ui-showcase` AT-SPI2 アクセシビリティツリー実機検査**:
   - `org.a11y.Status.IsEnabled` を一時有効化→確実に元状態（`false`）へ復元し、5 セクション（`workspace` 110 / `data` 251 / `inputs` 110 / `dnd` 110 / `pro` 177 ノード）を検査。
   - 10k DataGrid / 100k LogViewer でも仮想化により AT-SPI2 ノード爆発が起きないことを確認。Inspector の `Switch`（`toggle button`）に `accessible-label` を付与すべき改善点も特定。
4. **GitHub Actions `workflow_dispatch` リリース成果物実測（Run `#46396596408`）**:
   - Linux (`ubuntu-22.04`, 7m27s): `.deb` **`9.55 MiB`** / `.tar.gz` `12.76 MiB` / 生 ELF `30.74 MiB`。`objdump -p` で **`GLIBC_2.34` / `GLIBC_2.35`** 下限を実証（Kubuntu 26.04 ビルドの `GLIBC_2.39` / `GLIBC_2.43` との差を一次確認）、Kubuntu 26.04 上で前方互換起動（`--bench`）を確認。
   - Windows (`windows-latest`, 9m7s): `release-thin` + `windows-gui-subsystem` + `.ico`/`VERSIONINFO` 検証済み `.exe` **`24.01 MiB`** / `.zip` **`9.94 MiB`**。
5. **ユーザー実機対話検証（Kubuntu 26.04 LTS / KDE Wayland）**:
   - **Fcitx5 日本語 IME 変換確定 `Enter`**: `Command Palette` / `AutoSuggestBox` / `TagInput` / `DataGrid` インライン編集すべて問題なし（誤送信なし）。
   - **Drag&Drop（`ReorderableList` / `KanbanBoard`）**: 動作問題なし。UX 改善メモとして「ドラッグ並び替え中のプレビュー表示があるとさらに良い」を記録。
   - **`.deb` 実機インストール＆ランチャー起動**: Ubuntu 22.04 CI 生成 `slintrust-ui-showcase_0.1.0_release-thin_amd64.deb` を `sudo apt install` でインストールし、KDE アプリケーションランチャーからの起動を確認。
6. **ドキュメント更新**:
   - `docs/03-ui-ux/phase4-showcase-verification.md`・`docs/05-platform/packaging-and-distribution.md` を更新。
