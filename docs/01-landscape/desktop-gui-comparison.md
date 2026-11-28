---
title: "デスクトップ GUI 開発の主流手法と多角的比較"
status: researched
last_updated: "2026-11-28"
slint_version: "1.19.0"
platforms: ["windows-11", "linux-kubuntu-26"]
tags: ["landscape", "comparison", "performance", "ui-ux", "license"]
---

# デスクトップ GUI 開発の主流手法と多角的比較

## 1. 本記事の目的と評価軸

本記事は、**Windows 11** および **Linux（Kubuntu 26 LTS / KDE Plasma・Wayland / X11）** をターゲットとしたデスクトップアプリ開発において、現在主流の GUI 開発手法を多角的に比較し、**Slint + Rust** の立ち位置を客観的に把握するための整理である（一次情報確認日: `2026-11-28`）。

本プロジェクトでは、以下の 2 軸を最優先の評価基準とし、あわせて開発・運用上の現実的な観点を評価する。

1. **パフォーマンス軸**: 起動速度、アイドル時／高負荷時のメモリ使用量、配布バイナリ／インストーラサイズ、描画方式（GPU アクセラレーション・WebView・ソフト描画）、大量データやアニメーション時の応答性
2. **使いやすいグラフィカル UI 軸**: 操作感・ネイティブ感・デザイン自由度、日本語入力（IME の未確定文字列・変換候補ウィンドウ追従）、日本語フォント描画、HiDPI・分数スケーリング、システムテーマ（ダークモード）追従、キーボード操作・アクセシビリティ（スクリーンリーダー）、Windows 11 と Kubuntu（KDE Wayland / X11）間の挙動差
3. **開発体験・配布・ライセンス軸**: 言語・UI 定義の学習コスト、ホットリロード／プレビュー、クロスプラットフォーム配布の容易さ、OSS・商用利用時のライセンス条件

> **注記（机上調査と実測の分離）**: 本記事の数値（メモリ使用量、インストーラサイズ、起動時間等）は、公式ドキュメントおよび広く知られたコミュニティ評価に基づく**一般的な目安レンジ**である。実際の値はアプリ構成・依存ライブラリ・OS 設定によって大きく変動するため、本プロジェクトでの確定値は Phase 2 以降の実機検証で計測・更新する。

---

## 2. 現代デスクトップ GUI 開発の 4 大アプローチ分類

現在のクロスプラットフォーム・デスクトップ GUI 開発は、描画基盤とエコシステムの観点から大きく 4 つのアプローチに分類できる。

1. **Web 技術ベース**: ブラウザエンジン（同梱 Chromium または OS 標準 WebView）上に HTML/CSS/JS で UI を構築する手法
   - 代表例: **Electron**, **Tauri 2.0**
2. **ネイティブ・クロスプラットフォーム成熟枠**: 長年のデスクトップ実績を持つ非 Web・非 Rust 系のクロスプラットフォームツールキット
   - 代表例: **Qt 6 (C++ / QML)**, **Flutter Desktop**, **Avalonia UI**
3. **Rust ネイティブ GUI 枠**: Rust を主言語とし、GPU レンダラや OS WebView 上で軽量・メモリ安全に UI を構築する手法
   - 代表例: **Slint**, **iced**, **egui**, **GPUI**, **Dioxus**
4. **OS ネイティブ基準枠（参考比較）**: 単一 OS／単一デスクトップ環境に特化した標準フレームワーク。「OS らしい見た目・操作性」の基準点として位置づける
   - 代表例: **WinUI 3**（Windows 11）, **GTK4 + Libadwaita / Qt + Kirigami**（Linux）

---

## 3. 横断比較マトリクス

