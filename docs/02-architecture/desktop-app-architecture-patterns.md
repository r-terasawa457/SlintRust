---
title: "実践デスクトップアプリ設計パターン（AppState・Tokio・設定永続化・マルチウィンドウ）"
status: verified
last_updated: "2026-11-29"
slint_version: "1.19.1"
platforms: ["linux-kubuntu-26", "windows-11"]
tags: ["architecture", "tokio", "async", "state-management", "multi-window", "settings"]
---

# 実践デスクトップアプリ設計パターン（Phase 3-2）

Phase 2 の `apps/ui-gallery` では UI コンポーネントの網羅を優先して `main.rs` にコールバック配線を集中させたが、実践的なデスクトップアプリへ規模が拡大すると **状態管理の肥大化・非同期タスクのキャンセル安全性・複数ウィンドウ間の同期・設定永続化** が設計の要となる。

本記事では、これらを Phase 2 とは独立した新規リファレンス実装（`crates/app-core` + `apps/desktop-patterns`）として構築し、**Kubuntu 26.04.1 LTS（KDE Plasma / Wayland）実機およびヘッドレス自動テストで検証した設計パターン**を体系化する。

---

## 1. 2 層 Cargo Workspace 構成（UI 非依存コアの分離）

```text
SlintRust/
├── crates/
│   └── app-core/                 # Slint に一切依存しない純 Rust ドメイン・非同期層
│       └── src/
│           ├── settings.rs       # AppSettings (TOML 原子的保存・破損フォールバック・LRU 履歴)
│           ├── document.rs       # tokio::fs 非同期ファイル I/O と UTF-8 テキスト統計
│           ├── state.rs          # AppState / AppCommand / AppEvent（単方向データフロー）
│           └── tasks.rs          # AsyncTaskManager（Tokio + watch チャネル即時キャンセル）
└── apps/
    └── desktop-patterns/         # Slint 1.19.1 UI シェル・rfd ダイアログ・マルチウィンドウ制御
        ├── ui/
        │   ├── theme.slint            # Palette 連動デザイントークン
        │   ├── main.slint             # AppWindow + MenuBar + AboutSlint + サブウィンドウ再公開
        │   ├── settings_window.slint  # 独立サブウィンドウ 1: 設定画面
        │   └── inspector_window.slint # 独立サブウィンドウ 2: AppState & ライブイベントログ
        └── src/
            ├── main.rs           # Tokio Runtime 構築・起動・CLI (--snapshot, --perf-probe)
            ├── controller.rs     # AppController（UI ↔ app-core ブリッジ・マルチウィンドウ同期）
            └── snapshot.rs       # MultiWindowHeadlessPlatform による 3 ウィンドウ PNG 視覚検証
```

### 分離による実務上のメリット
1. **テスト速度と網羅性**: `crates/app-core` は GUI バックエンドを一切リンクしないため、`#[tokio::test]` による非同期ファイル I/O・即時キャンセル・原子的 TOML 保存・破損フォールバックのテストが **0.05 秒** で完結する。
2. **UI コールバックの薄層化**: `.slint` からのコールバックは `controller.dispatch(AppCommand::...)` を呼ぶだけになり、状態遷移ロジックが UI 配線へ漏れない。

---

## 2. Slint 1.19 + `tokio` 非同期ランタイム統合パターン

Slint の UI ハンドル（`AppWindow` 等）と `ModelRc` は `!Send` でありメイン UI スレッド所有が必須である。一方、`tokio` のマルチスレッドランタイムはバックグラウンドスレッドプール上で `Send + 'static` な Future を駆動する。Slint 1.19.1 公式テスト（`tests/tokio.rs`, `tests/tokio_block_in_place.rs`）および実機検証を踏まえ、以下の 2 パターンを比較整理した。

| パターン | 仕組み | 強み | 注意点 |
| :--- | :--- | :--- | :--- |
| **A. 専用 `tokio::runtime::Runtime` + `invoke_from_event_loop`（本リポジトリ推奨）** | メインスレッドは純粋に `ui.run()` を回し、`Arc<tokio::runtime::Runtime>`（例: `worker_threads(2)`）へ非同期 I/O・`rfd`・長時間タスクを委譲。結果は `slint::invoke_from_event_loop` で UI スレッドへ戻す | メインスレッドの Wayland/Win32 制約と完全両立、`app-core` を Slint 非依存で独立テスト可能、`block_in_place` 不要 | `!Send` な `Rc<AppController>` を Tokio スレッドへ直接渡せないため、戻し口の設計が必要 |
| **B. `slint::spawn_local` + `tokio::task::block_in_place`（または `async_compat`）** | `#[tokio::main]` 上で `tokio::task::block_in_place(slint::run_event_loop_until_quit)` を実行し、UI スレッドの `slint::spawn_local` から `tokio` Future を直接 `.await` | UI スレッド上で `Rc` / `AppWindow` をそのまま握りながら `.await` できる | 重い同期処理が混ざると UI スレッドをブロックする。ランタイム境界が UI 層へ密結合しやすい |

