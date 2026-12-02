# 016 — Stage 2: 実用アプリ 6 本の実利用シーン調査・現状 UX 徹底レビューと優先度付き改善方針

- **日付**: 2026-12-02
- **ブランチ**: `fix/practical-apps-interaction-bugs`（Stage 1 完了コミット `617b3b2` の次段階）
- **フェーズ位置づけ**: ユーザー指示に基づく 3 段階作業の **第 2 段階（実利用シーンの調査・洗い出し ＆ 現状使い勝手の悪い部分の徹底レビュー）** 完了記録
  - 第 3 段階（実装仕様策定・UX 機能追加実装・徹底テスト）は、本レビュー内容についてユーザーの確認・方針合意を得た後に着手する。
- **対象**: 実用アプリ 6 本（実質 8 ツール: `apps/office-suite` [Writer / Calc / Slides]、`apps/video-studio`、`apps/omni-viewer`、`apps/data-studio`、`apps/log-workbench`、`apps/md-studio`）＋ 共有基盤（`crates/ui-kit` / `crates/app-core` / `crates/desktop-integration`）
- **評価基準**: Windows 11 / Linux Kubuntu 26.04 LTS（KDE Wayland/X11）での日常実務利用（日本語 IME・HiDPI・ダークモード・キーボード主体操作・パフォーマンス最適化）

---

## 0. エグゼクティブ・サマリー（全体総評）

Stage 1 により「ドラッグ振動」「ダブルクリック破綻」「ショートカット不達」などの操作系バグは解消された。一方で、**「毎日使う実務デスクトップアプリ」**として実コードを徹底精査した結果、6 アプリすべてに共通して以下の **5 大ボトルネック** が存在することが判明した。

1. **直接操作（Direct Manipulation）の欠如**:
   - Calc はセル内編集不可（数式バー強制）、Writer は紙面完全読み取り専用（右ペイン強制）、Slides はキャンバス直接文字編集不可、Video Studio はクリップ左右エッジ直接トリム不可＆タイムライン横スクロール不在。
2. **キーボード主体ワークフローの断絶**:
   - Calc・Data Studio のグリッド、Log Workbench のログ一覧、Slides のキャンバスで矢印・`Tab`・`Enter`・`F2`・`Delete`・`Ctrl+C` 等が欠落または全滅しており、マウス往復を強いられる。
3. **「書いたものが消える・壊れる」データ安全性ギャップ**:
   - 全 6 アプリで `on_close_requested` による未保存終了確認が未実装。
   - `office-suite`: Writer/Slides に保存・読込自体がなく、文字編集が `UndoStack` に入らない。3 モジュール共通単一 `UndoStack` のため Calc で `Ctrl+Z` すると Writer へ強制ジャンプする。
   - `md-studio`: ノート削除がメモリ上のみでディスク `.md` を消さない（再起動で復活）。Auto-Save トグル UI 不在なのに既定 `true` で毎打鍵同期書込。
   - `data-studio`: テーブル選択で書きかけ SQL が無警告消失、`NULL`・`BLOB`・高精度 `Float` が編集操作で破損するリスク。
4. **日本語 IME・日本語 PDF・i18n の地雷**:
   - `CommandPalette`（`crates/ui-kit/ui/overlays/command_palette.slint:68-95`）が `capture-key-pressed` で `Key.Return` / `Key.Escape` を無条件横取りし、日本語 IME 変換確定 `Enter` でコマンドが誤爆実行される。
   - `office-suite`（Writer / Slides）が 1 文字入力ごとに `set_*_text` で入力中 `TextEdit` に書き戻すため、キャレット飛び・IME preedit 破壊を誘発する。
   - `office-suite` の PDF 出力（`apps/office-suite/src/pdf_export.rs:8-20`）が `sanitize_ascii_pdf` で全日本語を `'?'` へ置換し、出力 PDF が完全に文字化けする。
   - `video-studio` のタイトルテロップ（`apps/video-studio/src/compositor.rs:637-658`）が実フォント描画ではなくハッシュ疑似ドット模様で、日本語も英語も読めない。
5. **死蔵された共有資産と同期 I/O・無駄描画**:
   - `ui-kit` / `app-core` / `desktop-integration` に `SplitHandle`・`ShortcutOverlay`・`DiffViewer`・`TreeView`・`SystemClipboard::set_rgba_image`・`AppSettings`（ウィンドウ寸法・最近使ったファイル）が既に存在するのに実用アプリで活用されていない。
   - 同期 `rfd::FileDialog` / 同期ファイル I/O による UI ブロック、全アプリで右クリックメニュー (`ContextMenuArea`) ゼロ、`ToastManager` の TTL 自動消去なし、アイドル時の偽グラフ描画（Log Workbench）や毎打鍵全 Vault 走査（MD Studio）、毎編集 `ModelNotify::reset()`（Calc）などが残存。

---

## 1. 横断基盤レビュー（`crates/ui-kit` / `crates/app-core` / `crates/desktop-integration`）

### 1.1 現状の横断フリクション（根拠付き）

1. **`CommandPalette` の日本語 IME 衝突・固定ビュー高・i18n ハードコード** (`crates/ui-kit/ui/overlays/command_palette.slint:32, 68-95, 118, 144, 151, 264, 271`):
   - `capture-key-pressed` が `Key.Return` / `Key.Escape` を無条件 `accept` するため、日本語検索時の変換確定 `Enter` でコマンドが誤爆する。
   - `ensure-selected-visible()` が `view-h = 310px` 固定で、小ウィンドウ時に選択行が画面外へ消える。プレースホルダ・ヒント・`" 件"` が日本語ハードコードで EN 切替時に日英混在。
2. **`ToastManager` の自動消去 TTL 不在** (`crates/ui-kit/src/toast_manager.rs:28-86`, `crates/ui-kit/ui/overlays/toast_overlay.slint:13-117`):
   - 最大 4 件のトーストが手動で `×` を押すまで画面右下を永久占有し、グリッドやログ右下を隠し続ける。
3. **等幅フォント・フォーカスリング・キーボード Tab 巡回・アクセシビリティの欠如** (`crates/ui-kit/ui/tokens.slint:1-59`, `crates/ui-kit/ui/shell/multi_tab_bar.slint`, `crates/ui-kit/ui/shell/status_bar.slint`, `crates/ui-kit/ui/inputs/segmented_control.slint`):
   - `UiTokens` に `font-mono` と `focus-ring` トークンがなく、SQL・ログ・コード・JSON がすべてプロポーショナルフォント描画。カスタム `Rectangle + TouchArea` 製ボタン群に `FocusScope` / `accessible-role: button` が欠落。
4. **死蔵されている既存 `ui-kit` / `app-core` / `desktop-integration` 資産**:
   - `VerticalSplitHandle` / `HorizontalSplitHandle` (`crates/ui-kit/ui/shell/split_handle.slint`): 全 6 アプリで未使用（ペイン幅固定）。
   - `ShortcutOverlay` (`crates/ui-kit/ui/overlays/shortcut_overlay.slint`): 全 6 アプリで未使用なのに、`StatusBar` の `? ショートカット` ボタンが `CommandPalette` を開く不整合（`data-studio:549`, `log-workbench:682`, `md-studio:796`）。
   - `DiffViewer` / `TreeView` / `SystemClipboard::set_rgba_image` / `AppSettings` (`window_width`, `window_height`, `recent_files`) / `SingleInstanceGuard` Secondary 引数ポーリングがいずれも未接続。
5. **`MultiTabBar` の多タブ破綻＆詐欺ツールチップ** (`crates/ui-kit/ui/shell/multi_tab_bar.slint:33-154`):
   - 横スクロールやオーバーフローメニューがなく 7〜8 タブで右端と `+` ボタンがクリップ消失。Tooltip に `"新しいタブを開く (Ctrl+T)"` とあるのに `Ctrl+T`/`Ctrl+W`/`Ctrl+Tab` も中クリック閉じも未実装。
