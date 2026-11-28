---
title: "Slint + Rust の概要・位置づけ・強み・欠点・ライセンス詳細"
status: researched
last_updated: "2026-11-28"
slint_version: "1.19.0"
platforms: ["windows-11", "linux-kubuntu-26"]
tags: ["landscape", "slint", "architecture", "performance", "ui-ux", "license"]
---

# Slint + Rust の概要・位置づけ・強み・欠点・ライセンス詳細

## 1. Slint + Rust の概要と位置づけ

**Slint** は Rust で実装された宣言的 GUI ツールキットである。UI 構造とレイアウト・アニメーションを専用のマークアップ言語（`.slint` DSL）で記述し、アプリケーションロジックを Rust（ほか C++ / JavaScript / Python バインディングにも対応）で実装するアーキテクチャを採用している。

設計思想としては **Qt QML** の宣言的 UI に近いアプローチを取りつつ、以下の点で現代的なデスクトップ／組込み開発に適した立ち位置を占める。

- **C++ ランタイム非依存の構成が可能**: レンダラに `FemtoVG` や `Software` を選べば、純 Rust 寄りの軽量ネイティブバイナリとして配布できる。
- **コンパイル時コード生成とメモリ安全**: `.slint` 定義をビルド時にネイティブ Rust コードへコンパイルするため、UI とロジック間のプロパティ・コールバック連携が型安全に検証される。
- **デスクトップから組込みまで一貫対応**: Windows / Linux / macOS / Web (WASM) / Android / iOS / 組込みデバイス（MCU・LinuxKMS）まで同一の UI 記述方式で扱える。

### 最新の進化動向（v1.15 〜 v1.19.0）

一次情報確認日（`2026-11-28`）時点の最新リリースは **v1.19.0**（`2026-11-16` 公開）である。直近のリリースではデスクトップ UI の表現力・レイアウト・性能が大きく強化されている。

| バージョン | 主な強化ポイント（デスクトップ開発観点） |
| :--- | :--- |
| **v1.19** (`2026-11-16`) | Project files と **Slint Editions** 導入（後方互換を保ちつつ言語・性能を進化）、`backdrop-blur`（Skia / FemtoVG）、`Image` でのアニメ GIF / PNG / WebP ネイティブ再生、OS の **reduced-motion**（視差効果を減らす）設定追従 |
| **v1.18** | **`FlexboxLayout`**（`taffy` ベース）追加、実行時 z-order 変更、**`spring()` アニメーション**・パスアニメーション、コンパイラ最適化（ビルド高速化・バイナリ縮小） |
| **v1.17** | `StyledText` の実行時 Markdown パース、`drop-shadow-spread` / `inner-shadow-*`（Skia）、**`SystemTrayIcon`** ネイティブ対応、Linux / macOS でのアイドル時 CPU 負荷低減 |
| **v1.16** | **`fluent`** を全プラットフォームの既定スタイルへ変更、`swash` によるグリフラスタライズ改善、**`FemtoVGWGPURenderer`**（WGPU 統合）追加 |
| **v1.15** | 動的 **`GridLayout`**（`for` / `if` 対応）、構造体フィールドの双方向バインディング対応 |

---

## 2. アーキテクチャと開発ワークフロー（Rust ↔ `.slint`）

### 2.1 `slint-build` によるコンパイル時統合
Rust プロジェクトでは `build.rs` 内で `slint-build` クレートを使い、`.slint` ファイルを Rust コードへ事前コンパイルする構成が標準的である。これにより、`.slint` 側で定義した `in` / `out` / `in-out` プロパティや `callback` に対応する型安全なゲッター・セッター・コールバック登録メソッドが Rust 側に自動生成される。

