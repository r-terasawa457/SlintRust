#![cfg_attr(
    all(not(debug_assertions), target_os = "windows", feature = "windows-gui-subsystem"),
    windows_subsystem = "windows"
)]

mod compositor;
mod controller;
mod exporter;
mod media_io;
mod project;
mod snapshot;
#[cfg(test)]
mod ui_tests;
#[cfg(feature = "wgpu-preview")]
mod wgpu_preview;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use app_core::settings::resolve_app_settings_path;
use desktop_integration::diagnostics::{DiagnosticLogger, install_panic_diagnostic_hook};
use desktop_integration::single_instance::{InstanceAcquireResult, SingleInstanceGuard};
use slint::{ComponentHandle, Timer, TimerMode};
use ui_kit::timeline_state::{ColorGrade, TimelineClip, TimelineState, TrackKind, TransitionKind};

use crate::compositor::{build_sample_timeline, compose_frame};
use crate::controller::{VideoStudioController, VideoStudioServices};
use crate::exporter::{export_animated_gif, export_wav_mixdown};

slint::include_modules!();

const APP_ID: &str = "dev.slintrust.video-studio";

#[derive(Debug, Default)]
struct CliOptions {
    bench: bool,
    perf_probe: bool,
    redraw_frames: usize,
    auto_exit_ms: Option<u64>,
    snapshot_dir: Option<PathBuf>,
    allow_multiple: bool,
}

fn parse_cli_args() -> CliOptions {
    let mut opts = CliOptions {
        redraw_frames: 60,
        ..Default::default()
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bench" => opts.bench = true,
            "--perf-probe" => opts.perf_probe = true,
            "--allow-multiple" => opts.allow_multiple = true,
            "--redraw-frames" => {
                if let Some(v) = args.next().and_then(|s| s.parse::<usize>().ok()) {
                    opts.redraw_frames = v.max(1);
                }
            }
            "--auto-exit-ms" => {
                if let Some(v) = args.next().and_then(|s| s.parse::<u64>().ok()) {
                    opts.auto_exit_ms = Some(v);
                }
            }
            "--snapshot" => {
                if let Some(dir) = args.next() {
                    opts.snapshot_dir = Some(PathBuf::from(dir));
                }
            }
            _ => {}
        }
    }
    opts
}

