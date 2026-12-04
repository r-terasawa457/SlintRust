//! Pure-Rust WAV PCM decoder, animated GIF proxy loader, optional FFmpeg/FFprobe video proxy
//! extractor, and thumbnail generators for Video Studio's Media Bin.

use std::io::Cursor;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::compositor::ImageSource;

#[derive(Debug, Clone)]
pub struct AudioSource {
    pub sample_rate: u32,
    pub stereo_samples: Vec<(f32, f32)>,
    pub duration_sec: f64,
    pub waveform_peaks: Vec<f32>,
}

impl AudioSource {
    pub fn sample_at(&self, time_sec: f64) -> (f32, f32) {
        if self.stereo_samples.is_empty() || time_sec < 0.0 {
            return (0.0, 0.0);
        }
        let idx = (time_sec * self.sample_rate as f64) as usize;
        if idx >= self.stereo_samples.len() {
            return (0.0, 0.0);
        }
        self.stereo_samples[idx]
    }
}

#[derive(Debug, Clone)]
pub struct VideoSource {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub duration_sec: f64,
    pub frames: Vec<ImageSource>,
}

impl VideoSource {
    pub fn frame_at(&self, local_time_sec: f64) -> Option<&ImageSource> {
        if self.frames.is_empty() {
            return None;
        }
        let idx = ((local_time_sec.max(0.0) * self.fps.max(1.0)).floor() as usize)
            % self.frames.len();
        self.frames.get(idx)
    }
}

/// Pure-Rust RIFF/WAVE decoder supporting PCM 8/16/24/32-bit int and IEEE Float 32-bit (mono/stereo).
pub fn decode_wav_bytes(bytes: &[u8]) -> Result<AudioSource, String> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("Not a valid RIFF/WAVE file".into());
    }
    let mut pos = 12usize;
    let mut audio_format = 0u16;
    let mut channels = 0u16;
    let mut sample_rate = 0u32;
    let mut bits_per_sample = 0u16;
    let mut data_slice: Option<&[u8]> = None;

    while pos + 8 <= bytes.len() {
        let chunk_id = &bytes[pos..pos + 4];
        let chunk_size = u32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        let payload_start = pos + 8;
        let payload_end = (payload_start + chunk_size).min(bytes.len());
        let payload = &bytes[payload_start..payload_end];

        if chunk_id == b"fmt " && payload.len() >= 16 {
            audio_format = u16::from_le_bytes([payload[0], payload[1]]);
            channels = u16::from_le_bytes([payload[2], payload[3]]);
            sample_rate = u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
            bits_per_sample = u16::from_le_bytes([payload[14], payload[15]]);
        } else if chunk_id == b"data" {
            data_slice = Some(payload);
        }

        pos = payload_start + chunk_size + (chunk_size % 2);
    }

    let data = data_slice.ok_or_else(|| "WAV missing data chunk".to_string())?;
    if channels == 0 || sample_rate == 0 {
        return Err("WAV missing valid fmt chunk".into());
    }
    if audio_format != 1 && audio_format != 3 {
        return Err(format!("Unsupported WAV format tag: {audio_format}"));
    }

    let bytes_per_sample = (bits_per_sample / 8) as usize;
    if !matches!(bytes_per_sample, 1..=4) {
        return Err(format!("Unsupported WAV bit depth: {bits_per_sample}"));
    }
    let frame_stride = bytes_per_sample * channels as usize;
    let frame_count = data.len() / frame_stride.max(1);
    let mut stereo = Vec::with_capacity(frame_count);

    let read_sample = |slice: &[u8]| -> f32 {
        match (audio_format, bytes_per_sample) {
            (1, 1) => ((slice[0] as f32) - 128.0) / 128.0,
            (1, 2) => i16::from_le_bytes([slice[0], slice[1]]) as f32 / 32768.0,
            (1, 3) => {
                let sign = if slice[2] & 0x80 != 0 { 0xFF } else { 0x00 };
                let v = i32::from_le_bytes([slice[0], slice[1], slice[2], sign]);
                v as f32 / 8_388_608.0
            }
            (1, 4) => {
                i32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]) as f32
                    / 2_147_483_648.0
            }
            (3, 4) => f32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]).clamp(-1.0, 1.0),
            _ => 0.0,
        }
    };

    for i in 0..frame_count {
        let base = i * frame_stride;
        let l = read_sample(&data[base..base + bytes_per_sample]);
        let r = if channels >= 2 {
            read_sample(&data[base + bytes_per_sample..base + 2 * bytes_per_sample])
        } else {
            l
        };
        stereo.push((l.clamp(-1.0, 1.0), r.clamp(-1.0, 1.0)));
    }

    let duration_sec = (frame_count as f64 / sample_rate as f64).max(0.25);
    let waveform_peaks = compute_waveform_peaks(&stereo, 32);
    Ok(AudioSource {
        sample_rate,
        stereo_samples: stereo,
        duration_sec,
        waveform_peaks,
    })
}