### 2.2 リアクティブデータバインディングと仮想化リスト
- **双方向バインディング（`<=>`）**: 親子コンポーネント間やプロパティ間でリアクティブに状態を同期でき、冗長なイベント配線を減らせる。
- **`ModelRc<T>` / `VecModel<T>` と `ListView`**: 大量データの一覧表示では、Rust 側で `Rc<VecModel<T>>` 等を `ModelRc` として `.slint` の配列プロパティへ渡す。`ListView` は**ビューポート内に表示される要素だけをインスタンス化する仮想化**を行うため、数千〜数万件級のリストでもメモリと描画負荷を一定に保ちやすい。

### 2.3 スレッドモデルと非同期処理連携
Slint の UI コンポーネントおよび `ModelRc` は原則 **`!Send`** であり、メイン UI スレッド上でのみ生成・操作できる。バックグラウンドスレッド（`std::thread` や Tokio 非同期タスク）から UI を更新する場合は、以下の仕組みでメインイベントループへ処理をディスパッチする。

- `slint::invoke_from_event_loop(move || { ... })`
- `weak_handle.upgrade_in_event_loop(move |ui| { ... })`（弱参照 `Weak` のアップグレードとスレッド越境を組み合わせた安全パターン）

### 2.4 Live Preview による高速なデザイン反復
VS Code 拡張機能や `slint-viewer --auto-reload` を用いることで、**Rust 側のロジックを再コンパイルせずに `.slint` のレイアウト・配色・アニメーション変更をリアルタイム確認**できる。Rust のビルド時間を UI 調整のボトルネックにしにくい点は大きな開発体験上の利点である。

---

## 3. パフォーマンス軸: バックエンドとレンダラ構成

Slint は OS のウィンドウ・イベントループを扱う **バックエンド（Backend）** と、実際のピクセル描画を行う **レンダラ（Renderer）** を明確に分離している。

### 3.1 ウィンドウバックエンド
- **`backend-winit`（既定）**: Rust の `winit` クレートを使用。Windows（Win32）、Linux（Wayland / X11）、macOS、WASM に対応。
- **`backend-qt`**: Qt（5.15 以上）を利用してウィンドウ統合・ネイティブウィジェット風描画を行う。システムに Qt 環境が必要。
- **`backend-linuxkms`**: ウィンドウマネージャなしの Linux 環境で KMS/DRM へ直接描画（組込み向け）。

### 3.2 グラフィックスレンダラと実行時選択
実行時は環境変数 `SLINT_BACKEND` または Rust API の `BackendSelector` で組み合わせを指定できる。明示指定しない場合、コンパイルに含まれている中から原則 **Skia → FemtoVG → Software** の順でフォールバックする。

| `SLINT_BACKEND` 指定値 | バックエンド | レンダラ | グラフィックス API / 方式 |
| :--- | :--- | :--- | :--- |
| `winit-femtovg` | Winit | FemtoVG | OpenGL |
| `winit-femtovg-wgpu` | Winit | FemtoVG (WGPU) | Vulkan / Direct3D / Metal |
| `winit-skia` | Winit | Skia | OpenGL / Vulkan / Direct3D / Metal |
| `winit-skia-software` | Winit | Skia Software | CPU ソフトウェア描画（Skia） |
| `winit-software` | Winit | Software | CPU ソフトウェア描画（GPU 不要） |
| `Qt` | Qt | Qt Renderer | Qt ウィンドウ統合・描画 |

### 3.3 FemtoVG vs Skia のトレードオフ（デスクトップ開発の最重要選択）

| 比較項目 | FemtoVG (`renderer-femtovg`) | Skia (`renderer-skia`) |
| :--- | :--- | :--- |
| **バイナリサイズ** | **極小**（strip 済み最小構成で ~2–4MB 級の報告あり） | **大きい**（Skia エンジン分のサイズ増が顕著） |
| **メモリ使用量** | **低い**（シンプルな GPU テクスチャ管理） | **高め**（内部キャッシュ・高度なテキストパイプライン分） |
| **ビルド時間** | **高速**（純 Rust 寄り） | **遅くなりやすい**（プリビルド不使用時は大規模 C++ ビルド発生） |
| **C++ ツールチェーン依存** | ほぼなし | **重い**（C++ コンパイラ・Python・Ninja・bindgen 等が必要） |
| **テキスト・視覚品質** | 基本〜標準（フォントサイズや環境により描画差が出る報告あり。v1.16 で `swash` 改善） | **最高クラス**（サブピクセル AA、複雑な影 `inner-shadow-*` やベクタ描画に強い） |
| **向いている用途** | 軽量ユーティリティ、高速 CI、配布サイズ最重視 | タイポグラフィ品質や高度な視覚エフェクトを重視する本格デスクトップアプリ |

