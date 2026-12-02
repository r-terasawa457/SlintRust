//! Pure-Rust multi-track nonlinear video timeline state controller.
//!
//! Designed with zero external dependencies inside `ui-kit` so any media or NLE app can
//! manage tracks, clip dragging/snapping, trimming, splitting, color grading, and active-clip
//! composition queries deterministically and testably.

/// Kind of media track in a nonlinear timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackKind {
    Video,
    Overlay,
    Audio,
}

impl TrackKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Video => "video",
            Self::Overlay => "overlay",
            Self::Audio => "audio",
        }
    }
}

/// Visual transition applied at the start (in-point) of a video or overlay clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TransitionKind {
    #[default]
    None,
    Crossfade,
    WipeLeft,
    WipeUp,
    DipToBlack,
}

impl TransitionKind {
    pub const ALL: [Self; 5] = [
        Self::None,
        Self::Crossfade,
        Self::WipeLeft,
        Self::WipeUp,
        Self::DipToBlack,
    ];

    pub fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or(Self::None)
    }

    pub fn to_index(self) -> usize {
        match self {
            Self::None => 0,
            Self::Crossfade => 1,
            Self::WipeLeft => 2,
            Self::WipeUp => 3,
            Self::DipToBlack => 4,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Crossfade => "Crossfade",
            Self::WipeLeft => "Wipe Left",
            Self::WipeUp => "Wipe Up",
            Self::DipToBlack => "Dip to Black",
        }
    }
}

/// Built-in color grading preset applied on top of slider values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GradePreset {
    #[default]
    None,
    Cinematic,
    Noir,
    Warm,
    Vintage,
}

impl GradePreset {
    pub const ALL: [Self; 5] = [
        Self::None,
        Self::Cinematic,
        Self::Noir,
        Self::Warm,
        Self::Vintage,
    ];

    pub fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or(Self::None)
    }

    pub fn to_index(self) -> usize {
        match self {
            Self::None => 0,
            Self::Cinematic => 1,
            Self::Noir => 2,
            Self::Warm => 3,
            Self::Vintage => 4,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "Neutral",
            Self::Cinematic => "Cinematic",
            Self::Noir => "Noir B&W",
            Self::Warm => "Warm Sunset",
            Self::Vintage => "Vintage Film",
        }
    }
}

/// Per-clip color grading parameters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorGrade {
    /// `-0.5..=0.5`
    pub brightness: f32,
    /// `0.5..=2.0`
    pub contrast: f32,
    /// `0.0..=2.0`
    pub saturation: f32,
    /// `-1.0..=1.0` (cool to warm)
    pub temperature: f32,
    /// `0.0..=1.0`
    pub vignette: f32,
    pub preset: GradePreset,
}

impl Default for ColorGrade {
    fn default() -> Self {
        Self {
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            temperature: 0.0,
            vignette: 0.0,
            preset: GradePreset::None,
        }
    }
}

impl ColorGrade {
    pub fn from_preset(preset: GradePreset) -> Self {
        match preset {
            GradePreset::None => Self::default(),
            GradePreset::Cinematic => Self {
                brightness: -0.04,
                contrast: 1.24,
                saturation: 0.92,
                temperature: -0.18,
                vignette: 0.35,
                preset,
            },
            GradePreset::Noir => Self {
                brightness: 0.02,
                contrast: 1.45,
                saturation: 0.0,
                temperature: 0.0,
                vignette: 0.50,
                preset,
            },
            GradePreset::Warm => Self {
                brightness: 0.05,
                contrast: 1.12,
                saturation: 1.25,
                temperature: 0.45,
                vignette: 0.18,
                preset,
            },
            GradePreset::Vintage => Self {
                brightness: 0.03,
                contrast: 0.92,
                saturation: 0.68,
                temperature: 0.32,
                vignette: 0.45,
                preset,
            },
        }
    }
}

/// A single clip placed on a timeline track.
#[derive(Debug, Clone, PartialEq)]
pub struct TimelineClip {
    pub id: u64,
    pub track_id: usize,
    pub label: String,
    pub source_id: String,
    pub start_sec: f64,
    pub duration_sec: f64,
    pub source_offset_sec: f64,
    pub color_hex: String,
    pub transition_in: TransitionKind,
    pub transition_dur_sec: f64,
    pub grade: ColorGrade,
    pub overlay_text: String,
    pub opacity: f32,
    pub volume: f32,
    /// Normalized waveform peaks (`0.0..=1.0`) for audio track rendering.
    pub waveform_peaks: Vec<f32>,
}

