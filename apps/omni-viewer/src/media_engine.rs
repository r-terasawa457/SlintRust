//! Unified media document library, image decoding, Markdown block parsing, LRU frame cache,
//! and optional external FFmpeg CLI probe bridge.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Instant;

use app_core::lru_cache::{ByteBudgetLruCache, LruCacheStats};
use hayro::hayro_syntax::Pdf;
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use crate::pdf_backend::{RgbaFrame, parse_pdf_document, rasterize_pdf_page_from_parsed};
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
    pub lang: String,
    pub cells: Vec<String>,
    pub is_header: bool,
    pub row_alt: bool,
    pub checked: bool,
    pub est_y_px: f32,
    #[allow(dead_code)]
    pub est_height_px: f32,
}

#[derive(Clone)]
pub enum MediaPayload {
    LazyFile {
        path: PathBuf,
        format_label: String,
    },
    Pdf {
        parsed: Arc<Pdf>,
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
        delays_ms: Arc<Vec<u32>>,
        fps: f64,
    },
    FfmpegVideo {
        path: PathBuf,
        width: u32,
        height: u32,
        duration_secs: f64,
        fps: f64,
        frame_count: usize,
        has_audio: bool,
        codec_label: String,
        ffmpeg_available: bool,
    },
}

#[derive(Clone)]
pub struct MediaEntry {
    pub id: String,
    pub title: String,
    pub kind: MediaKind,
    pub file_size_bytes: usize,
    pub source_path: Option<PathBuf>,
    pub payload: MediaPayload,
}

impl MediaEntry {
    pub fn item_count(&self) -> usize {
        match &self.payload {
            MediaPayload::LazyFile { .. } => 1,
            MediaPayload::Pdf { page_count, .. } => *page_count,
            MediaPayload::Image { .. } => 1,
            MediaPayload::Markdown { blocks, .. } => blocks.len(),
            MediaPayload::ProceduralVideo { frame_count, .. } => *frame_count,
            MediaPayload::AnimatedGif { frames, .. } => frames.len(),
            MediaPayload::FfmpegVideo { frame_count, .. } => (*frame_count).max(1),
        }
    }

