//! Pure-Rust PDF export for Writer (A4 portrait) and Slides (16:9 landscape) using `pdf-writer 0.15`.
//!
//! Embeds a system TrueType font as a PDF Type0 / CIDFontType2 (`Identity-H`) with a
//! `/ToUnicode` CMap and Flate-compressed `/FontFile2` stream so Japanese (CJK) and Latin
//! text render cleanly without `'?'` corruption. Falls back gracefully to standard Type1
//! `Helvetica` only when no system TrueType font is available.

use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::Path;
use std::sync::OnceLock;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use pdf_writer::types::{CidFontType, FontFlags, SystemInfo, UnicodeCmap};
use pdf_writer::{Content, Filter, Finish, Name, Pdf, Rect, Ref, Str};
use ttf_parser::{Face, GlyphId, Tag};

use crate::slides::{SlideDeck, SlideElementKind};
use crate::writer::{BlockKind, TextAlign, WriterDocument};

struct EmbeddedPdfFont {
    raw_ttf: Vec<u8>,
    compressed_ttf: Vec<u8>,
    units_per_em: u16,
    ascent: f32,
    descent: f32,
    bbox: [f32; 4],
    #[allow(dead_code)]
    has_japanese: bool,
}

static CACHED_PDF_FONT: OnceLock<Option<EmbeddedPdfFont>> = OnceLock::new();

fn embedded_pdf_font() -> Option<&'static EmbeddedPdfFont> {
    CACHED_PDF_FONT.get_or_init(load_best_truetype_font).as_ref()
}

/// Extract a single SFNT (TrueType) font from a `.ttc` collection or return a standalone `.ttf`.
pub(crate) fn extract_single_sfnt_from_ttc(data: &[u8], face_index: u32) -> Option<Vec<u8>> {
    if data.len() < 12 {
        return None;
    }
    let tag = &data[0..4];
    // Standalone TrueType SFNT
    if tag == [0x00, 0x01, 0x00, 0x00] || tag == b"true" {
        return Some(data.to_vec());
    }
    // TrueType Collection (ttcf)
    if tag != b"ttcf" {
        return None;
    }
    let num_fonts = u32::from_be_bytes(data.get(8..12)?.try_into().ok()?);
    if face_index >= num_fonts {
        return None;
    }
    let idx_off = 12 + (face_index as usize) * 4;
    let dir_off = u32::from_be_bytes(data.get(idx_off..idx_off + 4)?.try_into().ok()?) as usize;
    let sfnt_ver = data.get(dir_off..dir_off + 4)?;
    if sfnt_ver != [0x00, 0x01, 0x00, 0x00] && sfnt_ver != b"true" {
        return None;
    }
    let num_tables =
        u16::from_be_bytes(data.get(dir_off + 4..dir_off + 6)?.try_into().ok()?) as usize;
    if num_tables == 0 || num_tables > 256 {
        return None;
    }

    let mut records: Vec<([u8; 4], [u8; 4], usize, usize)> = Vec::with_capacity(num_tables);
    for i in 0..num_tables {
        let rec_off = dir_off + 12 + i * 16;
        let rec = data.get(rec_off..rec_off + 16)?;
        let t_tag: [u8; 4] = rec[0..4].try_into().ok()?;
        let checksum: [u8; 4] = rec[4..8].try_into().ok()?;
        let offset = u32::from_be_bytes(rec[8..12].try_into().ok()?) as usize;
        let length = u32::from_be_bytes(rec[12..16].try_into().ok()?) as usize;
        if offset.checked_add(length)? > data.len() {
            return None;
        }
        records.push((t_tag, checksum, offset, length));
    }

    let header_len = 12 + num_tables * 16;
    let total_data: usize = records
        .iter()
        .map(|(_, _, _, len)| (*len + 3) & !3)
        .sum();
    let mut out = Vec::with_capacity(header_len + total_data);

    let max_pow2 = (num_tables as u16).next_power_of_two() >> if num_tables.is_power_of_two() { 0 } else { 1 };
    let search_range = max_pow2 * 16;
    let entry_selector = max_pow2.trailing_zeros() as u16;
    let range_shift = (num_tables as u16) * 16 - search_range;

    out.extend_from_slice(sfnt_ver);
    out.extend_from_slice(&(num_tables as u16).to_be_bytes());
    out.extend_from_slice(&search_range.to_be_bytes());
    out.extend_from_slice(&entry_selector.to_be_bytes());
    out.extend_from_slice(&range_shift.to_be_bytes());

    let mut next_offset = header_len;
    for (t_tag, checksum, _old_off, length) in &records {
        out.extend_from_slice(t_tag);
        out.extend_from_slice(checksum);
        out.extend_from_slice(&(next_offset as u32).to_be_bytes());
        out.extend_from_slice(&(*length as u32).to_be_bytes());
        next_offset += (*length + 3) & !3;
    }

    for (_t_tag, _checksum, old_off, length) in &records {
        out.extend_from_slice(&data[*old_off..*old_off + *length]);
        let pad = (4 - (*length % 4)) % 4;
        out.resize(out.len() + pad, 0);
    }

    Some(out)
}

