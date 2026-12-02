//! Structured Markdown AST -> flat virtualized `PreviewBlock` parser (`pulldown-cmark 0.13`),
//! outline extractor, `[[wikilink]]` & `#tag` extractor, and interactive task checkbox toggle.
//!
//! Solves Wall 4: Slint's `@markdown(...)` is compile-time only and `StyledText` does not support
//! headings, tables, blockquotes, horizontal rules, code blocks, or interactive task checkboxes.

use std::collections::BTreeSet;

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewBlockKind {
    Heading1,
    Heading2,
    Heading3,
    Paragraph,
    CodeBlock,
    Blockquote,
    ListItem,
    TaskItem,
    TableHeader,
    TableRow,
    ThematicBreak,
}

impl PreviewBlockKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Heading1 => "h1",
            Self::Heading2 => "h2",
            Self::Heading3 => "h3",
            Self::Paragraph => "p",
            Self::CodeBlock => "code",
            Self::Blockquote => "quote",
            Self::ListItem => "list",
            Self::TaskItem => "task",
            Self::TableHeader => "thead",
            Self::TableRow => "trow",
            Self::ThematicBreak => "hr",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewBlock {
    pub kind: PreviewBlockKind,
    pub text: String,
    pub meta: String, // language badge for code blocks, bullet/index, etc.
    pub checked: bool,
    pub task_ordinal: i32, // >= 0 for interactive task checkboxes
    pub block_index: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineHeading {
    pub level: u8,
    pub text: String,
    pub target_block_index: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DocumentStats {
    pub lines: usize,
    pub words: usize,
    pub chars: usize,
    pub jp_chars: usize,
    pub reading_minutes: usize,
}

#[derive(Debug, Clone)]
pub struct ParsedMarkdown {
    pub blocks: Vec<PreviewBlock>,
    pub outline: Vec<OutlineHeading>,
    pub wikilinks: Vec<String>,
    pub tags: Vec<String>,
    pub stats: DocumentStats,
}

/// Parse Markdown into flat virtualized preview blocks + outline + wikilinks + tags + stats.
pub fn parse_markdown_document(src: &str) -> ParsedMarkdown {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_TASKLISTS);
    opts.insert(Options::ENABLE_STRIKETHROUGH);

    let parser = Parser::new_ext(src, opts);

    let mut blocks: Vec<PreviewBlock> = Vec::new();
    let mut outline: Vec<OutlineHeading> = Vec::new();

    let mut heading_level: Option<u8> = None;
    let mut in_paragraph = false;
    let mut in_code_block = false;
    let mut code_lang = String::new();
    let mut in_blockquote = false;
    let mut in_item = false;
    let mut item_task_checked: Option<bool> = None;
    let mut in_table_head = false;
    let mut in_table_row = false;
    let mut current_row_cells: Vec<String> = Vec::new();
    let mut current_cell = String::new();
    let mut in_cell = false;
    let mut buf = String::new();
    let mut task_counter: i32 = 0;

    let push_block = |blocks: &mut Vec<PreviewBlock>,
                      kind: PreviewBlockKind,
                      text: String,
                      meta: String,
                      checked: bool,
                      task_ordinal: i32| {
        let block_index = blocks.len();
        blocks.push(PreviewBlock {
            kind,
            text,
            meta,
            checked,
            task_ordinal,
            block_index,
        });
    };

    for event in parser {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                heading_level = Some(match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    _ => 3,
                });
                buf.clear();
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some(lvl) = heading_level.take() {
                    let text = buf.trim().to_string();
                    if !text.is_empty() {
                        let target_block_index = blocks.len();
                        let kind = match lvl {
                            1 => PreviewBlockKind::Heading1,
                            2 => PreviewBlockKind::Heading2,
                            _ => PreviewBlockKind::Heading3,
                        };
                        outline.push(OutlineHeading {
                            level: lvl,
                            text: text.clone(),
                            target_block_index,
                        });
                        push_block(&mut blocks, kind, text, format!("H{lvl}"), false, -1);
                    }
                    buf.clear();
                }
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                in_code_block = true;
                code_lang = match kind {
                    CodeBlockKind::Fenced(lang) => lang.trim().to_string(),
                    CodeBlockKind::Indented => "text".to_string(),
                };
                buf.clear();
            }
            Event::End(TagEnd::CodeBlock) => {
                in_code_block = false;
                let code = buf.trim_end_matches('\n').to_string();
                let lang = if code_lang.is_empty() {
                    "code".to_string()
                } else {
                    code_lang.clone()
                };
                push_block(&mut blocks, PreviewBlockKind::CodeBlock, code, lang, false, -1);
                buf.clear();
                code_lang.clear();
            }
            Event::Start(Tag::BlockQuote(_)) => {
                in_blockquote = true;
                buf.clear();
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                in_blockquote = false;
                let text = buf.trim().to_string();
                if !text.is_empty() {
                    push_block(&mut blocks, PreviewBlockKind::Blockquote, text, "QUOTE".into(), false, -1);
                }
                buf.clear();
            }
            Event::Start(Tag::Item) => {
                in_item = true;
                item_task_checked = None;
                buf.clear();
            }
            Event::TaskListMarker(checked) => {
                item_task_checked = Some(checked);
            }
            Event::End(TagEnd::Item) => {
                in_item = false;
                let text = buf.trim().to_string();
                if !text.is_empty() {
                    if let Some(checked) = item_task_checked.take() {
                        let ord = task_counter;
                        task_counter += 1;
                        push_block(&mut blocks, PreviewBlockKind::TaskItem, text, "".into(), checked, ord);
                    } else {
                        push_block(&mut blocks, PreviewBlockKind::ListItem, text, "•".into(), false, -1);
                    }
                }
                buf.clear();
            }
            Event::Start(Tag::TableHead) => {
                in_table_head = true;
                current_row_cells.clear();
            }
            Event::End(TagEnd::TableHead) => {
                in_table_head = false;
                if !current_row_cells.is_empty() {
                    let line = current_row_cells.join("  |  ");
                    push_block(&mut blocks, PreviewBlockKind::TableHeader, line, "TABLE".into(), false, -1);
                    current_row_cells.clear();
                }
            }
            Event::Start(Tag::TableRow) => {
                in_table_row = true;
                current_row_cells.clear();
            }
            Event::End(TagEnd::TableRow) => {
                in_table_row = false;
                if !current_row_cells.is_empty() {
                    let line = current_row_cells.join("  |  ");
                    push_block(&mut blocks, PreviewBlockKind::TableRow, line, "".into(), false, -1);
                    current_row_cells.clear();
                }
            }
            Event::Start(Tag::TableCell) => {
                in_cell = true;
                current_cell.clear();
            }
            Event::End(TagEnd::TableCell) => {
                in_cell = false;
                current_row_cells.push(current_cell.trim().to_string());
                current_cell.clear();
            }
            Event::Start(Tag::Paragraph) => {
                if !in_blockquote && !in_item {
                    in_paragraph = true;
                    buf.clear();
                }
            }
            Event::End(TagEnd::Paragraph) => {
                if in_paragraph {
                    in_paragraph = false;
                    let text = buf.trim().to_string();
                    if !text.is_empty() {
                        push_block(&mut blocks, PreviewBlockKind::Paragraph, text, "".into(), false, -1);
                    }
                    buf.clear();
                } else if in_blockquote && !buf.is_empty() {
                    buf.push('\n');
                }
            }
            Event::Rule => {
                push_block(&mut blocks, PreviewBlockKind::ThematicBreak, "".into(), "---".into(), false, -1);
            }
            Event::Text(t) => {
                if in_cell && (in_table_head || in_table_row) {
                    current_cell.push_str(&t);
                } else {
                    buf.push_str(&t);
                }
            }
            Event::Code(c) => {
                if in_cell && (in_table_head || in_table_row) {
                    current_cell.push('`');
                    current_cell.push_str(&c);
                    current_cell.push('`');
                } else {
                    buf.push('`');
                    buf.push_str(&c);
                    buf.push('`');
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if in_cell {
                    current_cell.push(' ');
                } else if in_code_block {
                    buf.push('\n');
                } else {
                    buf.push(' ');
                }
            }
            _ => {}
        }
    }

    let wikilinks = extract_wikilinks(src);
    let tags = extract_tags(src);
    let stats = compute_stats(src);

    ParsedMarkdown {
        blocks,
        outline,
        wikilinks,
        tags,
        stats,
    }
}

