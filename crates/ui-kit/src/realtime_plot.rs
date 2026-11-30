//! Pure-Rust high-frequency 2D realtime chart rasterizer producing RGBA8 pixel buffers
//! ready for zero-copy-style upload into `slint::SharedPixelBuffer<slint::Rgba8Pixel>`.
//!
//! Designed for 60 FPS telemetry, CPU/memory monitors, waveforms, and live logs across
//! every Slint renderer (FemtoVG, WGPU, Skia, Software) with a single Slint `Image` node.

use std::collections::VecDeque;

#[derive(Debug, Clone)]
pub struct PlotSeriesConfig {
    pub name: String,
    pub unit: String,
    pub color: [u8; 4],
}

impl PlotSeriesConfig {
    pub fn new(name: impl Into<String>, unit: impl Into<String>, color: [u8; 4]) -> Self {
        Self {
            name: name.into(),
            unit: unit.into(),
            color,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlotSampleInfo {
    pub index: usize,
    pub total_samples: usize,
    pub values: Vec<(String, f32, String)>,
}

pub struct RealtimePlotEngine {
    series: Vec<PlotSeriesConfig>,
    buffers: Vec<VecDeque<f32>>,
    capacity: usize,
    fixed_range: Option<(f32, f32)>,
}

impl RealtimePlotEngine {
    pub fn new(series: Vec<PlotSeriesConfig>, capacity: usize) -> Self {
        let cap = capacity.max(8);
        let buffers = (0..series.len())
            .map(|_| VecDeque::with_capacity(cap))
            .collect();
        Self {
            series,
            buffers,
            capacity: cap,
            fixed_range: None,
        }
    }

    pub fn with_fixed_range(mut self, min_val: f32, max_val: f32) -> Self {
        if min_val.is_finite() && max_val.is_finite() && max_val > min_val {
            self.fixed_range = Some((min_val, max_val));
        }
        self
    }

    pub fn series_configs(&self) -> &[PlotSeriesConfig] {
        &self.series
    }

    pub fn sample_count(&self) -> usize {
        self.buffers.first().map(VecDeque::len).unwrap_or(0)
    }

    pub fn clear(&mut self) {
        for buf in &mut self.buffers {
            buf.clear();
        }
    }

    pub fn push_frame(&mut self, values: &[f32]) {
        for (idx, buf) in self.buffers.iter_mut().enumerate() {
            let v = values.get(idx).copied().unwrap_or(0.0);
            let sanitized = if v.is_finite() { v } else { 0.0 };
            if buf.len() >= self.capacity {
                buf.pop_front();
            }
            buf.push_back(sanitized);
        }
    }

    pub fn latest_values(&self) -> Vec<f32> {
        self.buffers
            .iter()
            .map(|b| b.back().copied().unwrap_or(0.0))
            .collect()
    }

    /// Map a normalized horizontal hover coordinate (`0.0..=1.0`) back to the nearest sample.
    pub fn inspect_at_ratio(&self, x_ratio: f32) -> Option<PlotSampleInfo> {
        let count = self.sample_count();
        if count == 0 || !x_ratio.is_finite() {
            return None;
        }
        let clamped = x_ratio.clamp(0.0, 1.0);
        let index = if count == 1 {
            0
        } else {
            ((clamped * (count - 1) as f32).round() as usize).min(count - 1)
        };
        let values = self
            .series
            .iter()
            .zip(self.buffers.iter())
            .map(|(cfg, buf)| {
                let v = buf.get(index).copied().unwrap_or(0.0);
                (cfg.name.clone(), v, cfg.unit.clone())
            })
            .collect();
        Some(PlotSampleInfo {
            index,
            total_samples: count,
            values,
        })
    }

    /// Rasterize all series into an RGBA8 pixel buffer of size `width * height * 4`.
    pub fn render_rgba(
        &self,
        width: u32,
        height: u32,
        dark_mode: bool,
        hover_x_ratio: Option<f32>,
    ) -> Vec<u8> {
        let w = width.max(2) as usize;
        let h = height.max(2) as usize;
        let bg = if dark_mode {
            [22, 26, 34, 255]
        } else {
            [248, 250, 252, 255]
        };
        let grid_color = if dark_mode {
            [45, 53, 68, 255]
        } else {
            [226, 232, 240, 255]
        };
        let crosshair_color = if dark_mode {
            [148, 163, 184, 190]
        } else {
            [71, 85, 105, 190]
        };

        let mut pixels = vec![0u8; w * h * 4];
        for px in pixels.as_chunks_mut::<4>().0 {
            *px = bg;
        }
        let mut canvas = CanvasBuf {
            pixels: &mut pixels,
            w,
            h,
        };

        // Draw 4 horizontal and 6 vertical subtle grid lines
        for step in 1..4 {
            let y = (h * step) / 4;
            for x in 0..w {
                canvas.blend(x as i32, y as i32, grid_color, 1.0);
            }
        }
        for step in 1..6 {
            let x = (w * step) / 6;
            for y in 0..h {
                canvas.blend(x as i32, y as i32, grid_color, 1.0);
            }
        }

        let count = self.sample_count();
        if count < 2 {
            return pixels;
        }

        let (y_min, y_max) = self.compute_y_range();
        let y_span = (y_max - y_min).max(1e-4);
        let pad_top = 10.0_f32;
        let pad_bottom = 10.0_f32;
        let usable_h = (h as f32 - pad_top - pad_bottom).max(1.0);
        let denom_x = (count - 1) as f32;

        // Render each series: translucent area fill first, then crisp AA stroke
        for (series_idx, buf) in self.buffers.iter().enumerate() {
            let color = self.series[series_idx].color;
            let fill_color = [color[0], color[1], color[2], if dark_mode { 42 } else { 34 }];

            // Area fill per column
            for x in 0..w {
                let t = (x as f32 / (w - 1) as f32) * denom_x;
                let i0 = (t.floor() as usize).min(count - 1);
                let i1 = (i0 + 1).min(count - 1);
                let frac = t - i0 as f32;
                let v0 = buf[i0];
                let v1 = buf[i1];
                let val = v0 + (v1 - v0) * frac;
                let norm = ((val - y_min) / y_span).clamp(0.0, 1.0);
                let py = (pad_top + (1.0 - norm) * usable_h).round() as usize;
                let bottom = h.saturating_sub(1);
                for y in py.min(bottom)..=bottom {
                    canvas.blend(x as i32, y as i32, fill_color, 1.0);
                }
            }

            // Anti-aliased line segments
            for i in 0..(count - 1) {
                let x0 = (i as f32 / denom_x) * (w - 1) as f32;
                let x1 = ((i + 1) as f32 / denom_x) * (w - 1) as f32;
                let n0 = ((buf[i] - y_min) / y_span).clamp(0.0, 1.0);
                let n1 = ((buf[i + 1] - y_min) / y_span).clamp(0.0, 1.0);
                let y0 = pad_top + (1.0 - n0) * usable_h;
                let y1 = pad_top + (1.0 - n1) * usable_h;
                canvas.draw_aa_line((x0, y0), (x1, y1), color);
            }
        }

        // Optional hover crosshair + highlight dots
        if let Some(ratio) = hover_x_ratio.filter(|r| r.is_finite() && (0.0..=1.0).contains(r)) {
            let hx = (ratio * (w - 1) as f32).round() as i32;
            for y in 0..h {
                if y % 3 != 0 {
                    canvas.blend(hx, y as i32, crosshair_color, 1.0);
                }
            }
            let sample_idx = ((ratio * denom_x).round() as usize).min(count - 1);
            for (series_idx, buf) in self.buffers.iter().enumerate() {
                let norm = ((buf[sample_idx] - y_min) / y_span).clamp(0.0, 1.0);
                let cy = (pad_top + (1.0 - norm) * usable_h).round() as i32;
                let color = self.series[series_idx].color;
                canvas.draw_filled_circle(hx, cy, 4, color);
            }
        }

        pixels
    }

    fn compute_y_range(&self) -> (f32, f32) {
        if let Some(fixed) = self.fixed_range {
            return fixed;
        }
        let mut min_v = f32::INFINITY;
        let mut max_v = f32::NEG_INFINITY;
        for buf in &self.buffers {
            for &v in buf {
                if v < min_v {
                    min_v = v;
                }
                if v > max_v {
                    max_v = v;
                }
            }
        }
        if !min_v.is_finite() || !max_v.is_finite() {
            return (0.0, 100.0);
        }
        if (max_v - min_v).abs() < 1e-3 {
            return (min_v - 1.0, max_v + 1.0);
        }
        let pad = (max_v - min_v) * 0.1;
        ((min_v - pad).max(0.0), max_v + pad)
    }
}

struct CanvasBuf<'a> {
    pixels: &'a mut [u8],
    w: usize,
    h: usize,
}

impl CanvasBuf<'_> {
    fn blend(&mut self, x: i32, y: i32, color: [u8; 4], coverage: f32) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let alpha = (color[3] as f32 / 255.0) * coverage.clamp(0.0, 1.0);
        if alpha <= 0.001 {
            return;
        }
        let idx = (y as usize * self.w + x as usize) * 4;
        let inv = 1.0 - alpha;
        self.pixels[idx] = (color[0] as f32 * alpha + self.pixels[idx] as f32 * inv).round() as u8;
        self.pixels[idx + 1] =
            (color[1] as f32 * alpha + self.pixels[idx + 1] as f32 * inv).round() as u8;
        self.pixels[idx + 2] =
            (color[2] as f32 * alpha + self.pixels[idx + 2] as f32 * inv).round() as u8;
        self.pixels[idx + 3] = 255;
    }

