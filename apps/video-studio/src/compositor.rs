//! Pure-Rust multi-track RGBA8 nonlinear video compositor & stereo PCM audio mixer.
//!
//! Renders `V1` (main video), `V2` (PiP / overlay), `T1` (vector lower-third title overlay via
//! `tiny-skia`), transitions (`Crossfade`, `WipeLeft`, `WipeUp`, `DipToBlack`), and real-time
//! color grading (`brightness`, `contrast`, `saturation`, `temperature`, `vignette`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use ab_glyph::{Font, FontVec, PxScale, ScaleFont, point};
use tiny_skia::{Color as SkColor, Paint, Pixmap as SkPixmap, Rect as SkRect, Transform};
use ui_kit::timeline_state::{
    ColorGrade, GradePreset, TimelineClip, TimelineState, TrackKind, TransitionKind,
};

/// Decoded still image source that can be placed onto a video track.
#[derive(Debug, Clone)]
pub struct ImageSource {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Composed output frame with render timing and instantaneous stereo VU levels.
#[derive(Debug, Clone)]
pub struct ComposedFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub render_ms: f64,
    pub vu_left: f32,
    pub vu_right: f32,
}

/// Build a rich default multi-track NLE project (V2, V1, T1, A1) ready to scrub & export.
pub fn build_sample_timeline() -> TimelineState {
    let mut tl = TimelineState::new(30.0);
    let v2 = tl.add_track("V2 Overlay", TrackKind::Video);
    let v1 = tl.add_track("V1 Main", TrackKind::Video);
    let t1 = tl.add_track("T1 Titles", TrackKind::Overlay);
    let a1 = tl.add_track("A1 Audio", TrackKind::Audio);

    let c1 = tl
        .add_clip(TimelineClip {
            id: 0,
            track_id: v1,
            label: "01 Cyber Grid Intro".into(),
            source_id: "scene_cyber".into(),
            start_sec: 0.0,
            duration_sec: 4.5,
            source_offset_sec: 0.0,
            color_hex: "#2563eb".into(),
            transition_in: TransitionKind::DipToBlack,
            transition_dur_sec: 0.8,
            grade: ColorGrade::from_preset(GradePreset::Cinematic),
            overlay_text: String::new(),
            opacity: 1.0,
            volume: 1.0,
            waveform_peaks: Vec::new(),
        })
        .unwrap();

    tl.add_clip(TimelineClip {
        id: 0,
        track_id: v1,
        label: "02 Sunset Wave".into(),
        source_id: "scene_sunset".into(),
        start_sec: 4.5,
        duration_sec: 4.5,
        source_offset_sec: 0.0,
        color_hex: "#ea580c".into(),
        transition_in: TransitionKind::WipeLeft,
        transition_dur_sec: 0.9,
        grade: ColorGrade::from_preset(GradePreset::Warm),
        overlay_text: String::new(),
        opacity: 1.0,
        volume: 1.0,
        waveform_peaks: Vec::new(),
    });

    tl.add_clip(TimelineClip {
        id: 0,
        track_id: v1,
        label: "03 Aurora Pulse".into(),
        source_id: "scene_aurora".into(),
        start_sec: 9.0,
        duration_sec: 4.0,
        source_offset_sec: 0.0,
        color_hex: "#059669".into(),
        transition_in: TransitionKind::Crossfade,
        transition_dur_sec: 1.0,
        grade: ColorGrade::default(),
        overlay_text: String::new(),
        opacity: 1.0,
        volume: 1.0,
        waveform_peaks: Vec::new(),
    });

    // V2 Picture-in-Picture telemetry overlay
    tl.add_clip(TimelineClip {
        id: 0,
        track_id: v2,
        label: "PiP Scope Overlay".into(),
        source_id: "scene_pip".into(),
        start_sec: 2.0,
        duration_sec: 6.0,
        source_offset_sec: 0.0,
        color_hex: "#7c3aed".into(),
        transition_in: TransitionKind::Crossfade,
        transition_dur_sec: 0.6,
        grade: ColorGrade::default(),
        overlay_text: String::new(),
        opacity: 0.88,
        volume: 0.0,
        waveform_peaks: Vec::new(),
    });

    // T1 Titles
    tl.add_clip(TimelineClip {
        id: 0,
        track_id: t1,
        label: "Title: SlintRust NLE".into(),
        source_id: "title".into(),
        start_sec: 0.6,
        duration_sec: 3.6,
        source_offset_sec: 0.0,
        color_hex: "#0891b2".into(),
        transition_in: TransitionKind::WipeUp,
        transition_dur_sec: 0.5,
        grade: ColorGrade::default(),
        overlay_text: "SLINTRUST VIDEO STUDIO // PURE-RUST 60 FPS".into(),
        opacity: 0.95,
        volume: 0.0,
        waveform_peaks: Vec::new(),
    });

    tl.add_clip(TimelineClip {
        id: 0,
        track_id: t1,
        label: "Lower-Third: Color Grade".into(),
        source_id: "title".into(),
        start_sec: 5.0,
        duration_sec: 4.0,
        source_offset_sec: 0.0,
        color_hex: "#0891b2".into(),
        transition_in: TransitionKind::Crossfade,
        transition_dur_sec: 0.5,
        grade: ColorGrade::default(),
        overlay_text: "REALTIME RGBA8 + WGPU 30 COLOR GRADING".into(),
        opacity: 0.95,
        volume: 0.0,
        waveform_peaks: Vec::new(),
    });

    // A1 Audio clips with synthesized waveform peaks
    tl.add_clip(TimelineClip {
        id: 0,
        track_id: a1,
        label: "Synth Bed (220Hz + 330Hz)".into(),
        source_id: "audio_pad".into(),
        start_sec: 0.0,
        duration_sec: 7.5,
        source_offset_sec: 0.0,
        color_hex: "#16a34a".into(),
        transition_in: TransitionKind::None,
        transition_dur_sec: 0.0,
        grade: ColorGrade::default(),
        overlay_text: String::new(),
        opacity: 1.0,
        volume: 0.78,
        waveform_peaks: generate_waveform_peaks("audio_pad", 32),
    });

    tl.add_clip(TimelineClip {
        id: 0,
        track_id: a1,
        label: "Outro Pulse (440Hz)".into(),
        source_id: "audio_pulse".into(),
        start_sec: 7.5,
        duration_sec: 5.5,
        source_offset_sec: 0.0,
        color_hex: "#15803d".into(),
        transition_in: TransitionKind::None,
        transition_dur_sec: 0.0,
        grade: ColorGrade::default(),
        overlay_text: String::new(),
        opacity: 1.0,
        volume: 0.82,
        waveform_peaks: generate_waveform_peaks("audio_pulse", 24),
    });

    tl.selected_clip_id = Some(c1);
    tl.playhead_sec = 1.6;
    tl
}

