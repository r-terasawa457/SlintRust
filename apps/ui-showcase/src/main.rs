#![cfg_attr(
    all(not(debug_assertions), feature = "windows-gui-subsystem"),
    windows_subsystem = "windows"
)]

mod controller;
mod models;
mod pro_controller;
mod snapshot;
#[cfg(test)]
mod ui_tests;

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, RenderingState};
use ui_kit::color_picker::render_sv_plane_rgb8;
use ui_kit::pro_models::{DiffModelState, LogBufferState, LogLevel};
use ui_kit::table_model::DataGridState;
use ui_kit::tree_model::TreeModelState;

use crate::controller::ShowcaseController;
use crate::pro_controller::ProController;

slint::include_modules!();

fn run_bench() {
    println!("=== Phase 4-2 ui-kit Full Benchmarks ===");

    let t0 = Instant::now();
    let mut tree = TreeModelState::from_large_benchmark(10_000);
    let tree_gen_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let t1 = Instant::now();
    tree.expand_all();
    let tree_expand_ms = t1.elapsed().as_secs_f64() * 1000.0;

    let t2 = Instant::now();
    tree.set_filter("item_042");
    let tree_filter_ms = t2.elapsed().as_secs_f64() * 1000.0;

    let t3 = Instant::now();
    let mut grid = DataGridState::from_generated(10_000);
    let grid_gen_ms = t3.elapsed().as_secs_f64() * 1000.0;

    let t4 = Instant::now();
    grid.toggle_status_filter("Open");
    grid.toggle_priority_filter("High");
    grid.toggle_sort(5);
    let grid_filter_sort_ms = t4.elapsed().as_secs_f64() * 1000.0;

    let t5 = Instant::now();
    let sv_buf = render_sv_plane_rgb8(215.0, 64, 64);
    let sv_render_us = t5.elapsed().as_micros();

    let t6 = Instant::now();
    let mut logs = LogBufferState::from_generated(100_000);
    let log_gen_ms = t6.elapsed().as_secs_f64() * 1000.0;

    let t7 = Instant::now();
    logs.set_level_filter(Some(LogLevel::Error));
    let log_filter_ms = t7.elapsed().as_secs_f64() * 1000.0;

    let t8 = Instant::now();
    let diff = DiffModelState::from_sample();
    let diff_us = t8.elapsed().as_micros();

    println!("tree_10k_generate_ms={tree_gen_ms:.3}");
    println!("tree_10k_expand_all_ms={tree_expand_ms:.3}");
    println!("tree_10k_filter_ms={tree_filter_ms:.3} (matches={})", tree.visible_rows().len());
    println!("grid_10k_generate_ms={grid_gen_ms:.3}");
    println!(
        "grid_10k_facet_filter_and_sort_ms={grid_filter_sort_ms:.3} (visible={})",
        grid.visible_len()
    );
    println!("color_sv_plane_64x64_us={sv_render_us} (bytes={})", sv_buf.len());
    println!("log_100k_generate_ms={log_gen_ms:.3}");
    println!(
        "log_100k_error_filter_ms={log_filter_ms:.3} (visible={})",
        logs.visible_len()
    );
    println!(
        "diff_sample_lcs_us={diff_us} (+{} / -{})",
        diff.added_count, diff.removed_count
    );
}

fn parse_arg_str<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|pos| args.get(pos + 1))
        .map(String::as_str)
}

fn parse_arg_value<T: std::str::FromStr>(args: &[String], flag: &str) -> Option<T> {
    parse_arg_str(args, flag).and_then(|v| v.parse::<T>().ok())
}