pub fn compute_waveform_peaks(stereo: &[(f32, f32)], bars: usize) -> Vec<f32> {
    if stereo.is_empty() || bars == 0 {
        return vec![0.15; bars.max(1)];
    }
    let chunk = (stereo.len() / bars).max(1);
    (0..bars)
        .map(|i| {
            let start = (i * chunk).min(stereo.len());
            let end = ((i + 1) * chunk).min(stereo.len());
            let peak = stereo[start..end]
                .iter()
                .map(|(l, r)| l.abs().max(r.abs()))
                .fold(0.0_f32, f32::max);
            peak.clamp(0.08, 1.0)
        })
        .collect()
}

/// Decode an animated GIF into a multi-frame [`VideoSource`] with proper DisposalMethod handling.
pub fn decode_gif_video(bytes: &[u8]) -> Result<VideoSource, String> {
    let mut opts = gif::DecodeOptions::new();
    opts.set_color_output(gif::ColorOutput::RGBA);
    let mut decoder = opts
        .read_info(Cursor::new(bytes))
        .map_err(|e| format!("GIF decode error: {e}"))?;
    let w = decoder.width() as u32;
    let h = decoder.height() as u32;
    let mut canvas = vec![0u8; (w * h * 4) as usize];
    let mut prev_canvas = canvas.clone();
    let mut frames = Vec::new();
    let mut total_delay_ms = 0u64;

    while let Some(frame) = decoder
        .read_next_frame()
        .map_err(|e| format!("GIF frame error: {e}"))?
    {
        if frames.len() >= 180 {
            break;
        }
        if frame.dispose == gif::DisposalMethod::Previous {
            prev_canvas.copy_from_slice(&canvas);
        }
        let fx = frame.left as u32;
        let fy = frame.top as u32;
        let fw = frame.width as u32;
        let fh = frame.height as u32;
        for row in 0..fh {
            for col in 0..fw {
                let dst_x = fx + col;
                let dst_y = fy + row;
                if dst_x < w && dst_y < h {
                    let si = ((row * fw + col) * 4) as usize;
                    let di = ((dst_y * w + dst_x) * 4) as usize;
                    if frame.buffer[si + 3] > 0 {
                        canvas[di..di + 4].copy_from_slice(&frame.buffer[si..si + 4]);
                    }
                }
            }
        }
        frames.push(ImageSource {
            width: w,
            height: h,
            rgba: canvas.clone(),
        });
        total_delay_ms += (frame.delay.max(2) as u64) * 10;

        match frame.dispose {
            gif::DisposalMethod::Background => {
                for row in 0..fh {
                    for col in 0..fw {
                        let dst_x = fx + col;
                        let dst_y = fy + row;
                        if dst_x < w && dst_y < h {
                            let di = ((dst_y * w + dst_x) * 4) as usize;
                            canvas[di..di + 4].copy_from_slice(&[0, 0, 0, 0]);
                        }
                    }
                }
            }
            gif::DisposalMethod::Previous => {
                canvas.copy_from_slice(&prev_canvas);
            }
            _ => {}
        }
    }
    if frames.is_empty() {
        return Err("GIF contained no frames".into());
    }
    let duration_sec = (total_delay_ms as f64 / 1000.0).max(0.5);
    let fps = (frames.len() as f64 / duration_sec).clamp(1.0, 60.0);
    Ok(VideoSource {
        width: w,
        height: h,
        fps,
        duration_sec,
        frames,
    })
}