pub fn generate_waveform_peaks(source_id: &str, bars: usize) -> Vec<f32> {
    (0..bars)
        .map(|i| {
            let x = i as f32 / bars.max(1) as f32;
            let env = (x * std::f32::consts::PI).sin().powf(0.45);
            let mod_v = if source_id == "audio_pulse" {
                0.55 + 0.42 * (x * 26.0).sin().abs()
            } else {
                0.45 + 0.48 * ((x * 14.0).sin() * (x * 7.0).cos()).abs()
            };
            (env * mod_v).clamp(0.12, 1.0)
        })
        .collect()
}

/// Compose a single RGBA8 frame at `time_sec` from the active tracks of `timeline`.
pub fn compose_frame(
    timeline: &TimelineState,
    time_sec: f64,
    width: u32,
    height: u32,
    imported_images: &HashMap<String, ImageSource>,
) -> ComposedFrame {
    static EMPTY_VIDEOS: std::sync::OnceLock<HashMap<String, crate::media_io::VideoSource>> =
        std::sync::OnceLock::new();
    static EMPTY_AUDIOS: std::sync::OnceLock<HashMap<String, crate::media_io::AudioSource>> =
        std::sync::OnceLock::new();
    compose_frame_with_media(
        timeline,
        time_sec,
        width,
        height,
        imported_images,
        EMPTY_VIDEOS.get_or_init(HashMap::new),
        EMPTY_AUDIOS.get_or_init(HashMap::new),
    )
}

