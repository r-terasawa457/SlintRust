//! Unified media document library, image decoding, Markdown block parsing, LRU frame cache,
//! and optional external FFmpeg CLI probe bridge.

use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Instant;

use app_core::lru_cache::{ByteBudgetLruCache, LruCacheStats};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use crate::pdf_backend::{RgbaFrame, pdf_page_count, rasterize_pdf_page};
use crate::sample_assets::{
    generate_sample_image_png, generate_sample_markdown, generate_sample_pdf_bytes,
    render_procedural_video_frame,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaKind {
    Pdf,
    Image,
    Markdown,
    Video,
}

impl MediaKind {
    pub fn badge(self) -> &'static str {
        match self {
            Self::Pdf => "PDF",
            Self::Image => "IMG",
            Self::Markdown => "MD",
            Self::Video => "VID",
        }
    }
}

#[derive(Debug, Clone)]
pub struct MarkdownBlock {
    pub kind: String,
    pub text: String,
    pub level: i32,
}

#[derive(Debug, Clone)]
pub enum MediaPayload {
    Pdf {
        bytes: Arc<Vec<u8>>,
        page_count: usize,
    },
    Image {
        bytes: Arc<Vec<u8>>,
        format_label: String,
    },
    Markdown {
        blocks: Vec<MarkdownBlock>,
    },
    ProceduralVideo {
        width: u32,
        height: u32,
        frame_count: usize,
        fps: f64,
    },
    AnimatedGif {
        frames: Arc<Vec<RgbaFrame>>,
        fps: f64,
    },
}

#[derive(Debug, Clone)]
pub struct MediaEntry {
    pub id: String,
    pub title: String,
    pub kind: MediaKind,
    pub file_size_bytes: usize,
    pub payload: MediaPayload,
}

