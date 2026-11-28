mod controller;
mod snapshot;

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, RenderingState};

use crate::controller::AppController;

slint::include_modules!();

#[cfg(target_os = "linux")]
fn read_memory_kb() -> (Option<u64>, Option<u64>) {
    let Ok(content) = std::fs::read_to_string("/proc/self/status") else {
        return (None, None);
    };
    let parse = |key: &str| {
        content.lines().find_map(|line| {
            line.strip_prefix(key)?
                .split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()
        })
    };
    (parse("VmRSS:"), parse("VmHWM:"))
}

#[cfg(not(target_os = "linux"))]
fn read_memory_kb() -> (Option<u64>, Option<u64>) {
    (None, None)
}

fn run_perf_probe(args: &[String], t0: Instant) -> Result<(), Box<dyn std::error::Error>> {
    let auto_exit_ms = args
        .iter()
        .position(|a| a == "--auto-exit-ms")
        .and_then(|pos| args.get(pos + 1))
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(2000);
    let backend = std::env::var("SLINT_BACKEND").unwrap_or_else(|_| "default".to_string());

    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?,
    );
    let ui = AppWindow::new()?;
    let window_new_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let _controller = AppController::attach(&ui, runtime);
    let attach_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let first_frame_ms = Rc::new(Cell::new(None::<f64>));
    let first_frame_cell = first_frame_ms.clone();
    let notifier_supported = ui
        .window()
        .set_rendering_notifier(move |state, _| {
            if matches!(state, RenderingState::AfterRendering) && first_frame_cell.get().is_none() {
                first_frame_cell.set(Some(t0.elapsed().as_secs_f64() * 1000.0));
            }
        })
        .is_ok();

    let first_tick_ms = Rc::new(Cell::new(None::<f64>));
    {
        let first_tick_ms = first_tick_ms.clone();
        slint::Timer::single_shot(Duration::ZERO, move || {
            first_tick_ms.set(Some(t0.elapsed().as_secs_f64() * 1000.0));
        });
    }

    let steady_rss = Rc::new(Cell::new(None::<u64>));
    let steady_hwm = Rc::new(Cell::new(None::<u64>));
    {
        let steady_rss = steady_rss.clone();
        let steady_hwm = steady_hwm.clone();
        slint::Timer::single_shot(Duration::from_millis(auto_exit_ms), move || {
            let (rss, hwm) = read_memory_kb();
            steady_rss.set(rss);
            steady_hwm.set(hwm);
            let _ = slint::quit_event_loop();
        });
    }

    ui.show()?;
    ui.run()?;

    println!("backend={backend}");
    println!("window_new_ms={window_new_ms:.3}");
    println!("attach_ms={attach_ms:.3}");
    if notifier_supported {
        match first_frame_ms.get() {
            Some(ms) => println!("first_frame_ms={ms:.3}"),
            None => println!("first_frame_ms=not_triggered"),
        }
    } else {
        println!("first_frame_ms=unsupported");
    }
    match first_tick_ms.get() {
        Some(ms) => println!("first_event_loop_tick_ms={ms:.3}"),
        None => println!("first_event_loop_tick_ms=not_triggered"),
    }
    println!(
        "steady_rss_kb={}",
        steady_rss
            .get()
            .map(|v| v.to_string())
            .unwrap_or_else(|| "n/a".to_string())
    );
    println!(
        "steady_hwm_kb={}",
        steady_hwm
            .get()
            .map(|v| v.to_string())
            .unwrap_or_else(|| "n/a".to_string())
    );
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let t0 = Instant::now();
    let args: Vec<String> = std::env::args().collect();

    if let Some(pos) = args.iter().position(|a| a == "--snapshot") {
        let out_dir = args
            .get(pos + 1)
            .map(String::as_str)
            .unwrap_or("_agents/working/snapshots-p32");
        return snapshot::run_snapshots(Path::new(out_dir));
    }

    if args.iter().any(|a| a == "--perf-probe") {
        return run_perf_probe(&args, t0);
    }

    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?,
    );

    let ui = AppWindow::new()?;
    let _controller = AppController::attach(&ui, runtime);
    ui.run()?;
    Ok(())
}
