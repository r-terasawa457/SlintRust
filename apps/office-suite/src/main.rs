#![cfg_attr(
    all(not(debug_assertions), target_os = "windows", feature = "windows-gui-subsystem"),
    windows_subsystem = "windows"
)]

mod calc;
mod controller;
mod pdf_export;
mod slides;
mod snapshot;
#[cfg(test)]
mod ui_tests;
mod writer;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use app_core::settings::resolve_app_settings_path;
use std::sync::Arc;
use desktop_integration::clipboard::SystemClipboard;
use desktop_integration::diagnostics::{DiagnosticLogger, install_panic_diagnostic_hook};
use desktop_integration::single_instance::{InstanceAcquireResult, SingleInstanceGuard};
use slint::{ComponentHandle, Timer, TimerMode};

use crate::calc::{CalcSheet, CellCoord, NumberFormat};
use crate::controller::{OfficeSuiteController, OfficeSuiteServices};
use crate::pdf_export::{export_slides_pdf_bytes, export_writer_pdf_bytes};
use crate::slides::SlideDeck;
use crate::writer::{BlockKind, TextAlign, WriterDocument};

slint::include_modules!();

const APP_ID: &str = "dev.slintrust.office-suite";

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
    // 1. 10,000-cell Calc dependency-graph recalculation (2,000 rows x 5 cols: 3 values + SUM + growth)
    let mut sheet = CalcSheet::new("Bench10k", 2005, 6);
    for r in 0..2000 {
        let r1 = r + 1;
        sheet.set_raw_no_recalc(CellCoord { row: r, col: 0 }, format!("{}", (r % 97) + 10), NumberFormat::General, false);
        sheet.set_raw_no_recalc(CellCoord { row: r, col: 1 }, format!("{}", (r % 53) + 20), NumberFormat::General, false);
        sheet.set_raw_no_recalc(CellCoord { row: r, col: 2 }, format!("{}", (r % 31) + 30), NumberFormat::General, false);
        sheet.set_raw_no_recalc(CellCoord { row: r, col: 3 }, format!("=SUM(A{r1}:C{r1})"), NumberFormat::General, false);
        sheet.set_raw_no_recalc(CellCoord { row: r, col: 4 }, format!("=D{r1}*1.08"), NumberFormat::Fixed2, false);
    }
    sheet.set_raw_no_recalc(CellCoord { row: 2000, col: 3 }, "=SUM(D1:D2000)".into(), NumberFormat::General, true);
    let t_recalc = Instant::now();
    sheet.recalculate_all();
    let recalc_ms = t_recalc.elapsed().as_secs_f64() * 1000.0;
    let grand = sheet
        .get_cell(CellCoord { row: 2000, col: 3 })
        .and_then(|c| c.value.as_number())
        .unwrap_or(0.0);
    println!(
        "BENCH calc_10k_cells cells={} recalc_ms={recalc_ms:.2} grand_total={grand:.0}",
        sheet.last_eval_count
    );

    // 2. Real XLSX export + import roundtrip (1,000 rows x 5 cols)
    let mut xlsx_sheet = CalcSheet::new("XlsxBench", 1000, 5);
    for r in 0..1000 {
        let r1 = r + 1;
        xlsx_sheet.set_raw_no_recalc(CellCoord { row: r, col: 0 }, format!("Item-{r:04}"), NumberFormat::General, false);
        xlsx_sheet.set_raw_no_recalc(CellCoord { row: r, col: 1 }, format!("{}", (r + 1) * 10), NumberFormat::General, false);
        xlsx_sheet.set_raw_no_recalc(CellCoord { row: r, col: 2 }, format!("{}", (r % 15) + 1), NumberFormat::General, false);
        xlsx_sheet.set_raw_no_recalc(CellCoord { row: r, col: 3 }, format!("=B{r1}*C{r1}"), NumberFormat::General, false);
    }
    xlsx_sheet.recalculate_all();
    let tmp_xlsx = std::env::temp_dir().join(format!("slintrust_office_bench_{}.xlsx", std::process::id()));
    let t_w = Instant::now();
    xlsx_sheet.export_xlsx(&tmp_xlsx)?;
    let xlsx_write_ms = t_w.elapsed().as_secs_f64() * 1000.0;
    let t_r = Instant::now();
    let reloaded = CalcSheet::import_xlsx(&tmp_xlsx)?;
    let xlsx_read_ms = t_r.elapsed().as_secs_f64() * 1000.0;
    let _ = std::fs::remove_file(&tmp_xlsx);
    println!(
        "BENCH xlsx_roundtrip_1k_rows write_ms={xlsx_write_ms:.2} read_ms={xlsx_read_ms:.2} reloaded_cells={}",
        reloaded.cells.len()
    );

    // 3. Writer 500-block PDF export + Slides 20-slide PDF export
    let mut big_doc = WriterDocument::sample_bilingual();
    for i in 0..490 {
        big_doc.push(
            BlockKind::Paragraph,
            format!("Benchmark paragraph block #{i}: pure-Rust A4 layout and pdf-writer streaming."),
            false,
            false,
            11.0,
            TextAlign::Left,
            "#1e293b",
        );
    }
    let t_wpdf = Instant::now();
    let w_pdf = export_writer_pdf_bytes(&big_doc);
    let w_pdf_ms = t_wpdf.elapsed().as_secs_f64() * 1000.0;

    let mut big_deck = SlideDeck::sample_deck();
    while big_deck.slides.len() < 20 {
        let _ = big_deck.duplicate_slide(0);
    }
    let t_spdf = Instant::now();
    let s_pdf = export_slides_pdf_bytes(&big_deck);
    let s_pdf_ms = t_spdf.elapsed().as_secs_f64() * 1000.0;

    println!(
        "BENCH pdf_export writer_500blk_ms={w_pdf_ms:.2} writer_bytes={} slides_20_ms={s_pdf_ms:.2} slides_bytes={}",
        w_pdf.len(),
        s_pdf.len()
    );
    println!("BENCH office_suite status=ok");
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

    let log_dir = DiagnosticLogger::default_log_dir("OfficeSuite");
    install_panic_diagnostic_hook(log_dir.clone(), "office-suite");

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

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;

    let boot_t0 = Instant::now();
    let ui = OfficeSuiteWindow::new()?;
    let controller = OfficeSuiteController::attach(
        &ui,
        OfficeSuiteServices {
            settings_path: resolve_app_settings_path("OfficeSuite", "office-suite.toml"),
            logger: DiagnosticLogger::new(log_dir.join("office-suite.log"), 512 * 1024, 128),
            tokio_handle: Some(rt.handle().clone()),
            clipboard: Arc::new(SystemClipboard::new()),
        },
    );
    let startup_ms = boot_t0.elapsed().as_secs_f64() * 1000.0;

    if opts.perf_probe {
        controller.set_mode_direct(&ui, "calc");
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
            let tick = frames_buf.borrow().len();
            let t0 = Instant::now();
            ctrl.step_probe_calc(&ui, tick);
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
                    "PERF_PROBE app=office-suite startup_ms={startup_ms:.1} frames={} elapsed_s={:.3} effective_fps={:.2} step_avg_ms={:.3} step_p95_ms={:.3} vm_rss_mib={:.1}",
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