impl TimelineClip {
    pub fn end_sec(&self) -> f64 {
        self.start_sec + self.duration_sec
    }

    pub fn contains_time(&self, t: f64) -> bool {
        t >= self.start_sec && t < self.end_sec()
    }
}

/// A horizontal track containing clips of a single [`TrackKind`].
#[derive(Debug, Clone, PartialEq)]
pub struct TimelineTrack {
    pub id: usize,
    pub name: String,
    pub kind: TrackKind,
    pub muted: bool,
    pub locked: bool,
    pub clips: Vec<TimelineClip>,
}

/// Tick mark on the timeline timecode ruler.
#[derive(Debug, Clone, PartialEq)]
pub struct RulerTick {
    pub time_sec: f64,
    pub x_px: f32,
    pub label: String,
    pub is_major: bool,
}

/// Active clip sample at a specific timestamp, ready for frame/audio compositing.
#[derive(Debug, Clone)]
pub struct ActiveClipSample {
    pub track_id: usize,
    pub track_kind: TrackKind,
    pub clip: TimelineClip,
    pub local_time_sec: f64,
    pub transition_progress: f32,
}

/// Multi-track nonlinear timeline controller.
#[derive(Debug, Clone)]
pub struct TimelineState {
    pub tracks: Vec<TimelineTrack>,
    pub playhead_sec: f64,
    pub px_per_sec: f32,
    pub scroll_x_sec: f64,
    pub snap_enabled: bool,
    pub selected_clip_id: Option<u64>,
    pub fps: f64,
    next_clip_id: u64,
}

const MIN_CLIP_DURATION_SEC: f64 = 0.25;
const SNAP_THRESHOLD_PX: f32 = 10.0;

impl TimelineState {
    pub fn new(fps: f64) -> Self {
        Self {
            tracks: Vec::new(),
            playhead_sec: 0.0,
            px_per_sec: 64.0,
            scroll_x_sec: 0.0,
            snap_enabled: true,
            selected_clip_id: None,
            fps: fps.max(1.0),
            next_clip_id: 1,
        }
    }

    pub fn add_track(&mut self, name: impl Into<String>, kind: TrackKind) -> usize {
        let id = self.tracks.len();
        self.tracks.push(TimelineTrack {
            id,
            name: name.into(),
            kind,
            muted: false,
            locked: false,
            clips: Vec::new(),
        });
        id
    }

    pub fn add_clip(&mut self, mut clip: TimelineClip) -> Option<u64> {
        let track = self.tracks.get_mut(clip.track_id)?;
        if track.locked {
            return None;
        }
        let id = self.next_clip_id;
        self.next_clip_id += 1;
        clip.id = id;
        clip.start_sec = clip.start_sec.max(0.0);
        clip.duration_sec = clip.duration_sec.max(MIN_CLIP_DURATION_SEC);
        track.clips.push(clip);
        track
            .clips
            .sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
        Some(id)
    }

    pub fn set_zoom(&mut self, px_per_sec: f32) {
        self.px_per_sec = px_per_sec.clamp(20.0, 240.0);
    }

    pub fn set_playhead(&mut self, sec: f64) {
        let max_t = self.total_duration_sec().max(1.0);
        self.playhead_sec = sec.clamp(0.0, max_t);
    }

    pub fn step_frames(&mut self, delta_frames: i32) {
        let dt = delta_frames as f64 / self.fps;
        self.set_playhead(self.playhead_sec + dt);
    }

    pub fn total_duration_sec(&self) -> f64 {
        self.tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .map(TimelineClip::end_sec)
            .fold(0.0_f64, f64::max)
    }

    pub fn find_clip(&self, clip_id: u64) -> Option<&TimelineClip> {
        self.tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .find(|c| c.id == clip_id)
    }

    pub fn find_clip_mut(&mut self, clip_id: u64) -> Option<&mut TimelineClip> {
        self.tracks
            .iter_mut()
            .flat_map(|t| t.clips.iter_mut())
            .find(|c| c.id == clip_id)
    }

