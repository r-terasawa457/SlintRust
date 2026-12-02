//! Local-first Markdown Vault manager: folder loader, built-in Japanese/English sample vault,
//! cross-vault `[[wikilink]]` backlink index, full-text search, Undo/Redo, and external file
//! modification conflict detection (`app_core::file_watch::FileChangeDetector`).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use app_core::file_watch::{FileChangeDetector, FileChangeKind};
use ui_kit::undo_stack::UndoStack;

use crate::markdown::{ParsedMarkdown, parse_markdown_document};

#[derive(Debug, Clone)]
pub struct VaultNote {
    pub id: String,
    pub folder: String,
    pub title: String,
    pub path: Option<PathBuf>,
    pub content: String,
    pub saved_content: String,
    pub parsed: ParsedMarkdown,
    pub detector: Option<FileChangeDetector>,
    pub external_conflict: bool,
}

impl VaultNote {
    pub fn from_text(
        id: impl Into<String>,
        folder: impl Into<String>,
        title: impl Into<String>,
        content: impl Into<String>,
        path: Option<PathBuf>,
    ) -> Self {
        let content = content.into();
        let parsed = parse_markdown_document(&content);
        let detector = path.as_ref().map(FileChangeDetector::new);
        Self {
            id: id.into(),
            folder: folder.into(),
            title: title.into(),
            path,
            saved_content: content.clone(),
            content,
            parsed,
            detector,
            external_conflict: false,
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.content != self.saved_content
    }

    pub fn update_content(&mut self, new_content: String) {
        self.content = new_content;
        self.parsed = parse_markdown_document(&self.content);
    }

    pub fn save_to_disk(&mut self) -> Result<(), String> {
        if let Some(path) = &self.path {
            if let Some(parent) = path.parent()
                && !parent.as_os_str().is_empty()
            {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            fs::write(path, &self.content).map_err(|e| format!("保存に失敗しました: {e}"))?;
            if let Some(det) = self.detector.as_mut() {
                det.reset_to_current();
            }
        }
        self.saved_content = self.content.clone();
        self.external_conflict = false;
        Ok(())
    }

    pub fn poll_external_change(&mut self) -> bool {
        let Some(det) = self.detector.as_mut() else {
            return false;
        };
        match det.poll() {
            FileChangeKind::Appended { .. } | FileChangeKind::ModifiedOrRotated { .. } => {
                self.external_conflict = true;
                true
            }
            FileChangeKind::Unchanged | FileChangeKind::Missing => false,
        }
    }

    pub fn reload_from_disk(&mut self) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let disk_text = fs::read_to_string(path).map_err(|e| e.to_string())?;
        self.saved_content = disk_text.clone();
        self.update_content(disk_text);
        self.external_conflict = false;
        if let Some(det) = self.detector.as_mut() {
            det.reset_to_current();
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BacklinkRef {
    pub source_note_id: String,
    pub source_title: String,
    pub snippet: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    pub note_id: String,
    pub title: String,
    pub folder: String,
    pub match_count: usize,
    pub snippet: String,
}

pub struct VaultState {
    pub root_dir: Option<PathBuf>,
    pub notes: Vec<VaultNote>,
    pub active_note_idx: usize,
    pub backlinks: HashMap<String, Vec<BacklinkRef>>,
    pub undo: UndoStack<String>,
    pub deleted_stash: Option<(usize, VaultNote)>,
    pub next_note_seq: usize,
}

impl VaultState {
    pub fn sample_vault() -> Self {
        let notes = vec![
            VaultNote::from_text(
                "welcome",
                "guides",
                "SlintRust ナレッジ基盤",
                "\
# SlintRust ナレッジ基盤

#slint #rust #architecture #phase7

このノートは **ローカルファースト Markdown スタジオ** のサンプル Vault です。
関連ノート: [[Slint 1.19 の壁と回避策]] / [[日本語 IME とショートカット設計]] / [[パフォーマンス計測メモ]]

> Slint の `@markdown(...)` はコンパイル時専用であり、動的 Markdown プレビューには `pulldown-cmark` によるブロック分割 `ListView` 設計が有効です。

## チェックリスト（プレビュー側でクリック切替可能）

- [x] `pulldown-cmark 0.13` による構造化ブロック変換
- [x] `[[wikilink]]` バックリンク自動インデックス
- [ ] Windows 11 実機での MS-IME 変換確定テスト
- [ ] 外部エディタ編集の競合バナー検証

## 技術比較サマリー

| 項目 | Slint 標準 `StyledText` | ブロック分割 `ListView` |
| --- | --- | --- |
| 動的パース | コンパイル時のみ | 実行時リアルタイム |
| 見出し・表・コード | 非対応 | 完全対応 |
| インタラクティブ Task | 非対応 | クリックで原文更新 |

```rust
// pulldown-cmark AST -> Vec<PreviewBlock> -> Slint ListView
let parsed = parse_markdown_document(markdown_source);
println!(\"blocks={} outline={}\", parsed.blocks.len(), parsed.outline.len());
```

---
",
                None,
            ),
            VaultNote::from_text(
                "slint-walls",
                "guides",
                "Slint 1.19 の壁と回避策",
                "\
# Slint 1.19 の壁と回避策

#slint #walls #architecture

実用デスクトップアプリを 3 本実装して直面した主要な壁を記録します。
ホーム: [[SlintRust ナレッジ基盤]] / 計測値: [[パフォーマンス計測メモ]]

## 1. 動的カラム DataGrid の壁

Slint の struct はコンパイル時固定フィールドのため、SQLite / CSV の任意カラム数には `cells: [DynamicCellData]` + カスタム Lazy `slint::Model` が必須になります。

## 2. ライブ tail -f と ListView フリッカー

毎回の追記で `ModelNotify::reset()` を呼ぶとスクロール位置が飛びます。`ModelNotify::row_added(old_len, added)` で差分通知するのが正解です。

- [x] `LazyDynamicTableModel` による O(1) 可視行マテリアライズ
- [x] `ModelNotify::row_added` 増分追記
",
                None,
            ),
            VaultNote::from_text(
                "ime-shortcuts",
                "ux",
                "日本語 IME とショートカット設計",
                "\
# 日本語 IME とショートカット設計

#ime #ux #japanese #keyboard

`TextEdit` にフォーカスがある状態で単一キー（`?`, `j`, `k`）や `Enter`/`Esc` を `capture-key-pressed` で横取りすると、日本語 IME の変換確定やキャンセルが誤爆します。

関連: [[SlintRust ナレッジ基盤]] / [[Slint 1.19 の壁と回避策]]

## 採用したルール

1. `capture-key-pressed` では **`Ctrl+K` / `Ctrl+S` / `Ctrl+B` / `Ctrl+1..3` 等の修飾キー付きコードのみ** を処理する。
2. 素のキー入力・`Enter`・`Esc` は `TextEdit` と OS IME へそのまま通す。
3. Rust 側からのテキスト置換（ノート切替・Undo・タスク切替）は `doc_revision` ガードでフィードバックループを防止する。
",
                None,
            ),
            VaultNote::from_text(
                "perf-notes",
                "benchmarks",
                "パフォーマンス計測メモ",
                "\
# パフォーマンス計測メモ

#performance #kubuntu #wayland

Kubuntu 26.04 LTS（KDE Wayland）における `release-thin` 実測記録テンプレートです。
参照: [[SlintRust ナレッジ基盤]] / [[Slint 1.19 の壁と回避策]]

## 計測観点

- バイナリサイズ（`release-thin`）
- 実機 Wayland 60 FPS・`step_avg_ms`・P95・`VmRSS`
- 200,000 行ログ検索 / 100,000×12 SQLite Lazy Model / 10,000 行 Markdown AST 変換
",
                None,
            ),
            VaultNote::from_text(
                "sqlite-recipes",
                "recipes",
                "SQLite クエリ活用レシピ",
                "\
# SQLite クエリ活用レシピ

#sqlite #data #recipes

`apps/data-studio` で使える実用クエリ集。関連: [[パフォーマンス計測メモ]]

```sql
SELECT category, COUNT(*) AS cnt, ROUND(AVG(amount), 1) AS avg_amount
FROM orders
GROUP BY category
ORDER BY avg_amount DESC;
```
",
                None,
            ),
        ];

        let next_note_seq = notes.len() + 1;
        let mut state = Self {
            root_dir: None,
            notes,
            active_note_idx: 0,
            backlinks: HashMap::new(),
            undo: UndoStack::new(64),
            deleted_stash: None,
            next_note_seq,
        };
        state.rebuild_backlinks();
        state
    }

    pub fn load_directory(root_dir: PathBuf) -> Result<Self, String> {
        let mut notes = Vec::new();
        collect_markdown_files(&root_dir, &root_dir, &mut notes)?;
        notes.sort_by(|a, b| a.folder.cmp(&b.folder).then_with(|| a.title.cmp(&b.title)));
        if notes.is_empty() {
            return Err("選択したフォルダに .md ファイルが見つかりませんでした".into());
        }
        let next_note_seq = notes.len() + 1;
        let mut state = Self {
            root_dir: Some(root_dir),
            notes,
            active_note_idx: 0,
            backlinks: HashMap::new(),
            undo: UndoStack::new(64),
            deleted_stash: None,
            next_note_seq,
        };
        state.rebuild_backlinks();
        Ok(state)
    }

    pub fn active_note(&self) -> Option<&VaultNote> {
        self.notes.get(self.active_note_idx)
    }

    pub fn active_note_mut(&mut self) -> Option<&mut VaultNote> {
        self.notes.get_mut(self.active_note_idx)
    }

    pub fn select_note_by_id(&mut self, id: &str) -> bool {
        if let Some(pos) = self.notes.iter().position(|n| n.id == id) {
            self.active_note_idx = pos;
            self.undo = UndoStack::new(64);
            true
        } else {
            false
        }
    }

    pub fn select_note_by_title(&mut self, title: &str) -> bool {
        let needle = title.trim().to_lowercase();
        if let Some(pos) = self
            .notes
            .iter()
            .position(|n| n.title.to_lowercase() == needle || n.id.to_lowercase() == needle)
        {
            self.active_note_idx = pos;
            self.undo = UndoStack::new(64);
            true
        } else {
            false
        }
    }

    pub fn rebuild_backlinks(&mut self) {
        let mut map: HashMap<String, Vec<BacklinkRef>> = HashMap::new();
        for note in &self.notes {
            for target in &note.parsed.wikilinks {
                let key = target.to_lowercase();
                let snippet = note
                    .content
                    .lines()
                    .find(|l| l.contains(&format!("[[{target}")))
                    .unwrap_or("")
                    .trim()
                    .chars()
                    .take(80)
                    .collect();
                map.entry(key).or_default().push(BacklinkRef {
                    source_note_id: note.id.clone(),
                    source_title: note.title.clone(),
                    snippet,
                });
            }
        }
        self.backlinks = map;
    }

    pub fn backlinks_for_active(&self) -> Vec<BacklinkRef> {
        let Some(note) = self.active_note() else {
            return Vec::new();
        };
        self.backlinks
            .get(&note.title.to_lowercase())
            .cloned()
            .unwrap_or_default()
    }

    pub fn search_full_text(&self, query: &str) -> Vec<SearchHit> {
        let q = query.trim().to_lowercase();
        let mut hits = Vec::new();
        for note in &self.notes {
            if q.is_empty() {
                hits.push(SearchHit {
                    note_id: note.id.clone(),
                    title: note.title.clone(),
                    folder: note.folder.clone(),
                    match_count: 0,
                    snippet: note.parsed.tags.iter().map(|t| format!("#{t}")).collect::<Vec<_>>().join(" "),
                });
                continue;
            }
            let title_match = note.title.to_lowercase().contains(&q);
            let tag_match = note.parsed.tags.iter().any(|t| t.to_lowercase().contains(&q));
            let body_lc = note.content.to_lowercase();
            let body_matches = body_lc.matches(&q).count();
            let total = body_matches + usize::from(title_match) + usize::from(tag_match);
            if total > 0 {
                let snippet = note
                    .content
                    .lines()
                    .find(|l| l.to_lowercase().contains(&q))
                    .unwrap_or(&note.title)
                    .trim()
                    .chars()
                    .take(80)
                    .collect();
                hits.push(SearchHit {
                    note_id: note.id.clone(),
                    title: note.title.clone(),
                    folder: note.folder.clone(),
                    match_count: total,
                    snippet,
                });
            }
        }
        hits.sort_by(|a, b| b.match_count.cmp(&a.match_count).then_with(|| a.title.cmp(&b.title)));
        hits
    }

    pub fn create_note(&mut self, title: impl Into<String>, folder: impl Into<String>) -> usize {
        let title = title.into();
        let folder = folder.into();
        let seq = self.next_note_seq;
        self.next_note_seq += 1;
        let id = format!("note-{seq}");
        let path = self.root_dir.as_ref().map(|root| {
            if folder.is_empty() || folder == "root" {
                root.join(format!("{title}.md"))
            } else {
                root.join(&folder).join(format!("{title}.md"))
            }
        });
        let initial = format!("# {title}\n\n#notes\n\n- [ ] 最初のタスク\n");
        let mut note = VaultNote::from_text(id, folder, title, initial, path);
        if note.path.is_some() {
            note.saved_content = String::new();
        }
        self.notes.push(note);
        self.active_note_idx = self.notes.len() - 1;
        self.undo = UndoStack::new(64);
        self.rebuild_backlinks();
        self.active_note_idx
    }

    pub fn delete_active_note(&mut self) -> Option<String> {
        if self.notes.len() <= 1 {
            return None;
        }
        let idx = self.active_note_idx;
        let removed = self.notes.remove(idx);
        let title = removed.title.clone();
        self.deleted_stash = Some((idx, removed));
        if self.active_note_idx >= self.notes.len() {
            self.active_note_idx = self.notes.len() - 1;
        }
        self.undo = UndoStack::new(64);
        self.rebuild_backlinks();
        Some(title)
    }

    pub fn restore_deleted_note(&mut self) -> bool {
        let Some((idx, note)) = self.deleted_stash.take() else {
            return false;
        };
        let insert_at = idx.min(self.notes.len());
        self.notes.insert(insert_at, note);
        self.active_note_idx = insert_at;
        self.undo = UndoStack::new(64);
        self.rebuild_backlinks();
        true
    }
}

fn collect_markdown_files(
    root: &Path,
    dir: &Path,
    out: &mut Vec<VaultNote>,
) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|e| e.to_string())?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !name.starts_with('.') && name != "target" && name != "node_modules" {
                collect_markdown_files(root, &path, out)?;
            }
        } else if path.extension().and_then(|e| e.to_str()) == Some("md")
            && let Ok(content) = fs::read_to_string(&path)
        {
            let rel = path.strip_prefix(root).unwrap_or(&path);
            let folder = rel
                .parent()
                .and_then(|p| p.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("root")
                .to_string();
            let title = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("untitled")
                .to_string();
            let id = rel.to_string_lossy().replace('\\', "/");
            out.push(VaultNote::from_text(id, folder, title, content, Some(path)));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    #[test]
    fn builds_backlinks_and_searches_japanese_and_english_vault() {
        let vault = VaultState::sample_vault();
        let bl = vault.backlinks_for_active();
        assert!(bl.len() >= 2, "welcome note should have backlinks from other notes");

        let jp_hits = vault.search_full_text("日本語 IME");
        assert!(!jp_hits.is_empty());

        let tag_hits = vault.search_full_text("sqlite");
        assert!(!tag_hits.is_empty());
    }

    #[test]
    fn detects_external_file_modification_and_reloads() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "slintrust_md_conflict_{}_{nanos}.md",
            std::process::id()
        ));
        fs::write(&path, "# Original\n").unwrap();

        let mut note = VaultNote::from_text("n1", "root", "Original", "# Original\n", Some(path.clone()));
        assert!(!note.poll_external_change());

        // External write modifies file length
        fs::write(&path, "# Externally Updated\nNew line\n").unwrap();
        assert!(note.poll_external_change());
        assert!(note.external_conflict);

        note.reload_from_disk().unwrap();
        assert!(!note.external_conflict);
        assert!(note.content.contains("Externally Updated"));

        let _ = fs::remove_file(&path);
    }
}