/// Toggle the `task_ordinal`-th GFM task checkbox (`- [ ]` <-> `- [x]`) directly in Markdown source.
/// Skips fenced code blocks (``` / ~~~) and empty task lines so ordinals match `parse_markdown_document`.
pub fn toggle_task_checkbox_in_source(src: &str, task_ordinal: usize) -> Option<String> {
    let mut current = 0usize;
    let mut lines: Vec<String> = src.lines().map(ToString::to_string).collect();
    let had_trailing_newline = src.ends_with('\n');
    let mut active_fence: Option<(char, usize)> = None;

    for line in &mut lines {
        let trimmed = line.trim_start();
        if let Some((fence_ch, fence_len)) = active_fence {
            let run_len = trimmed.chars().take_while(|&c| c == fence_ch).count();
            if run_len >= fence_len && trimmed[run_len..].trim().is_empty() {
                active_fence = None;
            }
            continue;
        }
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let fence_ch = trimmed.chars().next().unwrap_or('`');
            let run_len = trimmed.chars().take_while(|&c| c == fence_ch).count();
            if run_len >= 3 {
                active_fence = Some((fence_ch, run_len));
                continue;
            }
        }

        let indent_len = line.len() - trimmed.len();
        let bullet_ok = trimmed.starts_with("- [ ] ")
            || trimmed.starts_with("- [x] ")
            || trimmed.starts_with("- [X] ")
            || trimmed.starts_with("* [ ] ")
            || trimmed.starts_with("* [x] ")
            || trimmed.starts_with("* [X] ")
            || trimmed.starts_with("+ [ ] ")
            || trimmed.starts_with("+ [x] ")
            || trimmed.starts_with("+ [X] ");
        if bullet_ok && !trimmed[6..].trim().is_empty() {
            if current == task_ordinal {
                let bullet = &trimmed[0..1];
                let rest = &trimmed[6..];
                let toggled = if trimmed.as_bytes()[3] == b' ' {
                    format!("{}{bullet} [x] {rest}", &line[..indent_len])
                } else {
                    format!("{}{bullet} [ ] {rest}", &line[..indent_len])
                };
                *line = toggled;
                let mut joined = lines.join("\n");
                if had_trailing_newline {
                    joined.push('\n');
                }
                return Some(joined);
            }
            current += 1;
        }
    }
    None
}