    pub fn selected_clip(&self) -> Option<&TimelineClip> {
        let id = self.selected_clip_id?;
        self.find_clip(id)
    }

    pub fn toggle_track_mute(&mut self, track_id: usize) -> bool {
        if let Some(track) = self.tracks.get_mut(track_id) {
            track.muted = !track.muted;
            true
        } else {
            false
        }
    }

    pub fn toggle_track_lock(&mut self, track_id: usize) -> bool {
        if let Some(track) = self.tracks.get_mut(track_id) {
            track.locked = !track.locked;
            true
        } else {
            false
        }
    }

    /// Move a clip horizontally on its track with optional snapping and non-overlap clamping.
    pub fn move_clip(&mut self, clip_id: u64, requested_start_sec: f64) -> bool {
        let Some((track_id, clip_idx)) = self.locate_clip(clip_id) else {
            return false;
        };
        if self.tracks[track_id].locked {
            return false;
        }

        let duration = self.tracks[track_id].clips[clip_idx].duration_sec;
        let mut candidate = requested_start_sec.max(0.0);

        if self.snap_enabled {
            let threshold_sec = (SNAP_THRESHOLD_PX / self.px_per_sec.max(1.0)) as f64;
            let mut best_dist = threshold_sec;
            let mut snapped = candidate;

            // Collect snap targets: playhead + all other clip start/end edges.
            let mut targets = vec![0.0, self.playhead_sec];
            for tr in &self.tracks {
                for c in &tr.clips {
                    if c.id != clip_id {
                        targets.push(c.start_sec);
                        targets.push(c.end_sec());
                    }
                }
            }

            for target in targets {
                let d_start = (candidate - target).abs();
                if d_start < best_dist {
                    best_dist = d_start;
                    snapped = target;
                }
                let d_end = ((candidate + duration) - target).abs();
                if d_end < best_dist {
                    best_dist = d_end;
                    snapped = (target - duration).max(0.0);
                }
            }
            candidate = snapped;
        }

        // Clamp against neighboring clips on the same track to prevent overlap.
        let others: Vec<(f64, f64)> = self.tracks[track_id]
            .clips
            .iter()
            .filter(|c| c.id != clip_id)
            .map(|c| (c.start_sec, c.end_sec()))
            .collect();

        for (o_start, o_end) in &others {
            let overlaps = candidate < *o_end - 1e-6 && (candidate + duration) > *o_start + 1e-6;
            if overlaps {
                let push_left = (o_start - duration).max(0.0);
                let push_right = *o_end;
                let left_fits = push_left + duration <= *o_start + 1e-6
                    && !others
                        .iter()
                        .any(|(s, e)| push_left < *e - 1e-6 && push_left + duration > *s + 1e-6);
                if left_fits && (candidate - push_left).abs() < (push_right - candidate).abs() {
                    candidate = push_left;
                } else {
                    candidate = push_right;
                }
            }
        }

        let track = &mut self.tracks[track_id];
        track.clips[clip_idx].start_sec = candidate.max(0.0);
        track
            .clips
            .sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
        true
    }

    /// Trim the left edge of a clip by `delta_sec` (positive shortens from left, negative extends left).
    pub fn trim_clip_left(&mut self, clip_id: u64, delta_sec: f64) -> bool {
        let Some((track_id, clip_idx)) = self.locate_clip(clip_id) else {
            return false;
        };
        if self.tracks[track_id].locked {
            return false;
        }

        let prev_end = if clip_idx > 0 {
            self.tracks[track_id].clips[clip_idx - 1].end_sec()
        } else {
            0.0
        };

        let clip = &mut self.tracks[track_id].clips[clip_idx];
        let old_start = clip.start_sec;
        let old_end = clip.end_sec();
        let min_start = prev_end;
        let max_start = old_end - MIN_CLIP_DURATION_SEC;
        if min_start > max_start {
            return false;
        }
        let new_start = (old_start + delta_sec).clamp(min_start, max_start);
        let applied = new_start - old_start;
        if applied.abs() < 1e-6 {
            return false;
        }
        clip.start_sec = new_start;
        clip.duration_sec = (old_end - new_start).max(MIN_CLIP_DURATION_SEC);
        clip.source_offset_sec = (clip.source_offset_sec + applied).max(0.0);
        true
    }