Windows 11 / Kubuntu 26 LTS で日本語フォントを美しく表示しつつ軽量さを維持できる最適解（`winit-femtovg` / `winit-femtovg-wgpu` vs `winit-skia`）は、Phase 2 の実機計測で見極める重要テーマとなる。

---

## 4. UI/UX・プラットフォーム統合軸（Windows 11 / Kubuntu 26 LTS）

### 4.1 ウィジェットスタイルとダークモード追従
Slint の標準ウィジェット（`std-widgets.slint`）の見た目は、**コンパイル時**にスタイルを選択して決定する（`SLINT_STYLE` 環境変数または `slint-build` 設定）。

- **`fluent`**（v1.16 以降のデフォルト）: Microsoft Fluent Design System 準拠
- **`material`**: Google Material Design 準拠
- **`cupertino`**: macOS / iOS 風
- **`cosmic`**: COSMIC Desktop 風
- **`qt`**: システム Qt を利用した描画
- **`native`**: ビルド対象 OS に応じて自動選択（Windows は `fluent`、macOS は `cupertino`、Linux は `qt` または `fluent` 等）

既定で OS のライト／ダークモード設定へ自動追従し、`-light` / `-dark` 接尾辞（例: `fluent-dark`）で固定することもできる。

### 4.2 標準ウィジェット（`std-widgets.slint`）
デスクトップアプリの基盤となる主要コンポーネントが標準提供されている。
- **`StandardTableView`**: カラム定義・2次元モデル・行選択・昇順／降順ソートコールバック対応
- **`TabWidget` / `Tab`**: 水平・垂直タブ切替
- **`ListView` / `StandardListView`**: 仮想化スクロールリスト
- **`PopupWindow`**: ツールチップ・ドロップダウン・ポップアップ用（`close-policy` による自動クローズ制御）
- その他、ボタン・テキスト入力（`LineEdit` / `TextEdit`）・チェックボックス・コンボボックス・スライダー等（Phase 2 の UI 見本市で網羅検証予定）

### 4.3 アクセシビリティ（AccessKit）と日本語 IME
- **アクセシビリティ**: **AccessKit** を統合しており、Qt ランタイムなしで Windows の **UI Automation** や Linux の **AT-SPI** にセマンティックツリーを公開できる。スクリーンリーダーでの読み上げやフォーカス追跡に対応する。
- **日本語 IME**: `winit` および各 OS のテキスト入力プロトコル経由で IME 入力に対応する。コミュニティ評価では Rust ネイティブ GUI の中でも IME・アクセシビリティ対応の完成度が高い部類とされる。ただし、**Windows 11（MS-IME）と Kubuntu 26 LTS（KDE Wayland / Fcitx5・IBus）での未確定文字列表示・変換候補ウィンドウの位置精度・日本語フォントフォールバックは未検証（Phase 2 で実機確認）**とする。

### 4.4 デスクトップ周辺機能と外部クレート補完

