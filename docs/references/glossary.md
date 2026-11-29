---
title: "用語集"
status: researched
last_updated: "2026-11-30"
slint_version: "1.19.1"
platforms: ["windows-11", "linux-kubuntu-26"]
tags: ["references", "glossary"]
---

# 用語集

Slint・Rust・デスクトップ GUI 開発を学ぶ過程で登場する主要用語を整理します。

| 用語 | カテゴリ | 概要 |
| :--- | :--- | :--- |
| Slint | GUI | Rust で実装された宣言的 UI ツールキット（`.slint` マークアップ言語 + Rust/C++/JS/Python バインディング） |
| Retained-mode | GUI アーキテクチャ | UI 要素のツリーと状態をフレームワーク側が保持し、差分に応じて再描画する方式（Slint, Qt, iced, GPUI 等） |
| Immediate-mode (IMGUI) | GUI アーキテクチャ | 毎フレーム描画コードを実行して UI を構築する方式。試作が速くツール系に強い（egui 等） |
| バックエンド（Backend） | Slint / 描画 | OS のウィンドウ作成・イベントループ・入力イベントを受け持つ層（Slint では `winit`, `qt`, `linuxkms` 等） |
| レンダラ（Renderer） | Slint / 描画 | UI の図形・テキスト・影などを GPU や CPU で描画する層（Slint では `Skia`, `FemtoVG`, `Software` 等） |
| Winit | Rust / ウィンドウ | Rust のクロスプラットフォーム・ウィンドウ管理クレート。Windows (Win32) / Linux (Wayland・X11) / macOS に対応 |
| FemtoVG | 描画 | 軽量な 2D ベクタ描画ライブラリ。Slint では OpenGL または WGPU バックエンドで利用可能 |
| Skia | 描画 | Google 開発の高機能 2D グラフィックスエンジン（C++ 製）。タイポグラフィや複雑な影・ベクタ描画品質に優れる |
| WGPU | 描画 | Rust 実装のモダン GPU 抽象化レイヤー。Vulkan / Direct3D / Metal / WebGPU へ統一的に描画できる |
| Software Renderer | 描画 | GPU を使わず CPU のみで描画するレンダラ。組込みや GPU 非対応環境のフォールバックに利用 |
| AccessKit | アクセシビリティ | 独自描画 GUI から各 OS のアクセシビリティ API（Windows UI Automation / Linux AT-SPI 等）へ UI ツリーを公開する基盤 |
| IME / プリエディット | UI/UX | 日本語などの変換入力仕組み。変換確定前の下線付き入力中テキストを「プリエディット（pre-edit）」と呼ぶ |
| Wayland / X11 / XWayland | Linux | Linux のディスプレイサーバプロトコル。Kubuntu 26 LTS (KDE Plasma) では Wayland が主流で、X11 互換層が XWayland |
| WebView2 / WebKitGTK | WebView | OS 標準の埋め込みブラウザエンジン。Windows は Chromium 系 WebView2、Linux は WebKit 系 WebKitGTK |
| DMA-BUF | Linux / GPU | Linux カーネルでプロセス間（アプリ〜コンポジタ間等）の GPU バッファをゼロコピー共有する仕組み |
| HiDPI / 分数スケーリング | UI/UX | 高解像度ディスプレイ向けの拡大表示。125% や 150% など整数以外の倍率を分数スケーリングと呼ぶ |
| `slint-build` | Slint / Rust | `build.rs` から `.slint` ファイルをコンパイル時に Rust コードへ変換するためのビルド依存クレート |
| `ModelRc` / `VecModel` | Slint / Rust | Slint の配列プロパティ（リスト・テーブル等）に Rust 側からデータを渡すための参照カウントモデル型 |
| 仮想化 `ListView` | Slint / 性能 | 画面（ビューポート）内に見える行の UI 要素だけを生成・再利用することで大量データを高速描画する仕組み |
| `invoke_from_event_loop` | Slint / Rust | `!Send` な Slint UI に対して、別スレッドや非同期タスクから安全にメイン UI スレッドへ更新処理を依頼する API |
| `AboutSlint` / Royalty-Free License | ライセンス | Slint の無料プロプライエタリ向けライセンスと、その帰属表示要件を満たすためにアプリ内へ配置できる標準ウィジェット |
| StatusNotifierItem | Linux / KDE | Linux デスクトップ環境でシステムトレイアイコンを表示するためのモダン仕様（KDE Plasma の KStatusNotifierItem 等） |
| LTO (Link-Time Optimization) | Rust / 性能 | リンク時にクレート境界を越えて不要コード削除やインライン化を行う最適化（`thin` / `fat`）。バイナリサイズ削減に有効 |
| `VmRSS` / `VmHWM` | Linux / 性能 | `/proc/<pid>/status` が示す物理メモリ実使用量（Resident Set Size）とそのピーク値（High Water Mark） |
| XDG Desktop Portal | Linux / プラットフォーム | Linux デスクトップ（KDE / GNOME 等）で D-Bus 経由により OS ネイティブのファイルダイアログ等を呼び出す標準仕様 |
| 原子的ファイル保存（Atomic Save） | 設計 / 永続化 | 一時ファイルへ書き出し・フラッシュした後に `rename` で置換することで、途中クラッシュによる設定ファイル破損を防ぐ手法 |
| 単方向データフロー | アーキテクチャ | UI から `AppCommand` を送り、状態更新・非同期結果を `AppEvent` として UI へ戻す一方向の更新設計 |
| CSD (Client-Side Decoration) | デスクトップ UI | OS の標準タイトルバー（SSD）を使わず、アプリ側が枠・タイトルバー・閉じるボタン等を描画する方式（Slint では `no-frame: true` + `WindowMoveArea` + `resize-border-width` で構築） |
| Headless UI | UI 設計 | 見た目（スタイル）を持たず、状態管理・キーボード操作・アクセシビリティ挙動のみを提供する UI プリミティブ設計（Radix UI, TanStack Table 等） |
| Command Palette | UI/UX | `Ctrl+K` 等で呼び出し、検索入力からコマンド実行や画面切替をキーボード完結で行う操作パターン（VS Code, Linear, Raycast 等で普及） |
| Optimistic UI | UI/UX | 操作結果の確定を待たず即座に画面へ反映し、必要なら「元に戻す（Undo Toast）」や失敗時ロールバックを提供する設計手法 |
| Tree フラット化（Flattening） | Slint / 性能 | 再帰ツリー構造を Rust 側で「現在展開中の可視ノード配列（深さ・開閉状態付き）」へ平坦化し、Slint 仮想化 `ListView` で高速描画する定番手法 |
| Focus Trap（フォーカストラップ） | アクセシビリティ | モーダルや Drawer 表示中に、`Tab` 移動が背面コンテンツへ抜けないようフォーカスをオーバーレイ内に閉じ込める制御 |
| Popover API / CSS Anchor Positioning | Web 標準 | ブラウザ標準の Top Layer ポップオーバー制御（light dismiss 含む）と、アンカー要素基準の位置決め・画面端自動フリップ仕様 |
| `FlexboxLayout` / Taffy | Slint / レイアウト | Slint 1.18 で導入された Rust 製レイアウトエンジン Taffy ベースの折り返し対応 Flexbox レイアウト |
| `DataTransfer` | Slint / D&D | Slint の `DragArea` / `DropArea` 間でテキスト・画像・ファイルパス等をやり取りする不透明ペイロード型 |
| Reduced Motion | アクセシビリティ | 視覚的な動きを減らす OS アクセシビリティ設定。Slint 1.19 はこれを自動検知しアニメーションを抑止できる |
