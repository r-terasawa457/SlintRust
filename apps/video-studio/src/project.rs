//! `.slproj` JSON project serialization & deserialization for Video Studio.
//! Kept inside `apps/video-studio` so `crates/ui-kit` remains zero-dependency.

use std::path::Path;

use serde::{Deserialize, Serialize};
use ui_kit::timeline_state::{
    ColorGrade, GradePreset, TimelineClip, TimelineMarker, TimelineState, TrackKind, TransitionKind,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectMediaAsset {
    pub source_id: String,
    pub label: String,
    pub kind: String,
    pub duration_sec: f64,
    pub color_hex: String,
    pub meta_text: String,
    pub file_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ProjectColorGrade {
    preset: String,
    brightness: f32,
    contrast: f32,
    saturation: f32,
    temperature: f32,
    vignette: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ProjectClip {
    label: String,
    source_id: String,
    start_sec: f64,
    duration_sec: f64,
    source_offset_sec: f64,
    color_hex: String,
    transition_in: String,
    transition_dur_sec: f64,
    grade: ProjectColorGrade,
    overlay_text: String,
    opacity: f32,
    volume: f32,
    waveform_peaks: Vec<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ProjectTrack {
    name: String,
    kind: String,
    muted: bool,
    #[serde(default)]
    solo: bool,
    locked: bool,
    clips: Vec<ProjectClip>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ProjectMarker {
    time_sec: f64,
    label: String,
    color_hex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlprojDocument {
    pub version: u32,
    pub fps: f64,
    pub playhead_sec: f64,
    pub in_point_sec: Option<f64>,
    pub out_point_sec: Option<f64>,
    tracks: Vec<ProjectTrack>,
    #[serde(default)]
    markers: Vec<ProjectMarker>,
    #[serde(default)]
    pub media_bin: Vec<ProjectMediaAsset>,
}

impl SlprojDocument {
    pub fn from_state(tl: &TimelineState, media_bin: Vec<ProjectMediaAsset>) -> Self {
        let tracks = tl
            .tracks
            .iter()
            .map(|tr| ProjectTrack {
                name: tr.name.clone(),
                kind: match tr.kind {
                    TrackKind::Video => "video",
                    TrackKind::Overlay => "overlay",
                    TrackKind::Audio => "audio",
                }
                .into(),
                muted: tr.muted,
                solo: tr.solo,
                locked: tr.locked,
                clips: tr
                    .clips
                    .iter()
                    .map(|c| ProjectClip {
                        label: c.label.clone(),
                        source_id: c.source_id.clone(),
                        start_sec: c.start_sec,
                        duration_sec: c.duration_sec,
                        source_offset_sec: c.source_offset_sec,
                        color_hex: c.color_hex.clone(),
                        transition_in: transition_to_str(c.transition_in).into(),
                        transition_dur_sec: c.transition_dur_sec,
                        grade: ProjectColorGrade {
                            preset: preset_to_str(c.grade.preset).into(),
                            brightness: c.grade.brightness,
                            contrast: c.grade.contrast,
                            saturation: c.grade.saturation,
                            temperature: c.grade.temperature,
                            vignette: c.grade.vignette,
                        },
                        overlay_text: c.overlay_text.clone(),
                        opacity: c.opacity,
                        volume: c.volume,
                        waveform_peaks: c.waveform_peaks.clone(),
                    })
                    .collect(),
            })
            .collect();

        let markers = tl
            .markers
            .iter()
            .map(|m| ProjectMarker {
                time_sec: m.time_sec,
                label: m.label.clone(),
                color_hex: m.color_hex.clone(),
            })
            .collect();

        Self {
            version: 1,
            fps: tl.fps,
            playhead_sec: tl.playhead_sec,
            in_point_sec: tl.in_point_sec,
            out_point_sec: tl.out_point_sec,
            tracks,
            markers,
            media_bin,
        }
    }

    pub fn into_timeline_and_assets(self) -> (TimelineState, Vec<ProjectMediaAsset>) {
        let mut tl = TimelineState::new(self.fps.max(1.0));
        for tr in self.tracks {
            let kind = match tr.kind.as_str() {
                "overlay" => TrackKind::Overlay,
                "audio" => TrackKind::Audio,
                _ => TrackKind::Video,
            };
            let tid = tl.add_track(tr.name, kind);
            for c in tr.clips {
                tl.add_clip(TimelineClip {
                    id: 0,
                    track_id: tid,
                    label: c.label,
                    source_id: c.source_id,
                    start_sec: c.start_sec,
                    duration_sec: c.duration_sec,
                    source_offset_sec: c.source_offset_sec,
                    color_hex: c.color_hex,
                    transition_in: str_to_transition(&c.transition_in),
                    transition_dur_sec: c.transition_dur_sec,
                    grade: ColorGrade {
                        preset: str_to_preset(&c.grade.preset),
                        brightness: c.grade.brightness,
                        contrast: c.grade.contrast,
                        saturation: c.grade.saturation,
                        temperature: c.grade.temperature,
                        vignette: c.grade.vignette,
                    },
                    overlay_text: c.overlay_text,
                    opacity: c.opacity,
                    volume: c.volume,
                    waveform_peaks: c.waveform_peaks,
                });
            }
            if let Some(track) = tl.tracks.get_mut(tid) {
                track.muted = tr.muted;
                track.solo = tr.solo;
                track.locked = tr.locked;
            }
        }
        if tl.tracks.is_empty() {
            tl.add_track("V1 Main", TrackKind::Video);
        }
        for m in self.markers {
            let mid = tl.add_marker(m.time_sec, m.label);
            if let Some(slot) = tl.markers.iter_mut().find(|x| x.id == mid) {
                slot.color_hex = m.color_hex;
            }
        }
        tl.in_point_sec = self.in_point_sec;
        tl.out_point_sec = self.out_point_sec;
        tl.set_playhead(self.playhead_sec);
        let first_clip = tl.tracks.iter().flat_map(|t| t.clips.iter()).next().map(|c| c.id);
        tl.select_clip(first_clip);
        (tl, self.media_bin)
    }

    pub fn save_to_path(&self, path: &Path) -> Result<(), String> {
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("Project serialize error: {e}"))?;
        std::fs::write(path, json).map_err(|e| format!("Project write error: {e}"))
    }

    pub fn load_from_path(path: &Path) -> Result<Self, String> {
        let raw = std::fs::read_to_string(path).map_err(|e| format!("Project read error: {e}"))?;
        serde_json::from_str(&raw).map_err(|e| format!("Project JSON parse error: {e}"))
    }
}

fn transition_to_str(t: TransitionKind) -> &'static str {
    match t {
        TransitionKind::None => "none",
        TransitionKind::Crossfade => "crossfade",
        TransitionKind::WipeLeft => "wipe-left",
        TransitionKind::WipeUp => "wipe-up",
        TransitionKind::DipToBlack => "dip-black",
    }
}

fn str_to_transition(s: &str) -> TransitionKind {
    match s {
        "crossfade" => TransitionKind::Crossfade,
        "wipe-left" => TransitionKind::WipeLeft,
        "wipe-up" => TransitionKind::WipeUp,
        "dip-black" => TransitionKind::DipToBlack,
        _ => TransitionKind::None,
    }
}

fn preset_to_str(p: GradePreset) -> &'static str {
    match p {
        GradePreset::None => "none",
        GradePreset::Cinematic => "cinematic",
        GradePreset::Noir => "noir",
        GradePreset::Warm => "warm",
        GradePreset::Vintage => "vintage",
    }
}

fn str_to_preset(s: &str) -> GradePreset {
    match s {
        "cinematic" => GradePreset::Cinematic,
        "noir" => GradePreset::Noir,
        "warm" => GradePreset::Warm,
        "vintage" => GradePreset::Vintage,
        _ => GradePreset::None,
    }
}

#[allow(dead_code)]
fn _marker_ref(_m: &TimelineMarker) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compositor::build_sample_timeline;

    #[test]
    fn slproj_json_roundtrip_preserves_tracks_solo_markers_and_in_out() {
        let mut tl = build_sample_timeline();
        tl.toggle_track_solo(1);
        tl.add_marker(2.5, "Intro Beat");
        tl.set_in_point(1.0);
        tl.set_out_point(8.5);
        let doc = SlprojDocument::from_state(&tl, Vec::new());

        let tmp = std::env::temp_dir().join(format!(
            "slintrust_vs_roundtrip_{}.slproj",
            std::process::id()
        ));
        doc.save_to_path(&tmp).expect("save slproj");
        let loaded = SlprojDocument::load_from_path(&tmp).expect("load slproj");
        let _ = std::fs::remove_file(&tmp);

        let (restored, _) = loaded.into_timeline_and_assets();
        assert_eq!(restored.tracks.len(), tl.tracks.len());
        assert!(restored.tracks[1].solo);
        assert_eq!(restored.markers.len(), 1);
        assert_eq!(restored.markers[0].label, "Intro Beat");
        assert_eq!(restored.in_point_sec, Some(1.0));
        assert_eq!(restored.out_point_sec, Some(8.5));
    }
}