    fn draw_aa_line(&mut self, p0: (f32, f32), p1: (f32, f32), color: [u8; 4]) {
        let (mut x0, mut y0) = p0;
        let (mut x1, mut y1) = p1;
        let steep = (y1 - y0).abs() > (x1 - x0).abs();
        if steep {
            std::mem::swap(&mut x0, &mut y0);
            std::mem::swap(&mut x1, &mut y1);
        }
        if x0 > x1 {
            std::mem::swap(&mut x0, &mut x1);
            std::mem::swap(&mut y0, &mut y1);
        }

        let dx = x1 - x0;
        let dy = y1 - y0;
        let gradient = if dx.abs() < 1e-4 { 0.0 } else { dy / dx };

        let x_start = x0.round() as i32;
        let x_end = x1.round() as i32;
        let mut intery = y0 + gradient * (x_start as f32 - x0);

        for x in x_start..=x_end {
            let iy = intery.floor() as i32;
            let frac = intery - iy as f32;
            if steep {
                self.blend(iy, x, color, 1.0 - frac);
                self.blend(iy + 1, x, color, frac);
                self.blend(iy - 1, x, color, 0.35 * (1.0 - frac));
            } else {
                self.blend(x, iy, color, 1.0 - frac);
                self.blend(x, iy + 1, color, frac);
                self.blend(x, iy - 1, color, 0.35 * (1.0 - frac));
            }
            intery += gradient;
        }
    }

