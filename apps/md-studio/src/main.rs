#![cfg_attr(
    all(not(debug_assertions), target_os = "windows", feature = "windows-gui-subsystem"),
    windows_subsystem = "windows"
)]

mod controller;
mod markdown;
mod snapshot;
#[cfg(test)]
mod ui_tests;
mod vault;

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

use crate::controller::{StudioController, StudioServices};
use crate::markdown::parse_markdown_document;
use crate::vault::{VaultNote, VaultState};

slint::include_modules!();

const APP_ID: &str = "dev.slintrust.md-studio";

#[derive(Debug, Default)]
struct CliOptions {
    bench: bool,
    perf_probe: bool,
    redraw_frames: usize,
    auto_exit_ms: Option<u64>,
    snapshot_dir: Option<PathBuf>,
    allow_multiple: bool,
    vault_dir: Option<PathBuf>,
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
            other if !other.starts_with("--") && opts.vault_dir.is_none() => {
                opts.vault_dir = Some(PathBuf::from(other));
            }
            _ => {}
        }
    }
    opts
}

fn run_headless_bench() -> Result<(), Box<dyn std::error::Error>> {
    // 1. Parse a 10,000-line (~450 KB) mixed Japanese/English Markdown document
    let mut big_md = String::with_capacity(500_000);
    for section in 0..500 {
        big_md.push_str(&format!("# セクション {section}: Slint + Rust 実践設計\n\n"));
        big_md.push_str("本文テキスト: [[リンク先ノート]] #slint #rust #performance\n\n");
        big_md.push_str("> 引用ブロック: Wayland 環境での日本語 IME 変換確定とフォーカス制御。\n\n");
        big_md.push_str("- [ ] 未完了タスク項目\n- [x] 完了済みタスク項目\n\n");
        big_md.push_str("```rust\nfn render_block(idx: usize) -> usize { idx * 2 }\n```\n\n");
        big_md.push_str("| 項目 | 値 |\n| --- | --- |\n| FPS | 60.0 |\n\n---\n\n");
    }
    let lines = big_md.lines().count();
    let bytes = big_md.len();

    let t0 = Instant::now();
    let parsed = parse_markdown_document(&big_md);
    let parse_ms = t0.elapsed().as_secs_f64() * 1000.0;
    println!(
        "BENCH md_parse_large lines={lines} bytes={bytes} blocks={} outline={} elapsed_ms={parse_ms:.2}",
        parsed.blocks.len(),
        parsed.outline.len()
    );

    // 2. Build 500-note synthetic vault + backlinks + full-text search
    let mut notes = Vec::with_capacity(500);
    for i in 0..500 {
        let target = format!("Note {}", (i + 1) % 500);
        let body = format!(
            "# Note {i}\n\n#tag{} #rust\n\nリンク: [[{target}]]\n\nKubuntu 26.04 LTS Wayland 実機検証と日本語検索ベンチマーク #{i}\n",
            i % 12
        );
        notes.push(VaultNote::from_text(
            format!("n-{i}"),
            format!("dir-{}", i % 10),
            format!("Note {i}"),
            body,
            None,
        ));
    }
    let mut vault = VaultState::sample_vault();
    vault.notes = notes;

    let t1 = Instant::now();
    vault.rebuild_backlinks();
    let backlink_ms = t1.elapsed().as_secs_f64() * 1000.0;
    println!(
        "BENCH md_vault_backlinks notes=500 targets={} elapsed_ms={backlink_ms:.2}",
        vault.backlinks.len()
    );

    let t2 = Instant::now();
    let hits = vault.search_full_text("日本語検索");
    let search_ms = t2.elapsed().as_secs_f64() * 1000.0;
    println!(
        "BENCH md_vault_search notes=500 hits={} elapsed_ms={search_ms:.2}",
        hits.len()
    );

    println!("BENCH md_studio status=ok");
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

    let log_dir = DiagnosticLogger::default_log_dir("MdStudio");
    install_panic_diagnostic_hook(log_dir.clone(), "md-studio");

    let _single_instance = if opts.perf_probe || opts.allow_multiple {
        None
    } else {
        match SingleInstanceGuard::acquire(
            APP_ID,
            opts.vault_dir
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
    let ui = MdStudioWindow::new()?;
    let controller = Rc::new(StudioController::attach(
        &ui,
        StudioServices {
            settings_path: resolve_app_settings_path("MdStudio", "md-studio.toml"),
            clipboard: Arc::new(SystemClipboard::new()),
            logger: DiagnosticLogger::new(log_dir.join("md-studio.log"), 512 * 1024, 128),
            initial_vault_dir: opts.vault_dir,
            tokio_handle: Some(rt.handle().clone()),
        },
    ));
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

    // External file conflict watcher timer (1.5s in normal mode)
    let watch_timer = Timer::default();
    if !opts.perf_probe {
        let ui_weak = ui.as_weak();
        let ctrl = controller.clone();
        watch_timer.start(TimerMode::Repeated, Duration::from_millis(1500), move || {
            if let Some(ui) = ui_weak.upgrade() {
                ctrl.poll_external_changes(&ui);
            }
        });
    }

    // Live GUI perf probe timer
    let probe_timer = Timer::default();
    let probe_frames = Rc::new(RefCell::new(Vec::<f64>::new()));
    let probe_started = Instant::now();
    let probe_limit = opts.redraw_frames;
    if opts.perf_probe {
        let ui_weak = ui.as_weak();
        let frames_buf = probe_frames.clone();
        probe_timer.start(TimerMode::Repeated, Duration::from_millis(16), move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let t0 = Instant::now();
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
                    "PERF_PROBE app=md-studio startup_ms={startup_ms:.1} frames={} elapsed_s={:.3} effective_fps={:.2} step_avg_ms={:.3} step_p95_ms={:.3} vm_rss_mib={:.1}",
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