/// Compose a single RGBA8 frame using imported images, multi-frame video/GIF proxies, and WAV audio.
pub fn compose_frame_with_media(
    timeline: &TimelineState,
    time_sec: f64,
    width: u32,
    height: u32,
    imported_images: &HashMap<String, ImageSource>,
    imported_videos: &HashMap<String, crate::media_io::VideoSource>,
    imported_audios: &HashMap<String, crate::media_io::AudioSource>,
) -> ComposedFrame {
    let t0 = Instant::now();
    let mut canvas = vec![0u8; (width * height * 4) as usize];
    // Dark cinema background
    for px in canvas.as_chunks_mut::<4>().0 {
        px[0] = 10;
        px[1] = 14;
        px[2] = 22;
        px[3] = 255;
    }

    let active = timeline.active_clips_at(time_sec);

    // 1. Dynamic video layering: bottom-most (highest track_id) active Video track renders full-frame,
    //    and any higher Video tracks (smaller track_id) render as PiP insets (no hardcoded track_id 0..3).
    let mut video_samples: Vec<_> = active
        .iter()
        .filter(|s| s.track_kind == TrackKind::Video)
        .collect();
    video_samples.sort_by_key(|a| std::cmp::Reverse(a.track_id));
    let base_video_track_id = timeline
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Video && timeline.is_track_active(t.id))
        .map(|t| t.id)
        .max();

    let mut layer_buf = vec![0u8; (width * height * 4) as usize];
    let mut pip_index = 0u32;
    for sample in video_samples {
        let is_pip = base_video_track_id.is_some_and(|base_id| sample.track_id < base_id);
        if is_pip {
            // Render PiP into top-right 30% inset (staggered if multiple PiP tracks exist)
            let pip_w = (width * 30 / 100).max(64);
            let pip_h = (height * 30 / 100).max(36);
            let mut pip_buf = vec![0u8; (pip_w * pip_h * 4) as usize];
            render_source_into(
                &sample.clip.source_id,
                sample.local_time_sec as f32,
                pip_w,
                pip_h,
                imported_images,
                imported_videos,
                &mut pip_buf,
            );
            apply_color_grade(&mut pip_buf, pip_w, pip_h, &sample.clip.grade);
            let ox = width.saturating_sub(pip_w + 18);
            let oy = 18u32 + pip_index * (pip_h + 12).min(height.saturating_sub(pip_h + 18));
            pip_index += 1;
            let alpha = sample.clip.opacity * sample.transition_progress;
            blit_inset_with_border(&mut canvas, width, height, &pip_buf, pip_w, pip_h, ox, oy, alpha);
        } else {
            render_source_into(
                &sample.clip.source_id,
                sample.local_time_sec as f32,
                width,
                height,
                imported_images,
                imported_videos,
                &mut layer_buf,
            );
            apply_color_grade(&mut layer_buf, width, height, &sample.clip.grade);
            composite_with_transition(
                &mut canvas,
                &layer_buf,
                width,
                height,
                sample.clip.transition_in,
                sample.transition_progress,
                sample.clip.opacity,
            );
        }
    }

    // 2. Title overlays drawn via tiny-skia vector banner + ab_glyph text
    for sample in active.iter().filter(|s| s.track_kind == TrackKind::Overlay) {
        draw_title_lower_third(
            &mut canvas,
            width,
            height,
            &sample.clip.overlay_text,
            sample.clip.opacity * sample.transition_progress,
        );
    }

    // 3. Instantaneous Audio VU levels
    let (vu_l, vu_r) = compute_audio_vu_with_media(timeline, time_sec, imported_audios);

    let render_ms = t0.elapsed().as_secs_f64() * 1000.0;
    ComposedFrame {
        width,
        height,
        rgba: canvas,
        render_ms,
        vu_left: vu_l,
        vu_right: vu_r,
    }
}

/// Lightweight audio VU computation used by both CPU compositor and WGPU preview mode
/// (avoids running full CPU frame synthesis when WGPU shader rendering is active).
#[allow(dead_code)]
pub fn compute_audio_vu(timeline: &TimelineState, time_sec: f64) -> (f32, f32) {
    static EMPTY_AUDIOS: std::sync::OnceLock<HashMap<String, crate::media_io::AudioSource>> =
        std::sync::OnceLock::new();
    compute_audio_vu_with_media(timeline, time_sec, EMPTY_AUDIOS.get_or_init(HashMap::new))
}

pub fn compute_audio_vu_with_media(
    timeline: &TimelineState,
    time_sec: f64,
    imported_audios: &HashMap<String, crate::media_io::AudioSource>,
) -> (f32, f32) {
    let active = timeline.active_clips_at(time_sec);
    let mut vu_l = 0.0_f32;
    let mut vu_r = 0.0_f32;
    for sample in active.iter().filter(|s| s.track_kind == TrackKind::Audio) {
        if let Some(audio) = imported_audios.get(&sample.clip.source_id) {
            let (sl, sr) = audio.sample_at(sample.local_time_sec);
            vu_l = (vu_l + sl.abs() * sample.clip.volume).clamp(0.0, 1.0);
            vu_r = (vu_r + sr.abs() * sample.clip.volume).clamp(0.0, 1.0);
            continue;
        }
        let t = sample.local_time_sec as f32;
        let base = if sample.clip.source_id == "audio_pulse" {
            (0.45 + 0.45 * (t * 6.0).sin().abs()) * sample.clip.volume
        } else {
            (0.35 + 0.40 * (t * 3.2).cos().abs()) * sample.clip.volume
        };
        vu_l = (vu_l + base).clamp(0.0, 1.0);
        vu_r = (vu_r + base * (0.9 + 0.1 * (t * 4.7).sin())).clamp(0.0, 1.0);
    }
    (vu_l, vu_r)
}

