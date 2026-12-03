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
    Image,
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
            Self::Image => "image",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewBlock {
    pub kind: PreviewBlockKind,
    pub text: String,
    pub inline_markdown: String,
    pub wikilink_targets: Vec<String>,
    pub meta: String, // language badge for code blocks, bullet/index, image path, etc.
    pub cells: Vec<String>,
    pub depth: u8,
    pub source_line: usize,
    pub checked: bool,
    pub task_ordinal: i32, // >= 0 for interactive task checkboxes
    pub block_index: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineHeading {
    pub level: u8,
    pub text: String,
    pub target_block_index: usize,
    pub source_line: usize,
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
    pub frontmatter: Vec<(String, String)>,
    pub blocks: Vec<PreviewBlock>,
    pub outline: Vec<OutlineHeading>,
    pub wikilinks: Vec<String>,
    pub tags: Vec<String>,
    pub stats: DocumentStats,
}

/// Extract optional YAML frontmatter (`---\n...\n---`) from the top of a Markdown document.
#[allow(dead_code)]
pub fn extract_frontmatter(src: &str) -> (Vec<(String, String)>, &str) {
    let (pairs, body, _) = extract_frontmatter_with_lines(src);
    (pairs, body)
}

/// Extract optional YAML frontmatter along with the number of lines stripped from the top.
pub fn extract_frontmatter_with_lines(src: &str) -> (Vec<(String, String)>, &str, usize) {
    let rest = if let Some(r) = src.strip_prefix("---\r\n") {
        r
    } else if let Some(r) = src.strip_prefix("---\n") {
        r
    } else {
        return (Vec::new(), src, 0);
    };

    let mut offset = 0usize;
    let mut lines_consumed = 1usize; // opening ---
    let mut pairs = Vec::new();
    for line in rest.split_inclusive('\n') {
        let trimmed = line.trim();
        offset += line.len();
        lines_consumed += 1;
        if trimmed == "---" || trimmed == "..." {
            return (pairs, &rest[offset..], lines_consumed);
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let key = k.trim();
            let val = v.trim().trim_matches('"').trim_matches('\'');
            if !key.is_empty() {
                pairs.push((key.to_string(), val.to_string()));
            }
        }
    }
    // Unclosed frontmatter fence: treat as normal markdown
    (Vec::new(), src, 0)
}

/// Convert `[[Target|Alias]]` and `[[Target]]` syntax into Markdown links `[Alias](wikilink://Target)`
/// so `slint::StyledText::from_markdown` can render clickable wikilinks alongside inline styles.
pub fn convert_wikilinks_to_md_links(text: &str) -> String {
    if !text.contains("[[") {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len() + 16);
    let mut rest = text;
    while let Some(start) = rest.find("[[") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        if let Some(end) = after.find("]]") {
            let inner = &after[..end];
            let (target, label) = match inner.split_once('|') {
                Some((t, a)) => (t.trim(), a.trim()),
                None => (inner.trim(), inner.trim()),
            };
            if !target.is_empty() {
                let encoded = target.replace(' ', "%20");
                let shown = if label.is_empty() { target } else { label };
                out.push('[');
                out.push_str(shown);
                out.push_str("](wikilink://");
                out.push_str(&encoded);
                out.push(')');
            } else {
                out.push_str("[[");
                out.push_str(inner);
                out.push_str("]]");
            }
            rest = &after[end + 2..];
        } else {
            out.push_str("[[");
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// Parse Markdown into flat virtualized preview blocks + frontmatter + outline + wikilinks + tags + stats.
pub fn parse_markdown_document(src: &str) -> ParsedMarkdown {
    let (frontmatter, body, fm_lines) = extract_frontmatter_with_lines(src);
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_TASKLISTS);
    opts.insert(Options::ENABLE_STRIKETHROUGH);

    let mut line_starts = Vec::with_capacity(body.len() / 32 + 1);
    line_starts.push(0usize);
    for (i, b) in body.bytes().enumerate() {
        if b == b'\n' {
            line_starts.push(i + 1);
        }
    }
    let line_at_offset = |byte_offset: usize| -> usize {
        let clamped = byte_offset.min(body.len());
        fm_lines + line_starts.partition_point(|&s| s <= clamped).saturating_sub(1)
    };

    let parser = Parser::new_ext(body, opts).into_offset_iter();

    let mut blocks: Vec<PreviewBlock> = Vec::new();
    let mut outline: Vec<OutlineHeading> = Vec::new();

    let mut heading_level: Option<(u8, usize)> = None;
    let mut in_paragraph = false;
    let mut para_line = 0usize;
    let mut in_code_block = false;
    let mut code_line = 0usize;
    let mut code_lang = String::new();
    let mut in_blockquote = false;
    let mut quote_line = 0usize;
    let mut list_stack: Vec<Option<u64>> = Vec::new();
    let mut item_depth: usize = 0;
    let mut item_line = 0usize;
    let mut item_task_checked: Option<bool> = None;
    let mut in_table_head = false;
    let mut in_table_row = false;
    let mut table_line = 0usize;
    let mut current_row_cells: Vec<String> = Vec::new();
    let mut current_cell = String::new();
    let mut in_cell = false;
    let mut in_image: Option<(String, usize)> = None;
    let mut image_alt = String::new();
    let mut buf = String::new();
    let mut md_buf = String::new();
    let mut link_stack: Vec<String> = Vec::new();
    let mut task_counter: i32 = 0;

    let push_block = |blocks: &mut Vec<PreviewBlock>,
                      kind: PreviewBlockKind,
                      text: String,
                      inline_markdown: String,
                      meta: String,
                      cells: Vec<String>,
                      depth: u8,
                      source_line: usize,
                      checked: bool,
                      task_ordinal: i32| {
        let block_index = blocks.len();
        let wikilink_targets = extract_wikilinks(&text);
        let inline_markdown = if matches!(kind, PreviewBlockKind::CodeBlock | PreviewBlockKind::Image) {
            inline_markdown
        } else {
            convert_wikilinks_to_md_links(&inline_markdown)
        };
        blocks.push(PreviewBlock {
            kind,
            text,
            inline_markdown,
            wikilink_targets,
            meta,
            cells,
            depth,
            source_line,
            checked,
            task_ordinal,
            block_index,
        });
    };

    let flush_list_item = |blocks: &mut Vec<PreviewBlock>,
                           buf: &mut String,
                           md_buf: &mut String,
                           item_task_checked: &mut Option<bool>,
                           task_counter: &mut i32,
                           list_stack: &mut [Option<u64>],
                           item_depth: usize,
                           item_line: usize| {
        let text = buf.trim().to_string();
        let inline_md = md_buf.trim().to_string();
        buf.clear();
        md_buf.clear();
        if text.is_empty() {
            return;
        }
        let depth = item_depth.saturating_sub(1).min(6) as u8;
        if let Some(checked) = item_task_checked.take() {
            let ord = *task_counter;
            *task_counter += 1;
            push_block(
                blocks,
                PreviewBlockKind::TaskItem,
                text,
                inline_md,
                String::new(),
                Vec::new(),
                depth,
                item_line,
                checked,
                ord,
            );
        } else {
            let marker = match list_stack.last_mut() {
                Some(Some(num)) => {
                    let cur = *num;
                    *num += 1;
                    format!("{cur}.")
                }
                _ => match depth {
                    0 => "•".to_string(),
                    1 => "◦".to_string(),
                    _ => "▪".to_string(),
                },
            };
            push_block(
                blocks,
                PreviewBlockKind::ListItem,
                text,
                inline_md,
                marker,
                Vec::new(),
                depth,
                item_line,
                false,
                -1,
            );
        }
    };

    for (event, range) in parser {
        let cur_line = line_at_offset(range.start);
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                heading_level = Some((
                    match level {
                        HeadingLevel::H1 => 1,
                        HeadingLevel::H2 => 2,
                        _ => 3,
                    },
                    cur_line,
                ));
                buf.clear();
                md_buf.clear();
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some((lvl, h_line)) = heading_level.take() {
                    let text = buf.trim().to_string();
                    let inline_md = md_buf.trim().to_string();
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
                            source_line: h_line,
                        });
                        push_block(
                            &mut blocks,
                            kind,
                            text,
                            inline_md,
                            format!("H{lvl}"),
                            Vec::new(),
                            0,
                            h_line,
                            false,
                            -1,
                        );
                    }
                    buf.clear();
                    md_buf.clear();
                }
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                in_code_block = true;
                code_line = cur_line;
                code_lang = match kind {
                    CodeBlockKind::Fenced(lang) => lang.trim().to_string(),
                    CodeBlockKind::Indented => "text".to_string(),
                };
                buf.clear();
                md_buf.clear();
            }
            Event::End(TagEnd::CodeBlock) => {
                in_code_block = false;
                let code = buf.trim_end_matches('\n').to_string();
                let lang = if code_lang.is_empty() {
                    "code".to_string()
                } else {
                    code_lang.clone()
                };
                push_block(
                    &mut blocks,
                    PreviewBlockKind::CodeBlock,
                    code.clone(),
                    code,
                    lang,
                    Vec::new(),
                    0,
                    code_line,
                    false,
                    -1,
                );
                buf.clear();
                md_buf.clear();
                code_lang.clear();
            }
            Event::Start(Tag::BlockQuote(_)) => {
                in_blockquote = true;
                quote_line = cur_line;
                buf.clear();
                md_buf.clear();
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                in_blockquote = false;
                let text = buf.trim().to_string();
                let inline_md = md_buf.trim().to_string();
                if !text.is_empty() {
                    push_block(
                        &mut blocks,
                        PreviewBlockKind::Blockquote,
                        text,
                        inline_md,
                        "QUOTE".into(),
                        Vec::new(),
                        0,
                        quote_line,
                        false,
                        -1,
                    );
                }
                buf.clear();
                md_buf.clear();
            }
            Event::Start(Tag::List(start_num)) => {
                if item_depth > 0 {
                    flush_list_item(
                        &mut blocks,
                        &mut buf,
                        &mut md_buf,
                        &mut item_task_checked,
                        &mut task_counter,
                        &mut list_stack,
                        item_depth,
                        item_line,
                    );
                }
                list_stack.push(start_num);
            }
            Event::End(TagEnd::List(_)) => {
                list_stack.pop();
            }
            Event::Start(Tag::Item) => {
                item_depth += 1;
                item_line = cur_line;
                item_task_checked = None;
                buf.clear();
                md_buf.clear();
            }
            Event::TaskListMarker(checked) => {
                item_task_checked = Some(checked);
            }
            Event::End(TagEnd::Item) => {
                flush_list_item(
                    &mut blocks,
                    &mut buf,
                    &mut md_buf,
                    &mut item_task_checked,
                    &mut task_counter,
                    &mut list_stack,
                    item_depth,
                    item_line,
                );
                item_depth = item_depth.saturating_sub(1);
            }
            Event::Start(Tag::TableHead) => {
                in_table_head = true;
                table_line = cur_line;
                current_row_cells.clear();
            }
            Event::End(TagEnd::TableHead) => {
                in_table_head = false;
                if !current_row_cells.is_empty() {
                    let cells = std::mem::take(&mut current_row_cells);
                    let line = cells.join("  |  ");
                    push_block(
                        &mut blocks,
                        PreviewBlockKind::TableHeader,
                        line.clone(),
                        line,
                        "TABLE".into(),
                        cells,
                        0,
                        table_line,
                        false,
                        -1,
                    );
                }
            }
            Event::Start(Tag::TableRow) => {
                in_table_row = true;
                table_line = cur_line;
                current_row_cells.clear();
            }
            Event::End(TagEnd::TableRow) => {
                in_table_row = false;
                if !current_row_cells.is_empty() {
                    let cells = std::mem::take(&mut current_row_cells);
                    let line = cells.join("  |  ");
                    push_block(
                        &mut blocks,
                        PreviewBlockKind::TableRow,
                        line.clone(),
                        line,
                        "".into(),
                        cells,
                        0,
                        table_line,
                        false,
                        -1,
                    );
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
            Event::Start(Tag::Image { dest_url, .. }) => {
                in_image = Some((dest_url.to_string(), cur_line));
                image_alt.clear();
            }
            Event::End(TagEnd::Image) => {
                if let Some((dest_url, img_line)) = in_image.take() {
                    let alt = image_alt.trim().to_string();
                    push_block(
                        &mut blocks,
                        PreviewBlockKind::Image,
                        if alt.is_empty() { dest_url.clone() } else { alt },
                        String::new(),
                        dest_url,
                        Vec::new(),
                        0,
                        img_line,
                        false,
                        -1,
                    );
                    image_alt.clear();
                }
            }
            Event::Start(Tag::Paragraph) => {
                if !in_blockquote && item_depth == 0 {
                    in_paragraph = true;
                    para_line = cur_line;
                    buf.clear();
                    md_buf.clear();
                }
            }
            Event::End(TagEnd::Paragraph) => {
                if in_paragraph {
                    in_paragraph = false;
                    let text = buf.trim().to_string();
                    let inline_md = md_buf.trim().to_string();
                    if !text.is_empty() {
                        push_block(
                            &mut blocks,
                            PreviewBlockKind::Paragraph,
                            text,
                            inline_md,
                            "".into(),
                            Vec::new(),
                            0,
                            para_line,
                            false,
                            -1,
                        );
                    }
                    buf.clear();
                    md_buf.clear();
                } else if in_blockquote && !buf.is_empty() {
                    buf.push('\n');
                    md_buf.push('\n');
                }
            }
            Event::Start(Tag::Strong) => {
                if !in_cell && !in_code_block {
                    md_buf.push_str("**");
                }
            }
            Event::End(TagEnd::Strong) => {
                if !in_cell && !in_code_block {
                    md_buf.push_str("**");
                }
            }
            Event::Start(Tag::Emphasis) => {
                if !in_cell && !in_code_block {
                    md_buf.push('*');
                }
            }
            Event::End(TagEnd::Emphasis) => {
                if !in_cell && !in_code_block {
                    md_buf.push('*');
                }
            }
            Event::Start(Tag::Strikethrough) => {
                if !in_cell && !in_code_block {
                    md_buf.push_str("~~");
                }
            }
            Event::End(TagEnd::Strikethrough) => {
                if !in_cell && !in_code_block {
                    md_buf.push_str("~~");
                }
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                if !in_cell && !in_code_block {
                    md_buf.push('[');
                    link_stack.push(dest_url.to_string());
                }
            }
            Event::End(TagEnd::Link) => {
                if !in_cell && !in_code_block
                    && let Some(url) = link_stack.pop()
                {
                    md_buf.push_str("](");
                    md_buf.push_str(&url);
                    md_buf.push(')');
                }
            }
            Event::Rule => {
                push_block(
                    &mut blocks,
                    PreviewBlockKind::ThematicBreak,
                    "".into(),
                    "".into(),
                    "---".into(),
                    Vec::new(),
                    0,
                    cur_line,
                    false,
                    -1,
                );
            }
            Event::Text(t) => {
                if in_image.is_some() {
                    image_alt.push_str(&t);
                } else if in_cell && (in_table_head || in_table_row) {
                    current_cell.push_str(&t);
                } else {
                    buf.push_str(&t);
                    md_buf.push_str(&t);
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
                    md_buf.push('`');
                    md_buf.push_str(&c);
                    md_buf.push('`');
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if in_cell {
                    current_cell.push(' ');
                } else if in_code_block {
                    buf.push('\n');
                    md_buf.push('\n');
                } else {
                    buf.push(' ');
                    md_buf.push(' ');
                }
            }
            _ => {}
        }
    }

    let wikilinks = extract_wikilinks(body);
    let tags = extract_tags(body);
    let stats = compute_stats(src);

    ParsedMarkdown {
        frontmatter,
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

    #[test]
    fn extracts_yaml_frontmatter_and_preserves_inline_markdown_with_wikilinks() {
        let src = "\
---
title: テストノート
status: verified
tags: slint, rust
---

# 見出し

これは **太字** と *斜体* と ~~取消~~ と [[対象ノート|別名]] のテストです。
";
        let parsed = parse_markdown_document(src);
        assert_eq!(parsed.frontmatter.len(), 3);
        assert_eq!(parsed.frontmatter[0], ("title".into(), "テストノート".into()));
        assert_eq!(parsed.frontmatter[1], ("status".into(), "verified".into()));
        // Frontmatter should not leak into preview blocks
        assert_eq!(parsed.blocks[0].kind, PreviewBlockKind::Heading1);
        let para = &parsed.blocks[1];
        assert_eq!(para.kind, PreviewBlockKind::Paragraph);
        assert!(para.inline_markdown.contains("**太字**"));
        assert!(para.inline_markdown.contains("*斜体*"));
        assert!(para.inline_markdown.contains("~~取消~~"));
        assert!(para.inline_markdown.contains("[別名](wikilink://対象ノート)"));
        assert_eq!(para.wikilink_targets, vec!["対象ノート"]);
    }

    #[test]
    fn parses_source_lines_table_cells_nested_ordered_lists_and_images() {
        let src = "\
---
title: Wave3a
---

# Top Heading

1. First ordered
   - Nested bullet
2. Second ordered

| Col A | Col B |
| --- | --- |
| Val 1 | Val 2 |

![Diagram](assets/diagram.png)
";
        let parsed = parse_markdown_document(src);
        // Frontmatter occupies 3 lines (0, 1, 2), blank line 3, heading on line 4
        assert_eq!(parsed.outline[0].source_line, 4);
        let list_items: Vec<_> = parsed
            .blocks
            .iter()
            .filter(|b| b.kind == PreviewBlockKind::ListItem)
            .collect();
        assert_eq!(list_items.len(), 3);
        assert_eq!(list_items[0].meta, "1.");
        assert_eq!(list_items[0].depth, 0);
        assert_eq!(list_items[1].meta, "◦");
        assert_eq!(list_items[1].depth, 1);
        assert_eq!(list_items[2].meta, "2.");
        assert_eq!(list_items[2].depth, 0);

        let thead = parsed
            .blocks
            .iter()
            .find(|b| b.kind == PreviewBlockKind::TableHeader)
            .unwrap();
        assert_eq!(thead.cells, vec!["Col A", "Col B"]);
        let trow = parsed
            .blocks
            .iter()
            .find(|b| b.kind == PreviewBlockKind::TableRow)
            .unwrap();
        assert_eq!(trow.cells, vec!["Val 1", "Val 2"]);

        let img = parsed
            .blocks
            .iter()
            .find(|b| b.kind == PreviewBlockKind::Image)
            .unwrap();
        assert_eq!(img.text, "Diagram");
        assert_eq!(img.meta, "assets/diagram.png");
    }
}
