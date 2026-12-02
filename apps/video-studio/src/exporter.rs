//! Pure-Rust background media exporters (Animated GIF, PNG Sequence, Stereo 16-bit WAV)
//! plus optional host `ffmpeg` CLI bridge (`FfmpegBridge`) for H.264 MP4 export.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ui_kit::timeline_state::TimelineState;

use crate::compositor::{ImageSource, compose_frame, render_audio_mix_stereo_i16};

#[derive(Debug, Clone)]
pub struct FfmpegBridge {
    pub status_label: String,
}

impl FfmpegBridge {
    pub fn detect() -> Self {
        let available = Command::new("ffmpeg")
            .arg("-version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        let status_label = if available {
            "FFmpeg CLI ready (MP4 H.264 enabled)".into()
        } else {
            "Pure-Rust export (GIF / PNG / WAV; ffmpeg not on PATH)".into()
        };
        Self { status_label }
    }
}

/// Export the timeline to a real animated GIF (`gif 0.14`) with progress & cancellation.
#[allow(clippy::too_many_arguments)]
pub fn export_animated_gif<F>(
    timeline: &TimelineState,
    imported: &HashMap<String, ImageSource>,
    out_path: &Path,
    width: u16,
    height: u16,
    fps: u16,
    cancel: &Arc<AtomicBool>,
    mut on_progress: F,
) -> Result<usize, String>
where
    F: FnMut(f32, usize, usize),
{
    let dur = timeline.total_duration_sec().max(1.0);
    let total_frames = ((dur * fps as f64).round() as usize).clamp(1, 240);
    let file = File::create(out_path).map_err(|e| format!("GIF create error: {e}"))?;
    let mut encoder =
        gif::Encoder::new(file, width, height, &[]).map_err(|e| format!("GIF init error: {e}"))?;
    encoder
        .set_repeat(gif::Repeat::Infinite)
        .map_err(|e| format!("GIF repeat error: {e}"))?;
    let delay_cs = (100 / fps.max(1)).max(2);

    let mut written = 0usize;
    for i in 0..total_frames {
        if cancel.load(Ordering::SeqCst) {
            return Err("Render cancelled by user".into());
        }
        let t = i as f64 / fps.max(1) as f64;
        let mut composed = compose_frame(timeline, t, width as u32, height as u32, imported);
        let mut frame = gif::Frame::from_rgba_speed(width, height, &mut composed.rgba, 18);
        frame.delay = delay_cs;
        encoder
            .write_frame(&frame)
            .map_err(|e| format!("GIF frame write error: {e}"))?;
        written += 1;
        on_progress(written as f32 / total_frames as f32, written, total_frames);
    }
    Ok(written)
}

/// Export the timeline as a numbered PNG frame sequence (`frame_0001.png`, ...).
#[allow(clippy::too_many_arguments)]
pub fn export_png_sequence<F>(
    timeline: &TimelineState,
    imported: &HashMap<String, ImageSource>,
    out_dir: &Path,
    width: u32,
    height: u32,
    fps: u16,
    max_frames: usize,
    cancel: &Arc<AtomicBool>,
    mut on_progress: F,
) -> Result<usize, String>
where
    F: FnMut(f32, usize, usize),
{
    fs::create_dir_all(out_dir).map_err(|e| format!("Dir create error: {e}"))?;
    let dur = timeline.total_duration_sec().max(1.0);
    let total_frames = ((dur * fps as f64).round() as usize).clamp(1, max_frames);

    let mut written = 0usize;
    for i in 0..total_frames {
        if cancel.load(Ordering::SeqCst) {
            return Err("Render cancelled by user".into());
        }
        let t = i as f64 / fps.max(1) as f64;
        let composed = compose_frame(timeline, t, width, height, imported);
        let path = out_dir.join(format!("frame_{:04}.png", i + 1));
        let file = File::create(&path).map_err(|e| format!("PNG create error: {e}"))?;
        let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| format!("PNG header error: {e}"))?;
        writer
            .write_image_data(&composed.rgba)
            .map_err(|e| format!("PNG write error: {e}"))?;
        written += 1;
        on_progress(written as f32 / total_frames as f32, written, total_frames);
    }
    Ok(written)
}