/// Probe and extract a lightweight 320x180 RGBA proxy sequence from a real video file via FFmpeg.
/// Returns a clear error string if `ffmpeg` / `ffprobe` is not installed.
pub fn decode_video_proxy_via_ffmpeg(path: &Path) -> Result<VideoSource, String> {
    let probe = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height,r_frame_rate:format=duration",
            "-of",
            "default=noprint_wrappers=1:nokey=0",
        ])
        .arg(path)
        .output()
        .map_err(|e| format!("ffprobe unavailable: {e}"))?;
    if !probe.status.success() {
        return Err("ffprobe failed to inspect video".into());
    }
    let stdout = String::from_utf8_lossy(&probe.stdout);
    let (duration_sec, fps) = parse_probe_duration_fps(&stdout);

    const PW: u32 = 320;
    const PH: u32 = 180;
    let proxy_fps = fps.clamp(1.0, 15.0);
    let max_frames = 90usize;

    let out = Command::new("ffmpeg")
        .arg("-v")
        .arg("error")
        .arg("-i")
        .arg(path)
        .arg("-vf")
        .arg(format!("fps={proxy_fps:.2},scale={PW}:{PH}"))
        .arg("-frames:v")
        .arg(max_frames.to_string())
        .arg("-f")
        .arg("rawvideo")
        .arg("-pix_fmt")
        .arg("rgba")
        .arg("pipe:1")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("ffmpeg unavailable: {e}"))?;

    if !out.status.success() {
        return Err("ffmpeg failed to decode proxy frames".into());
    }
    let frame_bytes = (PW * PH * 4) as usize;
    let count = out.stdout.len() / frame_bytes;
    if count == 0 {
        return Err("ffmpeg produced 0 proxy frames".into());
    }
    let mut frames = Vec::with_capacity(count);
    for i in 0..count {
        let slice = &out.stdout[i * frame_bytes..(i + 1) * frame_bytes];
        frames.push(ImageSource {
            width: PW,
            height: PH,
            rgba: slice.to_vec(),
        });
    }
    Ok(VideoSource {
        width: PW,
        height: PH,
        fps: proxy_fps,
        duration_sec: duration_sec.max(count as f64 / proxy_fps),
        frames,
    })
}

pub fn parse_probe_duration_fps(stdout: &str) -> (f64, f64) {
    let mut dur = 4.0_f64;
    let mut fps = 30.0_f64;
    for line in stdout.lines() {
        if let Some(v) = line.strip_prefix("duration=")
            && let Ok(parsed) = v.trim().parse::<f64>()
            && parsed.is_finite()
            && parsed > 0.0
        {
            dur = parsed;
        } else if let Some(v) = line.strip_prefix("r_frame_rate=") {
            if let Some((num, den)) = v.trim().split_once('/') {
                if let (Ok(n), Ok(d)) = (num.parse::<f64>(), den.parse::<f64>())
                    && d > 0.0
                    && n > 0.0
                {
                    fps = n / d;
                }
            } else if let Ok(f) = v.trim().parse::<f64>()
                && f > 0.0
            {
                fps = f;
            }
        }
    }
    (dur, fps)
}

/// Downscale an RGBA [`ImageSource`] to a crisp thumbnail for the Media Bin.
pub fn make_rgba_thumbnail(src: &ImageSource, tw: u32, th: u32) -> ImageSource {
    let mut out = vec![0u8; (tw * th * 4) as usize];
    let sw = src.width.max(1);
    let sh = src.height.max(1);
    for y in 0..th {
        let sy = ((y as u64 * sh as u64) / th.max(1) as u64).min(sh as u64 - 1) as u32;
        for x in 0..tw {
            let sx = ((x as u64 * sw as u64) / tw.max(1) as u64).min(sw as u64 - 1) as u32;
            let si = ((sy * sw + sx) * 4) as usize;
            let di = ((y * tw + x) * 4) as usize;
            if si + 4 <= src.rgba.len() {
                out[di..di + 4].copy_from_slice(&src.rgba[si..si + 4]);
            }
        }
    }
    ImageSource {
        width: tw,
        height: th,
        rgba: out,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_pcm16_wav_and_computes_waveform_peaks() {
        // Minimal 16-bit stereo 8000 Hz WAV with 800 samples (0.1s -> clamped min 0.25s)
        let samples = 800usize;
        let data_bytes = (samples * 4) as u32;
        let mut wav = Vec::with_capacity(44 + data_bytes as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&2u16.to_le_bytes()); // stereo
        wav.extend_from_slice(&8000u32.to_le_bytes());
        wav.extend_from_slice(&(8000u32 * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_bytes.to_le_bytes());
        for i in 0..samples {
            let s = ((i as f32 * 0.2).sin() * 16000.0) as i16;
            wav.extend_from_slice(&s.to_le_bytes());
            wav.extend_from_slice(&(-s).to_le_bytes());
        }

        let audio = decode_wav_bytes(&wav).expect("valid wav should decode");
        assert_eq!(audio.sample_rate, 8000);
        assert_eq!(audio.stereo_samples.len(), samples);
        assert_eq!(audio.waveform_peaks.len(), 32);
        assert!(audio.waveform_peaks.iter().any(|&p| p > 0.3));
    }

    #[test]
    fn parses_ffprobe_duration_and_rational_fps() {
        let out = "width=1920\nheight=1080\nr_frame_rate=30000/1001\nduration=12.500\n";
        let (dur, fps) = parse_probe_duration_fps(out);
        assert!((dur - 12.5).abs() < 1e-3);
        assert!((fps - 29.97).abs() < 0.05);
    }
}
