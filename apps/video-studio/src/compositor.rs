//! Pure-Rust multi-track RGBA8 nonlinear video compositor & stereo PCM audio mixer.
//!
//! Renders `V1` (main video), `V2` (PiP / overlay), `T1` (vector lower-third title overlay via
//! `tiny-skia`), transitions (`Crossfade`, `WipeLeft`, `WipeUp`, `DipToBlack`), and real-time
//! color grading (`brightness`, `contrast`, `saturation`, `temperature`, `vignette`).

use std::collections::HashMap;
use std::time::Instant;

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
    let mut vu_l = 0.0_f32;
    let mut vu_r = 0.0_f32;

    // 1. Main video (track_id == 1 -> V1 Main) first, then V2 PiP (track_id == 0)
    let mut video_samples: Vec<_> = active
        .iter()
        .filter(|s| s.track_kind == TrackKind::Video)
        .collect();
    // Sort so higher track_id (V1=1) renders underneath lower track_id (V2=0)
    video_samples.sort_by_key(|a| std::cmp::Reverse(a.track_id));

    let mut layer_buf = vec![0u8; (width * height * 4) as usize];
    for sample in video_samples {
        let is_pip = sample.track_id == 0;
        if is_pip {
            // Render PiP into top-right 30% inset
            let pip_w = (width * 30 / 100).max(64);
            let pip_h = (height * 30 / 100).max(36);
            let mut pip_buf = vec![0u8; (pip_w * pip_h * 4) as usize];
            render_source_into(
                &sample.clip.source_id,
                sample.local_time_sec as f32,
                pip_w,
                pip_h,
                imported_images,
                &mut pip_buf,
            );
            apply_color_grade(&mut pip_buf, pip_w, pip_h, &sample.clip.grade);
            let ox = width.saturating_sub(pip_w + 18);
            let oy = 18u32;
            let alpha = sample.clip.opacity * sample.transition_progress;
            blit_inset_with_border(&mut canvas, width, height, &pip_buf, pip_w, pip_h, ox, oy, alpha);
        } else {
            render_source_into(
                &sample.clip.source_id,
                sample.local_time_sec as f32,
                width,
                height,
                imported_images,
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

    // 2. Title overlays (T1) drawn via tiny-skia vector banner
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
    for sample in active.iter().filter(|s| s.track_kind == TrackKind::Audio) {
        let t = sample.local_time_sec as f32;
        let base = if sample.clip.source_id == "audio_pulse" {
            (0.45 + 0.45 * (t * 6.0).sin().abs()) * sample.clip.volume
        } else {
            (0.35 + 0.40 * (t * 3.2).cos().abs()) * sample.clip.volume
        };
        vu_l = (vu_l + base).clamp(0.0, 1.0);
        vu_r = (vu_r + base * (0.9 + 0.1 * (t * 4.7).sin())).clamp(0.0, 1.0);
    }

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

fn render_source_into(
    source_id: &str,
    t: f32,
    w: u32,
    h: u32,
    imported_images: &HashMap<String, ImageSource>,
    out: &mut [u8],
) {
    if let Some(img) = imported_images.get(source_id) {
        // Nearest-neighbor fast blit from imported image
        for y in 0..h {
            let sy = (y * img.height / h.max(1)).min(img.height.saturating_sub(1));
            for x in 0..w {
                let sx = (x * img.width / w.max(1)).min(img.width.saturating_sub(1));
                let src = ((sy * img.width + sx) * 4) as usize;
                let dst = ((y * w + x) * 4) as usize;
                if src + 4 <= img.rgba.len() {
                    out[dst..dst + 4].copy_from_slice(&img.rgba[src..src + 4]);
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

/// Draw a vector lower-third title bar using `tiny-skia` over the RGBA8 frame.
fn draw_title_lower_third(canvas: &mut [u8], w: u32, h: u32, text: &str, alpha: f32) {
    if alpha <= 0.01 || text.is_empty() {
        return;
    }
    let bar_h = (h / 7).max(34);
    let bar_w = (w * 72 / 100).max(180);
    let Some(mut sk_pix) = SkPixmap::new(bar_w, bar_h) else {
        return;
    };

    let mut bg_paint = Paint::default();
    bg_paint.set_color(SkColor::from_rgba8(15, 23, 42, (220.0 * alpha) as u8));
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
        if dy >= h { continue; }
        for x in 0..bar_w {
            let dx = ox + x;
            if dx >= w { continue; }
            let si = ((y * bar_w + x) * 4) as usize;
            let di = ((dy * w + dx) * 4) as usize;
            let sa = sk_data[si + 3] as f32 / 255.0;
            let inv = 1.0 - sa;
            canvas[di] = (canvas[di] as f32 * inv + sk_data[si] as f32) as u8;
            canvas[di + 1] = (canvas[di + 1] as f32 * inv + sk_data[si + 1] as f32) as u8;
            canvas[di + 2] = (canvas[di + 2] as f32 * inv + sk_data[si + 2] as f32) as u8;
        }
    }

    // Crisp minimal 5x7 pixel-block indicator strip representing title text length
    let glyph_y = oy + bar_h / 2 - 3;
    for (ci, ch) in text.chars().take(42).enumerate() {
        if ch.is_whitespace() {
            continue;
        }
        let gx = ox + 16 + (ci as u32) * 8;
        if gx + 5 >= ox + bar_w {
            break;
        }
        for py in 0..6u32 {
            for px in 0..5u32 {
                let hash = ((ch as u32).wrapping_mul(31) + px * 7 + py * 13) % 5;
                if hash != 0 && glyph_y + py < h && gx + px < w {
                    let di = (((glyph_y + py) * w + (gx + px)) * 4) as usize;
                    canvas[di] = 241;
                    canvas[di + 1] = 245;
                    canvas[di + 2] = 249;
                }
            }
        }
    }
}

/// Synthesize a 44.1 kHz 16-bit Stereo PCM audio mixdown across all active `Audio` tracks.
pub fn render_audio_mix_stereo_i16(timeline: &TimelineState, sample_rate: u32) -> Vec<i16> {
    let dur = timeline.total_duration_sec().max(1.0);
    let total_samples = (dur * sample_rate as f64).round() as usize;
    let mut out = vec![0i16; total_samples * 2];

    let audio_clips: Vec<TimelineClip> = timeline
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Audio && !t.muted)
        .flat_map(|t| t.clips.iter().cloned())
        .collect();

    for i in 0..total_samples {
        let t = i as f64 / sample_rate as f64;
        let mut l = 0.0_f64;
        let mut r = 0.0_f64;
        for clip in &audio_clips {
            if clip.contains_time(t) {
                let local = t - clip.start_sec;
                let fade = (local / 0.15).min(1.0).min((clip.end_sec() - t) / 0.15).clamp(0.0, 1.0);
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