6. **右クリックメニュー (`ContextMenuArea`) と未保存終了確認 (`on_close_requested`) が全 6 アプリでゼロ**:
   - `apps/ui-gallery/ui/pages/dialogs_menus.slint:160` で `ContextMenuArea`、`apps/desktop-patterns/src/controller.rs:182` で `CloseRequestResponse::KeepWindowShown` が検証済みなのに、実用 6 アプリすべてで未導入。
7. **同期 `rfd::FileDialog` による UI フリーズ ＆ OS 外部ファイル D&D 制約**:
   - 全アプリで同期ダイアログ呼び出しのためファイル選択中に描画・タイマーが完全停止。OS 外部ファイル D&D は Slint 1.19.1 `i-slint-backend-winit` で `WindowEvent::DroppedFile` 未配線（`docs/03-ui-ux/component-gap-matrix.md:66`）。
8. **メディア共通部品の不足**:
   - `ZoomableViewport` (`crates/ui-kit/ui/media/zoomable_viewport.slint:32-97`): 中央基準ズーム固定・上限 4.0x・パン無制限・実ビューポート寸法未公開。
   - `MediaTransportBar` (`crates/ui-kit/ui/media/transport_bar.slint:4-179`): 音量スライダー・ミュート・`accessible-label` なし。
   - `TimelineState` (`crates/ui-kit/src/timeline_state.rs:247-652`): 単一選択固定、トラック削除/移動/クロストラック移動 API 欠如、トリム時スナップなし＆左延長時 `source_offset_sec` 不整合、非重複プッシュ単一パス破綻。

### 1.2 横断基盤 優先度別改善機会

| 優先度 | 改善項目 | (a) ユーザー影響 | (b) 現行箇所 | (c) Slint 1.19 設計メモ | (d) パフォーマンス考慮 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **P0** | **`CommandPalette` IME 安全化＋動的ビュー高＋i18n** | 全アプリ共通 `Ctrl+K` の日本語誤爆解消 | `crates/ui-kit/ui/overlays/command_palette.slint:32, 68-130, 264` | `capture-key-pressed` から `Return` を外し `LineEdit.accepted` へ一本化。実高さ `results-list.height` 使用。ラベルを `in property` 化 | 負荷増ゼロ |
| **P0** | **`ToastManager` 自動消去 TTL（ホバー一時停止）** | 画面右下を塞ぎ続けるストレス解消 | `crates/ui-kit/src/toast_manager.rs:28-86`, `toast_overlay.slint:25-115` | `created_at` / `ttl_ms`（Info 4s / Error 8s）を追加し、トースト存在時のみ 500ms タイマー駆動 | 0 件時はタイマー停止（アイドル負荷ゼロ） |
| **P0** | **共有 `CodeTextEdit`（等幅・選択オフセット・IME `preedit-text` ガード・スクロール同期）＋`UiTokens`（`font-mono`, `focus-ring`）** | SQL・ログ・Markdown・Writer の編集品質と視認性を一斉底上げ | `crates/ui-kit/ui/tokens.slint`, `crates/ui-kit/ui/index.slint` | `ScrollView` + `TextInput` (`single-line: false`) をラップし、OS 別等幅フォントを起動時注入。`preedit-text` / `byte-offset` は 1 ラッパーへ隔離 | ネイティブ `TextInput` 直接利用で軽量 |
| **P0** | **全アプリ `on_close_requested` 未保存確認＋非同期 `rfd::AsyncFileDialog` 共通化** | データ消失防止とファイルダイアログ中のフリーズ解消 | `apps/*/src/main.rs`, `apps/*/src/controller.rs` | `CloseRequestResponse::KeepWindowShown`＋確認モーダルを標準化。ダイアログは `AsyncFileDialog`＋`tokio` で非同期化 | メインイベントループ無停止 |
| **P0** | **`ZoomableViewport` 実寸法公開＆カーソル基準ズーム＆パン上限クランプ＋`TimelineState` 拡張** | Omni Viewer と Video Studio の P0 直接操作を支える土台 | `crates/ui-kit/ui/media/zoomable_viewport.slint`, `crates/ui-kit/src/timeline_state.rs` | `out property viewport-width/height` 公開、上限 8.0x 化。`TimelineState` へスナップ結果返却・複数選択・リップル削除・反復非重複解決を追加 | Slint 側 O(1) 演算で 60/120 FPS 維持 |
| **P1** | **ペイン幅・ウィンドウ寸法・`recent_files` 永続化＋`SplitHandle` 全アプリ適用** | 作業環境の復元と画面解像度への適応 | `crates/app-core/src/settings.rs:45-99`, `split_handle.slint` | `pane_widths: HashMap<String, f32>` 追加、リサイズ確定時 500ms デバウンス原子的保存 | ディスク書込最小化 |
| **P1** | **`ContextMenuArea` 導入＋`StatusBar`↔`ShortcutOverlay` 整合接続＋`MultiTabBar` 横スクロール/中クリック閉じ** | デスクトップ標準操作・ショートカット発見性・多タブ安定性 | `status_bar.slint`, `shortcut_overlay.slint`, `multi_tab_bar.slint` | `?` ボタンは `ShortcutOverlay` を開くよう統一。`MultiTabBar` へオーバーフローメニューと中クリック閉じ追加 | 右クリック時のみ生成で常時負荷ゼロ |
| **P1** | **`SingleInstanceGuard` 引数ポーリング配線＋OS 外部 D&D 調査** | OS「プログラムから開く」連携とファイル投入導線 | `crates/desktop-integration/src/single_instance.rs`, `apps/*/src/main.rs` | Primary 側で非ブロッキング IPC ポーリング配線。外部 D&D は `winit` カスタムフック検証または最近使ったファイル・パス貼付で補完 | 非ブロッキング IPC のみで極軽量 |
| **P2** | **`ui-kit` 全コンポーネント i18n 完全対応＋フォーカスリング/アクセシビリティ監査** | 日英完全統一とキーボード/スクリーンリーダ対応 | `crates/ui-kit/ui/` 配下 | ハードコード日本語撤廃、カスタムボタン群へ `FocusScope` + `accessible-role` 付与 | ランタイム負荷ゼロ |

---

## 2. アプリ別 実利用シーン調査 ＆ UX レビュー

### 2.1 `apps/office-suite`（統合オフィススイート: Writer / Calc / Slides）

#### スイート横断の重大欠陥
- **保存・読込・Dirty 管理が存在しない**: Writer / Slides には独自形式の保存・読込がなくエクスポートのみ。Calc も上書き保存 (`Ctrl+S`)・現在パス保持・未保存 `*` 表示・終了確認がゼロ（`apps/office-suite/ui/main.slint:186, 476-515, 707-712, 768-773`）。
- **Undo / Redo の破綻**: Writer 本文編集（`apps/office-suite/src/controller.rs:327-340`）と Slides 要素テキスト編集（`controller.rs:801-817`）が `s.undo.push(...)` を一切呼ばない。さらに `root-scope` の `capture-key-pressed`（`main.slint:353-366`）が入力欄フォーカス中も `Ctrl+Z` / `Ctrl+Y` を無条件横取りし、3 モジュール共通単一 `UndoStack`（`controller.rs:138`）が別モードへ強制切替（`controller.rs:1119-1139`）するため、Calc で `Ctrl+Z` して Writer に飛ばされる事故が起きる。XLSX 取込時に全モジュール履歴が道連れ消去される（`controller.rs:582`）。
- **日本語 PDF 出力が完全に文字化け**: `apps/office-suite/src/pdf_export.rs:8-20, 80-82, 173-175` の `sanitize_ascii_pdf` が非 ASCII 文字をすべて `'?'` に置換し `Helvetica` Type1 のみ使用。日本語サンプル文書を PDF 出力すると本文が `?????` だらけになる。
- **IME 破壊（毎打鍵の書き戻し）**: Writer（`controller.rs:339, 1228`）と Slides（`controller.rs:816, 1359`）が 1 文字入力ごとに `ui.set_writer_edit_text(...)` / `ui.set_slide_elem_text(...)` で入力中 `TextEdit` へ書き戻しており、キャレット飛び・IME 変換中文字列破壊を誘発する。
- **i18n 未完 & アクセシビリティ不足**: `apps/office-suite/translations/ja/LC_MESSAGES/office-suite.po:1-43` は 14 語のみ。リボン／サイドパネルボタンの大半が素の `Rectangle + TouchArea` で `mouse-cursor: pointer` / ホバー / `accessible-role` 欠落。