fn render_source_into(
    source_id: &str,
    t: f32,
    w: u32,
    h: u32,
    imported_images: &HashMap<String, ImageSource>,
    imported_videos: &HashMap<String, crate::media_io::VideoSource>,
    out: &mut [u8],
) {
    let frame_img = imported_videos
        .get(source_id)
        .and_then(|v| v.frame_at(t as f64))
        .or_else(|| imported_images.get(source_id));
    if let Some(img) = frame_img {
        // Aspect-ratio-preserving letterbox contain with bilinear sampling.
        for px in out.as_chunks_mut::<4>().0 {
            px[0] = 10;
            px[1] = 14;
            px[2] = 22;
            px[3] = 255;
        }
        if img.width == 0 || img.height == 0 || w == 0 || h == 0 {
            return;
        }
        let scale = (w as f32 / img.width as f32).min(h as f32 / img.height as f32);
        let draw_w = ((img.width as f32 * scale).round() as u32).clamp(1, w);
        let draw_h = ((img.height as f32 * scale).round() as u32).clamp(1, h);
        let ox = (w - draw_w) / 2;
        let oy = (h - draw_h) / 2;
        let sw = img.width as usize;
        let sh = img.height as usize;

        for y in 0..draw_h {
            let fy = ((y as f32 + 0.5) / draw_h as f32 * img.height as f32 - 0.5)
                .clamp(0.0, (img.height.saturating_sub(1)) as f32);
            let y0 = fy.floor() as usize;
            let y1 = (y0 + 1).min(sh - 1);
            let wy = fy - y0 as f32;
            for x in 0..draw_w {
                let fx = ((x as f32 + 0.5) / draw_w as f32 * img.width as f32 - 0.5)
                    .clamp(0.0, (img.width.saturating_sub(1)) as f32);
                let x0 = fx.floor() as usize;
                let x1 = (x0 + 1).min(sw - 1);
                let wx = fx - x0 as f32;

                let i00 = (y0 * sw + x0) * 4;
                let i10 = (y0 * sw + x1) * 4;
                let i01 = (y1 * sw + x0) * 4;
                let i11 = (y1 * sw + x1) * 4;
                let dst = (((oy + y) * w + (ox + x)) * 4) as usize;
                if i11 + 4 <= img.rgba.len() && dst + 4 <= out.len() {
                    for c in 0..4 {
                        let top = img.rgba[i00 + c] as f32 * (1.0 - wx)
                            + img.rgba[i10 + c] as f32 * wx;
                        let bot = img.rgba[i01 + c] as f32 * (1.0 - wx)
                            + img.rgba[i11 + c] as f32 * wx;
                        out[dst + c] = (top * (1.0 - wy) + bot * wy).clamp(0.0, 255.0) as u8;
                    }
                }
            }
        }
        return;
    }

    let fw_inv = 1.0 / w.max(1) as f32;
    let fh_inv = 1.0 / h.max(1) as f32;

    match source_id {
        "scene_sunset" => {
            for y in 0..h {
                let fy = y as f32 * fh_inv;
                let wave = 0.54 + 0.06 * (fy * 8.0 + t * 2.4).sin();
                for x in 0..w {
                    let fx = x as f32 * fw_inv;
                    let idx = ((y * w + x) * 4) as usize;
                    let sun_dx = fx - (0.5 + 0.14 * (t * 0.7).sin());
                    let sun_dy = fy - 0.36;
                    let sun = (-(sun_dx * sun_dx + sun_dy * sun_dy) * 28.0).exp();
                    let r = (195.0 * (1.0 - fy) + 60.0 * wave + 95.0 * sun).clamp(0.0, 255.0) as u8;
                    let g = (75.0 * (1.0 - fy) + 52.0 * fx + 120.0 * sun).clamp(0.0, 255.0) as u8;
                    let b = (92.0 * fy + 45.0 * (1.0 - fx) + 40.0 * sun).clamp(0.0, 255.0) as u8;
                    out[idx] = r;
                    out[idx + 1] = g;
                    out[idx + 2] = b;
                    out[idx + 3] = 255;
                }
            }
        }
        "scene_aurora" => {
            for y in 0..h {
                let fy = y as f32 * fh_inv;
                for x in 0..w {
                    let fx = x as f32 * fw_inv;
                    let idx = ((y * w + x) * 4) as usize;
                    let ribbon = (fx * 9.0 - t * 2.2 + (fy * 4.0).sin()).sin();
                    let band = (-(fy - (0.42 + 0.16 * ribbon)).powi(2) * 32.0).exp();
                    let r = (14.0 + 48.0 * band + 22.0 * fx).clamp(0.0, 255.0) as u8;
                    let g = (24.0 + 210.0 * band + 35.0 * (1.0 - fy)).clamp(0.0, 255.0) as u8;
                    let b = (42.0 + 165.0 * band + 70.0 * fy).clamp(0.0, 255.0) as u8;
                    out[idx] = r;
                    out[idx + 1] = g;
                    out[idx + 2] = b;
                    out[idx + 3] = 255;
                }
            }
        }
        "scene_pip" => {
            for y in 0..h {
                let fy = y as f32 * fh_inv;
                for x in 0..w {
                    let fx = x as f32 * fw_inv;
                    let idx = ((y * w + x) * 4) as usize;
                    let scope = 0.5 + 0.30 * (fx * 18.0 + t * 5.0).sin() * (fx * 5.0 - t).cos();
                    let dist = (fy - scope).abs();
                    let trace = (-dist * 26.0).exp();
                    out[idx] = (20.0 + 80.0 * trace).clamp(0.0, 255.0) as u8;
                    out[idx + 1] = (26.0 + 215.0 * trace).clamp(0.0, 255.0) as u8;
                    out[idx + 2] = (46.0 + 205.0 * trace).clamp(0.0, 255.0) as u8;
                    out[idx + 3] = 255;
                }
            }
        }
        _ => {
            // "scene_cyber": animated perspective grid + neon horizon
            for y in 0..h {
                let fy = y as f32 * fh_inv;
                for x in 0..w {
                    let fx = x as f32 * fw_inv;
                    let idx = ((y * w + x) * 4) as usize;
                    let gx = ((fx * 12.0 + t * 0.6).fract() - 0.5).abs();
                    let gy = ((fy * 8.0 + t * 1.1).fract() - 0.5).abs();
                    let grid = if gx > 0.46 || gy > 0.45 { 1.0_f32 } else { 0.0 };
                    let pulse = 0.5 + 0.5 * (t * 2.0 + fx * 6.0).sin();
                    let r = (18.0 + 38.0 * fx + 85.0 * grid * pulse).clamp(0.0, 255.0) as u8;
                    let g = (28.0 + 62.0 * (1.0 - fy) + 155.0 * grid).clamp(0.0, 255.0) as u8;
                    let b = (68.0 + 115.0 * (1.0 - fy * 0.6) + 185.0 * grid).clamp(0.0, 255.0) as u8;
                    out[idx] = r;
                    out[idx + 1] = g;
                    out[idx + 2] = b;
                    out[idx + 3] = 255;
                }
            }
        }
    }
}

