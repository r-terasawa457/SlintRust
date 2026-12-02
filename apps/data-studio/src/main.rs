#![cfg_attr(
    all(not(debug_assertions), target_os = "windows", feature = "windows-gui-subsystem"),
    windows_subsystem = "windows"
)]

mod controller;
mod db;
mod lazy_model;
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
use rusqlite::Connection;
use slint::{ComponentHandle, Model, Timer, TimerMode};
use ui_kit::dynamic_table::DynamicTableState;

use crate::controller::{DataStudioController, DataStudioServices};
use crate::db::{execute_sql_query, export_table_to_csv};
use crate::lazy_model::{LazyDynamicTableModel, materialize_eager_vec_model};

slint::include_modules!();

const APP_ID: &str = "dev.slintrust.data-studio";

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
    // 1. SQLite bundled bulk insert + SELECT of 100,000 rows x 12 columns
    let conn = Connection::open_in_memory()?;
    conn.execute_batch(
        "
        PRAGMA synchronous = OFF;
        PRAGMA journal_mode = MEMORY;
        CREATE TABLE bench_100k (
            id INTEGER PRIMARY KEY,
            c1 TEXT, c2 TEXT, c3 TEXT,
            n1 INTEGER, n2 INTEGER, n3 REAL, n4 REAL,
            n5 REAL, n6 REAL, tag TEXT, status TEXT
        );
        ",
    )?;

    let t_ins = Instant::now();
    {
        let tx = conn.unchecked_transaction()?;
        let mut stmt = tx.prepare(
            "INSERT INTO bench_100k (c1,c2,c3,n1,n2,n3,n4,n5,n6,tag,status)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
        )?;
        for i in 0..100_000i64 {
            stmt.execute(rusqlite::params![
                format!("region-{}", i % 8),
                format!("svc-{}", i % 20),
                format!("ノード-{:04}", i % 500),
                i,
                (i * 17) % 10_000,
                (i % 1000) as f64 * 0.37,
                12.5 + (i % 90) as f64,
                50.0 + (i % 40) as f64,
                0.01 * (i % 100) as f64,
                "prod",
                if i % 13 == 0 { "Warn" } else { "OK" },
            ])?;
        }
        drop(stmt);
        tx.commit()?;
    }
    let insert_ms = t_ins.elapsed().as_secs_f64() * 1000.0;

    let query_res = execute_sql_query(&conn, "SELECT * FROM bench_100k")?;
    println!(
        "BENCH sqlite_100k_x12 rows={} cols={} insert_ms={insert_ms:.2} query_ms={:.2}",
        query_res.rows.len(),
        query_res.columns.len(),
        query_res.elapsed_ms
    );

    let table_state = DynamicTableState::from_data(query_res.columns, query_res.rows, query_res.rowids);

    // 2. Direct comparison: Eager nested VecModel<DynamicGridRow> vs LazyDynamicTableModel
    let t_eager = Instant::now();
    let eager_model = materialize_eager_vec_model(&table_state);
    let eager_ms = t_eager.elapsed().as_secs_f64() * 1000.0;
    let eager_rows = eager_model.row_count();
    drop(eager_model);

    let shared_table = Rc::new(RefCell::new(table_state));
    let t_lazy = Instant::now();
    let lazy_model = LazyDynamicTableModel::new(shared_table.clone());
    let mut visible_cells_read = 0usize;
    for r in 0..30usize {
        if let Some(row) = lazy_model.row_data(r) {
            visible_cells_read += row.cells.row_count();
        }
    }
    let lazy_ms = t_lazy.elapsed().as_secs_f64() * 1000.0;
    let speedup_x = eager_ms / lazy_ms.max(1e-4);
    println!(
        "BENCH dynamic_model_100k_x12 eager_rows={eager_rows} eager_ms={eager_ms:.2} lazy_30row_viewport_ms={lazy_ms:.3} visible_cells={visible_cells_read} speedup_x={speedup_x:.1}"
    );

    // 3. 8-bin numeric histogram over 100,000 rows
    let t_hist = Instant::now();
    let stats = shared_table
        .borrow()
        .compute_column_stats(6, 8)
        .expect("histogram stats");
    let hist_ms = t_hist.elapsed().as_secs_f64() * 1000.0;
    println!(
        "BENCH histogram_100k col={} numeric={} bins={} elapsed_ms={hist_ms:.2}",
        stats.column_name,
        stats.numeric_count,
        stats.bins.len()
    );

    // 4. CSV export of 50,000 rows
    let csv_tmp = std::env::temp_dir().join(format!(
        "slintrust_ds_bench_{}.csv",
        std::process::id()
    ));
    let t_csv = Instant::now();
    let exported = {
        let mut tbl = shared_table.borrow_mut();
        tbl.set_filter(Some(ui_kit::dynamic_table::ColumnFilter {
            col_index: 4,
            op: ui_kit::dynamic_table::FilterOperator::LessThan,
            value: "50000".into(),
        }));
        export_table_to_csv(&tbl, &csv_tmp)?
    };
    let csv_ms = t_csv.elapsed().as_secs_f64() * 1000.0;
    let _ = std::fs::remove_file(&csv_tmp);
    println!("BENCH csv_export_50k rows={exported} elapsed_ms={csv_ms:.2}");

    println!("BENCH data_studio status=ok");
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

    let log_dir = DiagnosticLogger::default_log_dir("DataStudio");
    install_panic_diagnostic_hook(log_dir.clone(), "data-studio");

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
    let ui = DataStudioWindow::new()?;
    let controller = Rc::new(DataStudioController::attach(
        &ui,
        DataStudioServices {
            settings_path: resolve_app_settings_path("DataStudio", "data-studio.toml"),
            clipboard: Arc::new(SystemClipboard::new()),
            logger: DiagnosticLogger::new(log_dir.join("data-studio.log"), 512 * 1024, 128),
            tokio_handle: Some(rt.handle().clone()),
        },
    ));
    let startup_ms = boot_t0.elapsed().as_secs_f64() * 1000.0;

    if opts.perf_probe {
        controller.select_table_direct(&ui, "wide_analytics_16col");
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
        let frames_buf = probe_frames.clone();
        probe_timer.start(TimerMode::Repeated, Duration::from_millis(16), move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let t0 = Instant::now();
            // Exercise synchronized horizontal scroll during probe
            let cur = ui.get_grid_scroll_x();
            ui.set_grid_scroll_x((cur + 8.0) % 480.0);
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
                    "PERF_PROBE app=data-studio startup_ms={startup_ms:.1} frames={} elapsed_s={:.3} effective_fps={:.2} step_avg_ms={:.3} step_p95_ms={:.3} vm_rss_mib={:.1}",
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