---

#### 2.1.1 Writer（文書作成）

##### 実利用シーン
1. 日本語ビジネス提案書・仕様書を MS-IME / Fcitx5-Mozc でマウスに持ち替えず連続起草する（見出し→本文→箇条書き→比較表）。
2. 紙面を読みながら誤字や表現を直接クリックしてカーソルを立てて修正し、`Ctrl+Z` で試行錯誤しながら推敲する。
3. 10〜50 ページの長文を左アウトラインで行き来し、`Ctrl+F` / `Ctrl+H` で用語統一し、段落を並べ替える。
4. 既存の `.md` 仕様書を開いて追記し、`Ctrl+S` で上書き保存する。
5. A4 余白と改ページ位置を確認し、日本語フォント・表罫線が崩れない提出用 PDF を書き出す。

##### 現状の使い勝手の問題点
- **★ 紙面が完全な読み取り専用（直接インライン編集不可）**: `apps/office-suite/ui/main.slint:623-661` の A4 シートは読み取り専用 `Text`＋選択用 `TouchArea` のみ。編集は右端 320px の `TextEdit`（`main.slint:666-683`）へ毎回マウス移動が必要で、ブロック選択時（`controller.rs:317-322`）も新規追加時（`controller.rs:345-358`）も自動フォーカスが移らず、ダミー文 `"New paragraph text..."`（`writer.rs:222`）を手動消去させられる。
- **ブロック種別変更・書式・タイトル・Table の欠落**: `Paragraph`↔`H2`/`Bullet` 変換不可、`Heading3` ボタンなし（`writer.rs:13`, `main.slint:580-594`）。`font_size` / `color_hex` 編集 UI 不在（`color_hex` は描画時無視 at `main.slint:12-21, 645-653`）。`writer-doc-title` が UI 上どこにも表示・編集欄なし（`main.slint:221`）。Table ブロックは `"A | B\n1 | 2"` の生テキスト表示（`writer.rs:146-154`, `main.slint:634`）。
- **A4 紙面レイアウト・キーボード執筆・検索置換・アウトライン不在**: 中央領域全幅にベタ広がりし（`main.slint:623-661`）、`↑`/`↓`・`Ctrl+B`/`I`・`Delete`・`Ctrl+F`/`H`・見出しアウトライン・`.md`/JSON 読込がすべて不在。最終 1 ブロック削除時も無反応（`writer.rs:246`）。

##### 優先度別改善機会（Writer）
- **P0**:
  1. **紙面上の直接インライン編集（アクティブブロック・マルチライン `TextInput` 切替）** (`main.slint:630-683`, `controller.rs:317-341, 1181-1235`): 通常ブロックは軽量 `Text`、選択中ブロックのみ同一座標・同スタイルで枠なし `TextInput` (`single-line: false; wrap: word-wrap;`) に切替＋即 `.focus()`。毎打鍵の `set_writer_edit_text` 書き戻しを廃止し変更ブロックのみ差分更新。
  2. **テキスト編集 Undo（Coalescing）＋モジュール別 `UndoStack` 分離＋入力中 `Ctrl+Z` 誤爆修正** (`main.slint:353-366`, `controller.rs:138, 327-340, 1112-1156`)。
  3. **日本語フォント対応 PDF 出力** (`apps/office-suite/src/pdf_export.rs:8-155`): `pdf-writer 0.15` Type0 / CIDFont (Identity-H) ＋ OS 日本語 TTF/OTF サブセット埋め込み。
  4. **キーボード執筆フロー（`Ctrl+Enter` 次ブロック / `Backspace` 空ブロック削除 / `Ctrl+B`/`I` / ブロック種別ドロップダウン）** (`main.slint:567-661`, `writer.rs:211-263`)。
- **P1**: A4 幅センタリング紙面＋文書タイトル直接編集＋Table 罫線グリッド描画＆セル編集；Markdown/JSON 開く・上書き保存 (`Ctrl+S`)＋Dirty 管理；検索置換 (`Ctrl+F`/`Ctrl+H`) と左見出しアウトライン；フォントサイズ・文字色編集 UI。
- **P2**: 段落内インライン装飾、D&D ブロック並べ替え、画像ブロック挿入、日本語文字数／自動 A4 ページ換算。

---

#### 2.1.2 Calc（表計算）

##### 実利用シーン
1. 月次予算・KPI 数値を `B2` → `15000` → `Enter`（`B3` 移動）や `Tab`（右移動）でキーボードのみ連続入力する。
2. `=SUM(B2:E2)` 等の数式を構築し、下方向へコピー／オートフィルして相対参照を展開する。
3. 複数シートの `.xlsx` を開き、シートタブ切替・列幅調整・数値修正のうえ書式を壊さず上書き保存 (`Ctrl+S`) する。
4. 複数セル選択でステータスバーに即時合計/平均を確認し、列ソートや CSV/XLSX 出力を行う。
5. ヘッダ固定のまま数千〜数万行をスクロールし、ピンポイント編集でもチラつかず即再計算される。

##### 現状の使い勝手の問題点
- **★ セルが完全な読み取り専用（セル内編集不可）**: `apps/office-suite/ui/main.slint:864-885` は `Rectangle` + `Text` + 選択 `TouchArea` のみ。ダブルクリック・`F2`・直接タイプ開始・セル内エディタマウントが一切なく、毎回上部数式バー（`main.slint:754-759`）へ移動する必要がある。
- **キーボード操作が完全ゼロ**: 矢印・`Tab`/`Shift+Tab`・`Enter`/`Shift+Enter`・`Home`/`End`・`Delete`・`F2`・`Esc` すべて未実装（`main.slint:317-368, 754-759, 839-890`）。数式バー `Enter` でも次行へ移動しない。
- **範囲選択・コピペ・複数シート・書式・列幅リサイズの欠如**: 単一セル固定（`controller.rs:131`）。数式バー編集中に他セルをクリックすると書きかけ数式が上書き消失（`controller.rs:508-530`）。数値が左寄せ＆桁区切りなし、セル幅 `108px` ハードコードでリサイズ不可（`main.slint:787, 865`）、横スクロールが `< Scroll` / `Scroll >` の 160px ボタンのみ（`main.slint:893-919`）。単一シート固定（`import_xlsx` は先頭シート以外破棄 at `calc.rs:406-410`）、XLSX 書式ロスト（`calc.rs:353-458`）、右チャートが `A2:A7` & `F2:F7` ハードコード＋310px 固定占有（`calc.rs:331-346`, `main.slint:924-960`）。関数は 9 種のみ。
- **毎編集 `ModelNotify::reset()` による性能劣化とフォーカス破壊**: 1 セル編集ごとに全セル再計算＋ヘッダ再構築＋`calc_model.reset()` を呼ぶため実機 `29.63 FPS` へ低下（`calc.rs:306-329`, `controller.rs:1242-1285`, `docs/04-performance/rich-media-office-video-benchmarks.md:21, 27`）。

##### 優先度別改善機会（Calc）
- **P0**:
  1. **セル内直接インライン編集（ダブルクリック / `F2` / 直接タイプ開始 / `Enter`・`Tab` 確定移動 / `Esc` キャンセル）** (`main.slint:733-890`, `controller.rs:505-566, 1237-1285`): 編集中は数式バーと `editing-text` を同期し、確定時まで `sync_calc()` を呼ばない（`crates/ui-kit/ui/data/dynamic_data_grid.slint:300-335` の実証パターンを応用）。
  2. **完全なキーボードグリッド移動＆`Delete` 消去＋自動スクロール追従** (`main.slint:784-890`)。
  3. **`ModelNotify::reset()` 廃止 → 逆依存グラフ差分再計算＋影響行のみ `ModelNotify::row_changed(r)` 通知** (`controller.rs:1237-1285`, `calc.rs:306-329`)。
  4. **数値右寄せ・桁区切り・書式バー（通貨/％/小数/太字）・列幅リサイズ＆ドラッグ横スクロールバー** (`main.slint:787, 865-919`, `dynamic_data_grid.slint:75-108, 385-485` パターン流用)。