| 機能 | Slint ネイティブ対応状況 | よく併用される外部クレート / 注意点 |
| :--- | :--- | :--- |
| **システムトレイ** | **`SystemTrayIcon` ネイティブ対応（v1.17+）** | Linux では **StatusNotifierItem** 仕様が必須（KDE Plasma の KStatusNotifierItem と親和性が高い一方、旧 X11 トレイ非対応）。`Window` と Global 状態は自動共有されない点に注意 |
| **ネイティブファイルダイアログ** | 標準 UI としては外部連携が一般的 | **`rfd`** クレートを使用。メイン UI スレッドでの同期呼び出しによるブロック／デッドロックを避けるため、非同期呼び出し＋`invoke_from_event_loop` で結果を戻す設計が重要 |
| **OS ネイティブメニューバー** | 基本機能・ショートカット拡充中 | OS ネイティブのトップメニューバーを厳密に統合したい場合は **`muda`** 等と組み合わせ、選択状態・有効／無効を Slint 側と手動同期するケースがある |
| **マルチウィンドウ** | 複数 `Window` 生成に対応 | ウィンドウ間の状態は Rust 側で明示的に共有する。環境（Windows 11 の特定 `winit` 設定等）によっては非フォーカスウィンドウの再描画遅延が報告されることがあり、実機確認が必要 |

---

## 5. Slint + Rust の強みと欠点・現実的な制約

### 強み
1. **軽快なパフォーマンスと省リソース**: Electron のようなブラウザ同梱がなく、起動速度・メモリ消費・配布サイズ（特に FemtoVG 構成）に優れる。
2. **宣言的 UI + Live Preview による快適な UI 開発**: `.slint` による見通しのよいレイアウト（`FlexboxLayout` / 動的 `GridLayout`）と双方向バインディング、Rust 再ビルド不要のプレビュー。
3. **Rust の型・メモリ安全性と並行処理性能**: 重いローカル処理・ファイル I/O・データ処理を安全かつ高速に実装可能。
4. **Rust ネイティブ系屈指の IME・アクセシビリティ実績**: AccessKit 統合と IME 対応により、実用日本語デスクトップアプリの土台がある。
5. **単一バイナリ配布適性と Linux WebView 問題の回避**: Tauri 等で問題になりやすい Linux WebKitGTK（Wayland + NVIDIA の DMA-BUF 衝突等）の影響を受けない。

### 欠点・注意点
1. **二重の学習コスト**: Rust 本体の所有権・非同期・イベントループ制約に加え、独自 DSL（`.slint`）の文法とイディオムを学ぶ必要がある。
2. **デスクトップ周辺機能の外部クレート連携**: ファイルダイアログ（`rfd`）や高度なネイティブメニュー（`muda`）等は別途選定・統合設計が必要。
3. **スタイル決定がコンパイル時**: 実行時に `fluent` と `material` を動的に丸ごと切り替える用途には向かない（ライト／ダーク切替やカスタムテーマ変数は別途設計可能）。
4. **Skia 採用時のビルド・サイズ負荷**: 最高品質の描画を求めて Skia を選ぶと、C++ ツールチェーン依存・ビルド時間増・バイナリ肥大化のトレードオフが発生する。
5. **既製 UI エコシステムの規模**: Web（React / Tailwind 等）や Qt に比べると、サードパーティ製リッチコンポーネント（高機能データグリッド、リッチテキストエディタ等）の選択肢は限られる。
6. **トリプルライセンスの確認が必須**: MIT/Apache-2.0 単一ではないため、配布形態に応じたライセンス選択と条件遵守が必要。

---

## 6. トリプルライセンス詳細と本リポジトリでの運用方針

Slint 本体は **トリプルライセンス** で提供されており、利用者はアプリの公開形態・ターゲットプラットフォームに応じて以下から 1 つを選択する。

