//! Pure-Rust PDF rasterization backend powered by `hayro 0.9`.
//!
//! Caches parsed `Arc<Pdf>` documents to avoid reparsing on every page turn or zoom step,
//! and configures a system CJK font fallback resolver for non-embedded Japanese PDFs.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use hayro::hayro_interpret::font::{FontData, FontQuery, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image as HayroImage, ImageDrawProps,
    InterpreterCache, InterpreterSettings, SoftMask, interpret_page,
};
use hayro::hayro_syntax::Pdf;
use hayro::hayro_syntax::object::{Array, Dict, MaybeRef, Name, Object, ObjectIdentifier, String as PdfStr};
use hayro::kurbo::{Affine, BezPath, Rect};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};

static CACHED_CJK_FALLBACK_FONT: OnceLock<Option<(FontData, u32)>> = OnceLock::new();

fn load_system_cjk_fallback_font() -> Option<(FontData, u32)> {
    let preferred: &[&str] = &[
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
        "/usr/share/fonts/truetype/ipafont-gothic/ipag.ttf",
        r"C:\Windows\Fonts\YuGothR.ttc",
        r"C:\Windows\Fonts\meiryo.ttc",
        r"C:\Windows\Fonts\msgothic.ttc",
        "/System/Library/Fonts/Hiragino Sans GB.ttc",
    ];
    for p in preferred {
        let path = Path::new(p);
        if path.is_file()
            && let Ok(bytes) = std::fs::read(path)
        {
            return Some((Arc::new(bytes), 0));
        }
    }

    let mut db = fontdb::Database::new();
    for dir in system_font_dirs() {
        if dir.is_dir() {
            db.load_fonts_dir(&dir);
        }
    }
    for face in db.faces() {
        let fontdb::Source::File(ref path) = face.source else {
            continue;
        };
        let lower = path.to_string_lossy().to_ascii_lowercase();
        let family_hit = face.families.iter().any(|(fam, _)| {
            let f = fam.to_ascii_lowercase();
            f.contains("cjk")
                || f.contains("noto sans jp")
                || f.contains("ipagothic")
                || f.contains("yu gothic")
                || f.contains("meiryo")
                || f.contains("hiragino")
        });
        if (family_hit
            || lower.contains("cjk")
            || lower.contains("jp")
            || lower.contains("gothic")
            || lower.contains("meiryo")
            || lower.contains("droid"))
            && let Ok(bytes) = std::fs::read(path)
        {
            return Some((Arc::new(bytes), face.index));
        }
    }
    None
}

fn system_font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    #[cfg(target_os = "linux")]
    {
        dirs.push(PathBuf::from("/usr/share/fonts"));
        dirs.push(PathBuf::from("/usr/local/share/fonts"));
    }
    #[cfg(target_os = "windows")]
    {
        dirs.push(PathBuf::from(r"C:\Windows\Fonts"));
    }
    #[cfg(target_os = "macos")]
    {
        dirs.push(PathBuf::from("/System/Library/Fonts"));
        dirs.push(PathBuf::from("/Library/Fonts"));
    }
    dirs
}

fn build_interpreter_settings() -> InterpreterSettings {
    let mut settings = InterpreterSettings::default();
    let default_resolver = settings.font_resolver.clone();
    let cjk_fallback = CACHED_CJK_FALLBACK_FONT
        .get_or_init(load_system_cjk_fallback_font)
        .clone();
    settings.font_resolver = Arc::new(move |query: &FontQuery| match query {
        FontQuery::Standard(_) => (default_resolver)(query),
        FontQuery::Fallback(_) => cjk_fallback
            .clone()
            .or_else(|| (default_resolver)(query)),
    });
    settings
}

/// Decoded RGBA8 pixel buffer produced by PDF / image / video backends.
#[derive(Debug, Clone)]
pub struct RgbaFrame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    pub decode_ms: f64,
}

impl RgbaFrame {
    pub fn byte_len(&self) -> usize {
        self.pixels.len()
    }