- **P1**: 範囲選択＋TSV コピペ (`Ctrl+C/X/V`, 相対参照シフト)＋ステータスバー即時集計；複数シート対応＋XLSX 書式ラウンドトリップ；数式編集中セルクリック参照挿入＋チャート折りたたみ＆範囲指定；行/列挿入削除・ソート・1 行目フリーズ・関数拡充（`SUMIF`/`COUNTIF`/`IFERROR`/`VLOOKUP`/`AND`/`OR`/`&`）。
- **P2**: フィルハンドル、条件付き書式、セル背景色・枠線、グラフ種別選択、行高リサイズ、100k 行超の仮想列ウィンドウ化。

---

#### 2.1.3 Slides（プレゼンテーション）

##### 実利用シーン
1. スライド上のテキストボックスをダブルクリックして直接書き換えながら発表資料を組み立てる。
2. ドラッグ移動・スナップガイド・8 点リサイズ・矢印微調整・重なり順・配色・フォントサイズを整える。
3. サムネイルでスライド複製・順序入替し、要素を `Delete` / `Ctrl+D` で素早く編集する。
4. 会議室モニタ／プロジェクタで `F5` フルスクリーン発表し、`PageDown`/`PageUp`/クリック/`B`暗転・スピーカーノートを使う。
5. 図形・枠線・日本語フォントが画面通りに再現された 16:9 配布用 PDF を書き出す。

##### 現状の使い勝手の問題点
- **キャンバス直接テキスト編集不可**: ステージ上は読み取り専用 `Text`（`main.slint:1101-1171`）。右インスペクタ `TextEdit`（`main.slint:1196-1200`）強制かつ毎打鍵書き戻し＆Undo 非対応（`controller.rs:801-817, 1344, 1359`）。
- **デザイン・スタイル編集機能が皆無**: フォントサイズ・文字色・塗り色・枠線色・配置・スライド背景色・スライドタイトルの編集 UI がゼロ（`slide-elem-font` 未使用、`font-weight: 600` / `vertical-alignment: center` 固定 at `main.slint:254, 1071, 1119-1122, 1189-1217`）。
- **リサイズ・レイヤー・キーボード・サムネイルの制約**: リサイズ右下 1 点のみ＆カーソル変化なし（`main.slint:1126-1142`）。Z-order は `Bring Forward` のみで背面に戻せない（`controller.rs:830-843`）。`Delete`/`Arrow`/`Ctrl+D` なし。スライド順変更不可、サムネイルは単色枠＋タイトルのみ（`main.slint:982-1041`）。ドラッグ移動ごとに `sync_slides` 全実行＆左サムネイル毎フレーム再生成（`controller.rs:893-923, 1344-1354`）。
- **プレゼンモード＆PDF 出力の制約**: `pres-scale` が最大 `1.0`（960×540px）上限でフルスクリーン化なし、`PageDown`/`PageUp`/クリック/`B`暗転/スピーカーノートなし、下部バー常時表示（`main.slint:67-183`）。PDF 出力は日本語全 `?`＋`Circle`/`Card` も全部ただの矩形（`pdf_export.rs:158-236`）。

##### 優先度別改善機会（Slides）
- **P0**:
  1. **キャンバス上ダブルクリック直接インライン編集（ステージ上 `TextInput` オーバーレイ）＋テキスト Undo 化（書き戻し廃止）** (`main.slint:1101-1171`, `controller.rs:801-817, 1344-1375`)。
  2. **デザイン＆スライド属性インスペクタ（フォントサイズ・色スウォッチ・配置・座標数値入力・Z-order 前後/最前面/最背面・スライドタイトル＆背景色編集）** (`main.slint:1178-1218`, `slides.rs:26-47, 328-339`)。
  3. **キーボード操作（`Delete`/`Arrow`/`Shift+Arrow`/`Ctrl+D`）＋8 点リサイズ＆動的カーソル＋ドラッグ時 1 要素部分更新 (`set_row_data`)** (`main.slint:1126-1171`, `controller.rs:822-954, 1345-1354`)。
  4. **プレゼンモード全画面スケール（`pres-scale` 上限撤廃）・フルスクリーン化・発表操作拡充（`PageDown`/`PageUp`/`Enter`/クリック/`B`暗転/バー自動非表示）** (`main.slint:67-183`)。
- **P1**: 日本語フォント＋図形（円・角丸・枠線・折り返し・配置）再現 PDF 出力；スライド順序変更＋縮小サムネイル描画；スマートガイド＆スナップ＆整列；デッキ JSON 保存/読込 (`Ctrl+S`/`Ctrl+O`)＋スピーカーノート。
- **P2**: 画像要素・矢印コネクタ挿入、複数選択＆グループ化、トランジション再生、PPTX 出力検討。

---

### 2.2 `apps/video-studio`（ノンリニア動画エディタ）

#### 実利用シーン
1. 画面録画・チュートリアル動画（5〜20 分）を `J/K/L` シャトルで確認しながら `S` で分割し、リップル削除で無音区間を自動詰めする。
2. 複数枚の画像と音声をメディアビンへ取り込み、タイムラインの任意トラック・任意位置へ配置し、左右エッジを直接ドラッグして尺を音声に合わせる。
3. 日本語 IME でテロップ・Lower-Third を入力し、実プレビュー上で文字の視認性・位置を確認しながら配置する。
4. クリップ単位で色調補正・トランジション長を追い込み、`Ctrl+Z` で試行錯誤しながら仕上げる。
5. プレビュー再生しながら実音声を聴き、Mute / Solo・音量を調整し、解像度・FPS・範囲を指定して MP4 (H.264) / GIF / WAV を書き出す。
6. マルチトラック（V3/A2 追加等）を編集し、プロジェクトを保存して後日再開する。

#### 現状の使い勝手の問題点
- **★ タイムライン水平スクロール・パン・カーソル基準ズームが完全未実装**: `TimelineState.scroll_x_sec`（`crates/ui-kit/src/timeline_state.rs:251, 267`）が全コードで一度も更新されず `0.0` 固定。`apps/video-studio/ui/main.slint:681-872` に水平スクロールバー・ホイール横スクロール・中ボタンパンがなく、標準 64px/s で約 20 秒以降、最大ズーム 180px/s では **約 7 秒以降が `clip: true`（`main.slint:787`）で完全に隠れ到達不能**。ズーム時もプレイヘッド追従なし（`controller.rs:539-548`）。ルーラー生成も `2400px` / `count < 200` 固定打ち切り（`controller.rs:1266`, `timeline_state.rs:629`）。
- **★ クリップ左右エッジの直接トリム不可**: `main.slint:789-859`・`controller.rs:576-692` にエッジヒット判定もトリムドラッグもなく、インスペクタ最下部の **「Trim L +0.5s」「Trim R -0.5s」ボタンのみ**（`main.slint:597-613`）で**伸ばす操作が UI 上存在しない**。左延長時の `source_offset_sec` クランプ不整合あり（`timeline_state.rs:463-470`）。複数選択・リップル削除・スナップ視覚ガイド線なし。
- **トラック管理の硬直**: 高さ `292px` 固定（`main.slint:623`）・4 トラック固定直置きで `ScrollView` なし、`track_id` 0..3 が `compositor.rs:233-243` / `controller.rs:313-362, 1374` にハードコード。トラック追加/削除/並替/クロストラック移動・Solo (S) ボタンなし。
- **★ 致命的: タイトルテロップが文字ではなく疑似ドットノイズ**: `apps/video-studio/src/compositor.rs:637-658` の `draw_title_lower_third` が文字コードハッシュの 5×6 ブロック模様を描画しているだけで、日本語も英語も読めない。`Overlay Title Text` 欄は V1/V2/A1 選択時も入力できて混乱する（`main.slint:588-594`）。
- **インスペクタ Undo 欠落・項目不足・IME 競合**: `on_update_grade`（`controller.rs:927-960`）と `on_update_overlay_text`（`controller.rs:965-994`）が Undo に積まれない。`opacity`・`volume`・`transition_dur_sec` の編集 UI 不在。`capture-key-pressed`（`main.slint:174-209`）が `LineEdit` 入力中も `Ctrl+Z`/`Ctrl+Y` を奪う。
- **虚偽の FFmpeg ステータス & エクスポート上限無言切断**: `exporter.rs:28-29` が `"FFmpeg CLI ready (MP4 H.264 enabled)"` と表示しつつ MP4 書き出し機能が存在しない。設定ダイアログなし、GIF 240f / PNG 180f で長尺が無言切断（`controller.rs:1170-1194`, `exporter.rs:53`）。WAV 進捗なし、キャンセル時に途中ファイル残存。
- **再生同期・WGPU 乖離・実メディア未対応**: 経過時間 (`Instant`) ベースのフレームドロップ同期なし（`controller.rs:1092-1130`）。WGPU プレビュー（`wgpu_preview.rs:78-116`, `controller.rs:1371-1408`）は V2/T1/画像/Wipe を無視するのに裏で毎フレーム CPU `compose_frame` を全実行している。実音声再生なし・波形ダミー・静止画のみ受付かつメディアビン未登録で V1 末尾直挿入・アスペクト比無視引き伸ばし（`compositor.rs:326-339`）。言語設定保存漏れ（`controller.rs:89, 224-229`）＆`.po` 16 語のみ。

