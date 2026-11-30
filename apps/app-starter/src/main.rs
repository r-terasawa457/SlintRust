#![cfg_attr(
    all(not(debug_assertions), target_os = "windows", feature = "windows-gui-subsystem"),
    windows_subsystem = "windows"
)]

mod controller;
#[cfg(test)]
mod ui_tests;
#[cfg(feature = "wgpu-embed")]
mod wgpu_canvas;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use app_core::settings::resolve_settings_path;
use desktop_integration::clipboard::SystemClipboard;
use desktop_integration::diagnostics::{DiagnosticLogger, install_panic_diagnostic_hook};
use desktop_integration::notifications::DesktopNotifier;
use desktop_integration::single_instance::{InstanceAcquireResult, SingleInstanceGuard};
use desktop_integration::tray_assets::CloseAction;
use slint::{CloseRequestResponse, ComponentHandle, Timer, TimerMode};
use ui_kit::realtime_plot::{PlotSeriesConfig, RealtimePlotEngine};

use crate::controller::{PLOT_HEIGHT, PLOT_WIDTH, StarterController, StarterServices};

slint::include_modules!();

const APP_ID: &str = "dev.slintrust.app-starter";

#[derive(Debug, Default)]
struct CliOptions {
    bench: bool,
    perf_probe: bool,
    redraw_frames: usize,
    auto_exit_ms: Option<u64>,
    allow_multiple: bool,
    no_tray: bool,
    passthrough_args: Vec<String>,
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
            "--no-tray" => opts.no_tray = true,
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
            _ => opts.passthrough_args.push(arg),
        }
    }
    opts
}