| 手法 | カテゴリ | 主言語 / UI 定義 | 描画方式 | 起動・メモリ・サイズ傾向（目安） | 日本語 IME・アクセシビリティ | Win11 / KDE(Wayland) 適性 | 主なライセンス | 主な向いている用途 |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **Electron** | Web ベース | JS/TS + HTML/CSS | 同梱 Chromium + Node.js | 起動 1–3 秒 / RAM ~150–400MB / 配布 ~100–150MB+ | ◎（ブラウザ標準で安定） | ◎（OS 間で描画差が極めて少ない） | MIT | 複雑・リッチな商用アプリ、Web 資産流用 |
| **Tauri 2.0** | Web ベース | Rust + HTML/CSS/JS | OS WebView（WebView2 / WebKitGTK） | 起動 <0.5 秒 / RAM ~30–60MB / 配布 ~3–10MB（※） | ◎（WebView 経由で強力） | △〜○（Linux KDE Wayland + NVIDIA の WebKitGTK 要注意） | MIT / Apache-2.0 | Web UI 資産を活かしつつ軽量化したいアプリ |
| **Qt 6 (C++/QML)** | 成熟クロス | C++ / QML (JS) | Qt Scene Graph（GPU / ネイティブ統合） | 起動高速 / 低メモリ / ランタイム同梱要 | ◎（長期実績あり） | ◎（KDE Plasma 自体が Qt 基盤で Wayland 最強格） | LGPLv3 / GPLv3 / 商用 | 高性能デスクトップ、組込み、KDE 親和アプリ |
| **Flutter Desktop** | 成熟クロス | Dart / Widget Tree | Skia / Impeller 自前描画 | 起動速め / 中程度 RAM / ランタイム同梱 | ○〜△（Linux IME・Wayland は設定差あり） | ○（Linux は GTK/GLFW エンベッダ経由で工夫が必要な場合あり） | BSD-3-Clause | モバイル＋デスクトップ共通 UI アプリ |
| **Avalonia UI** | 成熟クロス | C# / F# + XAML | SkiaSharp（Win は D2D 最適化） | 起動速め / 中〜やや高 RAM（.NET GC） | ○（デスクトップ実績豊富） | ○（X11/Wayland ネイティブバックエンドあり） | MIT | .NET / WPF 経験者の業務・エンタープライズ UI |
| **Slint** | Rust ネイティブ | Rust + `.slint` DSL | Skia / FemtoVG (GL・WGPU) / Software / Qt | 起動高速 / 低〜中メモリ / ~2–4MB 級（FemtoVG 時）〜大（Skia 時） | ○（Rust ネイティブ系で IME・AccessKit 実績が高い） | ○（`winit` Wayland/Win32 対応。実機検証要） | GPLv3 / Royalty-Free（帰属要） / 商用 | 軽量・高速・宣言的 UI・Rust 採用アプリ全般 |
| **iced** | Rust ネイティブ | Rust（Elm アーキテクチャ） | `wgpu` / `tiny-skia` | 起動高速 / 低メモリ / 単一バイナリ | △〜○（IME・AccessKit 改善進行中） | ○（COSMIC デスクトップで Wayland 実績増加中） | MIT | 型安全な状態管理を重視する純 Rust アプリ |
| **egui** | Rust ネイティブ | Rust（IMGUI） | `glow` (OpenGL) / `wgpu` | 起動高速 / 低メモリ / 単一バイナリ | ○（IMGUI ながら AccessKit・IME に注力） | ○（開発ツール用途で安定。ネイティブ風 UI とは別思想） | MIT / Apache-2.0 | 開発ツール、デバッグ UI、ゲームエディタ、試作 |
| **GPUI** | Rust ネイティブ | Rust（GPU Retained） | カスタム GPU レンダラ | 極めて高速 / 低〜中メモリ | ○（エディタ用途重視で整備進行中） | ○（Zed 向けに最適化。汎用 UI 部品は発展途上） | Apache-2.0 | コードエディタ、超高速テキスト・開発ツール |
| **Dioxus** | Rust（WebView/実験ネイティブ） | Rust（React 風 `rsx!`） | OS WebView（既定）／Blitz（実験的） | Tauri に近い（WebView 構成時） | ◎（WebView 構成時） | △〜○（Linux WebKitGTK 構成時は Tauri と同系統の注意点） | MIT / Apache-2.0 | React 感覚で書きたい Rust フルスタック／デスクトップ |
| **WinUI 3** | OS ネイティブ（参考） | C# / C++ + XAML | Windows App SDK / DirectComposition | OS ネイティブ最適化 | ◎（Windows 標準） | Windows 11 専用（Linux 不可） | MIT 等 | Windows 11 専用ネイティブ UI（Fluent 原典） |
| **GTK4 / Kirigami** | OS ネイティブ（参考） | C / Rust / C++ | GSK (Vulkan/GL) / Qt Quick | OS ネイティブ最適化 | ◎（Linux 標準） | Linux 最良（Windows でのネイティブ感・配布は手間あり） | LGPLv2.1+ 等 | Linux 専用ネイティブアプリ |