    /// Rotate clockwise by `degrees` (`0`, `90`, `180`, `270`).
    pub fn rotated_cw(&self, degrees: u16) -> Self {
        let deg = degrees % 360;
        if deg == 0 || self.width == 0 || self.height == 0 {
            return self.clone();
        }
        let w = self.width as usize;
        let h = self.height as usize;
        match deg {
            90 => {
                let mut out = vec![0u8; self.pixels.len()];
                for y in 0..h {
                    for x in 0..w {
                        let src = (y * w + x) * 4;
                        let dst_x = h - 1 - y;
                        let dst_y = x;
                        let dst = (dst_y * h + dst_x) * 4;
                        out[dst..dst + 4].copy_from_slice(&self.pixels[src..src + 4]);
                    }
                }
                Self {
                    width: self.height,
                    height: self.width,
                    pixels: out,
                    decode_ms: self.decode_ms,
                }
            }
            180 => {
                let mut out = vec![0u8; self.pixels.len()];
                for y in 0..h {
                    for x in 0..w {
                        let src = (y * w + x) * 4;
                        let dst = ((h - 1 - y) * w + (w - 1 - x)) * 4;
                        out[dst..dst + 4].copy_from_slice(&self.pixels[src..src + 4]);
                    }
                }
                Self {
                    width: self.width,
                    height: self.height,
                    pixels: out,
                    decode_ms: self.decode_ms,
                }
            }
            270 => {
                let mut out = vec![0u8; self.pixels.len()];
                for y in 0..h {
                    for x in 0..w {
                        let src = (y * w + x) * 4;
                        let dst_x = y;
                        let dst_y = w - 1 - x;
                        let dst = (dst_y * h + dst_x) * 4;
                        out[dst..dst + 4].copy_from_slice(&self.pixels[src..src + 4]);
                    }
                }
                Self {
                    width: self.height,
                    height: self.width,
                    pixels: out,
                    decode_ms: self.decode_ms,
                }
            }
            _ => self.clone(),
        }
    }
}

/// Parse a PDF byte buffer once into a reusable `Arc<Pdf>`.
pub fn parse_pdf_document(pdf_bytes: Arc<Vec<u8>>) -> Result<Arc<Pdf>, String> {
    Pdf::new(pdf_bytes)
        .map(Arc::new)
        .map_err(|e| format!("PDF parse error: {e:?}"))
}

/// Inspect a PDF byte buffer and return its page count.
#[allow(dead_code)]
pub fn pdf_page_count(pdf_bytes: Arc<Vec<u8>>) -> Result<usize, String> {
    let pdf = parse_pdf_document(pdf_bytes)?;
    Ok(pdf.pages().len())
}

/// Rasterize a single 0-indexed page from an already-parsed `Pdf` (avoids re-parsing per page).
pub fn rasterize_pdf_page_from_parsed(
    pdf: &Pdf,
    page_index: usize,
    scale: f32,
) -> Result<RgbaFrame, String> {
    let t0 = Instant::now();
    let pages = pdf.pages();
    let page = pages
        .get(page_index)
        .ok_or_else(|| format!("Page index {page_index} out of range (total {})", pages.len()))?;

    let cache = RenderCache::new();
    let interpreter_settings = build_interpreter_settings();
    let render_settings = RenderSettings::default();
    let clamped_scale = scale.clamp(0.25, 4.0);
    let pixmap_settings = PixmapSettings {
        x_scale: clamped_scale,
        y_scale: clamped_scale,
        bg_color: WHITE,
    };

    let pixmap = render(
        page,
        &cache,
        &interpreter_settings,
        &render_settings,
        &pixmap_settings,
    );

    let width = pixmap.width() as u32;
    let height = pixmap.height() as u32;
    let pixels = pixmap.data_as_u8_slice().to_vec();
    let decode_ms = t0.elapsed().as_secs_f64() * 1000.0;

    Ok(RgbaFrame {
        width,
        height,
        pixels,
        decode_ms,
    })
}

/// Rasterize a single 0-indexed PDF page at `scale` into an opaque white-backed RGBA8 buffer.
#[allow(dead_code)]
pub fn rasterize_pdf_page(
    pdf_bytes: Arc<Vec<u8>>,
    page_index: usize,
    scale: f32,
) -> Result<RgbaFrame, String> {
    let pdf = parse_pdf_document(pdf_bytes)?;
    rasterize_pdf_page_from_parsed(&pdf, page_index, scale)
}

