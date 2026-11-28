use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{
    ComponentHandle, LogicalPosition, PhysicalSize, PlatformError, RenderingState, Rgb8Pixel,
};

use crate::{AppWindow, setup_ui};

struct HeadlessBenchPlatform {
    window: Rc<MinimalSoftwareWindow>,
}

impl Platform for HeadlessBenchPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.window.clone())
    }
}

pub fn parse_proc_status_kb(content: &str, key: &str) -> Option<u64> {
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix(key) {
            let num_str = rest.split_whitespace().next()?;
            return num_str.parse::<u64>().ok();
        }
    }
    None
}

#[cfg(target_os = "linux")]
pub fn read_memory_kb() -> (Option<u64>, Option<u64>) {
    match std::fs::read_to_string("/proc/self/status") {
        Ok(content) => (
            parse_proc_status_kb(&content, "VmRSS:"),
            parse_proc_status_kb(&content, "VmHWM:"),
        ),
        Err(_) => (None, None),
    }
}

#[cfg(not(target_os = "linux"))]
pub fn read_memory_kb() -> (Option<u64>, Option<u64>) {
    (None, None)
}

fn parse_arg_value<T: std::str::FromStr>(args: &[String], flag: &str) -> Option<T> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|pos| args.get(pos + 1))
        .and_then(|v| v.parse::<T>().ok())
}

fn format_opt_u64(val: Option<u64>) -> String {
    val.map(|v| v.to_string())
        .unwrap_or_else(|| "n/a".to_string())
}

pub fn run_perf_probe(args: &[String], t0: Instant) -> Result<(), Box<dyn std::error::Error>> {
    let auto_exit_ms = parse_arg_value::<u64>(args, "--auto-exit-ms");
    let page = parse_arg_value::<i32>(args, "--page").unwrap_or(0);
    let items = parse_arg_value::<i32>(args, "--items").unwrap_or(1_000);
    let backend_env =
        std::env::var("SLINT_BACKEND").unwrap_or_else(|_| "default".to_string());

    let ui = AppWindow::new()?;
    let window_new_ms = t0.elapsed().as_secs_f64() * 1000.0;

    setup_ui(&ui);
    let setup_ui_ms = t0.elapsed().as_secs_f64() * 1000.0;

    if items != 1_000 {
        ui.invoke_set_item_count(items);
    }
    if page != 0 {
        ui.set_active_page(page);
    }

    let first_frame_ms = Rc::new(Cell::new(None::<f64>));
    let first_frame_cell = first_frame_ms.clone();
    let notifier_supported = ui
        .window()
        .set_rendering_notifier(move |state, _graphics_api| {
            if matches!(state, RenderingState::AfterRendering) && first_frame_cell.get().is_none() {
                first_frame_cell.set(Some(t0.elapsed().as_secs_f64() * 1000.0));
            }
        })
        .is_ok();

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

    let steady_rss = Rc::new(Cell::new(None::<u64>));
    let steady_hwm = Rc::new(Cell::new(None::<u64>));
    if let Some(exit_ms) = auto_exit_ms {
        let steady_rss = steady_rss.clone();
        let steady_hwm = steady_hwm.clone();
        slint::Timer::single_shot(Duration::from_millis(exit_ms), move || {
            let (rss, hwm) = read_memory_kb();
            steady_rss.set(rss);
            steady_hwm.set(hwm);
            let _ = slint::quit_event_loop();
        });
    }

    ui.show()?;
    let show_ms = t0.elapsed().as_secs_f64() * 1000.0;

    ui.run()?;

    let (end_rss, end_hwm) = read_memory_kb();
    let final_rss = steady_rss.get().or(end_rss);
    let final_hwm = steady_hwm.get().or(end_hwm);

    println!("backend={backend_env}");
    println!("page={page}");
    println!("items={items}");
    println!("window_new_ms={window_new_ms:.3}");
    println!("setup_ui_ms={setup_ui_ms:.3}");
    println!("show_ms={show_ms:.3}");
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
    println!("initial_rss_kb={}", format_opt_u64(initial_rss.get()));
    println!("initial_hwm_kb={}", format_opt_u64(initial_hwm.get()));
    println!("steady_rss_kb={}", format_opt_u64(final_rss));
    println!("steady_hwm_kb={}", format_opt_u64(final_hwm));

    Ok(())
}

pub fn median_f64(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let mid = sorted.len() / 2;
    if sorted.len().is_multiple_of(2) {
        (sorted[mid - 1] + sorted[mid]) / 2.0
    } else {
        sorted[mid]
    }
}