fn try_build_embedded_font(raw_bytes: &[u8], face_index: u32) -> Option<EmbeddedPdfFont> {
    let sfnt = extract_single_sfnt_from_ttc(raw_bytes, face_index)?;
    let face = Face::parse(&sfnt, 0).ok()?;
    // Require TrueType glyf outlines for CIDFontType2 / FontFile2 compatibility
    face.raw_face().table(Tag::from_bytes(b"glyf"))?;
    let upem = face.units_per_em().max(1);
    let scale = 1000.0 / (upem as f32);
    let bbox = face.global_bounding_box();
    let ascent = face.ascender() as f32 * scale;
    let descent = face.descender() as f32 * scale;
    let has_japanese = face.glyph_index('あ').is_some() && face.glyph_index('日').is_some();

    let mut enc = ZlibEncoder::new(Vec::new(), Compression::fast());
    enc.write_all(&sfnt).ok()?;
    let compressed_ttf = enc.finish().ok()?;

    Some(EmbeddedPdfFont {
        raw_ttf: sfnt,
        compressed_ttf,
        units_per_em: upem,
        ascent,
        descent,
        bbox: [
            bbox.x_min as f32 * scale,
            bbox.y_min as f32 * scale,
            bbox.x_max as f32 * scale,
            bbox.y_max as f32 * scale,
        ],
        has_japanese,
    })
}

fn load_best_truetype_font() -> Option<EmbeddedPdfFont> {
    // 1. Fast probe of well-known CJK & Latin TrueType font paths on Linux / Windows / macOS.
    let preferred_paths: &[&str] = &[
        // Linux Japanese TrueType fonts
        "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
        "/usr/share/fonts/truetype/ipafont-gothic/ipag.ttf",
        "/usr/share/fonts/truetype/ipafont-gothic/ipagp.ttf",
        "/usr/share/fonts/truetype/vlgothic/VL-Gothic-Regular.ttf",
        "/usr/share/fonts/truetype/takao-gothic/TakaoPGothic.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
        // Windows Japanese TrueType collections
        r"C:\Windows\Fonts\YuGothR.ttc",
        r"C:\Windows\Fonts\YuGothM.ttc",
        r"C:\Windows\Fonts\meiryo.ttc",
        r"C:\Windows\Fonts\msgothic.ttc",
        // macOS Japanese TrueType
        "/System/Library/Fonts/Hiragino Sans GB.ttc",
        // Latin fallback paths (e.g. minimal CI containers)
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\arial.ttf",
    ];

    let mut fallback_latin: Option<EmbeddedPdfFont> = None;

    for p in preferred_paths {
        let path = Path::new(p);
        if !path.is_file() {
            continue;
        }
        if let Ok(bytes) = std::fs::read(path)
            && let Some(font) = try_build_embedded_font(&bytes, 0)
        {
            if font.has_japanese {
                return Some(font);
            }
            if fallback_latin.is_none() {
                fallback_latin = Some(font);
            }
        }
    }

    // 2. Scan OS font directories via fontdb (no fontconfig dependency needed).
    let mut db = fontdb::Database::new();
    for dir in system_font_dirs() {
        if dir.is_dir() {
            db.load_fonts_dir(&dir);
        }
    }
    for face_info in db.faces() {
        let fontdb::Source::File(ref path) = face_info.source else {
            continue;
        };
        if let Ok(bytes) = std::fs::read(path)
            && let Some(font) = try_build_embedded_font(&bytes, face_info.index)
        {
            if font.has_japanese {
                return Some(font);
            }
            if fallback_latin.is_none() {
                fallback_latin = Some(font);
            }
        }
    }

    fallback_latin
}