/// Extract unique `[[Target Note]]` wikilinks from Markdown source (ignoring fenced code blocks).
pub fn extract_wikilinks(src: &str) -> Vec<String> {
    let mut found = BTreeSet::new();
    let mut in_fence = false;
    for line in src.lines() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let mut rest = line;
        while let Some(start) = rest.find("[[") {
            let after = &rest[start + 2..];
            if let Some(end) = after.find("]]") {
                let raw_target = after[..end].split('|').next().unwrap_or("").trim();
                if !raw_target.is_empty() {
                    found.insert(raw_target.to_string());
                }
                rest = &after[end + 2..];
            } else {
                break;
            }
        }
    }
    found.into_iter().collect()
}

/// Extract unique `#tag` markers (supports ASCII + Japanese tags; skips headings `# ` and fenced code).
pub fn extract_tags(src: &str) -> Vec<String> {
    let mut tags = BTreeSet::new();
    let mut in_fence = false;
    for line in src.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        for token in trimmed.split_whitespace() {
            if let Some(tag_body) = token.strip_prefix('#') {
                let clean: String = tag_body
                    .chars()
                    .take_while(|c| !matches!(c, '#' | ',' | '.' | '。' | '、' | ')' | ']' | ':'))
                    .collect();
                if !clean.is_empty() && !clean.chars().all(|c| c.is_ascii_digit()) {
                    tags.insert(clean);
                }
            }
        }
    }
    tags.into_iter().collect()
}