/// Apply real-time per-pixel color grading (`brightness`, `contrast`, `saturation`, `temperature`, `vignette`).
pub fn apply_color_grade(buf: &mut [u8], w: u32, h: u32, grade: &ColorGrade) {
    let is_identity = grade.brightness.abs() < 1e-3
        && (grade.contrast - 1.0).abs() < 1e-3
        && (grade.saturation - 1.0).abs() < 1e-3
        && grade.temperature.abs() < 1e-3
        && grade.vignette < 1e-3;
    if is_identity {
        return;
    }

    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.5;
    let inv_r2 = 1.0 / (cx * cx + cy * cy).max(1.0);

    for y in 0..h {
        let dy = y as f32 - cy;
        let dy2 = dy * dy;
        for x in 0..w {
            let idx = ((y * w + x) * 4) as usize;
            let mut r = buf[idx] as f32 / 255.0;
            let mut g = buf[idx + 1] as f32 / 255.0;
            let mut b = buf[idx + 2] as f32 / 255.0;

            // Brightness + contrast
            r = (r + grade.brightness - 0.5) * grade.contrast + 0.5;
            g = (g + grade.brightness - 0.5) * grade.contrast + 0.5;
            b = (b + grade.brightness - 0.5) * grade.contrast + 0.5;

            // Saturation
            let luma = 0.299 * r + 0.587 * g + 0.114 * b;
            r = luma + (r - luma) * grade.saturation;
            g = luma + (g - luma) * grade.saturation;
            b = luma + (b - luma) * grade.saturation;

            // Temperature (warm shifts R+, B-; cool shifts B+, R-)
            r += grade.temperature * 0.12;
            b -= grade.temperature * 0.12;

            // Radial vignette
            if grade.vignette > 1e-3 {
                let dx = x as f32 - cx;
                let norm_d2 = (dx * dx + dy2) * inv_r2;
                let vig = (1.0 - norm_d2 * grade.vignette * 1.15).clamp(0.15, 1.0);
                r *= vig;
                g *= vig;
                b *= vig;
            }

            buf[idx] = (r.clamp(0.0, 1.0) * 255.0) as u8;
            buf[idx + 1] = (g.clamp(0.0, 1.0) * 255.0) as u8;
            buf[idx + 2] = (b.clamp(0.0, 1.0) * 255.0) as u8;
        }
    }
}