fn system_font_dirs() -> Vec<std::path::PathBuf> {
    let mut dirs = Vec::new();
    #[cfg(target_os = "linux")]
    {
        dirs.push(std::path::PathBuf::from("/usr/share/fonts/truetype"));
        dirs.push(std::path::PathBuf::from("/usr/local/share/fonts"));
        if let Ok(home) = std::env::var("HOME") {
            dirs.push(std::path::PathBuf::from(home).join(".local/share/fonts"));
        }
    }
    #[cfg(target_os = "windows")]
    {
        dirs.push(std::path::PathBuf::from(r"C:\Windows\Fonts"));
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            dirs.push(std::path::PathBuf::from(local).join(r"Microsoft\Windows\Fonts"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        dirs.push(std::path::PathBuf::from("/System/Library/Fonts"));
        dirs.push(std::path::PathBuf::from("/Library/Fonts"));
    }
    dirs
}

/// Active font encoder for a single PDF export job.
struct PdfFontEncoder {
    font: Option<&'static EmbeddedPdfFont>,
    gid_to_char: BTreeMap<u16, char>,
    gid_to_width: BTreeMap<u16, f32>,
    char_to_gid: HashMap<char, (u16, f32)>,
}

impl PdfFontEncoder {
    fn new() -> Self {
        Self {
            font: embedded_pdf_font(),
            gid_to_char: BTreeMap::new(),
            gid_to_width: BTreeMap::new(),
            char_to_gid: HashMap::new(),
        }
    }

    fn is_embedded(&self) -> bool {
        self.font.is_some()
    }

    fn resolve_char(&mut self, ch: char) -> (u16, f32) {
        if let Some(&cached) = self.char_to_gid.get(&ch) {
            return cached;
        }
        let Some(ef) = self.font else {
            return (0, 520.0);
        };
        let Ok(face) = Face::parse(&ef.raw_ttf, 0) else {
            return (0, 520.0);
        };
        let gid = face
            .glyph_index(ch)
            .or_else(|| face.glyph_index(' '))
            .unwrap_or(GlyphId(0));
        let adv = face
            .glyph_hor_advance(gid)
            .map(|a| (a as f32) * 1000.0 / (ef.units_per_em as f32))
            .unwrap_or(500.0);
        let entry = (gid.0, adv);
        self.char_to_gid.insert(ch, entry);
        self.gid_to_char.entry(gid.0).or_insert(ch);
        self.gid_to_width.entry(gid.0).or_insert(adv);
        entry
    }

    fn measure_width(&mut self, text: &str, font_size: f32) -> f32 {
        if self.is_embedded() {
            let total_1000: f32 = text.chars().map(|c| self.resolve_char(c).1).sum();
            total_1000 * font_size / 1000.0
        } else {
            text.chars().count() as f32 * font_size * 0.55
        }
    }

    fn wrap_lines(&mut self, text: &str, font_size: f32, max_width_pt: f32) -> Vec<String> {
        let mut lines = Vec::new();
        let budget = max_width_pt.max(font_size * 2.0);
        for raw_line in text.lines() {
            if raw_line.is_empty() {
                lines.push(String::new());
                continue;
            }
            let mut cur = String::new();
            let mut cur_w = 0.0_f32;
            for ch in raw_line.chars() {
                let cw = if self.is_embedded() {
                    self.resolve_char(ch).1 * font_size / 1000.0
                } else {
                    font_size * 0.55
                };
                if cur_w + cw > budget && !cur.is_empty() {
                    lines.push(cur);
                    cur = String::new();
                    cur_w = 0.0;
                }
                cur.push(ch);
                cur_w += cw;
            }
            if !cur.is_empty() {
                lines.push(cur);
            }
        }
        if lines.is_empty() {
            lines.push(String::new());
        }
        lines
    }

    fn encode_show_bytes(&mut self, text: &str) -> Vec<u8> {
        if self.is_embedded() {
            let mut out = Vec::with_capacity(text.chars().count() * 2);
            for ch in text.chars() {
                let (gid, _) = self.resolve_char(ch);
                out.extend_from_slice(&gid.to_be_bytes());
            }
            out
        } else {
            text.chars()
                .map(|c| {
                    if c.is_ascii() && !c.is_control() {
                        c as u8
                    } else if c == '\n' {
                        b' '
                    } else {
                        b'?'
                    }
                })
                .collect()
        }
    }

    /// Write font objects into the PDF and return `(font_reg_ref, font_bold_ref)`.
    #[allow(clippy::too_many_arguments)]
    fn write_font_objects(
        &self,
        pdf: &mut Pdf,
        type0_id: Ref,
        cid_id: Ref,
        desc_id: Ref,
        stream_id: Ref,
        tounicode_id: Ref,
        fallback_bold_id: Ref,
    ) -> (Ref, Ref) {
        let Some(ef) = self.font else {
            pdf.type1_font(type0_id).base_font(Name(b"Helvetica"));
            pdf.type1_font(fallback_bold_id)
                .base_font(Name(b"Helvetica-Bold"));
            return (type0_id, fallback_bold_id);
        };

        let base_name = Name(b"SlintRustCJK");
        let sys_info = SystemInfo {
            registry: Str(b"Adobe"),
            ordering: Str(b"Identity"),
            supplement: 0,
        };

        pdf.type0_font(type0_id)
            .base_font(base_name)
            .encoding_predefined(Name(b"Identity-H"))
            .descendant_font(cid_id)
            .to_unicode(tounicode_id);

        {
            let mut cid = pdf.cid_font(cid_id);
            cid.subtype(CidFontType::Type2)
                .base_font(base_name)
                .system_info(sys_info)
                .font_descriptor(desc_id)
                .default_width(1000.0)
                .cid_to_gid_map_predefined(Name(b"Identity"));

            if !self.gid_to_width.is_empty() {
                let mut widths = cid.widths();
                let mut iter = self.gid_to_width.iter().peekable();
                while let Some((&start_gid, &first_w)) = iter.next() {
                    let mut run = vec![first_w];
                    let mut expected = start_gid.saturating_add(1);
                    while let Some(&(&next_gid, &next_w)) = iter.peek() {
                        if next_gid == expected {
                            run.push(next_w);
                            expected = expected.saturating_add(1);
                            iter.next();
                        } else {
                            break;
                        }
                    }
                    widths.consecutive(start_gid, run);
                }
            }
        }

        pdf.font_descriptor(desc_id)
            .name(base_name)
            .flags(FontFlags::SYMBOLIC)
            .bbox(Rect::new(ef.bbox[0], ef.bbox[1], ef.bbox[2], ef.bbox[3]))
            .italic_angle(0.0)
            .ascent(ef.ascent)
            .descent(ef.descent)
            .cap_height(ef.ascent * 0.75)
            .stem_v(80.0)
            .font_file2(stream_id);

        pdf.stream(stream_id, &ef.compressed_ttf)
            .filter(Filter::FlateDecode)
            .pair(Name(b"Length1"), ef.raw_ttf.len() as i32);

        let mut cmap = UnicodeCmap::<u16>::new(Name(b"SlintToUnicode"), sys_info);
        for (&gid, &ch) in &self.gid_to_char {
            cmap.pair(gid, ch);
        }
        pdf.stream(tounicode_id, &cmap.finish());

        (type0_id, type0_id)
    }
}

/// Export a [`WriterDocument`] to A4 Portrait PDF bytes with Japanese TrueType embedding.
pub fn export_writer_pdf_bytes(doc: &WriterDocument) -> Vec<u8> {
    let mut enc = PdfFontEncoder::new();
    let max_text_w = 499.0_f32; // 595 - 48*2

    // Pre-wrap and split blocks into pages by explicit PageBreak or vertical budget.
    let mut pages_blocks: Vec<Vec<(&crate::writer::WriterBlock, Vec<String>)>> = vec![Vec::new()];
    let mut y_est = 786.0_f32;
    for b in &doc.blocks {
        if b.kind == BlockKind::PageBreak {
            pages_blocks.push(Vec::new());
            y_est = 786.0;
            continue;
        }
        let size = b.font_size.clamp(9.0, 24.0);
        if b.kind == BlockKind::Table {
            let rows = crate::writer::parse_table_cells(&b.text);
            let h_est = (rows.len().max(1) as f32) * (size * 1.8) + 14.0;
            if y_est - h_est < 60.0 && !pages_blocks.last().unwrap().is_empty() {
                pages_blocks.push(Vec::new());
                y_est = 786.0;
            }
            pages_blocks.last_mut().unwrap().push((b, Vec::new()));
            y_est -= h_est;
            continue;
        }
        let display = if b.kind == BlockKind::BulletItem {
            format!("• {}", b.text)
        } else {
            b.text.clone()
        };
        let wrapped = enc.wrap_lines(&display, size, max_text_w);
        let line_count = wrapped.len().max(1) as f32;
        let h_est = size * 1.45 * line_count + 10.0;
        if y_est - h_est < 60.0 && !pages_blocks.last().unwrap().is_empty() {
            pages_blocks.push(Vec::new());
            y_est = 786.0;
        }
        pages_blocks.last_mut().unwrap().push((b, wrapped));
        y_est -= h_est;
    }

    let page_count = pages_blocks.len().max(1);
    let mut pdf = Pdf::new();
    let catalog_id = Ref::new(1);
    let pages_id = Ref::new(2);
    let type0_id = Ref::new(3);
    let cid_id = Ref::new(4);
    let desc_id = Ref::new(5);
    let font_stream_id = Ref::new(6);
    let tounicode_id = Ref::new(7);
    let fallback_bold_id = Ref::new(8);

    let page_ids: Vec<Ref> = (0..page_count)
        .map(|i| Ref::new(20 + (i as i32) * 2))
        .collect();
    let content_ids: Vec<Ref> = (0..page_count)
        .map(|i| Ref::new(21 + (i as i32) * 2))
        .collect();

    pdf.catalog(catalog_id).pages(pages_id);
    pdf.pages(pages_id)
        .kids(page_ids.iter().copied())
        .count(page_count as i32);

    let f_reg = Name(b"F1");
    let f_bold = Name(b"F2");

    // Build all page content streams first so `enc` collects every used glyph before writing font objects.
    let mut encoded_streams: Vec<Vec<u8>> = Vec::with_capacity(page_count);
    for (pi, blocks) in pages_blocks.iter().enumerate() {
        let mut content = Content::new();
        let mut y = 786.0_f32;

        // Title header on page 1
        if pi == 0 {
            let hdr_bytes = enc.encode_show_bytes(&doc.title);
            content.begin_text();
            content.set_fill_rgb(0.09, 0.14, 0.24);
            content.set_font(f_bold, 12.0);
            content.next_line(48.0, 812.0);
            content.show(Str(&hdr_bytes));
            content.end_text();
        }

        for (b, wrapped) in blocks {
            let font = if b.bold
                || matches!(
                    b.kind,
                    BlockKind::Heading1 | BlockKind::Heading2 | BlockKind::Heading3
                ) {
                f_bold
            } else {
                f_reg
            };
            let size = b.font_size.clamp(9.0, 24.0);
            if b.kind == BlockKind::Table {
                let grid = crate::writer::parse_table_cells(&b.text);
                let col_count = grid.iter().map(|r| r.len()).max().unwrap_or(1).max(1);
                let col_w = max_text_w / (col_count as f32);
                let row_h = size * 1.8;
                let (cr, cg, cb) = parse_hex_rgb(&b.color_hex).unwrap_or((0.12, 0.16, 0.24));
                for (ri, row_cells) in grid.iter().enumerate() {
                    let row_top = y - (ri as f32) * row_h;
                    let row_bot = row_top - row_h;
                    if ri == 0 {
                        content.save_state();
                        content.set_fill_rgb(0.92, 0.94, 0.98);
                        content.rect(48.0, row_bot, max_text_w, row_h);
                        content.fill_nonzero();
                        content.restore_state();
                    }
                    content.save_state();
                    content.set_stroke_rgb(0.75, 0.79, 0.85);
                    content.set_line_width(0.75);
                    for ci in 0..col_count {
                        let cx = 48.0 + (ci as f32) * col_w;
                        content.rect(cx, row_bot, col_w, row_h);
                    }
                    content.stroke();
                    content.restore_state();

                    for (ci, cell_text) in row_cells.iter().enumerate().take(col_count) {
                        let cx = 48.0 + (ci as f32) * col_w + 5.0;
                        let cell_lines = enc.wrap_lines(cell_text, size * 0.9, (col_w - 10.0).max(20.0));
                        let first_line = cell_lines.first().map(String::as_str).unwrap_or("");
                        let bytes = enc.encode_show_bytes(first_line);
                        content.begin_text();
                        content.set_fill_rgb(cr, cg, cb);
                        content.set_font(if ri == 0 { f_bold } else { f_reg }, size * 0.9);
                        content.next_line(cx, row_bot + (row_h - size * 0.9) * 0.5 + 1.5);
                        content.show(Str(&bytes));
                        content.end_text();
                    }
                }
                y -= (grid.len().max(1) as f32) * row_h + 14.0;
                continue;
            }
            let line_h = size * 1.45;
            let block_h = line_h * (wrapped.len().max(1) as f32);
            if b.kind == BlockKind::Callout {
                content.save_state();
                content.set_fill_rgb(0.93, 0.96, 1.0);
                content.rect(44.0, y - block_h + size - 6.0, 507.0, block_h + 12.0);
                content.fill_nonzero();
                content.restore_state();
            }
            let (cr, cg, cb) = parse_hex_rgb(&b.color_hex).unwrap_or((0.12, 0.16, 0.24));
            for (li, line) in wrapped.iter().enumerate() {
                let lw = enc.measure_width(line, size);
                let lx = match b.align {
                    TextAlign::Left => 48.0,
                    TextAlign::Center => 48.0 + ((max_text_w - lw) * 0.5).max(0.0),
                    TextAlign::Right => 48.0 + (max_text_w - lw).max(0.0),
                };
                let bytes = enc.encode_show_bytes(line);
                content.begin_text();
                content.set_fill_rgb(cr, cg, cb);
                content.set_font(font, size);
                content.next_line(lx, y - (li as f32) * line_h);
                content.show(Str(&bytes));
                content.end_text();
            }
            y -= block_h + 10.0;
        }

        let footer = format!(
            "SlintRust Office Suite (Writer) - Page {} / {page_count}",
            pi + 1
        );
        let footer_bytes = enc.encode_show_bytes(&footer);
        content.begin_text();
        content.set_fill_rgb(0.45, 0.50, 0.58);
        content.set_font(f_reg, 9.0);
        content.next_line(48.0, 32.0);
        content.show(Str(&footer_bytes));
        content.end_text();

        encoded_streams.push(content.finish().to_vec());
    }

    let (font_reg_ref, font_bold_ref) = enc.write_font_objects(
        &mut pdf,
        type0_id,
        cid_id,
        desc_id,
        font_stream_id,
        tounicode_id,
        fallback_bold_id,
    );

    for (pi, stream_bytes) in encoded_streams.iter().enumerate() {
        let mut page = pdf.page(page_ids[pi]);
        page.media_box(Rect::new(0.0, 0.0, 595.0, 842.0));
        page.parent(pages_id);
        page.contents(content_ids[pi]);
        let mut resources = page.resources();
        resources
            .fonts()
            .pair(f_reg, font_reg_ref)
            .pair(f_bold, font_bold_ref);
        resources.finish();
        page.finish();

        pdf.stream(content_ids[pi], stream_bytes);
    }

    pdf.finish()
}

/// Append a 4-segment cubic Bezier ellipse path inside `(x, y, w, h)`.
fn push_ellipse_path(content: &mut Content, x: f32, y: f32, w: f32, h: f32) {
    let rx = w * 0.5;
    let ry = h * 0.5;
    let cx = x + rx;
    let cy = y + ry;
    const K: f32 = 0.552_284_8;
    let kx = rx * K;
    let ky = ry * K;
    content.move_to(cx + rx, cy);
    content.cubic_to(cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry);
    content.cubic_to(cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy);
    content.cubic_to(cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry);
    content.cubic_to(cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy);
    content.close_path();
}

/// Append a rounded rectangle path inside `(x, y, w, h)` with corner radius `radius`.
fn push_rounded_rect_path(content: &mut Content, x: f32, y: f32, w: f32, h: f32, radius: f32) {
    let r = radius.clamp(0.0, (w * 0.5).min(h * 0.5));
    if r < 0.5 {
        content.rect(x, y, w, h);
        return;
    }
    const K: f32 = 0.552_284_8;
    let kr = r * K;
    content.move_to(x + r, y);
    content.line_to(x + w - r, y);
    content.cubic_to(x + w - r + kr, y, x + w, y + r - kr, x + w, y + r);
    content.line_to(x + w, y + h - r);
    content.cubic_to(
        x + w,
        y + h - r + kr,
        x + w - r + kr,
        y + h,
        x + w - r,
        y + h,
    );
    content.line_to(x + r, y + h);
    content.cubic_to(x + r - kr, y + h, x, y + h - r + kr, x, y + h - r);
    content.line_to(x, y + r);
    content.cubic_to(x, y + r - kr, x + r - kr, y, x + r, y);
    content.close_path();
}

/// Export a [`SlideDeck`] to 16:9 Landscape PDF bytes (`960 x 540` pt) with Japanese font & shapes.
pub fn export_slides_pdf_bytes(deck: &SlideDeck) -> Vec<u8> {
    let mut enc = PdfFontEncoder::new();
    let slide_count = deck.slides.len().max(1);

    let mut pdf = Pdf::new();
    let catalog_id = Ref::new(1);
    let pages_id = Ref::new(2);
    let type0_id = Ref::new(3);
    let cid_id = Ref::new(4);
    let desc_id = Ref::new(5);
    let font_stream_id = Ref::new(6);
    let tounicode_id = Ref::new(7);
    let fallback_bold_id = Ref::new(8);

    let page_ids: Vec<Ref> = (0..slide_count)
        .map(|i| Ref::new(20 + (i as i32) * 2))
        .collect();
    let content_ids: Vec<Ref> = (0..slide_count)
        .map(|i| Ref::new(21 + (i as i32) * 2))
        .collect();

    pdf.catalog(catalog_id).pages(pages_id);
    pdf.pages(pages_id)
        .kids(page_ids.iter().copied())
        .count(slide_count as i32);

    let f_reg = Name(b"F1");
    let f_bold = Name(b"F2");

    let mut encoded_streams: Vec<Vec<u8>> = Vec::with_capacity(slide_count);
    for slide in &deck.slides {
        let mut content = Content::new();
        let (br, bg, bb) = parse_hex_rgb(&slide.background_hex).unwrap_or((0.06, 0.09, 0.16));
        content.save_state();
        content.set_fill_rgb(br, bg, bb);
        content.rect(0.0, 0.0, 960.0, 540.0);
        content.fill_nonzero();
        content.restore_state();

        for el in &slide.elements {
            let pdf_y = 540.0 - (el.y + el.height);
            let fill_transparent = is_transparent_hex(&el.fill_hex);
            let border_transparent = is_transparent_hex(&el.border_hex);

            let corner_radius = match el.kind {
                SlideElementKind::AccentCard => 10.0,
                SlideElementKind::Rect => 4.0,
                _ => 0.0,
            };

            if !fill_transparent && let Some((fr, fg, fb)) = parse_hex_rgb(&el.fill_hex) {
                content.save_state();
                content.set_fill_rgb(fr, fg, fb);
                if el.kind == SlideElementKind::Circle {
                    push_ellipse_path(&mut content, el.x, pdf_y, el.width, el.height);
                } else {
                    push_rounded_rect_path(&mut content, el.x, pdf_y, el.width, el.height, corner_radius);
                }
                content.fill_nonzero();
                content.restore_state();
            }

            if !border_transparent && let Some((sr, sg, sb)) = parse_hex_rgb(&el.border_hex) {
                content.save_state();
                content.set_stroke_rgb(sr, sg, sb);
                content.set_line_width(1.5);
                if el.kind == SlideElementKind::Circle {
                    push_ellipse_path(&mut content, el.x, pdf_y, el.width, el.height);
                } else {
                    push_rounded_rect_path(&mut content, el.x, pdf_y, el.width, el.height, corner_radius);
                }
                content.stroke();
                content.restore_state();
            }

            let (tr, tg, tb) = parse_hex_rgb(&el.text_hex).unwrap_or((1.0, 1.0, 1.0));
            let font_sz = el.font_size.clamp(10.0, 48.0);
            let line_step = font_sz * 1.35;
            let inner_w = (el.width - 24.0).max(40.0);
            let wrapped = enc.wrap_lines(&el.text, font_sz, inner_w);
            let total_text_h = (wrapped.len().max(1) as f32) * line_step;
            let start_y = pdf_y + (el.height + total_text_h) * 0.5 - font_sz * 0.9;
            let align = if el.text_align.is_empty() {
                if el.kind == SlideElementKind::Circle {
                    "center"
                } else {
                    "left"
                }
            } else {
                el.text_align.as_str()
            };
            for (li, line) in wrapped.iter().enumerate() {
                let ly = start_y - (li as f32) * line_step;
                if ly < pdf_y + 4.0 {
                    break;
                }
                let lw = enc.measure_width(line, font_sz);
                let lx = match align {
                    "center" => el.x + ((el.width - lw) * 0.5).max(8.0),
                    "right" => el.x + (el.width - 12.0 - lw).max(8.0),
                    _ => el.x + 12.0,
                };
                let bytes = enc.encode_show_bytes(line);
                content.begin_text();
                content.set_fill_rgb(tr, tg, tb);
                content.set_font(f_bold, font_sz);
                content.next_line(lx, ly);
                content.show(Str(&bytes));
                content.end_text();
            }
        }

        encoded_streams.push(content.finish().to_vec());
    }

    let (font_reg_ref, font_bold_ref) = enc.write_font_objects(
        &mut pdf,
        type0_id,
        cid_id,
        desc_id,
        font_stream_id,
        tounicode_id,
        fallback_bold_id,
    );

    for (si, stream_bytes) in encoded_streams.iter().enumerate() {
        let mut page = pdf.page(page_ids[si]);
        page.media_box(Rect::new(0.0, 0.0, 960.0, 540.0));
        page.parent(pages_id);
        page.contents(content_ids[si]);
        let mut resources = page.resources();
        resources
            .fonts()
            .pair(f_reg, font_reg_ref)
            .pair(f_bold, font_bold_ref);
        resources.finish();
        page.finish();

        pdf.stream(content_ids[si], stream_bytes);
    }

    pdf.finish()
}

fn is_transparent_hex(hex: &str) -> bool {
    let t = hex.trim();
    t.is_empty() || (t.len() == 9 && t.ends_with("00"))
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
        // When a system TrueType font is available, verify CIDFontType2 + ToUnicode embedding.
        if embedded_pdf_font().is_some() {
            let as_lossy = String::from_utf8_lossy(&w_pdf);
            assert!(as_lossy.contains("/Subtype /Type0"));
            assert!(as_lossy.contains("/CIDFontType2"));
            assert!(as_lossy.contains("/Identity-H"));
            assert!(as_lossy.contains("/ToUnicode"));
            assert!(as_lossy.contains("/FontFile2"));
        }

        let s_pdf = export_slides_pdf_bytes(&SlideDeck::sample_deck());
        assert!(s_pdf.starts_with(b"%PDF-"));
        assert!(s_pdf.len() > 500);
    }
}