    fn draw_filled_circle(&mut self, cx: i32, cy: i32, radius: i32, color: [u8; 4]) {
        let r2 = radius * radius;
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                if dx * dx + dy * dy <= r2 {
                    self.blend(cx + dx, cy + dy, color, 1.0);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_engine(capacity: usize) -> RealtimePlotEngine {
        RealtimePlotEngine::new(
            vec![
                PlotSeriesConfig::new("CPU", "%", [59, 130, 246, 255]),
                PlotSeriesConfig::new("Frame", "ms", [16, 185, 129, 255]),
            ],
            capacity,
        )
        .with_fixed_range(0.0, 100.0)
    }

    #[test]
    fn renders_empty_single_and_dense_series_without_panicking() {
        let mut engine = sample_engine(1024);
        assert_eq!(engine.render_rgba(320, 120, true, None).len(), 320 * 120 * 4);
        assert!(engine.inspect_at_ratio(0.5).is_none());

        engine.push_frame(&[42.0, 12.5]);
        assert_eq!(engine.render_rgba(320, 120, false, Some(0.5)).len(), 320 * 120 * 4);

        for i in 0..1_200 {
            let x = i as f32 * 0.1;
            engine.push_frame(&[50.0 + x.sin() * 35.0, 16.0 + x.cos() * 8.0]);
        }
        assert_eq!(engine.sample_count(), 1024);

        let rgba = engine.render_rgba(640, 240, true, Some(0.75));
        assert_eq!(rgba.len(), 640 * 240 * 4);
        // Ensure pixels are not all uniform background
        let first: [u8; 4] = rgba[0..4].try_into().unwrap();
        assert!(rgba.as_chunks::<4>().0.iter().any(|px| *px != first));
    }

    #[test]
    fn hover_ratio_maps_to_expected_sample_values() {
        let mut engine = sample_engine(16);
        engine.push_frame(&[10.0, 2.0]);
        engine.push_frame(&[50.0, 8.0]);
        engine.push_frame(&[90.0, 14.0]);

        let mid = engine.inspect_at_ratio(0.5).expect("mid sample");
        assert_eq!(mid.index, 1);
        assert_eq!(mid.values[0].0, "CPU");
        assert!((mid.values[0].1 - 50.0).abs() < 1e-4);

        let end = engine.inspect_at_ratio(1.5).expect("clamped end sample");
        assert_eq!(end.index, 2);
        assert!((end.values[1].1 - 14.0).abs() < 1e-4);
    }
}