fn composite_with_transition(
    dst: &mut [u8],
    src: &[u8],
    w: u32,
    h: u32,
    kind: TransitionKind,
    progress: f32,
    opacity: f32,
) {
    let p = progress.clamp(0.0, 1.0);
    match kind {
        TransitionKind::None => {
            if opacity >= 0.999 {
                dst.copy_from_slice(src);
            } else {
                blend_full(dst, src, opacity);
            }
        }
        TransitionKind::Crossfade => {
            blend_full(dst, src, p * opacity);
        }
        TransitionKind::DipToBlack => {
            let gain = p * opacity;
            for (d, s) in dst
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(src.as_chunks::<4>().0.iter())
            {
                d[0] = (s[0] as f32 * gain) as u8;
                d[1] = (s[1] as f32 * gain) as u8;
                d[2] = (s[2] as f32 * gain) as u8;
                d[3] = 255;
            }
        }
        TransitionKind::WipeLeft => {
            let cut_x = (w as f32 * p) as u32;
            for y in 0..h {
                for x in 0..cut_x.min(w) {
                    let i = ((y * w + x) * 4) as usize;
                    dst[i..i + 4].copy_from_slice(&src[i..i + 4]);
                }
            }
        }
        TransitionKind::WipeUp => {
            let start_y = (h as f32 * (1.0 - p)) as u32;
            for y in start_y.min(h)..h {
                for x in 0..w {
                    let i = ((y * w + x) * 4) as usize;
                    dst[i..i + 4].copy_from_slice(&src[i..i + 4]);
                }
            }
        }
    }
}

fn blend_full(dst: &mut [u8], src: &[u8], alpha: f32) {
    let a = alpha.clamp(0.0, 1.0);
    let inv = 1.0 - a;
    for (d, s) in dst
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(src.as_chunks::<4>().0.iter())
    {
        d[0] = (d[0] as f32 * inv + s[0] as f32 * a) as u8;
        d[1] = (d[1] as f32 * inv + s[1] as f32 * a) as u8;
        d[2] = (d[2] as f32 * inv + s[2] as f32 * a) as u8;
        d[3] = 255;
    }
}

#[allow(clippy::too_many_arguments)]
fn blit_inset_with_border(
    dst: &mut [u8],
    dw: u32,
    dh: u32,
    src: &[u8],
    sw: u32,
    sh: u32,
    ox: u32,
    oy: u32,
    alpha: f32,
) {
    let a = alpha.clamp(0.0, 1.0);
    let inv = 1.0 - a;
    for y in 0..sh {
        let dy = oy + y;
        if dy >= dh {
            continue;
        }
        for x in 0..sw {
            let dx = ox + x;
            if dx >= dw {
                continue;
            }
            let di = ((dy * dw + dx) * 4) as usize;
            let is_border = x < 2 || y < 2 || x + 2 >= sw || y + 2 >= sh;
            if is_border {
                dst[di] = 56;
                dst[di + 1] = 189;
                dst[di + 2] = 248;
                dst[di + 3] = 255;
            } else {
                let si = ((y * sw + x) * 4) as usize;
                dst[di] = (dst[di] as f32 * inv + src[si] as f32 * a) as u8;
                dst[di + 1] = (dst[di + 1] as f32 * inv + src[si + 1] as f32 * a) as u8;
                dst[di + 2] = (dst[di + 2] as f32 * inv + src[si + 2] as f32 * a) as u8;
                dst[di + 3] = 255;
            }
        }
    }
}

struct CachedGlyph {
    min_x: i32,
    min_y: i32,
    width: usize,
    height: usize,
    advance: f32,
    alpha: Vec<u8>,
}

static TITLE_FONT: OnceLock<Option<FontVec>> = OnceLock::new();
static GLYPH_CACHE: OnceLock<Mutex<HashMap<(char, u16), CachedGlyph>>> = OnceLock::new();