### `!Send` なコントローラへの安全なイベント配送（`thread_local!` + `Weak` パターン）
パターン A で Tokio ワーカースレッドや `rfd::AsyncFileDialog` の結果（`AppEvent: Send`）を UI スレッドの `Rc<AppController>` へ安全に戻すため、以下のイディオムを採用し実機検証した（`apps/desktop-patterns/src/controller.rs`）：

```rust
thread_local! {
    static ACTIVE_CONTROLLER: RefCell<Option<std::rc::Weak<AppController>>> = const { RefCell::new(None) };
}

fn dispatch_event_to_ui(event: AppEvent) {
    let _ = slint::invoke_from_event_loop(move || {
        let ctrl = ACTIVE_CONTROLLER.with(|slot| slot.borrow().as_ref().and_then(|w| w.upgrade()));
        if let Some(ctrl) = ctrl {
            ctrl.handle_event(event);
        }
    });
}
```

- `dispatch_event_to_ui` 自体は完全な `Send + 'static` 関数であり、どのバックグラウンドスレッドからも 1 行で呼べる。
- `Weak<AppController>` のみ保持するため循環参照が発生せず、イベントループ終了後に届いたイベントもパニックせず安全に破棄される。

### `tokio::select!` + `watch` チャネルによる即時キャンセル（キャンセル安全設計）
- Phase 2 の `std::thread::sleep` + `AtomicBool` では、スリープ間隔（例: 120ms〜2s）が終わるまでキャンセルが反映されない。
- Phase 3-2（`crates/app-core/src/tasks.rs`）では `tokio::sync::watch::channel(false)` を用い、ワーカー側で `tokio::select! { biased; changed = cancel_rx.changed() => ..., _ = tokio::time::sleep(delay) => ... }` を待機する。
- ユニットテスト（`cancellable_job_aborts_immediately_during_sleep`）にて、**2,000 ms スリープ中のジョブがキャンセル指示から 200 ms 未満（実測数 ms）で即時中断**することを確認済み。
- さらに新規ジョブ開始時に実行中ジョブへ自動でキャンセルを送る「最新優先（switchMap 相当）」により、連打時の多重実行・古い結果による上書きバグを防いでいる。

### `tokio::task::spawn_blocking` による CPU / 同期 FS 負荷の退避
- 大量ファイルの再帰走査やハッシュ計算などの CPU / 同期 I/O バウンド処理を `tokio::spawn`（非同期ワーカースレッド）上で直接回すと、他の非同期タスク（タイマー・D-Bus ポータル等）をブロックしてしまう。
- `AsyncTaskManager::start_directory_scan_job`（`crates/app-core/src/tasks.rs`）では `handle.spawn_blocking(...)` で専用ブロッキングプールへ退避しつつ、ループ内で `*cancel_rx.borrow()` を随時チェックして即時中断可能にしている（ユニットテスト `directory_scan_runs_on_blocking_pool_and_summarizes` で検証済）。

### `slint::Timer` による 300ms 入力デバウンス自動保存
- `TextEdit` の `edited` コールバックで 1 文字打つたびに設定ファイルへディスク保存すると、I/O 負荷とログ肥大を招く。
- `AppController` 内に単発 `slint::Timer`（`TimerMode::SingleShot`, `300ms`）を保持し、入力のたびにタイマーを再スタートすることで、**入力停止 300ms 後に 1 回だけ原子的保存を実行**するデバウンスパターンを実装した。

---

## 3. マルチウィンドウ管理・未保存終了保護・キーボードショートカット

Slint でメインウィンドウに加えて独立した設定ウィンドウ・インスペクタウィンドウを扱う場合、以下の 4 点が実務上の重要ポイントとなる。

1. **シングルトン再利用**:
   - `AppController` が `Rc<RefCell<Option<SettingsWindow>>>` / `Option<InspectorWindow>` を保持し、既に開いているウィンドウの再オープン要求時は重複生成せず既存インスタンスの `show()` を呼ぶ。
   - サブウィンドウの `on_close_requested` で `Option` を `take()` して解放し、再オープン時にクリーンな状態で再生成できるようにする。
2. **全ウィンドウへの一元状態同期（`sync_all_windows`）**:
   - すべての `AppCommand` / `AppEvent` 処理後に `sync_all_windows()` を呼び、メイン・設定・インスペクタの各ウィンドウへ最新 `AppState` を反映する。
   - `Palette.color-scheme` はグローバルなため、`SettingsWindow` で Light / Dark / System を切り替えると開いている全ウィンドウへ即座に伝播する。