fn percentile_f64(values: &[f64], p: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let idx = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn render_once(window: &MinimalSoftwareWindow, pixels: &mut [Rgb8Pixel], width: u32) -> f64 {
    let start = Instant::now();
    slint::platform::update_timers_and_animations();
    window.request_redraw();
    window.draw_if_needed(|renderer| {
        renderer.render(pixels, width as usize);
    });
    start.elapsed().as_secs_f64() * 1000.0
}

pub fn run_list_bench() -> Result<(), Box<dyn std::error::Error>> {
    const WIDTH: u32 = 1120;
    const HEIGHT: u32 = 760;
    const ITERS: usize = 5;
    const SCROLL_STEPS: usize = 100;

    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(HeadlessBenchPlatform {
        window: window.clone(),
    }))?;

    let ui = AppWindow::new()?;
    setup_ui(&ui);
    window.set_size(PhysicalSize::new(WIDTH, HEIGHT));
    ui.show()?;
    ui.set_active_page(6); // Collections page

    let mut pixels = vec![Rgb8Pixel::default(); (WIDTH * HEIGHT) as usize];
    // Warmup render
    let _ = render_once(&window, &mut pixels, WIDTH);

    println!("=== ListView & FilterModel Headless Benchmark ({WIDTH}x{HEIGHT}, iters={ITERS}, scroll_steps={SCROLL_STEPS}) ===");

    for count in [100_i32, 1_000, 10_000] {
        let (rss_before, _) = read_memory_kb();

        // Warmup model set
        ui.invoke_set_item_count(count);
        ui.invoke_filter_changed("".into());
        let _ = render_once(&window, &mut pixels, WIDTH);

        // 1. Model generation + set_vec
        let mut set_times = Vec::with_capacity(ITERS);
        for _ in 0..ITERS {
            let t = Instant::now();
            ui.invoke_set_item_count(count);
            set_times.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        let (rss_after_model, _) = read_memory_kb();

        // 2. FilterModel latencies
        let filter_queries = [
            ("Performance", "hit_20pct"),
            ("#00042", "hit_single"),
            ("nonexistent", "hit_zero"),
            ("", "reset_all"),
        ];
        let mut filter_results = Vec::new();
        for (query, label) in filter_queries {
            let mut times = Vec::with_capacity(ITERS);
            let mut visible = 0;
            for _ in 0..ITERS {
                let t = Instant::now();
                ui.invoke_filter_changed(query.into());
                times.push(t.elapsed().as_secs_f64() * 1000.0);
                visible = ui.get_visible_item_count();
            }
            filter_results.push((label, visible, median_f64(&times)));
        }

        // 3. Initial frame render after reset
        let mut render_times = Vec::with_capacity(ITERS);
        for _ in 0..ITERS {
            render_times.push(render_once(&window, &mut pixels, WIDTH));
        }

        // 4. 100-step continuous PointerScrolled over the ListView area
        let before_scroll_pixels = pixels.clone();
        let scroll_pos = LogicalPosition::new(500.0, 340.0);
        window.dispatch_event(WindowEvent::PointerMoved {
            position: scroll_pos,
        });

        let mut scroll_frame_times = Vec::with_capacity(SCROLL_STEPS);
        let scroll_total_start = Instant::now();
        for _ in 0..SCROLL_STEPS {
            let step_start = Instant::now();
            window.dispatch_event(WindowEvent::PointerScrolled {
                position: scroll_pos,
                delta_x: 0.0,
                delta_y: -96.0,
            });
            slint::platform::update_timers_and_animations();
            window.draw_if_needed(|renderer| {
                renderer.render(&mut pixels, WIDTH as usize);
            });
            scroll_frame_times.push(step_start.elapsed().as_secs_f64() * 1000.0);
        }
        let scroll_total_ms = scroll_total_start.elapsed().as_secs_f64() * 1000.0;
        let diff_pixels = pixels
            .iter()
            .zip(before_scroll_pixels.iter())
            .filter(|(a, b)| a != b)
            .count();
        let (rss_after_scroll, hwm_after_scroll) = read_memory_kb();

        let scroll_avg = scroll_frame_times.iter().sum::<f64>() / scroll_frame_times.len() as f64;
        let scroll_p95 = percentile_f64(&scroll_frame_times, 0.95);
        let scroll_max = scroll_frame_times
            .iter()
            .copied()
            .fold(0.0_f64, f64::max);

        println!("--- items={count} ---");
        println!(
            "  set_item_count_ms: median={:.3}, min={:.3}, max={:.3}",
            median_f64(&set_times),
            set_times.iter().copied().fold(f64::INFINITY, f64::min),
            set_times.iter().copied().fold(0.0_f64, f64::max)
        );
        for (label, visible, med) in &filter_results {
            println!("  filter_{label}: visible={visible}, median_ms={med:.3}");
        }
        println!(
            "  render_frame_ms: median={:.3}",
            median_f64(&render_times)
        );
        println!(
            "  scroll_100steps: total_ms={scroll_total_ms:.3}, avg_ms={scroll_avg:.3}, p95_ms={scroll_p95:.3}, max_ms={scroll_max:.3}, diff_pixels={diff_pixels}"
        );
        println!(
            "  rss_kb: before={}, after_model={}, after_scroll={}, hwm={}",
            format_opt_u64(rss_before),
            format_opt_u64(rss_after_model),
            format_opt_u64(rss_after_scroll),
            format_opt_u64(hwm_after_scroll)
        );

        assert!(
            diff_pixels > 0,
            "PointerScrolled did not change pixels at ({}, {}) for count={count}; ListView coordinates may have shifted",
            scroll_pos.x,
            scroll_pos.y
        );
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_linux_proc_status_memory_fields() {
        let sample = "\
Name:\tui-gallery
VmPeak:\t  500000 kB
VmRSS:\t   42252 kB
VmHWM:\t   45120 kB
Threads:\t4
";
        assert_eq!(parse_proc_status_kb(sample, "VmRSS:"), Some(42_252));
        assert_eq!(parse_proc_status_kb(sample, "VmHWM:"), Some(45_120));
        assert_eq!(parse_proc_status_kb(sample, "Missing:"), None);
    }

    #[test]
    fn computes_median_and_percentile() {
        assert!((median_f64(&[5.0, 1.0, 3.0]) - 3.0).abs() < 1e-9);
        assert!((median_f64(&[10.0, 2.0, 4.0, 6.0]) - 5.0).abs() < 1e-9);
        assert!((percentile_f64(&[1.0, 2.0, 3.0, 4.0, 5.0], 0.95) - 5.0).abs() < 1e-9);
    }
}