| 観点 | Royalty-Free License (`LicenseRef-Slint-Royalty-free-2.0.md`) | GNU GPLv3 | Commercial License |
| :--- | :--- | :--- | :--- |
| **主な対象アプリ** | プロプライエタリ（クローズドソース）なデスクトップ / モバイル / Web アプリ | OSS（オープンソース）アプリ全般 | プロプライエタリ（組込み含む）／帰属表示なしにしたいアプリ |
| **費用** | 無料（ロイヤリティなし） | 無料 | 有料（`https://slint.dev/pricing` 参照） |
| **組込み（Embedded）** | **不可（除外）** | 可 | 可 |
| **ソースコード公開義務** | なし | **あり（結合成果物全体に GPLv3 適用）** | なし |
| **帰属表示（Attribution）** | **必須**（下記条件のいずれか） | GPLv3 条項に従う | 不要 |
| **主な禁止・制限事項** | 組込み利用不可、Slint 単体のライブラリ／フレームワークとしての再配布不可 | コピーレフト遵守 | 契約条項に従う |

### Royalty-Free License の帰属表示条件
デスクトップアプリをプロプライエタリで無料配布する場合、以下の**いずれか一方**を満たす必要がある。
1. アプリのトップレベルメニューからアクセス可能な「About」画面・ダイアログ・スプラッシュ画面に **`AboutSlint` ウィジェット** を表示する。
2. ユーザーがアプリを入手する公開 Web ページ（ダウンロードページ等）に **Slint の帰属バッジ** を表示する。

### 本リポジトリ（SlintRust）での運用方針
- 本リポジトリのオリジナル文書・ソースコードは **MIT License**（`LICENSE` 参照）とする。
- Phase 2 以降で Slint をリンクしたアプリを構築・配布する場合は、`AboutSlint` ウィジェットを標準で組み込み、選択した Slint ライセンス（GPLv3 または Royalty-Free License）の条件を明記・遵守する。最新かつ正確な法的条項は、配布前に必ず Slint 公式リポジトリのライセンス原文を確認すること。

---

## 7. Phase 2 以降の実機確認項目

本記事は一次情報に基づく机上調査（`status: researched`）である。以下は Windows 11 および Kubuntu 26 LTS（KDE Plasma・Wayland / X11）の実機で検証し、`docs/03-ui-ux/`・`docs/04-performance/`・`docs/05-platform/` へ `verified` ナレッジとして反映する。

- [ ] `winit-femtovg` / `winit-femtovg-wgpu` / `winit-skia` / `winit-software` ごとの起動時間・アイドル RAM・1万件 `ListView` スクロール時の応答性・リリースバイナリサイズ・ビルド時間を Windows 11 と Kubuntu 26 LTS で実測
- [ ] Windows 11（MS-IME）および Kubuntu 26 LTS（KDE Wayland / X11・Fcitx5 / IBus）での日本語入力（プリエディット下線・変換候補ウィンドウ追従・確定時の挙動）を検証
- [ ] FemtoVG vs Skia での日本語フォント描画品質（可読性・サブピクセル・HiDPI 125%/150% 分数スケーリング）を比較
- [ ] OS ダークモード切替時の `fluent` / `native` スタイル自動追従を Windows 11 と KDE Plasma で確認
- [ ] `SystemTrayIcon`（KDE KStatusNotifierItem / Windows タスクトレイ）、`rfd` 非同期ファイルダイアログ、マルチウィンドウ時の再描画・フォーカス挙動を確認
- [ ] AccessKit によるスクリーンリーダー（Windows ナレーター / Linux Orca 等）の読み上げ・フォーカス移動を確認
- [ ] `AboutSlint` ウィジェットの組み込みと表示確認

---

## 8. 参考情報

最終確認日: `2026-11-28`

- Slint 公式サイト: https://slint.dev/
- Slint 公式ドキュメント（バックエンド・レンダラ・スタイル・`std-widgets.slint`・Rust API）: https://docs.slint.dev/
- Slint GitHub リポジトリ（ソースコード・ライセンス原文）: https://github.com/slint-ui/slint
- Slint Releases（v1.19.0 ほか変更履歴）: https://github.com/slint-ui/slint/releases
- Slint 公式ブログ（v1.15〜v1.19 リリース記事）: https://slint.dev/blog
- Slint ライセンス・料金ページ: https://slint.dev/pricing
- AccessKit 公式サイト: https://accesskit.dev/