    /// Trim the right edge of a clip by `delta_sec` (positive lengthens, negative shortens).
    pub fn trim_clip_right(&mut self, clip_id: u64, delta_sec: f64) -> bool {
        let Some((track_id, clip_idx)) = self.locate_clip(clip_id) else {
            return false;
        };
        if self.tracks[track_id].locked {
            return false;
        }

        let next_start = self.tracks[track_id]
            .clips
            .get(clip_idx + 1)
            .map(|c| c.start_sec)
            .unwrap_or(f64::INFINITY);

        let clip = &mut self.tracks[track_id].clips[clip_idx];
        let max_dur = next_start - clip.start_sec;
        if max_dur < MIN_CLIP_DURATION_SEC {
            return false;
        }
        let old_dur = clip.duration_sec;
        let new_dur = (old_dur + delta_sec).clamp(MIN_CLIP_DURATION_SEC, max_dur);
        if (new_dur - old_dur).abs() < 1e-6 {
            return false;
        }
        clip.duration_sec = new_dur;
        true
    }

    /// Split the selected clip at the current `playhead_sec`, returning the new right-half clip ID.
    pub fn split_selected_at_playhead(&mut self) -> Option<u64> {
        let clip_id = self.selected_clip_id?;
        let (track_id, clip_idx) = self.locate_clip(clip_id)?;
        if self.tracks[track_id].locked {
            return None;
        }

        let cut = self.playhead_sec;
        let clip = &self.tracks[track_id].clips[clip_idx];
        if cut <= clip.start_sec + MIN_CLIP_DURATION_SEC
            || cut >= clip.end_sec() - MIN_CLIP_DURATION_SEC
        {
            return None;
        }

        let left_dur = cut - clip.start_sec;
        let right_dur = clip.end_sec() - cut;
        let mut right_clip = clip.clone();
        let new_id = self.next_clip_id;
        self.next_clip_id += 1;
        right_clip.id = new_id;
        right_clip.start_sec = cut;
        right_clip.duration_sec = right_dur;
        right_clip.source_offset_sec += left_dur;
        right_clip.label = format!("{} (B)", clip.label);
        right_clip.transition_in = TransitionKind::None;

        if !clip.waveform_peaks.is_empty() {
            let split_ratio = (left_dur / clip.duration_sec).clamp(0.1, 0.9);
            let split_idx = ((clip.waveform_peaks.len() as f64) * split_ratio) as usize;
            let split_idx = split_idx.clamp(1, clip.waveform_peaks.len().saturating_sub(1).max(1));
            right_clip.waveform_peaks = clip.waveform_peaks[split_idx..].to_vec();
            self.tracks[track_id].clips[clip_idx]
                .waveform_peaks
                .truncate(split_idx);
        }

        self.tracks[track_id].clips[clip_idx].duration_sec = left_dur;
        self.tracks[track_id].clips.insert(clip_idx + 1, right_clip);
        self.selected_clip_id = Some(new_id);
        Some(new_id)
    }

    /// Duplicate a clip right after its end on the same track.
    pub fn duplicate_clip(&mut self, clip_id: u64) -> Option<u64> {
        let (track_id, clip_idx) = self.locate_clip(clip_id)?;
        if self.tracks[track_id].locked {
            return None;
        }
        let mut copy = self.tracks[track_id].clips[clip_idx].clone();
        copy.start_sec = copy.end_sec() + 0.1;
        copy.label = format!("{} Copy", copy.label);
        let new_id = self.add_clip(copy)?;
        self.move_clip(new_id, self.find_clip(new_id)?.start_sec);
        self.selected_clip_id = Some(new_id);
        Some(new_id)
    }

    pub fn delete_clip(&mut self, clip_id: u64) -> bool {
        let Some((track_id, clip_idx)) = self.locate_clip(clip_id) else {
            return false;
        };
        if self.tracks[track_id].locked {
            return false;
        }
        self.tracks[track_id].clips.remove(clip_idx);
        if self.selected_clip_id == Some(clip_id) {
            self.selected_clip_id = None;
        }
        let ph = self.playhead_sec;
        self.set_playhead(ph);
        true
    }

