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

use std::path::Path;
use std::time::Instant;

use slint::ComponentHandle;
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

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--bench") {
        run_bench();
        return Ok(());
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