    pub fn markdown_plain_text(&self) -> Option<String> {
        if let MediaPayload::Markdown { blocks } = &self.payload {
            Some(
                blocks
                    .iter()
                    .map(|b| b.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n\n"),
            )
        } else {
            None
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
    pub available: bool,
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
        let available = ffmpeg_ok && ffprobe_ok;
        let summary = if available {
            "FFmpeg CLI ready (MP4/MKV/WebM frame bridge active)".to_string()
        } else {
            "Pure-Rust mode (ffmpeg not on PATH; GIF/procedural active)".to_string()
        };
        Self { available, summary }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct VideoProbeMeta {
    pub width: u32,
    pub height: u32,
    pub duration_secs: f64,
    pub fps: f64,
    pub has_audio: bool,
    pub codec_label: String,
}

/// Pure parser for `ffprobe -of default=noprint_wrappers=1:nokey=0` output (unit-testable).
pub fn parse_ffprobe_output(stdout: &str) -> VideoProbeMeta {
    let mut width = 640u32;
    let mut height = 360u32;
    let mut duration_secs = 10.0_f64;
    let mut fps = 30.0_f64;
    let mut has_audio = false;
    let mut codec_label = String::from("video");

    for line in stdout.lines() {
        let line = line.trim();
        if let Some(v) = line.strip_prefix("width=")
            && let Ok(n) = v.parse::<u32>()
            && n > 0
        {
            width = n;
        } else if let Some(v) = line.strip_prefix("height=")
            && let Ok(n) = v.parse::<u32>()
            && n > 0
        {
            height = n;
        } else if let Some(v) = line.strip_prefix("duration=")
            && let Ok(d) = v.parse::<f64>()
            && d.is_finite()
            && d > 0.0
        {
            duration_secs = d;
        } else if let Some(v) = line.strip_prefix("r_frame_rate=") {
            if let Some((num, den)) = v.split_once('/') {
                if let (Ok(n), Ok(d)) = (num.parse::<f64>(), den.parse::<f64>())
                    && d > 0.0
                    && n > 0.0
                {
                    fps = (n / d).clamp(1.0, 120.0);
                }
            } else if let Ok(f) = v.parse::<f64>()
                && f > 0.0
            {
                fps = f.clamp(1.0, 120.0);
            }
        } else if let Some(v) = line.strip_prefix("codec_type=")
            && v == "audio"
        {
            has_audio = true;
        } else if let Some(v) = line.strip_prefix("codec_name=")
            && codec_label == "video"
            && !v.is_empty()
        {
            codec_label = v.to_ascii_uppercase();
        }
    }

    VideoProbeMeta {
        width,
        height,
        duration_secs,
        fps,
        has_audio,
        codec_label,
    }
}

pub fn probe_video_with_ffprobe(path: &Path) -> Option<VideoProbeMeta> {
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_type,codec_name,width,height,r_frame_rate:format=duration",
            "-of",
            "default=noprint_wrappers=1:nokey=0",
        ])
        .arg(path)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(parse_ffprobe_output(&String::from_utf8_lossy(&out.stdout)))
}

/// Decode a single RGBA8 video frame at `timestamp_sec` via `ffmpeg` CLI, or return a graceful
/// notice frame when `ffmpeg` is not installed.
pub fn decode_ffmpeg_video_frame(
    path: &Path,
    timestamp_sec: f64,
    width: u32,
    height: u32,
    ffmpeg_available: bool,
) -> RgbaFrame {
    let t0 = Instant::now();
    let tw = width.clamp(160, 1280);
    let th = height.clamp(90, 720);
    if ffmpeg_available
        && let Ok(out) = Command::new("ffmpeg")
            .args(["-v", "error", "-ss", &format!("{:.3}", timestamp_sec.max(0.0))])
            .arg("-i")
            .arg(path)
            .args([
                "-frames:v",
                "1",
                "-vf",
                &format!("scale={tw}:{th}"),
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgba",
                "pipe:1",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output()
        && out.status.success()
        && out.stdout.len() >= (tw * th * 4) as usize
    {
        return RgbaFrame {
            width: tw,
            height: th,
            pixels: out.stdout[..(tw * th * 4) as usize].to_vec(),
            decode_ms: t0.elapsed().as_secs_f64() * 1000.0,
        };
    }

    // Graceful dark slate placeholder frame when ffmpeg is unavailable or seek fails
    let mut pixels = vec![0u8; (tw * th * 4) as usize];
    for y in 0..th {
        for x in 0..tw {
            let i = ((y * tw + x) * 4) as usize;
            let checker = ((x / 24) + (y / 24)).is_multiple_of(2);
            let base = if checker { 22u8 } else { 30u8 };
            pixels[i] = base;
            pixels[i + 1] = base + 6;
            pixels[i + 2] = base + 16;
            pixels[i + 3] = 255;
        }
    }
    RgbaFrame {
        width: tw,
        height: th,
        pixels,
        decode_ms: t0.elapsed().as_secs_f64() * 1000.0,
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

/// Parse Markdown into structured blocks with true table cells, code language tags, task items,
/// horizontal rules, and cumulative estimated Y offsets for accurate heading TOC jumps.
pub fn parse_markdown_blocks(input: &str) -> Vec<MarkdownBlock> {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_STRIKETHROUGH);

    let parser = Parser::new_ext(input, options);
    let mut blocks: Vec<MarkdownBlock> = Vec::new();
    let mut cur_kind = String::from("paragraph");
    let mut cur_level = 0i32;
    let mut cur_lang = String::new();
    let mut buf = String::new();
    let mut in_table_row = false;
    let mut table_is_header = false;
    let mut table_row_idx = 0usize;
    let mut cur_cells: Vec<String> = Vec::new();
    let mut cell_buf = String::new();
    let mut cur_checked = false;
    let mut list_depth = 0i32;
    let mut cum_y = 0.0_f32;

    let push_block = |blocks: &mut Vec<MarkdownBlock>,
                      cum_y: &mut f32,
                      kind: &str,
                      text: String,
                      level: i32,
                      lang: String,
                      cells: Vec<String>,
                      is_header: bool,
                      row_alt: bool,
                      checked: bool| {
        let line_est = (text.lines().count().max(1) as f32)
            .max((text.chars().count() as f32 / 72.0).ceil().max(1.0));
        let est_h = match kind {
            "heading" if level == 1 => 46.0,
            "heading" if level == 2 => 38.0,
            "heading" => 32.0,
            "code" => 36.0 + line_est * 18.0,
            "table" => 32.0,
            "rule" => 18.0,
            "quote" => 24.0 + line_est * 20.0,
            _ => 18.0 + line_est * 20.0,
        };
        blocks.push(MarkdownBlock {
            kind: kind.to_string(),
            text,
            level,
            lang,
            cells,
            is_header,
            row_alt,
            checked,
            est_y_px: *cum_y,
            est_height_px: est_h,
        });
        *cum_y += est_h + 6.0;
    };

    let flush = |blocks: &mut Vec<MarkdownBlock>,
                 cum_y: &mut f32,
                 kind: &str,
                 level: i32,
                 lang: &mut String,
                 checked: &mut bool,
                 buf: &mut String| {
        let trimmed = buf.trim();
        if !trimmed.is_empty() {
            push_block(
                blocks,
                cum_y,
                kind,
                trimmed.to_string(),
                level,
                std::mem::take(lang),
                Vec::new(),
                false,
                false,
                *checked,
            );
        }
        buf.clear();
        *checked = false;
    };

    for event in parser {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                flush(&mut blocks, &mut cum_y, &cur_kind, cur_level, &mut cur_lang, &mut cur_checked, &mut buf);
                cur_kind = "heading".to_string();
                cur_level = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    _ => 4,
                };
            }
            Event::End(TagEnd::Heading(_)) => {
                flush(&mut blocks, &mut cum_y, &cur_kind, cur_level, &mut cur_lang, &mut cur_checked, &mut buf);
                cur_kind = "paragraph".to_string();
                cur_level = 0;
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                flush(&mut blocks, &mut cum_y, &cur_kind, cur_level, &mut cur_lang, &mut cur_checked, &mut buf);
                cur_kind = "code".to_string();
                cur_lang = match kind {
                    CodeBlockKind::Fenced(l) => l.trim().to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
            }
            Event::End(TagEnd::CodeBlock) => {
                flush(&mut blocks, &mut cum_y, &cur_kind, cur_level, &mut cur_lang, &mut cur_checked, &mut buf);
                cur_kind = "paragraph".to_string();
            }
            Event::Start(Tag::BlockQuote(_)) => {
                flush(&mut blocks, &mut cum_y, &cur_kind, cur_level, &mut cur_lang, &mut cur_checked, &mut buf);
                cur_kind = "quote".to_string();
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                flush(&mut blocks, &mut cum_y, &cur_kind, cur_level, &mut cur_lang, &mut cur_checked, &mut buf);
                cur_kind = "paragraph".to_string();
            }
            Event::Start(Tag::List(_)) => {
                list_depth += 1;
            }
            Event::End(TagEnd::List(_)) => {
                list_depth = (list_depth - 1).max(0);
            }
            Event::Start(Tag::Item) => {
                flush(&mut blocks, &mut cum_y, &cur_kind, cur_level, &mut cur_lang, &mut cur_checked, &mut buf);
                cur_kind = "list".to_string();
                cur_level = list_depth.max(1);
                buf.push_str("• ");
            }
            Event::End(TagEnd::Item) => {
                flush(&mut blocks, &mut cum_y, &cur_kind, cur_level, &mut cur_lang, &mut cur_checked, &mut buf);
                cur_kind = "paragraph".to_string();
                cur_level = 0;
            }
            Event::Start(Tag::Table(_)) => {
                flush(&mut blocks, &mut cum_y, &cur_kind, cur_level, &mut cur_lang, &mut cur_checked, &mut buf);
                table_row_idx = 0;
            }
            Event::Start(Tag::TableHead) => {
                in_table_row = true;
                table_is_header = true;
                cur_cells.clear();
                cell_buf.clear();
            }
            Event::Start(Tag::TableRow) => {
                in_table_row = true;
                table_is_header = false;
                cur_cells.clear();
                cell_buf.clear();
            }
            Event::End(TagEnd::TableCell) if in_table_row => {
                cur_cells.push(cell_buf.trim().to_string());
                cell_buf.clear();
            }
            Event::End(TagEnd::TableHead) | Event::End(TagEnd::TableRow) => {
                in_table_row = false;
                if !cur_cells.is_empty() {
                    let joined = cur_cells.join(" | ");
                    let row_alt = !table_is_header && table_row_idx % 2 == 1;
                    push_block(
                        &mut blocks,
                        &mut cum_y,
                        "table",
                        joined,
                        0,
                        String::new(),
                        std::mem::take(&mut cur_cells),
                        table_is_header,
                        row_alt,
                        false,
                    );
                    if !table_is_header {
                        table_row_idx += 1;
                    }
                }
                cur_kind = "paragraph".to_string();
            }
            Event::Rule => {
                flush(&mut blocks, &mut cum_y, &cur_kind, cur_level, &mut cur_lang, &mut cur_checked, &mut buf);
                push_block(
                    &mut blocks,
                    &mut cum_y,
                    "rule",
                    "—".into(),
                    0,
                    String::new(),
                    Vec::new(),
                    false,
                    false,
                    false,
                );
            }
            Event::TaskListMarker(checked) => {
                cur_kind = "task".to_string();
                cur_checked = checked;
                buf.clear();
            }
            Event::Text(t) => {
                if in_table_row {
                    cell_buf.push_str(&t);
                } else {
                    buf.push_str(&t);
                }
            }
            Event::Code(t) => {
                if in_table_row {
                    cell_buf.push('`');
                    cell_buf.push_str(&t);
                    cell_buf.push('`');
                } else {
                    buf.push('`');
                    buf.push_str(&t);
                    buf.push('`');
                }
            }
            Event::SoftBreak => {
                if in_table_row {
                    cell_buf.push(' ');
                } else {
                    buf.push(' ');
                }
            }
            Event::HardBreak => {
                if in_table_row {
                    cell_buf.push(' ');
                } else {
                    buf.push('\n');
                }
            }
            Event::End(TagEnd::Paragraph) if cur_kind == "paragraph" => {
                flush(&mut blocks, &mut cum_y, &cur_kind, cur_level, &mut cur_lang, &mut cur_checked, &mut buf);
            }
            _ => {}
        }
    }
    flush(&mut blocks, &mut cum_y, &cur_kind, cur_level, &mut cur_lang, &mut cur_checked, &mut buf);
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

/// Decode an animated GIF into RGBA8 frames with proper `DisposalMethod` compositing
/// and per-frame delay preservation (in milliseconds).
pub fn decode_animated_gif(bytes: &[u8]) -> Result<(Vec<RgbaFrame>, Vec<u32>), String> {
    let mut opts = gif::DecodeOptions::new();
    opts.set_color_output(gif::ColorOutput::RGBA);
    let mut decoder = opts
        .read_info(bytes)
        .map_err(|e| format!("GIF header error: {e}"))?;
    let width = decoder.width() as u32;
    let height = decoder.height() as u32;
    if width == 0 || height == 0 {
        return Err("GIF has zero dimensions".into());
    }
    let frame_bytes = (width * height * 4) as usize;
    let mut canvas = vec![0u8; frame_bytes];
    let mut frames = Vec::new();
    let mut delays_ms = Vec::new();
    // Cap total decoded memory to ~48 MiB so huge GIFs cannot cause OOM
    let max_frames = (48 * 1024 * 1024 / frame_bytes.max(1)).clamp(1, 300);

    while let Some(frame) = decoder
        .read_next_frame()
        .map_err(|e| format!("GIF frame error: {e}"))?
    {
        let prev_canvas = if frame.dispose == gif::DisposalMethod::Previous {
            Some(canvas.clone())
        } else {
            None
        };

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
                    if src + 4 <= frame.buffer.len() && frame.buffer[src + 3] != 0 {
                        canvas[dst..dst + 4].copy_from_slice(&frame.buffer[src..src + 4]);
                    }
                }
            }
        }

        let delay = if frame.delay < 2 {
            100u32
        } else {
            (frame.delay as u32) * 10
        };
        frames.push(RgbaFrame {
            width,
            height,
            pixels: canvas.clone(),
            decode_ms: 0.2,
        });
        delays_ms.push(delay);

        // Apply disposal method to prepare canvas for next frame
        match frame.dispose {
            gif::DisposalMethod::Background => {
                for y in 0..fh {
                    for x in 0..fw {
                        let dst_x = fx + x;
                        let dst_y = fy + y;
                        if dst_x < width && dst_y < height {
                            let dst = ((dst_y * width + dst_x) * 4) as usize;
                            canvas[dst..dst + 4].copy_from_slice(&[0, 0, 0, 0]);
                        }
                    }
                }
            }
            gif::DisposalMethod::Previous => {
                if let Some(prev) = prev_canvas {
                    canvas = prev;
                }
            }
            gif::DisposalMethod::Any | gif::DisposalMethod::Keep => {}
        }

        if frames.len() >= max_frames {
            break;
        }
    }
    if frames.is_empty() {
        return Err("GIF contained no frames".to_string());
    }
    Ok((frames, delays_ms))
}

/// Classify a local file extension into `(MediaKind, format_label)`.
pub fn classify_extension(ext: &str) -> Option<(MediaKind, &'static str)> {
    match ext {
        "pdf" => Some((MediaKind::Pdf, "PDF")),
        "md" | "markdown" | "txt" => Some((MediaKind::Markdown, "MD")),
        "gif" => Some((MediaKind::Video, "GIF")),
        "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" => Some((MediaKind::Video, "VID")),
        "png" => Some((MediaKind::Image, "PNG")),
        "jpg" | "jpeg" => Some((MediaKind::Image, "JPEG")),
        "webp" => Some((MediaKind::Image, "WEBP")),
        "bmp" => Some((MediaKind::Image, "BMP")),
        _ => None,
    }
}

/// Materialize a `LazyFile` path into a full `MediaPayload` (safe to run on a blocking worker).
pub fn materialize_file_payload(path: &Path) -> Result<(MediaKind, MediaPayload, usize), String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(ext.as_str(), "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v") {
        let file_size_bytes = std::fs::metadata(path).map(|m| m.len() as usize).unwrap_or(0);
        let bridge = FfmpegBridgeStatus::detect();
        let meta = if bridge.available {
            probe_video_with_ffprobe(path)
        } else {
            None
        };
        let (width, height, duration_secs, fps, has_audio, codec_label) = match meta {
            Some(m) => (
                m.width,
                m.height,
                m.duration_secs,
                m.fps,
                m.has_audio,
                m.codec_label,
            ),
            None => (640, 360, 10.0, 30.0, false, ext.to_ascii_uppercase()),
        };
        let frame_count = ((duration_secs * fps).round() as usize).max(1);
        return Ok((
            MediaKind::Video,
            MediaPayload::FfmpegVideo {
                path: path.to_path_buf(),
                width,
                height,
                duration_secs,
                fps,
                frame_count,
                has_audio,
                codec_label,
                ffmpeg_available: bridge.available,
            },
            file_size_bytes,
        ));
    }