    /// Query all active (non-muted) clips intersecting `time_sec`, ordered bottom-to-top.
    pub fn active_clips_at(&self, time_sec: f64) -> Vec<ActiveClipSample> {
        let mut active = Vec::new();
        for track in &self.tracks {
            if track.muted {
                continue;
            }
            for clip in &track.clips {
                if clip.contains_time(time_sec) {
                    let local_time_sec = (time_sec - clip.start_sec) + clip.source_offset_sec;
                    let since_start = time_sec - clip.start_sec;
                    let transition_progress = if clip.transition_in != TransitionKind::None
                        && clip.transition_dur_sec > 1e-4
                        && since_start < clip.transition_dur_sec
                    {
                        (since_start / clip.transition_dur_sec).clamp(0.0, 1.0) as f32
                    } else {
                        1.0
                    };
                    active.push(ActiveClipSample {
                        track_id: track.id,
                        track_kind: track.kind,
                        clip: clip.clone(),
                        local_time_sec,
                        transition_progress,
                    });
                }
            }
        }
        active
    }

    /// Generate timecode ruler ticks for a viewport width in logical pixels.
    pub fn ruler_ticks(&self, view_width_px: f32) -> Vec<RulerTick> {
        let step_sec = if self.px_per_sec >= 120.0 {
            0.5
        } else if self.px_per_sec >= 55.0 {
            1.0
        } else if self.px_per_sec >= 30.0 {
            2.0
        } else {
            5.0
        };

        let start_sec = (self.scroll_x_sec / step_sec).floor() * step_sec;
        let visible_sec = (view_width_px / self.px_per_sec.max(1.0)) as f64 + step_sec;
        let end_sec = (self.scroll_x_sec + visible_sec).max(self.total_duration_sec() + 2.0);

        let mut ticks = Vec::new();
        let mut t = start_sec.max(0.0);
        let mut count = 0usize;
        while t <= end_sec && count < 200 {
            let x_px = ((t - self.scroll_x_sec) as f32) * self.px_per_sec;
            let is_major = (t % (step_sec * 2.0)).abs() < 1e-4 || step_sec >= 2.0;
            ticks.push(RulerTick {
                time_sec: t,
                x_px,
                label: format_timecode(t, self.fps),
                is_major,
            });
            t += step_sec;
            count += 1;
        }
        ticks
    }

    fn locate_clip(&self, clip_id: u64) -> Option<(usize, usize)> {
        for (ti, track) in self.tracks.iter().enumerate() {
            if let Some(ci) = track.clips.iter().position(|c| c.id == clip_id) {
                return Some((ti, ci));
            }
        }
        None
    }
}