※ Tauri 2.0 の配布サイズは OS 標準 WebView を前提とした目安。Windows で WebView2 固定ランタイムをオフライン同梱する場合は ~120MB+ に増加する。

---

## 4. カテゴリ別詳細分析（メリット・デメリット・注意点）

### 4.1 Web 技術ベース

#### Electron
- **仕組み**: アプリごとに **Chromium** と **Node.js** ランタイムを丸ごと同梱する。
- **メリット**:
  - Windows / Linux 間でブラウザエンジン差異がなく、ピクセル単位で一貫した描画を得られる。
  - HTML/CSS/TypeScript・npm の膨大な UI ライブラリやツール群をそのまま活用でき、開発人員・情報量が圧倒的。
  - 日本語 IME やアクセシビリティ（ARIA / スクリーンリーダー）がブラウザ品質で安定している。
  - MIT ライセンスで商用・OSS とも扱いやすい。
- **デメリット・注意点**:
  - 最小構成でもインストーラが **~100–150MB+**、アイドル時メモリが **~150–400MB**、起動に **1–3 秒** 程度かかりやすく、「軽快なデスクトップアプリ」という要件とは相反しやすい。
  - マルチプロセス構造（レンダラ・GPU・Node.js 等）による常駐コストが高い。

#### Tauri 2.0
- **仕組み**: バックエンドを **Rust** で記述し、UI 描画は **OS 標準の WebView**（Windows: WebView2、Linux: WebKitGTK、macOS: WKWebView）に委譲する。v2 で iOS / Android にも対応した。
- **メリット**:
  - Chromium を同梱しないため、インストーラは **~3–10MB**、アイドル RAM は **~30–60MB**、起動 **<0.5 秒** と Electron 比で大幅に軽量化できる。
  - 計算・ファイル処理等の重い処理を Rust で高速・安全に実装でき、セキュリティ境界（権限モデル）も明確。
  - ブラウザエンジンを使うため、日本語 IME やアクセシビリティは高い完成度をそのまま享受できる。
  - MIT / Apache-2.0 のパーミッシブライセンス。
- **デメリット・注意点（特に Kubuntu 26 LTS / KDE Wayland 向け）**:
  - OS ごとに WebView エンジンが異なる（Windows の Chromium 系 WebView2 vs Linux の WebKit 系 WebKitGTK）ため、CSS・フォント・スクロール挙動の微妙な差異検証が必要になる。
  - **Linux（KDE Plasma / Wayland）+ NVIDIA プロプライエタリドライバ環境**では、WebKitGTK の DMA-BUF レンダラと KWin の Explicit Sync プロトコルが衝突し、起動時の白画面・激しいちらつき・`Gdk-Message: Error 71 (Protocol error)` によるクラッシュが発生する既知の課題がある。実運用では環境変数 `__NV_DISABLE_EXPLICIT_SYNC=1` や `WEBKIT_DISABLE_DMABUF_RENDERER=1`（最終手段として `WEBKIT_DISABLE_COMPOSITING_MODE=1`）による回避策をコード側・起動ラッパー側で考慮する必要がある。
  - Web フロントエンド（JS/TS ビルドチェーン）と Rust の 2 言語・2 エコシステムを保守する必要がある。

---

### 4.2 ネイティブ・クロスプラットフォーム成熟枠

