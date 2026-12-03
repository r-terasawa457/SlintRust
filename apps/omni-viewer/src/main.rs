#![cfg_attr(
    all(not(debug_assertions), target_os = "windows", feature = "windows-gui-subsystem"),
    windows_subsystem = "windows"
)]

mod controller;
mod media_engine;
mod pdf_backend;
mod sample_assets;
mod snapshot;
#[cfg(test)]
mod ui_tests;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use app_core::settings::resolve_app_settings_path;
use desktop_integration::clipboard::SystemClipboard;
use desktop_integration::diagnostics::{DiagnosticLogger, install_panic_diagnostic_hook};
use desktop_integration::single_instance::{InstanceAcquireResult, SingleInstanceGuard};
use slint::{ComponentHandle, Timer, TimerMode};

use crate::controller::{OmniViewerController, OmniViewerServices};
use crate::media_engine::{MediaEngine, decode_image_bytes, parse_markdown_blocks};
use crate::pdf_backend::rasterize_pdf_page;
use crate::sample_assets::{
    generate_sample_image_png, generate_sample_markdown, generate_sample_pdf_bytes,
};

slint::include_modules!();

const APP_ID: &str = "dev.slintrust.omni-viewer";

#[derive(Debug, Default)]
struct CliOptions {
    bench: bool,
    perf_probe: bool,
    redraw_frames: usize,
    auto_exit_ms: Option<u64>,
    snapshot_dir: Option<PathBuf>,
    allow_multiple: bool,
    open_path: Option<PathBuf>,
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
            other if !other.starts_with("--") => {
                opts.open_path = Some(PathBuf::from(other));
            }
            _ => {}
        }
    }
    opts
}