#### 優先度別改善機会（Video Studio）
- **P0**:
  1. **タイムライン水平スクロール・パン・カーソル／プレイヘッド基準ズーム** (`main.slint:681-872`, `controller.rs:539-548, 1265-1274`, `timeline_state.rs:251, 611-642`): カスタム水平スクロールバー＋`Shift+Wheel`/中ボタンドラッグパン＋`Ctrl+Wheel` カーソル基準ズーム。可視時間範囲カリングで 1,000 クリップ時も高速維持。
  2. **stationary `lane-ta` によるクリップ左右エッジ直接トリム＋スナップガイド線** (`main.slint:597-613, 789-859`, `controller.rs:576-692`, `timeline_state.rs:365-501`): クリップ左右 8px 内を `TrimLeft`/`TrimRight` に分岐＋`ew-resize` カーソル＋スナップ縦ガイド線＋ドラッグ中は対象トラックのみ `set_row_data` 局所更新。
  3. **実フォントによる日本語テロップ描画＋種別連動インスペクタ＋スライダー/文字 Undo 統合＋IME フォーカスガード** (`compositor.rs:595-659`, `main.slint:174-226, 506-614`, `controller.rs:927-995`): `fontdue`/`cosmic-text` でシステム日本語フォント描画＋グリフキャッシュ、`opacity`/`volume`/`transition_dur_sec` 露出、スライダーリリース時 1 Undo、`!title-edit.has-focus` ガード。
  4. **エクスポート設定ダイアログ＋実 FFmpeg MP4 パイプ書き出し接続＋ハードコード上限撤廃＆キャンセル後片付け** (`exporter.rs:16-170`, `controller.rs:998-1230`, `main.slint:274-312`)。
  5. **実時間同期再生（フレームドロップ対応）＆WGPU 時の無駄な CPU 全合成排除＋画像アスペクト比維持リサイズ** (`controller.rs:1092-1130, 1362-1430`, `compositor.rs:326-339`)。
- **P1**: トラック垂直スクロール・追加/削除/並替・クロストラック移動・Solo (S)（`track_id` 固定前提撤廃）；リアルタイム音声再生（`cpal`/`rodio`）＆実メディア（動画/音声/複数画像）のメディアビン登録＆プロキシ化；複数クリップ選択・リップル削除・`J/K/L` シャトル・マーカー・In/Out；プロジェクト保存/読込（`.slproj` JSON）＋`SplitHandle` リサイズ。
- **P2**: ビン→タイムライン D&D・OS D&D（`winit` 検証要）、Before/After 比較・セーフエリア、言語設定永続化・完全日本語化。

---

### 2.3 `apps/omni-viewer`（総合ドキュメント＆メディアビュアー）

#### 実利用シーン
1. 画像・PDF・MD・GIF・動画が混在するプロジェクトフォルダを丸ごと開き、検索・ソートしながらキーボードで高速ブラウジングする。
2. 100〜300 ページの日本語 PDF を連続スクロール・ページ番号入力・しおり (TOC)・`Ctrl+F` 本文検索・HiDPI くっきり描画で精読する。
3. 高解像度写真・UI カンプをカーソル基準ズーム・Fit Page / Fit Width / 100% 等倍切替・2 枚比較・EXIF/ヒストグラムで確認し、`Ctrl+C` で他アプリへ貼り付ける。
4. `F11` フルスクリーンやパネル収納で広く閲覧し、削除/リネーム/お気に入り/スライドショーで整理する。
5. MP4/GIF をシーク・倍速・コマ送り・音量/ミュート付きで確認する。
6. 罫線テーブル・等幅コード・リンクを含む Markdown を崩れず読み、`Ctrl+F` とアウトラインで移動する。

#### 現状の使い勝手の問題点
- **★ フォルダが開けない・複数選択不可・画像左右キー空振り**: `.po:12-13` に `"Open Folder"` があるのに実装不在（`controller.rs:256-261` は単一 `pick_file()` のみ）。ファイル名検索・ソート・最近開いた履歴なし。画像モードで `Left`/`Right` が `prev_page`/`next_page` を呼び次ファイルへ進めない（`main.slint:170-177`）。`SingleInstanceGuard` が引数空（`main.rs:166`）。
- **★ 「Fit Width」が 720×620 固定バグ**: `on_fit_width`（`controller.rs:403-410`）は `zoom=1.0, pan=0` リセットのみ、`apply_frame_to_ui`（`controller.rs:979-986`）が実ビューポート寸法を見ず `max_w=720, max_h=620` をハードコードしているため最大化・リサイズに一切追従しない。カーソル基準ズームなし・上限 4.0x・パン無制限（`zoomable_viewport.slint:85-96`）。
- **★ PDF の HiDPI ぼやけ・操作不能・ワーカー詰まり**: `raster_scale` に `ui.window().scale_factor()` 未乗算（`controller.rs:871-875`）。単一ページ固定、ページ番号入力ジャンプ不可（`main.slint:255-261`）、サムネイルがテキストのみで画像なし＆60 件打ち切り（`main.slint:22-26, 389-420`, `controller.rs:771`）。毎回 `Pdf::new` 再パース（`pdf_backend.rs:104-110`）＋ホイール連打デバウンスなしで 2 スレッド Tokio ワーカー詰まり（`main.rs:179`, `controller.rs:381-397`）。本文検索・TOC なし。日本語非埋め込み PDF フォントフォールバック未設定（`pdf_backend.rs:111`）。
- **★ GIF 描画破損＆メモリ爆発・画像二重デコード・MP4 虚偽ステータス**: GIF の Disposal Method とフレーム `delay` を無視し 180f 全展開で LRU 予算を無視（`media_engine.rs:258-303, 413`）。画像オープン時にフルデコードを 2 回同期実行（`media_engine.rs:428`）＆回転も同期ブロック（`controller.rs:416-434`）。全ファイル全バイト常駐設計（`media_engine.rs:385`）。`media_engine.rs:116-117` が `"MP4/MKV bridge active"` と表示しつつ MP4 を非対応エラーで弾く。
- **Markdown 品質＆日常画像操作欠落**: 太字/斜体/リンク/画像消失、テーブル `" | "` 連結、コード非等幅、見出しジャンプ 44px 固定見積ズレ（`media_engine.rs:143-240`, `controller.rs:826`）。クリップボードコピー（既存 `clipboard.rs` 未使用）・左右パネル折り畳み＆リサイズ（544px 常時占有 at `main.slint:314, 518`）・`F11` フルスクリーン・2 枚比較・EXIF 欠落。毎フレームヒストグラム再計算＆`SharedPixelBuffer` コピー（`controller.rs:972-1018`）。