fn load_title_font() -> Option<FontVec> {
    let preferred: &[&str] = &[
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
        "/usr/share/fonts/truetype/ipafont-gothic/ipag.ttf",
        "/usr/share/fonts/truetype/vlgothic/VL-Gothic-Regular.ttf",
        r"C:\Windows\Fonts\YuGothM.ttc",
        r"C:\Windows\Fonts\YuGothR.ttc",
        r"C:\Windows\Fonts\meiryo.ttc",
        r"C:\Windows\Fonts\msgothic.ttc",
        "/System/Library/Fonts/Hiragino Sans GB.ttc",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\arial.ttf",
    ];
    let mut fallback: Option<FontVec> = None;
    for p in preferred {
        let path = Path::new(p);
        if !path.is_file() {
            continue;
        }
        if let Ok(bytes) = std::fs::read(path)
            && let Ok(font) = FontVec::try_from_vec_and_index(bytes, 0)
        {
            if font.glyph_id('あ').0 != 0 {
                return Some(font);
            }
            if fallback.is_none() {
                fallback = Some(font);
            }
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
        if let Ok(bytes) = std::fs::read(path)
            && let Ok(font) = FontVec::try_from_vec_and_index(bytes, face.index)
        {
            if font.glyph_id('あ').0 != 0 {
                return Some(font);
            }
            if fallback.is_none() {
                fallback = Some(font);
            }
        }
    }
    fallback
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

fn title_font() -> Option<&'static FontVec> {
    TITLE_FONT.get_or_init(load_title_font).as_ref()
}

#[allow(clippy::too_many_arguments)]
fn blend_pixel(canvas: &mut [u8], w: u32, h: u32, x: i32, y: i32, r: u8, g: u8, b: u8, a: f32) {
    if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 || a <= 0.002 {
        return;
    }
    let di = ((y as u32 * w + x as u32) * 4) as usize;
    if di + 4 > canvas.len() {
        return;
    }
    let a = a.clamp(0.0, 1.0);
    let inv = 1.0 - a;
    canvas[di] = (canvas[di] as f32 * inv + r as f32 * a) as u8;
    canvas[di + 1] = (canvas[di + 1] as f32 * inv + g as f32 * a) as u8;
    canvas[di + 2] = (canvas[di + 2] as f32 * inv + b as f32 * a) as u8;
    canvas[di + 3] = 255;
}

/// Draw a vector lower-third title bar with real anti-aliased Japanese/Latin font rendering.
fn draw_title_lower_third(canvas: &mut [u8], w: u32, h: u32, text: &str, alpha: f32) {
    if alpha <= 0.01 || text.is_empty() {
        return;
    }
    let bar_h = (h / 7).max(36);
    let bar_w = (w * 78 / 100).max(200).min(w.saturating_sub(32));
    let Some(mut sk_pix) = SkPixmap::new(bar_w, bar_h) else {
        return;
    };

    let mut bg_paint = Paint::default();
    bg_paint.set_color(SkColor::from_rgba8(15, 23, 42, (224.0 * alpha) as u8));
    if let Some(r) = SkRect::from_xywh(0.0, 0.0, bar_w as f32, bar_h as f32) {
        sk_pix.fill_rect(r, &bg_paint, Transform::identity(), None);
    }

    let mut accent_paint = Paint::default();
    accent_paint.set_color(SkColor::from_rgba8(56, 189, 248, (255.0 * alpha) as u8));
    if let Some(r) = SkRect::from_xywh(0.0, 0.0, 6.0, bar_h as f32) {
        sk_pix.fill_rect(r, &accent_paint, Transform::identity(), None);
    }

    // Blit lower-third bar onto bottom-left of frame
    let ox = 20u32;
    let oy = h.saturating_sub(bar_h + 18);
    let sk_data = sk_pix.data();
    for y in 0..bar_h {
        let dy = oy + y;
        if dy >= h {
            continue;
        }
        for x in 0..bar_w {
            let dx = ox + x;
            if dx >= w {
                continue;
            }
            let si = ((y * bar_w + x) * 4) as usize;
            let di = ((dy * w + dx) * 4) as usize;
            let sa = sk_data[si + 3] as f32 / 255.0;
            let inv = 1.0 - sa;
            canvas[di] = (canvas[di] as f32 * inv + sk_data[si] as f32) as u8;
            canvas[di + 1] = (canvas[di + 1] as f32 * inv + sk_data[si + 1] as f32) as u8;
            canvas[di + 2] = (canvas[di + 2] as f32 * inv + sk_data[si + 2] as f32) as u8;
        }
    }

    // Render real anti-aliased glyphs with soft drop shadow using ab_glyph + glyph cache.
    let Some(font) = title_font() else {
        return;
    };
    let font_px = ((bar_h as f32) * 0.46).clamp(14.0, 44.0);
    let scale_key = (font_px * 2.0).round() as u16;
    let scaled = font.as_scaled(PxScale::from(font_px));
    let baseline_y = oy as f32 + (bar_h as f32 + scaled.ascent() + scaled.descent()) * 0.5;
    let max_x = (ox + bar_w).saturating_sub(14) as f32;
    let mut pen_x = (ox + 16) as f32;

    let cache_mutex = GLYPH_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut cache = cache_mutex.lock().unwrap_or_else(|e| e.into_inner());
    if cache.len() > 1024 {
        cache.clear();
    }

    for ch in text.chars() {
        if pen_x >= max_x {
            break;
        }
        let glyph_entry = cache.entry((ch, scale_key)).or_insert_with(|| {
            let gid = font.glyph_id(ch);
            let adv = scaled.h_advance(gid);
            let glyph = gid.with_scale_and_position(PxScale::from(font_px), point(0.0, 0.0));
            if let Some(outlined) = font.outline_glyph(glyph) {
                let bb = outlined.px_bounds();
                let gw = (bb.width().ceil() as usize).max(1);
                let gh = (bb.height().ceil() as usize).max(1);
                let mut alpha_buf = vec![0u8; gw * gh];
                outlined.draw(|gx, gy, cov| {
                    let idx = (gy as usize) * gw + (gx as usize);
                    if idx < alpha_buf.len() {
                        alpha_buf[idx] = (cov.clamp(0.0, 1.0) * 255.0) as u8;
                    }
                });
                CachedGlyph {
                    min_x: bb.min.x.floor() as i32,
                    min_y: bb.min.y.floor() as i32,
                    width: gw,
                    height: gh,
                    advance: adv,
                    alpha: alpha_buf,
                }
            } else {
                CachedGlyph {
                    min_x: 0,
                    min_y: 0,
                    width: 0,
                    height: 0,
                    advance: adv,
                    alpha: Vec::new(),
                }
            }
        });

        let gx0 = pen_x.round() as i32 + glyph_entry.min_x;
        let gy0 = baseline_y.round() as i32 + glyph_entry.min_y;
        for gy in 0..glyph_entry.height {
            for gx in 0..glyph_entry.width {
                let cov = glyph_entry.alpha[gy * glyph_entry.width + gx] as f32 / 255.0;
                if cov <= 0.01 {
                    continue;
                }
                let px = gx0 + gx as i32;
                let py = gy0 + gy as i32;
                if px >= (ox + bar_w) as i32 {
                    continue;
                }
                // Drop shadow
                blend_pixel(canvas, w, h, px + 1, py + 1, 2, 6, 23, cov * alpha * 0.65);
                // Crisp white text
                blend_pixel(canvas, w, h, px, py, 248, 250, 252, cov * alpha);
            }
        }
        pen_x += glyph_entry.advance;
    }
}

/// Synthesize a 44.1 kHz 16-bit Stereo PCM audio mixdown across all active `Audio` tracks.
#[allow(dead_code)]
pub fn render_audio_mix_stereo_i16(timeline: &TimelineState, sample_rate: u32) -> Vec<i16> {
    let dur = timeline.total_duration_sec().max(1.0);
    render_audio_mix_stereo_i16_range(timeline, 0.0, dur, sample_rate, &HashMap::new())
}

/// Synthesize Stereo PCM over `[start_sec, end_sec]` respecting Mute/Solo and imported WAV audio.
pub fn render_audio_mix_stereo_i16_range(
    timeline: &TimelineState,
    start_sec: f64,
    end_sec: f64,
    sample_rate: u32,
    imported_audios: &HashMap<String, crate::media_io::AudioSource>,
) -> Vec<i16> {
    let dur = (end_sec - start_sec).max(0.25);
    let total_samples = (dur * sample_rate as f64).round() as usize;
    let mut out = vec![0i16; total_samples * 2];

    let audio_clips: Vec<TimelineClip> = timeline
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Audio && timeline.is_track_active(t.id))
        .flat_map(|t| t.clips.iter().cloned())
        .collect();

    for i in 0..total_samples {
        let t = start_sec + i as f64 / sample_rate as f64;
        let mut l = 0.0_f64;
        let mut r = 0.0_f64;
        for clip in &audio_clips {
            if clip.contains_time(t) {
                let local = (t - clip.start_sec) + clip.source_offset_sec;
                let rel = t - clip.start_sec;
                let fade = (rel / 0.15)
                    .min(1.0)
                    .min((clip.end_sec() - t) / 0.15)
                    .clamp(0.0, 1.0);
                if let Some(audio) = imported_audios.get(&clip.source_id) {
                    let (sl, sr) = audio.sample_at(local);
                    let vol = clip.volume as f64 * fade;
                    l += sl as f64 * vol;
                    r += sr as f64 * vol;
                    continue;
                }
                let vol = clip.volume as f64 * fade * 0.25;
                let (s_l, s_r) = if clip.source_id == "audio_pulse" {
                    let f = 440.0;
                    let env = 0.5 + 0.5 * (local * 6.0).sin().abs();
                    (
                        (local * f * std::f64::consts::TAU).sin() * env,
                        (local * (f * 1.25) * std::f64::consts::TAU).sin() * env,
                    )
                } else {
                    (
                        (local * 220.0 * std::f64::consts::TAU).sin() * 0.6
                            + (local * 330.0 * std::f64::consts::TAU).sin() * 0.4,
                        (local * 220.0 * std::f64::consts::TAU).sin() * 0.5
                            + (local * 277.18 * std::f64::consts::TAU).sin() * 0.5,
                    )
                };
                l += s_l * vol;
                r += s_r * vol;
            }
        }
        out[i * 2] = (l.clamp(-1.0, 1.0) * i16::MAX as f64) as i16;
        out[i * 2 + 1] = (r.clamp(-1.0, 1.0) * i16::MAX as f64) as i16;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_timeline_composes_non_empty_frame_and_stereo_audio() {
        let tl = build_sample_timeline();
        let frame = compose_frame(&tl, 2.5, 320, 180, &HashMap::new());
        assert_eq!(frame.rgba.len(), 320 * 180 * 4);
        assert!(frame.vu_left > 0.05);

        let pcm = render_audio_mix_stereo_i16(&tl, 8000);
        assert!(pcm.len() > 8000 * 2);
        assert!(pcm.iter().any(|&s| s.abs() > 100));
    }
}