/// Downscale an RGBA frame preserving aspect ratio into a thumbnail of at most `(max_w, max_h)`.
pub fn make_thumbnail_frame(frame: &RgbaFrame, max_w: u32, max_h: u32) -> RgbaFrame {
    if frame.width == 0 || frame.height == 0 {
        return frame.clone();
    }
    let scale = (max_w as f32 / frame.width as f32)
        .min(max_h as f32 / frame.height as f32)
        .min(1.0);
    let tw = ((frame.width as f32 * scale).round() as u32).max(1);
    let th = ((frame.height as f32 * scale).round() as u32).max(1);
    let mut out = vec![0u8; (tw * th * 4) as usize];
    let sw = frame.width as usize;
    let sh = frame.height as usize;
    for y in 0..th {
        let sy = ((y as usize * sh) / th as usize).min(sh - 1);
        for x in 0..tw {
            let sx = ((x as usize * sw) / tw as usize).min(sw - 1);
            let si = (sy * sw + sx) * 4;
            let di = ((y * tw + x) * 4) as usize;
            if si + 4 <= frame.pixels.len() {
                out[di..di + 4].copy_from_slice(&frame.pixels[si..si + 4]);
            }
        }
    }
    RgbaFrame {
        width: tw,
        height: th,
        pixels: out,
        decode_ms: frame.decode_ms,
    }
}

/// Bookmark / Table-of-Contents entry extracted from a PDF's `/Outlines` tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfOutlineEntry {
    pub title: String,
    pub level: i32,
    pub page_index: usize,
}

/// Search hit inside an extracted PDF text page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfSearchHit {
    pub page_index: usize,
    pub match_count: usize,
    pub snippet: String,
}

struct TextExtractDevice {
    out: String,
    last_y: Option<f64>,
    last_x: Option<f64>,
}

impl TextExtractDevice {
    fn new() -> Self {
        Self {
            out: String::new(),
            last_y: None,
            last_x: None,
        }
    }
}

impl<'a> Device<'a> for TextExtractDevice {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}
    fn draw_image(&mut self, _: HayroImage<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}

    fn draw_glyph_run(
        &mut self,
        glyph_run: &GlyphRun<'_, 'a>,
        _props: DrawProps<'a>,
        _draw_mode: &DrawMode,
    ) {
        for g in glyph_run.glyphs() {
            let coeffs = g.transform().as_coeffs();
            let gx = coeffs[4];
            let gy = coeffs[5];
            if let Some(ly) = self.last_y {
                if (gy - ly).abs() > 4.0 {
                    if !self.out.ends_with('\n') && !self.out.is_empty() {
                        self.out.push('\n');
                    }
                } else if let Some(lx) = self.last_x
                    && (gx - lx) > 9.0
                    && !self.out.ends_with([' ', '\n'])
                {
                    self.out.push(' ');
                }
            }
            if let Some(uni) = g.as_unicode() {
                match uni {
                    BfString::Char(ch) => self.out.push(ch),
                    BfString::String(s) => self.out.push_str(&s),
                }
            } else {
                let code = g.char_code();
                if (0x20..=0x7E).contains(&code)
                    && let Some(ch) = char::from_u32(code)
                {
                    self.out.push(ch);
                }
            }
            self.last_x = Some(gx);
            self.last_y = Some(gy);
        }
    }
}

/// Extract plain Unicode text for every page of a parsed PDF using `hayro_interpret::interpret_page`.
pub fn extract_pdf_pages_text(pdf: &Pdf) -> Vec<String> {
    let settings = build_interpreter_settings();
    let cache = InterpreterCache::new();
    let mut results = Vec::with_capacity(pdf.pages().len());
    for page in pdf.pages().iter() {
        let (w, h) = page.render_dimensions();
        let target = Rect::new(0.0, 0.0, w as f64, h as f64);
        let transform = Affine::IDENTITY * page.initial_transform(true).to_kurbo();
        let mut ctx = Context::new(transform, target, &cache, page.xref(), settings.clone());
        let mut dev = TextExtractDevice::new();
        interpret_page(page, &mut ctx, &mut dev);
        results.push(dev.out);
    }
    results
}

/// Case-insensitive full-text search across extracted PDF page strings.
pub fn search_pdf_pages(pages_text: &[String], query: &str) -> Vec<PdfSearchHit> {
    let q = query.trim();
    if q.is_empty() {
        return Vec::new();
    }
    let q_low = q.to_lowercase();
    let mut hits = Vec::new();
    for (pi, text) in pages_text.iter().enumerate() {
        let low = text.to_lowercase();
        let count = low.matches(&q_low).count();
        if count > 0 {
            let snippet = text
                .lines()
                .find(|l| l.to_lowercase().contains(&q_low))
                .unwrap_or("")
                .trim()
                .chars()
                .take(80)
                .collect();
            hits.push(PdfSearchHit {
                page_index: pi,
                match_count: count,
                snippet,
            });
        }
    }
    hits
}