#### 優先度別改善機会（Omni Viewer）
- **P0**:
  1. **遅延ロード型フォルダオープン・複数選択・検索/ソート・キーボードファイル巡回・`SingleInstanceGuard` 引数転送** (`controller.rs:254-280`, `media_engine.rs:44-76, 374-450`, `main.slint:170-192`, `main.rs:166`): `MediaEntry` を `PathBuf`＋軽量メタデータのみに刷新（1 万ファイルでも数十 ms）。
  2. **実ビューポート基準 Fit Page / Fit Width / Fit Height / 100% 等倍＋カーソル基準ズーム（上限 8.0x・パン境界クランプ）** (`zoomable_viewport.slint:32-97`, `controller.rs:381-411, 977-989`)。
  3. **PDF 抜本強化（`scale_factor()` 乗算 HiDPI・120ms デバウンス・`Arc<Pdf>` 再利用・ページ番号入力ジャンプ・サムネイル 60 件上限撤廃＋隣接ページ先読み）** (`controller.rs:381-398, 770-803, 871-938`, `pdf_backend.rs:98-140`)。
  4. **GIF Disposal Method/delay 修正＆遅延デコード＋画像二重デコード／同期回転フリーズ解消** (`media_engine.rs:258-303, 406-436`, `controller.rs:416-434`)。
  5. **クリップボードコピー (`Ctrl+C`)・左右パネル折り畳み＆`VerticalSplitHandle`・`F11` フルスクリーン** (`main.slint:308-595`, `crates/desktop-integration/src/clipboard.rs:26-98`)。
- **P1**: PDF 連続スクロール（仮想 `ListView`）・`Ctrl+F` 検索・しおり TOC・日本語フォントフォールバック検証；実サムネイル画像＆行バッチ仮想化グリッドギャラリー；Markdown 品質刷新（`StyledText`＋テーブル＋等幅コード/コピー＋`Ctrl+F`）；実動画 FFmpeg ストリーミングブリッジ＆音量/ミュート。
- **P2**: 2 枚同期比較モード＆EXIF・64/256 ビン RGBA ヒストグラム；ゴミ箱削除/リネーム/お気に入り・スライドショー・OS D&D。

---

### 2.4 `apps/data-studio`（SQLite / CSV / JSON データスタジオ）

#### 実利用シーン
1. 本番ダンプの数十 MB〜数 GB・数十テーブル `.sqlite3` を開き、テーブル・カラム型を俯瞰しつつ条件絞り込み・ページングで調査する。
2. 5 万〜50 万行の日本語 UTF-8 CSV/JSON を取り込み、`GROUP BY` / `JOIN` で集計して結果を CSV/JSON/TSV 出力する。
3. 複数 SQL タブで試行錯誤し、選択文のみ `Ctrl+Enter` 実行、問題行の全文・JSON・NULL を確認して安全に編集・行挿入・削除する。
4. 15〜40 列のワイドテーブルを `Shift+Wheel` や矢印/`Tab` で横断し、複合フィルタと独立したカラム分布ヒストグラムを併用する。
5. 検証クエリを履歴や保存スニペットから安全に呼び出し（即実行せず確認後実行）、結果をコピー・保存する。

#### 現状の使い勝手の問題点
- **グリッドキーボード操作全滅＆横ホイール非対応**: 矢印・`Tab`・`F2`/`Enter`・`Home`/`End`・`Ctrl+C`・`Ctrl+Z` すべて未実装（`crates/ui-kit/ui/data/dynamic_data_grid.slint:236-382`, `apps/data-studio/ui/main.slint:142-162`）。`scroll-event` 未実装で `Shift+Wheel`/横スワイプ不可（`dynamic_data_grid.slint:385-485`）。列リサイズドラッグ中に 0.5px ごと `lazy_model.notify_reset()`（`controller.rs:471`）。
- **長文・JSON 閲覧不能 & `NULL`/`Float`/`BLOB` データ破壊リスク**: 30px 1 行固定＋`elide` で全文閲覧不能、単一行 `LineEdit` で改行/JSON 編集破綻（`dynamic_data_grid.slint:111-138, 350-360`）。`NULL` を開いて `Enter` するだけで `""` に上書き（`dynamic_data_grid.slint:315`, `dynamic_table.rs:111`）。`Float` が `{v:.3}` 丸め値で編集され精度劣化（`dynamic_table.rs:85-91`）。`BLOB` が `"<BLOB ...B>"` 文字列化され編集でバイナリ破壊（`db.rs:621`）。行 INSERT/DELETE 不可（`controller.rs:505-551`）。
- **SQL エディタ消失事故＆機能不足**: テーブル選択で `ui.set_sql_text(sql_preview)` が書きかけ SQL を無警告上書き（`controller.rs:807-808`）。高さ `118px` 固定・非等幅・単一タブ・選択実行不可（`main.slint:351-393`）。履歴クリックで即実行＆20 件メモリ限定（`controller.rs:432-436, 901`）。Schema Explorer が 4 カラム省略表示のみで毎回全テーブル同期 `SELECT COUNT(*)` ブロック（`controller.rs:945-978`, `db.rs:228-267`）。
- **5,000 行サイレント打ち切り・CSV 型劣化・フィルタ/ヒストグラム制約・同期 I/O**: `LIMIT 5000` 無言打ち切り（`controller.rs:805`）。CSV/JSON 取込で全列 `TEXT` 劣化し数値ソート破綻（`db.rs:456, 521`）。単一フィルタのみ＆フィルタ列とヒストグラム列が強制連動（`main.slint:403-449`）、ヒストグラム 8 バーが 17px 幅に潰れ `median` も破棄（`controller.rs:1034`, `mini_charts.slint:29-61`）。Open/Import/Export がすべて UI スレッド同期（`controller.rs:245-387`）。

#### 優先度別改善機会（Data Studio）
- **P0**:
  1. **グリッドキーボード操作（矢印/`Tab`/`F2`/`Enter`/`Ctrl+C`/`Ctrl+Z`）＋アクティブセル強調** (`dynamic_data_grid.slint:140-382`, `main.slint:142-162`): 選択移動時はプロパティ更新のみでモデル再構築ゼロ。
  2. **`Shift+Wheel`/タッチパッド横スクロール＋列幅のヘッダ直接バインドによるリサイズ時 `notify_reset()` 撤廃** (`dynamic_data_grid.slint:236-382`, `controller.rs:471`)。
  3. **Cell Inspector（全文・改行・JSON Pretty・`Set NULL` トグル・`CellValue::Blob` 保護・`Float` 完全精度 `edit_text()`）** (`dynamic_data_grid.slint:315, 350-360`, `db.rs:621`, `dynamic_table.rs:85-91`)。
  4. **SQL 保護＆実用化（テーブル閲覧と複数 SQL クエリタブ分離、`SplitHandle` リサイズ、`CodeTextEdit` 等幅＆選択範囲 `Ctrl+Enter` 実行）** (`controller.rs:807-864`, `main.slint:254-393`)。
  5. **重量 I/O・ダイアログ・`COUNT(*)` の非同期化＋`OFFSET/LIMIT` ページャ＆総件数明示** (`controller.rs:245-387, 802-811, 945-978`, `db.rs:241-244`)。
- **P1**: 行 INSERT/DELETE＋CSV/JSON 先頭 1,000 行型推論（`INTEGER`/`REAL`/`TEXT`）；複数列 AND フィルタ＋演算子拡充＆ヒストグラム独立列選択・中央値表示・見やすいバー；Schema Explorer `TreeView` 展開（ダブルクリック挿入）＆履歴の読込/実行分離・永続化。
- **P2**: SQLite DB エクスポート、ピボット集計、TSV/Markdown/SQL INSERT コピー。

---

### 2.5 `apps/log-workbench`（リアルタイムログ＆JSONL ワークベンチ）