/// Format seconds into `MM:SS.ff` timecode.
pub fn format_timecode(sec: f64, fps: f64) -> String {
    let fps_i = fps.max(1.0).round() as u64;
    let total_frames = (sec.max(0.0) * fps.max(1.0)).round() as u64;
    let total_secs = total_frames / fps_i;
    let frame = total_frames % fps_i;
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    format!("{mins:02}:{secs:02}.{frame:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_clip(track_id: usize, label: &str, start: f64, dur: f64) -> TimelineClip {
        TimelineClip {
            id: 0,
            track_id,
            label: label.into(),
            source_id: "src".into(),
            start_sec: start,
            duration_sec: dur,
            source_offset_sec: 0.0,
            color_hex: "#3b82f6".into(),
            transition_in: TransitionKind::Crossfade,
            transition_dur_sec: 1.0,
            grade: ColorGrade::default(),
            overlay_text: String::new(),
            opacity: 1.0,
            volume: 0.8,
            waveform_peaks: vec![0.2, 0.8, 0.5, 0.9, 0.3, 0.6],
        }
    }

    #[test]
    fn move_clip_snaps_to_playhead_and_prevents_overlap() {
        let mut tl = TimelineState::new(30.0);
        let v1 = tl.add_track("V1", TrackKind::Video);
        let c1 = tl.add_clip(sample_clip(v1, "Intro", 0.0, 4.0)).unwrap();
        let c2 = tl.add_clip(sample_clip(v1, "Main", 6.0, 4.0)).unwrap();

        tl.playhead_sec = 5.0;
        // Within snap threshold (10px / 64px/s = 0.156s) -> snaps to 5.0
        assert!(tl.move_clip(c2, 5.08));
        assert!((tl.find_clip(c2).unwrap().start_sec - 5.0).abs() < 1e-6);

        // Attempt to move c2 inside c1 [0..4] -> pushed to c1's end (4.0)
        assert!(tl.move_clip(c2, 2.5));
        assert!(tl.find_clip(c2).unwrap().start_sec >= tl.find_clip(c1).unwrap().end_sec() - 1e-6);
    }

    #[test]
    fn split_and_trim_update_offsets_and_durations() {
        let mut tl = TimelineState::new(30.0);
        let v1 = tl.add_track("V1", TrackKind::Video);
        let c1 = tl.add_clip(sample_clip(v1, "Scene", 0.0, 6.0)).unwrap();
        tl.selected_clip_id = Some(c1);
        tl.playhead_sec = 2.5;

        let right_id = tl.split_selected_at_playhead().expect("split should succeed");
        let left = tl.find_clip(c1).unwrap();
        let right = tl.find_clip(right_id).unwrap();
        assert!((left.duration_sec - 2.5).abs() < 1e-6);
        assert!((right.start_sec - 2.5).abs() < 1e-6);
        assert!((right.duration_sec - 3.5).abs() < 1e-6);
        assert!((right.source_offset_sec - 2.5).abs() < 1e-6);

        // Trim right clip's left edge by +0.5s
        assert!(tl.trim_clip_left(right_id, 0.5));
        let right = tl.find_clip(right_id).unwrap();
        assert!((right.start_sec - 3.0).abs() < 1e-6);
        assert!((right.duration_sec - 3.0).abs() < 1e-6);
        assert!((right.source_offset_sec - 3.0).abs() < 1e-6);
    }

    #[test]
    fn active_clips_query_respects_mute_and_transitions() {
        let mut tl = TimelineState::new(30.0);
        let v1 = tl.add_track("V1", TrackKind::Video);
        let a1 = tl.add_track("A1", TrackKind::Audio);
        tl.add_clip(sample_clip(v1, "Clip1", 0.0, 4.0));
        tl.add_clip(sample_clip(a1, "BGM", 0.0, 4.0));

        let active = tl.active_clips_at(0.5);
        assert_eq!(active.len(), 2);
        assert!((active[0].transition_progress - 0.5).abs() < 1e-4);

        tl.toggle_track_mute(a1);
        let active_muted = tl.active_clips_at(0.5);
        assert_eq!(active_muted.len(), 1);
    }

    #[test]
    fn move_clip_fp_snap_does_not_teleport_and_locked_add_rejected() {
        let mut tl = TimelineState::new(30.0);
        let v1 = tl.add_track("V1", TrackKind::Video);
        let c1 = tl.add_clip(sample_clip(v1, "Left", 0.0, 1.2)).unwrap();
        let _c2 = tl.add_clip(sample_clip(v1, "Right", 5.1, 2.0)).unwrap();

        // 5.1 - 1.2 = 3.9000000000000004 -> + 1.2 = 5.1000000000000005 (1 ULP > 5.1)
        assert!(tl.move_clip(c1, 3.88));
        let moved = tl.find_clip(c1).unwrap();
        assert!(
            (moved.start_sec - 3.9).abs() < 1e-4,
            "clip should snap to 3.9 without teleporting past neighbor (got {})",
            moved.start_sec
        );

        // Clamped trim returns false
        let c3 = tl.add_clip(sample_clip(v1, "Tiny", 10.0, MIN_CLIP_DURATION_SEC)).unwrap();
        assert!(!tl.trim_clip_left(c3, 0.5));
        assert!(!tl.trim_clip_right(c3, -0.5));

        // Delete re-clamps playhead
        tl.set_playhead(10.2);
        assert!(tl.delete_clip(c3));
        assert!(tl.playhead_sec <= tl.total_duration_sec() + 1e-6);

        // Locked track rejects add_clip
        tl.toggle_track_lock(v1);
        assert!(tl.add_clip(sample_clip(v1, "Blocked", 12.0, 1.0)).is_none());

        // Timecode rounding avoids 00:00.29 drift
        assert_eq!(format_timecode(30.0 * (1.0 / 30.0) - 1e-9, 30.0), "00:01.00");
    }
}