#### Qt 6 (C++ / QML)
- **仕組み**: バックエンドに C++、宣言的 UI 層に QML（JavaScript 統合）を用い、ハードウェアアクセラレーション対応の Scene Graph で描画する。
- **メリット**:
  - **Linux / KDE / Wayland の実質的なゴールドスタンダード**。Kubuntu が採用する KDE Plasma 自体が Qt 製であり、Wayland プロトコル・分数スケーリング・IME・システムテーマとの親和性が極めて高い。
  - ネイティブ C++ ベースのため起動速度・メモリ効率はトップクラス。
  - ウィジェット・グラフ・マルチメディア・国際化など標準ライブラリが極めて充実している。
- **デメリット・注意点**:
  - C++ の学習コスト・メモリ安全性リスク・ビルド環境（CMake 等）の複雑さがある。
  - **デュアルライセンス（LGPLv3 / GPLv3 / 有償商用）の法務管理**が煩雑。プロプライエタリで無料利用するには LGPL の動的リンク要件（ユーザーによる Qt ライブラリ差し替え可能性の確保等）を満たす必要があり、一部モジュールは GPL 専用となっている。

#### Flutter Desktop
- **仕組み**: AOT コンパイルされた Dart と、独自レンダリングエンジン（Skia / Impeller）で OS ネイティブ部品を使わず全 UI を自前描画する。
- **メリット**:
  - **BSD-3-Clause** ライセンスで商用利用の制約がほぼない。
  - モバイル（iOS/Android）とデスクトップで単一コードベース・同一デザインの UI を構築できる。
  - Impeller の導入等により描画ジャンクが抑えられ、アニメーション性能も高い。
- **デメリット・注意点**:
  - Linux デスクトップは GTK / GLFW エンベッダ経由で動作しており、Wayland のネイティブ統合・分数スケーリング・日本語 IME・マルチウィンドウ管理など、デスクトップ固有の細部では Qt に比べて追加の工夫が必要になる場面がある。
  - Dart ランタイムやウィジェットツリーのオーバーヘッドにより、純粋なネイティブ C++/Rust 系よりベースラインメモリはやや増えやすい。

#### Avalonia UI
- **仕組み**: .NET（C# / F#）上で動作し、WPF に着想を得た XAML + MVVM パターンで UI を定義、SkiaSharp（Windows では Direct2D 最適化）で描画する。
- **メリット**:
  - **MIT ライセンス**で無料・商用利用の懸念がない（有償サポートは任意）。
  - XAML によるデータバインディングやスタイル設計が成熟しており、業務系・複雑なデスクトップ画面に強い。
  - Linux 向けに X11 / Wayland のネイティブバックエンドを備える。
- **デメリット・注意点**:
  - .NET ランタイムおよびガベージコレクション（GC）に起因するベースラインメモリ消費・メモリスパイクがあり、極限の省メモリ志向では C++/Rust 系に一歩譲る。

---

### 4.3 Rust ネイティブ GUI 枠

Rust の GUI エコシステムは急速に進化しているが、実運用デスクトップアプリ（特に日本語環境）では **「日本語 IME の未確定文字列・変換候補ウィンドウ追従」** と **「AccessKit 等によるスクリーンリーダー（アクセシビリティ）対応」** が共通の関門となる。コミュニティの継続的評価（*State of Rust GUI* 等の検証）でも、これらが実用性の分水嶺として重視されている。

#### Slint
- **パラダイム**: Retained-mode + 独自宣言的 UI 言語（`.slint` DSL、QML 的アプローチ）。
- **メリット**:
  - Rust ネイティブ GUI の中で、**日本語 IME 対応と AccessKit によるアクセシビリティ対応の実績が高い**。
  - `FemtoVG`（軽量純 Rust 寄り・最小 ~2–4MB 級）と `Skia`（高品質テキスト・エフェクト）など用途に応じてレンダラを選択できる。
  - Live Preview や `ListView` 仮想化など、実用デスクトップ開発に必要な機能が揃っている。
