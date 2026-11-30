# 007: Phase 5 完了記録（配布・パッケージング・クロス OS CI 実機検証）

- **記録日**: 2026-11-30
- **位置づけ**: Phase 5（Linux `.deb` / `AppDir` 実機パッケージング、Wayland `app_id` / `.desktop` / SVG アイコン統合、ELF 依存・glibc 互換性解析、Windows 11 配布設計、GitHub Actions クロス OS CI テンプレート構築）の完了記録。
- **関連ブランチ**: `feat/phase5-packaging-and-ci`（`main` は事前に `6ff6a66` まで `origin/main` へ `git push` 済み）

---

## 1. Phase 5 で達成した成果

1. **Linux デスクトップ統合（`apps/ui-showcase`）**:
   - `i-slint-core` `1.19.1` 一次コードを確認のうえ、`apps/ui-showcase/src/main.rs` にて `ShowcaseWindow::new()?` 後・`ui.run()?` 前に `slint::set_xdg_app_id("dev.slintrust.ui-showcase")` を組み込み、単体テスト `ui_08_xdg_app_id_sets_cleanly` を追加。
   - Freedesktop 仕様準拠の `packaging/linux/dev.slintrust.ui-showcase.desktop`（`desktop-file-validate` 警告・エラー 0 件）とオリジナル SVG アイコン `packaging/linux/dev.slintrust.ui-showcase.svg` を作成。
2. **再現可能なパッケージングスクリプトとクロス OS 設定**:
   - `packaging/linux/build-deb.sh`（システム標準 `dpkg-deb` 使用、ELF 直接依存＋`dlopen` ランタイム依存明示、MIT＋Slint Royalty-Free `copyright` 同梱、`umask` 対策の `chmod 0755` 込み）
   - `packaging/linux/build-appdir.sh`（`AppDir` + `AppRun` 構築、`appimagetool` 導入時は `.AppImage` 自動生成）
   - `packaging/packager.toml`（CrabNebula `cargo-packager` 向け Linux `.deb`/AppImage・Windows NSIS/WiX MSI 参照設定）
   - `.github/workflows/ci.yml`（`ubuntu-22.04` glibc ベースライン＋`windows-latest` MSVC クロス OS CI・タグリリース定義）
3. **ナレッジベース整備**:
   - `docs/05-platform/packaging-and-distribution.md`（`status: verified`）を新規作成し、`docs/README.md`・`docs/references/sources.md`・`README.md` を同時更新。

---

## 2. Kubuntu 26.04 LTS 主要実測値

- **ELF 直接依存（`objdump -p`）**: `libfontconfig.so.1`, `libgcc_s.so.1`, `libm.so.6`, `libc.so.6`, `ld-linux-x86-64.so.2` の 5 本のみ（`libwayland-client`, `libxkbcommon`, `libGL`/`libEGL`/`libvulkan` は `dlopen` 動的ロード）
- **glibc シンボル要求下限**: `libc.so.6` 最大 `GLIBC_2.39`、`libm.so.6` 最大 `GLIBC_2.43`（→ ポータブル配布には `ubuntu-22.04` CI ランナーまたは `cargo-zigbuild` が必須であることを確認）
- **パッケージサイズ比較（`apps/ui-showcase`）**:
  - `release-thin`: 生 ELF `30.73 MiB` → `.deb` **`9.43 MiB`** / `.tar.gz` `12.75 MiB`
  - `release-small`: 生 ELF **`15.26 MiB`** → `.deb` **`5.82 MiB`** / `.tar.gz` `7.11 MiB`
- **実機展開・起動確認**:
  - `dpkg-deb -x` 展開バイナリ `--bench` および `AppDir/AppRun --bench` の両方で正常終了を確認。
- **ワークスペーステスト**: **51 / 51 PASS**（`app-core` 10 + `ui-gallery` 9 + `ui-kit` 24 + `ui-showcase` 8）
