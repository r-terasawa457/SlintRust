#![cfg_attr(
    all(not(debug_assertions), target_os = "windows", feature = "windows-gui-subsystem"),
    windows_subsystem = "windows"
)]

mod controller;
mod engine;
mod snapshot;
#[cfg(test)]
mod ui_tests;

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::{Duration, Instant};

use app_core::settings::resolve_app_settings_path;
use desktop_integration::clipboard::SystemClipboard;
use desktop_integration::diagnostics::{DiagnosticLogger, install_panic_diagnostic_hook};
use desktop_integration::single_instance::{InstanceAcquireResult, SingleInstanceGuard};
use slint::{ComponentHandle, Timer, TimerMode};
use ui_kit::realtime_plot::{PlotSeriesConfig, RealtimePlotEngine};

use crate::controller::{PLOT_HEIGHT, PLOT_WIDTH, WorkbenchController, WorkbenchServices};
use crate::engine::{
    LogFilterSpec, LogTabSession, SeverityLevel, execute_search, generate_synthetic_logs,
};

slint::include_modules!();

const APP_ID: &str = "dev.slintrust.log-workbench";

#[derive(Debug, Default)]
struct CliOptions {
    bench: bool,
    perf_probe: bool,
    redraw_frames: usize,
    auto_exit_ms: Option<u64>,
    snapshot_dir: Option<PathBuf>,
    allow_multiple: bool,
    open_file: Option<PathBuf>,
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
            other if !other.starts_with("--") && opts.open_file.is_none() => {
                opts.open_file = Some(PathBuf::from(other));
            }
            _ => {}
        }
    }
    opts
}

fn run_headless_bench() -> Result<(), Box<dyn std::error::Error>> {
    // 1. Parse + index 200,000 mixed JSONL + plaintext lines
    let t0 = Instant::now();
    let entries = generate_synthetic_logs(200_000, 1);
    let parse_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let lines_per_sec = entries.len() as f64 / (parse_ms / 1000.0).max(1e-6);
    println!(
        "BENCH log_parse_200k lines={} elapsed_ms={parse_ms:.2} lines_per_sec={lines_per_sec:.0}",
        entries.len()
    );

    // 2. Regex + facet search across 200,000 lines
    let active_gen = AtomicU64::new(1);
    let bookmarks = HashSet::new();
    let filter = LogFilterSpec {
        level_mask: SeverityLevel::Error.bit(),
        query: "タイムアウト|timeout|upstream".into(),
        use_regex: true,
        ..Default::default()
    };
    let search_res = execute_search(&entries, &filter, &bookmarks, 1, &active_gen);
    println!(
        "BENCH log_regex_search_200k hits={} elapsed_ms={:.2}",
        search_res.visible_indices.len(),
        search_res.elapsed_ms
    );

    // 3. Incremental append (20 batches x 1,000 lines)
    let mut tab = LogTabSession::from_synthetic("bench", "bench.jsonl", 50_000);
    let t2 = Instant::now();
    let mut total_added = 0usize;
    for b in 0..20u64 {
        let batch = generate_synthetic_logs(1_000, 50_001 + b * 1_000);
        let (_, added) = tab.append_entries(batch);
        total_added += added;
    }
    let append_ms = t2.elapsed().as_secs_f64() * 1000.0;
    println!(
        "BENCH log_incremental_append batches=20 added={} total_ms={append_ms:.2} avg_batch_ms={:.3}",
        total_added,
        append_ms / 20.0
    );

    // 4. Ingestion rate RealtimePlotEngine rasterization
    let mut plot = RealtimePlotEngine::new(
        vec![
            PlotSeriesConfig::new("Total", "", [59, 130, 246, 255]),
            PlotSeriesConfig::new("WARN", "", [245, 158, 11, 255]),
            PlotSeriesConfig::new("ERROR", "", [239, 68, 68, 255]),
        ],
        120,
    );
    for i in 0..120 {
        let t = i as f32 * 0.2;
        plot.push_frame(&[200.0 + t.sin() * 40.0, 25.0, 5.0]);
    }
    let t3 = Instant::now();
    let mut checksum = 0u64;
    for f in 0..120 {
        let t = (120 + f) as f32 * 0.2;
        plot.push_frame(&[200.0 + t.sin() * 40.0, 25.0, 5.0]);
        let rgba = plot.render_rgba(PLOT_WIDTH, PLOT_HEIGHT, true, Some(0.5));
        checksum = checksum.wrapping_add(rgba[0] as u64);
    }
    let plot_ms = t3.elapsed().as_secs_f64() * 1000.0;
    println!(
        "BENCH log_plot_raster frames=120 avg_ms={:.3} checksum={checksum}",
        plot_ms / 120.0
    );

    println!("BENCH log_workbench status=ok");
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

    let log_dir = DiagnosticLogger::default_log_dir("LogWorkbench");
    install_panic_diagnostic_hook(log_dir.clone(), "log-workbench");

    let _single_instance = if opts.perf_probe || opts.allow_multiple {
        None
    } else {
        match SingleInstanceGuard::acquire(
            APP_ID,
            opts.open_file
                .iter()
                .map(|p| p.display().to_string())
                .collect(),
        ) {
            Ok(InstanceAcquireResult::Primary(guard)) => Some(guard),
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
    let ui = LogWorkbenchWindow::new()?;
    let controller = Rc::new(WorkbenchController::attach(
        &ui,
        WorkbenchServices {
            settings_path: resolve_app_settings_path("LogWorkbench", "log-workbench.toml"),
            clipboard: Arc::new(SystemClipboard::new()),
            logger: DiagnosticLogger::new(log_dir.join("log-workbench.log"), 512 * 1024, 128),
            tokio_handle: Some(rt.handle().clone()),
            initial_sample_lines: 100_000,
        },
    ));
    let startup_ms = boot_t0.elapsed().as_secs_f64() * 1000.0;

    if let Some(path) = opts.open_file {
        let _ = controller.open_file_path(&ui, path);
    }

    if opts.perf_probe {
        ui.invoke_toggle_live_tail();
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

    let live_timer = Timer::default();
    let probe_frames = Rc::new(RefCell::new(Vec::<f64>::new()));
    let probe_started = Instant::now();
    let probe_limit = opts.redraw_frames;
    let is_probe = opts.perf_probe;
    let interval_ms = if is_probe { 16 } else { 250 };
    {
        let ui_weak = ui.as_weak();
        let ctrl = controller.clone();
        let frames_buf = probe_frames.clone();
        live_timer.start(TimerMode::Repeated, Duration::from_millis(interval_ms), move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            if !is_probe && !ctrl.is_live_tail_active() {
                return;
            }
            let t0 = Instant::now();
            ctrl.step_live_tick(&ui);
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
                        "PERF_PROBE app=log-workbench startup_ms={startup_ms:.1} frames={} elapsed_s={:.3} effective_fps={:.2} step_avg_ms={:.3} step_p95_ms={:.3} vm_rss_mib={:.1}",
                        buf.len(),
                        elapsed,
                        fps,
                        avg,
                        p95,
                        rss
                    );
                    let _ = slint::quit_event_loop();
                }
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