- **デメリット・注意点**:
  - トリプルライセンス（GPLv3 / Royalty-Free＋帰属表示 / 商用）の理解と遵守が必須。
  - Rust に加えて `.slint` DSL の学習が必要。詳細は [slint-rust-positioning.md](slint-rust-positioning.md) を参照。

#### iced
- **パラダイム**: Elm アーキテクチャ（`Message → Update → View` の単方向データフロー）。MIT ライセンス。
- **メリット**:
  - 純 Rust のみで UI と状態を型安全に記述でき、状態不整合が起きにくい。
  - System76 の Linux デスクトップ環境 **COSMIC** に採用されており、Wayland 含む実用投入と開発が活発。
- **デメリット・注意点**:
  - カスタムウィジェット実装は内部パイプラインの理解が求められ、高度なレイアウトや日本語 IME・AccessKit 対応は改善途上の領域が残る。

#### egui
- **パラダイム**: Immediate-mode（IMGUI: 毎フレームコードロジックから UI を再構築）。MIT / Apache-2.0。
- **メリット**:
  - 状態同期のボイラープレートが少なく、開発速度が非常に高い。
  - IMGUI でありながら AccessKit 統合や IME 対応にも注力しており、開発ツール・デバッグオーバーレイ・ゲームエディタ用途では非常に優秀。
- **デメリット・注意点**:
  - OS ネイティブ風のデスクトップアプリ表現や複雑なフォーカス／タブ移動、待機時リソース最適化の設計思想が Retained-mode 系と異なり、一般向けデスクトップアプリには向き不向きがある。

#### GPUI
- **パラダイム**: 高速コードエディタ **Zed** の開発チームによる GPU ネイティブ Retained-mode（Apache-2.0）。
- **メリット**:
  - GPU 直接描画とマルチスレッド最適化により、大量テキスト描画・スクロール・アニメーション性能が極めて高い。
- **デメリット・注意点**:
  - Zed エディタの要件に強く最適化されており、汎用デスクトップアプリ向けの標準ウィジェット群や独立ドキュメント・エコシステムはまだ発展途上。

#### Dioxus
- **パラダイム**: React 風コンポーネントマクロ（`rsx!`）＋仮想 DOM。MIT / Apache-2.0。
- **メリット**:
  - React 経験者が Rust で直感的に書ける。Desktop は既定で OS WebView を利用するため、日本語 IME とアクセシビリティがブラウザ品質で動作する。
- **デメリット・注意点**:
  - WebView ベースのため、メモリ消費や Linux WebKitGTK 固有の挙動（Wayland + NVIDIA 等）を Tauri と同様に引き継ぐ。独自ネイティブレンダラ（Blitz）も開発中だが実験的段階。

---

### 4.4 OS ネイティブ基準枠（参考比較）

- **WinUI 3（Windows 11 専用）**: Microsoft の Fluent Design System の原典であり、Windows 11 における「使いやすい標準 UI パーツ」の基準点。Phase 2 で構築する UI パーツ見本市の設計リファレンスとして参照する価値が高いが、Linux 非対応のためクロスプラットフォーム主力にはならない。
- **GTK4 + Libadwaita / Qt + Kirigami（Linux 標準）**: GNOME / KDE それぞれのネイティブ UX の基準点。Linux 単体では最良の統合を得られるが、Windows 11 でのネイティブ感・配布負荷まで含めた両 OS 均等サポートでは制約が生じる。

---

## 5. 用途・観点別の選定指針と Slint + Rust を検証する理由