fn run_headless_bench() -> Result<(), Box<dyn std::error::Error>> {
    // 1. PDF generation (pdf-writer) + 4-page hayro rasterization (1.0x & 2.0x cold vs LRU hit)
    let t_pdf_gen = Instant::now();
    let pdf_bytes = Arc::new(generate_sample_pdf_bytes());
    let pdf_gen_ms = t_pdf_gen.elapsed().as_secs_f64() * 1000.0;

    let mut engine = MediaEngine::with_sample_library();
    let t_cold_1x = Instant::now();
    for p in 0..4 {
        let _ = engine.render_or_cached(0, p, 1.0, 0)?;
    }
    let cold_1x_ms = t_cold_1x.elapsed().as_secs_f64() * 1000.0;

    let t_hit_1x = Instant::now();
    for p in 0..4 {
        let (_, hit) = engine.render_or_cached(0, p, 1.0, 0)?;
        assert!(hit);
    }
    let hit_1x_ms = t_hit_1x.elapsed().as_secs_f64() * 1000.0;

    let t_2x = Instant::now();
    let page2x = rasterize_pdf_page(pdf_bytes, 0, 2.0)?;
    let page_2x_ms = t_2x.elapsed().as_secs_f64() * 1000.0;

    println!(
        "BENCH pdf_hayro_4pages gen_ms={pdf_gen_ms:.2} cold_1x_ms={cold_1x_ms:.2} lru_hit_1x_ms={hit_1x_ms:.3} hidpi_2x_page0_ms={page_2x_ms:.2} hidpi_px={}x{}",
        page2x.width, page2x.height
    );

    // 2. High-res 1920x1080 PNG encode + pure-Rust image decode
    let png_1080p = generate_sample_image_png(1920, 1080);
    let t_img = Instant::now();
    let decoded = decode_image_bytes(&png_1080p)?;
    let img_decode_ms = t_img.elapsed().as_secs_f64() * 1000.0;
    println!(
        "BENCH image_1080p_png bytes={} px={}x{} decode_ms={img_decode_ms:.2}",
        png_1080p.len(),
        decoded.width,
        decoded.height
    );

    // 3. Large Markdown (~5,000 lines) structured block parse
    let base_md = generate_sample_markdown();
    let big_md = base_md.repeat(180);
    let t_md = Instant::now();
    let blocks = parse_markdown_blocks(&big_md);
    let md_ms = t_md.elapsed().as_secs_f64() * 1000.0;
    println!(
        "BENCH markdown_5k_lines lines={} blocks={} parse_ms={md_ms:.2}",
        big_md.lines().count(),
        blocks.len()
    );

    // 4. 60-frame procedural video playback decode throughput
    let t_vid = Instant::now();
    for f in 0..60 {
        let _ = engine.render_or_cached(3, f, 1.0, 0)?;
    }
    let vid_ms = t_vid.elapsed().as_secs_f64() * 1000.0;
    let vid_fps = 60.0 / (vid_ms / 1000.0).max(1e-6);
    println!(
        "BENCH video_60frames_360p total_ms={vid_ms:.2} avg_frame_ms={:.2} throughput_fps={vid_fps:.1}",
        vid_ms / 60.0
    );

    println!("BENCH omni_viewer status=ok");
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

    let log_dir = DiagnosticLogger::default_log_dir("OmniViewer");
    install_panic_diagnostic_hook(log_dir.clone(), "omni-viewer");

    let forward_args: Vec<String> = opts
        .open_path
        .as_ref()
        .map(|p| vec![p.to_string_lossy().to_string()])
        .unwrap_or_default();
    let single_instance = if opts.perf_probe || opts.allow_multiple {
        None
    } else {
        match SingleInstanceGuard::acquire(APP_ID, forward_args) {
            Ok(InstanceAcquireResult::Primary(guard)) => Some(Rc::new(guard)),
            Ok(InstanceAcquireResult::Secondary { forwarded }) => {
                println!("SINGLE_INSTANCE role=secondary forwarded={forwarded}");
                return Ok(());
            }
            Err(_) => None,
        }
    };

    let _ = slint::set_xdg_app_id(APP_ID);

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;

    let boot_t0 = Instant::now();
    let ui = OmniViewerWindow::new()?;
    let controller = OmniViewerController::attach(
        &ui,
        OmniViewerServices {
            settings_path: resolve_app_settings_path("OmniViewer", "omni-viewer.toml"),
            logger: DiagnosticLogger::new(log_dir.join("omni-viewer.log"), 512 * 1024, 128),
            tokio_handle: Some(rt.handle().clone()),
            clipboard: Arc::new(SystemClipboard::new()),
        },
    );
    let startup_ms = boot_t0.elapsed().as_secs_f64() * 1000.0;

    if let Some(path) = opts.open_path.as_deref() {
        if path.is_dir() {
            let _ = controller.open_folder_direct(&ui, path);
        } else {
            let _ = controller.open_path_direct(&ui, path);
        }
    }

    let activation_timer = Timer::default();
    if let Some(guard) = single_instance.clone() {
        let ui_weak = ui.as_weak();
        let ctrl = controller.clone();
        activation_timer.start(TimerMode::Repeated, Duration::from_millis(250), move || {
            let msgs = guard.drain_activations();
            if msgs.is_empty() {
                return;
            }
            let Some(ui) = ui_weak.upgrade() else { return };
            for msg in msgs {
                for raw in msg.args {
                    let p = PathBuf::from(&raw);
                    if p.is_dir() {
                        let _ = ctrl.open_folder_direct(&ui, &p);
                    } else if p.exists() {
                        let _ = ctrl.open_path_direct(&ui, &p);
                    }
                }
            }
            let _ = ui.show();
        });
    }

    if opts.perf_probe {
        // Switch to 60-frame video for real-time RGBA8 frame upload stress probe
        controller.select_entry_direct(&ui, 3);
    } else {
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
                println!(
                    "PERF_PROBE app=omni-viewer startup_ms={startup_ms:.1} frames={} elapsed_s={:.3} effective_fps={:.2} step_avg_ms={:.3} step_p95_ms={:.3} vm_rss_mib={:.1}",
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