pub fn compute_stats(src: &str) -> DocumentStats {
    let lines = if src.is_empty() { 0 } else { src.lines().count() };
    let words = src.split_whitespace().count();
    let chars = src.chars().count();
    let jp_chars = src
        .chars()
        .filter(|&c| {
            ('\u{3040}'..='\u{30FF}').contains(&c)
                || ('\u{4E00}'..='\u{9FFF}').contains(&c)
                || ('\u{FF00}'..='\u{FFEF}').contains(&c)
        })
        .count();
    let reading_minutes = ((words + jp_chars / 2) / 220).max(1);
    DocumentStats {
        lines,
        words,
        chars,
        jp_chars,
        reading_minutes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_headings_tables_code_tasks_wikilinks_and_tags() {
        let md = "\
# Slint 1.19 設計メモ

参照: [[アーキテクチャ方針]] #slint #日本語タグ

> Blockquote note

- [ ] タスク未完了
- [x] タスク完了

```rust
fn main() {}
```

| 項目 | 値 |
| --- | --- |
| FPS | 60 |

---
";
        let parsed = parse_markdown_document(md);
        assert_eq!(parsed.outline.len(), 1);
        assert_eq!(parsed.outline[0].text, "Slint 1.19 設計メモ");
        assert!(parsed.blocks.iter().any(|b| b.kind == PreviewBlockKind::CodeBlock && b.meta == "rust"));
        assert!(parsed.blocks.iter().any(|b| b.kind == PreviewBlockKind::TableHeader));
        assert!(parsed.blocks.iter().any(|b| b.kind == PreviewBlockKind::TaskItem && !b.checked && b.task_ordinal == 0));
        assert!(parsed.blocks.iter().any(|b| b.kind == PreviewBlockKind::TaskItem && b.checked && b.task_ordinal == 1));
        assert_eq!(parsed.wikilinks, vec!["アーキテクチャ方針"]);
        assert!(parsed.tags.contains(&"slint".to_string()));
        assert!(parsed.tags.contains(&"日本語タグ".to_string()));
    }

    #[test]
    fn toggles_task_checkbox_in_markdown_source() {
        let src = "- [ ] First\n- [x] Second\n";
        let toggled0 = toggle_task_checkbox_in_source(src, 0).unwrap();
        assert!(toggled0.starts_with("- [x] First\n"));
        let toggled1 = toggle_task_checkbox_in_source(&toggled0, 1).unwrap();
        assert!(toggled1.contains("- [ ] Second"));
    }

    #[test]
    fn task_checkbox_toggle_ignores_fenced_code_and_supports_plus_bullet() {
        let src = "\
```markdown
- [ ] Fake inside backtick fence
```

~~~
- [ ] Fake inside tilde fence
~~~

- [ ] 
- [ ] Real dash task
+ [ ] Real plus task
";
        let parsed = parse_markdown_document(src);
        let tasks: Vec<_> = parsed
            .blocks
            .iter()
            .filter(|b| b.kind == PreviewBlockKind::TaskItem)
            .collect();
        assert_eq!(tasks.len(), 2);
        assert_eq!(tasks[0].task_ordinal, 0);
        assert_eq!(tasks[1].task_ordinal, 1);

        let after0 = toggle_task_checkbox_in_source(src, 0).unwrap();
        assert!(after0.contains("- [ ] Fake inside backtick fence"));
        assert!(after0.contains("- [ ] Fake inside tilde fence"));
        assert!(after0.contains("- [x] Real dash task"));
        assert!(after0.contains("+ [ ] Real plus task"));

        let after1 = toggle_task_checkbox_in_source(&after0, 1).unwrap();
        assert!(after1.contains("+ [x] Real plus task"));
    }
}