/// Extract bookmark / TOC entries from a PDF's `/Outlines` tree via `hayro-syntax`.
pub fn extract_pdf_outlines(pdf: &Pdf) -> Vec<PdfOutlineEntry> {
    let xref = pdf.xref();
    let mut page_id_to_index: HashMap<ObjectIdentifier, usize> = HashMap::new();
    for (idx, page) in pdf.pages().iter().enumerate() {
        if let Some(oid) = page.raw().obj_id() {
            page_id_to_index.insert(oid, idx);
        }
    }

    let Some(catalog) = xref.get::<Dict<'_>>(xref.root_id()) else {
        return Vec::new();
    };
    let Some(outlines_dict) = catalog.get::<Dict<'_>>(b"Outlines") else {
        return Vec::new();
    };
    let Some(first_ref) = outlines_dict.get_ref(b"First") else {
        return Vec::new();
    };

    let mut entries = Vec::new();
    let mut visited: HashSet<ObjectIdentifier> = HashSet::new();
    walk_outline_siblings(
        xref,
        first_ref.into(),
        0,
        &page_id_to_index,
        &mut visited,
        &mut entries,
    );
    entries
}

fn walk_outline_siblings(
    xref: &hayro::hayro_syntax::xref::XRef,
    start_id: ObjectIdentifier,
    level: i32,
    page_map: &HashMap<ObjectIdentifier, usize>,
    visited: &mut HashSet<ObjectIdentifier>,
    out: &mut Vec<PdfOutlineEntry>,
) {
    let mut cur = Some(start_id);
    while let Some(id) = cur {
        if !visited.insert(id) || out.len() >= 500 {
            break;
        }
        let Some(dict) = xref.get::<Dict<'_>>(id) else {
            break;
        };
        let title = dict
            .get::<PdfStr<'_>>(b"Title")
            .map(|s| decode_pdf_string_bytes(s.as_bytes()))
            .unwrap_or_default();
        let page_index = resolve_outline_page_index(&dict, page_map).unwrap_or(0);
        if !title.trim().is_empty() {
            out.push(PdfOutlineEntry {
                title: title.trim().to_string(),
                level,
                page_index,
            });
        }
        if let Some(child_ref) = dict.get_ref(b"First") {
            walk_outline_siblings(xref, child_ref.into(), level + 1, page_map, visited, out);
        }
        cur = dict.get_ref(b"Next").map(Into::into);
    }
}

fn resolve_outline_page_index(
    dict: &Dict<'_>,
    page_map: &HashMap<ObjectIdentifier, usize>,
) -> Option<usize> {
    if let Some(arr) = dict.get::<Array<'_>>(b"Dest")
        && let Some(idx) = page_index_from_dest_array(&arr, page_map)
    {
        return Some(idx);
    }
    if let Some(action) = dict.get::<Dict<'_>>(b"A") {
        let is_goto = action
            .get::<Name<'_>>(b"S")
            .map(|n| n.as_str() == "GoTo")
            .unwrap_or(false);
        if is_goto
            && let Some(arr) = action.get::<Array<'_>>(b"D")
            && let Some(idx) = page_index_from_dest_array(&arr, page_map)
        {
            return Some(idx);
        }
    }
    None
}

fn page_index_from_dest_array(
    arr: &Array<'_>,
    page_map: &HashMap<ObjectIdentifier, usize>,
) -> Option<usize> {
    let first = arr.raw_iter().next()?;
    let oid: ObjectIdentifier = match first {
        MaybeRef::Ref(r) => r.into(),
        MaybeRef::NotRef(Object::Dict(d)) => d.obj_id()?,
        MaybeRef::NotRef(_) => return None,
    };
    page_map.get(&oid).copied()
}