#### 実利用シーン
1. 開発サーバーやコンテナの `.log`/`.jsonl` を `Live Tail` 監視し、過去ログを読むため上スクロールしたら自動一時停止、ボタン 1 つで最新追従へ復帰する。
2. 10 万〜50 万行から `WARN + ERROR` を同時表示し、ノイズを除外フィルタ（`-healthcheck`）で消し、障害時間帯に絞り込む。
3. 複数行スタックトレースを 1 イベントとして確認し、構造化 JSON の整形表示から `trace_id` を選択コピーまたはワンクリックでフィルタ／除外する。
4. フィルタで前後文脈を消さず、Find モードでハイライト＋`Enter`/`Shift+Enter` で一致箇所を巡回する。
5. 複数行を範囲選択（`Shift+クリック`）コピー、ブックマーク＋調査メモを付与、複数サービスログタブを行き来して時系列照合・レポート出力する。

#### 現状の使い勝手の問題点
- **★ 上スクロールしても 250ms ごとに底へ強制連行＆アイドル時偽グラフ浪費**: `live_tail_active && auto_follow` 中は上スクロール検知がなく毎回 `scroll-to-bottom()` 実行（`controller.rs:233-304`, `main.slint:178-183`）。さらに `live_tail_active == false` でも 250ms ごとに `120.0 + t.sin() * 25.0` の偽データを描き続け `request_redraw()` を叩く CPU/バッテリー浪費（`main.rs:221-231`, `controller.rs:277-300`）。CLI 実ファイル指定時も 102,000 行のダミーを強制生成し Tab #0 が閉じられない（`main.rs:203-210`, `controller.rs:1126-1127`）。
- **★ スタックトレース粉砕＆実務フィルタ欠落**: 改行機械分割でスタックトレース行が `INFO` 扱いになり `ERROR` フィルタで消滅（`engine.rs:92-186, 381-386`）。レベル複数選択不可、除外フィルタなし、時間帯フィルタなし、実装済みの `module_filter`（`engine.rs:57`）が UI 未露出、大文字小文字区別トグルなし（`engine.rs:228`）。Filter と Find（ハイライト＆`Enter`/`Shift+Enter` ジャンプ）の分離なし（`main.slint:341-347, 554-561`）。
- **ログ一覧・Inspector・ファイル読込の不足**: 一覧にキーボード移動・等幅フォント・列管理・折り返し・横スクロール・複数行範囲選択なし（`main.slint:464-564`）。Inspector（幅 `360px` 固定）の Raw 表示が選択不能 `Text` で `trace_id` 等を部分コピーできず、JSON Pretty Print もなし（`main.slint:568-670`）。`fs::read_to_string` 同期実行で巨大ファイル UI ブロック＆非 UTF-8 失敗（`engine.rs:378-386`, `controller.rs:499-526`）。ブックマークメモなし・ローテーションズレ（`engine.rs:346, 493-509`）。

#### 優先度別改善機会（Log Workbench）
- **P0**:
  1. **上スクロール検知による `Auto-Follow` 自動一時停止＋「最新へ戻る」ボタン＆アイドル時偽プロット完全停止** (`controller.rs:233-304`, `main.rs:221-231`, `main.slint:178-191`)。
  2. **複数レベル選択（`LevelMask`）＋除外フィルタ＋大文字小文字トグル＋`module`/JSON フィールドワンクリックフィルタ** (`engine.rs:54-61, 189-233`, `main.slint:335-373`)。
  3. **Inspector 刷新（選択コピー可能 `read-only TextEdit`、Raw / Pretty JSON / Stack Trace 切替、等幅フォント、`VerticalSplitHandle` リサイズ）** (`main.slint:460-670`, `controller.rs:1172-1203`)。
  4. **Filter / Find モード分離（`Enter`/`Shift+Enter` ジャンプ）＋可視行のみ `StyledText::from_markdown` マッチハイライト** (`main.slint:341-347, 554-561`): 可視 ~30 行のみ生成で 20 万行でも O(1)。
  5. **マルチライン／スタックトレース束ね（`+N lines` バッジ）＆非同期・`from_utf8_lossy` ストリーミング読込** (`engine.rs:92-186, 378-412`, `controller.rs:499-526`)。
- **P1**: キーボード操作（矢印/`PgUp`/`PgDn`/`Home`/`End`/`B`）＋`Shift+Click` 複数行範囲コピー；時間帯フィルタ＋列表示/折り返し/横スクロール＋手動 Reload＋CLI 起動時の 10 万行サンプル生成スキップ。
- **P2**: ブックマーク注釈メモ・インシデントレポート出力、2 タブ並べて比較（Split Tab）。

---

### 2.6 `apps/md-studio`（ローカルファースト Markdown ナレッジスタジオ）

#### 実利用シーン
1. ネストフォルダ構造＋数百ノートの実 Obsidian Vault を開き、フォルダ・ノートの作成・リネーム・移動・削除を行う。
2. 日本語 IME で長文仕様書を集中執筆しつつ、`Ctrl+B`（太字）/`Ctrl+I`（斜体）/`Ctrl+K`（リンク）/`Tab` インデント・箇条書き自動継続を使う。
3. `[[` 入力で wikilink 補完し、プレビュー上の `[[関連ノート]]` クリックで即ジャンプ（未作成なら自動生成）、`#タグ` やバックリンクで知識回遊する。
4. スプリットビューでエディタ⇔プレビューがスクロール同期し、アウトライン双方向ジャンプ・ノート内検索置換 (`Ctrl+F`/`Ctrl+H`)・Vault 全文検索スニペット表示を使う。
5. 画像貼付・YAML Frontmatter 管理・HTML/PDF エクスポートを行う。
6. Git / Syncthing 併用時に外部変更を自動反映（未編集は自動リロード、編集中は差分比較）し、未保存終了確認でデータを守る。

#### 現状の使い勝手の問題点
- **★ 致命的: ノート削除がディスク `.md` を消さない（再起動で復活）**: `apps/md-studio/src/vault.rs:430-444` の `delete_active_note()` がメモリ上の `Vec` から抜くだけで `fs::remove_file` もゴミ箱移動も呼ばない。
- **★ 毎打鍵のパフォーマンス＆Undo 地雷**: `on_editor_text_changed`（`controller.rs:451-484, 885-905`）がデバウンスなしで毎打鍵同期実行: ①文書丸ごとクローンを `UndoStack(64)` に積む（64 文字で履歴溢れ＋`TextInput` 内蔵 `Ctrl+Z` と不整合）、②`auto_save_on_change` が UI トグル不在なのに既定 `true` のため毎打鍵同期 `fs::write`（`controller.rs:83, 361-368, 468-470`, `settings.rs:63`）、③`rebuild_backlinks()` で全 Vault 走査（`vault.rs:329-351`）、④`sync_vault_list` で全件全文検索（`vault.rs:363-403`）、⑤`preview_model.set_vec` でプレビュー全再構築。
- **ネストフォルダツリー＆CRUD 不在**: フラット `ListView` のみ（`main.slint:348-396`）。フォルダ作成/リネーム/削除、ノートリネーム/移動が不可、新規ノート名固定（`controller.rs:292`）。
- **執筆支援・ショートカット衝突**: `Ctrl+B` がサイドバー開閉に奪われ（`main.slint:173-176`）、書式ツールバー・`Ctrl+B/I/K`・箇条書き継続・`Tab` インデント・`[[` 補完・`Ctrl+F/H`・画像貼付すべて未実装。
- **★ プレビューのインライン装飾全消失＆`[[wikilink]]` クリック不可**: `markdown.rs:123-290`・`main.slint:479-663` で太字・斜体・打消・リンク・画像がすべて無視され平文になり、`[[wikilink]]` クリック遷移も不可。番号付きリストが `•` 化、ネストリスト崩壊（`markdown.rs:188`）、テーブル `" | "` 連結、コード非等幅＆コピーボタンなし、YAML Frontmatter 未分離。
- **検索・タグ・スクロール同期・外部監視・レイアウト**: 全文検索スニペットを計算済みなのに破棄（`controller.rs:760-764`）。タグクリック不可（`main.slint:763-782`）。エディタ⇔プレビュー同期スクロールなし、アウトラインが粗い高さ推定でプレビューのみ移動（`controller.rs:523-550, 859-883`）。外部監視が現在 1 ノート限定＆未編集でも警告バナー遮断（`controller.rs:117-128`）。3 ペイン幅固定・右パネル開閉 UI なし（`main.slint:58, 316, 670`）。