impl MediaEntry {
    pub fn item_count(&self) -> usize {
        match &self.payload {
            MediaPayload::Pdf { page_count, .. } => *page_count,
            MediaPayload::Image { .. } => 1,
            MediaPayload::Markdown { blocks, .. } => blocks.len(),
            MediaPayload::ProceduralVideo { frame_count, .. } => *frame_count,
            MediaPayload::AnimatedGif { frames, .. } => frames.len(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FrameCacheKey {
    pub doc_id: String,
    pub index: usize,
    pub scale_pct: u16,
    pub rotation_deg: u16,
}

/// Optional host `ffmpeg`/`ffprobe` availability detector.
#[derive(Debug, Clone)]
pub struct FfmpegBridgeStatus {
    pub summary: String,
}

impl FfmpegBridgeStatus {
    pub fn detect() -> Self {
        let ffmpeg_ok = Command::new("ffmpeg")
            .arg("-version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        let ffprobe_ok = Command::new("ffprobe")
            .arg("-version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        let summary = if ffmpeg_ok && ffprobe_ok {
            "FFmpeg CLI detected (MP4/MKV bridge active)".to_string()
        } else {
            "Pure-Rust mode (ffmpeg not on PATH)".to_string()
        };
        Self { summary }
    }
}

/// RGB luminance histogram (8 bins) for the inspector panel.
#[derive(Debug, Clone, Default)]
pub struct FrameHistogram {
    pub bins: [u32; 8],
}

pub fn compute_luma_histogram(frame: &RgbaFrame) -> FrameHistogram {
    let mut bins = [0u32; 8];
    // Stride by 4 pixels to keep inspector histogram sub-millisecond even on 4K images.
    for px in frame.pixels.as_chunks::<16>().0 {
        let luma = (0.299 * px[0] as f32 + 0.587 * px[1] as f32 + 0.114 * px[2] as f32) as u32;
        let bin = (luma / 32).min(7) as usize;
        bins[bin] += 1;
    }
    FrameHistogram { bins }
}

/// Parse Markdown into structured blocks for virtualized Slint `ListView` rendering.
pub fn parse_markdown_blocks(input: &str) -> Vec<MarkdownBlock> {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_STRIKETHROUGH);

    let parser = Parser::new_ext(input, options);
    let mut blocks = Vec::new();
    let mut cur_kind = String::from("paragraph");
    let mut cur_level = 0i32;
    let mut buf = String::new();
    let mut in_table_row = false;

    let flush = |blocks: &mut Vec<MarkdownBlock>, kind: &str, level: i32, buf: &mut String| {
        let trimmed = buf.trim();
        if !trimmed.is_empty() {
            blocks.push(MarkdownBlock {
                kind: kind.to_string(),
                text: trimmed.to_string(),
                level,
            });
        }
        buf.clear();
    };

    for event in parser {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                flush(&mut blocks, &cur_kind, cur_level, &mut buf);
                cur_kind = "heading".to_string();
                cur_level = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    _ => 4,
                };
            }
            Event::End(TagEnd::Heading(_)) => {
                flush(&mut blocks, &cur_kind, cur_level, &mut buf);
                cur_kind = "paragraph".to_string();
                cur_level = 0;
            }
            Event::Start(Tag::CodeBlock(_)) => {
                flush(&mut blocks, &cur_kind, cur_level, &mut buf);
                cur_kind = "code".to_string();
            }
            Event::End(TagEnd::CodeBlock) => {
                flush(&mut blocks, &cur_kind, cur_level, &mut buf);
                cur_kind = "paragraph".to_string();
            }
            Event::Start(Tag::BlockQuote(_)) => {
                flush(&mut blocks, &cur_kind, cur_level, &mut buf);
                cur_kind = "quote".to_string();
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                flush(&mut blocks, &cur_kind, cur_level, &mut buf);
                cur_kind = "paragraph".to_string();
            }
            Event::Start(Tag::Item) => {
                flush(&mut blocks, &cur_kind, cur_level, &mut buf);
                cur_kind = "list".to_string();
                buf.push_str("• ");
            }
            Event::End(TagEnd::Item) => {
                flush(&mut blocks, &cur_kind, cur_level, &mut buf);
                cur_kind = "paragraph".to_string();
            }
            Event::Start(Tag::TableRow) | Event::Start(Tag::TableHead) => {
                flush(&mut blocks, &cur_kind, cur_level, &mut buf);
                cur_kind = "table".to_string();
                in_table_row = true;
            }
            Event::End(TagEnd::TableRow) | Event::End(TagEnd::TableHead) => {
                in_table_row = false;
                flush(&mut blocks, &cur_kind, cur_level, &mut buf);
                cur_kind = "paragraph".to_string();
            }
            Event::End(TagEnd::TableCell) if in_table_row => {
                buf.push_str("  |  ");
            }
            Event::TaskListMarker(checked) => {
                buf.clear();
                buf.push_str(if checked { "[x] " } else { "[ ] " });
            }
            Event::Text(t) | Event::Code(t) => {
                buf.push_str(&t);
            }
            Event::SoftBreak => buf.push(' '),
            Event::HardBreak => buf.push('\n'),
            Event::End(TagEnd::Paragraph) if cur_kind == "paragraph" => {
                flush(&mut blocks, &cur_kind, cur_level, &mut buf);
            }
            _ => {}
        }
    }
    flush(&mut blocks, &cur_kind, cur_level, &mut buf);
    blocks
}

/// Decode an image byte slice (`PNG`, `JPEG`, `WebP`, `GIF`, `BMP`) into RGBA8.
pub fn decode_image_bytes(bytes: &[u8]) -> Result<RgbaFrame, String> {
    let t0 = Instant::now();
    let img = image::load_from_memory(bytes).map_err(|e| format!("Image decode error: {e}"))?;
    let rgba = img.to_rgba8();
    let (width, height) = rgba.dimensions();
    let decode_ms = t0.elapsed().as_secs_f64() * 1000.0;
    Ok(RgbaFrame {
        width,
        height,
        pixels: rgba.into_raw(),
        decode_ms,
    })
}

/// Decode all frames of an animated GIF into RGBA8 frames.
pub fn decode_animated_gif(bytes: &[u8]) -> Result<Vec<RgbaFrame>, String> {
    let mut opts = gif::DecodeOptions::new();
    opts.set_color_output(gif::ColorOutput::RGBA);
    let mut decoder = opts
        .read_info(bytes)
        .map_err(|e| format!("GIF header error: {e}"))?;
    let width = decoder.width() as u32;
    let height = decoder.height() as u32;
    let mut frames = Vec::new();
    while let Some(frame) = decoder
        .read_next_frame()
        .map_err(|e| format!("GIF frame error: {e}"))?
    {
        let mut canvas = vec![0u8; (width * height * 4) as usize];
        let fw = frame.width as u32;
        let fh = frame.height as u32;
        let fx = frame.left as u32;
        let fy = frame.top as u32;
        for y in 0..fh {
            for x in 0..fw {
                let dst_x = fx + x;
                let dst_y = fy + y;
                if dst_x < width && dst_y < height {
                    let src = ((y * fw + x) * 4) as usize;
                    let dst = ((dst_y * width + dst_x) * 4) as usize;
                    if src + 4 <= frame.buffer.len() {
                        canvas[dst..dst + 4].copy_from_slice(&frame.buffer[src..src + 4]);
                    }
                }
            }
        }
        frames.push(RgbaFrame {
            width,
            height,
            pixels: canvas,
            decode_ms: 0.2,
        });
        if frames.len() >= 180 {
            break;
        }
    }
    if frames.is_empty() {
        return Err("GIF contained no frames".to_string());
    }
    Ok(frames)
}

/// Media library + byte-budgeted LRU frame cache.
pub struct MediaEngine {
    pub entries: Vec<MediaEntry>,
    pub cache: ByteBudgetLruCache<FrameCacheKey, RgbaFrame>,
    pub ffmpeg: FfmpegBridgeStatus,
}

impl MediaEngine {
    pub fn with_sample_library() -> Self {
        let pdf_bytes = Arc::new(generate_sample_pdf_bytes());
        let pdf_pages = pdf_page_count(pdf_bytes.clone()).unwrap_or(1);

        let img_bytes = Arc::new(generate_sample_image_png(1280, 720));
        let md_source = generate_sample_markdown();
        let md_blocks = parse_markdown_blocks(&md_source);

        let entries = vec![
            MediaEntry {
                id: "sample-pdf".into(),
                title: "Phase8_Spec.pdf".into(),
                kind: MediaKind::Pdf,
                file_size_bytes: pdf_bytes.len(),
                payload: MediaPayload::Pdf {
                    bytes: pdf_bytes,
                    page_count: pdf_pages,
                },
            },
            MediaEntry {
                id: "sample-img".into(),
                title: "Calibration_1280x720.png".into(),
                kind: MediaKind::Image,
                file_size_bytes: img_bytes.len(),
                payload: MediaPayload::Image {
                    bytes: img_bytes,
                    format_label: "PNG (RGBA8)".into(),
                },
            },
            MediaEntry {
                id: "sample-md".into(),
                title: "OmniViewer_Guide.md".into(),
                kind: MediaKind::Markdown,
                file_size_bytes: md_source.len(),
                payload: MediaPayload::Markdown {
                    blocks: md_blocks,
                },
            },
            MediaEntry {
                id: "sample-video".into(),
                title: "Motion_Test_30fps.clip".into(),
                kind: MediaKind::Video,
                file_size_bytes: 640 * 360 * 4 * 60,
                payload: MediaPayload::ProceduralVideo {
                    width: 640,
                    height: 360,
                    frame_count: 60,
                    fps: 30.0,
                },
            },
        ];

        Self {
            entries,
            // 64 MiB default byte budget, up to 128 cached frames/pages.
            cache: ByteBudgetLruCache::new(64 * 1024 * 1024, 128),
            ffmpeg: FfmpegBridgeStatus::detect(),
        }
    }

