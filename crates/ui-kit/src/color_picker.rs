//! HSV/RGB/Hex color conversion, WCAG 2.1 contrast calculation, and RGB8 plane rendering for ColorPicker.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HsvColor {
    /// Hue in degrees `[0.0, 360.0)`
    pub h: f32,
    /// Saturation `[0.0, 1.0]`
    pub s: f32,
    /// Value/brightness `[0.0, 1.0]`
    pub v: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RgbColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl RgbColor {
    pub const WHITE: Self = Self { r: 255, g: 255, b: 255 };
    pub const BLACK: Self = Self { r: 0, g: 0, b: 0 };

    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    pub fn from_hex(input: &str) -> Option<Self> {
        let clean = input.trim().trim_start_matches('#');
        if clean.len() != 6 {
            return None;
        }
        let r = u8::from_str_radix(&clean[0..2], 16).ok()?;
        let g = u8::from_str_radix(&clean[2..4], 16).ok()?;
        let b = u8::from_str_radix(&clean[4..6], 16).ok()?;
        Some(Self { r, g, b })
    }
}

pub fn hsv_to_rgb(hsv: HsvColor) -> RgbColor {
    let h = hsv.h.rem_euclid(360.0);
    let s = hsv.s.clamp(0.0, 1.0);
    let v = hsv.v.clamp(0.0, 1.0);

    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;

    let (r1, g1, b1) = match h {
        h if h < 60.0 => (c, x, 0.0),
        h if h < 120.0 => (x, c, 0.0),
        h if h < 180.0 => (0.0, c, x),
        h if h < 240.0 => (0.0, x, c),
        h if h < 300.0 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };

    RgbColor {
        r: ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        g: ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        b: ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    }
}

pub fn rgb_to_hsv(rgb: RgbColor) -> HsvColor {
    let r = rgb.r as f32 / 255.0;
    let g = rgb.g as f32 / 255.0;
    let b = rgb.b as f32 / 255.0;

    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;

    let h = if delta <= f32::EPSILON {
        0.0
    } else if (max - r).abs() <= f32::EPSILON {
        60.0 * (((g - b) / delta).rem_euclid(6.0))
    } else if (max - g).abs() <= f32::EPSILON {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };

    let s = if max <= f32::EPSILON { 0.0 } else { delta / max };
    HsvColor { h, s, v: max }
}

fn linearize_channel(c: u8) -> f32 {
    let srgb = c as f32 / 255.0;
    if srgb <= 0.03928 {
        srgb / 12.92
    } else {
        ((srgb + 0.055) / 1.055).powf(2.4)
    }
}

pub fn relative_luminance(rgb: RgbColor) -> f32 {
    0.2126 * linearize_channel(rgb.r)
        + 0.7152 * linearize_channel(rgb.g)
        + 0.0722 * linearize_channel(rgb.b)
}

/// Returns WCAG 2.1 contrast ratio in `[1.0, 21.0]`.
pub fn contrast_ratio(a: RgbColor, b: RgbColor) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

pub fn wcag_grade(ratio: f32) -> &'static str {
    if ratio >= 7.0 {
        "AAA"
    } else if ratio >= 4.5 {
        "AA"
    } else if ratio >= 3.0 {
        "AA Large"
    } else {
        "Fail"
    }
}

/// Renders a 2D Saturation (X) x Value (Y) RGB8 plane for a given hue in degrees.
pub fn render_sv_plane_rgb8(hue_deg: f32, width: u32, height: u32) -> Vec<u8> {
    let mut buf = Vec::with_capacity((width * height * 3) as usize);
    let w_denom = (width.saturating_sub(1)).max(1) as f32;
    let h_denom = (height.saturating_sub(1)).max(1) as f32;

    for y in 0..height {
        let v = 1.0 - (y as f32 / h_denom);
        for x in 0..width {
            let s = x as f32 / w_denom;
            let rgb = hsv_to_rgb(HsvColor { h: hue_deg, s, v });
            buf.push(rgb.r);
            buf.push(rgb.g);
            buf.push(rgb.b);
        }
    }
    buf
}

/// Renders a horizontal rainbow Hue bar (0..360 deg) in RGB8.
pub fn render_hue_bar_rgb8(width: u32, height: u32) -> Vec<u8> {
    let mut buf = Vec::with_capacity((width * height * 3) as usize);
    let w_denom = (width.saturating_sub(1)).max(1) as f32;

    for _y in 0..height {
        for x in 0..width {
            let h = (x as f32 / w_denom) * 359.0;
            let rgb = hsv_to_rgb(HsvColor { h, s: 1.0, v: 1.0 });
            buf.push(rgb.r);
            buf.push(rgb.g);
            buf.push(rgb.b);
        }
    }
    buf
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsv_rgb_hex_roundtrip() {
        let orig = RgbColor::from_hex("#2563EB").unwrap();
        assert_eq!(orig.to_hex(), "#2563EB");
        let hsv = rgb_to_hsv(orig);
        let back = hsv_to_rgb(hsv);
        assert!((orig.r as i16 - back.r as i16).abs() <= 1);
        assert!((orig.g as i16 - back.g as i16).abs() <= 1);
        assert!((orig.b as i16 - back.b as i16).abs() <= 1);
    }

    #[test]
    fn wcag_contrast_black_white_is_21() {
        let ratio = contrast_ratio(RgbColor::BLACK, RgbColor::WHITE);
        assert!((ratio - 21.0).abs() < 0.05);
        assert_eq!(wcag_grade(ratio), "AAA");
    }

    #[test]
    fn sv_and_hue_buffers_have_expected_length() {
        assert_eq!(render_sv_plane_rgb8(210.0, 64, 64).len(), 64 * 64 * 3);
        assert_eq!(render_hue_bar_rgb8(180, 12).len(), 180 * 12 * 3);
    }
}
