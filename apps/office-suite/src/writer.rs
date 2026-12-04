//! Writer (Word-like) structured rich-block document model.
//!
//! Overcomes Slint `TextEdit`'s single-font/single-color limitation by modeling documents as
//! ordered rich blocks (`Heading1..3`, `Paragraph`, `Callout`, `BulletItem`, `Table`, `PageBreak`)
//! with independent typography, alignment, color, and A4 page-break estimation.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BlockKind {
    Heading1,
    Heading2,
    Heading3,
    Paragraph,
    Callout,
    BulletItem,
    Table,
    PageBreak,
}

impl BlockKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Heading1 => "h1",
            Self::Heading2 => "h2",
            Self::Heading3 => "h3",
            Self::Paragraph => "paragraph",
            Self::Callout => "callout",
            Self::BulletItem => "bullet",
            Self::Table => "table",
            Self::PageBreak => "pagebreak",
        }
    }

    pub fn from_str_id(s: &str) -> Self {
        match s {
            "h1" => Self::Heading1,
            "h2" => Self::Heading2,
            "h3" => Self::Heading3,
            "callout" => Self::Callout,
            "bullet" => Self::BulletItem,
            "table" => Self::Table,
            "pagebreak" => Self::PageBreak,
            _ => Self::Paragraph,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

impl TextAlign {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WriterBlock {
    pub id: u64,
    pub kind: BlockKind,
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub font_size: f32,
    pub align: TextAlign,
    pub color_hex: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WriterDocument {
    pub title: String,
    pub blocks: Vec<WriterBlock>,
    next_id: u64,
}

impl WriterDocument {
    pub fn sample_bilingual() -> Self {
        let mut doc = Self {
            title: "SlintRust Desktop Architecture Proposal".into(),
            blocks: Vec::new(),
            next_id: 1,
        };
        doc.push(
            BlockKind::Heading1,
            "Slint + Rust 次世代デスクトップアプリ設計提案書",
            true,
            false,
            22.0,
            TextAlign::Left,
            "#0f172a",
        );
        doc.push(
            BlockKind::Paragraph,
            "本提案書は、Windows 11 および Linux Kubuntu 26 LTS 向けに単一ネイティブバイナリで高速起動・低メモリ動作する業務デスクトップアプリケーション群のアーキテクチャを定義します。",
            false,
            false,
            13.0,
            TextAlign::Left,
            "#334155",
        );
        doc.push(
            BlockKind::Callout,
            "設計ポイント: Slint の TextEdit は単一スタイル制約を持つため、Writer ではブロック単位の構造化リッチドキュメントモデルを採用し、見出し・太字・斜体・色・配置・表・改ページ・PDF 出力を統合しています。",
            false,
            true,
            12.0,
            TextAlign::Left,
            "#1e40af",
        );
        doc.push(
            BlockKind::Heading2,
            "1. パフォーマンス目標と実測ベースライン",
            true,
            false,
            16.0,
            TextAlign::Left,
            "#0f172a",
        );
        doc.push(
            BlockKind::BulletItem,
            "コールド起動時間: 30 ms 未満（Electron 比 10x 以上高速）",
            false,
            false,
            13.0,
            TextAlign::Left,
            "#334155",
        );
        doc.push(
            BlockKind::BulletItem,
            "アイドル時メモリ使用量 (VmRSS): 110〜150 MiB レンジを維持",
            false,
            false,
            13.0,
            TextAlign::Left,
            "#334155",
        );
        doc.push(
            BlockKind::Table,
            "指標 | 目標値 | 現状 (Phase 7 実測)\n起動時間 | < 50 ms | 25.6 - 29.4 ms\nバイナリサイズ | < 35 MiB | 26.9 - 28.9 MiB\n描画フレームレート | >= 50 FPS | 51.7 - 56.8 FPS",
            false,
            false,
            12.0,
            TextAlign::Left,
            "#1e293b",
        );
        doc.push(
            BlockKind::PageBreak,
            "--- Page Break (A4 Page 2) ---",
            false,
            false,
            11.0,
            TextAlign::Center,
            "#64748b",
        );
        doc.push(
            BlockKind::Heading2,
            "2. PDF / Markdown / JSON 相互運用",
            true,
            false,
            16.0,
            TextAlign::Left,
            "#0f172a",
        );
        doc.push(
            BlockKind::Paragraph,
            "上部の Export PDF ボタンから pdf-writer 0.15 による Pure-Rust A4 PDF ファイルを直接出力でき、Omni Viewer ですぐにラスタライズ検証できます。",
            false,
            false,
            13.0,
            TextAlign::Left,
            "#334155",
        );
        doc
    }

    #[allow(clippy::too_many_arguments)]
    pub fn push(
        &mut self,
        kind: BlockKind,
        text: impl Into<String>,
        bold: bool,
        italic: bool,
        font_size: f32,
        align: TextAlign,
        color_hex: impl Into<String>,
    ) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.blocks.push(WriterBlock {
            id,
            kind,
            text: text.into(),
            bold,
            italic,
            font_size,
            align,
            color_hex: color_hex.into(),
        });
        id
    }

    pub fn insert_after(&mut self, index: Option<usize>, kind: BlockKind) -> usize {
        let id = self.next_id;
        self.next_id += 1;
        let (default_text, bold, font_size) = match kind {
            BlockKind::Heading1 => ("", true, 22.0),
            BlockKind::Heading2 => ("", true, 16.0),
            BlockKind::Heading3 => ("", true, 14.0),
            BlockKind::Callout => ("", false, 12.0),
            BlockKind::BulletItem => ("", false, 13.0),
            BlockKind::Table => ("Col A | Col B | Col C\nVal 1 | Val 2 | Val 3", false, 12.0),
            BlockKind::PageBreak => ("--- Page Break ---", false, 11.0),
            BlockKind::Paragraph => ("", false, 13.0),
        };
        let block = WriterBlock {
            id,
            kind,
            text: default_text.into(),
            bold,
            italic: false,
            font_size,
            align: if kind == BlockKind::PageBreak {
                TextAlign::Center
            } else {
                TextAlign::Left
            },
            color_hex: "#1e293b".into(),
        };
        let pos = index
            .map(|i| (i + 1).min(self.blocks.len()))
            .unwrap_or(self.blocks.len());
        self.blocks.insert(pos, block);
        pos
    }

    pub fn delete_block(&mut self, index: usize) -> bool {
        if index < self.blocks.len() && self.blocks.len() > 1 {
            self.blocks.remove(index);
            true
        } else {
            false
        }
    }

    pub fn move_block(&mut self, index: usize, delta: isize) -> Option<usize> {
        let target = index as isize + delta;
        if index < self.blocks.len() && target >= 0 && (target as usize) < self.blocks.len() {
            let new_idx = target as usize;
            self.blocks.swap(index, new_idx);
            Some(new_idx)
        } else {
            None
        }
    }

    pub fn stats(&self) -> (usize, usize, usize) {
        let chars: usize = self
            .blocks
            .iter()
            .filter(|b| b.kind != BlockKind::PageBreak)
            .map(|b| b.text.chars().count())
            .sum();
        let words: usize = self
            .blocks
            .iter()
            .filter(|b| b.kind != BlockKind::PageBreak)
            .map(|b| b.text.split_whitespace().count())
            .sum();
        let explicit_breaks = self
            .blocks
            .iter()
            .filter(|b| b.kind == BlockKind::PageBreak)
            .count();
        let pages = (explicit_breaks + 1).max(1);
        (chars, words, pages)
    }

    pub fn set_block_kind(&mut self, index: usize, kind: BlockKind) -> bool {
        let Some(blk) = self.blocks.get_mut(index) else {
            return false;
        };
        if blk.kind == kind {
            return false;
        }
        blk.kind = kind;
        match kind {
            BlockKind::Heading1 => {
                blk.bold = true;
                blk.font_size = 22.0;
            }
            BlockKind::Heading2 => {
                blk.bold = true;
                blk.font_size = 16.0;
            }
            BlockKind::Heading3 => {
                blk.bold = true;
                blk.font_size = 14.0;
            }
            BlockKind::Callout => {
                blk.font_size = 12.0;
            }
            BlockKind::Table => {
                blk.font_size = 12.0;
                if blk.text.trim().is_empty() {
                    blk.text = "Col A | Col B\nVal 1 | Val 2".into();
                }
            }
            BlockKind::PageBreak => {
                blk.font_size = 11.0;
                blk.align = TextAlign::Center;
                blk.text = "--- Page Break ---".into();
            }
            BlockKind::Paragraph | BlockKind::BulletItem => {
                blk.font_size = 13.0;
            }
        }
        true
    }

    pub fn set_block_font_size(&mut self, index: usize, size: f32) -> bool {
        let Some(blk) = self.blocks.get_mut(index) else {
            return false;
        };
        let clamped = size.clamp(9.0, 32.0);
        if (blk.font_size - clamped).abs() < 1e-3 {
            return false;
        }
        blk.font_size = clamped;
        true
    }

    pub fn set_block_color(&mut self, index: usize, color_hex: &str) -> bool {
        let Some(blk) = self.blocks.get_mut(index) else {
            return false;
        };
        if blk.color_hex == color_hex {
            return false;
        }
        blk.color_hex = color_hex.to_string();
        true
    }

    pub fn update_table_cell(
        &mut self,
        block_index: usize,
        row: usize,
        col: usize,
        new_value: &str,
    ) -> bool {
        let Some(blk) = self.blocks.get_mut(block_index) else {
            return false;
        };
        if blk.kind != BlockKind::Table {
            return false;
        }
        let mut grid = parse_table_cells(&blk.text);
        if row >= grid.len() || col >= grid[row].len() {
            return false;
        }
        let cleaned = new_value.replace(['\r', '\n', '|'], " ");
        if grid[row][col] == cleaned {
            return false;
        }
        grid[row][col] = cleaned;
        blk.text = format_table_cells(&grid);
        true
    }

    pub fn add_table_row(&mut self, block_index: usize) -> bool {
        let Some(blk) = self.blocks.get_mut(block_index) else {
            return false;
        };
        if blk.kind != BlockKind::Table {
            return false;
        }
        let mut grid = parse_table_cells(&blk.text);
        let cols = grid.first().map(|r| r.len()).unwrap_or(2).max(1);
        grid.push(vec![String::new(); cols]);
        blk.text = format_table_cells(&grid);
        true
    }

    pub fn remove_table_row(&mut self, block_index: usize) -> bool {
        let Some(blk) = self.blocks.get_mut(block_index) else {
            return false;
        };
        if blk.kind != BlockKind::Table {
            return false;
        }
        let mut grid = parse_table_cells(&blk.text);
        if grid.len() <= 2 {
            return false;
        }
        grid.pop();
        blk.text = format_table_cells(&grid);
        true
    }

    pub fn add_table_col(&mut self, block_index: usize) -> bool {
        let Some(blk) = self.blocks.get_mut(block_index) else {
            return false;
        };
        if blk.kind != BlockKind::Table {
            return false;
        }
        let mut grid = parse_table_cells(&blk.text);
        let next_col = grid.first().map(|r| r.len() + 1).unwrap_or(1);
        for (idx, row) in grid.iter_mut().enumerate() {
            if idx == 0 {
                row.push(format!("Col {next_col}"));
            } else {
                row.push(String::new());
            }
        }
        blk.text = format_table_cells(&grid);
        true
    }

    pub fn remove_table_col(&mut self, block_index: usize) -> bool {
        let Some(blk) = self.blocks.get_mut(block_index) else {
            return false;
        };
        if blk.kind != BlockKind::Table {
            return false;
        }
        let mut grid = parse_table_cells(&blk.text);
        let cols = grid.first().map(|r| r.len()).unwrap_or(0);
        if cols <= 1 {
            return false;
        }
        for row in &mut grid {
            row.pop();
        }
        blk.text = format_table_cells(&grid);
        true
    }

    pub fn from_markdown(title: impl Into<String>, md: &str) -> Self {
        let mut doc = Self {
            title: title.into(),
            blocks: Vec::new(),
            next_id: 1,
        };
        let mut table_lines: Vec<String> = Vec::new();
        let flush_table = |doc: &mut Self, table_lines: &mut Vec<String>| {
            if !table_lines.is_empty() {
                let text = table_lines.join("\n");
                doc.push(
                    BlockKind::Table,
                    text,
                    false,
                    false,
                    12.0,
                    TextAlign::Left,
                    "#1e293b",
                );
                table_lines.clear();
            }
        };

        for raw in md.lines() {
            let trimmed = raw.trim();
            if trimmed.starts_with('|') && trimmed.ends_with('|') {
                let inner = trimmed.trim_matches('|');
                let is_sep = inner
                    .split('|')
                    .all(|seg| seg.trim().chars().all(|c| c == '-' || c == ':'));
                if !is_sep {
                    let cleaned = inner
                        .split('|')
                        .map(str::trim)
                        .collect::<Vec<_>>()
                        .join(" | ");
                    table_lines.push(cleaned);
                }
                continue;
            }
            flush_table(&mut doc, &mut table_lines);

            if trimmed.is_empty() {
                continue;
            }
            if trimmed == "---" || trimmed == "***" {
                doc.push(
                    BlockKind::PageBreak,
                    "--- Page Break ---",
                    false,
                    false,
                    11.0,
                    TextAlign::Center,
                    "#64748b",
                );
            } else if let Some(rest) = trimmed.strip_prefix("### ") {
                doc.push(
                    BlockKind::Heading3,
                    rest.trim(),
                    true,
                    false,
                    14.0,
                    TextAlign::Left,
                    "#0f172a",
                );
            } else if let Some(rest) = trimmed.strip_prefix("## ") {
                doc.push(
                    BlockKind::Heading2,
                    rest.trim(),
                    true,
                    false,
                    16.0,
                    TextAlign::Left,
                    "#0f172a",
                );
            } else if let Some(rest) = trimmed.strip_prefix("# ") {
                doc.push(
                    BlockKind::Heading1,
                    rest.trim(),
                    true,
                    false,
                    22.0,
                    TextAlign::Left,
                    "#0f172a",
                );
            } else if let Some(rest) = trimmed.strip_prefix("> ") {
                doc.push(
                    BlockKind::Callout,
                    rest.trim(),
                    false,
                    true,
                    12.0,
                    TextAlign::Left,
                    "#1e40af",
                );
            } else if let Some(rest) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
                doc.push(
                    BlockKind::BulletItem,
                    rest.trim(),
                    false,
                    false,
                    13.0,
                    TextAlign::Left,
                    "#334155",
                );
            } else {
                doc.push(
                    BlockKind::Paragraph,
                    trimmed,
                    false,
                    false,
                    13.0,
                    TextAlign::Left,
                    "#334155",
                );
            }
        }
        flush_table(&mut doc, &mut table_lines);
        if doc.blocks.is_empty() {
            doc.push(
                BlockKind::Paragraph,
                "",
                false,
                false,
                13.0,
                TextAlign::Left,
                "#334155",
            );
        }
        doc
    }

    pub fn to_markdown(&self) -> String {
        let mut out = String::new();
        for b in &self.blocks {
            match b.kind {
                BlockKind::Heading1 => out.push_str(&format!("# {}\n\n", b.text)),
                BlockKind::Heading2 => out.push_str(&format!("## {}\n\n", b.text)),
                BlockKind::Heading3 => out.push_str(&format!("### {}\n\n", b.text)),
                BlockKind::Callout => out.push_str(&format!("> {}\n\n", b.text)),
                BlockKind::BulletItem => out.push_str(&format!("- {}\n", b.text)),
                BlockKind::Table => {
                    let mut rows = b.text.lines().filter(|l| !l.trim().is_empty());
                    if let Some(header) = rows.next() {
                        let cols: Vec<&str> = header.split('|').map(str::trim).collect();
                        out.push_str(&format!("| {} |\n", cols.join(" | ")));
                        let sep = vec!["---"; cols.len().max(1)].join(" | ");
                        out.push_str(&format!("| {sep} |\n"));
                        for r in rows {
                            let cells: Vec<&str> = r.split('|').map(str::trim).collect();
                            out.push_str(&format!("| {} |\n", cells.join(" | ")));
                        }
                        out.push('\n');
                    }
                }
                BlockKind::PageBreak => out.push_str("\n---\n\n"),
                BlockKind::Paragraph => out.push_str(&format!("{}\n\n", b.text)),
            }
        }
        out
    }
}

/// Parse pipe-delimited table block text into a rectangular 2D cell grid.
pub fn parse_table_cells(text: &str) -> Vec<Vec<String>> {
    let mut rows: Vec<Vec<String>> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.split('|').map(|c| c.trim().to_string()).collect())
        .collect();
    if rows.is_empty() {
        rows.push(vec!["Col A".into(), "Col B".into()]);
        rows.push(vec!["".into(), "".into()]);
    }
    let cols = rows.iter().map(|r| r.len()).max().unwrap_or(2).max(1);
    for r in &mut rows {
        r.resize(cols, String::new());
    }
    rows
}

/// Serialize a 2D cell grid back into pipe-delimited table block text.
pub fn format_table_cells(grid: &[Vec<String>]) -> String {
    grid.iter()
        .map(|r| r.join(" | "))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writer_crud_and_stats_work() {
        let mut doc = WriterDocument::sample_bilingual();
        let initial = doc.blocks.len();
        let inserted = doc.insert_after(Some(0), BlockKind::Paragraph);
        assert_eq!(doc.blocks.len(), initial + 1);
        assert!(doc.move_block(inserted, 1).is_some());
        assert!(doc.delete_block(inserted));
        let (chars, _words, pages) = doc.stats();
        assert!(chars > 100);
        assert_eq!(pages, 2);
    }
}
