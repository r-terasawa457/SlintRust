//! Pure-Rust PDF export for Writer (A4 portrait) and Slides (16:9 landscape) using `pdf-writer 0.15`.

use pdf_writer::{Content, Finish, Name, Pdf, Rect, Ref, Str};

use crate::slides::SlideDeck;
use crate::writer::{BlockKind, WriterDocument};

fn sanitize_ascii_pdf(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii() && !c.is_control() {
                c
            } else if c == '\n' {
                ' '
            } else {
                '?'
            }
        })
        .collect()
}

fn wrap_ascii_lines(s: &str, max_chars: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for raw_line in s.lines() {
        let clean = sanitize_ascii_pdf(raw_line);
        if clean.is_empty() {
            lines.push(String::new());
            continue;
        }
        let chars: Vec<char> = clean.chars().collect();
        let mut idx = 0;
        while idx < chars.len() {
            let end = (idx + max_chars).min(chars.len());
            lines.push(chars[idx..end].iter().collect());
            idx = end;
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

/// Export a [`WriterDocument`] to A4 Portrait PDF bytes.
pub fn export_writer_pdf_bytes(doc: &WriterDocument) -> Vec<u8> {
    // Split blocks into pages by explicit PageBreak or vertical budget matching actual rendered lines.
    let mut pages_blocks: Vec<Vec<&crate::writer::WriterBlock>> = vec![Vec::new()];
    let mut y_est = 786.0_f32;
    for b in &doc.blocks {
        if b.kind == BlockKind::PageBreak {
            pages_blocks.push(Vec::new());
            y_est = 786.0;
            continue;
        }
        let size = b.font_size.clamp(9.0, 24.0);
        let line_count = wrap_ascii_lines(&b.text, 82).len().max(1) as f32;
        let h_est = size * 1.4 * line_count + 10.0;
        if y_est - h_est < 60.0 && !pages_blocks.last().unwrap().is_empty() {
            pages_blocks.push(Vec::new());
            y_est = 786.0;
        }
        pages_blocks.last_mut().unwrap().push(b);
        y_est -= h_est;
    }

    let mut pdf = Pdf::new();
    let catalog_id = Ref::new(1);
    let pages_id = Ref::new(2);
    let font_reg_id = Ref::new(3);
    let font_bold_id = Ref::new(4);

    let page_count = pages_blocks.len().max(1);
    let page_ids: Vec<Ref> = (0..page_count).map(|i| Ref::new(10 + (i as i32) * 2)).collect();
    let content_ids: Vec<Ref> = (0..page_count).map(|i| Ref::new(11 + (i as i32) * 2)).collect();

    pdf.catalog(catalog_id).pages(pages_id);
    pdf.pages(pages_id)
        .kids(page_ids.iter().copied())
        .count(page_count as i32);
    pdf.type1_font(font_reg_id).base_font(Name(b"Helvetica"));
    pdf.type1_font(font_bold_id)
        .base_font(Name(b"Helvetica-Bold"));

    let f_reg = Name(b"F1");
    let f_bold = Name(b"F2");

    for (pi, blocks) in pages_blocks.iter().enumerate() {
        let mut page = pdf.page(page_ids[pi]);
        page.media_box(Rect::new(0.0, 0.0, 595.0, 842.0));
        page.parent(pages_id);
        page.contents(content_ids[pi]);
        let mut resources = page.resources();
        resources
            .fonts()
            .pair(f_reg, font_reg_id)
            .pair(f_bold, font_bold_id);
        resources.finish();
        page.finish();

        let mut content = Content::new();
        let mut y = 786.0_f32;

        // Title header on page 1
        if pi == 0 {
            content.begin_text();
            content.set_fill_rgb(0.09, 0.14, 0.24);
            content.set_font(f_bold, 12.0);
            content.next_line(48.0, 812.0);
            let hdr = sanitize_ascii_pdf(&doc.title);
            content.show(Str(hdr.as_bytes()));
            content.end_text();
        }

        for b in blocks {
            let font = if b.bold || matches!(b.kind, BlockKind::Heading1 | BlockKind::Heading2 | BlockKind::Heading3) {
                f_bold
            } else {
                f_reg
            };
            let size = b.font_size.clamp(9.0, 24.0);
            let wrapped = wrap_ascii_lines(&b.text, 82);
            let line_h = size * 1.4;
            let block_h = line_h * (wrapped.len().max(1) as f32);
            if b.kind == BlockKind::Callout {
                content.save_state();
                content.set_fill_rgb(0.93, 0.96, 1.0);
                content.rect(44.0, y - block_h + size - 6.0, 507.0, block_h + 12.0);
                content.fill_nonzero();
                content.restore_state();
            }
            for (li, line) in wrapped.iter().enumerate() {
                content.begin_text();
                content.set_fill_rgb(0.12, 0.16, 0.24);
                content.set_font(font, size);
                content.next_line(48.0, y - (li as f32) * line_h);
                content.show(Str(line.as_bytes()));
                content.end_text();
            }
            y -= block_h + 10.0;
        }

        // Page footer
        content.begin_text();
        content.set_fill_rgb(0.45, 0.50, 0.58);
        content.set_font(f_reg, 9.0);
        content.next_line(48.0, 32.0);
        let footer = format!("SlintRust Office Suite (Writer) - Page {} / {page_count}", pi + 1);
        content.show(Str(footer.as_bytes()));
        content.end_text();

        pdf.stream(content_ids[pi], &content.finish());
    }

    pdf.finish()
}

/// Export a [`SlideDeck`] to 16:9 Landscape PDF bytes (`960 x 540` pt).
pub fn export_slides_pdf_bytes(deck: &SlideDeck) -> Vec<u8> {
    let mut pdf = Pdf::new();
    let catalog_id = Ref::new(1);
    let pages_id = Ref::new(2);
    let font_reg_id = Ref::new(3);
    let font_bold_id = Ref::new(4);

    let slide_count = deck.slides.len().max(1);
    let page_ids: Vec<Ref> = (0..slide_count).map(|i| Ref::new(10 + (i as i32) * 2)).collect();
    let content_ids: Vec<Ref> = (0..slide_count).map(|i| Ref::new(11 + (i as i32) * 2)).collect();

    pdf.catalog(catalog_id).pages(pages_id);
    pdf.pages(pages_id)
        .kids(page_ids.iter().copied())
        .count(slide_count as i32);
    pdf.type1_font(font_reg_id).base_font(Name(b"Helvetica"));
    pdf.type1_font(font_bold_id)
        .base_font(Name(b"Helvetica-Bold"));

    let f_reg = Name(b"F1");
    let f_bold = Name(b"F2");

    for (si, slide) in deck.slides.iter().enumerate() {
        let mut page = pdf.page(page_ids[si]);
        page.media_box(Rect::new(0.0, 0.0, 960.0, 540.0));
        page.parent(pages_id);
        page.contents(content_ids[si]);
        let mut resources = page.resources();
        resources
            .fonts()
            .pair(f_reg, font_reg_id)
            .pair(f_bold, font_bold_id);
        resources.finish();
        page.finish();

        let mut content = Content::new();
        let (br, bg, bb) = parse_hex_rgb(&slide.background_hex).unwrap_or((0.06, 0.09, 0.16));
        content.save_state();
        content.set_fill_rgb(br, bg, bb);
        content.rect(0.0, 0.0, 960.0, 540.0);
        content.fill_nonzero();
        content.restore_state();

        for el in &slide.elements {
            let pdf_y = 540.0 - (el.y + el.height);
            let is_transparent = el.fill_hex.trim().len() == 9 && el.fill_hex.trim().ends_with("00");
            if let Some((fr, fg, fb)) = parse_hex_rgb(&el.fill_hex)
                && !is_transparent
            {
                content.save_state();
                content.set_fill_rgb(fr, fg, fb);
                content.rect(el.x, pdf_y, el.width, el.height);
                content.fill_nonzero();
                content.restore_state();
            }

            let (tr, tg, tb) = parse_hex_rgb(&el.text_hex).unwrap_or((1.0, 1.0, 1.0));
            let font_sz = el.font_size.clamp(10.0, 32.0);
            let line_step = font_sz * 1.35;
            for (li, raw_line) in el.text.lines().enumerate() {
                let ly = pdf_y + el.height - font_sz - 10.0 - (li as f32) * line_step;
                if ly < pdf_y + 4.0 {
                    break;
                }
                content.begin_text();
                content.set_fill_rgb(tr, tg, tb);
                content.set_font(f_bold, font_sz);
                content.next_line(el.x + 12.0, ly);
                let clean = sanitize_ascii_pdf(raw_line);
                content.show(Str(clean.as_bytes()));
                content.end_text();
            }
        }

        pdf.stream(content_ids[si], &content.finish());
    }

    pdf.finish()
}

fn parse_hex_rgb(hex: &str) -> Option<(f32, f32, f32)> {
    let h = hex.trim().strip_prefix('#')?;
    if h.len() < 6 {
        return None;
    }
    let r = u8::from_str_radix(&h[0..2], 16).ok()? as f32 / 255.0;
    let g = u8::from_str_radix(&h[2..4], 16).ok()? as f32 / 255.0;
    let b = u8::from_str_radix(&h[4..6], 16).ok()? as f32 / 255.0;
    Some((r, g, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writer_and_slides_export_valid_pdf_headers() {
        let w_pdf = export_writer_pdf_bytes(&WriterDocument::sample_bilingual());
        assert!(w_pdf.starts_with(b"%PDF-"));
        assert!(w_pdf.len() > 500);

        let s_pdf = export_slides_pdf_bytes(&SlideDeck::sample_deck());
        assert!(s_pdf.starts_with(b"%PDF-"));
        assert!(s_pdf.len() > 500);
    }
}