fn run_headless_bench() -> Result<(), Box<dyn std::error::Error>> {
    // 1. CPU RealtimePlotEngine benchmark (300 pts and 1,000 pts)
    for (points, frames) in [(300_usize, 300_usize), (1_000_usize, 120_usize)] {
        let mut engine = RealtimePlotEngine::new(
            vec![
                PlotSeriesConfig::new("Load", "%", [59, 130, 246, 255]),
                PlotSeriesConfig::new("Frame", "ms", [16, 185, 129, 255]),
            ],
            points,
        )
        .with_fixed_range(0.0, 100.0);

        for i in 0..points {
            let t = i as f32 * 0.1;
            engine.push_frame(&[50.0 + t.sin() * 30.0, 16.0 + t.cos() * 6.0]);
        }

        let start = Instant::now();
        let mut checksum: u64 = 0;
        for f in 0..frames {
            let t = (points + f) as f32 * 0.1;
            engine.push_frame(&[50.0 + t.sin() * 30.0, 16.0 + t.cos() * 6.0]);
            let rgba = engine.render_rgba(PLOT_WIDTH, PLOT_HEIGHT, true, Some(0.5));
            checksum = checksum.wrapping_add(rgba[0] as u64);
        }
        let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
        let avg_ms = elapsed_ms / frames as f64;
        let theoretical_fps = 1000.0 / avg_ms.max(1e-6);
        println!(
            "BENCH realtime_plot points={points} size={PLOT_WIDTH}x{PLOT_HEIGHT} frames={frames} total_ms={elapsed_ms:.2} avg_ms={avg_ms:.3} theoretical_fps={theoretical_fps:.1} checksum={checksum}"
        );
    }

    println!("BENCH app_starter status=ok");
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let opts = parse_cli_args();
    if opts.bench {
        return run_headless_bench();
    }

    let log_dir = DiagnosticLogger::default_log_dir("AppStarter");
    install_panic_diagnostic_hook(log_dir.clone(), "app-starter");

    // Single-instance check (bypassed for --perf-probe / --allow-multiple)
    let single_instance_guard = if opts.perf_probe || opts.allow_multiple {
        None
    } else {
        match SingleInstanceGuard::acquire(APP_ID, opts.passthrough_args.clone()) {
            Ok(InstanceAcquireResult::Primary(guard)) => Some(guard),
            Ok(InstanceAcquireResult::Secondary { forwarded }) => {
                println!(
                    "SINGLE_INSTANCE role=secondary forwarded={forwarded} args={:?}",
                    opts.passthrough_args
                );
                return Ok(());
            }
            Err(err) => {
                eprintln!("SingleInstance fallback (non-fatal): {err}");
                None
            }
        }
    };

    #[cfg(feature = "wgpu-embed")]
    {
        if let Err(err) = wgpu_canvas::select_wgpu_backend() {
            eprintln!("WGPU 30 backend selection failed: {err}");
        }
    }

    let _ = slint::set_xdg_app_id(APP_ID);

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;

    let ui = StarterWindow::new()?;

    #[cfg(feature = "wgpu-embed")]
    {
        if let Err(err) = wgpu_canvas::attach_wgpu_shader(&ui) {
            eprintln!("WGPU shader notifier attach failed: {err}");
        } else {
            ui.set_renderer_badge("WGPU 30 + RGBA8".into());
        }
    }

    let tray = if opts.perf_probe || opts.no_tray {
        None
    } else {
        AppTray::new().ok().map(Rc::new)
    };

    let settings_path = resolve_starter_settings_path();
    let services = StarterServices {
        settings_path,
        clipboard: Arc::new(SystemClipboard::new()),
        notifier: Arc::new(DesktopNotifier::new()),
        logger: DiagnosticLogger::new(log_dir.join("app-starter.log"), 512 * 1024, 128),
        tokio_handle: Some(rt.handle().clone()),
    };

    let controller = Rc::new(StarterController::attach(&ui, tray.clone(), services));

    if let Some(guard) = single_instance_guard.as_ref() {
        controller.set_single_instance_info(
            &ui,
            "Primary (IPC active)",
            &guard.endpoint_path().display().to_string(),
        );
    } else {
        controller.set_single_instance_info(&ui, "Bypassed (--allow-multiple / probe)", "-");
    }

    if let Some(t) = tray.as_ref() {
        controller.set_tray_visible(&ui, Some(t.as_ref()), true);
    }

    // Window close button policy: hide to tray when tray resident mode is active
    {
        let ctrl = controller.clone();
        let tray_close = tray.clone();
        ui.window().on_close_requested(move || {
            match ctrl.resolve_window_close() {
                CloseAction::HideToTray => CloseRequestResponse::HideWindow,
                CloseAction::QuitApp => {
                    if let Some(t) = tray_close.as_ref() {
                        t.set_tray_visible(false);
                        let _ = t.hide();
                    }
                    let _ = slint::quit_event_loop();
                    CloseRequestResponse::HideWindow
                }
            }
        });
    }

    // 60 FPS realtime plot update timer
    let plot_timer = Timer::default();
    let probe_frames = Rc::new(RefCell::new(Vec::<f64>::new()));
    let probe_started = Instant::now();
    let probe_limit = opts.redraw_frames;
    let is_probe = opts.perf_probe;
    {
        let ui_weak = ui.as_weak();
        let ctrl = controller.clone();
        let frames_buf = probe_frames.clone();
        plot_timer.start(TimerMode::Repeated, Duration::from_millis(16), move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let t0 = Instant::now();
            ctrl.step_plot_frame(&ui);
            ui.window().request_redraw();
            let step_ms = t0.elapsed().as_secs_f64() * 1000.0;

            if is_probe {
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
                        "PERF_PROBE frames={} elapsed_s={:.3} effective_fps={:.2} step_avg_ms={:.3} step_p95_ms={:.3} vm_rss_mib={:.1} wgpu={}",
                        buf.len(),
                        elapsed,
                        fps,
                        avg,
                        p95,
                        rss,
                        cfg!(feature = "wgpu-embed"),
                    );
                    let _ = slint::quit_event_loop();
                }
            }
        });
    }

    // Poll single-instance IPC activations every 200ms
    let ipc_timer = Timer::default();
    let guard_holder = Rc::new(single_instance_guard);
    {
        let ui_weak = ui.as_weak();
        let ctrl = controller.clone();
        let guard_ref = guard_holder.clone();
        ipc_timer.start(TimerMode::Repeated, Duration::from_millis(200), move || {
            let Some(guard) = guard_ref.as_ref() else {
                return;
            };
            let messages = guard.drain_activations();
            if messages.is_empty() {
                return;
            }
            if let Some(ui) = ui_weak.upgrade() {
                for msg in messages {
                    println!("SINGLE_INSTANCE_RECEIVED args={:?}", msg.args);
                    ctrl.record_activation(&ui, &msg.args);
                }
                let _ = ui.show();
            }
        });
    }

    // Optional auto-exit timer for automated verification runs
    let exit_timer = Timer::default();
    if let Some(ms) = opts.auto_exit_ms {
        let tray_exit = tray.clone();
        exit_timer.start(TimerMode::SingleShot, Duration::from_millis(ms), move || {
            if let Some(t) = tray_exit.as_ref() {
                t.set_tray_visible(false);
                let _ = t.hide();
            }
            let _ = slint::quit_event_loop();
        });
    }

    ui.show()?;
    slint::run_event_loop()?;
    ui.hide()?;
    if let Some(t) = tray.as_ref() {
        t.set_tray_visible(false);
        let _ = t.hide();
    }
    Ok(())
}

fn resolve_starter_settings_path() -> PathBuf {
    let base = resolve_settings_path();
    base.with_file_name("app-starter.toml")
}