#[cfg(any(target_os = "linux", test))]
fn parse_proc_status_kb(content: &str, key: &str) -> Option<u64> {
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix(key) {
            let num_str = rest.split_whitespace().next()?;
            return num_str.parse::<u64>().ok();
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn read_memory_kb() -> (Option<u64>, Option<u64>) {
    match std::fs::read_to_string("/proc/self/status") {
        Ok(content) => (
            parse_proc_status_kb(&content, "VmRSS:"),
            parse_proc_status_kb(&content, "VmHWM:"),
        ),
        Err(_) => (None, None),
    }
}

#[cfg(not(target_os = "linux"))]
fn read_memory_kb() -> (Option<u64>, Option<u64>) {
    (None, None)
}

fn percentile(sorted: &[f64], p: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let idx = ((sorted.len() - 1) as f64 * p).round() as usize;
    Some(sorted[idx.min(sorted.len() - 1)])
}

fn format_opt_u64(val: Option<u64>) -> String {
    val.map(|v| v.to_string())
        .unwrap_or_else(|| "n/a".to_string())
}

fn format_opt_f64(val: Option<f64>) -> String {
    val.map(|v| format!("{v:.3}"))
        .unwrap_or_else(|| "n/a".to_string())
}

fn run_perf_probe(args: &[String], t0: Instant) -> Result<(), Box<dyn std::error::Error>> {
    let section = parse_arg_str(args, "--section").unwrap_or("workspace");
    let pro_sub_tab = parse_arg_value::<i32>(args, "--pro-sub-tab").unwrap_or(0);
    let blur_enabled = !matches!(
        parse_arg_str(args, "--blur"),
        Some("off") | Some("false") | Some("0")
    );
    let redraw_frames = parse_arg_value::<usize>(args, "--redraw-frames").unwrap_or(0);
    let auto_exit_ms = parse_arg_value::<u64>(args, "--auto-exit-ms").unwrap_or(2500);
    let backend_env = std::env::var("SLINT_BACKEND").unwrap_or_else(|_| "default".to_string());

    let ui = ShowcaseWindow::new()?;
    let window_new_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let _ = slint::set_xdg_app_id("dev.slintrust.ui-showcase");
    let controller = ShowcaseController::attach(&ui);
    let _pro = ProController::attach(&ui);
    let attach_ms = t0.elapsed().as_secs_f64() * 1000.0;

    if section != "workspace" {
        controller.open_section(&ui, section);
    }
    if section == "pro" {
        ui.set_pro_sub_tab(pro_sub_tab);
    }
    ui.set_pro_blur_enabled(blur_enabled);

    let first_frame_ms = Rc::new(Cell::new(None::<f64>));
    let frame_start = Rc::new(Cell::new(None::<Instant>));
    let last_after = Rc::new(Cell::new(None::<Instant>));
    let render_samples = Rc::new(RefCell::new(Vec::<f64>::new()));
    let interval_samples = Rc::new(RefCell::new(Vec::<f64>::new()));
    let frames_rendered = Rc::new(Cell::new(0usize));

    let notifier_supported = {
        let first_frame_ms = first_frame_ms.clone();
        let frame_start = frame_start.clone();
        let last_after = last_after.clone();
        let render_samples = render_samples.clone();
        let interval_samples = interval_samples.clone();
        let frames_rendered = frames_rendered.clone();
        ui.window()
            .set_rendering_notifier(move |state, _graphics_api| match state {
                RenderingState::BeforeRendering => {
                    frame_start.set(Some(Instant::now()));
                }
                RenderingState::AfterRendering => {
                    let now = Instant::now();
                    if first_frame_ms.get().is_none() {
                        first_frame_ms.set(Some(t0.elapsed().as_secs_f64() * 1000.0));
                    }
                    if let Some(start) = frame_start.take() {
                        render_samples
                            .borrow_mut()
                            .push(now.duration_since(start).as_secs_f64() * 1000.0);
                    }
                    if let Some(prev) = last_after.replace(Some(now)) {
                        interval_samples
                            .borrow_mut()
                            .push(now.duration_since(prev).as_secs_f64() * 1000.0);
                    }
                    let count = frames_rendered.get() + 1;
                    frames_rendered.set(count);
                    if redraw_frames > 0 && count >= redraw_frames {
                        let _ = slint::quit_event_loop();
                    }
                }
                _ => {}
            })
            .is_ok()
    };

    let first_tick_ms = Rc::new(Cell::new(None::<f64>));
    let initial_rss = Rc::new(Cell::new(None::<u64>));
    let initial_hwm = Rc::new(Cell::new(None::<u64>));
    {
        let first_tick_ms = first_tick_ms.clone();
        let initial_rss = initial_rss.clone();
        let initial_hwm = initial_hwm.clone();
        slint::Timer::single_shot(Duration::ZERO, move || {
            first_tick_ms.set(Some(t0.elapsed().as_secs_f64() * 1000.0));
            let (rss, hwm) = read_memory_kb();
            initial_rss.set(rss);
            initial_hwm.set(hwm);
        });
    }

    let _redraw_timer = if redraw_frames > 0 && notifier_supported {
        let timer = slint::Timer::default();
        let ui_weak = ui.as_weak();
        timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(1),
            move || {
                if let Some(ui) = ui_weak.upgrade() {
                    ui.window().request_redraw();
                }
            },
        );
        Some(timer)
    } else {
        None
    };

    slint::Timer::single_shot(Duration::from_millis(auto_exit_ms), || {
        let _ = slint::quit_event_loop();
    });

    ui.run()?;

    let scale_factor = ui.window().scale_factor();
    let phys = ui.window().size();
    let logical = phys.to_logical(scale_factor);
    let (final_rss, peak_hwm) = read_memory_kb();

    let mut renders = render_samples.borrow().clone();
    renders.sort_by(|a, b| a.total_cmp(b));
    let mut intervals = interval_samples.borrow().clone();
    intervals.sort_by(|a, b| a.total_cmp(b));

    let render_median_ms = percentile(&renders, 0.50);
    let render_p95_ms = percentile(&renders, 0.95);
    let interval_median_ms = percentile(&intervals, 0.50);
    let effective_fps = interval_median_ms.and_then(|ms| {
        if ms > 0.0 {
            Some(1000.0 / ms)
        } else {
            None
        }
    });

    println!("=== ui-showcase perf-probe ===");
    println!("backend_env={backend_env}");
    println!("section={section}");
    println!("pro_sub_tab={pro_sub_tab}");
    println!("blur_enabled={blur_enabled}");
    println!("notifier_supported={notifier_supported}");
    println!("scale_factor={scale_factor:.3}");
    println!("physical_size={}x{}", phys.width, phys.height);
    println!("logical_size={:.1}x{:.1}", logical.width, logical.height);
    println!("window_new_ms={window_new_ms:.3}");
    println!("attach_ms={attach_ms:.3}");
    println!("first_frame_ms={}", format_opt_f64(first_frame_ms.get()));
    println!("first_tick_ms={}", format_opt_f64(first_tick_ms.get()));
    println!("frames_rendered={}", frames_rendered.get());
    println!("render_median_ms={}", format_opt_f64(render_median_ms));
    println!("render_p95_ms={}", format_opt_f64(render_p95_ms));
    println!("interval_median_ms={}", format_opt_f64(interval_median_ms));
    println!("effective_fps={}", format_opt_f64(effective_fps));
    println!("initial_vm_rss_kb={}", format_opt_u64(initial_rss.get()));
    println!("initial_vm_hwm_kb={}", format_opt_u64(initial_hwm.get()));
    println!("final_vm_rss_kb={}", format_opt_u64(final_rss));
    println!("peak_vm_hwm_kb={}", format_opt_u64(peak_hwm));
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let t0 = Instant::now();
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--bench") {
        run_bench();
        return Ok(());
    }
    if args.iter().any(|a| a == "--perf-probe") {
        return run_perf_probe(&args, t0);
    }
    if let Some(pos) = args.iter().position(|a| a == "--snapshot") {
        let out_dir = args
            .get(pos + 1)
            .map(String::as_str)
            .unwrap_or("_agents/working/snapshots-p4c");
        return snapshot::run_snapshots(Path::new(out_dir));
    }

    let ui = ShowcaseWindow::new()?;
    // Set XDG / Wayland app_id after context creation and before showing the window
    // so desktop shells (KDE Plasma / GNOME) match dev.slintrust.ui-showcase.desktop.
    let _ = slint::set_xdg_app_id("dev.slintrust.ui-showcase");
    let _controller = ShowcaseController::attach(&ui);
    let _pro = ProController::attach(&ui);
    ui.run()?;
    Ok(())
}

#[cfg(test)]
mod probe_tests {
    use super::*;

    #[test]
    fn parses_proc_status_and_percentiles() {
        let sample = "Name:\tui-showcase\nVmHWM:\t  123456 kB\nVmRSS:\t  98765 kB\n";
        assert_eq!(parse_proc_status_kb(sample, "VmRSS:"), Some(98_765));
        assert_eq!(parse_proc_status_kb(sample, "VmHWM:"), Some(123_456));
        assert_eq!(percentile(&[1.0, 2.0, 3.0, 4.0, 10.0], 0.50), Some(3.0));
        assert_eq!(percentile(&[1.0, 2.0, 3.0, 4.0, 10.0], 0.95), Some(10.0));
    }
}