    let raw = std::fs::read(path).map_err(|e| format!("Read failed: {e}"))?;
    let file_size_bytes = raw.len();

    let (kind, payload) = match ext.as_str() {
        "pdf" => {
            let bytes = Arc::new(raw);
            let parsed = parse_pdf_document(bytes)?;
            let page_count = parsed.pages().len();
            (
                MediaKind::Pdf,
                MediaPayload::Pdf {
                    parsed,
                    page_count,
                },
            )
        }
        "md" | "markdown" | "txt" => {
            let source = String::from_utf8_lossy(&raw).to_string();
            let blocks = parse_markdown_blocks(&source);
            (MediaKind::Markdown, MediaPayload::Markdown { blocks })
        }
        "gif" => {
            let (frames, delays_ms) = decode_animated_gif(&raw)?;
            if frames.len() > 1 {
                let avg_ms = (delays_ms.iter().map(|&d| d as f64).sum::<f64>()
                    / delays_ms.len() as f64)
                    .max(20.0);
                (
                    MediaKind::Video,
                    MediaPayload::AnimatedGif {
                        frames: Arc::new(frames),
                        delays_ms: Arc::new(delays_ms),
                        fps: (1000.0 / avg_ms).clamp(1.0, 60.0),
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
            // Avoid double full-decode on open; decode lazily on first render.
            (
                MediaKind::Image,
                MediaPayload::Image {
                    bytes: Arc::new(raw),
                    format_label: ext.to_ascii_uppercase(),
                },
            )
        }
        _ => return Err(format!("Unsupported extension '.{ext}'")),
    };
    Ok((kind, payload, file_size_bytes))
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
        let pdf_parsed = parse_pdf_document(pdf_bytes.clone()).expect("sample pdf must parse");
        let pdf_pages = pdf_parsed.pages().len();

        let img_bytes = Arc::new(generate_sample_image_png(1280, 720));
        let md_source = generate_sample_markdown();
        let md_blocks = parse_markdown_blocks(&md_source);

        let entries = vec![
            MediaEntry {
                id: "sample-pdf".into(),
                title: "Phase8_Spec.pdf".into(),
                kind: MediaKind::Pdf,
                file_size_bytes: pdf_bytes.len(),
                source_path: None,
                payload: MediaPayload::Pdf {
                    parsed: pdf_parsed,
                    page_count: pdf_pages,
                },
            },
            MediaEntry {
                id: "sample-img".into(),
                title: "Calibration_1280x720.png".into(),
                kind: MediaKind::Image,
                file_size_bytes: img_bytes.len(),
                source_path: None,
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
                source_path: None,
                payload: MediaPayload::Markdown {
                    blocks: md_blocks,
                },
            },
            MediaEntry {
                id: "sample-video".into(),
                title: "Motion_Test_30fps.clip".into(),
                kind: MediaKind::Video,
                file_size_bytes: 640 * 360 * 4 * 60,
                source_path: None,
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

    /// Open a local file and add it to the library without redundant upfront image decoding.
    pub fn open_local_file(&mut self, path: &Path) -> Result<usize, String> {
        let title = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Untitled")
            .to_string();
        let (kind, payload, file_size_bytes) = materialize_file_payload(path)?;
        let id = format!("file-{}-{}", self.entries.len(), title);

        self.entries.push(MediaEntry {
            id,
            title,
            kind,
            file_size_bytes,
            source_path: Some(path.to_path_buf()),
            payload,
        });
        Ok(self.entries.len() - 1)
    }

    /// Lazily index all supported media files inside `dir` using metadata only (O(N) stat, zero file reads).
    pub fn open_local_folder(&mut self, dir: &Path) -> Result<Vec<usize>, String> {
        let rd = std::fs::read_dir(dir).map_err(|e| format!("Folder read failed: {e}"))?;
        let mut found: Vec<(String, PathBuf, MediaKind, &'static str, usize)> = Vec::new();
        for entry in rd.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let Some((kind, fmt_lbl)) = classify_extension(&ext) else {
                continue;
            };
            let size = entry.metadata().ok().map(|m| m.len() as usize).unwrap_or(0);
            found.push((name.to_string(), path, kind, fmt_lbl, size));
        }
        if found.is_empty() {
            return Err("No supported media files found in folder".into());
        }
        found.sort_by_key(|a| a.0.to_lowercase());

        let mut added_indices = Vec::with_capacity(found.len());
        for (title, path, kind, fmt_lbl, file_size_bytes) in found {
            if let Some(existing_idx) = self
                .entries
                .iter()
                .position(|e| e.source_path.as_deref() == Some(path.as_path()))
            {
                added_indices.push(existing_idx);
                continue;
            }
            let id = format!("lazy-{}-{}", self.entries.len(), title);
            self.entries.push(MediaEntry {
                id,
                title,
                kind,
                file_size_bytes,
                source_path: Some(path.clone()),
                payload: MediaPayload::LazyFile {
                    path,
                    format_label: fmt_lbl.into(),
                },
            });
            added_indices.push(self.entries.len() - 1);
        }
        Ok(added_indices)
    }

    /// Materialize a `LazyFile` entry in place on demand.
    pub fn ensure_materialized(&mut self, entry_idx: usize) -> Result<(), String> {
        let lazy_path = match self.entries.get(entry_idx).map(|e| &e.payload) {
            Some(MediaPayload::LazyFile { path, .. }) => path.clone(),
            _ => return Ok(()),
        };
        let (kind, payload, size) = materialize_file_payload(&lazy_path)?;
        if let Some(entry) = self.entries.get_mut(entry_idx) {
            entry.kind = kind;
            entry.payload = payload;
            entry.file_size_bytes = size;
        }
        Ok(())
    }

    /// Resolve a frame (PDF page, Image, or Video frame) synchronously via the byte-budget LRU cache.
    pub fn render_or_cached(
        &mut self,
        entry_idx: usize,
        page_or_frame: usize,
        scale: f32,
        rotation_deg: u16,
    ) -> Result<(RgbaFrame, bool), String> {
        self.ensure_materialized(entry_idx)?;
        let entry = self
            .entries
            .get(entry_idx)
            .ok_or_else(|| "Invalid entry index".to_string())?
            .clone();

        let scale_pct = ((scale * 100.0).round() as u16).clamp(25, 400);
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
        MediaPayload::LazyFile { path, .. } => {
            let (_, payload, _) = materialize_file_payload(path)?;
            let tmp_entry = MediaEntry {
                payload,
                ..entry.clone()
            };
            return render_entry_uncached(&tmp_entry, page_or_frame, scale, rotation_deg);
        }
        MediaPayload::Pdf { parsed, .. } => {
            rasterize_pdf_page_from_parsed(parsed, page_or_frame, scale)?
        }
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
        MediaPayload::FfmpegVideo {
            path,
            width,
            height,
            fps,
            ffmpeg_available,
            ..
        } => {
            let ts = page_or_frame as f64 / fps.max(1.0);
            decode_ffmpeg_video_frame(path, ts, *width, *height, *ffmpeg_available)
        }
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
        assert!(blocks.iter().any(|b| b.kind == "table" && !b.cells.is_empty()));
        assert!(blocks.iter().any(|b| b.kind == "code"));
    }

    #[test]
    fn wave3b_ffprobe_parser_and_graceful_video_fallback_work() {
        let sample = "codec_type=video\ncodec_name=h264\nwidth=1920\nheight=1080\nr_frame_rate=24000/1001\ncodec_type=audio\ncodec_name=aac\nduration=42.5\n";
        let meta = parse_ffprobe_output(sample);
        assert_eq!(meta.width, 1920);
        assert_eq!(meta.height, 1080);
        assert!((meta.duration_secs - 42.5).abs() < 1e-3);
        assert!((meta.fps - 23.976).abs() < 0.05);
        assert!(meta.has_audio);
        assert_eq!(meta.codec_label, "H264");

        // Graceful fallback frame when ffmpeg_available == false
        let frame = decode_ffmpeg_video_frame(Path::new("nonexistent.mp4"), 0.0, 320, 180, false);
        assert_eq!((frame.width, frame.height), (320, 180));
        assert_eq!(frame.pixels.len(), 320 * 180 * 4);
    }
}
