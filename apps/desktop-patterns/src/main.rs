mod controller;
mod snapshot;

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use app_core::settings::{ThemeMode, load_settings, resolve_settings_path};
use app_core::state::AppCommand;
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

fn format_color_rgb(color: slint::Color) -> String {
    format!(
        "{},{},{} (#{:02X}{:02X}{:02X})",
        color.red(),
        color.green(),
        color.blue(),
        color.red(),
        color.green(),
        color.blue()
    )
}

fn classify_effective_scheme(bg: slint::Color) -> &'static str {
    let lum_sum = u16::from(bg.red()) + u16::from(bg.green()) + u16::from(bg.blue());
    if lum_sum < 384 { "dark" } else { "light" }
}

fn run_ux_probe(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let auto_exit_ms = args
        .iter()
        .position(|a| a == "--auto-exit-ms")
        .and_then(|pos| args.get(pos + 1))
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(1500);
    let test_theme_cycle = args.iter().any(|a| a == "--test-theme-cycle");
    let backend = std::env::var("SLINT_BACKEND").unwrap_or_else(|_| "default".to_string());
    let env_scale = std::env::var("SLINT_SCALE_FACTOR").unwrap_or_else(|_| "unset".to_string());

    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?,
    );
    let ui = AppWindow::new()?;
    let controller = AppController::attach(&ui, runtime);

    // Measure initial state after Wayland configure & XDG portal appearance query settle
    {
        let ui_weak = ui.as_weak();
        let backend_c = backend.clone();
        let env_scale_c = env_scale.clone();
        slint::Timer::single_shot(Duration::from_millis(400), move || {
            if let Some(ui) = ui_weak.upgrade() {
                let sf = ui.window().scale_factor();
                let phys = ui.window().size();
                let logical_w = phys.width as f32 / sf.max(0.5);
                let logical_h = phys.height as f32 / sf.max(0.5);
                let bg = ui.get_resolved_background_brush().color();
                let fg = ui.get_resolved_foreground_brush().color();
                let accent = ui.get_resolved_accent_brush().color();
                let effective = classify_effective_scheme(bg);
                let theme_label = ThemeMode::from_index(ui.get_theme_index()).label();

                println!("backend={backend_c}");
                println!("env_slint_scale_factor={env_scale_c}");
                println!("scale_factor={sf:.4}");
                println!("physical_size={}x{}", phys.width, phys.height);
                println!("logical_size={logical_w:.1}x{logical_h:.1}");
                println!("theme_setting={theme_label}");
                println!("resolved_bg_rgb={}", format_color_rgb(bg));
                println!("resolved_fg_rgb={}", format_color_rgb(fg));
                println!("resolved_accent_rgb={}", format_color_rgb(accent));
                println!("resolved_effective_scheme={effective}");
            }
        });
    }

    if test_theme_cycle {
        {
            let ctrl = controller.clone();
            slint::Timer::single_shot(Duration::from_millis(550), move || {
                ctrl.dispatch(AppCommand::SetTheme(ThemeMode::Dark));
            });
        }
        {
            let ui_weak = ui.as_weak();
            let ctrl = controller.clone();
            slint::Timer::single_shot(Duration::from_millis(750), move || {
                if let Some(ui) = ui_weak.upgrade() {
                    let bg = ui.get_resolved_background_brush().color();
                    println!(
                        "cycle_dark_bg_rgb={} effective={}",
                        format_color_rgb(bg),
                        classify_effective_scheme(bg)
                    );
                }
                ctrl.dispatch(AppCommand::SetTheme(ThemeMode::Light));
            });
        }
        {
            let ui_weak = ui.as_weak();
            let ctrl = controller.clone();
            slint::Timer::single_shot(Duration::from_millis(950), move || {
                if let Some(ui) = ui_weak.upgrade() {
                    let bg = ui.get_resolved_background_brush().color();
                    println!(
                        "cycle_light_bg_rgb={} effective={}",
                        format_color_rgb(bg),
                        classify_effective_scheme(bg)
                    );
                }
                ctrl.dispatch(AppCommand::SetTheme(ThemeMode::System));
            });
        }
        {
            let ui_weak = ui.as_weak();
            slint::Timer::single_shot(Duration::from_millis(1150), move || {
                if let Some(ui) = ui_weak.upgrade() {
                    let bg = ui.get_resolved_background_brush().color();
                    println!(
                        "cycle_system_restored_bg_rgb={} effective={}",
                        format_color_rgb(bg),
                        classify_effective_scheme(bg)
                    );
                }
            });
        }
    }

    {
        let ctrl = controller.clone();
        slint::Timer::single_shot(Duration::from_millis(auto_exit_ms), move || {
            let _ = ctrl.request_close();
            let settings_path = resolve_settings_path();
            let (loaded, _) = load_settings(&settings_path);
            println!(
                "persisted_window_size={:.1}x{:.1}",
                loaded.window_width, loaded.window_height
            );
            let _ = slint::quit_event_loop();
        });
    }

    ui.show()?;
    ui.run()?;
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

    if args.iter().any(|a| a == "--ux-probe") {
        return run_ux_probe(&args);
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