/// Export the mixed `Audio` tracks as a standard 16-bit Stereo RIFF/WAVE `.wav` file (pure Rust).
pub fn export_wav_mixdown(
    timeline: &TimelineState,
    out_path: &Path,
    sample_rate: u32,
    cancel: &Arc<AtomicBool>,
) -> Result<usize, String> {
    if cancel.load(Ordering::SeqCst) {
        return Err("Render cancelled by user".into());
    }
    let samples = render_audio_mix_stereo_i16(timeline, sample_rate);
    if cancel.load(Ordering::SeqCst) {
        return Err("Render cancelled by user".into());
    }
    let data_bytes = (samples.len() * 2) as u32;
    let file = File::create(out_path).map_err(|e| format!("WAV create error: {e}"))?;
    let mut w = BufWriter::new(file);

    // RIFF header
    w.write_all(b"RIFF").map_err(|e| e.to_string())?;
    w.write_all(&(36 + data_bytes).to_le_bytes())
        .map_err(|e| e.to_string())?;
    w.write_all(b"WAVE").map_err(|e| e.to_string())?;

    // fmt chunk
    w.write_all(b"fmt ").map_err(|e| e.to_string())?;
    w.write_all(&16u32.to_le_bytes()).map_err(|e| e.to_string())?;
    w.write_all(&1u16.to_le_bytes()).map_err(|e| e.to_string())?; // PCM
    w.write_all(&2u16.to_le_bytes()).map_err(|e| e.to_string())?; // Stereo
    w.write_all(&sample_rate.to_le_bytes())
        .map_err(|e| e.to_string())?;
    let byte_rate = sample_rate * 2 * 2;
    w.write_all(&byte_rate.to_le_bytes())
        .map_err(|e| e.to_string())?;
    w.write_all(&4u16.to_le_bytes()).map_err(|e| e.to_string())?; // block align
    w.write_all(&16u16.to_le_bytes()).map_err(|e| e.to_string())?; // bits per sample

    // data chunk
    w.write_all(b"data").map_err(|e| e.to_string())?;
    w.write_all(&data_bytes.to_le_bytes())
        .map_err(|e| e.to_string())?;
    for s in &samples {
        w.write_all(&s.to_le_bytes()).map_err(|e| e.to_string())?;
    }
    w.flush().map_err(|e| e.to_string())?;
    Ok(samples.len() / 2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compositor::build_sample_timeline;

    #[test]
    fn pure_rust_gif_and_wav_exporters_produce_valid_files() {
        let mut tl = build_sample_timeline();
        // Shorten timeline to 1s for fast unit test
        for tr in &mut tl.tracks {
            tr.clips.truncate(1);
            if let Some(c) = tr.clips.first_mut() {
                c.start_sec = 0.0;
                c.duration_sec = 1.0;
            }
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let gif_path = std::env::temp_dir().join(format!("slintrust_vid_test_{}.gif", std::process::id()));
        let frames = export_animated_gif(&tl, &HashMap::new(), &gif_path, 160, 90, 6, &cancel, |_, _, _| {})
            .expect("gif export should succeed");
        assert!(frames >= 6);
        let gif_bytes = fs::read(&gif_path).unwrap();
        assert!(gif_bytes.starts_with(b"GIF89a"));
        let _ = fs::remove_file(&gif_path);

        let wav_path = std::env::temp_dir().join(format!("slintrust_vid_test_{}.wav", std::process::id()));
        let sample_frames = export_wav_mixdown(&tl, &wav_path, 16_000, &cancel).expect("wav export should succeed");
        assert_eq!(sample_frames, 16_000);
        let wav_bytes = fs::read(&wav_path).unwrap();
        assert!(wav_bytes.starts_with(b"RIFF"));
        let _ = fs::remove_file(&wav_path);
    }
}