3. **未保存変更（`dirty`）の終了保護（`CloseRequestResponse::KeepWindowShown`）**:
   - メインウィンドウの `window().on_close_requested(...)` にて、`state.dirty == true` の場合は `ConfirmCloseDialog`（「保存して終了」／「破棄して終了」／「キャンセル」）を表示して **`CloseRequestResponse::KeepWindowShown`** を返す。
   - 「保存して終了」選択時は既存ファイルへの非同期上書き保存（未保存ファイルなら `rfd` 保存ダイアログ）が完了した `AppEvent::DocumentSaved` をトリガーに `force_quit()` で安全に終了する（`snapshot.rs` で `KeepWindowShown` 返却とダイアログ生成を自動検証済み）。
4. **メインウィンドウ終了時のサブウィンドウ回収とショートカット**:
   - Slint は開いているウィンドウが 1 つでも残っているとイベントループが終了しないため、`shutdown_all()` でタイマー停止・実行中タスクキャンセル・全サブウィンドウ `hide()` を一括実行する。
   - ウィンドウ全体を `FocusScope` で包み、`Ctrl+O`（開く）/ `Ctrl+S`（上書き保存）/ `Ctrl+Shift+S`（別名保存）/ `Ctrl+,`（設定）/ `Ctrl+Q`（終了要求）を処理する。

---

## 4. 設定永続化とウィンドウ論理サイズ復元（Wayland 制約含む）

- **原子的保存（`save_settings_atomic`）**: `settings.toml` へ直接上書きせず、同ディレクトリの一時ファイル（`settings.toml.tmp.<pid>`）へ書き出して `flush()` した後に `std::fs::rename` で置換する。書き込み途中の異常終了による設定破損を防ぐ。
- **破損時フォールバック（`load_settings`）**: TOML 構文エラーや読み込み失敗時はパニックせずデフォルト `AppSettings` へフォールバックし、警告メッセージをステータスバー＆インスペクタログへ表示する。
- **ウィンドウ論理サイズの永続化と復元**:
  - 終了時に `window.size()`（物理ピクセル）を `window.scale_factor()` で割った **DPI 非依存の論理サイズ**（`window_width`, `window_height`）を `clamp(820..3840, 540..2160)` でサニタイズして TOML へ保存し、次回起動時に `ui.window().set_size(LogicalSize::new(w, h))` で復元する（古い TOML との後方互換も `#[serde(default)]` で確保）。
  - **Wayland のプラットフォーム制約（Slint 1.19.1 一次情報確認済）**: `Window::set_position()` は Wayland コンポジタ仕様により利用不可のため、サイズのみを永続化しウィンドウ配置座標はコンポジタへ委ねる設計がクロスプラットフォームで最も安全である。
- **環境変数によるテスト・ヘッドレス分離（`SLINTRUST_CONFIG_PATH`）**: `--snapshot` や `--perf-probe`・ユニットテスト実行時は環境変数で保存先を一時パスへ切り替え、開発者・ユーザーの実設定ディレクトリを一切汚さない。

---

## 5. マルチウィンドウ視覚検証と発見したレイアウト知見

`MinimalSoftwareWindow` を `create_window_adapter` 呼び出しごとに新規生成して保持する `MultiWindowHeadlessPlatform`（`apps/desktop-patterns/src/snapshot.rs`）を実装し、メイン（Light / Dark）・設定・インスペクタ・未保存終了確認ダイアログの計 5 枚 PNG をオフスクリーン生成・目視確認した。

視覚検証により、以下の Slint レイアウト実務知見を再確認・修正した：
1. `vertical-stretch: 1` なカード内に `HorizontalLayout`（見出し＋ボタン）を置く場合、下部のリストが空（`if` 非表示）になると `HorizontalLayout` が縦に引き伸ばされ中の `Button` が縦伸びする → **見出し行へ明示高さ（例: `height: 32px`）を指定し、空状態テキスト側へ `vertical-stretch: 1` を持たせる**ことで解消。
2. `AboutSlint` ウィジェットはロゴ＋バージョン＋URL で約 `108px` の縦領域を要するため、コンテナ高さを `124px` 以上（＋`clip: true`）に確保する必要がある。

---

## 6. 今後の検証項目（Windows 11 / 発展）

- [ ] Windows 11 実機でのマルチウィンドウ（タスクバー表示・DPI 異なるマルチモニタ間移動・メイン終了時クローズ挙動）確認
- [ ] HTTP クライアント（`reqwest` 等）や SQLite（`rusqlite` / `sqlx`）を組み合わせた実務バックエンド連携パターンの検証