#### 優先度別改善機会（MD Studio）
- **P0**:
  1. **打鍵処理デバウンス（プレビュー 120ms / Auto-Save 1,000ms）＋増分バックリンク更新＋Undo 統合＋Auto-Save UI トグル露出** (`controller.rs:361-484`, `vault.rs:329-351`)。
  2. **`slint::StyledText::from_markdown(&str)` によるインライン装飾＆クリック可能 `[[wikilinks]]`/`#tags`/URL＋YAML Frontmatter 分離** (`markdown.rs:80-303`, `main.slint:479-663`): Slint 1.19.1 公開 API を活用し `[[Target|Alias]]`→`[Alias](wikilink://Target)` 変換＋`StyledText { selectable: true; link-clicked(url) => ... }` でクリック遷移＆未作成ノート生成を実現。
  3. **`TreeView` ネストフォルダツリー＋ファイル/フォルダ CRUD（確認付き実ファイル削除/ゴミ箱・リネーム・移動）＋未保存終了確認** (`main.slint:348-396`, `vault.rs:405-456`)。
  4. **書式ツールバー＆標準ショートカット再編（`Ctrl+B` 太字 / `Ctrl+I` 斜体 / `Ctrl+K` リンク、サイドバーは `Ctrl+\`）＋`CodeTextEdit` による IME 安全な選択ラップ・箇条書き継続・`Tab` インデント** (`main.slint:153-190, 438-442`)。
- **P1**: エディタ⇔プレビュー同期スクロール＋アウトライン双方向ジャンプ＋ノート内検索置換 (`Ctrl+F`/`Ctrl+H`)；全文検索スニペット表示＋クリック可能 `#tag` フィルタ＋`[[` 補完ポップアップ；テーブル真グリッド・ネスト/番号リスト・等幅コード＆コピーボタン・画像貼付；Vault 全体監視＋未編集自動リロード＋`DiffViewer` 競合比較＋`SplitHandle`＆右パネル開閉。
- **P2**: HTML / PDF エクスポート（`pulldown-cmark::html`＋`pdf-writer`）、複数ノートタブ。

---

## 3. Stage 3 に向けた横断実装ロードマップ（案）

効果対コストおよび依存関係に基づき、Stage 3 の実装は以下の 3 Wave 構成を推奨する。

1. **Wave 1 — 横断基盤の止血（最大レバレッジ）**:
   - `ui-kit`: `CommandPalette` IME 安全化＆動的高さ＆i18n、`ToastManager` TTL 自動消去、`UiTokens` (`font-mono`, `focus-ring`)、共有 `CodeTextEdit`、`ZoomableViewport` 実寸法＆カーソル基準ズーム、`TimelineState` 拡張、`StatusBar`↔`ShortcutOverlay` 整合接続。
   - 共通アプリ土台: `on_close_requested` 未保存確認、`rfd::AsyncFileDialog` 非同期化、`SplitHandle` 適用＋ペイン幅／ウィンドウ寸法／`recent_files` 永続化。
2. **Wave 2 — 全 6 アプリの P0 コア直接操作・データ安全性・実用基盤**:
   - **Office Suite**: モジュール別 `UndoStack` 分離＆文字編集 Undo 化＆IME 書き戻し撤廃＆Dirty 保存／読込；**Calc** セル内インライン編集＋キーボードナビ＋差分再計算＆`row_changed(r)`＋数値右寄せ＆列リサイズ＆ドラッグ横スクロール；**Writer** 紙面アクティブブロック直接 `TextInput` 編集＋日本語 PDF 出力；**Slides** キャンバス直接編集＋スタイルインスペクタ＋8 点リサイズ＆部分更新＋プレゼン全画面対応。
   - **Video Studio**: タイムライン水平スクロール/パン/カーソル基準ズーム＋左右エッジ直接トリム＆スナップガイド線＋実フォント日本語テロップ＆種別連動インスペクタ/Undo＋エクスポート設定ダイアログ＆実 FFmpeg MP4 パイプ接続＋実時間同期＆WGPU 無駄 CPU 合成排除。
   - **Omni Viewer**: 遅延ロードフォルダオープン/検索/ソート/左右キー巡回＋実寸法 Fit＆カーソル基準ズーム＋PDF HiDPI/デバウンス/`Arc<Pdf>`/ページジャンプ/サムネイル上限撤廃＋GIF 修正＆画像非同期化＋`Ctrl+C` コピー/パネル収納/`F11`。
   - **Data Studio**: グリッドキーボード操作＋`Shift+Wheel` 横スクロール＆リサイズ軽量化＋Cell Inspector（NULL/BLOB/Float 保護）＋SQL 保護＆複数タブ＋非同期 I/O・ページング。
   - **Log Workbench**: 上スクロール `Auto-Follow` 自動停止＆アイドル偽プロット停止＋複数レベル/除外/フィールドフィルタ＋Filter/Find 分離＆可視行ハイライト＋スタックトレース統合＋選択コピー可能 Inspector＋非同期ロッシー読込。
   - **MD Studio**: 打鍵デバウンス/増分更新/Auto-Save UI＋`StyledText` インライン装飾＆クリック可能 `[[wikilinks]]`＋Frontmatter 分離＋`TreeView` フォルダ＆実ファイル削除/リネーム＋書式ツールバー＆標準ショートカット再編。
3. **Wave 3 — 実務の完成度を高める P1 / P2 仕上げ**:
   - `ContextMenuArea` 全アプリ展開、Calc 範囲選択/TSV コピペ/複数シート、Writer Table 罫線/検索置換、Slides 縮小サムネイル/図形 PDF、Video Studio トラック増減/音声再生/プロジェクト保存、Omni Viewer PDF 連続スクロール/検索/グリッドギャラリー/FFmpeg 動画、Data Studio 行 INSERT・DELETE/CSV 型推論/複合フィルタ、Log Workbench 時間帯フィルタ/複数行範囲コピー、MD Studio 同期スクロール/検索スニペット/画像貼付/Vault 全体監視＋`DiffViewer`。

---

## 4. 未検証・実機確認項目（事実と推測の分離）

以下は机上コード精査だけでは確定できず、Stage 3 実装時および Kubuntu 26.04 LTS（KDE Wayland）/ Windows 11 実機で必ず検証する項目である。

- [ ] **日本語 IME 変換確定 `Enter` / キャンセル `Esc` の挙動**: `CommandPalette`（`LineEdit.accepted` 移行後）、`CodeTextEdit`（`preedit-text` ガード併用時の `Enter` 箇条書き継続・Writer ブロック分割）、Calc セル選択中の初打日本語直接入力開始（MS-IME / Fcitx5+Mozc 双方）。
- [ ] **Slint 1.19.1 `StyledText::from_markdown` の描画・リンククリック・テキスト選択**: 日本語混在・長文折り返し・`wikilink://` カスタムスキーム URI での `link-clicked` 発火と `ListView` 内パフォーマンス。
- [ ] **PDF 日本語フォント**: `pdf-writer 0.15` による Type0/CIDFont サブセット埋め込み PDF が `hayro 0.9`（`omni-viewer`）および OS 標準 PDF ビュアー（Okular / Edge）で崩れず描画されること、および `hayro` での非埋め込み日本語 PDF フォントフォールバック挙動。
- [ ] **OS 外部ファイル D&D**: `i-slint-backend-winit` のカスタムイベントフックによる `WindowEvent::DroppedFile` が KDE Wayland / Windows 11 双方で安全に取得可能か。
- [ ] **実機パフォーマンス回帰計測**: Calc `row_changed(r)` 移行後の FPS 改善（`29.63 FPS` → 目標 `55+ FPS`）、Video Studio WGPU モードの CPU 削減効果、MD Studio 500 ノート環境での打鍵レイテンシ、Log Workbench アイドル時 CPU 使用率。