fn run_headless_bench() -> Result<(), Box<dyn std::error::Error>> {
    let tl = build_sample_timeline();
    let empty_imgs = HashMap::new();

    // 1. CPU RGBA8 multi-track composition at 640x360 (preview, 30 frames)
    let t_360 = Instant::now();
    for f in 0..30 {
        let _ = compose_frame(&tl, 2.0 + f as f64 / 30.0, 640, 360, &empty_imgs);
    }
    let ms_360 = t_360.elapsed().as_secs_f64() * 1000.0;
    println!(
        "BENCH compositor_360p_30f total_ms={ms_360:.2} avg_ms={:.2} fps={:.1}",
        ms_360 / 30.0,
        30.0 / (ms_360 / 1000.0).max(1e-6)
    );

    // 2. CPU RGBA8 multi-track composition at 1280x720 (HD, 10 frames)
    let t_720 = Instant::now();
    for f in 0..10 {
        let _ = compose_frame(&tl, 2.0 + f as f64 / 30.0, 1280, 720, &empty_imgs);
    }
    let ms_720 = t_720.elapsed().as_secs_f64() * 1000.0;
    println!(
        "BENCH compositor_720p_10f total_ms={ms_720:.2} avg_ms={:.2} fps={:.1}",
        ms_720 / 10.0,
        10.0 / (ms_720 / 1000.0).max(1e-6)
    );

    // 3. Pure-Rust 24-frame Animated GIF export + Stereo 44.1kHz WAV mixdown
    let mut short_tl = build_sample_timeline();
    for tr in &mut short_tl.tracks {
        tr.clips.truncate(1);
        if let Some(c) = tr.clips.first_mut() {
            c.start_sec = 0.0;
            c.duration_sec = 2.0;
        }
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let gif_tmp = std::env::temp_dir().join(format!("slintrust_vs_bench_{}.gif", std::process::id()));
    let t_gif = Instant::now();
    let gif_frames = export_animated_gif(&short_tl, &empty_imgs, &gif_tmp, 320, 180, 12, &cancel, |_, _, _| {})?;
    let gif_ms = t_gif.elapsed().as_secs_f64() * 1000.0;
    let gif_bytes = std::fs::metadata(&gif_tmp)?.len();
    let _ = std::fs::remove_file(&gif_tmp);

    let wav_tmp = std::env::temp_dir().join(format!("slintrust_vs_bench_{}.wav", std::process::id()));
    let t_wav = Instant::now();
    let wav_samples = export_wav_mixdown(&short_tl, &wav_tmp, 44_100, &cancel)?;
    let wav_ms = t_wav.elapsed().as_secs_f64() * 1000.0;
    let _ = std::fs::remove_file(&wav_tmp);

    println!(
        "BENCH export_pure_rust gif_frames={gif_frames} gif_bytes={gif_bytes} gif_ms={gif_ms:.2} wav_samples={wav_samples} wav_ms={wav_ms:.2}"
    );

    // 4. 1,000-clip timeline active-clip query stress test
    let mut big_tl = TimelineState::new(30.0);
    let tr = big_tl.add_track("V1", TrackKind::Video);
    for i in 0..1000 {
        big_tl.add_clip(TimelineClip {
            id: 0,
            track_id: tr,
            label: format!("Clip {i}"),
            source_id: "scene_cyber".into(),
            start_sec: i as f64 * 2.0,
            duration_sec: 1.9,
            source_offset_sec: 0.0,
            color_hex: "#2563eb".into(),
            transition_in: TransitionKind::None,
            transition_dur_sec: 0.0,
            grade: ColorGrade::default(),
            overlay_text: String::new(),
            opacity: 1.0,
            volume: 1.0,
            waveform_peaks: Vec::new(),
        });
    }
    let t_q = Instant::now();
    let mut hits = 0usize;
    for i in 0..1000 {
        hits += big_tl.active_clips_at(i as f64 * 2.0 + 0.5).len();
    }
    let q_ms = t_q.elapsed().as_secs_f64() * 1000.0;
    println!("BENCH timeline_1k_clips queries=1000 hits={hits} elapsed_ms={q_ms:.2}");
    println!("BENCH video_studio status=ok");
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let opts = parse_cli_args();
    if opts.bench {
        return run_headless_bench();
    }
    if let Some(dir) = opts.snapshot_dir.as_deref() {
        return snapshot::run_snapshots(dir);
    }

    let log_dir = DiagnosticLogger::default_log_dir("VideoStudio");
    install_panic_diagnostic_hook(log_dir.clone(), "video-studio");

    let _single_instance = if opts.perf_probe || opts.allow_multiple {
        None
    } else {
        match SingleInstanceGuard::acquire(APP_ID, Vec::new()) {
            Ok(InstanceAcquireResult::Primary(guard)) => Some(guard),
            Ok(InstanceAcquireResult::Secondary { forwarded }) => {
                println!("SINGLE_INSTANCE role=secondary forwarded={forwarded}");
                return Ok(());
            }
            Err(_) => None,
        }
    };

    let _ = slint::set_xdg_app_id(APP_ID);

    #[cfg(feature = "wgpu-preview")]
    let wgpu_selected = wgpu_preview::select_wgpu_backend().is_ok();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;

    let boot_t0 = Instant::now();
    let ui = VideoStudioWindow::new()?;

    #[cfg(feature = "wgpu-preview")]
    let gpu_params = if wgpu_selected {
        let params = Arc::new(std::sync::Mutex::new(wgpu_preview::GpuPreviewParams::default()));
        if wgpu_preview::attach_wgpu_preview(&ui, params.clone()).is_ok() {
            Some(params)
        } else {
            None
        }
    } else {
        None
    };

    let controller = VideoStudioController::attach(
        &ui,
        VideoStudioServices {
            settings_path: resolve_app_settings_path("VideoStudio", "video-studio.toml"),
            logger: DiagnosticLogger::new(log_dir.join("video-studio.log"), 512 * 1024, 128),
            tokio_handle: Some(rt.handle().clone()),
            #[cfg(feature = "wgpu-preview")]
            gpu_params,
        },
    );
    let startup_ms = boot_t0.elapsed().as_secs_f64() * 1000.0;

    if !opts.perf_probe {
        controller.restore_window_size(&ui);
    }

    {
        let ui_weak = ui.as_weak();
        let ctrl = controller.clone();
        let perf_probe = opts.perf_probe;
        ui.window().on_close_requested(move || {
            if perf_probe {
                return slint::CloseRequestResponse::HideWindow;
            }
            if let Some(ui) = ui_weak.upgrade() {
                ctrl.request_close(&ui)
            } else {
                slint::CloseRequestResponse::HideWindow
            }
        });
    }

    let probe_timer = Timer::default();
    let probe_frames = Rc::new(RefCell::new(Vec::<f64>::new()));
    let probe_started = Instant::now();
    let probe_limit = opts.redraw_frames;
    if opts.perf_probe {
        let ui_weak = ui.as_weak();
        let ctrl = controller.clone();
        let frames_buf = probe_frames.clone();
        probe_timer.start(TimerMode::Repeated, Duration::from_millis(16), move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let t0 = Instant::now();
            ctrl.step_probe_frame(&ui);
            ui.window().request_redraw();
            let step_ms = t0.elapsed().as_secs_f64() * 1000.0;

            let mut buf = frames_buf.borrow_mut();
            buf.push(step_ms);
            if buf.len() >= probe_limit {
                let elapsed = probe_started.elapsed().as_secs_f64();
                let fps = buf.len() as f64 / elapsed.max(1e-6);
                let avg = buf.iter().sum::<f64>() / buf.len() as f64;
                let mut sorted = buf.clone();
                sorted.sort_by(|a, b| a.total_cmp(b));
                let p95 = sorted[((sorted.len() * 95) / 100).min(sorted.len() - 1)];
                let rss = controller::read_process_rss_mib().unwrap_or(0.0);
                let mode = if ui.get_wgpu_active() { "wgpu30" } else { "cpu-rgba8" };
                println!(
                    "PERF_PROBE app=video-studio mode={mode} startup_ms={startup_ms:.1} frames={} elapsed_s={:.3} effective_fps={:.2} step_avg_ms={:.3} step_p95_ms={:.3} vm_rss_mib={:.1}",
                    buf.len(),
                    elapsed,
                    fps,
                    avg,
                    p95,
                    rss
                );
                let _ = slint::quit_event_loop();
            }
        });
    }

    let exit_timer = Timer::default();
    if let Some(ms) = opts.auto_exit_ms {
        exit_timer.start(TimerMode::SingleShot, Duration::from_millis(ms), move || {
            let _ = slint::quit_event_loop();
        });
    }

    ui.show()?;
    slint::run_event_loop()?;
    ui.hide()?;
    Ok(())
}