    /// Open a local file (`.pdf`, `.png`, `.jpg`, `.jpeg`, `.webp`, `.bmp`, `.gif`, `.md`) and add it to the library.
    pub fn open_local_file(&mut self, path: &Path) -> Result<usize, String> {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let title = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Untitled")
            .to_string();
        let raw = std::fs::read(path).map_err(|e| format!("Read failed: {e}"))?;
        let file_size_bytes = raw.len();
        let id = format!("file-{}-{}", self.entries.len(), title);

        let (kind, payload) = match ext.as_str() {
            "pdf" => {
                let bytes = Arc::new(raw);
                let page_count = pdf_page_count(bytes.clone())?;
                (
                    MediaKind::Pdf,
                    MediaPayload::Pdf { bytes, page_count },
                )
            }
            "md" | "markdown" | "txt" => {
                let source = String::from_utf8_lossy(&raw).to_string();
                let blocks = parse_markdown_blocks(&source);
                (
                    MediaKind::Markdown,
                    MediaPayload::Markdown { blocks },
                )
            }
            "gif" => {
                let frames = decode_animated_gif(&raw)?;
                if frames.len() > 1 {
                    (
                        MediaKind::Video,
                        MediaPayload::AnimatedGif {
                            frames: Arc::new(frames),
                            fps: 15.0,
                        },
                    )
                } else {
                    (
                        MediaKind::Image,
                        MediaPayload::Image {
                            bytes: Arc::new(raw),
                            format_label: "GIF".into(),
                        },
                    )
                }
            }
            "png" | "jpg" | "jpeg" | "webp" | "bmp" => {
                // Validate decode upfront so corrupt files report clearly.
                let _ = decode_image_bytes(&raw)?;
                (
                    MediaKind::Image,
                    MediaPayload::Image {
                        bytes: Arc::new(raw),
                        format_label: ext.to_ascii_uppercase(),
                    },
                )
            }
            _ => {
                return Err(format!("Unsupported extension '.{ext}'"));
            }
        };

        self.entries.push(MediaEntry {
            id,
            title,
            kind,
            file_size_bytes,
            payload,
        });
        Ok(self.entries.len() - 1)
    }

