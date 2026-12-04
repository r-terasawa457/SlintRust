//! Pure-Rust background media exporters (Animated GIF, PNG Sequence, Stereo 16-bit WAV)
//! plus real host `ffmpeg` CLI raw-RGBA pipe exporter (`export_mp4_via_ffmpeg`) for H.264 MP4.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ui_kit::timeline_state::{TimelineState, TrackKind};

use crate::compositor::{
    ImageSource, compose_frame_with_media, render_audio_mix_stereo_i16_range,
};
use crate::media_io::{AudioSource, VideoSource};

#[derive(Debug, Clone)]
pub struct FfmpegBridge {
    pub available: bool,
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
        Self {
            available,
            status_label,
        }
    }
}

/// Export the timeline to a real animated GIF (`gif 0.14`) with progress, cancellation & cleanup.
#[allow(clippy::too_many_arguments)]
pub fn export_animated_gif<F>(
    timeline: &TimelineState,
    imported: &HashMap<String, ImageSource>,
    out_path: &Path,
    width: u16,
    height: u16,
    fps: u16,
    cancel: &Arc<AtomicBool>,
    on_progress: F,
) -> Result<usize, String>
where
    F: FnMut(f32, usize, usize),
{
    export_animated_gif_range(
        timeline,
        imported,
        &HashMap::new(),
        &HashMap::new(),
        None,
        out_path,
        width,
        height,
        fps,
        cancel,
        on_progress,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn export_animated_gif_range<F>(
    timeline: &TimelineState,
    imported: &HashMap<String, ImageSource>,
    imported_videos: &HashMap<String, VideoSource>,
    imported_audios: &HashMap<String, AudioSource>,
    range: Option<(f64, f64)>,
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
    let (start_sec, end_sec) = range.unwrap_or((0.0, timeline.total_duration_sec().max(1.0)));
    let dur = (end_sec - start_sec).max(0.25);
    let total_frames = ((dur * fps.max(1) as f64).round() as usize).max(1);
    let file = File::create(out_path).map_err(|e| format!("GIF create error: {e}"))?;
    let mut encoder = gif::Encoder::new(file, width, height, &[]).map_err(|e| {
        let _ = fs::remove_file(out_path);
        format!("GIF init error: {e}")
    })?;
    encoder.set_repeat(gif::Repeat::Infinite).map_err(|e| {
        let _ = fs::remove_file(out_path);
        format!("GIF repeat error: {e}")
    })?;
    let delay_cs = (100 / fps.max(1)).max(2);

    let mut written = 0usize;
    for i in 0..total_frames {
        if cancel.load(Ordering::SeqCst) {
            drop(encoder);
            let _ = fs::remove_file(out_path);
            return Err("Render cancelled by user".into());
        }
        let t = start_sec + i as f64 / fps.max(1) as f64;
        let mut composed = compose_frame_with_media(
            timeline,
            t,
            width as u32,
            height as u32,
            imported,
            imported_videos,
            imported_audios,
        );
        let mut frame = gif::Frame::from_rgba_speed(width, height, &mut composed.rgba, 18);
        frame.delay = delay_cs;
        if let Err(e) = encoder.write_frame(&frame) {
            drop(encoder);
            let _ = fs::remove_file(out_path);
            return Err(format!("GIF frame write error: {e}"));
        }
        written += 1;
        on_progress(written as f32 / total_frames as f32, written, total_frames);
    }
    Ok(written)
}

/// Export the timeline as a numbered PNG frame sequence (`frame_0001.png`, ...).
/// Pass `max_frames == 0` for no artificial frame cap (exports full timeline duration).
#[allow(clippy::too_many_arguments, dead_code)]
pub fn export_png_sequence<F>(
    timeline: &TimelineState,
    imported: &HashMap<String, ImageSource>,
    out_dir: &Path,
    width: u32,
    height: u32,
    fps: u16,
    max_frames: usize,
    cancel: &Arc<AtomicBool>,
    on_progress: F,
) -> Result<usize, String>
where
    F: FnMut(f32, usize, usize),
{
    export_png_sequence_range(
        timeline,
        imported,
        &HashMap::new(),
        &HashMap::new(),
        None,
        out_dir,
        width,
        height,
        fps,
        max_frames,
        cancel,
        on_progress,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn export_png_sequence_range<F>(
    timeline: &TimelineState,
    imported: &HashMap<String, ImageSource>,
    imported_videos: &HashMap<String, VideoSource>,
    imported_audios: &HashMap<String, AudioSource>,
    range: Option<(f64, f64)>,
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
    let (start_sec, end_sec) = range.unwrap_or((0.0, timeline.total_duration_sec().max(1.0)));
    let dur = (end_sec - start_sec).max(0.25);
    let raw_frames = ((dur * fps.max(1) as f64).round() as usize).max(1);
    let total_frames = if max_frames == 0 {
        raw_frames
    } else {
        raw_frames.min(max_frames)
    };

    let mut written = 0usize;
    for i in 0..total_frames {
        if cancel.load(Ordering::SeqCst) {
            return Err("Render cancelled by user".into());
        }
        let t = start_sec + i as f64 / fps.max(1) as f64;
        let composed = compose_frame_with_media(
            timeline,
            t,
            width,
            height,
            imported,
            imported_videos,
            imported_audios,
        );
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

/// Export the timeline to MP4 (H.264 + AAC) by piping raw RGBA8 frames directly into `ffmpeg`.
#[allow(clippy::too_many_arguments, dead_code)]
pub fn export_mp4_via_ffmpeg<F>(
    timeline: &TimelineState,
    imported: &HashMap<String, ImageSource>,
    out_path: &Path,
    width: u32,
    height: u32,
    fps: u16,
    cancel: &Arc<AtomicBool>,
    on_progress: F,
) -> Result<usize, String>
where
    F: FnMut(f32, usize, usize),
{
    export_mp4_via_ffmpeg_range(
        timeline,
        imported,
        &HashMap::new(),
        &HashMap::new(),
        None,
        out_path,
        width,
        height,
        fps,
        cancel,
        on_progress,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn export_mp4_via_ffmpeg_range<F>(
    timeline: &TimelineState,
    imported: &HashMap<String, ImageSource>,
    imported_videos: &HashMap<String, VideoSource>,
    imported_audios: &HashMap<String, AudioSource>,
    range: Option<(f64, f64)>,
    out_path: &Path,
    width: u32,
    height: u32,
    fps: u16,
    cancel: &Arc<AtomicBool>,
    mut on_progress: F,
) -> Result<usize, String>
where
    F: FnMut(f32, usize, usize),
{
    // Ensure even dimensions required by yuv420p / libx264
    let enc_w = (width.max(16) / 2) * 2;
    let enc_h = (height.max(16) / 2) * 2;
    let fps_clamped = fps.clamp(1, 60);
    let (start_sec, end_sec) = range.unwrap_or((0.0, timeline.total_duration_sec().max(1.0)));
    let dur = (end_sec - start_sec).max(0.25);
    let total_frames = ((dur * fps_clamped as f64).round() as usize).max(1);

    let has_audio = timeline
        .tracks
        .iter()
        .any(|t| t.kind == TrackKind::Audio && timeline.is_track_active(t.id) && !t.clips.is_empty());
    let tmp_wav = if has_audio {
        let p = std::env::temp_dir().join(format!(
            "slintrust_vs_audio_{}.wav",
            std::process::id()
        ));
        export_wav_mixdown_range(
            timeline,
            imported_audios,
            Some((start_sec, end_sec)),
            &p,
            44_100,
            cancel,
            |_, _, _| {},
        )?;
        Some(p)
    } else {
        None
    };

    let mut cmd = Command::new("ffmpeg");
    cmd.arg("-y")
        .arg("-f")
        .arg("rawvideo")
        .arg("-pix_fmt")
        .arg("rgba")
        .arg("-s")
        .arg(format!("{enc_w}x{enc_h}"))
        .arg("-r")
        .arg(fps_clamped.to_string())
        .arg("-i")
        .arg("pipe:0");
    if let Some(ref wav) = tmp_wav {
        cmd.arg("-i").arg(wav).arg("-c:a").arg("aac").arg("-shortest");
    }
    cmd.arg("-c:v")
        .arg("libx264")
        .arg("-pix_fmt")
        .arg("yuv420p")
        .arg("-movflags")
        .arg("+faststart")
        .arg(out_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| {
        if let Some(ref w) = tmp_wav {
            let _ = fs::remove_file(w);
        }
        format!("Failed to launch ffmpeg: {e}")
    })?;

    let mut stdin = child.stdin.take().ok_or_else(|| {
        if let Some(ref w) = tmp_wav {
            let _ = fs::remove_file(w);
        }
        "Failed to open ffmpeg stdin pipe".to_string()
    })?;

    let mut written = 0usize;
    let mut cancelled = false;
    let mut write_err: Option<String> = None;

    for i in 0..total_frames {
        if cancel.load(Ordering::SeqCst) {
            cancelled = true;
            break;
        }
        let t = start_sec + i as f64 / fps_clamped as f64;
        let composed = compose_frame_with_media(
            timeline,
            t,
            enc_w,
            enc_h,
            imported,
            imported_videos,
            imported_audios,
        );
        if let Err(e) = stdin.write_all(&composed.rgba) {
            write_err = Some(format!("FFmpeg pipe write error: {e}"));
            break;
        }
        written += 1;
        on_progress(written as f32 / total_frames as f32, written, total_frames);
    }
    drop(stdin);

    if cancelled {
        let _ = child.kill();
        let _ = child.wait();
        if let Some(ref w) = tmp_wav {
            let _ = fs::remove_file(w);
        }
        let _ = fs::remove_file(out_path);
        return Err("Render cancelled by user".into());
    }

    let output = child.wait_with_output().map_err(|e| {
        if let Some(ref w) = tmp_wav {
            let _ = fs::remove_file(w);
        }
        let _ = fs::remove_file(out_path);
        format!("FFmpeg wait error: {e}")
    })?;

    if let Some(ref w) = tmp_wav {
        let _ = fs::remove_file(w);
    }

    if let Some(err) = write_err {
        let _ = fs::remove_file(out_path);
        return Err(err);
    }

    if !output.status.success() {
        let _ = fs::remove_file(out_path);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let tail: String = stderr.lines().rev().take(2).collect::<Vec<_>>().join(" | ");
        return Err(format!("FFmpeg exited with {}: {tail}", output.status));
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
    export_wav_mixdown_with_progress(timeline, out_path, sample_rate, cancel, |_, _, _| {})
}

/// Export Stereo WAV with progress updates and cancellation cleanup.
#[allow(dead_code)]
pub fn export_wav_mixdown_with_progress<F>(
    timeline: &TimelineState,
    out_path: &Path,
    sample_rate: u32,
    cancel: &Arc<AtomicBool>,
    on_progress: F,
) -> Result<usize, String>
where
    F: FnMut(f32, usize, usize),
{
    export_wav_mixdown_range(
        timeline,
        &HashMap::new(),
        None,
        out_path,
        sample_rate,
        cancel,
        on_progress,
    )
}

/// Export Stereo WAV over `[start_sec, end_sec]` with imported WAV mixing & progress updates.
pub fn export_wav_mixdown_range<F>(
    timeline: &TimelineState,
    imported_audios: &HashMap<String, AudioSource>,
    range: Option<(f64, f64)>,
    out_path: &Path,
    sample_rate: u32,
    cancel: &Arc<AtomicBool>,
    mut on_progress: F,
) -> Result<usize, String>
where
    F: FnMut(f32, usize, usize),
{
    if cancel.load(Ordering::SeqCst) {
        return Err("Render cancelled by user".into());
    }
    let (start_sec, end_sec) = range.unwrap_or((0.0, timeline.total_duration_sec().max(1.0)));
    let samples =
        render_audio_mix_stereo_i16_range(timeline, start_sec, end_sec, sample_rate, imported_audios);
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

    let chunk_size = 16_384;
    let total_chunks = samples.len().div_ceil(chunk_size).max(1);
    for (ci, chunk) in samples.chunks(chunk_size).enumerate() {
        if cancel.load(Ordering::SeqCst) {
            drop(w);
            let _ = fs::remove_file(out_path);
            return Err("Render cancelled by user".into());
        }
        for s in chunk {
            if let Err(e) = w.write_all(&s.to_le_bytes()) {
                drop(w);
                let _ = fs::remove_file(out_path);
                return Err(e.to_string());
            }
        }
        on_progress((ci + 1) as f32 / total_chunks as f32, ci + 1, total_chunks);
    }
    w.flush().map_err(|e| e.to_string())?;
    Ok(samples.len() / 2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compositor::build_sample_timeline;

    #[test]
    fn gif_and_wav_exporters_write_valid_files_and_cleanup_on_cancel() {
        let mut tl = build_sample_timeline();
        // Trim timeline short for fast test
        tl.tracks.iter_mut().for_each(|t| t.clips.truncate(1));
        for tr in &mut tl.tracks {
            for c in &mut tr.clips {
                c.start_sec = 0.0;
                c.duration_sec = 0.5;
            }
        }
        let imported = HashMap::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let dir = std::env::temp_dir().join(format!("slintrust_vs_exp_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);

        let gif_path = dir.join("out.gif");
        let frames = export_animated_gif(&tl, &imported, &gif_path, 160, 90, 4, &cancel, |_, _, _| {})
            .expect("gif export");
        assert!(frames >= 2);
        assert!(fs::read(&gif_path).unwrap().starts_with(b"GIF89a"));

        let wav_path = dir.join("out.wav");
        let samples = export_wav_mixdown(&tl, &wav_path, 22_050, &cancel).expect("wav export");
        assert!(samples > 1000);
        assert!(fs::read(&wav_path).unwrap().starts_with(b"RIFF"));

        // Cancellation cleans up partial output file
        let cancel_now = Arc::new(AtomicBool::new(true));
        let cancel_gif = dir.join("cancelled.gif");
        let err = export_animated_gif(&tl, &imported, &cancel_gif, 160, 90, 4, &cancel_now, |_, _, _| {});
        assert!(err.is_err());
        assert!(!cancel_gif.exists(), "cancelled GIF file must be removed");

        let _ = fs::remove_dir_all(&dir);
    }
}