| 重視する条件・用途 | 有力な選択肢 | 理由 |
| :--- | :--- | :--- |
| Web フロント資産・既製 UI ライブラリを最優先 | **Electron** / **Tauri 2.0** | HTML/CSS/JS エコシステムをそのまま活用可能。軽量化重視なら Tauri 2.0 |
| KDE / Linux 統合と絶対性能が最優先（C++ 可） | **Qt 6 (C++/QML)** | KDE と同一基盤・Wayland 最高水準。ただし LGPL/商用ライセンス管理が必要 |
| モバイルとデスクトップを同一コードで展開 | **Flutter Desktop** / **Tauri 2.0** | モバイル＋デスクトップの共通化実績が豊富 |
| .NET / C# / WPF の業務アプリ資産がある | **Avalonia UI** | MIT で商用安心、XAML/MVVM の資産を Linux へ展開可能 |
| 開発ツール・社内ユーティリティを最速で作る | **egui** | IMGUI による圧倒的な試作速度 |
| **軽量・高速・単一バイナリ・Rust の安全性・宣言的 UI・日本語 IME / アクセシビリティを両立したい** | **Slint + Rust** | WebView の OS 差異・NVIDIA/WebKitGTK 問題を避けつつ、Rust ネイティブ系の中で実用 UI 要件（IME・AccessKit・宣言的レイアウト・Live Preview）のバランスが最も良い |

本プロジェクトでは、**「Windows 11 と Kubuntu 26 LTS（KDE）の両方で軽快に動き、WebView 依存の環境差や Electron 級のメモリ消費を避けつつ、使いやすいモダン UI をメモリ安全に構築する」**という目的の交点として **Slint + Rust** を選定し、Phase 2 以降で実機検証を行う。

---

## 6. Phase 2 以降の実機確認項目

本記事は一次情報に基づく机上調査（`status: researched`）である。以下の項目は Phase 2（UI 見本市アプリ構築）および Phase 3（ベンチマーク検証）にて実機確認を行う。

- [ ] Windows 11 および Kubuntu 26 LTS（KDE Wayland / X11）での Slint アプリ起動時間・アイドル時メモリ・大量リスト描画時メモリ・バイナリサイズの実測（可能であれば Tauri / 最小サンプルとの比較）
- [ ] Windows 11（MS-IME）および Kubuntu 26 LTS（Fcitx5 / IBus・Wayland / X11）での日本語入力（未確定文字列表示・変換候補ウィンドウ追従・確定挙動）の検証
- [ ] HiDPI および分数スケーリング（125% / 150%）環境でのテキスト・UI 描画鮮明度の確認
- [ ] Windows 11 / KDE Plasma のシステムダークモード切替への自動追従確認
- [ ] Windows ナレーターおよび Linux スクリーンリーダーでの AccessKit 連携動作確認

---

## 7. 参考情報

最終確認日: `2026-11-28`

### 一次情報（公式ドキュメント・リポジトリ）
- Slint 公式サイト: https://slint.dev/
- Slint 公式ドキュメント: https://docs.slint.dev/
- Slint GitHub リポジトリ: https://github.com/slint-ui/slint
- Electron 公式サイト: https://www.electronjs.org/
- Tauri v2 公式ドキュメント: https://v2.tauri.app/
- Qt 公式サイト / ドキュメント: https://www.qt.io/ , https://doc.qt.io/
- Flutter Desktop 公式ドキュメント: https://docs.flutter.dev/platform-integration/desktop
- Avalonia UI 公式サイト: https://avaloniaui.net/
- iced 公式サイト / GitHub: https://iced.rs/ , https://github.com/iced-rs/iced
- egui GitHub リポジトリ: https://github.com/emilk/egui
- GPUI 公式サイト / Zed リポジトリ: https://www.gpui.rs/ , https://github.com/zed-industries/zed
- Dioxus 公式サイト: https://dioxuslabs.com/
- WinUI 3 公式ドキュメント: https://learn.microsoft.com/en-us/windows/apps/winui/winui3/
- GTK 公式サイト: https://www.gtk.org/
- AccessKit 公式サイト: https://accesskit.dev/

### コミュニティ評価・参考情報
- Rust GUI エコシステムにおける IME・アクセシビリティ評価（*State of Rust GUI* 等のコミュニティ継続調査・2025–2026 年時点の議論を参考に傾向を整理。実機挙動は Phase 2 で独自検証予定）
- Tauri / WebKitGTK の Linux（KDE Wayland + NVIDIA）環境における DMA-BUF / Explicit Sync 回避策（Tauri 公式ドキュメント・GitHub Issue 議論、2026-11-28 確認）