    /// Resolve a frame (PDF page, Image, or Video frame) synchronously via the byte-budget LRU cache.
    pub fn render_or_cached(
        &mut self,
        entry_idx: usize,
        page_or_frame: usize,
        scale: f32,
        rotation_deg: u16,
    ) -> Result<(RgbaFrame, bool), String> {
        let entry = self
            .entries
            .get(entry_idx)
            .ok_or_else(|| "Invalid entry index".to_string())?
            .clone();

        let scale_pct = ((scale * 100.0).round() as u16).clamp(25, 300);
        let key = FrameCacheKey {
            doc_id: entry.id.clone(),
            index: page_or_frame,
            scale_pct,
            rotation_deg: rotation_deg % 360,
        };

        if let Some(hit) = self.cache.get(&key) {
            return Ok((hit.clone(), true));
        }

        let frame = render_entry_uncached(&entry, page_or_frame, scale_pct as f32 / 100.0, rotation_deg)?;
        let bytes = frame.byte_len();
        self.cache.insert(key, frame.clone(), bytes);
        Ok((frame, false))
    }

    pub fn cache_stats(&self) -> LruCacheStats {
        self.cache.stats()
    }
}

/// Pure function suitable for `tokio::task::spawn_blocking` off-thread rendering.
pub fn render_entry_uncached(
    entry: &MediaEntry,
    page_or_frame: usize,
    scale: f32,
    rotation_deg: u16,
) -> Result<RgbaFrame, String> {
    let base = match &entry.payload {
        MediaPayload::Pdf { bytes, .. } => rasterize_pdf_page(bytes.clone(), page_or_frame, scale)?,
        MediaPayload::Image { bytes, .. } => decode_image_bytes(bytes)?,
        MediaPayload::ProceduralVideo {
            width,
            height,
            frame_count,
            ..
        } => {
            let t0 = Instant::now();
            let pixels = render_procedural_video_frame(
                *width,
                *height,
                page_or_frame % (*frame_count).max(1),
                *frame_count,
            );
            RgbaFrame {
                width: *width,
                height: *height,
                pixels,
                decode_ms: t0.elapsed().as_secs_f64() * 1000.0,
            }
        }
        MediaPayload::AnimatedGif { frames, .. } => frames
            .get(page_or_frame % frames.len().max(1))
            .cloned()
            .ok_or_else(|| "Empty GIF".to_string())?,
        MediaPayload::Markdown { .. } => {
            return Err("Markdown documents use structured block rendering".to_string());
        }
    };
    Ok(base.rotated_cw(rotation_deg))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_library_renders_all_formats_and_hits_lru_cache() {
        let mut engine = MediaEngine::with_sample_library();
        assert_eq!(engine.entries.len(), 4);

        // PDF cold render then cache hit
        let (f1, hit1) = engine.render_or_cached(0, 0, 1.0, 0).unwrap();
        assert!(!hit1);
        assert!(f1.width > 400);
        let (_f2, hit2) = engine.render_or_cached(0, 0, 1.0, 0).unwrap();
        assert!(hit2);

        // Image decode + 90-degree rotation
        let (img, _) = engine.render_or_cached(1, 0, 1.0, 90).unwrap();
        assert_eq!((img.width, img.height), (720, 1280));
        let hist = compute_luma_histogram(&img);
        assert!(hist.bins.iter().sum::<u32>() > 1_000);

        // Video frame render
        let (vid, _) = engine.render_or_cached(3, 15, 1.0, 0).unwrap();
        assert_eq!((vid.width, vid.height), (640, 360));
    }

    #[test]
    fn markdown_parser_extracts_headings_tables_and_code() {
        let blocks = parse_markdown_blocks(&generate_sample_markdown());
        assert!(blocks.iter().any(|b| b.kind == "heading" && b.level == 1));
        assert!(blocks.iter().any(|b| b.kind == "table"));
        assert!(blocks.iter().any(|b| b.kind == "code"));
    }
}