fn decode_pdf_string_bytes(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else if let Ok(s) = std::str::from_utf8(bytes) {
        s.to_string()
    } else {
        bytes.iter().map(|&b| b as char).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample_assets::generate_sample_pdf_bytes;
    use pdf_writer::Finish;

    #[test]
    fn sample_pdf_parses_and_rasterizes_non_blank_page() {
        let bytes = Arc::new(generate_sample_pdf_bytes());
        assert_eq!(pdf_page_count(bytes.clone()).unwrap(), 4);

        let pdf = parse_pdf_document(bytes).expect("parse pdf");
        let frame = rasterize_pdf_page_from_parsed(&pdf, 0, 1.0).expect("page 0 should render");
        assert!(frame.width >= 500 && frame.height >= 700);
        assert_eq!(frame.pixels.len(), (frame.width * frame.height * 4) as usize);

        let non_white_pixels = frame
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[0] < 245 || px[1] < 245 || px[2] < 245)
            .count();
        assert!(
            non_white_pixels > 5_000,
            "expected visible rendered PDF graphics/text, got only {non_white_pixels} non-white pixels"
        );
    }

    #[test]
    fn rotation_swaps_dimensions_on_90_degrees() {
        let frame = RgbaFrame {
            width: 4,
            height: 2,
            pixels: vec![128u8; 4 * 2 * 4],
            decode_ms: 0.1,
        };
        let rot = frame.rotated_cw(90);
        assert_eq!((rot.width, rot.height), (2, 4));
    }

    #[test]
    fn wave3b_pdf_text_search_outlines_and_cjk_fallback_work() {
        let bytes = Arc::new(generate_sample_pdf_bytes());
        let pdf = parse_pdf_document(bytes).expect("parse sample pdf");

        // Text extraction + search across pages
        let pages_text = extract_pdf_pages_text(&pdf);
        assert_eq!(pages_text.len(), 4);
        assert!(
            pages_text[0].contains("hayro") || pages_text[0].contains("Omni Viewer"),
            "extracted page 0 text should contain expected strings, got: {}",
            pages_text[0]
        );
        let hits = search_pdf_pages(&pages_text, "hayro");
        assert!(!hits.is_empty(), "search for 'hayro' should match sample PDF");

        // Outlines / TOC extraction
        let outlines = extract_pdf_outlines(&pdf);
        assert_eq!(outlines.len(), 4);
        assert_eq!(outlines[0].page_index, 0);
        assert_eq!(outlines[3].page_index, 3);
        assert!(outlines[0].title.contains("Unified Media"));

        // Non-embedded CID Japanese PDF exercises CJK fallback font resolver without panicking
        let mut cjk_pdf = pdf_writer::Pdf::new();
        let cat = pdf_writer::Ref::new(1);
        let pages = pdf_writer::Ref::new(2);
        let page = pdf_writer::Ref::new(3);
        let content = pdf_writer::Ref::new(4);
        let type0 = pdf_writer::Ref::new(5);
        let cid = pdf_writer::Ref::new(6);
        let desc = pdf_writer::Ref::new(7);
        cjk_pdf.catalog(cat).pages(pages);
        cjk_pdf.pages(pages).kids([page]).count(1);
        cjk_pdf
            .type0_font(type0)
            .base_font(pdf_writer::Name(b"KozMinPr6N-Regular"))
            .encoding_predefined(pdf_writer::Name(b"UniJIS-UTF16-H"))
            .descendant_font(cid);
        cjk_pdf
            .cid_font(cid)
            .subtype(pdf_writer::types::CidFontType::Type0)
            .base_font(pdf_writer::Name(b"KozMinPr6N-Regular"))
            .system_info(pdf_writer::types::SystemInfo {
                registry: pdf_writer::Str(b"Adobe"),
                ordering: pdf_writer::Str(b"Japan1"),
                supplement: 6,
            })
            .font_descriptor(desc);
        cjk_pdf
            .font_descriptor(desc)
            .name(pdf_writer::Name(b"KozMinPr6N-Regular"))
            .flags(pdf_writer::types::FontFlags::SYMBOLIC)
            .bbox(pdf_writer::Rect::new(0.0, -200.0, 1000.0, 880.0))
            .italic_angle(0.0)
            .ascent(880.0)
            .descent(-120.0)
            .cap_height(750.0)
            .stem_v(80.0);
        let mut p = cjk_pdf.page(page);
        p.media_box(pdf_writer::Rect::new(0.0, 0.0, 320.0, 180.0));
        p.parent(pages);
        p.contents(content);
        p.resources().fonts().pair(pdf_writer::Name(b"F1"), type0);
        p.finish();
        let mut c = pdf_writer::Content::new();
        c.begin_text();
        c.set_fill_rgb(0.1, 0.1, 0.1);
        c.set_font(pdf_writer::Name(b"F1"), 20.0);
        c.next_line(24.0, 90.0);
        // UTF-16BE for "日本語"
        c.show(pdf_writer::Str(&[0x65, 0xE5, 0x67, 0x2C, 0x8A, 0x9E]));
        c.end_text();
        cjk_pdf.stream(content, &c.finish());
        let parsed_cjk = parse_pdf_document(Arc::new(cjk_pdf.finish())).expect("parse cjk pdf");
        let frame = rasterize_pdf_page_from_parsed(&parsed_cjk, 0, 1.0)
            .expect("cjk fallback pdf should rasterize cleanly");
        assert_eq!((frame.width, frame.height), (320, 180));
    }
}
