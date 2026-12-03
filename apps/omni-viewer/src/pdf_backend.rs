//! Pure-Rust PDF rasterization backend powered by `hayro 0.9`.
//!
//! Caches parsed `Arc<Pdf>` documents to avoid reparsing on every page turn or zoom step,
//! and configures a system CJK font fallback resolver for non-embedded Japanese PDFs.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_interpret::font::{FontData, FontQuery};
use hayro::hayro_syntax::Pdf;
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
        if (lower.contains("cjk") || lower.contains("jp") || lower.contains("gothic") || lower.contains("meiryo") || lower.contains("droid"))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample_assets::generate_sample_pdf_bytes;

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
}
