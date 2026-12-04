//! Slides (PowerPoint-like) presentation deck & free-placement 16:9 canvas model.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SlideElementKind {
    TextBox,
    Rect,
    Circle,
    AccentCard,
}

impl SlideElementKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TextBox => "text",
            Self::Rect => "rect",
            Self::Circle => "circle",
            Self::AccentCard => "card",
        }
    }
}

/// Logical 16:9 coordinate space is `960 x 540`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SlideElement {
    pub id: u64,
    pub kind: SlideElementKind,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub text: String,
    pub font_size: f32,
    pub fill_hex: String,
    pub text_hex: String,
    pub border_hex: String,
    #[serde(default)]
    pub text_align: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Slide {
    pub id: u64,
    pub title: String,
    pub background_hex: String,
    pub transition: String,
    pub elements: Vec<SlideElement>,
    #[serde(default)]
    pub notes: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SlideDeck {
    pub slides: Vec<Slide>,
    next_id: u64,
}

impl SlideDeck {
    pub fn sample_deck() -> Self {
        let mut deck = Self {
            slides: Vec::new(),
            next_id: 1,
        };

        // Slide 1: Cover
        let s1 = deck.add_slide("Cover: Slint + Rust Desktop", "#0f172a");
        deck.add_element(
            s1,
            SlideElementKind::AccentCard,
            56.0,
            64.0,
            848.0,
            148.0,
            "Slint 1.19 + Rust Office & Media Suite",
            32.0,
            "#1e3a8a",
            "#ffffff",
            "#3b82f6",
        );
        deck.add_element(
            s1,
            SlideElementKind::TextBox,
            64.0,
            240.0,
            820.0,
            96.0,
            "Single-binary cross-OS desktop applications for Windows 11 & Linux Kubuntu 26 LTS.\nZero Electron overhead, pure-Rust PDF / XLSX / RGBA8 / WGPU 30 pipelines.",
            16.0,
            "#00000000",
            "#cbd5e1",
            "#00000000",
        );
        deck.add_element(
            s1,
            SlideElementKind::Rect,
            64.0,
            380.0,
            250.0,
            92.0,
            "Writer\nRich Blocks + PDF",
            15.0,
            "#1e293b",
            "#38bdf8",
            "#38bdf8",
        );
        deck.add_element(
            s1,
            SlideElementKind::Rect,
            352.0,
            380.0,
            250.0,
            92.0,
            "Calc\nFormula Graph + XLSX",
            15.0,
            "#1e293b",
            "#34d399",
            "#34d399",
        );
        deck.add_element(
            s1,
            SlideElementKind::Rect,
            640.0,
            380.0,
            250.0,
            92.0,
            "Slides\nFree Canvas + F5 Show",
            15.0,
            "#1e293b",
            "#a78bfa",
            "#a78bfa",
        );

        // Slide 2: Architecture
        let s2 = deck.add_slide("Architecture & Performance", "#f8fafc");
        deck.add_element(
            s2,
            SlideElementKind::TextBox,
            48.0,
            36.0,
            864.0,
            56.0,
            "Phase 8 Architecture: Breaking Past Declarative UI Walls",
            24.0,
            "#00000000",
            "#0f172a",
            "#00000000",
        );
        deck.add_element(
            s2,
            SlideElementKind::AccentCard,
            48.0,
            120.0,
            410.0,
            160.0,
            "Anchor-Delta Pointer Drag\nPrevents Slint binding loops when mutating x/y/w/h during live canvas drag & resize.",
            14.0,
            "#eff6ff",
            "#1e3a8a",
            "#3b82f6",
        );
        deck.add_element(
            s2,
            SlideElementKind::AccentCard,
            502.0,
            120.0,
            410.0,
            160.0,
            "Byte-Budget LRU + Lazy Model\nKeeps PDF rasters, 10k-cell spreadsheets, and video scrub frames responsive under strict RSS.",
            14.0,
            "#ecfdf5",
            "#065f46",
            "#10b981",
        );
        deck.add_element(
            s2,
            SlideElementKind::Circle,
            390.0,
            330.0,
            180.0,
            160.0,
            "100% Pure Rust\nMIT / Apache-2.0",
            14.0,
            "#4f46e5",
            "#ffffff",
            "#818cf8",
        );

        // Slide 3: Roadmap
        let s3 = deck.add_slide("Cross-OS Verification Roadmap", "#111827");
        deck.add_element(
            s3,
            SlideElementKind::TextBox,
            52.0,
            44.0,
            840.0,
            56.0,
            "Verification: Kubuntu 26.04 LTS + GitHub Actions Cross-OS CI",
            22.0,
            "#00000000",
            "#f8fafc",
            "#00000000",
        );
        deck.add_element(
            s3,
            SlideElementKind::Rect,
            52.0,
            140.0,
            856.0,
            110.0,
            "1. Unit + i-slint-backend-testing UI automation across all workspace crates\n2. Release-thin benchmarks & headless software-renderer visual snapshots",
            15.0,
            "#1f2937",
            "#e2e8f0",
            "#475569",
        );
        deck.add_element(
            s3,
            SlideElementKind::Rect,
            52.0,
            280.0,
            856.0,
            110.0,
            "3. Kubuntu 26.04 LTS live Wayland FPS / VmRSS perf-probe & WGPU 30 comparison\n4. Next Phase: Windows 11 hardware validation (MS-IME, Direct3D/WGPU, Win32 Tray)",
            15.0,
            "#1f2937",
            "#93c5fd",
            "#3b82f6",
        );

        deck
    }

    pub fn add_slide(&mut self, title: impl Into<String>, bg_hex: impl Into<String>) -> usize {
        let id = self.next_id;
        self.next_id += 1;
        self.slides.push(Slide {
            id,
            title: title.into(),
            background_hex: bg_hex.into(),
            transition: "Fade".into(),
            elements: Vec::new(),
            notes: String::new(),
        });
        self.slides.len() - 1
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_element(
        &mut self,
        slide_idx: usize,
        kind: SlideElementKind,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        text: impl Into<String>,
        font_size: f32,
        fill_hex: impl Into<String>,
        text_hex: impl Into<String>,
        border_hex: impl Into<String>,
    ) -> Option<u64> {
        let slide = self.slides.get_mut(slide_idx)?;
        let id = self.next_id;
        self.next_id += 1;
        let default_align = if kind == SlideElementKind::Circle {
            "center"
        } else {
            "left"
        };
        slide.elements.push(SlideElement {
            id,
            kind,
            x,
            y,
            width: width.max(40.0),
            height: height.max(30.0),
            text: text.into(),
            font_size,
            fill_hex: fill_hex.into(),
            text_hex: text_hex.into(),
            border_hex: border_hex.into(),
            text_align: default_align.into(),
        });
        Some(id)
    }

    pub fn move_slide(&mut self, index: usize, delta: isize) -> Option<usize> {
        let target = index as isize + delta;
        if index < self.slides.len() && target >= 0 && (target as usize) < self.slides.len() {
            let new_idx = target as usize;
            self.slides.swap(index, new_idx);
            Some(new_idx)
        } else {
            None
        }
    }

    pub fn set_slide_notes(&mut self, slide_idx: usize, notes: impl Into<String>) -> bool {
        let Some(slide) = self.slides.get_mut(slide_idx) else {
            return false;
        };
        let next = notes.into();
        if slide.notes == next {
            return false;
        }
        slide.notes = next;
        true
    }

    pub fn set_element_align(&mut self, slide_idx: usize, elem_id: u64, align: &str) -> bool {
        let Some(slide) = self.slides.get_mut(slide_idx) else {
            return false;
        };
        let normalized = match align {
            "center" => "center",
            "right" => "right",
            _ => "left",
        };
        if let Some(el) = slide.elements.iter_mut().find(|e| e.id == elem_id) {
            if el.text_align == normalized {
                return false;
            }
            el.text_align = normalized.into();
            return true;
        }
        false
    }

    /// Align an element to the 960x540 stage bounds (`"left"`, `"center-h"`, `"right"`, `"top"`, `"middle-v"`, `"bottom"`).
    pub fn align_element_to_stage(&mut self, slide_idx: usize, elem_id: u64, mode: &str) -> bool {
        let Some(slide) = self.slides.get_mut(slide_idx) else {
            return false;
        };
        let Some(el) = slide.elements.iter_mut().find(|e| e.id == elem_id) else {
            return false;
        };
        let (nx, ny) = match mode {
            "left" => (24.0, el.y),
            "center-h" => (((960.0 - el.width) * 0.5).max(0.0), el.y),
            "right" => ((960.0 - el.width - 24.0).max(0.0), el.y),
            "top" => (el.x, 24.0),
            "middle-v" => (el.x, ((540.0 - el.height) * 0.5).max(0.0)),
            "bottom" => (el.x, (540.0 - el.height - 24.0).max(0.0)),
            _ => return false,
        };
        if (el.x - nx).abs() < 0.01 && (el.y - ny).abs() < 0.01 {
            return false;
        }
        el.x = nx;
        el.y = ny;
        true
    }

    pub fn duplicate_slide(&mut self, idx: usize) -> Option<usize> {
        let mut copy = self.slides.get(idx)?.clone();
        copy.id = self.next_id;
        self.next_id += 1;
        copy.title = format!("{} (Copy)", copy.title);
        for el in &mut copy.elements {
            el.id = self.next_id;
            self.next_id += 1;
        }
        let pos = idx + 1;
        self.slides.insert(pos, copy);
        Some(pos)
    }

    pub fn delete_slide(&mut self, idx: usize) -> bool {
        if idx < self.slides.len() && self.slides.len() > 1 {
            self.slides.remove(idx);
            true
        } else {
            false
        }
    }

    pub fn move_element(&mut self, slide_idx: usize, elem_id: u64, new_x: f32, new_y: f32) -> bool {
        let Some(slide) = self.slides.get_mut(slide_idx) else {
            return false;
        };
        if let Some(el) = slide.elements.iter_mut().find(|e| e.id == elem_id) {
            el.x = new_x.clamp(0.0, (960.0 - el.width).max(0.0));
            el.y = new_y.clamp(0.0, (540.0 - el.height).max(0.0));
            return true;
        }
        false
    }

    pub fn resize_element(&mut self, slide_idx: usize, elem_id: u64, new_w: f32, new_h: f32) -> bool {
        let Some(slide) = self.slides.get_mut(slide_idx) else {
            return false;
        };
        if let Some(el) = slide.elements.iter_mut().find(|e| e.id == elem_id) {
            let max_w = (960.0 - el.x).max(40.0);
            let min_w = 60.0_f32.min(max_w);
            let max_h = (540.0 - el.y).max(30.0);
            let min_h = 36.0_f32.min(max_h);
            el.width = new_w.clamp(min_w, max_w);
            el.height = new_h.clamp(min_h, max_h);
            return true;
        }
        false
    }

    pub fn bring_forward(&mut self, slide_idx: usize, elem_id: u64) -> bool {
        let Some(slide) = self.slides.get_mut(slide_idx) else {
            return false;
        };
        if let Some(pos) = slide.elements.iter().position(|e| e.id == elem_id)
            && pos + 1 < slide.elements.len()
        {
            slide.elements.swap(pos, pos + 1);
            return true;
        }
        false
    }

    pub fn send_backward(&mut self, slide_idx: usize, elem_id: u64) -> bool {
        let Some(slide) = self.slides.get_mut(slide_idx) else {
            return false;
        };
        if let Some(pos) = slide.elements.iter().position(|e| e.id == elem_id)
            && pos > 0
        {
            slide.elements.swap(pos, pos - 1);
            return true;
        }
        false
    }

    pub fn bring_to_front(&mut self, slide_idx: usize, elem_id: u64) -> bool {
        let Some(slide) = self.slides.get_mut(slide_idx) else {
            return false;
        };
        if let Some(pos) = slide.elements.iter().position(|e| e.id == elem_id)
            && pos + 1 < slide.elements.len()
        {
            let el = slide.elements.remove(pos);
            slide.elements.push(el);
            return true;
        }
        false
    }

    pub fn send_to_back(&mut self, slide_idx: usize, elem_id: u64) -> bool {
        let Some(slide) = self.slides.get_mut(slide_idx) else {
            return false;
        };
        if let Some(pos) = slide.elements.iter().position(|e| e.id == elem_id)
            && pos > 0
        {
            let el = slide.elements.remove(pos);
            slide.elements.insert(0, el);
            return true;
        }
        false
    }

    pub fn duplicate_element(&mut self, slide_idx: usize, elem_id: u64) -> Option<u64> {
        let slide = self.slides.get_mut(slide_idx)?;
        let mut copy = slide.elements.iter().find(|e| e.id == elem_id)?.clone();
        let new_id = self.next_id;
        self.next_id += 1;
        copy.id = new_id;
        copy.x = (copy.x + 20.0).clamp(0.0, (960.0 - copy.width).max(0.0));
        copy.y = (copy.y + 20.0).clamp(0.0, (540.0 - copy.height).max(0.0));
        slide.elements.push(copy);
        Some(new_id)
    }

    pub fn set_element_geometry(
        &mut self,
        slide_idx: usize,
        elem_id: u64,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> bool {
        let Some(slide) = self.slides.get_mut(slide_idx) else {
            return false;
        };
        if let Some(el) = slide.elements.iter_mut().find(|e| e.id == elem_id) {
            let clamped_w = width.clamp(60.0, 960.0);
            let clamped_h = height.clamp(36.0, 540.0);
            el.x = x.clamp(0.0, (960.0 - clamped_w).max(0.0));
            el.y = y.clamp(0.0, (540.0 - clamped_h).max(0.0));
            el.width = clamped_w.min((960.0 - el.x).max(40.0));
            el.height = clamped_h.min((540.0 - el.y).max(30.0));
            return true;
        }
        false
    }

    pub fn set_element_style(
        &mut self,
        slide_idx: usize,
        elem_id: u64,
        font_size: Option<f32>,
        fill_hex: Option<&str>,
        text_hex: Option<&str>,
        border_hex: Option<&str>,
    ) -> bool {
        let Some(slide) = self.slides.get_mut(slide_idx) else {
            return false;
        };
        let Some(el) = slide.elements.iter_mut().find(|e| e.id == elem_id) else {
            return false;
        };
        let mut changed = false;
        if let Some(fs) = font_size {
            let c = fs.clamp(10.0, 64.0);
            if (el.font_size - c).abs() > 1e-3 {
                el.font_size = c;
                changed = true;
            }
        }
        if let Some(f) = fill_hex
            && el.fill_hex != f
        {
            el.fill_hex = f.to_string();
            changed = true;
        }
        if let Some(t) = text_hex
            && el.text_hex != t
        {
            el.text_hex = t.to_string();
            changed = true;
        }
        if let Some(b) = border_hex
            && el.border_hex != b
        {
            el.border_hex = b.to_string();
            changed = true;
        }
        changed
    }

    pub fn set_slide_meta(
        &mut self,
        slide_idx: usize,
        title: Option<&str>,
        background_hex: Option<&str>,
    ) -> bool {
        let Some(slide) = self.slides.get_mut(slide_idx) else {
            return false;
        };
        let mut changed = false;
        if let Some(t) = title
            && slide.title != t
        {
            slide.title = t.to_string();
            changed = true;
        }
        if let Some(bg) = background_hex
            && slide.background_hex != bg
        {
            slide.background_hex = bg.to_string();
            changed = true;
        }
        changed
    }

    pub fn delete_element(&mut self, slide_idx: usize, elem_id: u64) -> bool {
        let Some(slide) = self.slides.get_mut(slide_idx) else {
            return false;
        };
        if let Some(pos) = slide.elements.iter().position(|e| e.id == elem_id) {
            slide.elements.remove(pos);
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slide_deck_move_resize_and_duplicate_work() {
        let mut deck = SlideDeck::sample_deck();
        assert_eq!(deck.slides.len(), 3);
        let first_id = deck.slides[0].elements[0].id;
        assert!(deck.move_element(0, first_id, 80.0, 70.0));
        assert!(deck.resize_element(0, first_id, 500.0, 120.0));
        let el = &deck.slides[0].elements[0];
        assert!((el.x - 80.0).abs() < 1e-4);
        assert!((el.width - 500.0).abs() < 1e-4);

        let dup = deck.duplicate_slide(0).unwrap();
        assert_eq!(dup, 1);
        assert_eq!(deck.slides.len(), 4);
    }
}
